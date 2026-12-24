//! Durable organization collections and gallery presentation preferences.
//!
//! A collection is a reference set.  It never copies an artifact body or changes artifact
//! metadata.  All writes are performed in one SQLite transaction so a bulk collect either
//! succeeds completely or leaves every membership unchanged.

use std::collections::HashSet;

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

use crate::{
    error::AppError,
    model::EmailAddress,
    persistence::db::{self, DbPool},
    ports::collections::{AppearancePatch, ViewerAppearance, WorkspaceLayout, WorkspaceTheme},
    security::audit::{AuditEvent, MutationAudit, append_in_transaction},
};

pub use crate::ports::collections::{
    Collection, CollectionActor, CollectionPrincipal, CollectionUpdate, GalleryPreferences,
    MAX_COLLECTIONS_PER_ORG, MAX_DESCRIPTION_LENGTH, MAX_MEMBERSHIPS_PER_COLLECTION,
    MAX_MEMBERSHIPS_PER_REQUEST, MAX_NAME_LENGTH, MAX_PREFERENCE_IDS, NewCollection,
};

const LIST_COLLECTIONS_SQL: &str = "SELECT c.id,c.org,c.name,c.description,c.color,c.cover_artifact_id,c.created_by,c.created_at,c.updated_at,COUNT(m.artifact_id),c.created_by_kind FROM collections c LEFT JOIN collection_artifacts m ON m.collection_id=c.id WHERE c.org=?1 GROUP BY c.id ORDER BY c.created_at ASC,c.id ASC LIMIT ?2";
const INSERT_COLLECTION_SQL: &str = "INSERT INTO collections(id,org,name,name_key,description,color,cover_artifact_id,cover_artifact_org,created_by,created_by_kind) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)";
const GET_COLLECTION_SQL: &str = "SELECT c.id,c.org,c.name,c.description,c.color,c.cover_artifact_id,c.created_by,c.created_at,c.updated_at,COUNT(m.artifact_id),c.created_by_kind FROM collections c LEFT JOIN collection_artifacts m ON m.collection_id=c.id WHERE c.id=?1 GROUP BY c.id";
const LIST_MEMBERS_SQL: &str = "SELECT artifact_id FROM collection_artifacts WHERE collection_id=?1 AND org=?2 ORDER BY created_at ASC,artifact_id ASC LIMIT 1000";
const LIST_ORG_MEMBERS_SQL: &str = "SELECT collection_id,artifact_id FROM (SELECT m.collection_id,m.artifact_id,ROW_NUMBER() OVER (PARTITION BY m.collection_id ORDER BY m.created_at ASC,m.artifact_id ASC) AS position FROM collection_artifacts m INNER JOIN collections c ON c.id=m.collection_id AND c.org=m.org WHERE m.org=?1) WHERE position<=1000 ORDER BY collection_id ASC,position ASC";
const LIST_VISIBLE_ARTIFACT_PREVIEWS_SQL: &str =
    "SELECT id,hidden,owner_email,body_sha256 FROM artifacts WHERE org=?1 AND archived_at IS NULL";
const LIST_MEMBER_CANDIDATES_SQL: &str = "SELECT m.artifact_id FROM collection_artifacts m JOIN artifacts a ON a.id=m.artifact_id AND a.org=m.org WHERE m.collection_id=?1 AND m.org=?2 AND a.archived_at IS NULL ORDER BY m.artifact_id ASC LIMIT 1000";
const UPDATE_COLLECTION_SQL: &str = "UPDATE collections SET name=?1,name_key=?2,description=?3,color=?4,cover_artifact_id=?5,cover_artifact_org=?6,updated_at=datetime('now') WHERE id=?7";
const UPSERT_PREFERENCES_SQL: &str = "INSERT INTO gallery_preferences(viewer_email,view,preview_size,artifact_layout,state_json,updated_at) VALUES (?1,?2,?3,?4,?5,datetime('now')) ON CONFLICT(viewer_email) DO UPDATE SET view=excluded.view,preview_size=excluded.preview_size,artifact_layout=excluded.artifact_layout,state_json=excluded.state_json,updated_at=datetime('now')";

#[derive(Clone)]
pub struct CollectionStore {
    pool: DbPool,
    audit_key: Option<[u8; 32]>,
}

impl CollectionStore {
    #[must_use]
    pub const fn new(pool: DbPool) -> Self {
        Self {
            pool,
            audit_key: None,
        }
    }

    #[must_use]
    pub const fn with_audit(pool: DbPool, audit_key: [u8; 32]) -> Self {
        Self {
            pool,
            audit_key: Some(audit_key),
        }
    }

    fn append_audit(
        audit_key: Option<[u8; 32]>,
        tx: &rusqlite::Transaction<'_>,
        audit: Option<&MutationAudit>,
        operation: &str,
        target_id: &str,
        tenant: &str,
    ) -> Result<(), AppError> {
        let (Some(key), Some(audit)) = (audit_key.as_ref(), audit) else {
            return Ok(());
        };
        let scoped = audit.for_affected_tenant(&crate::model::OrgId(tenant.to_owned()));
        let event = AuditEvent {
            operation: operation.to_owned(),
            target_type: "collection".to_owned(),
            target_id: target_id.to_owned(),
            result: "success".to_owned(),
            classification: "collection_mutation".to_owned(),
            revision: None,
        };
        append_in_transaction(tx, key, &scoped.event_id()?, scoped.context(), &event)?;
        Ok(())
    }

    pub async fn list(
        &self,
        actor: &CollectionActor,
        limit: usize,
    ) -> Result<Vec<Collection>, AppError> {
        let org = actor.org.clone();
        let limit = limit.clamp(1, MAX_COLLECTIONS_PER_ORG) as i64;
        db::interact(&self.pool, move |conn| {
            ensure_existing_org(conn, &org)?;
            let mut stmt = conn
                .prepare(LIST_COLLECTIONS_SQL)
                .map_err(|error| crate::error::internal("list", error))?;
            stmt.query_map(params![org, limit], collection_row)
                .map_err(|error| crate::error::internal("list", error))?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|error| crate::error::internal("list", error))
        })
        .await
    }

    pub async fn list_for_org(
        &self,
        actor: &CollectionActor,
        org: String,
        limit: usize,
    ) -> Result<Vec<Collection>, AppError> {
        let mut scoped = actor.clone();
        scoped.org = org;
        self.list(&scoped, limit).await
    }

    pub async fn create(
        &self,
        actor: &CollectionActor,
        id: String,
        name: String,
        description: String,
        color: Option<String>,
        cover: Option<String>,
    ) -> Result<Collection, AppError> {
        self.create_atomic(
            actor,
            NewCollection {
                id,
                name,
                description,
                color,
                cover,
                artifact_ids: Vec::new(),
            },
            None,
        )
        .await
    }

    pub async fn create_atomic(
        &self,
        actor: &CollectionActor,
        collection: NewCollection,
        audit: Option<MutationAudit>,
    ) -> Result<Collection, AppError> {
        let NewCollection {
            id,
            name,
            description,
            color,
            cover,
            artifact_ids,
        } = collection;
        validate_id(&id)?;
        validate_name(&name)?;
        validate_description(&description)?;
        if let Some(color) = &color {
            validate_color(color)?;
        }
        validate_ids(&artifact_ids)?;
        let mut seen = HashSet::new();
        let artifact_ids = artifact_ids
            .into_iter()
            .filter(|id| seen.insert(id.clone()))
            .collect::<Vec<_>>();
        let actor = actor.clone();
        let audit_key = self.audit_key;
        db::interact(&self.pool, move |conn| {
            authorize_org(&actor)?;
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|error| crate::error::internal("create atomic", error))?;
            let count: i64 = tx.query_row("SELECT COUNT(*) FROM collections WHERE org=?1", [&actor.org], |r| r.get(0)).map_err(|error| crate::error::internal("create atomic", error))?;
            if count >= MAX_COLLECTIONS_PER_ORG as i64 { return Err(AppError::Validation("collection_limit".into())); }
            ensure_existing_org(&tx, &actor.org)?;
            if let Some(ref artifact) = cover { ensure_artifact_readable(&tx, artifact, &actor)?; }
            for artifact in &artifact_ids { ensure_artifact_readable(&tx, artifact, &actor)?; }
            if let Some(cover_id) = cover.as_ref() && !artifact_ids.iter().any(|id| id == cover_id) {
                return Err(AppError::Validation("cover artifact must be a collection member".into()));
            }
            let name_key = normalize_name(&name);
            let (principal_kind, principal_id) = actor.principal.kind_id();
            tx.execute(INSERT_COLLECTION_SQL, params![id,actor.org,normalize_text(&name),name_key,normalize_text(&description),color,cover,cover.as_ref().map(|_| actor.org.clone()),principal_id,principal_kind]).map_err(|e| if matches!(e, rusqlite::Error::SqliteFailure(_, _)) { AppError::Conflict("a collection with that name already exists".into()) } else { crate::error::internal("create atomic", e) })?;
            for artifact_id in &artifact_ids {
                tx.execute("INSERT INTO collection_artifacts(collection_id,artifact_id,org) VALUES (?1,?2,?3)", params![id, artifact_id, actor.org]).map_err(|error| crate::error::internal("create atomic", error))?;
            }
            Self::append_audit(audit_key, &tx, audit.as_ref(), "collection.create", &id, &actor.org)?;
            let result = tx.query_row(GET_COLLECTION_SQL, [&id], collection_row).map_err(|error| crate::error::internal("create atomic", error))?;
            tx.commit().map_err(|error| crate::error::internal("create atomic", error))?; Ok(result)
        }).await
    }

    pub async fn members(
        &self,
        actor: &CollectionActor,
        collection_id: String,
    ) -> Result<Vec<String>, AppError> {
        validate_id(&collection_id)?;
        let actor = actor.clone();
        db::interact(&self.pool, move |conn| {
            let org: Option<String> = conn
                .query_row(
                    "SELECT org FROM collections WHERE id=?1",
                    [&collection_id],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|error| crate::error::internal("members", error))?;
            let Some(org) = org else {
                return Err(AppError::NotFound("Collection not found".into()));
            };
            if org != actor.org {
                return Err(AppError::ConcealedNotFound);
            }
            let mut stmt = conn
                .prepare(LIST_MEMBERS_SQL)
                .map_err(|error| crate::error::internal("members", error))?;
            stmt.query_map(params![collection_id, actor.org], |r| r.get(0))
                .map_err(|error| crate::error::internal("members", error))?
                .collect::<Result<Vec<String>, _>>()
                .map_err(|error| crate::error::internal("members", error))
        })
        .await
    }

    /// List each collection's first 1000 members in the requested organization in one query.
    pub async fn members_for_org(
        &self,
        actor: &CollectionActor,
    ) -> Result<std::collections::BTreeMap<String, Vec<String>>, AppError> {
        let org = actor.org.clone();
        db::interact(&self.pool, move |conn| {
            ensure_existing_org(conn, &org)?;
            let mut stmt = conn
                .prepare(LIST_ORG_MEMBERS_SQL)
                .map_err(|error| crate::error::internal("list organization members", error))?;
            let rows = stmt
                .query_map([&org], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })
                .map_err(|error| crate::error::internal("list organization members", error))?;
            let mut grouped = std::collections::BTreeMap::<String, Vec<String>>::new();
            for row in rows {
                let (collection_id, artifact_id) = row
                    .map_err(|error| crate::error::internal("list organization members", error))?;
                grouped.entry(collection_id).or_default().push(artifact_id);
            }
            Ok(grouped)
        })
        .await
    }

    /// Read only visibility facts and thumbnail digests needed by the folder projection.
    pub async fn artifact_previews(
        &self,
        actor: &CollectionActor,
    ) -> Result<std::collections::BTreeMap<String, String>, AppError> {
        let actor = actor.clone();
        db::interact(&self.pool, move |conn| {
            ensure_existing_org(conn, &actor.org)?;
            let mut stmt = conn
                .prepare(LIST_VISIBLE_ARTIFACT_PREVIEWS_SQL)
                .map_err(|error| crate::error::internal("list artifact previews", error))?;
            let rows = stmt
                .query_map([&actor.org], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, bool>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, String>(3)?,
                    ))
                })
                .map_err(|error| crate::error::internal("list artifact previews", error))?;
            let mut previews = std::collections::BTreeMap::new();
            for row in rows {
                let (id, hidden, owner_email, digest) =
                    row.map_err(|error| crate::error::internal("list artifact previews", error))?;
                let visible = actor.is_admin
                    || !hidden
                    || owner_email
                        .as_deref()
                        .is_some_and(|email| email.eq_ignore_ascii_case(&actor.email));
                if visible {
                    previews.insert(id, digest);
                }
            }
            Ok(previews)
        })
        .await
    }

    pub async fn readable_members(
        &self,
        actor: &CollectionActor,
        collection_id: String,
        offset: usize,
        limit: usize,
    ) -> Result<Vec<String>, AppError> {
        validate_id(&collection_id)?;
        let actor = actor.clone();
        let limit = limit.clamp(1, MAX_MEMBERSHIPS_PER_COLLECTION) as i64;
        let offset =
            i64::try_from(offset).map_err(|_| AppError::Validation("invalid cursor".into()))?;
        db::interact(&self.pool, move |conn| {
            let tx = conn
                .transaction()
                .map_err(|error| crate::error::internal("readable members", error))?;
            let org: Option<String> = tx
                .query_row(
                    "SELECT org FROM collections WHERE id=?1",
                    [&collection_id],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|error| crate::error::internal("readable members", error))?;
            let Some(org) = org else {
                return Err(AppError::NotFound("Collection not found".into()));
            };
            if org != actor.org {
                return Err(AppError::ConcealedNotFound);
            }
            let mut stmt = tx
                .prepare(LIST_MEMBER_CANDIDATES_SQL)
                .map_err(|error| crate::error::internal("readable members", error))?;
            let ids = stmt
                .query_map(params![collection_id, actor.org], |r| r.get::<_, String>(0))
                .map_err(|error| crate::error::internal("readable members", error))?;
            let mut readable = Vec::new();
            for id in ids {
                let id = id.map_err(|error| crate::error::internal("readable members", error))?;
                if ensure_artifact_readable(&tx, &id, &actor).is_ok() {
                    readable.push(id);
                }
            }
            Ok(readable
                .into_iter()
                .skip(offset as usize)
                .take(limit as usize)
                .collect())
        })
        .await
    }

    pub async fn add_memberships(
        &self,
        actor: &CollectionActor,
        collection_id: String,
        artifact_ids: Vec<String>,
    ) -> Result<usize, AppError> {
        self.add_memberships_audited(actor, collection_id, artifact_ids, None)
            .await
    }

    pub async fn add_memberships_audited(
        &self,
        actor: &CollectionActor,
        collection_id: String,
        artifact_ids: Vec<String>,
        audit: Option<MutationAudit>,
    ) -> Result<usize, AppError> {
        self.add_memberships_diff_audited(actor, collection_id, artifact_ids, audit)
            .await
            .map(|(changed, _)| changed.len())
    }

    pub async fn add_memberships_diff_audited(
        &self,
        actor: &CollectionActor,
        collection_id: String,
        artifact_ids: Vec<String>,
        audit: Option<MutationAudit>,
    ) -> Result<(Vec<String>, Vec<String>), AppError> {
        validate_id(&collection_id)?;
        validate_ids(&artifact_ids)?;
        let mut seen = HashSet::new();
        let artifact_ids = artifact_ids
            .into_iter()
            .filter(|id| seen.insert(id.clone()))
            .collect::<Vec<_>>();
        let actor = actor.clone();
        let audit_key = self.audit_key;
        db::interact(&self.pool, move |conn| {
            authorize_org(&actor)?; let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|error| crate::error::internal("add memberships diff audited", error))?;
            ensure_collection_creator(&tx, &collection_id, &actor)?;
            for id in &artifact_ids { ensure_artifact_readable(&tx, id, &actor)?; }
            let count: i64 = tx.query_row("SELECT COUNT(*) FROM collection_artifacts WHERE collection_id=?1", [&collection_id], |r| r.get(0)).map_err(|error| crate::error::internal("add memberships diff audited", error))?;
            let mut added = Vec::new(); let mut already = Vec::new();
            for id in &artifact_ids {
                let exists: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM collection_artifacts WHERE collection_id=?1 AND artifact_id=?2)", params![collection_id,id], |r| r.get(0)).map_err(|error| crate::error::internal("add memberships diff audited", error))?;
                if exists { already.push(id.clone()); } else { added.push(id.clone()); }
            }
            if count + i64::try_from(added.len()).unwrap_or(i64::MAX) > MAX_MEMBERSHIPS_PER_COLLECTION as i64 { return Err(AppError::Validation("collection member limit reached".into())); }
            for id in &added { tx.execute("INSERT INTO collection_artifacts(collection_id,artifact_id,org) VALUES (?1,?2,?3)", params![collection_id,id,actor.org]).map_err(|error| crate::error::internal("add memberships diff audited", error))?; }
            tx.execute("UPDATE collections SET updated_at=datetime('now') WHERE id=?1", [&collection_id]).map_err(|error| crate::error::internal("add memberships diff audited", error))?; Self::append_audit(audit_key, &tx, audit.as_ref(), "collection.membership.add", &collection_id, &actor.org)?;
            tx.commit().map_err(|error| crate::error::internal("add memberships diff audited", error))?; Ok((added, already))
        }).await
    }

    pub async fn remove_memberships(
        &self,
        actor: &CollectionActor,
        collection_id: String,
        artifact_ids: Vec<String>,
    ) -> Result<usize, AppError> {
        self.remove_memberships_audited(actor, collection_id, artifact_ids, None)
            .await
    }

    pub async fn remove_memberships_audited(
        &self,
        actor: &CollectionActor,
        collection_id: String,
        artifact_ids: Vec<String>,
        audit: Option<MutationAudit>,
    ) -> Result<usize, AppError> {
        self.remove_memberships_diff_audited(actor, collection_id, artifact_ids, audit)
            .await
            .map(|(changed, _)| changed.len())
    }

    pub async fn remove_memberships_diff_audited(
        &self,
        actor: &CollectionActor,
        collection_id: String,
        artifact_ids: Vec<String>,
        audit: Option<MutationAudit>,
    ) -> Result<(Vec<String>, Vec<String>), AppError> {
        validate_id(&collection_id)?;
        validate_ids(&artifact_ids)?;
        let mut seen = HashSet::new();
        let artifact_ids = artifact_ids
            .into_iter()
            .filter(|id| seen.insert(id.clone()))
            .collect::<Vec<_>>();
        let actor = actor.clone();
        let audit_key = self.audit_key;
        db::interact(&self.pool, move |conn| {
            authorize_org(&actor)?; let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|error| crate::error::internal("remove memberships diff audited", error))?;
            ensure_collection_creator(&tx, &collection_id, &actor)?;
            for id in &artifact_ids { ensure_artifact_readable(&tx, id, &actor)?; }
            let mut removed = Vec::new(); let mut absent = Vec::new();
            for id in &artifact_ids { let exists: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM collection_artifacts WHERE collection_id=?1 AND artifact_id=?2)", params![collection_id,id], |r| r.get(0)).map_err(|error| crate::error::internal("remove memberships diff audited", error))?; if exists { removed.push(id.clone()); } else { absent.push(id.clone()); } }
            for id in &removed { tx.execute("DELETE FROM collection_artifacts WHERE collection_id=?1 AND artifact_id=?2", params![collection_id,id]).map_err(|error| crate::error::internal("remove memberships diff audited", error))?; }
            if let Some(cover) = tx.query_row("SELECT cover_artifact_id FROM collections WHERE id=?1", [&collection_id], |r| r.get::<_, Option<String>>(0)).optional().map_err(|error| crate::error::internal("remove memberships diff audited", error))?.flatten() && removed.iter().any(|id| id == &cover) { tx.execute("UPDATE collections SET cover_artifact_id=NULL,cover_artifact_org=NULL WHERE id=?1", [&collection_id]).map_err(|error| crate::error::internal("remove memberships diff audited", error))?; }
            tx.execute("UPDATE collections SET updated_at=datetime('now') WHERE id=?1", [&collection_id]).map_err(|error| crate::error::internal("remove memberships diff audited", error))?; Self::append_audit(audit_key, &tx, audit.as_ref(), "collection.membership.remove", &collection_id, &actor.org)?;
            tx.commit().map_err(|error| crate::error::internal("remove memberships diff audited", error))?; Ok((removed, absent))
        }).await
    }

    pub async fn update(
        &self,
        actor: &CollectionActor,
        collection_id: String,
        update: CollectionUpdate,
    ) -> Result<(), AppError> {
        self.update_audited(actor, collection_id, update, None)
            .await
    }

    pub async fn update_audited(
        &self,
        actor: &CollectionActor,
        collection_id: String,
        update: CollectionUpdate,
        audit: Option<MutationAudit>,
    ) -> Result<(), AppError> {
        validate_id(&collection_id)?;
        if let Some(name) = &update.name {
            validate_name(name)?;
        }
        if let Some(description) = &update.description {
            validate_description(description)?;
        }
        if let Some(color) = &update.color
            && !color.is_empty()
        {
            validate_color(color)?;
        }
        let actor = actor.clone();
        let audit_key = self.audit_key;
        db::interact(&self.pool, move |conn| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|error| crate::error::internal("update audited", error))?;
            ensure_collection_creator(&tx, &collection_id, &actor)?;
            if !update.clear_cover && let Some(ref cover) = update.cover_artifact_id { ensure_artifact_readable(&tx, cover, &actor)?; }
            let current: (String, String, Option<String>, Option<String>) = tx.query_row("SELECT name,description,color,cover_artifact_id FROM collections WHERE id=?1", [&collection_id], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).map_err(|error| crate::error::internal("update audited", error))?;
            let name = normalize_text(update.name.as_deref().unwrap_or(&current.0));
            let description = normalize_text(update.description.as_deref().unwrap_or(&current.1));
            let color = match update.color.as_deref() { Some("") | Some("null") => None, Some(value) => Some(value.to_owned()), None => current.2 };
            let cover = if update.clear_cover { None } else { update.cover_artifact_id.or(current.3) };
            if let Some(cover_id) = cover.as_ref() {
                let member: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM collection_artifacts WHERE collection_id=?1 AND artifact_id=?2)", params![collection_id, cover_id], |r| r.get(0)).map_err(|error| crate::error::internal("update audited", error))?;
                if !member { return Err(AppError::Validation("cover artifact must be a collection member".into())); }
            }
            tx.execute(UPDATE_COLLECTION_SQL, params![name,normalize_name(&name),description,color,cover,cover.as_ref().map(|_| actor.org.clone()),collection_id]).map_err(|e| if matches!(e, rusqlite::Error::SqliteFailure(_, _)) { AppError::Conflict("a collection with that name already exists".into()) } else { crate::error::internal("update audited", e) })?;
            Self::append_audit(audit_key, &tx, audit.as_ref(), "collection.update", &collection_id, &actor.org)?;
            tx.commit().map_err(|error| crate::error::internal("update audited", error))
        }).await
    }

    pub async fn delete(
        &self,
        actor: &CollectionActor,
        collection_id: String,
    ) -> Result<(), AppError> {
        self.delete_audited(actor, collection_id, None).await
    }

    pub async fn delete_audited(
        &self,
        actor: &CollectionActor,
        collection_id: String,
        audit: Option<MutationAudit>,
    ) -> Result<(), AppError> {
        validate_id(&collection_id)?;
        let actor = actor.clone();
        let audit_key = self.audit_key;
        db::interact(&self.pool, move |conn| {
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|error| crate::error::internal("delete audited", error))?;
            ensure_collection_creator(&tx, &collection_id, &actor)?;
            tx.execute("DELETE FROM collections WHERE id=?1", [&collection_id])
                .map_err(|error| crate::error::internal("delete audited", error))?;
            Self::append_audit(
                audit_key,
                &tx,
                audit.as_ref(),
                "collection.delete",
                &collection_id,
                &actor.org,
            )?;
            tx.commit()
                .map_err(|error| crate::error::internal("delete audited", error))
        })
        .await
    }

    pub async fn preferences(
        &self,
        actor: &CollectionActor,
    ) -> Result<GalleryPreferences, AppError> {
        authorize_org(actor)?;
        let actor = actor.clone();
        db::interact(&self.pool, move |conn| {
            let mut preferences = load_preferences(conn, &actor.email.to_lowercase())?;
            prune_preferences(conn, &actor, &mut preferences)?;
            Ok(preferences)
        })
        .await
    }

    pub async fn save_preferences(
        &self,
        actor: &CollectionActor,
        preferences: GalleryPreferences,
    ) -> Result<GalleryPreferences, AppError> {
        authorize_org(actor)?;
        validate_preferences(&preferences)?;
        let actor = actor.clone();
        db::interact(&self.pool, move |conn| {
            let mut normalized = preferences;
            // Writes retain all authorized admin scopes. GET can project one scope.
            let mut write_actor = actor.clone();
            if write_actor.is_admin { write_actor.org = "all".into(); }
            prune_preferences(conn, &write_actor, &mut normalized)?;
            conn.execute(UPSERT_PREFERENCES_SQL, params![actor.email.to_lowercase(),normalized.view,normalized.preview_size,normalized.artifact_layout,serde_json::json!({"collectionOrderByOrg":normalized.collection_order_by_org,"collapsedCollectionIdsByOrg":normalized.collapsed_collection_ids_by_org}).to_string()]).map_err(|error| crate::error::internal("save preferences", error))?;
            Ok(normalized)
        }).await
    }
    pub async fn appearance(&self, email: &EmailAddress) -> Result<ViewerAppearance, AppError> {
        let email = email.0.trim().to_lowercase();
        db::interact(&self.pool, move |conn| {
            conn.query_row(
                "SELECT workspace_layout, library_theme, studio_theme, studio_discovery_dismissed
                 FROM gallery_preferences WHERE viewer_email = ?1",
                [email],
                appearance_from_row,
            )
            .optional()
            .map(Option::unwrap_or_default)
            .map_err(|error| crate::error::internal("load viewer appearance", error))
        })
        .await
    }

    pub async fn patch_appearance(
        &self,
        email: &EmailAddress,
        patch: AppearancePatch,
    ) -> Result<ViewerAppearance, AppError> {
        if patch.is_empty() {
            return Err(AppError::Validation(
                "appearance patch must contain a setting".into(),
            ));
        }
        let email = email.0.trim().to_lowercase();
        db::interact(&self.pool, move |conn| {
            let save_error = |error| crate::error::internal("save viewer appearance", error);
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(save_error)?;
            let appearance = tx.query_row(
                "INSERT INTO gallery_preferences
                    (viewer_email, workspace_layout, library_theme, studio_theme, studio_discovery_dismissed)
                 VALUES (?1, COALESCE(?2, 'library'), ?3, ?4, COALESCE(?5, 0))
                 ON CONFLICT (viewer_email) DO UPDATE SET
                    workspace_layout = COALESCE(?2, workspace_layout),
                    library_theme = COALESCE(?3, library_theme),
                    studio_theme = COALESCE(?4, studio_theme),
                    studio_discovery_dismissed = COALESCE(?5, studio_discovery_dismissed)
                 RETURNING workspace_layout, library_theme, studio_theme, studio_discovery_dismissed",
                params![
                    email,
                    patch.workspace_layout.map(WorkspaceLayout::as_str),
                    patch.library_theme.map(WorkspaceTheme::as_str),
                    patch.studio_theme.map(WorkspaceTheme::as_str),
                    patch.studio_discovery_dismissed
                ],
                appearance_from_row,
            )
            .map_err(save_error)?;
            tx.commit().map_err(save_error)?;
            Ok(appearance)
        })
        .await
    }
}

impl rusqlite::types::FromSql for WorkspaceLayout {
    fn column_result(value: rusqlite::types::ValueRef<'_>) -> rusqlite::types::FromSqlResult<Self> {
        match value.as_str()? {
            "library" => Ok(Self::Library),
            "studio" => Ok(Self::Studio),
            _ => Err(rusqlite::types::FromSqlError::InvalidType),
        }
    }
}

impl rusqlite::types::FromSql for WorkspaceTheme {
    fn column_result(value: rusqlite::types::ValueRef<'_>) -> rusqlite::types::FromSqlResult<Self> {
        match value.as_str()? {
            "light" => Ok(Self::Light),
            "dark" => Ok(Self::Dark),
            _ => Err(rusqlite::types::FromSqlError::InvalidType),
        }
    }
}

fn appearance_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ViewerAppearance> {
    Ok(ViewerAppearance {
        workspace_layout: row.get(0)?,
        library_theme: row.get(1)?,
        studio_theme: row.get(2)?,
        studio_discovery_dismissed: row.get(3)?,
    })
}

fn authorize_org(actor: &CollectionActor) -> Result<(), AppError> {
    if actor.org.trim().is_empty() {
        return Err(AppError::Unauthorized("Not signed in".into()));
    }
    Ok(())
}

fn ensure_collection_creator(
    tx: &rusqlite::Transaction<'_>,
    id: &str,
    actor: &CollectionActor,
) -> Result<(), AppError> {
    let row: Option<(String, String, String)> = tx
        .query_row(
            "SELECT org,created_by,created_by_kind FROM collections WHERE id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .map_err(|error| crate::error::internal("ensure collection creator", error))?;
    let Some((org, created_by, created_by_kind)) = row else {
        return Err(AppError::NotFound("Collection not found".into()));
    };
    if org != actor.org {
        return Err(AppError::ConcealedNotFound);
    }
    let (kind, principal_id) = actor.principal.kind_id();
    let matches_principal = if created_by_kind == "email" {
        kind == "email" && created_by.eq_ignore_ascii_case(&principal_id)
    } else {
        created_by_kind == kind && created_by == principal_id
    };
    if actor.is_admin || matches_principal {
        Ok(())
    } else {
        Err(AppError::Forbidden(
            "Only the collection creator or an administrator can edit this collection".into(),
        ))
    }
}

fn ensure_existing_org(conn: &Connection, org: &str) -> Result<(), AppError> {
    let exists: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM orgs WHERE name=?1)",
            [org],
            |r| r.get(0),
        )
        .map_err(|error| crate::error::internal("ensure existing org", error))?;
    if exists {
        Ok(())
    } else {
        Err(AppError::ConcealedNotFound)
    }
}

fn ensure_artifact_readable(
    tx: &rusqlite::Transaction<'_>,
    id: &str,
    actor: &CollectionActor,
) -> Result<(), AppError> {
    let found: Option<(String, bool, Option<String>, String)> = tx
        .query_row(
            "SELECT org,hidden,owner_email,client_id FROM artifacts WHERE id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()
        .map_err(|error| crate::error::internal("ensure artifact readable", error))?;
    match found {
        Some((org, hidden, owner, client_id))
            if org == actor.org
                && (match actor.publisher.as_ref() {
                    Some(auth) => crate::security::access::AccessPolicy::publisher_can_read_row(auth.is_admin, &auth.org, &auth.client_id, auth.role, &org, &client_id),
                    None => actor.is_admin || !hidden || owner.as_deref().is_some_and(|email| matches!(&actor.principal, CollectionPrincipal::HumanEmail(value) if email.eq_ignore_ascii_case(value))),
                }) =>
        {
            Ok(())
        }
        _ => Err(AppError::ConcealedNotFound),
    }
}

fn prune_preferences(
    conn: &Connection,
    actor: &CollectionActor,
    preferences: &mut GalleryPreferences,
) -> Result<(), AppError> {
    let mut stmt = conn
        .prepare("SELECT org,id FROM collections ORDER BY org,created_at,id")
        .map_err(|error| crate::error::internal("prune preferences", error))?;
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .map_err(|error| crate::error::internal("prune preferences", error))?;
    let mut allowed: std::collections::BTreeMap<String, HashSet<String>> =
        std::collections::BTreeMap::new();
    let mut all = HashSet::new();
    for row in rows {
        let (org, id) = row.map_err(|error| crate::error::internal("prune preferences", error))?;
        if actor.is_admin && actor.org == "all" || org == actor.org {
            all.insert(id.clone());
            allowed.entry(org).or_default().insert(id);
        }
    }
    if actor.is_admin && actor.org == "all" {
        allowed.insert("all".into(), all);
    }
    for map in [
        &mut preferences.collection_order_by_org,
        &mut preferences.collapsed_collection_ids_by_org,
    ] {
        map.retain(|org, ids| {
            let Some(valid) = allowed.get(org) else {
                return false;
            };
            let mut seen = HashSet::new();
            ids.retain(|id| valid.contains(id) && seen.insert(id.clone()));
            true
        });
    }
    Ok(())
}

fn collection_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Collection> {
    Ok(Collection {
        id: row.get(0)?,
        org: row.get(1)?,
        name: row.get(2)?,
        description: row.get(3)?,
        color: row.get(4)?,
        cover_artifact_id: row.get(5)?,
        created_by: row.get(6)?,
        created_by_kind: row.get(10)?,
        created_at: row.get(7)?,
        updated_at: row.get(8)?,
        artifact_count: row.get::<_, i64>(9)? as u64,
    })
}

fn load_preferences(conn: &Connection, email: &str) -> Result<GalleryPreferences, AppError> {
    let row: Option<(String,String,String,String)> = conn.query_row("SELECT view,preview_size,artifact_layout,state_json FROM gallery_preferences WHERE viewer_email=?1", [email], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).optional().map_err(|error| crate::error::internal("load preferences", error))?;
    let Some((view_mode, preview_size, artifact_layout, state)) = row else {
        return Ok(GalleryPreferences::default());
    };
    let state: serde_json::Value = serde_json::from_str(&state)
        .map_err(|error| crate::error::internal("load preferences", error))?;
    let collection_order_by_org = state
        .get("collectionOrderByOrg")
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .map_err(|error| crate::error::internal("load preferences", error))?
        .unwrap_or_default();
    let collapsed_collection_ids_by_org = state
        .get("collapsedCollectionIdsByOrg")
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .map_err(|error| crate::error::internal("load preferences", error))?
        .unwrap_or_default();
    let result = GalleryPreferences {
        view: view_mode,
        preview_size,
        artifact_layout,
        collection_order_by_org,
        collapsed_collection_ids_by_org,
    };
    validate_preferences(&result)?;
    Ok(result)
}

fn validate_id(value: &str) -> Result<(), AppError> {
    if value.is_empty()
        || value.len() > 128
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        Err(AppError::Validation("invalid collection id".into()))
    } else {
        Ok(())
    }
}
fn validate_name(value: &str) -> Result<(), AppError> {
    let value = normalize_text(value);
    if value.is_empty() {
        return Err(AppError::Validation("name is required".into()));
    }
    if value.chars().count() > MAX_NAME_LENGTH {
        Err(AppError::Validation(
            "collection name must be 1–80 characters".into(),
        ))
    } else {
        Ok(())
    }
}
fn normalize_text(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}
fn normalize_name(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}
fn validate_description(value: &str) -> Result<(), AppError> {
    if normalize_text(value).chars().count() > MAX_DESCRIPTION_LENGTH {
        Err(AppError::Validation(
            "collection description is too long".into(),
        ))
    } else {
        Ok(())
    }
}
fn validate_color(value: &str) -> Result<(), AppError> {
    if value.len() != 7
        || !value.starts_with('#')
        || !value[1..].bytes().all(|b| b.is_ascii_hexdigit())
    {
        Err(AppError::Validation("invalid collection color".into()))
    } else {
        Ok(())
    }
}
fn validate_ids(ids: &[String]) -> Result<(), AppError> {
    if ids.len() > MAX_MEMBERSHIPS_PER_REQUEST {
        return Err(AppError::Validation("invalid_ids".into()));
    }
    let mut seen = HashSet::new();
    for id in ids {
        validate_id(id).map_err(|_| AppError::Validation("invalid_ids".into()))?;
        if !seen.insert(id) {
            return Err(AppError::Validation("duplicate artifact id".into()));
        }
    }
    Ok(())
}
fn validate_preferences(value: &GalleryPreferences) -> Result<(), AppError> {
    if !matches!(value.view.as_str(), "reel" | "sheets" | "ribbons" | "all")
        || !matches!(value.preview_size.as_str(), "compact" | "large")
        || !matches!(value.artifact_layout.as_str(), "grid" | "list")
    {
        return Err(AppError::Validation("invalid gallery preferences".into()));
    }
    for ids in value
        .collection_order_by_org
        .values()
        .chain(value.collapsed_collection_ids_by_org.values())
    {
        if ids.len() > MAX_PREFERENCE_IDS {
            return Err(AppError::Validation(
                "preference lists are too large".into(),
            ));
        }
        for id in ids {
            validate_id(id)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validates_collection_inputs() {
        assert!(validate_name(" Design ").is_ok());
        assert!(validate_name("").is_err());
        assert!(validate_color("#e4d3b4").is_ok());
        assert!(validate_color("red").is_err());
    }
    #[test]
    fn defaults_are_stable() {
        assert_eq!(GalleryPreferences::default().view, "reel");
    }
}
