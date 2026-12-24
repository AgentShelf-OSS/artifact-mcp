//! Metadata-only mutations (category, visibility, archive) and the revision listing.

use super::*;

impl StoreContext {
    // -----------------------------------------------------------------------
    // metadata-only mutations
    // -----------------------------------------------------------------------

    /// `setCategory(id, category)`
    pub(super) fn set_category_sync(
        &self,
        conn: &mut Connection,
        id: &str,
        category: &str,
        audit: MutationAudit,
    ) -> Result<ArtifactMeta, AppError> {
        let _gate = self.lifecycle_gate.write().map_err(|error| {
            crate::error::internal("lock artifact lifecycle for metadata", error)
        })?;
        let Some(meta) = load_meta(conn, id)? else {
            return Err(AppError::NotFound("not_found".to_owned()));
        };
        self.bare_fault(FaultPoint::MetadataWrite)?;
        let event_id = audit.event_id()?;
        let event = Self::audit_event("artifact.category.set", id, Some(meta.revision));
        let scoped_audit = audit.for_affected_tenant(&meta.org);
        let transaction = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|error| sql_error("open category audit transaction", &error))?;
        transaction
            .execute(
                "UPDATE artifacts SET category = ?1, updated_at = datetime('now') WHERE id = ?2",
                params![normalize_category(category), id],
            )
            .map_err(|error| sql_error("set artifact category", &error))?;
        append_in_transaction(
            &transaction,
            &self.audit_key,
            &event_id,
            scoped_audit.context(),
            &event,
        )?;
        transaction
            .commit()
            .map_err(|error| sql_error("commit category audit transaction", &error))?;
        load_meta(conn, id)?.ok_or(AppError::Internal)
    }

    /// `setHidden(id, hidden)` — hidden is an unlisted flag, never an access boundary.
    pub(super) fn set_hidden_sync(
        &self,
        conn: &mut Connection,
        id: &str,
        hidden: bool,
        audit: MutationAudit,
    ) -> Result<ArtifactMeta, AppError> {
        let _gate = self.lifecycle_gate.write().map_err(|error| {
            crate::error::internal("lock artifact lifecycle for metadata", error)
        })?;
        let Some(meta) = load_meta(conn, id)? else {
            return Err(AppError::NotFound("not_found".to_owned()));
        };
        self.bare_fault(FaultPoint::MetadataWrite)?;
        let event_id = audit.event_id()?;
        let event = AuditEvent {
            operation: "artifact.visibility.set".to_owned(),
            target_type: "artifact".to_owned(),
            target_id: id.to_owned(),
            result: "success".to_owned(),
            classification: if hidden { "hidden" } else { "shared" }.to_owned(),
            revision: Some(meta.revision),
        };
        let scoped_audit = audit.for_affected_tenant(&meta.org);
        let transaction = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|error| sql_error("open visibility audit transaction", &error))?;
        transaction
            .execute(
                "UPDATE artifacts SET hidden = ?1, updated_at = datetime('now') WHERE id = ?2",
                params![i64::from(hidden), id],
            )
            .map_err(|error| sql_error("set artifact visibility", &error))?;
        append_in_transaction(
            &transaction,
            &self.audit_key,
            &event_id,
            scoped_audit.context(),
            &event,
        )?;
        transaction
            .commit()
            .map_err(|error| sql_error("commit visibility audit transaction", &error))?;
        load_meta(conn, id)?.ok_or(AppError::Internal)
    }

    /// Move artifacts to or from the archive (ADR-0028) in one transaction.
    ///
    /// Only the library lists change: `updated_at`, links, history and folder rows stay. Returns
    /// the artifacts that moved; one already in the wanted place, or since deleted, is left out.
    pub(super) fn set_archived_sync(
        &self,
        conn: &mut Connection,
        ids: &[ArtifactId],
        action: ArchiveAction,
        audit: &MutationAudit,
    ) -> Result<Vec<ArtifactId>, AppError> {
        let _gate = self.lifecycle_gate.write().map_err(|error| {
            crate::error::internal("lock artifact lifecycle for metadata", error)
        })?;
        self.bare_fault(FaultPoint::MetadataWrite)?;
        let (update, operation) = match action {
            ArchiveAction::Archive => (
                "UPDATE artifacts SET archived_at = datetime('now') \
                 WHERE id = ?1 AND archived_at IS NULL RETURNING org, revision",
                "artifact.archive",
            ),
            ArchiveAction::Keep | ArchiveAction::Undo => (
                "UPDATE artifacts SET archived_at = NULL \
                 WHERE id = ?1 AND archived_at IS NOT NULL RETURNING org, revision",
                "artifact.unarchive",
            ),
        };
        let transaction = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|error| sql_error("open archive audit transaction", &error))?;
        let mut moved = Vec::new();
        for id in ids {
            let row = transaction
                .query_row(update, params![id.0], |row| {
                    Ok((OrgId(row.get(0)?), row.get::<_, i64>(1)?))
                })
                .optional()
                .map_err(|error| sql_error("set artifact archive state", &error))?;
            if action == ArchiveAction::Keep {
                transaction
                    .execute(
                        "UPDATE artifacts SET kept_at = datetime('now') WHERE id = ?1",
                        params![id.0],
                    )
                    .map_err(|error| sql_error("keep artifact in the library", &error))?;
            }
            let Some((org, revision)) = row else {
                continue;
            };
            append_in_transaction(
                &transaction,
                &self.audit_key,
                &audit.event_id()?,
                audit.for_affected_tenant(&org).context(),
                &Self::audit_event(operation, &id.0, u64::try_from(revision).ok()),
            )?;
            moved.push(id.clone());
        }
        transaction
            .commit()
            .map_err(|error| sql_error("commit archive audit transaction", &error))?;
        Ok(moved)
    }

    /// `listRevisions(id)`
    pub(super) fn list_revisions_sync(
        &self,
        conn: &Connection,
        meta: &ArtifactMeta,
    ) -> Result<RevisionHistory, AppError> {
        // Reload the live row before listing. Use that revision both for the response and
        // to exclude the live attribution marker from the retained-history array.
        let current = load_meta(conn, &meta.id.0)?.map_or(meta.revision, |row| row.revision);
        let mut statement = conn
            .prepare(&format!(
                "SELECT {REVISION_COLUMNS} FROM artifact_revisions \
                 WHERE artifact_id = ?1 AND revision < ?2 ORDER BY revision DESC"
            ))
            .map_err(|error| sql_error("prepare revision list", &error))?;
        let revisions = statement
            .query_map(params![meta.id.0, as_i64(current)?], revision_from_row)
            .map_err(|error| sql_error("query revision list", &error))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|error| sql_error("read revision list", &error))?;
        Ok(RevisionHistory { current, revisions })
    }
}
