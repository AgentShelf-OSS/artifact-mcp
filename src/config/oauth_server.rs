//! Built-in OAuth authorization-server configuration (ADR-0027).
//!
//! The authorization server is off unless `MCP_OAUTH_AS_SIGNING_KEY` is set. When it is on, the
//! resource-server settings in [`super::OAuthConfig`] are derived from `PUBLIC_BASE_URL`, so the
//! existing verifier checks the tokens this server issues.

use crate::error::AppError;

use super::{
    env::{EnvSource, Secret},
    parse::{disabled_unless_one, invalid, positive_integer, present},
};

/// Default access-token lifetime: ten minutes.
pub const DEFAULT_OAUTH_AS_ACCESS_TOKEN_TTL_SECONDS: u64 = 600;
/// Default idle lifetime of one refresh token: 14 days.
pub const DEFAULT_OAUTH_AS_REFRESH_TOKEN_TTL_SECONDS: u64 = 14 * 24 * 3_600;
/// Default absolute lifetime of one grant: 30 days. The person then approves again behind
/// Cloudflare Access, which re-checks the Access policy (ADR-0027).
pub const DEFAULT_OAUTH_AS_GRANT_TTL_SECONDS: u64 = 30 * 24 * 3_600;
/// Shortest accepted access-token lifetime.
pub const MIN_OAUTH_AS_ACCESS_TOKEN_TTL_SECONDS: u64 = 60;

const SIGNING_KEY_ERROR: &str = "MCP_OAUTH_AS_SIGNING_KEY must be the base64url (no padding) encoding of a 32-byte P-256 private key";
const PREVIOUS_KEYS_ERROR: &str = "MCP_OAUTH_AS_PREVIOUS_SIGNING_KEYS must be a comma-separated list of base64url (no padding) 32-byte P-256 private keys";

/// Optional built-in authorization server. `signing_key == None` means disabled.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OAuthServerConfig {
    /// `MCP_OAUTH_AS_SIGNING_KEY`: the current ES256 signing key.
    pub signing_key: Option<Secret>,
    /// `MCP_OAUTH_AS_PREVIOUS_SIGNING_KEYS`: retired keys, published and accepted for
    /// verification only.
    pub previous_signing_keys: Vec<Secret>,
    /// `MCP_OAUTH_AS_ACCESS_TOKEN_TTL_S`.
    pub access_token_ttl_seconds: u64,
    /// `MCP_OAUTH_AS_REFRESH_TOKEN_TTL_S`: idle lifetime of each refresh token.
    pub refresh_token_ttl_seconds: u64,
    /// `MCP_OAUTH_AS_GRANT_TTL_S`: absolute lifetime of one grant.
    pub grant_ttl_seconds: u64,
    /// `MCP_OAUTH_AS_REDIRECT_ORIGINS`: when non-empty, the only origins a registered client may
    /// redirect to.
    pub redirect_origins: Vec<String>,
    /// `MCP_OAUTH_AS_ALLOW_ADMIN_GRANTS`: administrators may grant one connection access to all
    /// organizations. Off by default.
    pub admin_grants: bool,
    /// `MCP_OAUTH_AS_ADMIN_GRANT_SCOPES`: the most an all-organizations grant may hold. Defaults
    /// to `artifacts:read`.
    pub admin_grant_scopes: Vec<String>,
}

/// Scopes an all-organizations grant may be configured to hold. Mirrors the grantable set.
const ADMIN_GRANT_SCOPE_CHOICES: [&str; 5] = [
    "artifacts:read",
    "artifacts:publish",
    "artifacts:review",
    "artifacts:visibility",
    "artifacts:delete",
];

impl Default for OAuthServerConfig {
    fn default() -> Self {
        Self {
            signing_key: None,
            previous_signing_keys: Vec::new(),
            access_token_ttl_seconds: DEFAULT_OAUTH_AS_ACCESS_TOKEN_TTL_SECONDS,
            refresh_token_ttl_seconds: DEFAULT_OAUTH_AS_REFRESH_TOKEN_TTL_SECONDS,
            grant_ttl_seconds: DEFAULT_OAUTH_AS_GRANT_TTL_SECONDS,
            redirect_origins: Vec::new(),
            admin_grants: false,
            admin_grant_scopes: vec!["artifacts:read".to_owned()],
        }
    }
}

impl OAuthServerConfig {
    /// The authorization server is enabled only by a signing key.
    #[must_use]
    pub const fn enabled(&self) -> bool {
        self.signing_key.is_some()
    }

    pub(super) fn from_source(env: &dyn EnvSource) -> Result<Self, AppError> {
        let Some(raw_key) = present(env, "MCP_OAUTH_AS_SIGNING_KEY") else {
            return Ok(Self::default());
        };
        let signing_key = raw_key.trim().to_owned();
        if !valid_p256_scalar(&signing_key) {
            return Err(AppError::Validation(SIGNING_KEY_ERROR.to_owned()));
        }
        let mut previous_signing_keys = Vec::new();
        for entry in present(env, "MCP_OAUTH_AS_PREVIOUS_SIGNING_KEYS")
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|entry| !entry.is_empty())
        {
            if !valid_p256_scalar(entry) || entry == signing_key {
                return Err(AppError::Validation(PREVIOUS_KEYS_ERROR.to_owned()));
            }
            previous_signing_keys.push(Secret::new(entry));
        }
        let access_token_ttl_seconds = positive_integer(
            env,
            "MCP_OAUTH_AS_ACCESS_TOKEN_TTL_S",
            DEFAULT_OAUTH_AS_ACCESS_TOKEN_TTL_SECONDS,
        )?;
        if access_token_ttl_seconds < MIN_OAUTH_AS_ACCESS_TOKEN_TTL_SECONDS {
            return Err(invalid(
                "MCP_OAUTH_AS_ACCESS_TOKEN_TTL_S",
                &access_token_ttl_seconds.to_string(),
                "at least 60 seconds",
            ));
        }
        let refresh_token_ttl_seconds = positive_integer(
            env,
            "MCP_OAUTH_AS_REFRESH_TOKEN_TTL_S",
            DEFAULT_OAUTH_AS_REFRESH_TOKEN_TTL_SECONDS,
        )?;
        let grant_ttl_seconds = positive_integer(
            env,
            "MCP_OAUTH_AS_GRANT_TTL_S",
            DEFAULT_OAUTH_AS_GRANT_TTL_SECONDS,
        )?;
        Ok(Self {
            signing_key: Some(Secret::new(signing_key)),
            previous_signing_keys,
            access_token_ttl_seconds,
            refresh_token_ttl_seconds,
            grant_ttl_seconds,
            redirect_origins: parse_redirect_origins(
                present(env, "MCP_OAUTH_AS_REDIRECT_ORIGINS").as_deref(),
            )?,
            admin_grants: disabled_unless_one(env, "MCP_OAUTH_AS_ALLOW_ADMIN_GRANTS")?,
            admin_grant_scopes: parse_admin_grant_scopes(
                present(env, "MCP_OAUTH_AS_ADMIN_GRANT_SCOPES").as_deref(),
            )?,
        })
    }
}

/// The issuer for the built-in server: `PUBLIC_BASE_URL` as a bare origin.
///
/// # Errors
/// Rejects a base URL with a path, query, fragment or credentials, and plain HTTP unless the host
/// is loopback and `allow_loopback_http` is set.
pub(super) fn built_in_issuer(
    public_base_url: &str,
    allow_loopback_http: bool,
) -> Result<String, AppError> {
    let reject = || {
        AppError::Validation(
            "MCP_OAUTH_AS_SIGNING_KEY requires PUBLIC_BASE_URL to be an HTTPS origin with no path, query or credentials (HTTP only for loopback with MCP_OAUTH_ALLOW_LOOPBACK_HTTP=1)"
                .to_owned(),
        )
    };
    let parsed = url::Url::parse(public_base_url).map_err(|_| reject())?;
    let loopback = parsed.host().is_some_and(|host| match host {
        url::Host::Domain(domain) => domain.eq_ignore_ascii_case("localhost"),
        url::Host::Ipv4(address) => address.is_loopback(),
        url::Host::Ipv6(address) => address == std::net::Ipv6Addr::LOCALHOST,
    });
    let scheme_ok = parsed.scheme() == "https"
        || (parsed.scheme() == "http" && allow_loopback_http && loopback);
    if !scheme_ok
        || parsed.host().is_none()
        || parsed.path() != "/"
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return Err(reject());
    }
    Ok(parsed.origin().ascii_serialization())
}

fn valid_p256_scalar(encoded: &str) -> bool {
    super::vapid_public_key(encoded).is_some()
}

fn parse_admin_grant_scopes(raw: Option<&str>) -> Result<Vec<String>, AppError> {
    let Some(raw) = raw else {
        return Ok(vec!["artifacts:read".to_owned()]);
    };
    let mut scopes = Vec::new();
    for scope in raw
        .split(|character: char| character == ',' || character.is_ascii_whitespace())
        .filter(|scope| !scope.is_empty())
    {
        if !ADMIN_GRANT_SCOPE_CHOICES.contains(&scope) {
            return Err(invalid(
                "MCP_OAUTH_AS_ADMIN_GRANT_SCOPES",
                scope,
                "a list of artifacts:* scopes",
            ));
        }
        if !scopes.iter().any(|known| known == scope) {
            scopes.push(scope.to_owned());
        }
    }
    if scopes.is_empty() {
        return Err(invalid(
            "MCP_OAUTH_AS_ADMIN_GRANT_SCOPES",
            raw,
            "at least one artifacts:* scope",
        ));
    }
    Ok(scopes)
}

fn parse_redirect_origins(raw: Option<&str>) -> Result<Vec<String>, AppError> {
    let mut origins = Vec::new();
    for entry in raw
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
    {
        let reject = || {
            invalid(
                "MCP_OAUTH_AS_REDIRECT_ORIGINS",
                entry,
                "a comma-separated list of https:// origins with no path",
            )
        };
        let parsed = url::Url::parse(entry).map_err(|_| reject())?;
        let origin = parsed.origin().ascii_serialization();
        if !matches!(parsed.scheme(), "https" | "http")
            || parsed.path() != "/"
            || parsed.query().is_some()
            || parsed.fragment().is_some()
            || origin != entry.trim_end_matches('/')
        {
            return Err(reject());
        }
        if !origins.contains(&origin) {
            origins.push(origin);
        }
    }
    Ok(origins)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::MapEnv;

    const KEY: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAE";

    #[test]
    fn absent_key_disables_the_server_with_defaults() {
        let config = OAuthServerConfig::from_source(&MapEnv::empty()).expect("defaults");
        assert!(!config.enabled());
        assert_eq!(config.access_token_ttl_seconds, 600);
    }

    #[test]
    fn signing_key_must_be_a_canonical_p256_scalar() {
        let env = MapEnv::empty().with("MCP_OAUTH_AS_SIGNING_KEY", "not-a-key");
        assert!(OAuthServerConfig::from_source(&env).is_err());
        let env = MapEnv::empty().with("MCP_OAUTH_AS_SIGNING_KEY", KEY);
        assert!(
            OAuthServerConfig::from_source(&env)
                .expect("valid")
                .enabled()
        );
    }

    #[test]
    fn previous_keys_reject_the_current_key() {
        let env = MapEnv::empty()
            .with("MCP_OAUTH_AS_SIGNING_KEY", KEY)
            .with("MCP_OAUTH_AS_PREVIOUS_SIGNING_KEYS", KEY);
        assert!(OAuthServerConfig::from_source(&env).is_err());
    }

    #[test]
    fn admin_grants_are_off_and_read_only_by_default() {
        let config =
            OAuthServerConfig::from_source(&MapEnv::empty().with("MCP_OAUTH_AS_SIGNING_KEY", KEY))
                .expect("valid");
        assert!(!config.admin_grants);
        assert_eq!(config.admin_grant_scopes, vec!["artifacts:read"]);
        assert!(parse_admin_grant_scopes(Some("artifacts:read audit:global")).is_err());
        assert_eq!(
            parse_admin_grant_scopes(Some("artifacts:read,artifacts:publish")).expect("ok"),
            vec!["artifacts:read", "artifacts:publish"]
        );
    }

    #[test]
    fn redirect_origins_must_be_bare_origins() {
        assert_eq!(
            parse_redirect_origins(Some("https://a.example, https://b.example/")).expect("ok"),
            vec!["https://a.example", "https://b.example"]
        );
        assert!(parse_redirect_origins(Some("https://a.example/cb")).is_err());
        assert!(parse_redirect_origins(Some("ftp://a.example")).is_err());
    }

    #[test]
    fn issuer_is_the_bare_https_origin() {
        assert_eq!(
            built_in_issuer("https://artifacts.example/", false).expect("origin"),
            "https://artifacts.example"
        );
        assert!(built_in_issuer("https://artifacts.example/base", false).is_err());
        assert!(built_in_issuer("http://artifacts.example", true).is_err());
        assert_eq!(
            built_in_issuer("http://127.0.0.1:8080", true).expect("loopback"),
            "http://127.0.0.1:8080"
        );
        assert!(built_in_issuer("http://127.0.0.1:8080", false).is_err());
    }
}
