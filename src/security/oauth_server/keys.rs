//! ES256 signing keys and the published JWKS (ADR-0027).
//!
//! Signatures come from the RustCrypto `p256` crate (ECDSA with RFC 6979 deterministic nonces),
//! which the binary already uses for Web Push. Verification goes through the existing
//! `jsonwebtoken` path via [`StaticJwks`].

use std::{fmt, sync::Arc};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use hkdf::Hkdf;
use p256::{
    SecretKey,
    ecdsa::{Signature, SigningKey, signature::Signer},
    elliptic_curve::sec1::ToSec1Point,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{
    config::{OAuthServerConfig, Secret},
    error::AppError,
    security::jwks::{JwkDocument, JwksProvider, StaticJwks},
};

/// The only signing algorithm the built-in server uses.
pub const SIGNING_ALGORITHM: &str = "ES256";
/// RFC 9068 access-token media type.
pub const ACCESS_TOKEN_TYPE: &str = "at+jwt";

struct CurrentKey {
    key: SigningKey,
    kid: String,
    form_key: [u8; 32],
}

/// The current signing key plus every published verification key.
pub struct SigningKeys {
    current: CurrentKey,
    jwks: Value,
}

impl fmt::Debug for SigningKeys {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SigningKeys")
            .field("kid", &self.current.kid)
            .finish_non_exhaustive()
    }
}

fn secret_key(secret: &Secret) -> Result<SecretKey, AppError> {
    let invalid = || AppError::Validation("MCP_OAUTH_AS signing key is invalid".to_owned());
    let scalar = URL_SAFE_NO_PAD
        .decode(secret.expose())
        .map_err(|_| invalid())?;
    SecretKey::from_slice(&scalar).map_err(|_| invalid())
}

/// The public JWK and its RFC 7638 thumbprint.
fn public_jwk(secret: &SecretKey) -> Result<(Value, String), AppError> {
    let point = secret.public_key().to_sec1_point(false);
    let bytes = point.as_bytes();
    // An uncompressed SEC1 point is 0x04 || x (32 bytes) || y (32 bytes).
    let (Some(x), Some(y)) = (bytes.get(1..33), bytes.get(33..65)) else {
        return Err(AppError::Internal);
    };
    let (x, y) = (URL_SAFE_NO_PAD.encode(x), URL_SAFE_NO_PAD.encode(y));
    // RFC 7638: required members only, lexicographic order, no whitespace.
    let canonical = format!(r#"{{"crv":"P-256","kty":"EC","x":"{x}","y":"{y}"}}"#);
    let kid = URL_SAFE_NO_PAD.encode(Sha256::digest(canonical.as_bytes()));
    let jwk = json!({
        "kty": "EC",
        "crv": "P-256",
        "x": x,
        "y": y,
        "kid": kid,
        "alg": SIGNING_ALGORITHM,
        "use": "sig",
    });
    Ok((jwk, kid))
}

impl SigningKeys {
    /// Load the configured keys.
    ///
    /// # Errors
    /// [`AppError::Validation`] when the server is not configured or a key is invalid.
    pub fn from_config(config: &OAuthServerConfig) -> Result<Self, AppError> {
        let current = config.signing_key.as_ref().ok_or_else(|| {
            AppError::Validation("MCP_OAUTH_AS_SIGNING_KEY is not configured".to_owned())
        })?;
        let current_secret = secret_key(current)?;
        let (current_jwk, kid) = public_jwk(&current_secret)?;
        let mut form_key = [0_u8; 32];
        Hkdf::<Sha256>::new(None, current_secret.to_bytes().as_slice())
            .expand(b"artifact-mcp oauth form token v1", &mut form_key)
            .map_err(|_| AppError::Internal)?;
        let mut keys = vec![current_jwk];
        for previous in &config.previous_signing_keys {
            let (jwk, previous_kid) = public_jwk(&secret_key(previous)?)?;
            if previous_kid == kid {
                return Err(AppError::Validation(
                    "MCP_OAUTH_AS_PREVIOUS_SIGNING_KEYS repeats the current key".to_owned(),
                ));
            }
            keys.push(jwk);
        }
        Ok(Self {
            current: CurrentKey {
                key: SigningKey::from(current_secret),
                kid,
                form_key,
            },
            jwks: json!({ "keys": keys }),
        })
    }

    /// The `kid` of the current signing key.
    #[must_use]
    pub fn current_kid(&self) -> &str {
        &self.current.kid
    }

    /// The public JWKS document.
    #[must_use]
    pub const fn jwks(&self) -> &Value {
        &self.jwks
    }

    /// A verifier over the published keys, for the existing resource-server path.
    ///
    /// # Errors
    /// [`AppError`] when the published document does not parse, which would be a bug.
    pub fn jwks_provider(&self) -> Result<Arc<dyn JwksProvider>, AppError> {
        Ok(Arc::new(StaticJwks::new(JwkDocument::from_json(
            &self.jwks,
        )?)))
    }

    /// Key for HMAC form tokens, derived from the current signing key by HKDF-SHA-256.
    #[must_use]
    pub const fn form_key(&self) -> &[u8; 32] {
        &self.current.form_key
    }

    /// Sign `claims` as an RFC 9068 access token.
    ///
    /// # Errors
    /// [`AppError::Internal`] when the claims do not serialize.
    pub fn sign_access_token(&self, claims: &Value) -> Result<String, AppError> {
        let header = json!({
            "alg": SIGNING_ALGORITHM,
            "typ": ACCESS_TOKEN_TYPE,
            "kid": self.current.kid,
        });
        let encode = |value: &Value| {
            serde_json::to_vec(value)
                .map(|bytes| URL_SAFE_NO_PAD.encode(bytes))
                .map_err(|_| AppError::Internal)
        };
        let signing_input = format!("{}.{}", encode(&header)?, encode(claims)?);
        let signature: Signature = self.current.key.sign(signing_input.as_bytes());
        Ok(format!(
            "{signing_input}.{}",
            URL_SAFE_NO_PAD.encode(signature.to_bytes())
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY_A: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAE";
    const KEY_B: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAI";

    fn config(current: &str, previous: &[&str]) -> OAuthServerConfig {
        OAuthServerConfig {
            signing_key: Some(Secret::new(current)),
            previous_signing_keys: previous.iter().map(|key| Secret::new(*key)).collect(),
            ..OAuthServerConfig::default()
        }
    }

    #[test]
    fn jwks_publishes_current_then_previous_keys_with_thumbprint_kids() {
        let keys = SigningKeys::from_config(&config(KEY_B, &[KEY_A])).expect("keys");
        let published = keys.jwks()["keys"].as_array().expect("keys array");
        assert_eq!(published.len(), 2);
        assert_eq!(published[0]["kid"], keys.current_kid());
        assert_ne!(published[0]["kid"], published[1]["kid"]);
        assert!(published.iter().all(|key| key.get("d").is_none()));
    }

    #[tokio::test]
    async fn issued_tokens_verify_through_the_published_jwks() {
        let keys = SigningKeys::from_config(&config(KEY_A, &[])).expect("keys");
        let token = keys
            .sign_access_token(&json!({ "sub": "x" }))
            .expect("signed");
        let (signing_input, signature) = token.rsplit_once('.').expect("three segments");
        let provider = keys.jwks_provider().expect("provider");
        let key = provider
            .resolve(SIGNING_ALGORITHM, Some(keys.current_kid()))
            .await
            .expect("key");
        assert!(
            jsonwebtoken::crypto::verify(
                signature,
                signing_input.as_bytes(),
                key.key(),
                key.algorithm()
            )
            .expect("verify")
        );
    }

    #[test]
    fn debug_output_redacts_the_private_key() {
        let keys = SigningKeys::from_config(&config(KEY_A, &[])).expect("keys");
        let debug = format!("{keys:?}");
        assert!(debug.contains("kid"));
        assert!(!debug.contains(KEY_A));
    }
}
