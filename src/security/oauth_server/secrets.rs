//! Opaque credentials, hashing and PKCE (ADR-0027).

use std::fmt;

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha256};

use crate::{config::RandomSource, error::AppError, security::auth::sha256_hex};

/// Bytes of entropy in every opaque credential.
const SECRET_BYTES: usize = 32;

/// A newly minted opaque credential. Only [`OpaqueSecret::hash`] is ever stored.
#[derive(Clone, PartialEq, Eq)]
pub struct OpaqueSecret(String);

impl OpaqueSecret {
    /// `prefix` followed by 256 random bits in base64url.
    ///
    /// # Errors
    /// [`AppError`] when the random source fails.
    pub fn generate(random: &dyn RandomSource, prefix: &str) -> Result<Self, AppError> {
        let mut bytes = [0_u8; SECRET_BYTES];
        random.fill_bytes(&mut bytes)?;
        Ok(Self(format!("{prefix}{}", URL_SAFE_NO_PAD.encode(bytes))))
    }

    /// Wrap a presented credential.
    #[must_use]
    pub fn presented(value: &str) -> Self {
        Self(value.to_owned())
    }

    /// The value to return to the client once.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// SHA-256 hex, the only stored form.
    #[must_use]
    pub fn hash(&self) -> String {
        sha256_hex(&self.0)
    }
}

impl fmt::Debug for OpaqueSecret {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("OpaqueSecret(<redacted>)")
    }
}

/// A random public identifier: `prefix` followed by 128 random bits in base64url.
///
/// # Errors
/// [`AppError`] when the random source fails.
pub fn random_id(random: &dyn RandomSource, prefix: &str) -> Result<String, AppError> {
    let mut bytes = [0_u8; 16];
    random.fill_bytes(&mut bytes)?;
    Ok(format!("{prefix}{}", URL_SAFE_NO_PAD.encode(bytes)))
}

/// RFC 7636 `code_verifier` and `code_challenge` grammar: 43 to 128 unreserved characters.
#[must_use]
pub fn valid_pkce_value(value: &str) -> bool {
    (43..=128).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~'))
}

/// An S256 challenge is exactly the 43-character base64url SHA-256 digest.
#[must_use]
pub fn valid_s256_challenge(challenge: &str) -> bool {
    challenge.len() == 43 && valid_pkce_value(challenge)
}

/// `BASE64URL(SHA256(verifier)) == challenge`, compared in constant time.
#[must_use]
pub fn pkce_s256_matches(verifier: &str, challenge: &str) -> bool {
    if !valid_pkce_value(verifier) {
        return false;
    }
    let computed = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    constant_time_eq(computed.as_bytes(), challenge.as_bytes())
}

/// HMAC-SHA-256 form token over `parts`, joined with NUL separators.
#[must_use]
pub fn form_token(key: &[u8; 32], parts: &[&str]) -> String {
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(key)
        .expect("HMAC-SHA-256 accepts any key length");
    for part in parts {
        mac.update(part.as_bytes());
        mac.update(&[0]);
    }
    URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes())
}

/// Verify a [`form_token`] in constant time.
#[must_use]
pub fn form_token_matches(key: &[u8; 32], parts: &[&str], presented: &str) -> bool {
    constant_time_eq(form_token(key, parts).as_bytes(), presented.as_bytes())
}

pub(super) fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .fold(0_u8, |difference, (a, b)| difference | (a ^ b))
            == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::SeededRandom;

    #[test]
    fn rfc7636_appendix_b_vector_matches() {
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let challenge = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
        assert!(valid_s256_challenge(challenge));
        assert!(pkce_s256_matches(verifier, challenge));
        assert!(!pkce_s256_matches(
            "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXl",
            challenge
        ));
        assert!(!pkce_s256_matches("short", challenge));
    }

    #[test]
    fn secrets_hash_and_redact() {
        let random = SeededRandom::new(7);
        let secret = OpaqueSecret::generate(&random, "oar_").expect("secret");
        assert!(secret.expose().starts_with("oar_"));
        assert_eq!(secret.hash().len(), 64);
        assert_eq!(format!("{secret:?}"), "OpaqueSecret(<redacted>)");
    }

    #[test]
    fn form_tokens_bind_every_part() {
        let key = [9_u8; 32];
        let token = form_token(&key, &["revoke", "a@example.test", "g1"]);
        assert!(form_token_matches(
            &key,
            &["revoke", "a@example.test", "g1"],
            &token
        ));
        assert!(!form_token_matches(
            &key,
            &["revoke", "b@example.test", "g1"],
            &token
        ));
        assert!(!form_token_matches(
            &key,
            &["revoke", "a@example.test", "g2"],
            &token
        ));
    }
}
