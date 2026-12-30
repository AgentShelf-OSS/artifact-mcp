use super::*;
use crate::render::view_models::GalleryTotals;
use crate::render::workspace::{WorkspaceSection, WorkspaceShell};

/// Cards in the first page and in each batch that the page then adds.
pub(super) const CARD_BATCH: usize = 60;

pub(super) fn gallery_cards_template(
    renderer: &AskamaPageRenderer,
    view: &GalleryView,
) -> GalleryCardsTemplate {
    let collection = gallery_collection(view);
    let now = (renderer.clock)();
    GalleryCardsTemplate {
        icons: ICONS,
        cards: collection
            .artifacts
            .iter()
            .map(|artifact| card_template(artifact, view, collection.is_admin, now))
            .collect(),
    }
}

pub(super) fn gallery_template<'a>(
    renderer: &'a AskamaPageRenderer,
    view: &'a GalleryView,
) -> GalleryTemplate<'a> {
    let collection = gallery_collection(view);
    let (org_category_index, categories) = gallery_categories(view);
    let now = (renderer.clock)();
    let mut cards: Vec<_> = collection
        .artifacts
        .iter()
        .map(|artifact| card_template(artifact, view, collection.is_admin, now))
        .collect();
    let has_delete_actions = cards.iter().any(|card| card.can_manage);
    let more_cards = view.cards == GalleryCards::First && cards.len() > CARD_BATCH;
    if more_cards {
        cards.truncate(CARD_BATCH);
    }
    let notifications = gallery_notifications(view, now);
    let viewer_org = view.viewer.org.as_ref().map_or("", |org| org.0.as_str());
    let identity_org = if collection.is_admin {
        "admin"
    } else {
        viewer_org
    };
    let identity_color = view
        .org_colors
        .get(&OrgId::from(identity_org))
        .and_then(Option::as_deref);
    let org_category_json =
        serde_json::to_string(&org_category_index).unwrap_or_else(|_| "{}".to_owned());
    GalleryTemplate {
        public_base_url: &renderer.public_base_url,
        workspace: WorkspaceShell::new(
            &renderer.site_host,
            &renderer.app_name,
            &renderer.app_brand,
            &view.viewer,
            WorkspaceSection::Artifacts,
            identity_color,
            view.account,
        ),
        icons: ICONS,
        viewer_is_admin: collection.is_admin,
        viewer_org: if viewer_org.is_empty() {
            "your organization"
        } else {
            viewer_org
        },
        total: collection.totals.all,
        favorite_total: collection.totals.favorites,
        needs_review_total: collection.totals.review,
        hidden_total: collection.totals.hidden,
        archived_total: collection.totals.archived,
        tidy_total: view.tidy.len(),
        has_delete_actions,
        more_cards,
        cards,
        chips: collection.chips,
        categories,
        org_category_json,
        notifications,
        unread_notifications: view.unread_notifications,
    }
}

pub(super) struct GalleryCollection<'a> {
    is_admin: bool,
    artifacts: Vec<&'a ArtifactMeta>,
    totals: GalleryTotals,
    chips: Vec<GalleryChipTemplate>,
}

pub(super) fn gallery_collection(view: &GalleryView) -> GalleryCollection<'_> {
    let is_admin = view.viewer.is_admin;
    let mut artifacts: Vec<&ArtifactMeta> = view
        .sections
        .iter()
        .flat_map(|section| section.items.iter())
        .collect();
    // Archived work comes last, so the first batch of cards is all library.
    artifacts.sort_by(|left, right| {
        left.archived_at
            .is_some()
            .cmp(&right.archived_at.is_some())
            .then_with(|| {
                modified(right)
                    .encode_utf16()
                    .cmp(modified(left).encode_utf16())
            })
            .then_with(|| left.id.0.cmp(&right.id.0))
    });
    let totals = GalleryTotals::count(
        artifacts.iter().copied(),
        is_admin,
        &view.reactions,
        &view.sentiment,
    );
    let chips = view
        .sections
        .iter()
        .map(|section| GalleryChipTemplate {
            org: section.org.0.clone(),
        })
        .collect();
    GalleryCollection {
        is_admin,
        artifacts,
        totals,
        chips,
    }
}

pub(super) fn gallery_categories(
    view: &GalleryView,
) -> (
    BTreeMap<String, Vec<OrgCategoryTemplate>>,
    Vec<CategoryFilterTemplate>,
) {
    let mut index = BTreeMap::<String, Vec<OrgCategoryTemplate>>::new();
    for section in &view.sections {
        let mut counts = BTreeMap::new();
        for artifact in section
            .items
            .iter()
            .filter(|item| item.archived_at.is_none())
        {
            *counts
                .entry(js_trim(&artifact.category).to_owned())
                .or_default() += 1;
        }
        let mut names = view
            .org_categories
            .get(&section.org)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .map(|name| js_trim(&name).to_owned())
            .filter(|name| !name.is_empty())
            .collect::<Vec<_>>();
        names.extend(counts.keys().cloned());
        names.sort_by(|left, right| category_cmp(left, right));
        names.dedup();
        index.insert(
            section.org.0.clone(),
            names
                .into_iter()
                .map(|name| OrgCategoryTemplate {
                    count: counts.get(&name).copied().unwrap_or(0),
                    name,
                })
                .collect(),
        );
    }
    let mut counts: Vec<(String, usize)> = Vec::new();
    for category in index.values().flatten() {
        if let Some((_, count)) = counts.iter_mut().find(|(name, _)| name == &category.name) {
            *count += category.count;
        } else {
            counts.push((category.name.clone(), category.count));
        }
    }
    counts.sort_by(|(left, _), (right, _)| category_cmp(left, right));
    let categories = counts
        .into_iter()
        .map(|(key, count)| CategoryFilterTemplate {
            label: if key.is_empty() {
                "Uncategorized".to_owned()
            } else {
                key.clone()
            },
            key,
            count,
        })
        .collect();
    (index, categories)
}

pub(super) fn gallery_notifications(view: &GalleryView, now: i64) -> Vec<NotificationTemplate> {
    view.notifications
        .iter()
        .map(|notification| {
            let author = match &notification.author {
                crate::model::FeedbackAuthor::Artifact { viewer_email } => viewer_email.0.clone(),
                crate::model::FeedbackAuthor::Discord {
                    external_author_display,
                    ..
                } => format!("{external_author_display} · Discord"),
            };
            let thumbnail = view
                .sections
                .iter()
                .find(|section| section.org == notification.org)
                .and_then(|section| {
                    section
                        .items
                        .iter()
                        .find(|item| item.id == notification.artifact_id)
                })
                .map(gallery_thumbnail_src);
            NotificationTemplate {
                thumbnail,
                revision: notification.artifact_revision,
                status: if notification.resolved {
                    "Resolved"
                } else if notification.has_replies || notification.parent_id.is_some() {
                    "Replied"
                } else {
                    "Open"
                },
                href: format!(
                    "/{}?feedback={}",
                    encode_uri_component(&notification.artifact_id.0),
                    encode_uri_component(&notification.id.0)
                ),
                unread: notification.unread,
                viewer_email: author,
                relative_time: relative_time(&notification.created_at.0, now),
                artifact_title: notification.artifact_title.clone(),
                snippet: notification_snippet(&notification.body),
            }
        })
        .collect()
}

pub(super) fn card_template(
    artifact: &ArtifactMeta,
    view: &GalleryView,
    is_admin: bool,
    now: i64,
) -> CardTemplate {
    let reaction = view
        .reactions
        .get(&artifact.id)
        .copied()
        .unwrap_or_default();
    let sentiment = view
        .sentiment
        .get(&artifact.id)
        .copied()
        .unwrap_or_default();
    let can_manage = AccessPolicy::viewer_can_manage_artifact(&view.viewer, artifact);
    let is_owned_by_viewer = !is_admin && can_manage;
    let views = view.view_counts.get(&artifact.id);
    let who = if artifact.uploader_label.is_empty() {
        artifact.client_id.0.clone()
    } else {
        artifact.uploader_label.clone()
    };
    let category = js_trim(&artifact.category).to_owned();
    let category_label = if category.is_empty() {
        "Uncategorized".to_owned()
    } else {
        category.clone()
    };
    let updated = modified(artifact);
    let search_text = format!(
        "{} {} {} {} {} {}",
        artifact.title, artifact.org.0, category, who, artifact.client_id.0, artifact.description
    )
    .to_lowercase();
    CardTemplate {
        id: artifact.id.0.clone(),
        org: artifact.org.0.clone(),
        title: artifact.title.clone(),
        description: artifact.description.clone(),
        has_description: !artifact.description.is_empty(),
        who,
        is_bundle: artifact.is_bundle,
        hidden: artifact.hidden,
        archived: artifact.archived_at.is_some(),
        tidy: view.tidy.get(&artifact.id).cloned(),
        favorite: reaction.favorite != 0,
        vote: reaction.vote,
        needs_review: if is_admin {
            sentiment.down > 0
        } else {
            reaction.vote < 0
        },
        is_owned_by_viewer,
        can_manage,
        category,
        category_label,
        color: color_for(&artifact.org, &view.org_colors),
        thumbnail_src: gallery_thumbnail_src(artifact),
        search_text,
        updated_datetime: updated.replacen(' ', "T", 1),
        updated_label: relative_time(updated, now),
        bytes_label: format_bytes(artifact.bytes),
        show_admin: is_admin,
        sentiment_favorites: sentiment.favorites,
        sentiment_up: sentiment.up,
        sentiment_down: sentiment.down,
        revision: artifact.revision,
        has_views: views.is_some(),
        views: views.map_or(0, |counts| counts.views),
        unique_viewers: views.map_or(0, |counts| counts.unique_viewers),
        unique_viewers_plural: views.is_none_or(|counts| counts.unique_viewers != 1),
    }
}

/// Keep authenticated navigation available without relying on the failed gallery projection.
pub(crate) fn gallery_unavailable(
    config: &AppConfig,
    viewer: &crate::model::Viewer,
    account: crate::render::view_models::WorkspaceAccountView,
) -> Result<String, AppError> {
    #[derive(Template)]
    #[template(path = "gallery-unavailable.html")]
    struct Unavailable<'a> {
        workspace: WorkspaceShell<'a>,
    }
    renderer::render(&Unavailable {
        workspace: WorkspaceShell::new(
            &renderer::site_host(&config.public_base_url),
            &config.app_name,
            &config.app_brand,
            viewer,
            WorkspaceSection::Artifacts,
            None,
            account,
        ),
    })
}
