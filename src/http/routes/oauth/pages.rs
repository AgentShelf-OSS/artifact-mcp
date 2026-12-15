//! Browser pages behind Cloudflare Access: consent and connected apps.
//!
//! Signed-in pages use the viewer's saved workspace appearance. Requests without a verified
//! account render with the browser's saved or system theme and never read account settings.

use std::time::Duration;

use axum::{
    extract::{Path, Query, Request, State, rejection::QueryRejection},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{Html, IntoResponse, Response},
};
use serde::Deserialize;

use crate::{
    AppDeps,
    http::{ingress::read_body_limited, routes::appearance::workspace_account},
    model::Viewer,
    ports::collections::ViewerAppearance,
    render::oauth::{GrantsViewer, PageMessage, consent_page, grants_page, message_page},
    security::oauth_server::{AuthorizeOutcome, AuthorizeQuery, ConsentDecision},
};

use super::{no_store, not_configured, server};

const CONNECTION_REQUEST: &str = "Connection request";
const CONNECTED_APPS: &str = "Connected apps";

/// Largest accepted consent or revoke form.
const MAX_FORM_BYTES: usize = 8 * 1024;

/// Security headers for every OAuth page. `form_origin` is the client origin the consent form
/// may redirect to after submission.
fn page(status: StatusCode, html: String, form_origin: Option<&str>) -> Response {
    let mut response = no_store((status, Html(html)).into_response());
    let form_action =
        form_origin.map_or_else(|| "'self'".to_owned(), |origin| format!("'self' {origin}"));
    let policy = format!(
        "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; font-src 'self'; img-src data:; form-action {form_action}; frame-ancestors 'none'; base-uri 'none'"
    );
    let headers = response.headers_mut();
    if let Ok(policy) = HeaderValue::from_str(&policy) {
        headers.insert(header::CONTENT_SECURITY_POLICY, policy);
    }
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response
}

/// A message page. `appearance` is present only for a verified, signed-in viewer.
fn message(
    deps: &AppDeps,
    appearance: Option<&ViewerAppearance>,
    status: StatusCode,
    message: &PageMessage<'_>,
) -> Response {
    match message_page(&deps.config, appearance, message) {
        Ok(html) => page(status, html, None),
        Err(error) => error.into_response(),
    }
}

/// The saved appearance of a signed-in viewer. Anonymous requests never read account settings.
async fn viewer_appearance(deps: &AppDeps, viewer: &Viewer) -> ViewerAppearance {
    workspace_account(deps, viewer).await.appearance
}

/// The account appearance for a page rendered before the route resolved its viewer.
async fn request_appearance(deps: &AppDeps, headers: &HeaderMap) -> Option<ViewerAppearance> {
    match deps.viewer_identity.resolve(headers).await {
        Ok(viewer) if viewer.email.is_some() => Some(viewer_appearance(deps, &viewer).await),
        _ => None,
    }
}

fn redirect(location: &str) -> Response {
    let mut response = StatusCode::SEE_OTHER.into_response();
    match HeaderValue::from_str(location) {
        Ok(value) => {
            response.headers_mut().insert(header::LOCATION, value);
            no_store(response)
        }
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

async fn signed_in_viewer(deps: &AppDeps, headers: &HeaderMap) -> Result<Viewer, Response> {
    match deps.viewer_identity.resolve(headers).await {
        Ok(viewer) if viewer.email.is_some() => Ok(viewer),
        Ok(_) => Err(message(
            deps,
            None,
            StatusCode::UNAUTHORIZED,
            &PageMessage {
                kicker: CONNECTION_REQUEST,
                title: "Sign in required",
                text: "Sign in to your organization, then start again from the app.",
            },
        )),
        Err(error) => Err(error.into_response()),
    }
}

fn parse_form<T: for<'de> Deserialize<'de>>(body: &[u8]) -> Option<T> {
    if body.len() > MAX_FORM_BYTES {
        return None;
    }
    let mut seen = std::collections::BTreeSet::new();
    for (key, _) in url::form_urlencoded::parse(body) {
        if !seen.insert(key.into_owned()) {
            return None;
        }
    }
    let pairs: Vec<(String, String)> = url::form_urlencoded::parse(body).into_owned().collect();
    let object: serde_json::Map<String, serde_json::Value> = pairs
        .into_iter()
        .map(|(key, value)| (key, serde_json::Value::String(value)))
        .collect();
    serde_json::from_value(serde_json::Value::Object(object)).ok()
}

/// Read a form body with the ingress deadline, so a stalled upload releases its admission permit.
async fn read_form(deps: &AppDeps, request: Request) -> (HeaderMap, Option<Vec<u8>>) {
    let (parts, body) = request.into_parts();
    let bytes = read_body_limited(
        body,
        MAX_FORM_BYTES,
        Duration::from_millis(deps.config.ingress.read_timeout_ms),
    )
    .await
    .ok();
    (parts.headers, bytes)
}

async fn outcome_response(deps: &AppDeps, viewer: &Viewer, outcome: AuthorizeOutcome) -> Response {
    match outcome {
        AuthorizeOutcome::Redirect(location) => redirect(&location),
        AuthorizeOutcome::ErrorPage(text) => message(
            deps,
            Some(&viewer_appearance(deps, viewer).await),
            StatusCode::BAD_REQUEST,
            &PageMessage {
                kicker: CONNECTION_REQUEST,
                title: "This request cannot continue",
                text,
            },
        ),
        AuthorizeOutcome::Consent(view) => {
            let appearance = viewer_appearance(deps, viewer).await;
            match consent_page(&deps.config, &view, &appearance) {
                Ok(html) => page(StatusCode::OK, html, Some(&view.redirect_origin)),
                Err(error) => error.into_response(),
            }
        }
    }
}

pub(super) async fn authorize(
    State(deps): State<AppDeps>,
    query: Result<Query<AuthorizeQuery>, QueryRejection>,
    headers: HeaderMap,
) -> Response {
    let Some(server) = server(&deps) else {
        return not_configured();
    };
    let Ok(Query(query)) = query else {
        return message(
            &deps,
            request_appearance(&deps, &headers).await.as_ref(),
            StatusCode::BAD_REQUEST,
            &PageMessage {
                kicker: CONNECTION_REQUEST,
                title: "This request cannot continue",
                text: "The authorization request is malformed or repeats a parameter.",
            },
        );
    };
    let viewer = match signed_in_viewer(&deps, &headers).await {
        Ok(viewer) => viewer,
        Err(response) => return response,
    };
    match server.begin_authorization(&query, &viewer).await {
        Ok(outcome) => outcome_response(&deps, &viewer, outcome).await,
        Err(error) => error.into_response(),
    }
}

pub(super) async fn decide(State(deps): State<AppDeps>, request: Request) -> Response {
    let Some(server) = server(&deps) else {
        return not_configured();
    };
    let (headers, body) = read_form(&deps, request).await;
    let viewer = match signed_in_viewer(&deps, &headers).await {
        Ok(viewer) => viewer,
        Err(response) => return response,
    };
    let Some(decision) = body.as_deref().and_then(parse_form::<ConsentDecision>) else {
        return message(
            &deps,
            Some(&viewer_appearance(&deps, &viewer).await),
            StatusCode::BAD_REQUEST,
            &PageMessage {
                kicker: CONNECTION_REQUEST,
                title: "This request cannot continue",
                text: "The consent form was malformed. Start again from the app.",
            },
        );
    };
    match server.decide(&decision, &viewer).await {
        Ok(outcome) => outcome_response(&deps, &viewer, outcome).await,
        Err(error) => error.into_response(),
    }
}

#[derive(Deserialize)]
pub(super) struct GrantsQuery {
    revoked: Option<String>,
}

pub(super) async fn grants(
    State(deps): State<AppDeps>,
    query: Result<Query<GrantsQuery>, QueryRejection>,
    headers: HeaderMap,
) -> Response {
    let Some(server) = server(&deps) else {
        return not_configured();
    };
    let viewer = match signed_in_viewer(&deps, &headers).await {
        Ok(viewer) => viewer,
        Err(response) => return response,
    };
    let email = viewer
        .email
        .as_ref()
        .map(|email| email.0.clone())
        .unwrap_or_default();
    let revoked = query.is_ok_and(|Query(query)| query.revoked.as_deref() == Some("1"));
    let rendered = async {
        let grants = server.grants_for_viewer(&viewer).await?;
        let appearance = viewer_appearance(&deps, &viewer).await;
        grants_page(
            &deps.config,
            &GrantsViewer {
                email: &email,
                is_admin: viewer.is_admin,
                appearance: &appearance,
            },
            &grants,
            revoked,
        )
    }
    .await;
    match rendered {
        Ok(html) => page(StatusCode::OK, html, None),
        Err(error) => error.into_response(),
    }
}

#[derive(Deserialize)]
struct RevokeForm {
    token: String,
}

pub(super) async fn revoke_grant(
    State(deps): State<AppDeps>,
    Path(grant_id): Path<String>,
    request: Request,
) -> Response {
    let Some(server) = server(&deps) else {
        return not_configured();
    };
    let (headers, body) = read_form(&deps, request).await;
    let viewer = match signed_in_viewer(&deps, &headers).await {
        Ok(viewer) => viewer,
        Err(response) => return response,
    };
    let Some(form) = body.as_deref().and_then(parse_form::<RevokeForm>) else {
        return message(
            &deps,
            Some(&viewer_appearance(&deps, &viewer).await),
            StatusCode::BAD_REQUEST,
            &PageMessage {
                kicker: CONNECTED_APPS,
                title: "The app was not revoked",
                text: "The form was malformed. Reload Connected apps and try again.",
            },
        );
    };
    match server
        .revoke_for_viewer(&viewer, &grant_id, &form.token)
        .await
    {
        Ok(true) => redirect("/settings/oauth?revoked=1"),
        Ok(false) => message(
            &deps,
            Some(&viewer_appearance(&deps, &viewer).await),
            StatusCode::NOT_FOUND,
            &PageMessage {
                kicker: CONNECTED_APPS,
                title: "The app was not revoked",
                text: "That connection does not exist or is already revoked. Reload Connected apps.",
            },
        ),
        Err(error) => error.into_response(),
    }
}
