//! Grant liveness, own-token inspection, userinfo and the person's grants page (ADR-0027).

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::{Map, Value, json};

use crate::{
    error::AppError,
    model::Viewer,
    ports::oauth::{GrantRecord, RevocationReason},
    security::auth::ADMIN_ORG,
};

use super::{
    ACCESS_TOKEN_TYPE, OAuthServer, SIGNING_ALGORITHM,
    secrets::{form_token, form_token_matches},
};

/// The verified claims of a token this server issued.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct OwnClaims {
    pub subject: String,
    pub client_id: String,
    pub grant_id: String,
}

/// One row on the grants page. `Debug` redacts the form token.
#[derive(Clone, PartialEq, Eq)]
pub struct GrantView {
    pub grant_id: String,
    pub client_name: String,
    pub redirect_origins: Vec<String>,
    pub org: String,
    pub scopes: Vec<String>,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
    pub expires_at: i64,
    /// HMAC form token for this grant's revoke button.
    pub revoke_token: String,
}

impl std::fmt::Debug for GrantView {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("GrantView")
            .field("grant_id", &self.grant_id)
            .field("client_name", &self.client_name)
            .field("org", &self.org)
            .field("scopes", &self.scopes)
            .finish_non_exhaustive()
    }
}

const REVOKE_PURPOSE: &str = "oauth-grant-revoke";

fn decode_object(segment: &str) -> Option<Map<String, Value>> {
    let bytes = URL_SAFE_NO_PAD.decode(segment).ok()?;
    serde_json::from_slice::<Value>(&bytes)
        .ok()?
        .as_object()
        .cloned()
}

impl OAuthServer {
    /// Whether the grant still matches the person's current organization and role.
    /// Whether the grant still matches the current policy: the person's organization and
    /// administrator status, and for an all-organizations grant the switch and the scope cap.
    /// Does not check liveness and changes nothing.
    pub(super) async fn policy_allows(&self, grant: &GrantRecord) -> Result<bool, AppError> {
        let party = &grant.party;
        let (org, is_admin) = self.orgs.org_for_email(&party.email).await?;
        if party.admin_chosen {
            if !is_admin {
                return Ok(false);
            }
            if party.org.0 == ADMIN_ORG {
                // All-organizations grant: the switch must still be on and the grant must stay
                // inside the current scope cap.
                return Ok(self.settings.admin_grants
                    && party
                        .scope
                        .split_ascii_whitespace()
                        .all(|scope| self.settings.admin_grant_scopes.contains(scope)));
            }
            let registered = self.store.registered_orgs().await?;
            Ok(registered.contains(&party.org))
        } else {
            Ok(!is_admin && org == party.org)
        }
    }

    /// Live and allowed by policy. A live grant that fails the policy is revoked, so restoring
    /// the policy later (re-promotion, the switch turned back on, a wider cap) never revives it.
    pub(super) async fn enforce_policy(&self, grant: &GrantRecord) -> Result<bool, AppError> {
        let now = self.now();
        if !grant.is_live(now) {
            return Ok(false);
        }
        if self.policy_allows(grant).await? {
            return Ok(true);
        }
        let revoked = self
            .store
            .revoke_grant(
                &grant.grant_id,
                None,
                None,
                RevocationReason::PolicyChanged,
                now,
            )
            .await?;
        tracing::info!(revoked, "OAuth grant revoked after a policy change");
        Ok(false)
    }

    /// Revoke every live all-organizations grant the current switch and scope cap no longer
    /// allow. Run at startup, because those settings change only with a restart.
    ///
    /// # Errors
    /// [`AppError`] for storage failures.
    pub async fn reconcile_admin_grants(&self) -> Result<u64, AppError> {
        let now = self.now();
        let mut revoked = 0_u64;
        for grant in self.store.live_grants_in_org(ADMIN_ORG, now).await? {
            let allowed = self.settings.admin_grants
                && grant
                    .party
                    .scope
                    .split_ascii_whitespace()
                    .all(|scope| self.settings.admin_grant_scopes.contains(scope));
            if !allowed
                && self
                    .store
                    .revoke_grant(
                        &grant.grant_id,
                        None,
                        None,
                        RevocationReason::PolicyChanged,
                        now,
                    )
                    .await?
            {
                revoked += 1;
            }
        }
        if revoked > 0 {
            tracing::warn!(
                revoked,
                "all-organizations OAuth grants revoked by the current policy"
            );
        }
        Ok(revoked)
    }

    /// The request-time check behind [`crate::security::oauth::OAuthGrantCheck`].
    pub(super) async fn check_grant(
        &self,
        grant_id: &str,
        subject: &str,
        client_id: &str,
        org: &str,
    ) -> Result<bool, AppError> {
        let Some(grant) = self.store.grant(grant_id).await? else {
            return Ok(false);
        };
        if grant.party.subject != subject
            || grant.client_id != client_id
            || grant.party.org.0 != org
        {
            return Ok(false);
        }
        self.enforce_policy(&grant).await
    }

    /// Verify a token this server signed: signature, `typ`, issuer, audience and expiry. Does not
    /// check the grant.
    pub(super) async fn own_token_claims(&self, token: &str) -> Option<OwnClaims> {
        let mut segments = token.split('.');
        let (Some(protected), Some(payload), Some(signature), None) = (
            segments.next(),
            segments.next(),
            segments.next(),
            segments.next(),
        ) else {
            return None;
        };
        let header = decode_object(protected)?;
        if header.get("alg").and_then(Value::as_str) != Some(SIGNING_ALGORITHM)
            || header.get("typ").and_then(Value::as_str) != Some(ACCESS_TOKEN_TYPE)
            || header.contains_key("crit")
        {
            return None;
        }
        let kid = header.get("kid").and_then(Value::as_str);
        let key = self.verifier.resolve(SIGNING_ALGORITHM, kid).await.ok()?;
        let signing_input = format!("{protected}.{payload}");
        if !jsonwebtoken::crypto::verify(
            signature,
            signing_input.as_bytes(),
            key.key(),
            key.algorithm(),
        )
        .unwrap_or(false)
        {
            return None;
        }
        let claims = decode_object(payload)?;
        let text = |name: &str| claims.get(name).and_then(Value::as_str).map(str::to_owned);
        if text("iss").as_deref() != Some(self.settings.issuer.as_str())
            || text("aud").as_deref() != Some(self.settings.resource.as_str())
            || claims
                .get("exp")
                .and_then(Value::as_i64)
                .is_none_or(|exp| exp <= self.now())
        {
            return None;
        }
        Some(OwnClaims {
            subject: text("sub")?,
            client_id: text("client_id")?,
            grant_id: text("gid")?,
        })
    }

    /// The userinfo response for a live access token: `{ "sub": … }` only.
    ///
    /// # Errors
    /// [`AppError`] for storage failures.
    pub async fn userinfo(&self, token: &str) -> Result<Option<Value>, AppError> {
        let Some(claims) = self.own_token_claims(token).await else {
            return Ok(None);
        };
        let Some(grant) = self.store.grant(&claims.grant_id).await? else {
            return Ok(None);
        };
        if grant.party.subject != claims.subject
            || grant.client_id != claims.client_id
            || !self.enforce_policy(&grant).await?
        {
            return Ok(None);
        }
        Ok(Some(json!({ "sub": claims.subject })))
    }

    /// The signed-in person's live grants.
    ///
    /// # Errors
    /// [`AppError`] for storage failures.
    pub async fn grants_for_viewer(&self, viewer: &Viewer) -> Result<Vec<GrantView>, AppError> {
        let Some(email) = viewer.email.as_ref() else {
            return Ok(Vec::new());
        };
        let listings = self.store.grants_for_email(&email.0, self.now()).await?;
        Ok(listings
            .into_iter()
            .map(|listing| {
                let grant = listing.grant;
                GrantView {
                    revoke_token: form_token(
                        self.keys.form_key(),
                        &[REVOKE_PURPOSE, &email.0.to_lowercase(), &grant.grant_id],
                    ),
                    grant_id: grant.grant_id,
                    client_name: listing.client_name,
                    redirect_origins: listing
                        .redirect_uris
                        .iter()
                        .filter_map(|uri| url::Url::parse(uri).ok())
                        .map(|url| url.origin().ascii_serialization())
                        .collect(),
                    org: grant.party.org.0,
                    scopes: grant
                        .party
                        .scope
                        .split_ascii_whitespace()
                        .map(str::to_owned)
                        .collect(),
                    created_at: grant.created_at,
                    last_used_at: grant.last_used_at,
                    expires_at: grant.expires_at,
                }
            })
            .collect())
    }

    /// Revoke a person's grants in `org` after an administrator removes their explicit
    /// membership. With Access sync enabled this is the offboarding path, so the grants end with
    /// the Access policy entry rather than at the next membership-dependent check.
    ///
    /// # Errors
    /// [`AppError`] for storage failures.
    pub async fn revoke_for_removed_member(&self, email: &str, org: &str) -> Result<u64, AppError> {
        let revoked = self
            .store
            .revoke_grants_for_member(
                &email.to_lowercase(),
                org,
                RevocationReason::MembershipRemoved,
                self.now(),
            )
            .await?;
        tracing::info!(revoked, "OAuth grants revoked after membership removal");
        Ok(revoked)
    }

    /// Revoke one of the signed-in person's grants. Returns `false` for a bad form token or a
    /// grant that is not theirs.
    ///
    /// # Errors
    /// [`AppError`] for storage failures.
    pub async fn revoke_for_viewer(
        &self,
        viewer: &Viewer,
        grant_id: &str,
        presented_token: &str,
    ) -> Result<bool, AppError> {
        let Some(email) = viewer.email.as_ref() else {
            return Ok(false);
        };
        let email = email.0.to_lowercase();
        if !form_token_matches(
            self.keys.form_key(),
            &[REVOKE_PURPOSE, &email, grant_id],
            presented_token,
        ) {
            return Ok(false);
        }
        let revoked = self
            .store
            .revoke_grant(
                grant_id,
                Some(&email),
                None,
                RevocationReason::UserRevoked,
                self.now(),
            )
            .await?;
        tracing::info!(revoked, "OAuth grant revoked from settings");
        Ok(revoked)
    }
}
