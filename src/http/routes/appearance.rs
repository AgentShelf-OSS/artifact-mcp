//! Account-only appearance settings for the trusted workspace and viewer chrome.

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Request, State, rejection::JsonRejection},
    http::{HeaderMap, HeaderValue, Uri, header},
    middleware::Next,
    response::{IntoResponse, Response},
    routing::get,
};

use serde_json::Value;

use crate::{
    AppDeps,
    error::AppError,
    http::ingress::ViewerCost,
    model::{EmailAddress, Viewer},
    ports::collections::{AppearancePatch, ViewerAppearance},
    render::view_models::WorkspaceAccountView,
    security::access::AccessPolicy,
};

const PATH: &str = "/api/me/appearance";

pub(crate) fn router() -> Router<AppDeps> {
    Router::new()
        .route(PATH, get(read).patch(patch))
        .layer(DefaultBodyLimit::max(1024))
}

/// This outer response layer also covers denials from admission and request authenticity.
pub(crate) async fn private_response(request: Request, next: Next) -> Response {
    let is_appearance = request.uri().path() == PATH;
    let mut response = next.run(request).await;
    if is_appearance {
        response.headers_mut().insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("private, no-store"),
        );
    }
    response
}

/// A preference failure must leave authenticated pages usable in Library.
pub(crate) async fn workspace_account(deps: &AppDeps, viewer: &Viewer) -> WorkspaceAccountView {
    let Some(email) = viewer
        .email
        .as_ref()
        .filter(|_| AccessPolicy::is_signed_in(viewer))
    else {
        return WorkspaceAccountView::default();
    };
    let appearance = match deps.collections.appearance(email).await {
        Ok(appearance) => appearance,
        Err(error) => {
            tracing::warn!(%error, "viewer appearance unavailable");
            ViewerAppearance::default()
        }
    };
    WorkspaceAccountView {
        appearance,
        connected_apps: deps.oauth_server.is_some(),
        unread_notifications: None,
    }
}

/// A failed badge lookup must not make an otherwise usable artifact unavailable.
/// The gallery itself requires a complete inbox and fetches the count there.
pub(crate) async fn workspace_with_inbox(deps: &AppDeps, viewer: &Viewer) -> WorkspaceAccountView {
    let mut account = workspace_account(deps, viewer).await;
    if AccessPolicy::is_signed_in(viewer) {
        account.unread_notifications = match deps.engagement.unread_notifications(viewer).await {
            Ok(count) => Some(count),
            Err(error) => {
                tracing::warn!(%error, "workspace unread count unavailable");
                None
            }
        };
    }
    account
}

async fn account(
    deps: &AppDeps,
    headers: &HeaderMap,
    uri: &Uri,
    cost: ViewerCost,
) -> Result<EmailAddress, AppError> {
    let viewer = deps.viewer_identity.resolve(headers).await?;
    if !deps.ingress.allow_verified_viewer(headers, &viewer, cost) {
        return Err(AppError::RateLimited);
    }
    let Some(email) = viewer.email.filter(|email| !email.0.is_empty()) else {
        return Err(AppError::Unauthorized("Not signed in".into()));
    };
    if uri.query().is_some_and(|query| !query.is_empty()) {
        return Err(AppError::Validation(
            "appearance does not accept query parameters".into(),
        ));
    }
    Ok(email)
}

async fn read(
    State(deps): State<AppDeps>,
    headers: HeaderMap,
    uri: Uri,
) -> Result<Json<ViewerAppearance>, AppError> {
    let email = account(&deps, &headers, &uri, ViewerCost::Read).await?;
    deps.collections.appearance(&email).await.map(Json)
}

async fn patch(
    State(deps): State<AppDeps>,
    headers: HeaderMap,
    uri: Uri,
    body: Result<Json<Value>, JsonRejection>,
) -> Response {
    let email = match account(&deps, &headers, &uri, ViewerCost::Mutation).await {
        Ok(email) => email,
        Err(error) => return error.into_response(),
    };
    let Json(value) = match body {
        Ok(body) => body,
        Err(error) => return error.into_response(),
    };
    if !value.is_object() {
        return AppError::Validation("appearance patch must be an object".into()).into_response();
    }
    let Ok(patch) = serde_json::from_value::<AppearancePatch>(value) else {
        return AppError::Validation("invalid appearance settings".into()).into_response();
    };
    if patch.is_empty() {
        return AppError::Validation("appearance patch must contain a setting".into())
            .into_response();
    }
    deps.collections
        .patch_appearance(&email, patch)
        .await
        .map(Json)
        .into_response()
}
