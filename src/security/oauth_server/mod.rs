//! Built-in OAuth 2.1 authorization server (ADR-0027).
//!
//! The profile is deliberately small: authorization code with PKCE S256, refresh-token rotation,
//! RFC 7591 dynamic client registration, RFC 7009 revocation, and a userinfo endpoint that
//! returns only `sub`. Access tokens are ES256 JWTs checked by the existing
//! [`crate::security::oauth::OAuthAuthenticator`], which also calls [`OAuthServer`] through
//! [`OAuthGrantCheck`] on every request.

use std::{collections::BTreeSet, fmt, sync::Arc};

use crate::{
    config::{AppConfig, Clock, OsRandom, RandomSource, SystemClock},
    error::AppError,
    model::Role,
    ports::{
        BoxFuture,
        oauth::{OAuthOrgResolver, OAuthStore},
    },
    security::{
        jwks::JwksProvider,
        oauth::{
            OAuthGrantCheck, SCOPE_DELETE, SCOPE_PUBLISH, SCOPE_READ, SCOPE_REVIEW,
            SCOPE_VISIBILITY,
        },
    },
};

mod authorize;
mod grants;
mod keys;
mod register;
mod secrets;
mod token;

pub use authorize::{
    AuthorizeOutcome, AuthorizeQuery, ConsentDecision, ConsentView, OrgChoice,
    consent_scope_description,
};
pub use grants::GrantView;
pub use keys::{ACCESS_TOKEN_TYPE, SIGNING_ALGORITHM, SigningKeys};
pub use secrets::{OpaqueSecret, pkce_s256_matches};
pub use token::{ClientCredentials, PresentedAuth, TokenRequest, TokenResponse};

/// Scopes the built-in server grants. `audit:*` stays out of scope.
pub const GRANTABLE_SCOPES: [&str; 5] = [
    SCOPE_READ,
    SCOPE_PUBLISH,
    SCOPE_REVIEW,
    SCOPE_VISIBILITY,
    SCOPE_DELETE,
];
/// Authorization codes live two minutes.
pub const CODE_TTL_SECONDS: i64 = 120;
/// Consent pages expire after ten minutes.
pub const CONSENT_TTL_SECONDS: i64 = 600;
/// Registered clients that never completed a grant are pruned after one day.
pub const STALE_CLIENT_SECONDS: i64 = 86_400;
/// Consent-form value for an administrator's all-organizations grant.
pub const ALL_ORGANIZATIONS: &str = "*";
/// Hard ceiling on registered clients.
pub const MAX_CLIENTS: u64 = 10_000;
/// Endpoint paths, relative to the issuer.
pub const AUTHORIZE_PATH: &str = "/oauth/authorize";
pub const TOKEN_PATH: &str = "/oauth/token";
pub const REGISTER_PATH: &str = "/oauth/register";
pub const REVOKE_PATH: &str = "/oauth/revoke";
pub const JWKS_PATH: &str = "/oauth/jwks";
pub const USERINFO_PATH: &str = "/oauth/userinfo";

/// An OAuth protocol error with its RFC 6749 / 7591 / 8707 code.
#[derive(Debug)]
pub enum OAuthError {
    InvalidRequest(&'static str),
    InvalidClient,
    InvalidGrant(&'static str),
    UnauthorizedClient(&'static str),
    UnsupportedGrantType,
    InvalidScope,
    InvalidTarget,
    InvalidRedirectUri(&'static str),
    InvalidClientMetadata(&'static str),
    TemporarilyUnavailable,
    Internal(AppError),
}

impl OAuthError {
    /// The `error` value.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::InvalidRequest(_) => "invalid_request",
            Self::InvalidClient => "invalid_client",
            Self::InvalidGrant(_) => "invalid_grant",
            Self::UnauthorizedClient(_) => "unauthorized_client",
            Self::UnsupportedGrantType => "unsupported_grant_type",
            Self::InvalidScope => "invalid_scope",
            Self::InvalidTarget => "invalid_target",
            Self::InvalidRedirectUri(_) => "invalid_redirect_uri",
            Self::InvalidClientMetadata(_) => "invalid_client_metadata",
            Self::TemporarilyUnavailable => "temporarily_unavailable",
            Self::Internal(_) => "server_error",
        }
    }

    /// A fixed `error_description`. Never contains request data.
    #[must_use]
    pub const fn description(&self) -> &'static str {
        match self {
            Self::InvalidRequest(detail)
            | Self::InvalidGrant(detail)
            | Self::UnauthorizedClient(detail)
            | Self::InvalidRedirectUri(detail)
            | Self::InvalidClientMetadata(detail) => detail,
            Self::InvalidClient => "client authentication failed",
            Self::UnsupportedGrantType => "only authorization_code and refresh_token are supported",
            Self::InvalidScope => "no requested scope can be granted",
            Self::InvalidTarget => "resource must be this server's MCP endpoint",
            Self::TemporarilyUnavailable => "client registration is temporarily unavailable",
            Self::Internal(_) => "internal error",
        }
    }
}

impl From<AppError> for OAuthError {
    fn from(error: AppError) -> Self {
        Self::Internal(error)
    }
}

/// Fixed settings derived from [`AppConfig`].
#[derive(Clone, Debug)]
pub struct OAuthServerSettings {
    pub issuer: String,
    pub resource: String,
    pub access_token_ttl_seconds: i64,
    pub refresh_token_ttl_seconds: i64,
    pub grant_ttl_seconds: i64,
    pub redirect_origins: Vec<String>,
    /// Administrators may grant all organizations (`MCP_OAUTH_AS_ALLOW_ADMIN_GRANTS`).
    pub admin_grants: bool,
    /// The most an all-organizations grant may hold.
    pub admin_grant_scopes: BTreeSet<&'static str>,
}

impl OAuthServerSettings {
    /// Settings for an enabled configuration.
    ///
    /// # Errors
    /// [`AppError::Validation`] when the built-in server is not enabled.
    pub fn from_config(config: &AppConfig) -> Result<Self, AppError> {
        if !config.oauth_server.enabled() || !config.oauth.built_in {
            return Err(AppError::Validation(
                "the built-in OAuth authorization server is not enabled".to_owned(),
            ));
        }
        let seconds = |value: u64| i64::try_from(value).unwrap_or(i64::MAX);
        Ok(Self {
            issuer: config.oauth.issuer.clone(),
            resource: config.oauth.audience.clone(),
            access_token_ttl_seconds: seconds(config.oauth_server.access_token_ttl_seconds),
            refresh_token_ttl_seconds: seconds(config.oauth_server.refresh_token_ttl_seconds),
            grant_ttl_seconds: seconds(config.oauth_server.grant_ttl_seconds),
            redirect_origins: config.oauth_server.redirect_origins.clone(),
            admin_grants: config.oauth_server.admin_grants,
            admin_grant_scopes: GRANTABLE_SCOPES
                .into_iter()
                .filter(|scope| {
                    config
                        .oauth_server
                        .admin_grant_scopes
                        .iter()
                        .any(|allowed| allowed == scope)
                })
                .collect(),
        })
    }

    /// An absolute endpoint URL.
    #[must_use]
    pub fn endpoint(&self, path: &str) -> String {
        format!("{}{path}", self.issuer)
    }
}

/// The authorization server.
pub struct OAuthServer {
    settings: OAuthServerSettings,
    keys: SigningKeys,
    verifier: Arc<dyn JwksProvider>,
    store: Arc<dyn OAuthStore>,
    orgs: Arc<dyn OAuthOrgResolver>,
    clock: Arc<dyn Clock>,
    random: Arc<dyn RandomSource>,
}

impl fmt::Debug for OAuthServer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("OAuthServer")
            .field("issuer", &self.settings.issuer)
            .field("keys", &self.keys)
            .finish_non_exhaustive()
    }
}

impl OAuthServer {
    /// Build the server with the system clock and OS randomness.
    ///
    /// # Errors
    /// [`AppError::Validation`] when the server is not enabled or a key is invalid.
    pub fn new(
        config: &AppConfig,
        store: Arc<dyn OAuthStore>,
        orgs: Arc<dyn OAuthOrgResolver>,
    ) -> Result<Self, AppError> {
        Self::with_sources(
            config,
            store,
            orgs,
            Arc::new(SystemClock),
            Arc::new(OsRandom),
        )
    }

    /// Build the server with explicit clock and randomness, for tests.
    ///
    /// # Errors
    /// [`AppError::Validation`] when the server is not enabled or a key is invalid.
    pub fn with_sources(
        config: &AppConfig,
        store: Arc<dyn OAuthStore>,
        orgs: Arc<dyn OAuthOrgResolver>,
        clock: Arc<dyn Clock>,
        random: Arc<dyn RandomSource>,
    ) -> Result<Self, AppError> {
        let keys = SigningKeys::from_config(&config.oauth_server)?;
        Ok(Self {
            settings: OAuthServerSettings::from_config(config)?,
            verifier: keys.jwks_provider()?,
            keys,
            store,
            orgs,
            clock,
            random,
        })
    }

    /// Fixed settings.
    #[must_use]
    pub const fn settings(&self) -> &OAuthServerSettings {
        &self.settings
    }

    /// Signing keys and the published JWKS.
    #[must_use]
    pub const fn keys(&self) -> &SigningKeys {
        &self.keys
    }

    fn now(&self) -> i64 {
        self.clock.now_unix_seconds()
    }

    /// RFC 8414 authorization-server metadata.
    #[must_use]
    pub fn metadata(&self) -> serde_json::Value {
        let settings = &self.settings;
        serde_json::json!({
            "issuer": settings.issuer,
            "authorization_endpoint": settings.endpoint(AUTHORIZE_PATH),
            "token_endpoint": settings.endpoint(TOKEN_PATH),
            "registration_endpoint": settings.endpoint(REGISTER_PATH),
            "revocation_endpoint": settings.endpoint(REVOKE_PATH),
            "jwks_uri": settings.endpoint(JWKS_PATH),
            "userinfo_endpoint": settings.endpoint(USERINFO_PATH),
            "scopes_supported": GRANTABLE_SCOPES,
            "response_types_supported": ["code"],
            "response_modes_supported": ["query"],
            "grant_types_supported": ["authorization_code", "refresh_token"],
            "token_endpoint_auth_methods_supported":
                ["client_secret_post", "client_secret_basic", "none"],
            "revocation_endpoint_auth_methods_supported":
                ["client_secret_post", "client_secret_basic", "none"],
            "code_challenge_methods_supported": ["S256"],
            "authorization_response_iss_parameter_supported": true,
            "protected_resources": [settings.resource],
        })
    }

    /// Whether `presented` names this server's MCP resource. A missing value means this
    /// resource, since the server protects exactly one.
    fn resource_matches(&self, presented: Option<&str>) -> bool {
        presented.is_none_or(|presented| {
            url::Url::parse(presented).is_ok_and(|parsed| {
                parsed.fragment().is_none() && parsed.as_str() == self.settings.resource
            })
        })
    }
}

/// Intersect a requested `scope` with the grantable set. `None` means `artifacts:read`.
///
/// # Errors
/// [`OAuthError::InvalidScope`] when nothing grantable remains.
pub fn grantable_scope(requested: Option<&str>) -> Result<BTreeSet<&'static str>, OAuthError> {
    let requested = requested.map(str::trim).filter(|scope| !scope.is_empty());
    let Some(requested) = requested else {
        return Ok(BTreeSet::from([SCOPE_READ]));
    };
    let asked: BTreeSet<&str> = requested.split_ascii_whitespace().collect();
    let granted: BTreeSet<&'static str> = GRANTABLE_SCOPES
        .into_iter()
        .filter(|scope| asked.contains(scope))
        .collect();
    if granted.is_empty() {
        return Err(OAuthError::InvalidScope);
    }
    Ok(granted)
}

/// `reader` for read-only grants, otherwise `author`.
#[must_use]
pub fn role_for_scopes<'a>(scopes: impl IntoIterator<Item = &'a str>) -> Role {
    if scopes.into_iter().all(|scope| scope == SCOPE_READ) {
        Role::Reader
    } else {
        Role::Author
    }
}

/// Space-join a scope set in canonical order.
#[must_use]
pub fn join_scopes<'a>(scopes: impl IntoIterator<Item = &'a str>) -> String {
    scopes.into_iter().collect::<Vec<_>>().join(" ")
}

impl OAuthServerSettings {
    /// The scopes an all-organizations grant would hold for `requested`, or `None` when such
    /// grants are disabled or nothing requested is allowed.
    #[must_use]
    pub fn all_organizations_scopes<'a>(
        &self,
        requested: impl IntoIterator<Item = &'a str>,
    ) -> Option<Vec<&'static str>> {
        if !self.admin_grants {
            return None;
        }
        let requested: BTreeSet<&str> = requested.into_iter().collect();
        let scopes: Vec<&'static str> = self
            .admin_grant_scopes
            .iter()
            .copied()
            .filter(|scope| requested.contains(scope))
            .collect();
        (!scopes.is_empty()).then_some(scopes)
    }
}

impl OAuthGrantCheck for OAuthServer {
    fn grant_is_live<'a>(
        &'a self,
        grant_id: &'a str,
        subject: &'a str,
        client_id: &'a str,
        org: &'a str,
    ) -> BoxFuture<'a, Result<bool, AppError>> {
        Box::pin(self.check_grant(grant_id, subject, client_id, org))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_intersection_defaults_to_read_and_drops_unknown_scopes() {
        assert_eq!(
            grantable_scope(None).expect("default"),
            BTreeSet::from([SCOPE_READ])
        );
        assert_eq!(
            grantable_scope(Some("audit:read artifacts:publish offline_access")).expect("some"),
            BTreeSet::from([SCOPE_PUBLISH])
        );
        assert!(matches!(
            grantable_scope(Some("audit:global")),
            Err(OAuthError::InvalidScope)
        ));
    }

    #[test]
    fn read_only_grants_get_the_reader_role() {
        assert_eq!(role_for_scopes([SCOPE_READ]), Role::Reader);
        assert_eq!(role_for_scopes([SCOPE_READ, SCOPE_PUBLISH]), Role::Author);
    }
}
