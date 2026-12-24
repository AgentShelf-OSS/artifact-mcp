//! Collection operations and gallery preferences, independent of storage and transport.

use super::BoxFuture;
use crate::{error::AppError, model::EmailAddress, security::audit::MutationAudit};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const MAX_COLLECTIONS_PER_ORG: usize = 200;
pub const MAX_MEMBERSHIPS_PER_REQUEST: usize = 100;
pub const MAX_MEMBERSHIPS_PER_COLLECTION: usize = 1000;
pub const MAX_PREFERENCE_IDS: usize = 2000;
pub const MAX_NAME_LENGTH: usize = 80;
pub const MAX_DESCRIPTION_LENGTH: usize = 500;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CollectionPrincipal {
    HumanEmail(String),
    ApiKeyClient(String),
    OAuthClient { issuer: String, client_id: String },
}

impl CollectionPrincipal {
    pub fn kind_id(&self) -> (&'static str, String) {
        match self {
            Self::HumanEmail(value) => ("email", value.to_lowercase()),
            Self::ApiKeyClient(value) => ("api_key", value.clone()),
            Self::OAuthClient { issuer, client_id } => (
                "oauth",
                serde_json::to_string(&[issuer, client_id]).unwrap_or_default(),
            ),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CollectionActor {
    pub email: String,
    pub org: String,
    pub is_admin: bool,
    pub principal: CollectionPrincipal,
    pub publisher: Option<CollectionPublisher>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Collection {
    pub id: String,
    pub org: String,
    pub name: String,
    pub description: String,
    pub color: Option<String>,
    pub cover_artifact_id: Option<String>,
    pub created_by: String,
    #[serde(skip)]
    pub created_by_kind: String,
    pub created_at: String,
    pub updated_at: String,
    pub artifact_count: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CollectionUpdate {
    pub org: Option<String>,
    pub name: Option<String>,
    pub description: Option<String>,
    pub color: Option<String>,
    pub cover_artifact_id: Option<String>,
    #[serde(skip)]
    pub clear_cover: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GalleryPreferences {
    pub view: String,
    pub preview_size: String,
    pub artifact_layout: String,
    pub collection_order_by_org: BTreeMap<String, Vec<String>>,
    pub collapsed_collection_ids_by_org: BTreeMap<String, Vec<String>>,
}

impl Default for GalleryPreferences {
    fn default() -> Self {
        Self {
            view: "reel".into(),
            preview_size: "compact".into(),
            artifact_layout: "grid".into(),
            collection_order_by_org: BTreeMap::new(),
            collapsed_collection_ids_by_org: BTreeMap::new(),
        }
    }
}

/// An account's signed-in workspace layout.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum WorkspaceLayout {
    #[default]
    Library,
    Studio,
}

impl WorkspaceLayout {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Library => "library",
            Self::Studio => "studio",
        }
    }
}

/// A viewer's explicit color theme for one layout.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum WorkspaceTheme {
    Light,
    Dark,
}

impl WorkspaceTheme {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ViewerAppearance {
    pub workspace_layout: WorkspaceLayout,
    pub library_theme: Option<WorkspaceTheme>,
    pub studio_theme: Option<WorkspaceTheme>,
    pub studio_discovery_dismissed: bool,
}

impl ViewerAppearance {
    /// One color theme covers every page. Accounts that chose themes per layout keep the one for
    /// the layout they used.
    #[must_use]
    pub fn theme(&self) -> Option<WorkspaceTheme> {
        match self.workspace_layout {
            WorkspaceLayout::Library => self.library_theme.or(self.studio_theme),
            WorkspaceLayout::Studio => self.studio_theme.or(self.library_theme),
        }
    }
}

/// Absent fields keep their stored values. An explicit null is invalid.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct AppearancePatch {
    #[serde(deserialize_with = "present")]
    pub workspace_layout: Option<WorkspaceLayout>,
    #[serde(deserialize_with = "present")]
    pub library_theme: Option<WorkspaceTheme>,
    #[serde(deserialize_with = "present")]
    pub studio_theme: Option<WorkspaceTheme>,
    #[serde(deserialize_with = "present")]
    pub studio_discovery_dismissed: Option<bool>,
}

impl AppearancePatch {
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.workspace_layout.is_none()
            && self.library_theme.is_none()
            && self.studio_theme.is_none()
            && self.studio_discovery_dismissed.is_none()
    }
}

fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

/// Publisher facts used by collection policy, independent of transport authentication.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CollectionPublisher {
    pub org: String,
    pub client_id: String,
    pub role: crate::model::Role,
    pub is_admin: bool,
    pub can_publish: bool,
}

/// Artifact IDs whose memberships changed, followed by IDs whose memberships were unchanged.
pub type MembershipDiff = (Vec<String>, Vec<String>);

/// Fields for creating a collection and its initial memberships atomically.
#[derive(Clone, Debug)]
pub struct NewCollection {
    /// Stable identifier of the new collection.
    pub id: String,
    /// Display name, unique within the organization.
    pub name: String,
    /// Description shown alongside the collection.
    pub description: String,
    /// Optional display color.
    pub color: Option<String>,
    /// Optional cover artifact, which must be an initial member.
    pub cover: Option<String>,
    /// Artifact IDs to include as initial members.
    pub artifact_ids: Vec<String>,
}

/// Organization-scoped collections and verified account preferences.
pub trait CollectionService: Send + Sync {
    fn list<'a>(
        &'a self,
        actor: &'a CollectionActor,
        limit: usize,
    ) -> BoxFuture<'a, Result<Vec<Collection>, AppError>>;
    fn list_for_org<'a>(
        &'a self,
        actor: &'a CollectionActor,
        org: String,
        limit: usize,
    ) -> BoxFuture<'a, Result<Vec<Collection>, AppError>>;
    fn create_atomic<'a>(
        &'a self,
        actor: &'a CollectionActor,
        collection: NewCollection,
        audit: MutationAudit,
    ) -> BoxFuture<'a, Result<Collection, AppError>>;
    fn members<'a>(
        &'a self,
        actor: &'a CollectionActor,
        collection_id: String,
    ) -> BoxFuture<'a, Result<Vec<String>, AppError>>;
    /// Memberships grouped by collection for one organization, with the same per-collection
    /// bound and ordering as repeated calls to `members`.
    fn members_for_org<'a>(
        &'a self,
        actor: &'a CollectionActor,
    ) -> BoxFuture<'a, Result<BTreeMap<String, Vec<String>>, AppError>>;
    /// IDs and thumbnail digests for the artifacts visible to this actor in the scoped org.
    fn artifact_previews<'a>(
        &'a self,
        actor: &'a CollectionActor,
    ) -> BoxFuture<'a, Result<BTreeMap<String, String>, AppError>>;
    fn readable_members<'a>(
        &'a self,
        actor: &'a CollectionActor,
        collection_id: String,
        offset: usize,
        limit: usize,
    ) -> BoxFuture<'a, Result<Vec<String>, AppError>>;
    fn add_memberships_audited<'a>(
        &'a self,
        actor: &'a CollectionActor,
        collection_id: String,
        artifact_ids: Vec<String>,
        audit: MutationAudit,
    ) -> BoxFuture<'a, Result<MembershipDiff, AppError>>;
    fn remove_memberships_audited<'a>(
        &'a self,
        actor: &'a CollectionActor,
        collection_id: String,
        artifact_ids: Vec<String>,
        audit: MutationAudit,
    ) -> BoxFuture<'a, Result<MembershipDiff, AppError>>;
    fn update_audited<'a>(
        &'a self,
        actor: &'a CollectionActor,
        collection_id: String,
        update: CollectionUpdate,
        audit: MutationAudit,
    ) -> BoxFuture<'a, Result<(), AppError>>;
    fn delete_audited<'a>(
        &'a self,
        actor: &'a CollectionActor,
        collection_id: String,
        audit: MutationAudit,
    ) -> BoxFuture<'a, Result<(), AppError>>;
    fn preferences<'a>(
        &'a self,
        actor: &'a CollectionActor,
    ) -> BoxFuture<'a, Result<GalleryPreferences, AppError>>;
    fn save_preferences<'a>(
        &'a self,
        actor: &'a CollectionActor,
        preferences: GalleryPreferences,
    ) -> BoxFuture<'a, Result<GalleryPreferences, AppError>>;
    fn appearance<'a>(
        &'a self,
        email: &'a EmailAddress,
    ) -> BoxFuture<'a, Result<ViewerAppearance, AppError>>;
    fn patch_appearance<'a>(
        &'a self,
        email: &'a EmailAddress,
        patch: AppearancePatch,
    ) -> BoxFuture<'a, Result<ViewerAppearance, AppError>>;
}

/// Explicit unavailable adapter for compositions without a collection database.
pub struct InertCollections;

impl CollectionService for InertCollections {
    fn list<'a>(
        &'a self,
        _: &'a CollectionActor,
        _: usize,
    ) -> BoxFuture<'a, Result<Vec<Collection>, AppError>> {
        Box::pin(async { Err(AppError::Unavailable("database unavailable".into())) })
    }
    fn list_for_org<'a>(
        &'a self,
        _: &'a CollectionActor,
        _: String,
        _: usize,
    ) -> BoxFuture<'a, Result<Vec<Collection>, AppError>> {
        Box::pin(async { Err(AppError::Unavailable("database unavailable".into())) })
    }
    fn create_atomic<'a>(
        &'a self,
        _: &'a CollectionActor,
        _: NewCollection,
        _: MutationAudit,
    ) -> BoxFuture<'a, Result<Collection, AppError>> {
        Box::pin(async { Err(AppError::Unavailable("database unavailable".into())) })
    }
    fn members<'a>(
        &'a self,
        _: &'a CollectionActor,
        _: String,
    ) -> BoxFuture<'a, Result<Vec<String>, AppError>> {
        Box::pin(async { Err(AppError::Unavailable("database unavailable".into())) })
    }
    fn members_for_org<'a>(
        &'a self,
        _: &'a CollectionActor,
    ) -> BoxFuture<'a, Result<BTreeMap<String, Vec<String>>, AppError>> {
        Box::pin(async { Err(AppError::Unavailable("database unavailable".into())) })
    }
    fn artifact_previews<'a>(
        &'a self,
        _: &'a CollectionActor,
    ) -> BoxFuture<'a, Result<BTreeMap<String, String>, AppError>> {
        Box::pin(async { Err(AppError::Unavailable("database unavailable".into())) })
    }
    fn readable_members<'a>(
        &'a self,
        _: &'a CollectionActor,
        _: String,
        _: usize,
        _: usize,
    ) -> BoxFuture<'a, Result<Vec<String>, AppError>> {
        Box::pin(async { Err(AppError::Unavailable("database unavailable".into())) })
    }
    fn add_memberships_audited<'a>(
        &'a self,
        _: &'a CollectionActor,
        _: String,
        _: Vec<String>,
        _: MutationAudit,
    ) -> BoxFuture<'a, Result<MembershipDiff, AppError>> {
        Box::pin(async { Err(AppError::Unavailable("database unavailable".into())) })
    }
    fn remove_memberships_audited<'a>(
        &'a self,
        _: &'a CollectionActor,
        _: String,
        _: Vec<String>,
        _: MutationAudit,
    ) -> BoxFuture<'a, Result<MembershipDiff, AppError>> {
        Box::pin(async { Err(AppError::Unavailable("database unavailable".into())) })
    }
    fn update_audited<'a>(
        &'a self,
        _: &'a CollectionActor,
        _: String,
        _: CollectionUpdate,
        _: MutationAudit,
    ) -> BoxFuture<'a, Result<(), AppError>> {
        Box::pin(async { Err(AppError::Unavailable("database unavailable".into())) })
    }
    fn delete_audited<'a>(
        &'a self,
        _: &'a CollectionActor,
        _: String,
        _: MutationAudit,
    ) -> BoxFuture<'a, Result<(), AppError>> {
        Box::pin(async { Err(AppError::Unavailable("database unavailable".into())) })
    }
    fn preferences<'a>(
        &'a self,
        _: &'a CollectionActor,
    ) -> BoxFuture<'a, Result<GalleryPreferences, AppError>> {
        Box::pin(async { Err(AppError::Unavailable("database unavailable".into())) })
    }
    fn save_preferences<'a>(
        &'a self,
        _: &'a CollectionActor,
        _: GalleryPreferences,
    ) -> BoxFuture<'a, Result<GalleryPreferences, AppError>> {
        Box::pin(async { Err(AppError::Unavailable("database unavailable".into())) })
    }
    fn appearance<'a>(
        &'a self,
        _: &'a EmailAddress,
    ) -> BoxFuture<'a, Result<ViewerAppearance, AppError>> {
        Box::pin(async { Err(AppError::Unavailable("database unavailable".into())) })
    }

    fn patch_appearance<'a>(
        &'a self,
        _: &'a EmailAddress,
        _: AppearancePatch,
    ) -> BoxFuture<'a, Result<ViewerAppearance, AppError>> {
        Box::pin(async { Err(AppError::Unavailable("database unavailable".into())) })
    }
}
