//! Gallery index, notification watermark, and authorized artifact shell routes.

use axum::{
    Json, Router,
    body::Body,
    extract::{OriginalUri, Path, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    middleware::from_fn,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::Serialize;

use crate::{
    AppDeps,
    error::AppError,
    http::ingress::ViewerCost,
    model::{ArtifactId, OrgArtifacts, OrgId, Reaction, ViewCounts, Viewer},
    render::view_models::{
        ArtifactNavigation, GalleryCards, GalleryTotals, GalleryView, ShellView,
    },
    security::access::{AccessPolicy, AuthorizedArtifact, resolve_for_viewer},
};

use super::appearance::workspace_account;

const HTML_CONTENT_TYPE: &str = "text/html; charset=utf-8";
const NOTIFICATION_LIMIT: usize = 30;
/// Most recent artifacts listed per organization in the native media library (ADR-0019).
const LIBRARY_LIMIT: usize = 200;

pub(crate) fn router() -> Router<AppDeps> {
    Router::new()
        .route("/", get(gallery))
        .route(
            "/api/library",
            get(library).layer(from_fn(super::workspace::compress_text)),
        )
        .route("/notifications/seen", post(mark_notifications_seen))
        .route("/{id}", get(shell))
}

/// Resolve identity and then use U06's single artifact composition gate.
pub(crate) async fn resolve_page_artifact(
    deps: &AppDeps,
    headers: &HeaderMap,
    id: &str,
) -> Result<(Viewer, AuthorizedArtifact), AppError> {
    resolve_page_read(deps, headers, id, ViewerCost::Read).await
}

pub(super) async fn resolve_page_read(
    deps: &AppDeps,
    headers: &HeaderMap,
    id: &str,
    cost: ViewerCost,
) -> Result<(Viewer, AuthorizedArtifact), AppError> {
    let viewer = deps.viewer_identity.resolve(headers).await?;
    if !deps.ingress.allow_verified_viewer(headers, &viewer, cost) {
        return Err(AppError::RateLimited);
    }
    let artifact = resolve_for_viewer(deps.artifacts.as_ref(), &viewer, id).await?;
    Ok((viewer, artifact))
}

/// The viewer shell's only frame is the artifact, and it may load only this origin.
///
/// The frame's `sandbox` attribute does not stop the artifact from navigating its own frame. A
/// page from another origin would not carry the artifact response's CSP, so it would have
/// ordinary network access, and the shell brokers identify their peer by window, not by
/// document: that page would keep the artifact's broker access. The embedding document's
/// `frame-src` applies to every navigation of the frame, whoever starts it, so the request is
/// never sent. Bundle pages and retained revisions are same-origin and still load.
///
/// The policy has no other directive on purpose: it must not change how the shell's own scripts
/// and styles load.
pub(crate) const SHELL_FRAME_POLICY: &str = "frame-src 'self'";

/// Render the existing HTML not-found page for every page-shaped concealed response.
pub(crate) fn page_error_response(deps: &AppDeps, error: AppError) -> Response {
    if error == AppError::ConcealedNotFound {
        return match deps.pages.not_found(None) {
            Ok(body) => html_response(StatusCode::NOT_FOUND, body, false),
            Err(render_error) => render_error.into_response(),
        };
    }
    error.into_response()
}

pub(crate) fn html_response(status: StatusCode, body: String, no_store: bool) -> Response {
    let mut response = Response::new(Body::from(body));
    *response.status_mut() = status;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(HTML_CONTENT_TYPE),
    );
    if no_store {
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    response
}

/// Frozen text redirect response shape, with an optional indexing guard.
pub(crate) fn found_redirect(location: &str, noindex: bool) -> Result<Response, AppError> {
    let mut response = Response::new(Body::from(format!("Found. Redirecting to {location}")));
    *response.status_mut() = StatusCode::FOUND;
    response.headers_mut().insert(
        header::LOCATION,
        HeaderValue::from_str(location)
            .map_err(|error| crate::error::internal("encode gallery redirect header", error))?,
    );
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    response
        .headers_mut()
        .insert(header::VARY, HeaderValue::from_static("Accept"));
    if noindex {
        response
            .headers_mut()
            .insert("x-robots-tag", HeaderValue::from_static("noindex"));
    }
    Ok(response)
}

async fn gallery(State(deps): State<AppDeps>, uri: OriginalUri, headers: HeaderMap) -> Response {
    let viewer = match deps.viewer_identity.resolve(&headers).await {
        Ok(viewer) => viewer,
        Err(error) => return error.into_response(),
    };
    if !deps
        .ingress
        .allow_verified_viewer(&headers, &viewer, ViewerCost::Read)
    {
        return AppError::RateLimited.into_response();
    }
    match gallery_result(&deps, viewer.clone(), &headers, uri.0.query()).await {
        Ok(response) => response,
        Err(error) => {
            // Only an authenticated document request gets the retry page. The API
            // and clients requesting JSON retain the standard error envelope.
            if matches!(error, AppError::Internal | AppError::Unavailable(_))
                && AccessPolicy::is_signed_in(&viewer)
                && headers
                    .get(header::ACCEPT)
                    .and_then(|v| v.to_str().ok())
                    .is_some_and(|value| value.split(',').any(|mime| mime.trim() == "text/html"))
            {
                let account = workspace_account(&deps, &viewer).await;
                if let Ok(body) =
                    crate::render::portal::gallery_unavailable(&deps.config, &viewer, account)
                {
                    return html_response(error.http_status(), body, true);
                }
            }
            let mut response = error.into_response();
            response
                .headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            response
        }
    }
}

async fn gallery_result(
    deps: &AppDeps,
    viewer: Viewer,
    headers: &HeaderMap,
    query: Option<&str>,
) -> Result<Response, AppError> {
    if !AccessPolicy::is_signed_in(&viewer) {
        let body = deps.pages.not_signed_in()?;
        return Ok(html_response(StatusCode::FORBIDDEN, body, true));
    }

    let sections = gallery_sections(deps, &viewer).await?;
    let account = workspace_account(deps, &viewer).await;
    let orgs = sections
        .iter()
        .map(|section| section.org.clone())
        .collect::<Vec<_>>();
    let mut view_counts = std::collections::BTreeMap::new();
    match deps.engagement.view_counts_for_orgs(&orgs).await {
        Ok(counts_by_org) => {
            for counts in counts_by_org.into_values() {
                view_counts.extend(counts);
            }
        }
        Err(error) => {
            tracing::warn!(error = %error, "grouped gallery analytics unavailable");
            // Preserve best-effort badges for unaffected organizations if one
            // organization's data prevents a grouped read.
            if orgs.len() > 1 {
                for org in &orgs {
                    if let Ok(counts) = deps.engagement.view_counts_for_org(org).await {
                        view_counts.extend(counts);
                    }
                }
            }
        }
    }

    // Deliberately not best-effort. Projection errors propagate outside the analytics guard.
    let notifications = deps
        .engagement
        .recent_notifications(&viewer, NOTIFICATION_LIMIT)
        .await?;
    let unread_notifications = deps.engagement.unread_notifications(&viewer).await?;
    let reactions = deps.engagement.reactions_for_viewer(&viewer).await?;
    let sentiment = if viewer.is_admin {
        deps.engagement.sentiment().await?
    } else {
        std::collections::BTreeMap::new()
    };
    let org_colors = deps.admin.color_map().await?;
    let org_categories = deps.admin.categories_for_orgs(&orgs).await?;

    // Suggestions are a convenience, so the library opens without them after a failure.
    let mut tidy = deps
        .artifacts
        .tidy_suggestions()
        .await
        .unwrap_or_else(|error| {
            tracing::warn!(error = %error, "tidy suggestions unavailable");
            std::collections::BTreeMap::new()
        });
    let managed: std::collections::BTreeSet<_> = sections
        .iter()
        .flat_map(|section| &section.items)
        .filter(|item| AccessPolicy::viewer_can_manage_artifact(&viewer, item))
        .map(|item| &item.id)
        .collect();
    tidy.retain(|id, _| managed.contains(id));

    let cards = gallery_cards(query);
    let body = deps.pages.gallery(&GalleryView {
        cards,
        account,
        viewer,
        sections,
        reactions,
        sentiment,
        tidy,
        view_counts,
        org_colors,
        org_categories,
        notifications,
        unread_notifications,
    })?;
    let mut response = super::workspace::page_html(headers, body).await;
    if cards == GalleryCards::List {
        response
            .headers_mut()
            .insert("x-artifact-cards", HeaderValue::from_static("1"));
    }
    Ok(response)
}

/// The default page starts with its newest cards. A filtered address needs every card at once.
fn gallery_cards(query: Option<&str>) -> GalleryCards {
    let mut cards = GalleryCards::First;
    for (key, value) in url::form_urlencoded::parse(query.unwrap_or_default().as_bytes()) {
        match (key.as_ref(), value.as_ref()) {
            ("cards", "list") => return GalleryCards::List,
            ("browse" | "inbox" | "return" | "deleted", _) => {}
            _ => cards = GalleryCards::All,
        }
    }
    cards
}

/// ADR-0019: the artifacts this viewer may open, grouped by organization, for native media
/// libraries such as Android Auto. Visibility matches the gallery, without hidden or archived work.
async fn library(
    State(deps): State<AppDeps>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Response {
    let viewer = match deps.viewer_identity.resolve(&headers).await {
        Ok(viewer) => viewer,
        Err(error) => return error.into_response(),
    };
    if !deps
        .ingress
        .allow_verified_viewer(&headers, &viewer, ViewerCost::Read)
    {
        return AppError::RateLimited.into_response();
    }
    let no_store = [(header::CACHE_CONTROL, "no-store")];
    if !AccessPolicy::is_signed_in(&viewer) {
        return (
            StatusCode::FORBIDDEN,
            no_store,
            Json(serde_json::json!({"error": "not_signed_in"})),
        )
            .into_response();
    }
    let view = super::raw::QueryValues::parse(uri.query()).single("view");
    let result = async {
        let sections = gallery_sections(&deps, &viewer).await?;
        // Navigation uses the full gallery scope. The media list is capped and excludes hidden and archived work.
        if view.as_deref() == Some("navigation") {
            let reactions = deps.engagement.reactions_for_viewer(&viewer).await?;
            let sentiment = if viewer.is_admin {
                deps.engagement.sentiment().await?
            } else {
                std::collections::BTreeMap::new()
            };
            let orgs = sections
                .iter()
                .map(|section| {
                    let mut totals = serde_json::json!(GalleryTotals::count(
                        &section.items,
                        viewer.is_admin,
                        &reactions,
                        &sentiment,
                    ));
                    totals["org"] = section.org.0.as_str().into();
                    totals
                })
                .collect::<Vec<_>>();
            return Ok::<_, AppError>(serde_json::json!({ "orgs": orgs }));
        }
        // The viewer folder dialog needs every visible artifact, not the capped media list.
        if view.as_deref() == Some("covers") {
            return Ok(cover_library_body(sections));
        }
        let colors = deps.admin.color_map().await.unwrap_or_default();
        Ok(library_body(
            sections,
            &colors,
            view.as_deref() == Some("gallery720"),
        ))
    }
    .await;
    match result {
        Ok(body) => (no_store, Json(body)).into_response(),
        Err(error) => {
            let mut response = error.into_response();
            response
                .headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            response
        }
    }
}

/// An organization's gallery color as `#rrggbb`, or null when unset or not a plain hex color.
fn library_color(
    colors: &std::collections::BTreeMap<OrgId, Option<String>>,
    org: &OrgId,
) -> Option<String> {
    colors.get(org).cloned().flatten().filter(|value| {
        value.len() == 7
            && value.starts_with('#')
            && value[1..].bytes().all(|byte| byte.is_ascii_hexdigit())
    })
}

pub(crate) fn library_body(
    sections: Vec<OrgArtifacts>,
    colors: &std::collections::BTreeMap<OrgId, Option<String>>,
    previews: bool,
) -> serde_json::Value {
    library_body_inner(sections, colors, previews, Some(LIBRARY_LIMIT), false)
}

/// The viewer folder dialog's cover picker: every visible artifact in each
/// organization, newest first, with only the fields the picker reads. Unlike
/// `library_body`, there is no per-organization cap, so the picker is not cut
/// off at the newest 200.
pub(crate) fn cover_library_body(sections: Vec<OrgArtifacts>) -> serde_json::Value {
    library_body_inner(
        sections,
        &std::collections::BTreeMap::new(),
        false,
        None,
        true,
    )
}

fn library_body_inner(
    sections: Vec<OrgArtifacts>,
    colors: &std::collections::BTreeMap<OrgId, Option<String>>,
    previews: bool,
    limit: Option<usize>,
    minimal: bool,
) -> serde_json::Value {
    let orgs = sections
        .into_iter()
        .map(|section| {
            let mut items: Vec<_> = section
                .items
                .into_iter()
                .filter(|item| !item.hidden && item.archived_at.is_none())
                .collect();
            items.sort_by(|a, b| {
                b.updated_at
                    .0
                    .cmp(&a.updated_at.0)
                    .then_with(|| a.id.0.cmp(&b.id.0))
            });
            if let Some(limit) = limit {
                items.truncate(limit);
            }
            let artifacts = items
                .iter()
                .map(|item| {
                    let item = crate::model::ArtifactPublicView::from_meta(item);
                    if minimal {
                        return serde_json::json!({
                            "id": item.id.0,
                            "title": item.title,
                        });
                    }
                    let mut row = serde_json::json!({
                        "id": item.id.0,
                        "title": item.title,
                        "category": item.category,
                        "updated_at": item.details.updated_at.0,
                    });
                    if previews {
                        row["content_digest"] = item.details.content_digest.into();
                    }
                    row
                })
                .collect::<Vec<_>>();
            if minimal {
                return serde_json::json!({
                    "org": section.org.0,
                    "artifacts": artifacts,
                });
            }
            serde_json::json!({
                "org": section.org.0,
                "color": library_color(colors, &section.org),
                "artifacts": artifacts,
            })
        })
        .collect::<Vec<_>>();
    serde_json::json!({ "orgs": orgs })
}

async fn gallery_sections(deps: &AppDeps, viewer: &Viewer) -> Result<Vec<OrgArtifacts>, AppError> {
    if viewer.is_admin {
        let grouped = deps.artifacts.list_all_grouped_by_org(true).await?;
        let mut names = Vec::<OrgId>::new();
        for name in deps.admin.org_names().await? {
            if !names.contains(&name) {
                names.push(name);
            }
        }
        for group in &grouped {
            if !names.contains(&group.org) {
                names.push(group.org.clone());
            }
        }
        return Ok(names
            .into_iter()
            .map(|org| OrgArtifacts {
                items: grouped
                    .iter()
                    .find(|group| group.org == org)
                    .map_or_else(Vec::new, |group| group.items.clone()),
                org,
            })
            .collect());
    }

    match viewer.org.as_ref().filter(|org| !org.0.is_empty()) {
        Some(org) => {
            // Keep the owner email in the server-only model and project only the rows this
            // viewer may discover: all visible work plus their own hidden uploads.
            let owner = viewer.email.as_ref().map(|email| email.0.to_lowercase());
            let items = deps
                .artifacts
                .list_org_artifacts(org, true)
                .await?
                .into_iter()
                .filter(|item| {
                    !item.hidden
                        || item.owner_email.as_ref().map(|email| email.to_lowercase()) == owner
                })
                .collect();
            Ok(vec![OrgArtifacts {
                org: org.clone(),
                items,
            }])
        }
        None => Ok(Vec::new()),
    }
}

async fn mark_notifications_seen(State(deps): State<AppDeps>, headers: HeaderMap) -> Response {
    match mark_notifications_seen_result(&deps, &headers).await {
        Ok(response) => response,
        Err(error) => error.into_response(),
    }
}

#[derive(Serialize)]
struct SeenResponse {
    ok: bool,
}

#[derive(Serialize)]
struct NotSignedInResponse<'a> {
    error: &'a str,
}

async fn mark_notifications_seen_result(
    deps: &AppDeps,
    headers: &HeaderMap,
) -> Result<Response, AppError> {
    let viewer = deps.viewer_identity.resolve(headers).await?;
    if !deps
        .ingress
        .allow_verified_viewer(headers, &viewer, ViewerCost::Mutation)
    {
        return Err(AppError::RateLimited);
    }
    let Some(email) = viewer.email.as_ref().filter(|email| !email.0.is_empty()) else {
        return Ok((
            StatusCode::FORBIDDEN,
            Json(NotSignedInResponse {
                error: "Not signed in.",
            }),
        )
            .into_response());
    };
    // Deliberately not best-effort: a failed watermark write fails the request.
    deps.engagement.mark_notifications_seen(email).await?;
    Ok(Json(SeenResponse { ok: true }).into_response())
}

async fn shell(
    State(deps): State<AppDeps>,
    Path(id): Path<String>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Response {
    if uri.path() == "/starters" {
        return super::starters::catalog_or_legacy_shell(&deps, &headers, uri.query()).await;
    }
    match shell_result(&deps, &headers, &id, uri.query()).await {
        Ok(response) => response,
        Err(error) => page_error_response(&deps, error),
    }
}

async fn shell_result(
    deps: &AppDeps,
    headers: &HeaderMap,
    id: &str,
    query: Option<&str>,
) -> Result<Response, AppError> {
    let (viewer, artifact) = resolve_page_artifact(deps, headers, id).await?;
    authorized_shell(deps, headers, viewer, artifact, query).await
}

pub(crate) async fn authorized_shell(
    deps: &AppDeps,
    headers: &HeaderMap,
    viewer: Viewer,
    artifact: AuthorizedArtifact,
    query: Option<&str>,
) -> Result<Response, AppError> {
    // The gallery uses the same authorized controls without opening the artifact.
    // Only a visit to the actual viewer should contribute to audience analytics.
    let inspector_only = headers
        .get("x-artifact-inspector")
        .is_some_and(|value| value == "1");
    let navigation = if inspector_only {
        ArtifactNavigation::default()
    } else {
        record_shell_view(deps, &artifact, &viewer).await;
        shell_navigation(deps, &artifact, &viewer).await?
    };
    let (view_counts, viewers) = shell_analytics(deps, &artifact, &viewer).await;
    let feedback = deps.engagement.list_feedback(&artifact).await?;
    let reaction = deps.engagement.reaction(&artifact, &viewer).await?;
    let org_accent = deps
        .admin
        .color_map()
        .await?
        .get(&artifact.meta().org)
        .cloned()
        .flatten();
    let historical_query = query.is_some_and(|query| {
        url::form_urlencoded::parse(query.as_bytes())
            .any(|(key, _)| key == "v" || key == "revision")
    });
    let cast_enabled = AccessPolicy::is_signed_in(&viewer)
        && !artifact.meta().is_bundle
        && artifact.meta().body_sha256.len() == 64
        && artifact
            .meta()
            .body_sha256
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        && !historical_query
        && deps
            .config
            .cast_ids
            .contains(&(artifact.meta().id.0.clone(), artifact.meta().revision));
    let account = if inspector_only {
        workspace_account(deps, &viewer).await
    } else {
        super::appearance::workspace_with_inbox(deps, &viewer).await
    };
    // A missing registry should leave the current value and manual editor usable.
    let categories = deps
        .admin
        .categories(&artifact.meta().org)
        .await
        .unwrap_or_default();
    let body = deps.pages.shell(&ShellView {
        inspector_only,
        categories,
        account,
        artifact,
        navigation,
        reaction: Reaction {
            favorite: reaction.favorite,
            vote: reaction.vote,
        },
        feedback,
        view_counts,
        viewers,
        viewer_display_name: match viewer.email.as_ref() {
            Some(email) => deps.admin.email_display_name(email).await?,
            None => None,
        },
        viewer,
        org_accent,
        cast_enabled,
    })?;
    let mut response = super::workspace::page_html(headers, body).await;
    response.headers_mut().insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(SHELL_FRAME_POLICY),
    );
    if inspector_only {
        response
            .headers_mut()
            .insert("x-artifact-inspector", HeaderValue::from_static("1"));
    }
    Ok(response)
}

async fn record_shell_view(deps: &AppDeps, artifact: &AuthorizedArtifact, viewer: &Viewer) {
    if viewer
        .email
        .as_ref()
        .is_some_and(|email| !email.0.is_empty())
        && let Err(error) = deps.engagement.record_view(artifact, viewer).await
    {
        tracing::warn!(
            artifact_id = %artifact.meta().id,
            error = %error,
            "view analytics record failed (ignored)"
        );
    }
}

async fn shell_analytics(
    deps: &AppDeps,
    artifact: &AuthorizedArtifact,
    viewer: &Viewer,
) -> (ViewCounts, Option<Vec<crate::model::ViewerView>>) {
    let mut view_counts = ViewCounts::default();
    let mut viewers = None;
    match deps.engagement.view_counts(artifact).await {
        Ok(counts) => {
            view_counts = counts;
            if viewer.is_admin {
                match deps.engagement.viewers(artifact).await {
                    Ok(rows) => viewers = Some(rows),
                    Err(error) => tracing::warn!(
                        artifact_id = %artifact.meta().id,
                        error = %error,
                        "view analytics shell read failed (ignored)"
                    ),
                }
            }
        }
        Err(error) => tracing::warn!(
            artifact_id = %artifact.meta().id,
            error = %error,
            "view analytics shell read failed (ignored)"
        ),
    }
    (view_counts, viewers)
}

async fn shell_navigation(
    deps: &AppDeps,
    artifact: &AuthorizedArtifact,
    viewer: &Viewer,
) -> Result<ArtifactNavigation, AppError> {
    // An archived artifact steps through the archive, everything else through the library.
    let archived = artifact.meta().archived_at.is_some();
    let ids = if viewer.is_admin {
        deps.artifacts
            .list_org_ids(&artifact.meta().org, true, archived)
            .await?
    } else {
        let owner = viewer.email.as_ref().map(|email| email.0.to_lowercase());
        deps.artifacts
            .list_org_artifacts(&artifact.meta().org, true)
            .await?
            .into_iter()
            .filter(|item| {
                item.archived_at.is_some() == archived
                    && (!item.hidden
                        || item.owner_email.as_ref().map(|email| email.to_lowercase()) == owner)
            })
            .map(|item| item.id)
            .collect()
    };
    Ok(artifact_navigation(&ids, &artifact.meta().id))
}

fn artifact_navigation(ids: &[ArtifactId], current_id: &ArtifactId) -> ArtifactNavigation {
    let position = ids.iter().position(|candidate| candidate == current_id);
    let active = position.filter(|_| ids.len() > 1);
    ArtifactNavigation {
        previous_id: active.map(|i| ids[(i + ids.len() - 1) % ids.len()].clone()),
        next_id: active.map(|i| ids[(i + 1) % ids.len()].clone()),
        index: position.map_or(1, |index| index + 1),
        total: ids.len().max(1),
    }
}

#[cfg(test)]
mod library_tests {
    use super::{
        GalleryCards, artifact_navigation, cover_library_body, gallery_cards, library_body,
    };
    use crate::model::{ArtifactId, ArtifactMeta, OrgArtifacts, OrgId, Timestamp};

    fn meta(id: &str, updated: &str, hidden: bool) -> ArtifactMeta {
        ArtifactMeta {
            title: format!("Title {id}"),
            bytes: 1,
            created_at: Timestamp(updated.into()),
            updated_at: Timestamp(updated.into()),
            category: "Family".into(),
            hidden,
            ..ArtifactMeta::fixture(id, "acme")
        }
    }

    #[test]
    fn only_an_unfiltered_page_starts_with_part_of_the_library() {
        for query in [
            None,
            Some(""),
            Some("browse=1"),
            Some("browse=1&inbox=1&return=%2Fa"),
            Some("deleted=1"),
        ] {
            assert_eq!(gallery_cards(query), GalleryCards::First, "{query:?}");
        }
        for query in [
            "cards=all",
            "browse=1&view=favorites",
            "q=a",
            "collection=c",
            "folders=1&browse=1",
            "sort=title",
            "other=1",
        ] {
            assert_eq!(gallery_cards(Some(query)), GalleryCards::All, "{query}");
        }
        assert_eq!(gallery_cards(Some("cards=list")), GalleryCards::List);
    }

    #[test]
    fn artifact_navigation_wraps_without_changing_order_or_single_item_behavior() {
        let ids = ["first", "middle", "last"].map(ArtifactId::from);
        for (i, prev, next) in [(0, 2, 1), (1, 0, 2), (2, 1, 0)] {
            let nav = artifact_navigation(&ids, &ids[i]);
            assert_eq!(nav.previous_id.as_ref(), Some(&ids[prev]));
            assert_eq!(nav.next_id.as_ref(), Some(&ids[next]));
            assert_eq!((nav.index, nav.total), (i + 1, 3));
        }
        for list in [&ids[..0], &ids[..1], &ids[1..]] {
            let nav = artifact_navigation(list, &ids[0]);
            assert_eq!(nav.previous_id, None);
            assert_eq!(nav.next_id, None);
            assert_eq!((nav.index, nav.total), (1, list.len().max(1)));
        }
    }

    #[test]
    fn library_lists_visible_artifacts_newest_first() {
        let colors =
            std::collections::BTreeMap::from([(OrgId("acme".into()), Some("#1F5F8B".to_owned()))]);
        let body = library_body(
            vec![OrgArtifacts {
                org: OrgId("acme".into()),
                items: vec![
                    meta("old", "2026-10-01T00:00:00Z", false),
                    meta("new", "2026-10-18T00:00:00Z", false),
                    meta("draft", "2026-10-18T01:00:00Z", true),
                ],
            }],
            &colors,
            false,
        );
        assert_eq!(
            body,
            serde_json::json!({"orgs":[{"org":"acme","color":"#1F5F8B","artifacts":[
                {"id":"new","title":"Title new","category":"Family","updated_at":"2026-10-18T00:00:00Z"},
                {"id":"old","title":"Title old","category":"Family","updated_at":"2026-10-01T00:00:00Z"}
            ]}]})
        );
    }

    #[test]
    fn cover_library_lists_every_visible_artifact_newest_first_with_only_picker_fields() {
        let mut items: Vec<_> = (0..250)
            .map(|i| {
                meta(
                    &format!("a{i:03}"),
                    &format!("2026-01-01T00:00:00.{i:06}Z"),
                    false,
                )
            })
            .collect();
        items.push(meta("hidden-newest", "2026-01-01T00:00:00.999999Z", true));
        let mut archived = meta("archived-newest", "2026-01-01T00:00:00.999998Z", false);
        archived.archived_at = Some(Timestamp("2026-01-02T00:00:00Z".into()));
        items.push(archived);
        let mut beta = meta("beta-one", "2026-01-01T00:00:00.000001Z", false);
        beta.org = OrgId("beta".into());
        let body = cover_library_body(vec![
            OrgArtifacts {
                org: OrgId("acme".into()),
                items,
            },
            OrgArtifacts {
                org: OrgId("beta".into()),
                items: vec![beta],
            },
        ]);
        let orgs = body["orgs"].as_array().expect("orgs");
        assert_eq!(orgs.len(), 2);
        // No color, category or updated_at: the picker reads only org, id and title.
        assert_eq!(orgs[0].get("color"), None);
        let artifacts = orgs[0]["artifacts"].as_array().expect("artifacts");
        assert_eq!(artifacts.len(), 250);
        let ids: Vec<_> = artifacts
            .iter()
            .map(|row| row["id"].as_str().expect("id"))
            .collect();
        assert_eq!(ids.first(), Some(&"a249"));
        assert_eq!(ids.last(), Some(&"a000"));
        assert!(!ids.contains(&"hidden-newest"));
        assert!(!ids.contains(&"archived-newest"));
        assert_eq!(
            artifacts[0],
            serde_json::json!({"id": "a249", "title": "Title a249"})
        );
        assert_eq!(
            orgs[1],
            serde_json::json!({
                "org": "beta",
                "artifacts": [{"id": "beta-one", "title": "Title beta-one"}]
            })
        );
    }

    #[test]
    fn library_caps_each_organization() {
        let items = (0..250)
            .map(|i| meta(&format!("a{i:03}"), "2026-10-01T00:00:00Z", false))
            .collect();
        let colors =
            std::collections::BTreeMap::from([(OrgId("acme".into()), Some("red; x".to_owned()))]);
        let body = library_body(
            vec![OrgArtifacts {
                org: OrgId("acme".into()),
                items,
            }],
            &colors,
            false,
        );
        assert_eq!(body["orgs"][0]["color"], serde_json::Value::Null);
        assert_eq!(body["orgs"][0]["artifacts"].as_array().unwrap().len(), 200);
    }
}

#[cfg(test)]
mod public_projection_tests {
    #[test]
    fn public_projection_library_bytes() {
        let colors = std::collections::BTreeMap::new();
        let sections = vec![crate::model::OrgArtifacts {
            org: "acme".into(),
            items: vec![crate::model::ArtifactMeta::fixture("a", "acme")],
        }];
        assert_eq!(
            super::library_body(sections, &colors, false).to_string(),
            r#"{"orgs":[{"artifacts":[{"category":"","id":"a","title":"Artifact","updated_at":""}],"color":null,"org":"acme"}]}"#
        );
    }
}
