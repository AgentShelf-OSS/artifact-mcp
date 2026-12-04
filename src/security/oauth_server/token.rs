//! Token and revocation endpoints (ADR-0027).

use std::{collections::BTreeSet, fmt};

use serde::Deserialize;
use serde_json::json;

use crate::{
    ports::oauth::{
        CodeRedemption, GrantRecord, OAuthClientRecord, RefreshRotation, RefreshTokenRecord,
        RevocationReason,
    },
    security::auth::{ADMIN_ORG, sha256_hex},
};

use super::{
    OAuthError, OAuthServer,
    secrets::{OpaqueSecret, constant_time_eq, pkce_s256_matches, random_id},
};

/// How the client presented its credentials.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresentedAuth {
    /// HTTP Basic.
    Basic,
    /// `client_secret` in the form body.
    Post,
    /// `client_id` only.
    None,
}

/// Client credentials from the request. `Debug` redacts the secret.
#[derive(Clone)]
pub struct ClientCredentials {
    pub client_id: Option<String>,
    pub secret: Option<String>,
    pub auth: PresentedAuth,
}

impl fmt::Debug for ClientCredentials {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ClientCredentials")
            .field("client_id", &self.client_id)
            .field("auth", &self.auth)
            .finish_non_exhaustive()
    }
}

/// Token-endpoint form fields. Client credentials are extracted separately.
#[derive(Clone, Default, Deserialize)]
pub struct TokenRequest {
    pub grant_type: Option<String>,
    pub code: Option<String>,
    pub redirect_uri: Option<String>,
    pub code_verifier: Option<String>,
    pub refresh_token: Option<String>,
    pub resource: Option<String>,
    pub scope: Option<String>,
}

impl fmt::Debug for TokenRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("TokenRequest")
            .field("grant_type", &self.grant_type)
            .finish_non_exhaustive()
    }
}

/// A successful token response. `Debug` redacts both tokens.
#[derive(Clone)]
pub struct TokenResponse {
    pub access_token: String,
    pub expires_in: i64,
    pub refresh_token: Option<String>,
    pub scope: String,
}

impl fmt::Debug for TokenResponse {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("TokenResponse")
            .field("expires_in", &self.expires_in)
            .field("scope", &self.scope)
            .finish_non_exhaustive()
    }
}

impl TokenResponse {
    /// The RFC 6749 §5.1 JSON body.
    #[must_use]
    pub fn body(&self) -> serde_json::Value {
        let mut body = json!({
            "access_token": self.access_token,
            "token_type": "Bearer",
            "expires_in": self.expires_in,
            "scope": self.scope,
        });
        if let (Some(refresh), Some(object)) = (&self.refresh_token, body.as_object_mut()) {
            object.insert("refresh_token".to_owned(), json!(refresh));
        }
        body
    }
}

impl OAuthServer {
    /// Authenticate the client as RFC 6749 §2.3 requires for its registered method. A
    /// confidential client may use either secret method; a public client must not send one.
    pub(super) async fn authenticate_client(
        &self,
        credentials: &ClientCredentials,
    ) -> Result<OAuthClientRecord, OAuthError> {
        let client_id = credentials
            .client_id
            .as_deref()
            .filter(|id| !id.is_empty())
            .ok_or(OAuthError::InvalidClient)?;
        let client = self
            .store
            .client(client_id)
            .await?
            .ok_or(OAuthError::InvalidClient)?;
        let authenticated = match (&client.secret_hash, &credentials.secret) {
            (None, None) => credentials.auth == PresentedAuth::None,
            (Some(stored), Some(secret)) => {
                credentials.auth != PresentedAuth::None
                    && constant_time_eq(sha256_hex(secret).as_bytes(), stored.as_bytes())
            }
            _ => false,
        };
        if authenticated {
            Ok(client)
        } else {
            Err(OAuthError::InvalidClient)
        }
    }

    /// Run the token endpoint.
    ///
    /// # Errors
    /// [`OAuthError`] with an RFC 6749 §5.2 error code.
    pub async fn token(
        &self,
        credentials: &ClientCredentials,
        request: &TokenRequest,
    ) -> Result<TokenResponse, OAuthError> {
        match request.grant_type.as_deref() {
            Some("authorization_code") => self.exchange_code(credentials, request).await,
            Some("refresh_token") => self.refresh(credentials, request).await,
            None => Err(OAuthError::InvalidRequest("grant_type is required")),
            Some(_) => Err(OAuthError::UnsupportedGrantType),
        }
    }

    async fn exchange_code(
        &self,
        credentials: &ClientCredentials,
        request: &TokenRequest,
    ) -> Result<TokenResponse, OAuthError> {
        let client = self.authenticate_client(credentials).await?;
        let code = request
            .code
            .as_deref()
            .filter(|code| !code.is_empty())
            .ok_or(OAuthError::InvalidRequest("code is required"))?;
        let code_hash = OpaqueSecret::presented(code).hash();
        let now = self.now();
        let record = match self
            .store
            .consume_code(&code_hash, &client.client_id, now)
            .await?
        {
            CodeRedemption::Fresh(record) => *record,
            CodeRedemption::Replayed => {
                tracing::warn!("OAuth authorization code replayed; its grant is revoked");
                return Err(OAuthError::InvalidGrant("authorization code is invalid"));
            }
            CodeRedemption::Missing => {
                return Err(OAuthError::InvalidGrant("authorization code is invalid"));
            }
        };
        if record.expires_at <= now {
            return Err(OAuthError::InvalidGrant("authorization code is invalid"));
        }
        // The authorization request always names the redirect URI, so the exchange must repeat
        // it exactly (RFC 6749 §4.1.3).
        if request.redirect_uri.as_deref() != Some(record.redirect_uri.as_str()) {
            return Err(OAuthError::InvalidGrant("redirect_uri does not match"));
        }
        let verifier = request
            .code_verifier
            .as_deref()
            .ok_or(OAuthError::InvalidGrant("code_verifier is required"))?;
        if !pkce_s256_matches(verifier, &record.code_challenge) {
            return Err(OAuthError::InvalidGrant("code_verifier does not match"));
        }
        if !self.resource_matches(request.resource.as_deref())
            || record.resource != self.settings.resource
        {
            return Err(OAuthError::InvalidTarget);
        }
        let grant = GrantRecord {
            grant_id: random_id(self.random.as_ref(), "oag_")?,
            client_id: client.client_id.clone(),
            party: record.party,
            resource: record.resource,
            refresh_allowed: client.refresh_allowed,
            created_at: now,
            expires_at: now.saturating_add(self.settings.grant_ttl_seconds),
            last_used_at: None,
            revoked_at: None,
        };
        // The approval may predate a policy change (administrator status, the all-organizations
        // switch or cap, membership). Check before writing any grant or refresh token.
        if !self.policy_allows(&grant).await? {
            return Err(OAuthError::InvalidGrant(
                "the grant is no longer authorized",
            ));
        }
        let refresh = if client.refresh_allowed {
            Some(OpaqueSecret::generate(self.random.as_ref(), "oar_")?)
        } else {
            None
        };
        let refresh_record = refresh.as_ref().map(|token| RefreshTokenRecord {
            token_hash: token.hash(),
            grant_id: grant.grant_id.clone(),
            expires_at: now
                .saturating_add(self.settings.refresh_token_ttl_seconds)
                .min(grant.expires_at),
        });
        if !self
            .store
            .create_grant(&code_hash, grant.clone(), refresh_record, now)
            .await?
        {
            return Err(OAuthError::InvalidGrant("authorization code is invalid"));
        }
        tracing::info!(refresh = refresh.is_some(), "OAuth grant issued");
        let scope = grant.party.scope.clone();
        self.issue(&grant, &client.client_name, &scope, refresh, now)
    }

    async fn refresh(
        &self,
        credentials: &ClientCredentials,
        request: &TokenRequest,
    ) -> Result<TokenResponse, OAuthError> {
        let client = self.authenticate_client(credentials).await?;
        if !client.refresh_allowed {
            return Err(OAuthError::UnauthorizedClient(
                "client is not registered for refresh_token",
            ));
        }
        let presented = request
            .refresh_token
            .as_deref()
            .filter(|token| !token.is_empty())
            .ok_or(OAuthError::InvalidRequest("refresh_token is required"))?;
        if !self.resource_matches(request.resource.as_deref()) {
            return Err(OAuthError::InvalidTarget);
        }
        let old_hash = OpaqueSecret::presented(presented).hash();
        // The store checks reuse first, then this scope, before spending the token.
        let scope = request
            .scope
            .as_deref()
            .map(str::trim)
            .filter(|scope| !scope.is_empty())
            .map(|requested| {
                requested
                    .split_ascii_whitespace()
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect::<Vec<_>>()
                    .join(" ")
            });
        // Check the current policy before spending the token, so a refused refresh changes
        // nothing; a grant that fails is revoked. A spent token whose grant still passes goes on
        // to the rotation, which detects the reuse.
        if let Some(grant_id) = self
            .store
            .grant_for_refresh(&old_hash, &client.client_id)
            .await?
            && let Some(current) = self.store.grant(&grant_id).await?
            && !self.enforce_policy(&current).await?
        {
            return Err(OAuthError::InvalidGrant(
                "the grant is no longer authorized",
            ));
        }
        let now = self.now();
        let next = OpaqueSecret::generate(self.random.as_ref(), "oar_")?;
        let grant = match self
            .store
            .rotate_refresh(
                &old_hash,
                &client.client_id,
                scope.as_deref(),
                &next.hash(),
                now.saturating_add(self.settings.refresh_token_ttl_seconds),
                now,
            )
            .await?
        {
            RefreshRotation::Rotated(grant) => *grant,
            RefreshRotation::Reused => {
                tracing::warn!("OAuth refresh token reused; its grant is revoked");
                return Err(OAuthError::InvalidGrant("refresh token is invalid"));
            }
            RefreshRotation::Invalid => {
                return Err(OAuthError::InvalidGrant("refresh token is invalid"));
            }
            RefreshRotation::InvalidScope => return Err(OAuthError::InvalidScope),
        };
        let scope = scope.unwrap_or_else(|| grant.party.scope.clone());
        self.issue(&grant, &client.client_name, &scope, Some(next), now)
    }

    fn issue(
        &self,
        grant: &GrantRecord,
        client_name: &str,
        scope: &str,
        refresh: Option<OpaqueSecret>,
        now: i64,
    ) -> Result<TokenResponse, OAuthError> {
        let all_organizations = grant.party.org.0 == ADMIN_ORG
            && grant.party.admin_chosen
            && self.settings.admin_grants;
        if grant.party.org.0.is_empty() || (grant.party.org.0 == ADMIN_ORG && !all_organizations) {
            return Err(OAuthError::InvalidGrant("the grant names no tenant"));
        }
        let expires_at = now
            .saturating_add(self.settings.access_token_ttl_seconds)
            .min(grant.expires_at);
        let claims = json!({
            "iss": self.settings.issuer,
            "aud": grant.resource,
            "sub": grant.party.subject,
            "client_id": grant.client_id,
            "client_name": client_name,
            "org": grant.party.org.0,
            "role": grant.party.role.as_str(),
            "scope": scope,
            "gid": grant.grant_id,
            "jti": random_id(self.random.as_ref(), "oaj_")?,
            "iat": now,
            "exp": expires_at,
        });
        Ok(TokenResponse {
            access_token: self.keys.sign_access_token(&claims)?,
            expires_in: expires_at - now,
            refresh_token: refresh.map(|token| token.expose().to_owned()),
            scope: scope.to_owned(),
        })
    }

    /// RFC 7009 revocation. Unknown tokens and tokens of another client succeed silently.
    ///
    /// # Errors
    /// [`OAuthError`] for a missing token or failed client authentication.
    pub async fn revoke(
        &self,
        credentials: &ClientCredentials,
        token: Option<&str>,
    ) -> Result<(), OAuthError> {
        let client = self.authenticate_client(credentials).await?;
        let token = token
            .filter(|token| !token.is_empty())
            .ok_or(OAuthError::InvalidRequest("token is required"))?;
        let now = self.now();
        let grant_id = match self
            .store
            .grant_for_refresh(&OpaqueSecret::presented(token).hash(), &client.client_id)
            .await?
        {
            Some(grant_id) => Some(grant_id),
            None => self
                .own_token_claims(token)
                .await
                .filter(|claims| claims.client_id == client.client_id)
                .map(|claims| claims.grant_id),
        };
        if let Some(grant_id) = grant_id {
            let revoked = self
                .store
                .revoke_grant(
                    &grant_id,
                    None,
                    Some(&client.client_id),
                    RevocationReason::ClientRevoked,
                    now,
                )
                .await?;
            tracing::info!(revoked, "OAuth revocation request handled");
        }
        Ok(())
    }
}
