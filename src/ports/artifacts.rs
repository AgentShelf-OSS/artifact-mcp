//! Owned by U01 (sol) — artifact lifecycle and authorized-read contract.

use std::{collections::BTreeMap, sync::Arc};

use super::{BoxFuture, PreviewService};
use crate::{
    error::AppError,
    model::{
        ArchiveAction, ArtifactFile, ArtifactFilePage, ArtifactId, ArtifactMeta, ArtifactUpdate,
        ClientId, DigestBackfillReport, OrgArtifacts, OrgId, PublishArtifact, PublishedArtifact,
        PublisherIdentity, RestoreArtifactResult, RevisionHistory, Role, StorageAuditReport,
        Timestamp, UpdateArtifactResult,
    },
    security::{access::AuthorizedArtifact, audit::MutationAudit},
};

pub type BundleFileListing = Vec<(String, u64)>;

/// One resolved visibility scope for `list_artifacts`, decided once by the caller
/// from its credentials. Paging re-derives the same scope on every page; a cursor
/// never carries it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ArtifactListScope {
    /// Every artifact of one organization, whoever published it.
    Org(OrgId),
    /// One publisher's artifacts. `org: None` is an administrator API key, whose
    /// client-wide rows are not org-filtered.
    Publisher {
        client_id: ClientId,
        org: Option<OrgId>,
    },
    /// Every artifact, for a built-in administrator grant.
    All,
}

/// The position of the last row of a `list_artifacts` page: its `created_at` and
/// `id`, plus whether it was archived. Rows are ordered current first, then
/// archived, each newest first with `id` descending as the tie-break.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArtifactPageCursor {
    pub archived: bool,
    pub created_at: Timestamp,
    pub id: String,
}

pub trait ArtifactService: Send + Sync {
    /// Load only tenant and display metadata. Body/history/subordinate reads require a grant.
    fn find_meta<'a>(
        &'a self,
        id: &'a ArtifactId,
    ) -> BoxFuture<'a, Result<Option<ArtifactMeta>, AppError>>;

    /// Resolve a ready artifact by its per-organization key (ADR-0015). Callers must still apply
    /// the publisher write policy before using the result. Adapters without key support report
    /// no match.
    fn find_meta_by_key<'a>(
        &'a self,
        _org: &'a OrgId,
        _artifact_key: &'a str,
    ) -> BoxFuture<'a, Result<Option<ArtifactMeta>, AppError>> {
        Box::pin(async { Ok(None) })
    }

    fn publish(
        &self,
        request: PublishArtifact,
        audit: MutationAudit,
    ) -> BoxFuture<'_, Result<PublishedArtifact, AppError>>;

    fn list_for_publisher<'a>(
        &'a self,
        publisher: &'a PublisherIdentity,
    ) -> BoxFuture<'a, Result<Vec<ArtifactMeta>, AppError>>;

    /// One keyset page of a scope, at most `fetch` rows after `after` (the last
    /// row of the previous page). Current rows come first, then archived rows
    /// when `include_archived`, each newest first with `id` descending breaking
    /// ties. Fetching one row beyond the page size lets the caller tell whether
    /// another page exists.
    fn list_artifacts_page<'a>(
        &'a self,
        scope: &'a ArtifactListScope,
        include_archived: bool,
        after: Option<&'a ArtifactPageCursor>,
        fetch: usize,
    ) -> BoxFuture<'a, Result<Vec<ArtifactMeta>, AppError>> {
        // Default for fakes: reuse the unpaged listings, then apply the same
        // ordering and keyset predicate in memory. Production stores override
        // this with a SQL keyset query.
        let scope = scope.clone();
        Box::pin(async move {
            let mut rows = match &scope {
                ArtifactListScope::Org(org) => self.list_org_artifacts(org, true).await?,
                ArtifactListScope::All => self
                    .list_all_grouped_by_org(true)
                    .await?
                    .into_iter()
                    .flat_map(|group| group.items)
                    .collect(),
                ArtifactListScope::Publisher { client_id, org } => {
                    let identity = PublisherIdentity {
                        client_id: client_id.clone(),
                        org: org.clone().unwrap_or_else(|| OrgId("admin".to_owned())),
                        label: String::new(),
                        role: Role::Author,
                        scopes: None,
                    };
                    self.list_for_publisher(&identity).await?
                }
            };
            rows.retain(|row| include_archived || row.archived_at.is_none());
            rows.sort_by(|a, b| {
                a.archived_at
                    .is_some()
                    .cmp(&b.archived_at.is_some())
                    .then_with(|| b.created_at.0.cmp(&a.created_at.0))
                    .then_with(|| b.id.0.cmp(&a.id.0))
            });
            if let Some(after) = after {
                rows.retain(|row| {
                    let strictly_after = row.created_at.0 < after.created_at.0
                        || (row.created_at.0 == after.created_at.0 && row.id.0 < after.id);
                    if after.archived {
                        row.archived_at.is_some() && strictly_after
                    } else if row.archived_at.is_some() {
                        include_archived
                    } else {
                        strictly_after
                    }
                });
            }
            rows.truncate(fetch);
            Ok(rows)
        })
    }

    /// Archived rows in the whole scope, for a paged answer's `archived_count`.
    fn count_archived_artifacts<'a>(
        &'a self,
        scope: &'a ArtifactListScope,
    ) -> BoxFuture<'a, Result<u64, AppError>> {
        let scope = scope.clone();
        Box::pin(async move {
            let rows = self
                .list_artifacts_page(&scope, true, None, usize::MAX)
                .await?;
            Ok(rows
                .into_iter()
                .filter(|row| row.archived_at.is_some())
                .count() as u64)
        })
    }

    fn list_org_artifacts<'a>(
        &'a self,
        org: &'a OrgId,
        include_hidden: bool,
    ) -> BoxFuture<'a, Result<Vec<ArtifactMeta>, AppError>>;

    fn list_all_grouped_by_org(
        &self,
        include_hidden: bool,
    ) -> BoxFuture<'_, Result<Vec<OrgArtifacts>, AppError>>;

    /// Either the library or, with `archived`, the archive. The two never mix.
    fn list_org_ids<'a>(
        &'a self,
        org: &'a OrgId,
        include_hidden: bool,
        archived: bool,
    ) -> BoxFuture<'a, Result<Vec<ArtifactId>, AppError>>;

    fn read_body<'a>(
        &'a self,
        artifact: &'a AuthorizedArtifact,
    ) -> BoxFuture<'a, Result<Option<ArtifactFile>, AppError>>;

    /// Read a bounded UTF-8-safe page from a current or retained single-file body or bundle
    /// member. Production adapters override this to avoid loading the full body.
    fn read_artifact_page<'a>(
        &'a self,
        artifact: &'a AuthorizedArtifact,
        revision: Option<u64>,
        relative_path: Option<&'a str>,
        offset: u64,
        limit: u64,
    ) -> BoxFuture<'a, Result<Option<ArtifactFilePage>, AppError>> {
        Box::pin(async move {
            let file = match revision {
                Some(revision) => {
                    self.read_revision_body(artifact, revision, relative_path)
                        .await?
                }
                None => match relative_path {
                    Some(path) => self.read_bundle_file(artifact, path).await?,
                    None => self.read_body(artifact).await?,
                },
            };
            Ok(file.map(|file| ArtifactFilePage::from_file(file, offset, limit)))
        })
    }

    /// Recheck readiness and read a digest-addressed preview under one lifecycle read guard.
    fn read_current_thumbnail<'a>(
        &'a self,
        artifact: &'a AuthorizedArtifact,
        digest: &'a str,
        variant: crate::ports::integrations::ThumbnailVariant,
        previews: Arc<dyn PreviewService>,
    ) -> BoxFuture<'a, Result<Option<Vec<u8>>, AppError>> {
        // Deterministic test adapters do not own a filesystem lifecycle gate. Production
        // ArtifactStore overrides this with the linearized implementation above.
        let meta = artifact.meta().clone();
        let digest = digest.to_owned();
        Box::pin(async move {
            if meta.body_sha256 != digest {
                return Ok(None);
            }
            previews.read_thumbnail_sync(&meta, &digest, variant)
        })
    }

    fn read_bundle_file<'a>(
        &'a self,
        artifact: &'a AuthorizedArtifact,
        relative_path: &'a str,
    ) -> BoxFuture<'a, Result<Option<ArtifactFile>, AppError>>;

    fn read_revision_body<'a>(
        &'a self,
        artifact: &'a AuthorizedArtifact,
        revision: u64,
        relative_path: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Option<ArtifactFile>, AppError>>;

    /// List relative paths and byte sizes for a current or retained bundle snapshot.
    fn list_bundle_files<'a>(
        &'a self,
        artifact: &'a AuthorizedArtifact,
        revision: Option<u64>,
    ) -> BoxFuture<'a, Result<Option<BundleFileListing>, AppError>>;

    fn list_revisions<'a>(
        &'a self,
        artifact: &'a AuthorizedArtifact,
    ) -> BoxFuture<'a, Result<RevisionHistory, AppError>>;

    fn update(
        &self,
        artifact: AuthorizedArtifact,
        update: ArtifactUpdate,
        audit: MutationAudit,
    ) -> BoxFuture<'_, Result<UpdateArtifactResult, AppError>>;

    fn restore(
        &self,
        artifact: AuthorizedArtifact,
        revision: u64,
        acting_client_id: Option<ClientId>,
        audit: MutationAudit,
    ) -> BoxFuture<'_, Result<RestoreArtifactResult, AppError>>;

    fn delete(
        &self,
        artifact: AuthorizedArtifact,
        audit: MutationAudit,
    ) -> BoxFuture<'_, Result<bool, AppError>>;

    fn set_category(
        &self,
        artifact: AuthorizedArtifact,
        category: String,
        audit: MutationAudit,
    ) -> BoxFuture<'_, Result<ArtifactMeta, AppError>>;

    fn set_hidden(
        &self,
        artifact: AuthorizedArtifact,
        hidden: bool,
        audit: MutationAudit,
    ) -> BoxFuture<'_, Result<ArtifactMeta, AppError>>;

    /// Archive or restore artifacts together (ADR-0028). Returns the ones that moved.
    fn set_archived(
        &self,
        artifacts: Vec<AuthorizedArtifact>,
        action: ArchiveAction,
        audit: MutationAudit,
    ) -> BoxFuture<'_, Result<Vec<ArtifactId>, AppError>>;

    /// Artifacts that look finished, each with the reason to show (ADR-0028).
    fn tidy_suggestions(&self) -> BoxFuture<'_, Result<BTreeMap<ArtifactId, String>, AppError>>;

    fn move_to_org(
        &self,
        artifact: AuthorizedArtifact,
        target_org: OrgId,
        category: Option<String>,
        audit: MutationAudit,
    ) -> BoxFuture<'_, Result<ArtifactMeta, AppError>>;

    fn audit_storage(
        &self,
        clean_transient: bool,
    ) -> BoxFuture<'_, Result<StorageAuditReport, AppError>>;

    fn backfill_body_digests(&self) -> BoxFuture<'_, Result<DigestBackfillReport, AppError>>;
}
