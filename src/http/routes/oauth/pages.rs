//! Browser pages behind Cloudflare Access: consent and connected apps.

use std::time::Duration;

use axum::{
    extract::{Path, Query, Request, State, rejection::QueryRejection},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{Html, IntoResponse, Response},
};
use serde::Deserialize;

use crate::{
    AppDeps,
    http::ingress::read_body_limited,
    model::Viewer,
    render::oauth::{consent_page, grants_page, message_page},
    security::oauth_server::{AuthorizeOutcome, AuthorizeQuery, ConsentDecision},
};

use super::{no_store, not_configured, server};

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

fn message(deps: &AppDeps, status: StatusCode, title: &str, text: &str) -> Response {
    match message_page(&deps.config, title, text) {
        Ok(html) => page(status, html, None),
        Err(error) => error.into_response(),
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
            StatusCode::UNAUTHORIZED,
            "Sign in required",
            "Sign in to your organization, then start again from the app.",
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

fn outcome_response(deps: &AppDeps, outcome: AuthorizeOutcome) -> Response {
    match outcome {
        AuthorizeOutcome::Redirect(location) => redirect(&location),
        AuthorizeOutcome::ErrorPage(text) => message(
            deps,
            StatusCode::BAD_REQUEST,
            "This request cannot continue",
            text,
        ),
        AuthorizeOutcome::Consent(view) => match consent_page(&deps.config, &view) {
            Ok(html) => page(StatusCode::OK, html, Some(&view.redirect_origin)),
            Err(error) => error.into_response(),
        },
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
            StatusCode::BAD_REQUEST,
            "This request cannot continue",
            "The authorization request is malformed or repeats a parameter.",
        );
    };
    let viewer = match signed_in_viewer(&deps, &headers).await {
        Ok(viewer) => viewer,
        Err(response) => return response,
    };
    match server.begin_authorization(&query, &viewer).await {
        Ok(outcome) => outcome_response(&deps, outcome),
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
            StatusCode::BAD_REQUEST,
            "This request cannot continue",
            "The consent form was malformed. Start again from the app.",
        );
    };
    match server.decide(&decision, &viewer).await {
        Ok(outcome) => outcome_response(&deps, outcome),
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
        grants_page(&deps.config, &email, &grants, revoked)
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
            StatusCode::BAD_REQUEST,
            "The app was not revoked",
            "The form was malformed. Reload Connected apps and try again.",
        );
    };
    match server
        .revoke_for_viewer(&viewer, &grant_id, &form.token)
        .await
    {
        Ok(true) => redirect("/settings/oauth?revoked=1"),
        Ok(false) => message(
            &deps,
            StatusCode::NOT_FOUND,
            "The app was not revoked",
            "That connection does not exist or is already revoked. Reload Connected apps.",
        ),
        Err(error) => error.into_response(),
    }
}
