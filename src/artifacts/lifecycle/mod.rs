//! Artifact publish, update, restore, and delete lifecycle.
//!
//! This is the cross-resource unit: every mutation touches SQLite *and* the filesystem, and no transaction can span both. ADR-0002 (`docs/adr/0002-sqlite-filesystem-artifact-lifecycle.md`) fixes the orderings that make each interruption recoverable. The table below is the contract this module preserves.
//!
//! | Operation | Ordered steps |
//! |---|---|
//! | publish | write staging body → insert row → rename staging into place |
//! | publish compensation | delete row (if inserted) → remove staging → remove final |
//! | update | validate+digest → *no-op returns without a revision* → stage body → **commit metadata** → snapshot outgoing body → swap staged body → prune history |
//! | update compensation | restore snapshot body → remove staging → delete revision row + revert metadata |
//! | restore | read revision row → read history body → replay through `update` as a NEW revision |
//! | delete | move body to trash → delete row → remove trash → remove history |
//! | delete compensation | move the body back out of trash |
//! | move/re-tenant | one transaction with `defer_foreign_keys` → artifact, feedback, revisions, views, then revoke shares |
//!
//! The single most important choice is **commit-then-swap** in `update`: a crash between the metadata commit and the body swap leaves committed metadata, the *old* body still installed, and the *new* body in staging — a state [`crate::artifacts::reconciliation::audit_storage`] repairs by digest. The reverse ordering (swap inside the transaction) would roll metadata back while keeping the new file, and startup would then delete the only copy of the old body.
//!
//! # Blocking discipline
//!
//! Every method is one synchronous closure handed to [`crate::persistence::db::interact`], which
//! runs it on `spawn_blocking` with an exclusive pooled connection that is dropped before the
//! future resolves. SQL and the filesystem work it coordinates happen inside that single closure,
//! so no connection or transaction is ever held across an `.await`.
//!
//! # Injected failpoints
//!
//! Compensation ordering is only trustworthy if it is exercised. [`FaultInjector`] makes every
//! write, transaction, rename, snapshot, delete, and compensation step individually failable, in
//! two flavours: [`InjectedFault::Error`] (an in-process failure, which compensates) and
//! [`InjectedFault::Crash`] (the process died here, so nothing compensates and startup
//! reconciliation has to repair it). Production composes [`NoFaults`].
//!
//! # Compatibility constraints
//!
//! 1. **`ArtifactUpdate` encodes an entry-only bundle update with an empty file list.** The frozen model has a single `content: Option<ArtifactContent>`, so this module reads `Bundle { files: [], entry: Some(_) }` as the entry-only update and `Bundle { files: [], entry: None }` as `files is empty`. An explicit empty file map plus an entry therefore succeeds here. MCP arguments must be mapped accordingly.
//! 2. **A bundle path that sanitizes to a trailing separator is an I/O failure, not a validated rejection.** `sanitize_relative_path("a/b/")` returns `"a/b/"`. File writing must fail with `EISDIR`; `Path::join` would silently drop the separator and create a *file*. `StoreContext::stage_bundle_files` refuses such a name to preserve the file-write failure contract. Rejecting the name during sanitization would change that contract.
//! 3. **Lifecycle failures carry a frozen `reason` token as their message** (`not_found`, `conflict`, `revision_not_found`, `type_mismatch`, `body_missing`). The HTTP restore route returns that token verbatim while the MCP tool renders a friendly sentence, so the token is the only shape both consumers can derive theirs from. The `AppError` variant encodes the corresponding HTTP status.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

use crate::config::{AppConfig, Clock, IdSource, StorageLimits, SystemClock};
use crate::data::{PreparedBindings, apply_bindings_in_transaction, bindings_audit_event};
use crate::error::AppError;
use crate::integrations::delivery_envelope::{
    DeliveryEnvelopeV1, DeliveryPreviewReferenceV1, stable_delivery_event_id,
};
use crate::model::{
    ArchiveAction, ArtifactContent, ArtifactFile, ArtifactId, ArtifactMeta, ArtifactRevision,
    ArtifactUpdate, ClientId, DigestBackfillReport, NotificationPayload, OrgArtifacts, OrgId,
    PublishArtifact, PublishedArtifact, PublisherIdentity, RestoreArtifactResult, RevisionHistory,
    StorageAuditReport, Timestamp, UpdateArtifactResult, WebhookEvent,
};
use crate::persistence::db::{self, DbPool};
use crate::persistence::{outbox, outbox_fanout};
use crate::ports::{ArtifactService, BoxFuture};
use crate::security::access::AuthorizedArtifact;
use crate::security::audit::{
    AuditEvent, MutationAudit, append_in_transaction, delete_pending_receipt_in_transaction,
    finalize_receipt_in_transaction, initialize_head, parse_hmac_key,
    reserve_receipt_in_transaction, verify, verify_pending_receipt_in_transaction,
};

use super::digest::{body_digest_at_path, bundle_manifest_digest};
use super::durable;
use super::paths::{self, SafeArtifactId, TransientKind};
use super::read;
use super::reconciliation;
use super::tidy;
use super::validation::{
    self, ValidatedBundle, is_reserved_artifact_id, js_trim, sanitize_relative_path,
};

mod api;
mod body_swap;
mod context;
mod faults;
mod fs;
mod metadata;
mod normalize;
mod org_move;
mod publish;
mod service;
mod sql;
mod trash;
mod update;

#[cfg(feature = "test-util")]
pub mod testing;

pub use faults::{FaultInjector, FaultPoint, InjectedFault, NoFaults, ScriptedFaults};
pub(crate) use fs::{copy_recursive, io_failure, path_exists, rename, safe_remove};
pub use normalize::normalize_category;
pub use sql::ARTIFACT_KEY_TAKEN;
pub(crate) use sql::sql_error;

use faults::Interrupt;
use normalize::*;
use sql::*;

// ---------------------------------------------------------------------------
// Store
// ---------------------------------------------------------------------------

/// Everything a lifecycle closure needs, owned so it can move into `spawn_blocking`.
#[derive(Debug)]
pub struct StoreContext {
    artifact_dir: PathBuf,
    delivery_base_url: String,
    limits: StorageLimits,
    ids: Arc<dyn IdSource>,
    faults: Arc<dyn FaultInjector>,
    // Non-optional: a configured writer must never silently become an unaudited writer.
    audit_key: [u8; 32],
    /// Linearizes body/history reads against lifecycle mutations. Authorization remains at the
    /// route boundary; this lock only ensures an already-authorized read cannot interleave a
    /// ready-to-pending transition and then touch a different body generation.
    ///
    /// Lock order: this gate first, then a pooled connection. The gate is process-wide and a
    /// write can hold it for the length of a staged write and its `fsync`s. A caller that held a
    /// connection while it waited here would pin one of the few pooled connections for that
    /// time, and a handful of waiting readers would leave none for the rest of the application.
    /// Only [`ArtifactStore::with_read_gate`] and [`ArtifactStore::with_write_gate`] take it.
    lifecycle_gate: RwLock<()>,
}

/// Proof that the caller holds the lifecycle gate for writing.
///
/// Every mutating `*_sync` function takes one, and only [`ArtifactStore::with_write_gate`] makes
/// one, so a mutation that skips the gate does not compile.
pub(super) struct WriteGate<'a> {
    _guard: std::sync::RwLockWriteGuard<'a, ()>,
}

/// The SQLite + filesystem [`ArtifactService`], mirroring `createArtifactStore`.
///
/// Raw metadata does not grant external callers access to artifact bodies.
///
/// ```compile_fail
/// use artifact_mcp::artifacts::lifecycle::ArtifactStore;
/// use artifact_mcp::model::ArtifactMeta;
/// async fn bypass(store: &ArtifactStore, meta: &ArtifactMeta) {
///     let _ = store.read_body_for(meta).await;
/// }
/// ```
#[derive(Debug, Clone)]
pub struct ArtifactStore {
    pool: DbPool,
    context: Arc<StoreContext>,
    preview_scheduler: Option<Arc<dyn PostCommitPreviewScheduler>>,
}

/// Schedules persistent gallery-thumbnail preparation after a successful lifecycle commit.
///
/// This is deliberately separate from provider delivery: no subscriber lookup, webhook secret,
/// or network send can determine whether an uploaded artifact receives its gallery preview.
pub trait PostCommitPreviewScheduler: Send + Sync + fmt::Debug {
    /// Must return immediately after bounded queue admission; it must not read a body or render
    /// while the mutation is completing.
    fn schedule(&self, store: ArtifactStore, meta: ArtifactMeta);
}

impl ArtifactStore {
    /// Compatibility constructor for direct adapters. Production construction receives the
    /// configured public base URL through the configuration constructor.
    #[must_use]
    pub fn new(
        pool: DbPool,
        artifact_dir: PathBuf,
        limits: StorageLimits,
        ids: Arc<dyn IdSource>,
        audit_key: [u8; 32],
    ) -> Self {
        Self::new_for_test(pool, artifact_dir, limits, ids, audit_key)
    }

    /// Create the artifact directory and any missing parents during store
    /// construction.
    #[must_use]
    pub fn new_for_test(
        pool: DbPool,
        artifact_dir: PathBuf,
        limits: StorageLimits,
        ids: Arc<dyn IdSource>,
        audit_key: [u8; 32],
    ) -> Self {
        Self::with_faults_for_test(
            pool,
            artifact_dir,
            limits,
            ids,
            Arc::new(NoFaults),
            audit_key,
        )
    }

    /// The failpoint-aware constructor used by the crash matrix.
    #[must_use]
    pub fn with_faults_for_test(
        pool: DbPool,
        artifact_dir: PathBuf,
        limits: StorageLimits,
        ids: Arc<dyn IdSource>,
        faults: Arc<dyn FaultInjector>,
        audit_key: [u8; 32],
    ) -> Self {
        Self::with_delivery_base_url(
            pool,
            artifact_dir,
            limits,
            ids,
            faults,
            audit_key,
            "https://artifact.test".to_owned(),
        )
    }

    /// Compatibility failpoint constructor. It remains an explicit test seam.
    #[must_use]
    pub fn with_faults(
        pool: DbPool,
        artifact_dir: PathBuf,
        limits: StorageLimits,
        ids: Arc<dyn IdSource>,
        faults: Arc<dyn FaultInjector>,
        audit_key: [u8; 32],
    ) -> Self {
        Self::with_faults_for_test(pool, artifact_dir, limits, ids, faults, audit_key)
    }

    fn with_delivery_base_url(
        pool: DbPool,
        artifact_dir: PathBuf,
        limits: StorageLimits,
        ids: Arc<dyn IdSource>,
        faults: Arc<dyn FaultInjector>,
        audit_key: [u8; 32],
        delivery_base_url: String,
    ) -> Self {
        // Best effort: a store over an unwritable directory fails per
        // operation rather than at construction.
        let _ = std::fs::create_dir_all(&artifact_dir);
        Self {
            pool,
            context: Arc::new(StoreContext {
                artifact_dir,
                delivery_base_url,
                limits,
                ids,
                faults,
                audit_key,
                lifecycle_gate: RwLock::new(()),
            }),
            preview_scheduler: None,
        }
    }

    /// Compose the store from the validated application configuration.
    pub fn from_config(
        pool: DbPool,
        config: &AppConfig,
        ids: Arc<dyn IdSource>,
    ) -> Result<Self, AppError> {
        let encoded = config.audit_ledger_hmac_key.as_ref().ok_or_else(|| {
            AppError::Validation(
                "AUDIT_LEDGER_HMAC_KEY is required; refusing to start without a tamper-evident audit ledger"
                    .to_owned(),
            )
        })?;
        let store = Self::with_delivery_base_url(
            pool,
            config.artifact_dir(),
            config.storage,
            ids,
            Arc::new(NoFaults),
            parse_hmac_key(encoded.expose())?,
            config.public_base_url.clone(),
        );
        // Validate the anchor before startup reconciliation can perform any recovery mutation.
        // `initialize_head` seals a pristine migration head exactly once; any pre-existing
        // wrong key, rollback, or altered event fails closed.
        let conn = db::checkout(&store.pool)?;
        initialize_head(&conn, &store.context.audit_key)?;
        if !verify(&conn, &store.context.audit_key)? {
            crate::observability::record_global_security_signal("integrity_failure");
            return Err(AppError::Validation(
                "security audit ledger integrity verification failed; refusing to start".to_owned(),
            ));
        }
        Ok(store)
    }

    /// The directory every body path is derived from.
    #[must_use]
    pub fn artifact_dir(&self) -> &Path {
        &self.context.artifact_dir
    }

    /// Adds a production-only post-commit thumbnail scheduler. Test constructors deliberately
    /// leave this unset, so lifecycle tests remain inert unless they opt in explicitly.
    #[must_use]
    pub fn with_post_commit_preview_scheduler(
        mut self,
        preview_scheduler: Arc<dyn PostCommitPreviewScheduler>,
    ) -> Self {
        self.preview_scheduler = Some(preview_scheduler);
        self
    }

    fn context(&self) -> Arc<StoreContext> {
        Arc::clone(&self.context)
    }

    /// Run blocking read work with the lifecycle gate held for reading.
    ///
    /// The gate is taken before the connection is checked out; see the lock order on
    /// `StoreContext::lifecycle_gate`.
    async fn with_read_gate<T, F>(&self, work: F) -> Result<T, AppError>
    where
        F: FnOnce(&mut Connection) -> Result<T, AppError> + Send + 'static,
        T: Send + 'static,
    {
        let context = self.context();
        let pool = self.pool.clone();
        db::run_blocking(move || {
            let _gate = context.lifecycle_gate.read().map_err(|error| {
                crate::error::internal("lock artifact lifecycle for read", error)
            })?;
            let mut conn = db::checkout(&pool)?;
            work(&mut conn)
        })
        .await
    }

    /// Run a blocking lifecycle mutation with the lifecycle gate held for writing.
    ///
    /// The gate is taken before the connection is checked out; see the lock order on
    /// `StoreContext::lifecycle_gate`. The closure receives the [`WriteGate`] that the mutating
    /// `*_sync` functions require.
    async fn with_write_gate<T, F>(&self, work: F) -> Result<T, AppError>
    where
        F: FnOnce(&WriteGate<'_>, &mut Connection) -> Result<T, AppError> + Send + 'static,
        T: Send + 'static,
    {
        let context = self.context();
        let pool = self.pool.clone();
        db::run_blocking(move || {
            let gate = WriteGate {
                _guard: context.lifecycle_gate.write().map_err(|error| {
                    crate::error::internal("lock artifact lifecycle for write", error)
                })?,
            };
            let mut conn = db::checkout(&pool)?;
            work(&gate, &mut conn)
        })
        .await
    }

    fn schedule_preview(&self, meta: ArtifactMeta) {
        if let Some(scheduler) = &self.preview_scheduler {
            scheduler.schedule(self.clone(), meta);
        }
    }
}

/// Staged state for `publish`'s compensation.
#[derive(Debug)]
struct PublishState {
    inserted: bool,
    final_durable: bool,
}

/// The body relocation `delete` may have to undo.
#[derive(Debug)]
struct MovedBody {
    source: PathBuf,
    trash: PathBuf,
}

/// The outgoing body a successful `update` parked in `.history`.
#[derive(Debug)]
struct BodySnapshot {
    source: PathBuf,
    destination: PathBuf,
    moved: bool,
}

/// The pre-update metadata `update` reverts to when the swap fails.
#[derive(Debug, Clone)]
struct MetaBefore {
    title: String,
    description: String,
    bytes: u64,
    entry: String,
    category: String,
    body_sha256: String,
    revision: u64,
    updated_at: String,
    starter_slug: Option<String>,
    archived_at: Option<String>,
}

/// Everything `publish_attempt` needs about the body it is installing.
struct PublishPlan<'a> {
    id: &'a SafeArtifactId,
    staging: &'a Path,
    final_path: &'a Path,
    bytes: u64,
    body_sha256: &'a str,
    is_bundle: bool,
    entry: &'a str,
    single: Option<&'a str>,
    bundle: Option<&'a ValidatedBundle>,
}

/// The replacement body an update stages, if any.
#[derive(Debug)]
enum StagedBody {
    None,
    Single(String),
    Bundle(Vec<(String, String)>),
}

/// The resolved shape of an update, computed before any side effect.
#[derive(Debug)]
struct UpdatePlan {
    title: String,
    description: String,
    category: String,
    bytes: u64,
    entry: String,
    body_sha256: String,
    body: StagedBody,
    content_changed: bool,
    changed: bool,
}
