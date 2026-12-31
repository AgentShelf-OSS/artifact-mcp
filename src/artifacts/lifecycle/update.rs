//! Update: plan, commit, and compensate an in-place artifact update.

use super::*;

/// Transactional lifecycle inputs that mirror the update durability record.
struct UpdateCommitInput<'a> {
    meta: &'a ArtifactMeta,
    expected_revision: u64,
    plan: &'a UpdatePlan,
    acting_client_id: Option<&'a ClientId>,
    starter_slug: Option<&'a str>,
    intent_id: &'a str,
    audit: &'a MutationAudit,
    operation: &'a str,
}

impl StoreContext {
    // -----------------------------------------------------------------------
    // update
    // -----------------------------------------------------------------------

    /// `update({ … })`
    ///
    /// `update.expected_revision` is already resolved by the caller: it substitutes
    /// `meta.revision` when the client omitted it, and the frozen [`ArtifactUpdate`] has no
    /// "absent" state. Restore calls this directly, under the same gate, to keep the source
    /// revision's metadata/body read and its replay as one linearized operation.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn update_locked(
        &self,
        _gate: &WriteGate<'_>,
        conn: &mut Connection,
        authorized: &ArtifactMeta,
        update: &ArtifactUpdate,
        audit: &MutationAudit,
        operation: &str,
        // A manifest prepared under the broker's write lock, as `(org, JSON)`.
        bindings: Option<(String, String)>,
    ) -> Result<UpdateArtifactResult, AppError> {
        let id = authorized.id.0.as_str();
        let Some(mut meta) = load_meta(conn, id)? else {
            return Err(AppError::NotFound("not_found".to_owned()));
        };
        let scoped_audit = audit.for_affected_tenant(&meta.org);
        let audit = &scoped_audit;
        let safe_id = SafeArtifactId::parse(id).ok_or(AppError::ConcealedNotFound)?;
        // The artifact must still live in the organization the manifest was prepared
        // for; a move between preparation and commit refuses, changing nothing.
        if let Some((prepared_org, _)) = &bindings
            && prepared_org != &meta.org.0
        {
            return Err(AppError::Conflict("conflict".to_owned()));
        }

        // `if (!Number.isInteger(g) || g < 1 || g !== meta.revision) return conflict;`
        if update.expected_revision < 1 || update.expected_revision != meta.revision {
            return Err(AppError::Conflict("conflict".to_owned()));
        }
        let starter = update.starter_slug.as_deref();
        // Moving an artifact to another organization does not advance its revision. Bind an
        // attributed republish to the key and tenant that the caller was authorized to write.
        if starter.is_some()
            && (authorized.artifact_key.is_none()
                || authorized.artifact_key != meta.artifact_key
                || authorized.org != meta.org
                || authorized.client_id != meta.client_id)
        {
            return Err(AppError::Conflict("conflict".to_owned()));
        }

        let plan = self.plan_update(&safe_id, &meta, update)?;
        if !plan.changed {
            if let Some(bindings) = bindings {
                let bindings_changed =
                    self.apply_bindings_only(conn, &mut meta, audit, &bindings, starter)?;
                return Ok(UpdateArtifactResult {
                    meta,
                    changed: false,
                    bindings_changed,
                });
            }
            if let Some(starter) =
                starter.filter(|slug| Some(*slug) != meta.starter_slug.as_deref())
            {
                record_starter_attribution(conn, &mut meta, starter)?;
            }
            return Ok(UpdateArtifactResult {
                meta,
                changed: false,
                bindings_changed: false,
            });
        }

        // Every new revision must retain a durable, immutable predecessor. Validate the live
        // body before metadata can advance: otherwise a metadata-only update could finish with
        // no restore point, and a content update could overwrite the last good body.
        self.require_current_body(&safe_id, &meta)?;

        let (intent_id, staged) = self.stage_update_body(
            conn,
            id,
            &meta,
            &safe_id,
            &plan,
            bindings.as_ref().map(|(_, json)| json.as_str()),
        )?;

        let before = MetaBefore {
            title: meta.title.clone(),
            description: meta.description.clone(),
            bytes: meta.bytes,
            entry: meta.entry.clone(),
            category: meta.category.clone(),
            body_sha256: meta.body_sha256.clone(),
            revision: meta.revision,
            updated_at: meta.updated_at.0.clone(),
            starter_slug: meta.starter_slug.clone(),
            archived_at: meta.archived_at.as_ref().map(|at| at.0.clone()),
        };

        if let Err(fault) = self.faults.check(FaultPoint::UpdateCommit) {
            let interrupt = Interrupt::from(fault);
            if interrupt.compensate {
                if let Some(path) = &staged {
                    safe_remove(path);
                }
                let _ = finish_durability_intent(conn, &intent_id);
            }
            return Err(interrupt.error);
        }

        // Commit metadata FIRST, then swap the body.
        let committed = match self.commit_update(
            conn,
            UpdateCommitInput {
                meta: &meta,
                expected_revision: update.expected_revision,
                plan: &plan,
                acting_client_id: update.acting_client_id.as_ref(),
                starter_slug: starter,
                intent_id: &intent_id,
                audit,
                operation,
            },
        ) {
            Ok(committed) => committed,
            Err(interrupt) => {
                // The intent advances to `metadata_committed` in the same transaction as the
                // guarded UPDATE. An intent that still reads `prepared` therefore proves that
                // the metadata did not advance, whatever failed: a full outbox, a busy or full
                // database, an audit reservation. Release the intent and the staged body then.
                // A retained intent conceals the artifact from every read (`load_meta`) until
                // the next startup audit.
                //
                // Retain everything when the state is anything else or cannot be read, and when
                // the fault models a crash: reconciliation owns those cases.
                let still_prepared = matches!(
                    durability_intent_state(conn, &intent_id),
                    Ok(Some(state)) if state == "prepared"
                );
                if interrupt.compensate && still_prepared {
                    if let Some(path) = &staged {
                        safe_remove(path);
                    }
                    if let Err(error) = finish_durability_intent(conn, &intent_id) {
                        tracing::warn!(
                            %error,
                            "update aborted before commit but its durability intent was not released"
                        );
                    }
                }
                return Err(interrupt.error);
            }
        };
        if !committed {
            // `if (!committed) { if (staged) safeRemove(staged); return conflict; }`
            if let Some(path) = &staged {
                safe_remove(path);
            }
            let _ = finish_durability_intent(conn, &intent_id);
            return Err(AppError::Conflict("conflict".to_owned()));
        }
        self.finish_update_body(
            conn,
            UpdateBodyFinish {
                id,
                meta: &meta,
                safe_id: &safe_id,
                staged,
                before: &before,
                audit,
                intent_id: &intent_id,
                operation,
                bindings: bindings
                    .as_ref()
                    .map(|(org, json)| (org.as_str(), json.as_str())),
            },
        )
    }

    /// Manifest-only update: no new revision, no intent. The manifest and any pending
    /// starter attribution commit in one transaction; if neither changes, nothing writes.
    fn apply_bindings_only(
        &self,
        conn: &mut Connection,
        meta: &mut ArtifactMeta,
        audit: &MutationAudit,
        bindings: &(String, String),
        starter: Option<&str>,
    ) -> Result<bool, AppError> {
        let transaction = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|error| sql_error("open bindings-only update transaction", &error))?;
        let bindings_changed = crate::data::apply_bindings_in_transaction(
            &transaction,
            &meta.id.0,
            &bindings.0,
            &bindings.1,
            Some(meta.revision),
            Some((audit.context(), self.audit_key, "success", "admin")),
        )
        .map_err(|_error| AppError::Internal)?;
        if let Some(starter) = starter.filter(|slug| Some(*slug) != meta.starter_slug.as_deref()) {
            let changes = transaction
                .execute(
                    "UPDATE artifacts SET starter_slug = ?1 \
                     WHERE id = ?2 AND client_id = ?3 AND org = ?4 AND revision = ?5 \
                     AND artifact_key = ?6",
                    params![
                        starter,
                        meta.id.0,
                        meta.client_id.0,
                        meta.org.0,
                        as_i64(meta.revision)?,
                        meta.artifact_key,
                    ],
                )
                .map_err(|error| sql_error("record starter attribution", &error))?;
            if changes != 1 {
                return Err(AppError::Conflict("conflict".to_owned()));
            }
            meta.starter_slug = Some(starter.to_owned());
        }
        transaction
            .commit()
            .map_err(|error| sql_error("commit bindings-only update transaction", &error))?;
        Ok(bindings_changed)
    }

    fn stage_update_body(
        &self,
        conn: &mut Connection,
        id: &str,
        meta: &ArtifactMeta,
        safe_id: &SafeArtifactId,
        plan: &UpdatePlan,
        bindings: Option<&str>,
    ) -> Result<(String, Option<PathBuf>), AppError> {
        let intent_id = format!("update:{id}:{}", meta.revision.saturating_add(1));
        let intent_path = self.transient_path(safe_id, TransientKind::Staging)?;
        if plan.content_changed {
            self.bare_fault(FaultPoint::UpdateStageWrite)?;
        }
        start_durability_intent(
            conn,
            &intent_id,
            id,
            "update",
            &plan.body_sha256,
            &meta.body_sha256,
            &intent_path,
            bindings,
        )?;
        if !plan.content_changed {
            return Ok((intent_id, None));
        }
        let path = intent_path;
        let result = match &plan.body {
            StagedBody::Single(html) => self.stage_single_body(
                &path,
                html,
                FaultPoint::UpdateStageFileSync,
                FaultPoint::UpdateStageDirectorySync,
            ),
            StagedBody::Bundle(files) => self.stage_bundle_files(
                &path,
                files,
                FaultPoint::UpdateStageFileSync,
                FaultPoint::UpdateStageDirectorySync,
            ),
            StagedBody::None => Ok(()),
        };
        if let Err(error) = result {
            safe_remove(&path);
            let _ = finish_durability_intent(conn, &intent_id);
            return Err(error);
        }
        Ok((intent_id, Some(path)))
    }

    fn finish_update_body(
        &self,
        conn: &mut Connection,
        finish: UpdateBodyFinish<'_>,
    ) -> Result<UpdateArtifactResult, AppError> {
        let UpdateBodyFinish {
            id,
            meta,
            safe_id,
            staged,
            before,
            audit,
            intent_id,
            operation,
            bindings,
        } = finish;
        let mut snapshot = None;
        if let Err(interrupt) = self.swap_body(safe_id, meta, staged.as_deref(), &mut snapshot) {
            if interrupt.compensate {
                self.restore_snapshot_body(snapshot.as_ref())?;
                if let Some(path) = &staged {
                    safe_remove(path);
                }
                self.revert_update(conn, meta, before)?;
                self.remove_snapshot_temporary(safe_id, meta.revision, meta.is_bundle)?;
                self.cancel_compensated_audit_intent(
                    conn,
                    audit,
                    intent_id,
                    operation,
                    id,
                    Some(meta.revision.saturating_add(1)),
                )?;
            }
            return Err(interrupt.error);
        }
        advance_durability_intent(conn, intent_id, "body_durable")?;
        self.bare_fault(FaultPoint::UpdatePrune)?;
        self.prune_history(conn, safe_id);
        let bindings_changed = self.finalize_audit_and_intent_with_bindings(
            conn,
            audit,
            intent_id,
            operation,
            id,
            Some(meta.revision.saturating_add(1)),
            bindings,
        )?;
        Ok(UpdateArtifactResult {
            meta: load_meta(conn, id)?.ok_or(AppError::Internal)?,
            changed: true,
            bindings_changed,
        })
    }

    /// Validation, digesting, and change detection — everything before the first side effect.
    fn plan_update(
        &self,
        id: &SafeArtifactId,
        meta: &ArtifactMeta,
        update: &ArtifactUpdate,
    ) -> Result<UpdatePlan, AppError> {
        let wants_single = matches!(update.content, Some(ArtifactContent::SingleHtml(_)));
        // Compatibility constraint 1: an empty file list plus an entry is an "entry only"
        // update; an empty file list on its own still reaches `files is empty`.
        let entry_only = matches!(
            &update.content,
            Some(ArtifactContent::Bundle { files, entry }) if files.is_empty() && entry.is_some()
        );
        let wants_bundle =
            matches!(update.content, Some(ArtifactContent::Bundle { .. })) && !entry_only;

        if wants_single && meta.is_bundle {
            return Err(AppError::Validation(
                "artifact is a bundle; pass files, not html".to_owned(),
            ));
        }
        if wants_bundle && !meta.is_bundle {
            return Err(AppError::Validation(
                "artifact is single-file; pass html, not files".to_owned(),
            ));
        }
        if entry_only && !meta.is_bundle {
            return Err(AppError::Validation(
                "artifact is single-file; entry only applies to bundles".to_owned(),
            ));
        }

        let next_title = update
            .title
            .as_deref()
            .map_or_else(|| meta.title.clone(), |value| normalize_title(Some(value)));
        let next_description = update.description.as_deref().map_or_else(
            || meta.description.clone(),
            |value| normalize_description(Some(value)),
        );
        let next_category = update
            .category
            .as_deref()
            .map_or_else(|| meta.category.clone(), normalize_category);

        let mut next_bytes = meta.bytes;
        let mut next_entry = meta.entry.clone();
        let mut next_body_sha256 = meta.body_sha256.clone();
        let mut body = StagedBody::None;

        match &update.content {
            Some(ArtifactContent::SingleHtml(html)) => {
                let validated = validation::validate_single_body(html, &self.limits)?;
                next_bytes = validated.bytes;
                next_body_sha256 = validated.body_sha256;
                body = StagedBody::Single(html.clone());
            }
            Some(ArtifactContent::Bundle { files, entry }) if wants_bundle => {
                let built = validation::validate_bundle(
                    files,
                    entry.as_deref(),
                    Some(&meta.entry),
                    &self.limits,
                )?;
                next_bytes = built.total_bytes;
                next_entry = built.entry.clone();
                next_body_sha256 = bundle_manifest_digest(&built.files);
                body = StagedBody::Bundle(built.files);
            }
            Some(ArtifactContent::Bundle { entry, .. }) => {
                // Entry-only: the directory stays live and is snapshotted by copy.
                let requested = entry.as_deref().unwrap_or_default();
                let selected = if requested.is_empty() {
                    Some(meta.entry.clone())
                } else {
                    sanitize_relative_path(requested)
                };
                let usable = selected.as_ref().is_some_and(|value| {
                    !value.is_empty()
                        && read::read_bundle_file(&self.artifact_dir, id, value, None).is_some()
                });
                let Some(selected) = selected.filter(|_| usable) else {
                    return Err(AppError::Validation(format!(
                        "entry \"{requested}\" is not one of the files"
                    )));
                };
                next_entry = selected;
            }
            None => {}
        }

        let content_changed = next_bytes != meta.bytes || next_body_sha256 != meta.body_sha256;
        let changed = content_changed
            || next_entry != meta.entry
            || next_title != meta.title
            || next_description != meta.description
            || next_category != meta.category;

        Ok(UpdatePlan {
            title: next_title,
            description: next_description,
            category: next_category,
            bytes: next_bytes,
            entry: next_entry,
            body_sha256: next_body_sha256,
            body: if content_changed {
                body
            } else {
                StagedBody::None
            },
            content_changed,
            changed,
        })
    }

    /// The metadata transaction: guarded UPDATE plus the OUTGOING revision row, atomically.
    ///
    /// The guard pins `client_id` and `org` to the values that `update_locked` read under the
    /// lifecycle gate. It does not compare them with the caller's earlier authorization.
    fn commit_update(
        &self,
        conn: &mut Connection,
        commit: UpdateCommitInput<'_>,
    ) -> Result<bool, Interrupt> {
        let UpdateCommitInput {
            meta,
            expected_revision,
            plan,
            acting_client_id,
            starter_slug,
            intent_id,
            audit,
            operation,
        } = commit;
        let transaction = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|error| sql_error("open update transaction", &error))?;
        let changes = transaction
            .execute(
                "UPDATE artifacts \
                 SET title = ?1, description = ?2, bytes = ?3, entry = ?4, category = ?5, \
                     body_sha256 = ?6, revision = revision + 1, updated_at = datetime('now'), \
                     starter_slug = COALESCE(?11, starter_slug), archived_at = NULL \
                 WHERE id = ?7 AND client_id = ?8 AND org = ?9 AND revision = ?10
                   AND (?11 IS NULL OR artifact_key = ?12)",
                params![
                    plan.title,
                    plan.description,
                    as_i64(plan.bytes)?,
                    plan.entry,
                    plan.category,
                    plan.body_sha256,
                    meta.id.0,
                    meta.client_id.0,
                    meta.org.0,
                    as_i64(expected_revision)?,
                    starter_slug,
                    meta.artifact_key,
                ],
            )
            .map_err(|error| sql_error("update artifact metadata", &error))?;
        if changes != 1 {
            // `if (info.changes !== 1) return false;` — dropping the transaction rolls it back.
            return Ok(false);
        }
        self.reserve_audit(
            &transaction,
            audit,
            intent_id,
            operation,
            &meta.id.0,
            Some(meta.revision.saturating_add(1)),
        )?;
        record_legacy_revision_row(&transaction, meta)?;
        let mut produced = meta.clone();
        produced.title.clone_from(&plan.title);
        produced.description.clone_from(&plan.description);
        produced.bytes = plan.bytes;
        produced.entry.clone_from(&plan.entry);
        produced.category.clone_from(&plan.category);
        produced.body_sha256.clone_from(&plan.body_sha256);
        if let Some(starter) = starter_slug {
            produced.starter_slug = Some(starter.to_owned());
        }
        produced.archived_at = None;
        produced.revision = meta.revision.saturating_add(1);
        record_revision_row(&transaction, &produced, acting_client_id)?;
        self.fanout_delivery(
            &transaction,
            &produced,
            if operation == "artifact.restore" {
                WebhookEvent::Restored
            } else {
                WebhookEvent::Updated
            },
            intent_id,
        )?;
        let changes = transaction
            .execute(
                "UPDATE artifact_durability_intents \
                 SET state = 'metadata_committed', updated_at = datetime('now') WHERE id = ?1",
                params![intent_id],
            )
            .map_err(|error| sql_error("advance update durability intent", &error))?;
        if changes != 1 {
            return Err(AppError::Internal.into());
        }
        // A fault here drops the transaction unread, which is exactly what a crash before COMMIT
        // leaves behind. The caller compensates only for the in-process flavour.
        self.faults
            .check(FaultPoint::UpdateCommitTransaction)
            .map_err(Interrupt::from)?;
        transaction
            .commit()
            .map_err(|error| sql_error("commit update transaction", &error))?;
        Ok(true)
    }
}

/// Apply attribution when the publish plan needs no new revision or body.
fn record_starter_attribution(
    conn: &Connection,
    meta: &mut ArtifactMeta,
    starter: &str,
) -> Result<(), AppError> {
    let changes = conn
        .execute(
            "UPDATE artifacts SET starter_slug = ?1 \
             WHERE id = ?2 AND client_id = ?3 AND org = ?4 AND revision = ?5 AND artifact_key = ?6",
            params![
                starter,
                meta.id.0,
                meta.client_id.0,
                meta.org.0,
                as_i64(meta.revision)?,
                meta.artifact_key,
            ],
        )
        .map_err(|error| sql_error("record starter attribution", &error))?;
    if changes != 1 {
        return Err(AppError::Conflict("conflict".to_owned()));
    }
    meta.starter_slug = Some(starter.to_owned());
    Ok(())
}

struct UpdateBodyFinish<'a> {
    id: &'a str,
    meta: &'a ArtifactMeta,
    safe_id: &'a SafeArtifactId,
    staged: Option<PathBuf>,
    before: &'a MetaBefore,
    audit: &'a MutationAudit,
    intent_id: &'a str,
    operation: &'a str,
    bindings: Option<(&'a str, &'a str)>,
}
