//! Frozen renderer input models.

use std::collections::BTreeMap;

use crate::{
    model::{
        ArtifactId, ArtifactMeta, OrgArtifacts, OrgId, Organization, PublisherKeySummary, Reaction,
        Sentiment, ViewCounts, Viewer, ViewerNotification, ViewerView, WebhookSummary,
    },
    ports::collections::ViewerAppearance,
    security::access::AuthorizedArtifact,
};

#[derive(Clone, Copy, Debug, Default)]
pub struct WorkspaceAccountView {
    pub appearance: ViewerAppearance,
    pub connected_apps: bool,
    pub unread_notifications: Option<u64>,
}

/// Which cards a gallery response carries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GalleryCards {
    /// The page with every card.
    #[default]
    All,
    /// The page with its newest cards. Its script then requests [`GalleryCards::List`].
    First,
    /// Only the cards, without a page.
    List,
}

#[derive(Clone, Debug)]
pub struct GalleryView {
    pub cards: GalleryCards,
    pub account: WorkspaceAccountView,
    pub viewer: Viewer,
    pub sections: Vec<OrgArtifacts>,
    pub reactions: BTreeMap<ArtifactId, Reaction>,
    pub sentiment: BTreeMap<ArtifactId, Sentiment>,
    /// Artifacts this viewer may archive that look finished, each with the reason (ADR-0028).
    pub tidy: BTreeMap<ArtifactId, String>,
    pub view_counts: BTreeMap<ArtifactId, ViewCounts>,
    pub org_colors: BTreeMap<OrgId, Option<String>>,
    pub org_categories: BTreeMap<OrgId, Vec<String>>,
    pub notifications: Vec<ViewerNotification>,
    pub unread_notifications: u64,
}

/// Count only items already selected by the gallery's discovery policy.
#[derive(Default, serde::Serialize)]
pub(crate) struct GalleryTotals {
    pub all: usize,
    pub favorites: usize,
    pub review: usize,
    pub hidden: usize,
    pub archived: usize,
}

impl GalleryTotals {
    pub fn count<'a>(
        items: impl IntoIterator<Item = &'a ArtifactMeta>,
        is_admin: bool,
        reactions: &BTreeMap<ArtifactId, Reaction>,
        sentiment: &BTreeMap<ArtifactId, Sentiment>,
    ) -> Self {
        let mut totals = Self::default();
        for item in items {
            if item.archived_at.is_some() {
                totals.archived += 1;
                continue;
            }
            let reaction = reactions.get(&item.id).copied().unwrap_or_default();
            let needs_review = if is_admin {
                sentiment.get(&item.id).is_some_and(|votes| votes.down > 0)
            } else {
                reaction.vote < 0
            };
            totals.all += 1;
            totals.favorites += usize::from(reaction.favorite != 0);
            totals.review += usize::from(needs_review);
            totals.hidden += usize::from(item.hidden);
        }
        totals
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ArtifactNavigation {
    pub previous_id: Option<ArtifactId>,
    pub next_id: Option<ArtifactId>,
    pub index: usize,
    pub total: usize,
}

#[derive(Clone, Debug)]
pub struct ShellView {
    pub inspector_only: bool,
    pub categories: Vec<String>,
    pub account: WorkspaceAccountView,
    pub artifact: AuthorizedArtifact,
    pub navigation: ArtifactNavigation,
    pub reaction: Reaction,
    pub feedback: Vec<crate::model::Feedback>,
    pub view_counts: ViewCounts,
    pub viewers: Option<Vec<ViewerView>>,
    pub viewer: Viewer,
    pub viewer_display_name: Option<String>,
    pub org_accent: Option<String>,
    /// True only for an authenticated current-revision single-page allowlisted artifact.
    pub cast_enabled: bool,
}

#[derive(Clone, Debug)]
pub struct SettingsOrganization {
    pub organization: Organization,
    pub webhooks: Vec<WebhookSummary>,
}

#[derive(Clone, Debug)]
pub struct SettingsView {
    pub account: WorkspaceAccountView,
    pub viewer: Viewer,
    pub keys: Vec<PublisherKeySummary>,
    pub organizations: Vec<SettingsOrganization>,
}

/// Navigation data scoped to the verified viewer. Preview runtime data comes
/// directly from the registered starter, independently of this workspace.
pub(crate) struct StarterNavigation {
    pub account: WorkspaceAccountView,
    pub viewer: Viewer,
    pub organization_color: Option<String>,
    pub folders: Vec<crate::ports::collections::Collection>,
}

pub(crate) struct StarterSampleView<'a> {
    pub navigation: StarterNavigation,
    pub entry: &'a crate::starters::StarterEntry,
    pub frame_src: String,
}
