//! The metadata-addressed async `*_for` API on `ArtifactStore`.

use super::*;

// ---------------------------------------------------------------------------
// Metadata-addressed operations
// ---------------------------------------------------------------------------

// Raw metadata operations are internal; external callers use the grant-bearing service.
impl ArtifactStore {
    /// The body half of `readArtifact(id)`
    ///
    /// # Errors
    /// Returns [`AppError::Internal`] when the blocking task fails.
    pub(crate) async fn read_body_for(
        &self,
        meta: &ArtifactMeta,
    ) -> Result<Option<ArtifactFile>, AppError> {
        let context = self.context();
        let id = meta.id.0.clone();
        self.with_read_gate(move |conn| {
            // Authorization may have resolved just before a lifecycle marker was created. Recheck
            // in the same blocking closure immediately before filesystem access.
            if load_meta(conn, &id)?.is_none() {
                return Ok(None);
            }
            // `readArtifact` refuses a reserved id before touching the filesystem.
            let Some(id) = SafeArtifactId::addressable(&id) else {
                return Ok(None);
            };
            Ok(read::read_body(&context.artifact_dir, &id))
        })
        .await
    }

    pub(crate) async fn read_artifact_page_for(
        &self,
        meta: &ArtifactMeta,
        revision: Option<u64>,
        relative_path: Option<&str>,
        offset: u64,
        limit: u64,
    ) -> Result<Option<crate::model::ArtifactFilePage>, AppError> {
        let context = self.context();
        let meta = meta.clone();
        let id = meta.id.0.clone();
        let relative_path = relative_path.map(ToOwned::to_owned);
        self.with_read_gate(move |conn| {
            if load_meta(conn, &id)?.is_none() {
                return Ok(None);
            }

            if let Some(revision) = revision {
                let Some(safe_id) = SafeArtifactId::parse(&id) else {
                    return Ok(None);
                };
                let Some(row) = load_revision(conn, &id, revision)? else {
                    return Ok(None);
                };
                return Ok(match (row.is_bundle, relative_path.as_deref()) {
                    (false, None) => read::read_file_page_at(
                        &paths::history_body_path(&context.artifact_dir, &safe_id, revision, false),
                        read::SINGLE_BODY_CONTENT_TYPE,
                        offset,
                        limit,
                    ),
                    (true, Some(relative)) => read::read_bundle_page_at(
                        &paths::history_body_path(&context.artifact_dir, &safe_id, revision, true),
                        &row.entry,
                        Some(relative),
                        offset,
                        limit,
                    ),
                    _ => None,
                });
            }

            match relative_path.as_deref() {
                None => {
                    let Some(safe_id) = SafeArtifactId::addressable(&id) else {
                        return Ok(None);
                    };
                    Ok(read::read_file_page_at(
                        &paths::single_body_path(&context.artifact_dir, &safe_id),
                        read::SINGLE_BODY_CONTENT_TYPE,
                        offset,
                        limit,
                    ))
                }
                Some(_) if !meta.is_bundle => Ok(None),
                Some(relative) => {
                    let Some(safe_id) = SafeArtifactId::parse(&id) else {
                        return Ok(None);
                    };
                    Ok(read::read_bundle_page_at(
                        &paths::bundle_dir(&context.artifact_dir, &safe_id),
                        &meta.entry,
                        Some(relative),
                        offset,
                        limit,
                    ))
                }
            }
        })
        .await
    }

    /// `readBundleFile(id, relPath)`
    ///
    /// # Errors
    /// Returns [`AppError::Internal`] when the blocking task fails.
    pub(crate) async fn read_bundle_file_for(
        &self,
        meta: &ArtifactMeta,
        relative_path: &str,
    ) -> Result<Option<ArtifactFile>, AppError> {
        let context = self.context();
        let meta = meta.clone();
        let relative_path = relative_path.to_owned();
        self.with_read_gate(move |conn| {
            if load_meta(conn, &meta.id.0)?.is_none() {
                return Ok(None);
            }
            // `readBundleFile` returns null for a single-file artifact.
            if !meta.is_bundle {
                return Ok(None);
            }
            let Some(id) = SafeArtifactId::parse(&meta.id.0) else {
                return Ok(None);
            };
            Ok(read::read_bundle_file(
                &context.artifact_dir,
                &id,
                &meta.entry,
                Some(relative_path.as_str()),
            ))
        })
        .await
    }

    /// `readHistoryArtifact` (no path) versus `readHistoryBundleFile` (a path, possibly empty,
    /// which falls back to the revision's own entry).
    ///
    /// # Errors
    /// Propagates a database failure as [`AppError::Internal`].
    pub(crate) async fn read_revision_body_for(
        &self,
        meta: &ArtifactMeta,
        revision: u64,
        relative_path: Option<&str>,
    ) -> Result<Option<ArtifactFile>, AppError> {
        let context = self.context();
        let id = meta.id.0.clone();
        let relative_path = relative_path.map(ToOwned::to_owned);
        self.with_read_gate(move |conn| {
            if load_meta(conn, &id)?.is_none() {
                return Ok(None);
            }
            let Some(safe_id) = SafeArtifactId::parse(&id) else {
                return Ok(None);
            };
            let Some(row) = load_revision(conn, &id, revision)? else {
                return Ok(None);
            };
            Ok(match relative_path {
                None if row.is_bundle => None,
                None => read::read_revision_body(&context.artifact_dir, &safe_id, revision),
                Some(_) if !row.is_bundle => None,
                Some(relative) => read::read_revision_bundle_file(
                    &context.artifact_dir,
                    &safe_id,
                    revision,
                    &row.entry,
                    Some(relative.as_str()),
                ),
            })
        })
        .await
    }

    pub(crate) async fn list_bundle_files_for(
        &self,
        meta: &ArtifactMeta,
        revision: Option<u64>,
    ) -> Result<Option<Vec<(String, u64)>>, AppError> {
        let context = self.context();
        let id = meta.id.0.clone();
        let is_bundle = meta.is_bundle;
        self.with_read_gate(move |conn| {
            if load_meta(conn, &id)?.is_none() {
                return Ok(None);
            }
            let Some(safe_id) = SafeArtifactId::parse(&id) else {
                return Ok(None);
            };
            let root = if let Some(revision) = revision {
                let Some(row) = load_revision(conn, &id, revision)? else {
                    return Ok(None);
                };
                if !row.is_bundle {
                    return Ok(None);
                }
                paths::history_body_path(&context.artifact_dir, &safe_id, revision, true)
            } else {
                if !is_bundle {
                    return Ok(None);
                }
                paths::bundle_dir(&context.artifact_dir, &safe_id)
            };
            read::list_bundle_files(&root)
        })
        .await
    }

    /// `listRevisions(id)`
    ///
    /// # Errors
    /// Propagates a database failure as [`AppError::Internal`].
    pub(crate) async fn list_revisions_for(
        &self,
        meta: &ArtifactMeta,
    ) -> Result<RevisionHistory, AppError> {
        let context = self.context();
        let meta = meta.clone();
        self.with_read_gate(move |conn| {
            if load_meta(conn, &meta.id.0)?.is_none() {
                return Err(AppError::ConcealedNotFound);
            }
            context.list_revisions_sync(conn, &meta)
        })
        .await
    }

    /// `update({ … })`
    ///
    /// # Errors
    /// [`AppError::NotFound`] (`not_found`), [`AppError::Conflict`] (`conflict`),
    /// [`AppError::Validation`] with the frozen validation message, or a propagated I/O failure.
    pub(crate) async fn update_for(
        &self,
        meta: &ArtifactMeta,
        update: ArtifactUpdate,
        audit: MutationAudit,
    ) -> Result<UpdateArtifactResult, AppError> {
        self.update_for_with_bindings(meta, update, audit, None)
            .await
    }

    /// Publish with a prepared manifest. The guard behind `prepared` is held across
    /// the lifecycle gate wait until the final transaction completes. Test-only:
    /// production publishes through the `ArtifactService` trait method.
    #[cfg(feature = "test-util")]
    pub(crate) async fn publish_for_with_bindings(
        &self,
        request: PublishArtifact,
        audit: MutationAudit,
        prepared: Option<crate::data::PreparedBindings<'_>>,
    ) -> Result<PublishedArtifact, AppError> {
        let context = self.context();
        let bindings = prepared.as_ref().map(|prepared| {
            (
                prepared.org().to_owned(),
                prepared.manifest_json().to_owned(),
            )
        });
        let published = self
            .with_write_gate(move |gate, conn| {
                context.publish_sync(gate, conn, request, audit, bindings)
            })
            .await?;
        self.schedule_preview(published.meta.clone());
        Ok(published)
    }

    /// [`update_for`] with a prepared manifest. The guard behind `prepared` is held
    /// across the lifecycle gate wait until the final transaction completes.
    pub(crate) async fn update_for_with_bindings(
        &self,
        meta: &ArtifactMeta,
        update: ArtifactUpdate,
        audit: MutationAudit,
        prepared: Option<crate::data::PreparedBindings<'_>>,
    ) -> Result<UpdateArtifactResult, AppError> {
        let context = self.context();
        let authorized = meta.clone();
        let bindings = prepared.as_ref().map(|prepared| {
            (
                prepared.org().to_owned(),
                prepared.manifest_json().to_owned(),
            )
        });
        let updated = self
            .with_write_gate(move |gate, conn| {
                context.update_locked(
                    gate,
                    conn,
                    &authorized,
                    &update,
                    &audit,
                    "artifact.update",
                    bindings,
                )
            })
            .await?;
        if updated.changed {
            self.schedule_preview(updated.meta.clone());
        }
        Ok(updated)
    }

    /// `restoreById(id, revision, …)`
    ///
    /// # Errors
    /// [`AppError::NotFound`] (`not_found` / `revision_not_found`), [`AppError::Conflict`]
    /// (`type_mismatch`), or [`AppError::Gone`] (`body_missing`).
    pub(crate) async fn restore_for(
        &self,
        meta: &ArtifactMeta,
        revision: u64,
        acting_client_id: Option<ClientId>,
        audit: MutationAudit,
    ) -> Result<RestoreArtifactResult, AppError> {
        let context = self.context();
        let id = meta.id.0.clone();
        let restored = self
            .with_write_gate(move |gate, conn| {
                context.restore_sync(gate, conn, &id, revision, acting_client_id, audit)
            })
            .await?;
        self.schedule_preview(restored.meta.clone());
        Ok(restored)
    }

    /// `removeById(id, …)`
    ///
    /// # Errors
    /// Propagates a database or filesystem failure after compensating.
    pub(crate) async fn delete_for(
        &self,
        meta: &ArtifactMeta,
        audit: MutationAudit,
    ) -> Result<bool, AppError> {
        let context = self.context();
        let id = meta.id.0.clone();
        self.with_write_gate(move |gate, conn| context.delete_sync(gate, conn, &id, audit))
            .await
    }

    /// `setCategory(id, category)`
    ///
    /// # Errors
    /// [`AppError::NotFound`] (`not_found`) or a propagated database failure.
    pub(crate) async fn set_category_for(
        &self,
        meta: &ArtifactMeta,
        category: &str,
        audit: MutationAudit,
    ) -> Result<ArtifactMeta, AppError> {
        let context = self.context();
        let id = meta.id.0.clone();
        let category = category.to_owned();
        self.with_write_gate(move |gate, conn| {
            context.set_category_sync(gate, conn, &id, &category, audit)
        })
        .await
    }

    /// `setHidden(id, hidden)`
    ///
    /// # Errors
    /// [`AppError::NotFound`] (`not_found`) or a propagated database failure.
    pub(crate) async fn set_hidden_for(
        &self,
        meta: &ArtifactMeta,
        hidden: bool,
        audit: MutationAudit,
    ) -> Result<ArtifactMeta, AppError> {
        let context = self.context();
        let id = meta.id.0.clone();
        self.with_write_gate(move |gate, conn| {
            context.set_hidden_sync(gate, conn, &id, hidden, audit)
        })
        .await
    }

    /// `moveArtifactToOrg(id, targetOrg, category)`
    ///
    /// # Errors
    /// [`AppError::NotFound`] (`not_found`) or [`AppError::Validation`] with the
    /// `Unknown organization "…".` message.
    pub(crate) async fn move_to_org_for(
        &self,
        meta: &ArtifactMeta,
        target_org: &str,
        category: Option<&str>,
        audit: MutationAudit,
    ) -> Result<ArtifactMeta, AppError> {
        let context = self.context();
        let id = meta.id.0.clone();
        let target_org = target_org.to_owned();
        let category = category.map(ToOwned::to_owned);
        self.with_write_gate(move |gate, conn| {
            context.move_to_org_sync(gate, conn, &id, &target_org, category.as_deref(), audit)
        })
        .await
    }
}
