//! Built-in OAuth authorization-server routes (ADR-0027).
//!
//! Every route answers 404 when the server is not configured, so a deployment without
//! `MCP_OAUTH_AS_SIGNING_KEY` exposes no new surface.
//!
//! | Route | Cloudflare Access | Caller |
//! |---|---|---|
//! | `GET /.well-known/oauth-authorization-server` | bypass | OAuth client |
//! | `GET /oauth/jwks` | bypass | resource servers, clients |
//! | `POST /oauth/register` | bypass | OAuth client |
//! | `POST /oauth/token` | bypass | OAuth client |
//! | `POST /oauth/revoke` | bypass | OAuth client |
//! | `GET /oauth/userinfo` | bypass | OAuth client |
//! | `GET, POST /oauth/authorize` | protected | person's browser |
//! | `GET /settings/oauth`, `POST /settings/oauth/grants/{id}/revoke` | protected | person's browser |

use std::sync::Arc;

use axum::{
    Router,
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};

use crate::{AppDeps, security::oauth_server::OAuthServer};

mod machine;
mod pages;

/// Paths that must bypass Cloudflare Access. `docs/DEPLOY-CLOUDFLARE.md` lists the same set.
pub const ACCESS_BYPASS_PATHS: [&str; 6] = [
    "/.well-known/oauth-authorization-server",
    "/oauth/jwks",
    "/oauth/register",
    "/oauth/token",
    "/oauth/revoke",
    "/oauth/userinfo",
];

/// Machine endpoints authenticate with client credentials or bearer tokens, never ambient
/// browser cookies. The same-origin mutation gate skips them, as it skips `/mcp`.
#[must_use]
pub fn is_machine_mutation_path(path: &str) -> bool {
    matches!(
        path,
        "/oauth/register" | "/oauth/token" | "/oauth/revoke" | "/oauth/userinfo"
    )
}

/// Browser form posts that carry their own single-use ticket or HMAC form token. The mutation
/// gate still requires same-origin fetch metadata for them, but not the portal header, which an
/// HTML form cannot send.
#[must_use]
pub fn is_form_post_path(path: &str) -> bool {
    path == "/oauth/authorize"
        || path
            .strip_prefix("/settings/oauth/grants/")
            .and_then(|rest| rest.strip_suffix("/revoke"))
            .is_some_and(|id| !id.is_empty() && !id.contains('/'))
}

pub(crate) fn router() -> Router<AppDeps> {
    Router::new()
        .route(
            "/.well-known/oauth-authorization-server",
            get(machine::metadata),
        )
        .route("/oauth/jwks", get(machine::jwks))
        .route("/oauth/register", post(machine::register))
        .route("/oauth/token", post(machine::token))
        .route("/oauth/revoke", post(machine::revoke))
        .route(
            "/oauth/userinfo",
            get(machine::userinfo).post(machine::userinfo),
        )
        .route(
            "/oauth/authorize",
            get(pages::authorize).post(pages::decide),
        )
        .route("/settings/oauth", get(pages::grants))
        .route(
            "/settings/oauth/grants/{grant_id}/revoke",
            post(pages::revoke_grant),
        )
}

fn server(deps: &AppDeps) -> Option<&Arc<OAuthServer>> {
    deps.oauth_server.as_ref()
}

fn not_configured() -> Response {
    StatusCode::NOT_FOUND.into_response()
}

fn no_store(mut response: Response) -> Response {
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(header::PRAGMA, HeaderValue::from_static("no-cache"));
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn form_post_paths_are_exact() {
        assert!(is_form_post_path("/oauth/authorize"));
        assert!(is_form_post_path("/settings/oauth/grants/oag_x/revoke"));
        assert!(!is_form_post_path("/settings/oauth/grants//revoke"));
        assert!(!is_form_post_path("/settings/oauth/grants/a/b/revoke"));
        assert!(!is_form_post_path("/settings/keys"));
        assert!(is_machine_mutation_path("/oauth/token"));
        assert!(!is_machine_mutation_path("/oauth/authorize"));
    }
}
