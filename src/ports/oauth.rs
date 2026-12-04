//! Storage port for the built-in OAuth authorization server (ADR-0027).
//!
//! Every credential crosses this port as a SHA-256 hex hash. The adapter never sees a usable
//! authorization code, refresh token, client secret or consent ticket.

use std::fmt;

use crate::{
    error::AppError,
    model::{OrgId, Role},
    ports::BoxFuture,
};

/// RFC 7591 `token_endpoint_auth_method` values this server accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClientAuthMethod {
    /// Public client: no secret.
    None,
    /// Secret in the form body.
    ClientSecretPost,
    /// Secret in HTTP Basic authentication.
    ClientSecretBasic,
}

impl ClientAuthMethod {
    /// The registered wire value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::ClientSecretPost => "client_secret_post",
            Self::ClientSecretBasic => "client_secret_basic",
        }
    }

    /// Parse a registered wire value.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "none" => Some(Self::None),
            "client_secret_post" => Some(Self::ClientSecretPost),
            "client_secret_basic" => Some(Self::ClientSecretBasic),
            _ => None,
        }
    }

    /// Whether the client holds a secret.
    #[must_use]
    pub const fn is_confidential(self) -> bool {
        !matches!(self, Self::None)
    }
}

/// One dynamically registered client.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OAuthClientRecord {
    pub client_id: String,
    /// SHA-256 hex of the client secret; `None` for public clients.
    pub secret_hash: Option<String>,
    pub auth_method: ClientAuthMethod,
    pub client_name: String,
    pub redirect_uris: Vec<String>,
    /// Whether the client registered the `refresh_token` grant.
    pub refresh_allowed: bool,
    pub created_at: i64,
}

/// The person, organization and access a code or grant carries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrantParty {
    /// Opaque per-person subject (`oasub_…`).
    pub subject: String,
    pub email: String,
    pub org: OrgId,
    /// An administrator chose this organization on the consent page.
    pub admin_chosen: bool,
    pub role: Role,
    /// Space-separated granted scopes.
    pub scope: String,
}

/// A consent page waiting for the person's decision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConsentRequestRecord {
    pub ticket_hash: String,
    pub email: String,
    pub client_id: String,
    pub redirect_uri: String,
    pub scope: String,
    pub state: Option<String>,
    pub code_challenge: String,
    pub resource: String,
    /// The organization the page showed to a member; `None` when an administrator chooses.
    pub fixed_org: Option<OrgId>,
    /// Scopes the "All organizations" choice showed; `None` when it was not offered.
    pub all_orgs_scope: Option<String>,
    pub expires_at: i64,
}

/// One issued authorization code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthorizationCodeRecord {
    pub code_hash: String,
    pub client_id: String,
    pub redirect_uri: String,
    pub code_challenge: String,
    pub resource: String,
    pub party: GrantParty,
    pub expires_at: i64,
}

/// The result of consuming an authorization code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CodeRedemption {
    /// First use. The code is now consumed; the caller still checks expiry and bindings.
    Fresh(Box<AuthorizationCodeRecord>),
    /// The code was already consumed. Any grant issued from it is now revoked.
    Replayed,
    /// No such code.
    Missing,
}

/// One grant: the durable result of a consent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrantRecord {
    pub grant_id: String,
    pub client_id: String,
    pub party: GrantParty,
    pub resource: String,
    pub refresh_allowed: bool,
    pub created_at: i64,
    pub expires_at: i64,
    pub last_used_at: Option<i64>,
    pub revoked_at: Option<i64>,
}

impl GrantRecord {
    /// Not revoked and inside its absolute lifetime.
    #[must_use]
    pub const fn is_live(&self, now: i64) -> bool {
        self.revoked_at.is_none() && self.expires_at > now
    }
}

/// A grant with the client details the grants page shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrantListing {
    pub grant: GrantRecord,
    pub client_name: String,
    pub redirect_uris: Vec<String>,
}

/// A new refresh token for a known grant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefreshTokenRecord {
    pub token_hash: String,
    pub grant_id: String,
    pub expires_at: i64,
}

/// The result of presenting a refresh token.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RefreshRotation {
    /// The old token is spent and the new one is stored.
    Rotated(Box<GrantRecord>),
    /// The token was already used. The whole grant is now revoked.
    Reused,
    /// Unknown, expired, another client's, or its grant is no longer live.
    Invalid,
    /// The requested scope is wider than the grant. The token was not spent.
    InvalidScope,
}

/// Why a grant was revoked. Stored for operators; never shown to clients.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RevocationReason {
    /// The person revoked it on the grants page.
    UserRevoked,
    /// The client called the revocation endpoint.
    ClientRevoked,
    /// A consumed authorization code was presented again.
    CodeReplay,
    /// A used refresh token was presented again.
    RefreshReuse,
    /// An administrator removed the person's explicit organization membership.
    MembershipRemoved,
    /// The grant no longer satisfies the current policy (organization, administrator status,
    /// all-organizations switch or scope cap).
    PolicyChanged,
}

impl RevocationReason {
    /// Stored value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::UserRevoked => "user_revoked",
            Self::ClientRevoked => "client_revoked",
            Self::CodeReplay => "code_replay",
            Self::RefreshReuse => "refresh_reuse",
            Self::MembershipRemoved => "membership_removed",
            Self::PolicyChanged => "policy_changed",
        }
    }
}

/// Durable authorization-server state.
pub trait OAuthStore: Send + Sync + fmt::Debug {
    /// In one transaction: purge finished state, delete clients with no grant or code created
    /// before `stale_before`, and store `client` only when fewer than `max_clients` remain.
    /// Returns whether the client was stored.
    fn register_client(
        &self,
        client: OAuthClientRecord,
        stale_before: i64,
        max_clients: u64,
        now: i64,
    ) -> BoxFuture<'_, Result<bool, AppError>>;

    /// Look up a client.
    fn client<'a>(
        &'a self,
        client_id: &'a str,
    ) -> BoxFuture<'a, Result<Option<OAuthClientRecord>, AppError>>;

    /// Return the subject stored for `email`, storing `candidate` when there is none.
    fn subject_for_email<'a>(
        &'a self,
        email: &'a str,
        candidate: &'a str,
        now: i64,
    ) -> BoxFuture<'a, Result<String, AppError>>;

    /// Store a consent request and delete expired consent requests and codes.
    fn put_consent(
        &self,
        consent: ConsentRequestRecord,
        now: i64,
    ) -> BoxFuture<'_, Result<(), AppError>>;

    /// Remove and return an unexpired consent request that belongs to `email`.
    fn take_consent<'a>(
        &'a self,
        ticket_hash: &'a str,
        email: &'a str,
        now: i64,
    ) -> BoxFuture<'a, Result<Option<ConsentRequestRecord>, AppError>>;

    /// Store a new authorization code.
    fn put_code(&self, code: AuthorizationCodeRecord) -> BoxFuture<'_, Result<(), AppError>>;

    /// Atomically consume a code issued to `client_id`. A second consumption by the same client
    /// revokes the grant issued from it. A code issued to another client is reported as
    /// [`CodeRedemption::Missing`] and left unchanged, so a client holding someone else's code can
    /// neither burn it nor revoke the grant issued from it.
    fn consume_code<'a>(
        &'a self,
        code_hash: &'a str,
        client_id: &'a str,
        now: i64,
    ) -> BoxFuture<'a, Result<CodeRedemption, AppError>>;

    /// Store the grant issued from `code_hash` and its first refresh token. Returns `false`, and
    /// stores the grant as revoked, when the code was replayed in the meantime.
    fn create_grant<'a>(
        &'a self,
        code_hash: &'a str,
        grant: GrantRecord,
        refresh: Option<RefreshTokenRecord>,
        now: i64,
    ) -> BoxFuture<'a, Result<bool, AppError>>;

    /// Spend `old_hash` for `client_id` and store `new_hash`. The new token expires at
    /// `new_expires_at` or at the grant's own expiry, whichever is first. Reuse is detected
    /// before `requested_scope` is checked, so a scope error never hides a reuse.
    fn rotate_refresh<'a>(
        &'a self,
        old_hash: &'a str,
        client_id: &'a str,
        requested_scope: Option<&'a str>,
        new_hash: &'a str,
        new_expires_at: i64,
        now: i64,
    ) -> BoxFuture<'a, Result<RefreshRotation, AppError>>;

    /// Look up one grant.
    fn grant<'a>(
        &'a self,
        grant_id: &'a str,
    ) -> BoxFuture<'a, Result<Option<GrantRecord>, AppError>>;

    /// The grant a refresh token belongs to, when that grant was issued to `client_id`.
    fn grant_for_refresh<'a>(
        &'a self,
        token_hash: &'a str,
        client_id: &'a str,
    ) -> BoxFuture<'a, Result<Option<String>, AppError>>;

    /// Revoke a grant and delete its refresh tokens. `email`, when set, must own the grant;
    /// `client_id`, when set, must be the grant's client. Returns whether a live grant changed.
    fn revoke_grant<'a>(
        &'a self,
        grant_id: &'a str,
        email: Option<&'a str>,
        client_id: Option<&'a str>,
        reason: RevocationReason,
        now: i64,
    ) -> BoxFuture<'a, Result<bool, AppError>>;

    /// Revoke every live grant of `email` in `org`. Returns how many were revoked.
    fn revoke_grants_for_member<'a>(
        &'a self,
        email: &'a str,
        org: &'a str,
        reason: RevocationReason,
        now: i64,
    ) -> BoxFuture<'a, Result<u64, AppError>>;

    /// Live grants for `org`, oldest first.
    fn live_grants_in_org<'a>(
        &'a self,
        org: &'a str,
        now: i64,
    ) -> BoxFuture<'a, Result<Vec<GrantRecord>, AppError>>;

    /// Live grants that belong to `email`, newest first.
    fn grants_for_email<'a>(
        &'a self,
        email: &'a str,
        now: i64,
    ) -> BoxFuture<'a, Result<Vec<GrantListing>, AppError>>;

    /// Registered organization names, sorted. Excludes `admin`.
    fn registered_orgs(&self) -> BoxFuture<'_, Result<Vec<OrgId>, AppError>>;
}

/// Resolves a person's current organization and administrator status.
pub trait OAuthOrgResolver: Send + Sync + fmt::Debug {
    /// `(org, is_admin)` for an authenticated email, as `ViewerIdentity` would resolve it now.
    fn org_for_email<'a>(
        &'a self,
        email: &'a str,
    ) -> BoxFuture<'a, Result<(OrgId, bool), AppError>>;
}
