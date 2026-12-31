//! Per-artifact binding manifests.
use super::DataError;
use super::{Binding, BindingManifest, DataBroker, SourceConfig, validate::validate_bindings};
use crate::{
    data::error::interact,
    security::audit::{AuditContext, AuditEvent, MutationAudit, append_in_transaction},
};
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};

/// A binding manifest validated against the current sources, holding the broker's write lock.
///
/// The lifecycle store accepts only this type, so an unchecked manifest cannot reach it.
/// The guard must stay alive until the final lifecycle transaction commits or the call
/// fails: it locks out other binding, source, and producer writes for the whole
/// publication. The serialized manifest is what the durability intent stores, so
/// recovery applies exactly what was validated here without re-checking sources.
pub struct PreparedBindings<'a> {
    _guard: tokio::sync::MutexGuard<'a, ()>,
    org: String,
    manifest_json: String,
}

impl PreparedBindings<'_> {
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

impl std::fmt::Debug for PreparedBindings<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreparedBindings")
            .field("org", &self.org)
            .finish_non_exhaustive()
    }
}

impl DataBroker {
    pub(super) async fn load_bindings(
        &self,
        id: &str,
    ) -> Result<(String, BindingManifest), DataError> {
        if let Some(pool) = &self.pool {
            let id = id.to_owned();
            let row=interact(pool,move|c| c.query_row("SELECT b.org,b.bindings,a.org FROM artifact_data_bindings b JOIN artifacts a ON a.id=b.artifact_id WHERE b.artifact_id=?1",[id],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?))).optional().map_err(|error| DataError::internal("load bindings", error))).await?;
            let Some((org, raw, current)) = row else {
                return Ok((String::new(), BindingManifest::default()));
            };
            if org != current {
                return Err(DataError::NotFound);
            }
            let manifest: BindingManifest = serde_json::from_str(&raw)
                .map_err(|error| DataError::internal("load bindings", error))?;
            return Ok((org, manifest));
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
    pub async fn try_bindings(&self, id: &str) -> Result<BindingManifest, DataError> {
        let (org, m) = self.load_bindings(id).await?;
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
    pub async fn prepare_bindings<'a>(
        &'a self,
        org: &str,
        manifest: BindingManifest,
    ) -> Result<PreparedBindings<'a>, DataError> {
        if self.pool.is_none() {
            return Err(DataError::Unavailable);
        }
        let guard = self.writes.lock().await;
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
                    Ok::<_, DataError>((audit.context().clone(), key))
                })
                .transpose()?;
            interact(pool, move |c| {
                // Reserve the writer before reading so other WAL writers cannot stale our snapshot.
                let t = c
                    .transaction_with_behavior(TransactionBehavior::Immediate)
                    .map_err(|error| DataError::internal("set bindings inner", error))?;
                let result = apply_bindings_in_transaction(
                    &t,
                    &id,
                    &org,
                    &raw,
                    None,
                    audit
                        .as_ref()
                        .map(|(context, key)| (context, *key, "success", "admin")),
                );
                if result.is_ok() {
                    t.commit()
                        .map_err(|error| DataError::internal("set bindings inner", error))?;
                }
                result.map(|_| ())
            })
            .await?;
        } else {
            let mut memory = self.memory.write().await;
            let (old_org, old) = memory.bindings.get(id).cloned().unwrap_or_default();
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
            memory.bindings.insert(id.into(), (org.into(), manifest));
        }
        Ok(())
    }
    pub(super) async fn binding_source(
        &self,
        id: &str,
        binding: &str,
    ) -> Result<(Binding, SourceConfig), DataError> {
        let (org, manifest) = self.load_bindings(id).await?;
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

/// The one transaction body that writes a manifest. `set_data_bindings`, the final
/// lifecycle transaction, and startup recovery all call it; there is no second copy.
///
/// It deletes producer data only for bindings whose definition changed or that were
/// removed (an unchanged binding keeps its snapshots and events), writes the row, and
/// appends one `data_bindings.update` audit event when `audit` is given and the
/// manifest changed. `min_revision` is set only when the caller passes one (a combined
/// publication that changed the manifest); `None` leaves the column untouched, so
/// `set_data_bindings` never raises it. Returns whether the manifest changed; an
/// unchanged manifest writes nothing. The caller commits (or rolls back) the
/// transaction.
pub(crate) fn apply_bindings_in_transaction(
    tx: &Transaction<'_>,
    artifact_id: &str,
    org: &str,
    manifest_json: &str,
    min_revision: Option<u64>,
    audit: Option<(&AuditContext, [u8; 32], &str, &str)>,
) -> Result<bool, DataError> {
    let next: BindingManifest = serde_json::from_str(manifest_json)
        .map_err(|error| DataError::internal("apply bindings", error))?;
    let previous = tx
        .query_row(
            "SELECT org, bindings FROM artifact_data_bindings WHERE artifact_id = ?1",
            [artifact_id],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()
        .map_err(|error| DataError::internal("apply bindings", error))?;
    let changed = match &previous {
        None => true,
        Some((previous_org, previous_raw)) => {
            previous_org != org
                || serde_json::from_str::<BindingManifest>(previous_raw)
                    .map_err(|error| DataError::internal("apply bindings", error))?
                    != next
        }
    };
    if !changed {
        return Ok(false);
    }
    if let Some((previous_org, previous_raw)) = &previous {
        let old: BindingManifest = serde_json::from_str(previous_raw)
            .map_err(|error| DataError::internal("apply bindings", error))?;
        let removed: Vec<&String> = old
            .bindings
            .iter()
            .filter(|(name, binding)| {
                previous_org != org || next.bindings.get(*name) != Some(*binding)
            })
            .map(|(name, _)| name)
            .collect();
        for binding in removed {
            tx.execute(
                "DELETE FROM artifact_data_snapshots WHERE artifact_id = ?1 AND binding = ?2",
                (artifact_id, binding),
            )
            .map_err(|error| DataError::internal("apply bindings", error))?;
            tx.execute(
                "DELETE FROM artifact_data_events WHERE artifact_id = ?1 AND binding = ?2",
                (artifact_id, binding),
            )
            .map_err(|error| DataError::internal("apply bindings", error))?;
        }
    }
    if let Some(revision) = min_revision {
        tx.execute(
            "INSERT INTO artifact_data_bindings \
             (artifact_id, org, bindings, min_revision, updated_at) \
             VALUES (?1, ?2, ?3, ?4, datetime('now')) \
             ON CONFLICT(artifact_id) DO UPDATE SET org = excluded.org, \
             bindings = excluded.bindings, min_revision = excluded.min_revision, \
             updated_at = excluded.updated_at",
            params![
                artifact_id,
                org,
                manifest_json,
                i64::try_from(revision)
                    .map_err(|error| DataError::internal("apply bindings", error))?
            ],
        )
        .map_err(|error| DataError::internal("apply bindings", error))?;
    } else {
        tx.execute(
            "INSERT INTO artifact_data_bindings(artifact_id, org, bindings, updated_at) \
             VALUES(?1, ?2, ?3, datetime('now')) ON CONFLICT(artifact_id) DO UPDATE \
             SET org = excluded.org, bindings = excluded.bindings, \
             updated_at = excluded.updated_at",
            params![artifact_id, org, manifest_json],
        )
        .map_err(|error| DataError::internal("apply bindings", error))?;
    }
    if let Some((context, key, result, classification)) = audit {
        let mut random = [0_u8; 16];
        getrandom::fill(&mut random)
            .map_err(|error| DataError::internal("apply bindings", error))?;
        let event = AuditEvent {
            operation: "data_bindings.update".into(),
            target_type: "artifact".into(),
            target_id: artifact_id.to_owned(),
            result: result.to_owned(),
            classification: classification.to_owned(),
            revision: None,
        };
        append_in_transaction(
            tx,
            &key,
            &format!("bindings-{}", hex::encode(random)),
            context,
            &event,
        )
        .map_err(|error| DataError::internal("append binding audit", error))?;
    }
    Ok(true)
}
