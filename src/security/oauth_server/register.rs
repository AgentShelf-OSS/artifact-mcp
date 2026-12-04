//! RFC 7591 dynamic client registration (ADR-0027).

use serde_json::{Map, Value, json};

use crate::ports::oauth::{ClientAuthMethod, OAuthClientRecord};

use super::{
    MAX_CLIENTS, OAuthError, OAuthServer, STALE_CLIENT_SECONDS,
    secrets::{OpaqueSecret, random_id},
};

/// Most redirect URIs one client may register.
const MAX_REDIRECT_URIS: usize = 5;
/// Longest accepted redirect URI.
const MAX_REDIRECT_URI_BYTES: usize = 2_000;
/// Longest stored client name, in characters.
const MAX_CLIENT_NAME_CHARS: usize = 100;

/// Whether a redirect URI is acceptable for registration: HTTPS, or HTTP on a loopback host
/// (RFC 8252 §7.3), absolute, with a host, and without a fragment or credentials.
pub(super) fn valid_redirect_uri(uri: &str, allowed_origins: &[String]) -> bool {
    if uri.len() > MAX_REDIRECT_URI_BYTES || uri.chars().any(char::is_control) {
        return false;
    }
    let Ok(parsed) = url::Url::parse(uri) else {
        return false;
    };
    // The URL parser normalises; exact matching later compares the registered string, so only
    // accept strings that are already in normal form.
    if parsed.as_str() != uri {
        return false;
    }
    let loopback = parsed.host().is_some_and(|host| match host {
        url::Host::Domain(domain) => domain.eq_ignore_ascii_case("localhost"),
        url::Host::Ipv4(address) => address.is_loopback(),
        url::Host::Ipv6(address) => address == std::net::Ipv6Addr::LOCALHOST,
    });
    let scheme_ok = parsed.scheme() == "https" || (parsed.scheme() == "http" && loopback);
    if !scheme_ok
        || parsed.host().is_none()
        || parsed.fragment().is_some()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return false;
    }
    allowed_origins.is_empty()
        || allowed_origins
            .iter()
            .any(|origin| *origin == parsed.origin().ascii_serialization())
}

fn string_array(
    metadata: &Map<String, Value>,
    field: &'static str,
) -> Result<Option<Vec<String>>, OAuthError> {
    match metadata.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(values)) => values
            .iter()
            .map(|value| {
                value
                    .as_str()
                    .map(str::to_owned)
                    .ok_or(OAuthError::InvalidClientMetadata(
                        "client metadata arrays must contain strings",
                    ))
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Some),
        Some(_) => Err(OAuthError::InvalidClientMetadata(
            "client metadata arrays must be JSON arrays",
        )),
    }
}

fn clean_client_name(raw: Option<&Value>) -> Result<String, OAuthError> {
    let name = match raw {
        None | Some(Value::Null) => "",
        Some(Value::String(name)) => name.as_str(),
        Some(_) => {
            return Err(OAuthError::InvalidClientMetadata(
                "client_name must be a string",
            ));
        }
    };
    let cleaned: String = name
        .chars()
        .filter(|character| !character.is_control())
        .take(MAX_CLIENT_NAME_CHARS)
        .collect::<String>()
        .trim()
        .to_owned();
    Ok(if cleaned.is_empty() {
        "Unnamed client".to_owned()
    } else {
        cleaned
    })
}

/// The validated, storable part of a registration request.
struct ClientMetadata {
    redirect_uris: Vec<String>,
    auth_method: ClientAuthMethod,
    refresh_allowed: bool,
    client_name: String,
}

fn parse_metadata(body: &Value, allowed_origins: &[String]) -> Result<ClientMetadata, OAuthError> {
    let metadata = body.as_object().ok_or(OAuthError::InvalidClientMetadata(
        "registration body must be a JSON object",
    ))?;
    let redirect_uris = string_array(metadata, "redirect_uris")?
        .filter(|uris| !uris.is_empty())
        .ok_or(OAuthError::InvalidRedirectUri("redirect_uris is required"))?;
    if redirect_uris.len() > MAX_REDIRECT_URIS {
        return Err(OAuthError::InvalidRedirectUri("too many redirect_uris"));
    }
    if !redirect_uris
        .iter()
        .all(|uri| valid_redirect_uri(uri, allowed_origins))
    {
        return Err(OAuthError::InvalidRedirectUri(
            "redirect_uris must be normalised https URIs, or loopback http URIs, on an allowed origin",
        ));
    }
    let auth_method = match metadata.get("token_endpoint_auth_method") {
        None | Some(Value::Null) => ClientAuthMethod::ClientSecretBasic,
        Some(Value::String(method)) => ClientAuthMethod::parse(method).ok_or(
            OAuthError::InvalidClientMetadata("unsupported token_endpoint_auth_method"),
        )?,
        Some(_) => {
            return Err(OAuthError::InvalidClientMetadata(
                "token_endpoint_auth_method must be a string",
            ));
        }
    };
    let grant_types = string_array(metadata, "grant_types")?
        .unwrap_or_else(|| vec!["authorization_code".to_owned()]);
    if grant_types.is_empty()
        || grant_types
            .iter()
            .any(|grant| !matches!(grant.as_str(), "authorization_code" | "refresh_token"))
        || !grant_types
            .iter()
            .any(|grant| grant == "authorization_code")
    {
        return Err(OAuthError::InvalidClientMetadata(
            "grant_types must include authorization_code and may add refresh_token",
        ));
    }
    let response_types =
        string_array(metadata, "response_types")?.unwrap_or_else(|| vec!["code".to_owned()]);
    if response_types.iter().any(|response| response != "code") {
        return Err(OAuthError::InvalidClientMetadata(
            "response_types must be [\"code\"]",
        ));
    }
    Ok(ClientMetadata {
        redirect_uris,
        auth_method,
        refresh_allowed: grant_types.iter().any(|grant| grant == "refresh_token"),
        client_name: clean_client_name(metadata.get("client_name"))?,
    })
}

impl OAuthServer {
    /// Register a client and return the RFC 7591 response body. The client secret, when there
    /// is one, appears only in this response.
    ///
    /// # Errors
    /// [`OAuthError`] with an RFC 7591 error code.
    pub async fn register(&self, body: &Value) -> Result<Value, OAuthError> {
        let metadata = parse_metadata(body, &self.settings.redirect_origins)?;
        let now = self.now();
        let client_id = random_id(self.random.as_ref(), "oacl_")?;
        let secret = if metadata.auth_method.is_confidential() {
            Some(OpaqueSecret::generate(self.random.as_ref(), "oas_")?)
        } else {
            None
        };
        let stored = self
            .store
            .register_client(
                OAuthClientRecord {
                    client_id: client_id.clone(),
                    secret_hash: secret.as_ref().map(OpaqueSecret::hash),
                    auth_method: metadata.auth_method,
                    client_name: metadata.client_name.clone(),
                    redirect_uris: metadata.redirect_uris.clone(),
                    refresh_allowed: metadata.refresh_allowed,
                    created_at: now,
                },
                now - STALE_CLIENT_SECONDS,
                MAX_CLIENTS,
                now,
            )
            .await?;
        if !stored {
            tracing::warn!("OAuth client registration refused: client ceiling reached");
            return Err(OAuthError::TemporarilyUnavailable);
        }
        tracing::info!(
            auth_method = metadata.auth_method.as_str(),
            refresh_allowed = metadata.refresh_allowed,
            "OAuth client registered"
        );
        let mut grant_types = vec!["authorization_code"];
        if metadata.refresh_allowed {
            grant_types.push("refresh_token");
        }
        let mut response = json!({
            "client_id": client_id,
            "client_id_issued_at": now,
            "client_name": metadata.client_name,
            "redirect_uris": metadata.redirect_uris,
            "grant_types": grant_types,
            "response_types": ["code"],
            "token_endpoint_auth_method": metadata.auth_method.as_str(),
        });
        if let (Some(secret), Some(object)) = (secret, response.as_object_mut()) {
            object.insert("client_secret".to_owned(), json!(secret.expose()));
            object.insert("client_secret_expires_at".to_owned(), json!(0));
        }
        Ok(response)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redirect_uris_must_be_https_or_loopback_http_in_normal_form() {
        let any: &[String] = &[];
        assert!(valid_redirect_uri("https://app.example/cb", any));
        assert!(valid_redirect_uri("http://127.0.0.1:9000/cb", any));
        assert!(valid_redirect_uri("http://localhost:9000/cb", any));
        assert!(!valid_redirect_uri("http://app.example/cb", any));
        assert!(!valid_redirect_uri("https://app.example/cb#frag", any));
        assert!(!valid_redirect_uri("https://user@app.example/cb", any));
        assert!(!valid_redirect_uri("https://APP.example/cb", any));
        assert!(!valid_redirect_uri("myapp://cb", any));
    }

    #[test]
    fn redirect_origin_allowlist_is_enforced() {
        let allowed = vec!["https://app.example".to_owned()];
        assert!(valid_redirect_uri("https://app.example/cb", &allowed));
        assert!(!valid_redirect_uri("https://evil.example/cb", &allowed));
    }

    #[test]
    fn metadata_defaults_and_rejections() {
        let parsed = parse_metadata(&json!({"redirect_uris": ["https://a.example/cb"]}), &[])
            .expect("defaults");
        assert_eq!(parsed.auth_method, ClientAuthMethod::ClientSecretBasic);
        assert!(!parsed.refresh_allowed);
        assert_eq!(parsed.client_name, "Unnamed client");
        assert!(parse_metadata(&json!({}), &[]).is_err());
        assert!(
            parse_metadata(
                &json!({"redirect_uris": ["https://a.example/cb"], "grant_types": ["password"]}),
                &[]
            )
            .is_err()
        );
        assert!(
            parse_metadata(
                &json!({"redirect_uris": ["https://a.example/cb"], "token_endpoint_auth_method": "private_key_jwt"}),
                &[]
            )
            .is_err()
        );
    }
}
