//! Artifact metadata, lifecycle commands, and storage reports.

use serde::{Deserialize, Serialize};

use super::{ArtifactId, ClientId, OrgId, PublisherIdentity, Timestamp};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactMeta {
    pub id: ArtifactId,
    pub client_id: ClientId,
    pub org: OrgId,
    pub title: String,
    pub description: String,
    pub bytes: u64,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub uploader_label: String,
    /// Immutable, server-controlled publish-time owner.  This stays in the authorized server
    /// model; member renderers project only `is_owned_by_viewer` and never this email.
    pub owner_email: Option<String>,
    pub is_bundle: bool,
    pub entry: String,
    pub revision: u64,
    pub category: String,
    pub hidden: bool,
    pub body_sha256: String,
    /// Optional publisher-chosen key, unique per organization (ADR-0015).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_key: Option<String>,
    /// Private analytics attribution from the most recent publish that supplied a starter.
    #[serde(skip)]
    pub starter_slug: Option<String>,
    /// When it left the library lists (ADR-0028). Links, history and folders are unaffected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived_at: Option<Timestamp>,
}

#[cfg(any(test, feature = "test-util"))]
impl ArtifactMeta {
    /// Test metadata for the given artifact and organization, with publisher `publisher`,
    /// title `Artifact`, revision 1, empty content metadata, and no owner, artifact key or starter.
    #[must_use]
    pub fn fixture(id: &str, org: &str) -> Self {
        Self {
            id: ArtifactId::from(id),
            client_id: ClientId::from("publisher"),
            org: OrgId::from(org),
            title: "Artifact".to_owned(),
            description: String::new(),
            bytes: 0,
            created_at: Timestamp(String::new()),
            updated_at: Timestamp(String::new()),
            uploader_label: String::new(),
            owner_email: None,
            is_bundle: false,
            entry: String::new(),
            revision: 1,
            category: String::new(),
            hidden: false,
            body_sha256: String::new(),
            artifact_key: None,
            starter_slug: None,
            archived_at: None,
        }
    }
}

/// What a person decided about an artifact's place in the library (ADR-0028).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArchiveAction {
    /// Take it out of the library lists.
    Archive,
    /// It belongs in the library: restore it if it is archived, and stop suggesting it for a while.
    Keep,
    /// Reverse an archive that was a mistake. Tidy up may suggest it again.
    Undo,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ArtifactContent {
    SingleHtml(String),
    Bundle {
        /// Ordered `(relative_path, contents)` pairs — **caller order is load-bearing**.
        ///
        /// Entry auto-selection picks the first `.html` in publisher order.
        /// For `{"z.html", "a.html"}` with no `index.html` and no explicit entry, this selects
        /// `z.html`; a sorted container such as `BTreeMap` would incorrectly select `a.html`.
        files: Vec<(String, String)>,
        entry: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublishArtifact {
    pub publisher: PublisherIdentity,
    pub target_org: OrgId,
    pub title: Option<String>,
    pub description: Option<String>,
    pub category: Option<String>,
    pub content: ArtifactContent,
    /// Optional `(org, artifact_key)` to record on the new artifact (ADR-0015).
    pub artifact_key: Option<String>,
    pub starter_slug: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublishedArtifact {
    pub meta: ArtifactMeta,
    pub file_count: Option<usize>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ArtifactUpdate {
    pub expected_revision: u64,
    pub acting_client_id: Option<ClientId>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub category: Option<String>,
    pub content: Option<ArtifactContent>,
    /// Explicit starter attribution on a keyed republish. Omission preserves the stored slug.
    pub starter_slug: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateArtifactResult {
    pub meta: ArtifactMeta,
    /// Whether the content or metadata advanced to a new revision.
    pub changed: bool,
    /// Whether a carried binding manifest was applied and changed the stored manifest.
    pub bindings_changed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestoreArtifactResult {
    pub meta: ArtifactMeta,
    pub restored_from: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactRevision {
    pub artifact_id: ArtifactId,
    pub org: OrgId,
    pub revision: u64,
    pub title: String,
    pub description: String,
    pub category: String,
    pub bytes: u64,
    pub is_bundle: bool,
    pub entry: String,
    pub body_sha256: String,
    pub created_at: Timestamp,
    pub client_id: Option<ClientId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevisionHistory {
    pub current: u64,
    pub revisions: Vec<ArtifactRevision>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArtifactFile {
    pub content: Vec<u8>,
    pub content_type: String,
}

/// Shared by in-memory starter reads, artifact files and bounded disk windows.
/// A request inside a character advances to the next boundary before applying its limit.
pub(crate) fn utf8_page_range(
    content: &[u8],
    requested_offset: u64,
    limit: u64,
) -> std::ops::Range<usize> {
    let total = content.len();
    let requested = usize::try_from(requested_offset).unwrap_or(usize::MAX);
    let mut offset = requested.min(total);
    while offset < total && content[offset] & 0xc0 == 0x80 {
        offset += 1;
    }

    let limit = usize::try_from(limit).unwrap_or(usize::MAX);
    let mut end = offset.saturating_add(limit).min(total);
    while end > offset && end < total && content[end] & 0xc0 == 0x80 {
        end -= 1;
    }

    offset..end
}

/// A UTF-8-safe byte page from an artifact body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArtifactFilePage {
    pub content: String,
    pub content_type: String,
    pub bytes_total: u64,
    pub offset: u64,
    pub bytes_returned: u64,
}

impl ArtifactFilePage {
    /// Build the compatibility page used by test adapters and other in-memory sources.
    #[must_use]
    pub fn from_file(file: ArtifactFile, requested_offset: u64, limit: u64) -> Self {
        let total = file.content.len();
        let std::ops::Range { start, end } =
            utf8_page_range(&file.content, requested_offset, limit);
        Self {
            content: String::from_utf8_lossy(&file.content[start..end]).into_owned(),
            content_type: file.content_type,
            bytes_total: u64::try_from(total).unwrap_or(u64::MAX),
            offset: u64::try_from(start).unwrap_or(u64::MAX),
            bytes_returned: u64::try_from(end - start).unwrap_or(u64::MAX),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrgArtifacts {
    pub org: OrgId,
    pub items: Vec<ArtifactMeta>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageAuditReport {
    pub missing_bodies: Vec<String>,
    pub divergent_bodies: Vec<String>,
    pub orphan_bodies: Vec<String>,
    pub orphan_history: Vec<String>,
    pub transient_paths: Vec<String>,
    pub recovered_paths: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DigestBackfillReport {
    pub scanned: usize,
    pub updated: usize,
}
