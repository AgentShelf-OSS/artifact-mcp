//! Per-artifact binding manifests.
use std::sync::Arc;

use super::DataError;
use super::{Binding, BindingManifest, DataBroker, SourceConfig, validate::validate_bindings};
use crate::{
    data::error::interact,
    security::audit::{AuditEvent, MutationAudit, append_in_transaction},
};
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};

/// A binding manifest validated against the current sources, holding the broker's write lock.
///
/// The lifecycle store accepts only this type, so an unchecked manifest cannot reach it.
/// The guard must stay alive until the final lifecycle transaction commits or the call
/// fails: it locks out other binding, source, and producer writes for the whole
/// publication. The serialized manifest is what the durability intent stores, so
/// recovery applies exactly what was validated here without re-checking sources.
pub struct PreparedBindings {
    _guard: tokio::sync::OwnedMutexGuard<()>,
    org: String,
    manifest_json: String,
}

impl PreparedBindings {
    /// The organization the manifest was validated for.
    #[must_use]
    pub fn org(&self) -> &str {
        &self.org
    }

    /// The manifest as serialized JSON, for the durability intent row.
    #[must_use]
    pub fn manifest_json(&self) -> &str {
        &self.manifest_json
    }
}

impl std::fmt::Debug for PreparedBindings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreparedBindings")
            .field("org", &self.org)
            .finish_non_exhaustive()
    }
}

impl DataBroker {
    /// Load a manifest together with the revision it was published
    /// with (`min_revision`, 0 when set on its own, and 0 for an
    /// artifact with no bindings row). The two come from one query,
    /// so a check against a viewer's revision cannot pair a new
    /// manifest with an old threshold.
    pub(super) async fn load_bindings(
        &self,
        id: &str,
    ) -> Result<(String, BindingManifest, u64), DataError> {
        if let Some(pool) = &self.pool {
            let id = id.to_owned();
            let row=interact(pool,move|c| c.query_row("SELECT b.org,b.bindings,b.min_revision,a.org FROM artifact_data_bindings b JOIN artifacts a ON a.id=b.artifact_id WHERE b.artifact_id=?1",[id],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,i64>(2)?,r.get::<_,String>(3)?))).optional().map_err(|error| DataError::internal("load bindings", error))).await?;
            let Some((org, raw, min_revision, current)) = row else {
                return Ok((String::new(), BindingManifest::default(), 0));
            };
            if org != current {
                return Err(DataError::NotFound);
            }
            let manifest: BindingManifest = serde_json::from_str(&raw)
                .map_err(|error| DataError::internal("load bindings", error))?;
            return Ok((org, manifest, min_revision.max(0) as u64));
        }
        Ok(self
            .memory
            .read()
            .await
            .bindings
            .get(id)
            .cloned()
            .unwrap_or_default())
    }
    pub async fn try_bindings(
        &self,
        id: &str,
        revision: Option<u64>,
    ) -> Result<BindingManifest, DataError> {
        let (org, m, min_revision) = self.load_bindings(id).await?;
        reject_stale(revision, min_revision)?;
        let sources = self.all_source_configs().await?;
        validate_bindings(&m, &sources, &org).map_err(|_| DataError::NotFound)?;
        Ok(m)
    }
    pub async fn set_bindings(
        &self,
        id: &str,
        manifest: BindingManifest,
        org: &str,
    ) -> Result<(), DataError> {
        self.set_bindings_inner(id, manifest, org, None).await
    }
    pub async fn set_bindings_audited(
        &self,
        id: &str,
        manifest: BindingManifest,
        org: &str,
        audit: MutationAudit,
    ) -> Result<(), DataError> {
        let audit = audit
            .for_target_tenant(org)
            .map_err(|error| DataError::internal("set bindings audited", error))?;
        self.set_bindings_inner(id, manifest, org, Some(audit))
            .await
    }
    /// Validate `manifest` for `org` and take the broker's write lock for the caller.
    ///
    /// The returned [`PreparedBindings`] keeps the lock until it is dropped, so a
    /// publication that prepared its manifest holds out other binding, source, and
    /// producer writes until its final transaction commits. A broker without a pool
    /// cannot validate against managed sources and returns `Unavailable`.
    pub async fn prepare_bindings(
        &self,
        org: &str,
        manifest: BindingManifest,
    ) -> Result<PreparedBindings, DataError> {
        if self.pool.is_none() {
            return Err(DataError::Unavailable);
        }
        // An owned guard: the value is moved into the lifecycle store's blocking
        // closure, so dropping the caller's future (a disconnected client) cannot
        // release the lock while the publication is still running.
        let guard = Arc::clone(&self.writes).lock_owned().await;
        let sources = self.all_source_configs().await?;
        validate_bindings(&manifest, &sources, org)?;
        let manifest_json = serde_json::to_string(&manifest).map_err(|_| DataError::BadParams)?;
        Ok(PreparedBindings {
            _guard: guard,
            org: org.to_owned(),
            manifest_json,
        })
    }

    pub(super) async fn set_bindings_inner(
        &self,
        id: &str,
        manifest: BindingManifest,
        org: &str,
        audit: Option<MutationAudit>,
    ) -> Result<(), DataError> {
        let _guard = self.writes.lock().await;
        let sources = self.all_source_configs().await?;
        validate_bindings(&manifest, &sources, org)?;
        if let Some(pool) = &self.pool {
            let id = id.to_owned();
            let org = org.to_owned();
            let raw = serde_json::to_string(&manifest).map_err(|_| DataError::BadParams)?;
            let audit = audit
                .map(|audit| {
                    let key = self.audit_key()?;
                    let event_id = audit
                        .event_id()
                        .map_err(|error| DataError::internal("set bindings audited", error))?;
                    Ok::<_, DataError>((audit.context().clone(), key, event_id))
                })
                .transpose()?;
            interact(pool, move |c| {
                // Reserve the writer before reading so other WAL writers cannot stale our snapshot.
                let t = c
                    .transaction_with_behavior(TransactionBehavior::Immediate)
                    .map_err(|error| DataError::internal("set bindings inner", error))?;
                apply_bindings_in_transaction(&t, &id, &org, &raw, None)?;
                // This call writes and audits the manifest even when it is unchanged.
                if let Some((context, key, event_id)) = audit {
                    let event = bindings_audit_event(&id, "success", "admin");
                    append_in_transaction(&t, &key, &event_id, &context, &event)
                        .map_err(|error| DataError::internal("append binding audit", error))?;
                }
                t.commit()
                    .map_err(|error| DataError::internal("set bindings inner", error))
            })
            .await?;
        } else {
            let mut memory = self.memory.write().await;
            let (old_org, old, _min_revision) =
                memory.bindings.get(id).cloned().unwrap_or_default();
            let removed: Vec<String> = old
                .bindings
                .iter()
                .filter(|(n, b)| old_org != org || manifest.bindings.get(*n) != Some(*b))
                .map(|(n, _)| n.clone())
                .collect();

            memory
                .snapshots
                .retain(|(a, b, _), _| a != id || !removed.contains(b));
            memory
                .events
                .retain(|(a, b, _), _| a != id || !removed.contains(b));
            // The memory store has no publication revision: keep
            // the stored entry's `min_revision` (always 0) so a
            // re-apply cannot lower it.
            memory
                .bindings
                .insert(id.into(), (org.into(), manifest, _min_revision));
        }
        Ok(())
    }
    pub(super) async fn binding_source(
        &self,
        id: &str,
        binding: &str,
        revision: Option<u64>,
    ) -> Result<(Binding, SourceConfig), DataError> {
        let (org, manifest, min_revision) = self.load_bindings(id).await?;
        reject_stale(revision, min_revision)?;
        let b = manifest
            .bindings
            .get(binding)
            .ok_or(DataError::NotFound)?
            .clone();
        let (s, enabled, _, _) = self.source_record(&b.source).await?;
        if s.org != org {
            return Err(DataError::NotFound);
        }
        if !enabled {
            return Err(DataError::Unavailable);
        }
        Ok((b, s))
    }
}

/// A viewer below the manifest's `min_revision` shows content older
/// than the bindings it would use. `None` is a pre-release shell
/// that sends no revision: no check.
fn reject_stale(revision: Option<u64>, min_revision: u64) -> Result<(), DataError> {
    if revision.is_some_and(|revision| revision < min_revision) {
        return Err(DataError::StaleRevision);
    }
    Ok(())
}

/// The audit event of a changed binding grant.
pub(crate) fn bindings_audit_event(
    artifact_id: &str,
    result: &str,
    classification: &str,
) -> AuditEvent {
    AuditEvent {
        operation: "data_bindings.update".into(),
        target_type: "artifact".into(),
        target_id: artifact_id.into(),
        result: result.into(),
        classification: classification.into(),
        revision: None,
    }
}

/// Write a manifest and report whether it differs from the stored one. The only code that does.
///
/// Producer data of a changed or removed binding is deleted; an unchanged binding keeps its
/// snapshots and events. A publication passes its revision as `min_revision`, and an unchanged
/// manifest then writes nothing. `set_data_bindings` passes `None`, which keeps the stored
/// `min_revision` and always writes the row. The caller commits, and audits in the same
/// transaction.
pub(crate) fn apply_bindings_in_transaction(
    tx: &Transaction<'_>,
    artifact_id: &str,
    org: &str,
    manifest_json: &str,
    min_revision: Option<u64>,
) -> Result<bool, DataError> {
    let failed = |error| DataError::internal("apply bindings", error);
    let parse = |raw: &str| {
        serde_json::from_str::<BindingManifest>(raw)
            .map_err(|error| DataError::internal("apply bindings", error))
    };
    let next = parse(manifest_json)?;
    let previous = tx
        .query_row(
            "SELECT org, bindings FROM artifact_data_bindings WHERE artifact_id = ?1",
            [artifact_id],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()
        .map_err(failed)?
        .map(|(previous_org, raw)| Ok::<_, DataError>((previous_org == org, parse(&raw)?)))
        .transpose()?;
    let changed = previous
        .as_ref()
        .is_none_or(|(same_org, old)| !same_org || *old != next);
    if !changed && min_revision.is_some() {
        return Ok(false);
    }
    if let Some((same_org, old)) = &previous {
        for (name, binding) in &old.bindings {
            if *same_org && next.bindings.get(name) == Some(binding) {
                continue;
            }
            for sql in [
                "DELETE FROM artifact_data_snapshots WHERE artifact_id = ?1 AND binding = ?2",
                "DELETE FROM artifact_data_events WHERE artifact_id = ?1 AND binding = ?2",
            ] {
                tx.execute(sql, (artifact_id, name)).map_err(failed)?;
            }
        }
    }
    let min_revision = min_revision
        .map(i64::try_from)
        .transpose()
        .map_err(|error| DataError::internal("apply bindings", error))?;
    tx.execute(
        "INSERT INTO artifact_data_bindings \
         (artifact_id, org, bindings, min_revision, updated_at) \
         VALUES (?1, ?2, ?3, COALESCE(?4, 0), datetime('now')) \
         ON CONFLICT(artifact_id) DO UPDATE SET org = excluded.org, \
         bindings = excluded.bindings, min_revision = COALESCE(?4, min_revision), \
         updated_at = excluded.updated_at",
        params![artifact_id, org, manifest_json, min_revision],
    )
    .map_err(failed)?;
    Ok(changed)
}
