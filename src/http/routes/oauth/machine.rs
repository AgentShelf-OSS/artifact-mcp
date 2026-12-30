//! Machine endpoints: metadata, JWKS, registration, token, revocation and userinfo.

use std::{collections::BTreeMap, time::Duration};

use axum::{
    Json,
    extract::{Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::json;

use crate::{
    AppDeps,
    http::ingress::{BodyReadError, read_body_limited},
    security::oauth_server::{ClientCredentials, OAuthError, PresentedAuth, TokenRequest},
};

use super::{no_store, not_configured, server};

/// Largest accepted request body for every machine endpoint.
const MAX_BODY_BYTES: usize = 16 * 1024;

fn oauth_error(error: &OAuthError) -> Response {
    let status = match error {
        OAuthError::InvalidClient => StatusCode::UNAUTHORIZED,
        OAuthError::TemporarilyUnavailable => StatusCode::SERVICE_UNAVAILABLE,
        OAuthError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        _ => StatusCode::BAD_REQUEST,
    };
    if let OAuthError::Internal(inner) = error {
        tracing::error!(error = %inner, "OAuth endpoint failed");
    }
    let mut response = (
        status,
        Json(json!({ "error": error.code(), "error_description": error.description() })),
    )
        .into_response();
    if status == StatusCode::UNAUTHORIZED {
        response.headers_mut().insert(
            header::WWW_AUTHENTICATE,
            HeaderValue::from_static("Basic realm=\"oauth\""),
        );
    }
    no_store(response)
}

/// Read a bounded body before any state change. The deadline releases the ingress mutation
/// permit held for this request even when an unauthenticated client stalls its upload.
async fn read_body(deps: &AppDeps, request: Request) -> Result<(HeaderMap, Vec<u8>), Response> {
    let (parts, body) = request.into_parts();
    match read_body_limited(
        body,
        MAX_BODY_BYTES,
        Duration::from_millis(deps.config.ingress.read_timeout_ms),
    )
    .await
    {
        Ok(bytes) => Ok((parts.headers, bytes)),
        Err(BodyReadError::Timeout) => Err(no_store(
            (
                StatusCode::REQUEST_TIMEOUT,
                Json(json!({ "error": "invalid_request", "error_description": "request timeout" })),
            )
                .into_response(),
        )),
        Err(_) => Err(oauth_error(&OAuthError::InvalidRequest(
            "request body is too large or unreadable",
        ))),
    }
}

/// Parse a form body. A repeated parameter is an error (RFC 6749 §3.1).
fn parse_form(bytes: &[u8]) -> Result<BTreeMap<String, String>, OAuthError> {
    let mut form = BTreeMap::new();
    for (key, value) in url::form_urlencoded::parse(bytes) {
        if form.insert(key.into_owned(), value.into_owned()).is_some() {
            return Err(OAuthError::InvalidRequest("a parameter is repeated"));
        }
    }
    Ok(form)
}

/// Decode one `application/x-www-form-urlencoded` component of HTTP Basic credentials
/// (RFC 6749 §2.3.1).
fn form_decode(raw: &str) -> Option<String> {
    if raw.contains(['&', '=']) {
        return None;
    }
    url::form_urlencoded::parse(format!("v={raw}").as_bytes())
        .next()
        .map(|(_, value)| value.into_owned())
}

fn basic_credentials(headers: &HeaderMap) -> Result<Option<(String, String)>, OAuthError> {
    let Some(value) = headers.get(header::AUTHORIZATION) else {
        return Ok(None);
    };
    let value = value
        .to_str()
        .map_err(|_| OAuthError::InvalidClient)?
        .trim();
    let Some((scheme, encoded)) = value.split_once(' ') else {
        return Ok(None);
    };
    if !scheme.eq_ignore_ascii_case("basic") {
        return Ok(None);
    }
    let decoded = STANDARD
        .decode(encoded.trim())
        .ok()
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .ok_or(OAuthError::InvalidClient)?;
    let (id, secret) = decoded.split_once(':').ok_or(OAuthError::InvalidClient)?;
    match (form_decode(id), form_decode(secret)) {
        (Some(id), Some(secret)) => Ok(Some((id, secret))),
        _ => Err(OAuthError::InvalidClient),
    }
}

/// Client credentials from HTTP Basic or the form body. Using both secret methods at once is an
/// error (RFC 6749 §2.3).
fn client_credentials(
    headers: &HeaderMap,
    form: &BTreeMap<String, String>,
) -> Result<ClientCredentials, OAuthError> {
    let body_id = form.get("client_id").cloned();
    let body_secret = form.get("client_secret").cloned();
    if let Some((id, secret)) = basic_credentials(headers)? {
        if body_secret.is_some() {
            return Err(OAuthError::InvalidRequest(
                "use exactly one client authentication method",
            ));
        }
        if body_id.as_deref().is_some_and(|body_id| body_id != id) {
            return Err(OAuthError::InvalidClient);
        }
        return Ok(ClientCredentials {
            client_id: Some(id),
            secret: Some(secret),
            auth: PresentedAuth::Basic,
        });
    }
    let auth = if body_secret.is_some() {
        PresentedAuth::Post
    } else {
        PresentedAuth::None
    };
    Ok(ClientCredentials {
        client_id: body_id,
        secret: body_secret,
        auth,
    })
}

pub(super) async fn metadata(State(deps): State<AppDeps>) -> Response {
    let Some(server) = server(&deps) else {
        return not_configured();
    };
    let mut response = Json(server.metadata()).into_response();
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=300"),
    );
    response
}

pub(super) async fn jwks(State(deps): State<AppDeps>) -> Response {
    let Some(server) = server(&deps) else {
        return not_configured();
    };
    let mut response = Json(server.keys().jwks().clone()).into_response();
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=300"),
    );
    response
}

pub(super) async fn register(State(deps): State<AppDeps>, request: Request) -> Response {
    let Some(server) = server(&deps) else {
        return not_configured();
    };
    let (_, body) = match read_body(&deps, request).await {
        Ok(read) => read,
        Err(response) => return response,
    };
    let Ok(metadata) = serde_json::from_slice::<serde_json::Value>(&body) else {
        return oauth_error(&OAuthError::InvalidClientMetadata(
            "registration body must be JSON",
        ));
    };
    match server.register(&metadata).await {
        Ok(registered) => no_store((StatusCode::CREATED, Json(registered)).into_response()),
        Err(error) => oauth_error(&error),
    }
}

pub(super) async fn token(State(deps): State<AppDeps>, request: Request) -> Response {
    let Some(server) = server(&deps) else {
        return not_configured();
    };
    let (headers, body) = match read_body(&deps, request).await {
        Ok(read) => read,
        Err(response) => return response,
    };
    let result = async {
        let mut form = parse_form(&body)?;
        let credentials = client_credentials(&headers, &form)?;
        let token_request = TokenRequest {
            grant_type: form.remove("grant_type"),
            code: form.remove("code"),
            redirect_uri: form.remove("redirect_uri"),
            code_verifier: form.remove("code_verifier"),
            refresh_token: form.remove("refresh_token"),
            resource: form.remove("resource"),
            scope: form.remove("scope"),
        };
        server.token(&credentials, &token_request).await
    }
    .await;
    match result {
        Ok(issued) => no_store(Json(issued.body()).into_response()),
        Err(error) => oauth_error(&error),
    }
}

pub(super) async fn revoke(State(deps): State<AppDeps>, request: Request) -> Response {
    let Some(server) = server(&deps) else {
        return not_configured();
    };
    let (headers, body) = match read_body(&deps, request).await {
        Ok(read) => read,
        Err(response) => return response,
    };
    let result = async {
        let form = parse_form(&body)?;
        let credentials = client_credentials(&headers, &form)?;
        server
            .revoke(&credentials, form.get("token").map(String::as_str))
            .await
    }
    .await;
    match result {
        Ok(()) => no_store(StatusCode::OK.into_response()),
        Err(error) => oauth_error(&error),
    }
}

fn bearer(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?.trim();
    let (scheme, token) = value.split_once(' ')?;
    scheme
        .eq_ignore_ascii_case("bearer")
        .then(|| token.trim())
        .filter(|token| !token.is_empty())
}

pub(super) async fn userinfo(State(deps): State<AppDeps>, headers: HeaderMap) -> Response {
    let Some(server) = server(&deps) else {
        return not_configured();
    };
    let invalid = || {
        let mut response = StatusCode::UNAUTHORIZED.into_response();
        response.headers_mut().insert(
            header::WWW_AUTHENTICATE,
            HeaderValue::from_static("Bearer error=\"invalid_token\""),
        );
        no_store(response)
    };
    let Some(token) = bearer(&headers) else {
        return invalid();
    };
    match server.userinfo(token).await {
        Ok(Some(body)) => no_store(Json(body).into_response()),
        Ok(None) => invalid(),
        Err(error) => oauth_error(&OAuthError::Internal(error)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_form_parameters_are_rejected() {
        assert!(parse_form(b"a=1&b=2").is_ok());
        assert!(parse_form(b"a=1&a=2").is_err());
    }

    #[test]
    fn basic_credentials_are_form_decoded() {
        let mut headers = HeaderMap::new();
        let encoded = STANDARD.encode("my%20client:s%3Acret");
        headers.insert(
            header::AUTHORIZATION,
            HeaderValue::from_str(&format!("Basic {encoded}")).expect("header"),
        );
        assert_eq!(
            basic_credentials(&headers).expect("parsed"),
            Some(("my client".to_owned(), "s:cret".to_owned()))
        );
    }

    #[test]
    fn two_secret_methods_are_rejected() {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::AUTHORIZATION,
            HeaderValue::from_str(&format!("Basic {}", STANDARD.encode("a:b"))).expect("header"),
        );
        let form = BTreeMap::from([("client_secret".to_owned(), "b".to_owned())]);
        assert!(matches!(
            client_credentials(&headers, &form),
            Err(OAuthError::InvalidRequest(_))
        ));
    }
}
