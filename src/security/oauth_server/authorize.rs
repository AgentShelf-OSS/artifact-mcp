//! Authorization endpoint: request validation, consent and code issue (ADR-0027).
//!
//! Errors that would redirect to an unverified URI render an error page instead (RFC 6749
//! §4.1.2.1). Once the client and redirect URI are verified, errors go back to the client with
//! `state` and `iss`.

use std::fmt;

use serde::Deserialize;

use crate::{
    error::AppError,
    model::{OrgId, Viewer},
    ports::oauth::{AuthorizationCodeRecord, ConsentRequestRecord, GrantParty, OAuthClientRecord},
    security::{
        auth::ADMIN_ORG,
        oauth::{SCOPE_DELETE, SCOPE_PUBLISH, SCOPE_READ, SCOPE_REVIEW, SCOPE_VISIBILITY},
    },
};

use super::{
    ALL_ORGANIZATIONS, CODE_TTL_SECONDS, CONSENT_TTL_SECONDS, OAuthServer, grantable_scope,
    join_scopes, role_for_scopes,
    secrets::{OpaqueSecret, random_id, valid_s256_challenge},
};

/// Longest accepted `state`, in bytes.
const MAX_STATE_BYTES: usize = 2_048;

/// The authorization request query. Repeated parameters are rejected by the extractor.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct AuthorizeQuery {
    pub response_type: Option<String>,
    pub client_id: Option<String>,
    pub redirect_uri: Option<String>,
    pub scope: Option<String>,
    pub state: Option<String>,
    pub code_challenge: Option<String>,
    pub code_challenge_method: Option<String>,
    pub resource: Option<String>,
}

/// Which organization the grant covers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OrgChoice {
    /// A member's own organization.
    Fixed(OrgId),
    /// An administrator picks one registered organization or, when enabled, all of them.
    Choose {
        orgs: Vec<OrgId>,
        /// Scopes an all-organizations grant would hold; `None` hides that choice.
        all_organizations: Option<Vec<&'static str>>,
    },
}

/// Everything the consent page shows. `Debug` redacts the ticket.
#[derive(Clone)]
pub struct ConsentView {
    /// Single-use ticket the form posts back. Shown only in this page.
    pub ticket: String,
    pub client_name: String,
    pub redirect_origin: String,
    pub scopes: Vec<&'static str>,
    pub org: OrgChoice,
    pub email: String,
}

impl fmt::Debug for ConsentView {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ConsentView")
            .field("client_name", &self.client_name)
            .field("redirect_origin", &self.redirect_origin)
            .field("scopes", &self.scopes)
            .field("org", &self.org)
            .finish_non_exhaustive()
    }
}

/// The person's answer on the consent page. `Debug` redacts the ticket.
#[derive(Clone, Default, Deserialize)]
pub struct ConsentDecision {
    pub ticket: String,
    pub decision: String,
    pub org: Option<String>,
}

impl fmt::Debug for ConsentDecision {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ConsentDecision")
            .field("decision", &self.decision)
            .field("org", &self.org)
            .finish_non_exhaustive()
    }
}

/// What the authorization endpoint does next. `Debug` redacts redirect URLs, which carry codes.
#[derive(Clone)]
pub enum AuthorizeOutcome {
    /// Show an error page; never redirect.
    ErrorPage(&'static str),
    /// Redirect the browser to the client.
    Redirect(String),
    /// Show the consent page.
    Consent(ConsentView),
}

impl fmt::Debug for AuthorizeOutcome {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ErrorPage(message) => formatter.debug_tuple("ErrorPage").field(message).finish(),
            Self::Redirect(_) => formatter.write_str("Redirect(<redacted>)"),
            Self::Consent(view) => formatter.debug_tuple("Consent").field(view).finish(),
        }
    }
}

/// Plain-language description of one scope for the consent page.
#[must_use]
pub const fn consent_scope_description(scope: &str) -> &'static str {
    match scope.as_bytes() {
        b"artifacts:read" => "Read artifacts, collections, revisions and data bindings",
        b"artifacts:publish" => "Publish and update artifacts, categories, collections and data",
        b"artifacts:review" => "Read and resolve feedback",
        b"artifacts:visibility" => "Change visibility and create, list or revoke share links",
        b"artifacts:delete" => "Delete artifacts that you own",
        _ => "Unknown permission",
    }
}

// The match above must cover every grantable scope.
const _: () = {
    assert!(!matches!(
        consent_scope_description(SCOPE_READ).as_bytes(),
        b"Unknown permission"
    ));
    assert!(!matches!(
        consent_scope_description(SCOPE_PUBLISH).as_bytes(),
        b"Unknown permission"
    ));
    assert!(!matches!(
        consent_scope_description(SCOPE_REVIEW).as_bytes(),
        b"Unknown permission"
    ));
    assert!(!matches!(
        consent_scope_description(SCOPE_VISIBILITY).as_bytes(),
        b"Unknown permission"
    ));
    assert!(!matches!(
        consent_scope_description(SCOPE_DELETE).as_bytes(),
        b"Unknown permission"
    ));
};

/// The cross-tenant `admin` organization and an empty organization can never be granted.
fn reserved_org(org: &OrgId) -> bool {
    org.0.is_empty() || org.0 == ADMIN_ORG
}

/// Append query parameters to a registered redirect URI.
fn redirect_with(uri: &str, params: &[(&str, &str)]) -> Result<String, AppError> {
    let mut url = url::Url::parse(uri).map_err(|_| AppError::Internal)?;
    {
        let mut pairs = url.query_pairs_mut();
        for (key, value) in params {
            pairs.append_pair(key, value);
        }
    }
    Ok(url.into())
}

fn origin_of(uri: &str) -> String {
    url::Url::parse(uri).map_or_else(|_| uri.to_owned(), |url| url.origin().ascii_serialization())
}

impl OAuthServer {
    fn error_redirect(
        &self,
        redirect_uri: &str,
        error: &str,
        description: &str,
        state: Option<&str>,
    ) -> Result<AuthorizeOutcome, AppError> {
        let mut params = vec![("error", error), ("error_description", description)];
        if let Some(state) = state {
            params.push(("state", state));
        }
        params.push(("iss", self.settings.issuer.as_str()));
        Ok(AuthorizeOutcome::Redirect(redirect_with(
            redirect_uri,
            &params,
        )?))
    }

    /// Verify the client and the exact redirect URI. Failures never redirect.
    async fn verified_client(
        &self,
        client_id: Option<&str>,
        redirect_uri: Option<&str>,
    ) -> Result<Result<(OAuthClientRecord, String), &'static str>, AppError> {
        let Some(client_id) = client_id.filter(|id| !id.is_empty()) else {
            return Ok(Err("The request does not name a client."));
        };
        let Some(client) = self.store.client(client_id).await? else {
            return Ok(Err("This client is not registered with this server."));
        };
        let redirect_uri = match redirect_uri {
            Some(uri)
                if client
                    .redirect_uris
                    .iter()
                    .any(|registered| registered == uri) =>
            {
                uri.to_owned()
            }
            Some(_) => {
                return Ok(Err(
                    "The redirect URI does not match the registered client.",
                ));
            }
            None => {
                return Ok(Err(
                    "The request must name one of the client's redirect URIs.",
                ));
            }
        };
        Ok(Ok((client, redirect_uri)))
    }

    /// Validate an authorization request and prepare the consent page.
    ///
    /// # Errors
    /// [`AppError`] only for storage or randomness failures.
    pub async fn begin_authorization(
        &self,
        query: &AuthorizeQuery,
        viewer: &Viewer,
    ) -> Result<AuthorizeOutcome, AppError> {
        let (Some(email), Some(viewer_org)) = (viewer.email.as_ref(), viewer.org.as_ref()) else {
            return Ok(AuthorizeOutcome::ErrorPage(
                "Sign in to approve this request.",
            ));
        };
        let (client, redirect_uri) = match self
            .verified_client(query.client_id.as_deref(), query.redirect_uri.as_deref())
            .await?
        {
            Ok(verified) => verified,
            Err(message) => return Ok(AuthorizeOutcome::ErrorPage(message)),
        };
        let state = query.state.as_deref();
        if state.is_some_and(|state| state.len() > MAX_STATE_BYTES) {
            return self.error_redirect(
                &redirect_uri,
                "invalid_request",
                "state is too long",
                None,
            );
        }
        let reject = |error: &str, description: &str| {
            self.error_redirect(&redirect_uri, error, description, state)
        };
        if query.response_type.as_deref() != Some("code") {
            return reject("unsupported_response_type", "response_type must be code");
        }
        if query.code_challenge_method.as_deref() != Some("S256") {
            return reject("invalid_request", "code_challenge_method must be S256");
        }
        let Some(code_challenge) = query
            .code_challenge
            .as_deref()
            .filter(|challenge| valid_s256_challenge(challenge))
        else {
            return reject("invalid_request", "a valid S256 code_challenge is required");
        };
        if !self.resource_matches(query.resource.as_deref()) {
            return reject(
                "invalid_target",
                "resource must be this server's MCP endpoint",
            );
        }
        let Ok(scopes) = grantable_scope(query.scope.as_deref()) else {
            return reject("invalid_scope", "no requested scope can be granted");
        };
        let org = if viewer.is_admin {
            let orgs = self.store.registered_orgs().await?;
            if orgs.is_empty() {
                return Ok(AuthorizeOutcome::ErrorPage(
                    "No organization is registered yet. Create one in Administration first.",
                ));
            }
            OrgChoice::Choose {
                orgs,
                all_organizations: self
                    .settings
                    .all_organizations_scopes(scopes.iter().copied()),
            }
        } else if reserved_org(viewer_org) {
            return Ok(AuthorizeOutcome::ErrorPage(
                "Your account does not resolve to an organization that can be connected.",
            ));
        } else {
            OrgChoice::Fixed(viewer_org.clone())
        };
        let ticket = OpaqueSecret::generate(self.random.as_ref(), "oat_")?;
        let now = self.now();
        self.store
            .put_consent(
                ConsentRequestRecord {
                    ticket_hash: ticket.hash(),
                    email: email.0.clone(),
                    client_id: client.client_id.clone(),
                    redirect_uri: redirect_uri.clone(),
                    scope: join_scopes(scopes.iter().copied()),
                    state: query.state.clone(),
                    code_challenge: code_challenge.to_owned(),
                    resource: self.settings.resource.clone(),
                    fixed_org: match &org {
                        OrgChoice::Fixed(org) => Some(org.clone()),
                        OrgChoice::Choose { .. } => None,
                    },
                    all_orgs_scope: match &org {
                        OrgChoice::Choose {
                            all_organizations: Some(scopes),
                            ..
                        } => Some(join_scopes(scopes.iter().copied())),
                        _ => None,
                    },
                    expires_at: now + CONSENT_TTL_SECONDS,
                },
                now,
            )
            .await?;
        Ok(AuthorizeOutcome::Consent(ConsentView {
            ticket: ticket.expose().to_owned(),
            client_name: client.client_name,
            redirect_origin: origin_of(&redirect_uri),
            scopes: scopes.into_iter().collect(),
            org,
            email: email.0.clone(),
        }))
    }

    /// Apply the person's consent decision and redirect back to the client.
    ///
    /// # Errors
    /// [`AppError`] only for storage or randomness failures.
    pub async fn decide(
        &self,
        decision: &ConsentDecision,
        viewer: &Viewer,
    ) -> Result<AuthorizeOutcome, AppError> {
        let (Some(email), Some(viewer_org)) = (viewer.email.as_ref(), viewer.org.as_ref()) else {
            return Ok(AuthorizeOutcome::ErrorPage(
                "Sign in to approve this request.",
            ));
        };
        let now = self.now();
        let ticket = OpaqueSecret::presented(&decision.ticket);
        let Some(consent) = self
            .store
            .take_consent(&ticket.hash(), &email.0, now)
            .await?
        else {
            return Ok(AuthorizeOutcome::ErrorPage(
                "This request expired or was already answered. Start again from the app.",
            ));
        };
        let Some(client) = self.store.client(&consent.client_id).await? else {
            return Ok(AuthorizeOutcome::ErrorPage(
                "This client is no longer registered.",
            ));
        };
        if !client.redirect_uris.contains(&consent.redirect_uri) {
            return Ok(AuthorizeOutcome::ErrorPage(
                "The redirect URI does not match the registered client.",
            ));
        }
        let state = consent.state.as_deref();
        if decision.decision != "approve" {
            return self.error_redirect(
                &consent.redirect_uri,
                "access_denied",
                "the person declined the request",
                state,
            );
        }
        // The approval must cover what the page showed: the same mode and, for a member, the
        // same organization. A change in between needs a fresh consent.
        if viewer.is_admin != consent.fixed_org.is_none()
            || consent
                .fixed_org
                .as_ref()
                .is_some_and(|shown| shown != viewer_org || reserved_org(shown))
        {
            return Ok(AuthorizeOutcome::ErrorPage(
                "Your organization changed after this page opened. Start again from the app.",
            ));
        }
        let mut scope = consent.scope.clone();
        let (org, admin_chosen) = if viewer.is_admin
            && decision.org.as_deref() == Some(ALL_ORGANIZATIONS)
        {
            // ADR-0027 all-organizations grant: opt-in, and capped to the configured scopes.
            let Some(scopes) = self
                .settings
                .all_organizations_scopes(consent.scope.split_ascii_whitespace())
            else {
                return Ok(AuthorizeOutcome::ErrorPage(
                    "Access to all organizations is not available for this request.",
                ));
            };
            let current = join_scopes(scopes);
            // Grant exactly what the page showed; a cap change in between needs fresh
            // consent.
            if consent.all_orgs_scope.as_deref() != Some(current.as_str()) {
                return Ok(AuthorizeOutcome::ErrorPage(
                    "The permissions for all organizations changed after this page opened. Start again from the app.",
                ));
            }
            scope = current;
            (OrgId(ADMIN_ORG.to_owned()), true)
        } else if viewer.is_admin {
            let chosen = decision.org.as_deref().unwrap_or_default();
            let registered = self.store.registered_orgs().await?;
            if chosen == ADMIN_ORG || !registered.iter().any(|org| org.0 == chosen) {
                return Ok(AuthorizeOutcome::ErrorPage(
                    "Choose one registered organization for this connection.",
                ));
            }
            (OrgId(chosen.to_owned()), true)
        } else {
            (viewer_org.clone(), false)
        };
        let candidate = random_id(self.random.as_ref(), "oasub_")?;
        let subject = self
            .store
            .subject_for_email(&email.0, &candidate, now)
            .await?;
        let code = OpaqueSecret::generate(self.random.as_ref(), "oac_")?;
        let role = role_for_scopes(scope.split_ascii_whitespace());
        self.store
            .put_code(AuthorizationCodeRecord {
                code_hash: code.hash(),
                client_id: client.client_id,
                redirect_uri: consent.redirect_uri.clone(),
                code_challenge: consent.code_challenge,
                resource: consent.resource,
                party: GrantParty {
                    subject,
                    email: email.0.clone(),
                    org,
                    admin_chosen,
                    role,
                    scope,
                },
                expires_at: now + CODE_TTL_SECONDS,
            })
            .await?;
        tracing::info!(admin_chosen, "OAuth authorization code issued");
        let mut params = vec![("code", code.expose())];
        if let Some(state) = state {
            params.push(("state", state));
        }
        params.push(("iss", self.settings.issuer.as_str()));
        Ok(AuthorizeOutcome::Redirect(redirect_with(
            &consent.redirect_uri,
            &params,
        )?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redirects_append_to_an_existing_query() {
        assert_eq!(
            redirect_with(
                "https://app.example/cb?x=1",
                &[("code", "a b"), ("iss", "https://i")]
            )
            .expect("url"),
            "https://app.example/cb?x=1&code=a+b&iss=https%3A%2F%2Fi"
        );
    }
}
