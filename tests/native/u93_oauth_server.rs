//! ADR-0027 built-in authorization server: service-level behaviour on a real migrated database
//! with a controllable clock. HTTP behaviour is in `u93_oauth_routes`.

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use artifact_mcp::{
    config::{AppConfig, FixedClock, MapEnv, OsRandom},
    error::AppError,
    model::{EmailAddress, OrgId, Viewer},
    persistence::{db::Database, oauth::SqliteOAuthStore},
    ports::{BoxFuture, PublisherAuthenticator, oauth::OAuthOrgResolver},
    security::{
        oauth::{OAuthAuthenticator, OAuthTokenRejection},
        oauth_server::{
            AuthorizeOutcome, AuthorizeQuery, ClientCredentials, ConsentDecision, OAuthError,
            OAuthServer, OrgChoice, PresentedAuth, SigningKeys, TokenRequest, TokenResponse,
        },
    },
};
use axum::http::{HeaderMap, HeaderValue, header};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub(super) const SIGNING_KEY: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAE";
const ISSUER: &str = "https://artifacts.example.test";
const RESOURCE: &str = "https://artifacts.example.test/mcp";
const REDIRECT: &str = "https://client.example.test/callback";
pub(super) const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

pub(super) fn challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Organization resolution the tests can change mid-flow.
#[derive(Debug, Default)]
struct Orgs(Mutex<BTreeMap<String, (OrgId, bool)>>);

impl Orgs {
    fn set(&self, email: &str, org: &str, admin: bool) {
        self.0
            .lock()
            .expect("orgs lock")
            .insert(email.to_owned(), (OrgId::from(org), admin));
    }
}

impl OAuthOrgResolver for Orgs {
    fn org_for_email<'a>(
        &'a self,
        email: &'a str,
    ) -> BoxFuture<'a, Result<(OrgId, bool), AppError>> {
        let resolved = self
            .0
            .lock()
            .expect("orgs lock")
            .get(email)
            .cloned()
            .unwrap_or((OrgId::from("nobody"), false));
        Box::pin(async move { Ok(resolved) })
    }
}

struct Harness {
    _temp: TempDir,
    server: Arc<OAuthServer>,
    clock: Arc<FixedClock>,
    orgs: Arc<Orgs>,
    authenticator: OAuthAuthenticator,
    pool: artifact_mcp::persistence::db::DbPool,
}

fn config(data_dir: &std::path::Path, admin_grants: bool) -> AppConfig {
    config_with_cap(data_dir, admin_grants, "artifacts:read")
}

fn config_with_cap(data_dir: &std::path::Path, admin_grants: bool, cap: &str) -> AppConfig {
    AppConfig::from_source(
        &MapEnv::empty()
            .with("PUBLIC_BASE_URL", ISSUER)
            .with("MCP_OAUTH_AS_SIGNING_KEY", SIGNING_KEY)
            .with("TRUST_ACCESS_HEADERS", "1")
            .with("LISTEN_HOST", "127.0.0.1")
            .with("DATA_DIR", data_dir.to_str().expect("utf-8 temp path"))
            .with(
                "MCP_OAUTH_AS_ALLOW_ADMIN_GRANTS",
                if admin_grants { "1" } else { "0" },
            )
            .with("MCP_OAUTH_AS_ADMIN_GRANT_SCOPES", cap),
    )
    .expect("valid built-in OAuth configuration")
}

impl Harness {
    fn new() -> Self {
        Self::with_admin_grants(false)
    }

    fn with_admin_grants(admin_grants: bool) -> Self {
        let sequence = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "artifact-mcp-u93-{}-{sequence}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).expect("temp dir");
        let config = config(&path, admin_grants);
        let pool = Database::open(&config).expect("migrated database");
        let clock = Arc::new(FixedClock::from_seconds(1_900_000_000));
        let orgs = Arc::new(Orgs::default());
        orgs.set("alice@acme.test", "acme", false);
        orgs.set("root@ops.test", "admin", true);
        let server = Arc::new(
            OAuthServer::with_sources(
                &config,
                Arc::new(SqliteOAuthStore::new(pool.clone())),
                orgs.clone(),
                clock.clone(),
                Arc::new(OsRandom),
            )
            .expect("server"),
        );
        let authenticator = OAuthAuthenticator::with_clock(
            config.oauth.clone(),
            server.keys().jwks_provider().expect("jwks"),
            clock.clone(),
        )
        .with_grant_check(server.clone());
        Self {
            _temp: TempDir(path),
            server,
            clock,
            orgs,
            authenticator,
            pool,
        }
    }

    /// Restart the server on the same database with all-organizations grants on or off.
    fn reconfigure(&mut self, admin_grants: bool) {
        self.reconfigure_with(admin_grants, "artifacts:read");
    }

    fn reconfigure_with(&mut self, admin_grants: bool, cap: &str) {
        let config = config_with_cap(&self._temp.0, admin_grants, cap);
        self.server = Arc::new(
            OAuthServer::with_sources(
                &config,
                Arc::new(SqliteOAuthStore::new(self.pool.clone())),
                self.orgs.clone(),
                self.clock.clone(),
                Arc::new(OsRandom),
            )
            .expect("server"),
        );
        self.authenticator = OAuthAuthenticator::with_clock(
            config.oauth.clone(),
            self.server.keys().jwks_provider().expect("jwks"),
            self.clock.clone(),
        )
        .with_grant_check(self.server.clone());
    }

    fn add_org(&self, name: &str) {
        let conn = artifact_mcp::persistence::db::checkout(&self.pool).expect("checkout");
        conn.execute("INSERT INTO orgs (name) VALUES (?1)", [name])
            .expect("insert org");
    }

    async fn register(&self, method: &str) -> (String, Option<String>) {
        let registered = self
            .server
            .register(&json!({
                "client_name": "AgentShelf",
                "redirect_uris": [REDIRECT],
                "grant_types": ["authorization_code", "refresh_token"],
                "response_types": ["code"],
                "token_endpoint_auth_method": method,
            }))
            .await
            .expect("registered");
        (
            registered["client_id"].as_str().expect("id").to_owned(),
            registered["client_secret"].as_str().map(str::to_owned),
        )
    }

    async fn code_for(
        &self,
        client_id: &str,
        email: &str,
        scope: &str,
        org: Option<&str>,
    ) -> String {
        let (resolved, admin) = self
            .orgs
            .org_for_email(email)
            .await
            .expect("resolve viewer");
        let viewer = Viewer {
            email: Some(EmailAddress::from(email)),
            org: Some(resolved),
            is_admin: admin,
        };
        let query = AuthorizeQuery {
            response_type: Some("code".to_owned()),
            client_id: Some(client_id.to_owned()),
            redirect_uri: Some(REDIRECT.to_owned()),
            scope: Some(scope.to_owned()),
            state: Some("st".to_owned()),
            code_challenge: Some(challenge(VERIFIER)),
            code_challenge_method: Some("S256".to_owned()),
            resource: Some(RESOURCE.to_owned()),
        };
        let AuthorizeOutcome::Consent(view) = self
            .server
            .begin_authorization(&query, &viewer)
            .await
            .expect("begin")
        else {
            panic!("expected a consent page");
        };
        let decision = ConsentDecision {
            ticket: view.ticket,
            decision: "approve".to_owned(),
            org: org.map(str::to_owned),
        };
        let AuthorizeOutcome::Redirect(location) = self
            .server
            .decide(&decision, &viewer)
            .await
            .expect("decide")
        else {
            panic!("expected a redirect");
        };
        let url = url::Url::parse(&location).expect("redirect URL");
        let params: BTreeMap<_, _> = url.query_pairs().into_owned().collect();
        assert_eq!(params.get("iss").map(String::as_str), Some(ISSUER));
        assert_eq!(params.get("state").map(String::as_str), Some("st"));
        params.get("code").expect("code").clone()
    }

    async fn exchange(
        &self,
        credentials: &ClientCredentials,
        code: &str,
        verifier: &str,
    ) -> Result<TokenResponse, OAuthError> {
        self.server
            .token(
                credentials,
                &TokenRequest {
                    grant_type: Some("authorization_code".to_owned()),
                    code: Some(code.to_owned()),
                    redirect_uri: Some(REDIRECT.to_owned()),
                    code_verifier: Some(verifier.to_owned()),
                    resource: Some(RESOURCE.to_owned()),
                    ..TokenRequest::default()
                },
            )
            .await
    }

    async fn refresh(
        &self,
        credentials: &ClientCredentials,
        refresh_token: &str,
        scope: Option<&str>,
    ) -> Result<TokenResponse, OAuthError> {
        self.server
            .token(
                credentials,
                &TokenRequest {
                    grant_type: Some("refresh_token".to_owned()),
                    refresh_token: Some(refresh_token.to_owned()),
                    resource: Some(RESOURCE.to_owned()),
                    scope: scope.map(str::to_owned),
                    ..TokenRequest::default()
                },
            )
            .await
    }

    async fn authenticate(
        &self,
        access_token: &str,
    ) -> Result<artifact_mcp::model::PublisherIdentity, AppError> {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {access_token}")).expect("header"),
        );
        self.authenticator.authenticate(&headers).await
    }
}

fn post_credentials(client_id: &str, secret: Option<&str>) -> ClientCredentials {
    ClientCredentials {
        client_id: Some(client_id.to_owned()),
        secret: secret.map(str::to_owned),
        auth: if secret.is_some() {
            PresentedAuth::Post
        } else {
            PresentedAuth::None
        },
    }
}

fn claims(token: &str) -> Value {
    let payload = token.split('.').nth(1).expect("payload");
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(payload).expect("base64")).expect("json")
}

#[tokio::test]
async fn code_flow_issues_a_delegated_token_the_resource_server_accepts() {
    let harness = Harness::new();
    let (client_id, secret) = harness.register("client_secret_post").await;
    let credentials = post_credentials(&client_id, secret.as_deref());
    let code = harness
        .code_for(
            &client_id,
            "alice@acme.test",
            "artifacts:read audit:read",
            None,
        )
        .await;
    let issued = harness
        .exchange(&credentials, &code, VERIFIER)
        .await
        .expect("token");
    assert_eq!(
        issued.scope, "artifacts:read",
        "audit scopes are never granted"
    );
    assert!(issued.expires_in <= 600);
    let body = issued.body();
    assert_eq!(body["token_type"], "Bearer");
    assert!(body["refresh_token"].as_str().is_some());

    let claims = claims(&issued.access_token);
    assert_eq!(claims["iss"], ISSUER);
    assert_eq!(claims["aud"], RESOURCE);
    assert_eq!(claims["client_id"], client_id);
    assert_eq!(claims["org"], "acme");
    assert_eq!(claims["role"], "reader");
    assert!(claims["sub"].as_str().expect("sub").starts_with("oasub_"));

    let identity = harness
        .authenticate(&issued.access_token)
        .await
        .expect("resource server accepts the token");
    assert_eq!(identity.client_id.0, claims["sub"].as_str().expect("sub"));
    assert_eq!(identity.org, OrgId::from("acme"));
    assert!(identity.has_scope("artifacts:read"));
    assert!(!identity.has_scope("artifacts:publish"));

    let userinfo = harness
        .server
        .userinfo(&issued.access_token)
        .await
        .expect("userinfo")
        .expect("live token");
    assert_eq!(userinfo, json!({ "sub": claims["sub"] }));

    // The subject is stable for the person across grants and clients.
    let (other_client, _) = harness.register("none").await;
    let code = harness
        .code_for(&other_client, "alice@acme.test", "artifacts:read", None)
        .await;
    let second = harness
        .exchange(&post_credentials(&other_client, None), &code, VERIFIER)
        .await
        .expect("public client token");
    assert_eq!(self::claims(&second.access_token)["sub"], claims["sub"]);
}

#[tokio::test]
async fn a_wrong_or_missing_verifier_fails_and_burns_the_code() {
    let harness = Harness::new();
    let (client_id, secret) = harness.register("client_secret_post").await;
    let credentials = post_credentials(&client_id, secret.as_deref());
    let code = harness
        .code_for(&client_id, "alice@acme.test", "artifacts:read", None)
        .await;
    let wrong = harness
        .exchange(
            &credentials,
            &code,
            "a-completely-different-verifier-of-enough-length-1234",
        )
        .await;
    assert!(matches!(wrong, Err(OAuthError::InvalidGrant(_))));
    let retry = harness.exchange(&credentials, &code, VERIFIER).await;
    assert!(
        matches!(retry, Err(OAuthError::InvalidGrant(_))),
        "a failed redemption consumes the code"
    );

    let code = harness
        .code_for(&client_id, "alice@acme.test", "artifacts:read", None)
        .await;
    let missing = harness
        .server
        .token(
            &credentials,
            &TokenRequest {
                grant_type: Some("authorization_code".to_owned()),
                code: Some(code),
                redirect_uri: Some(REDIRECT.to_owned()),
                ..TokenRequest::default()
            },
        )
        .await;
    assert!(matches!(missing, Err(OAuthError::InvalidGrant(_))));
}

#[tokio::test]
async fn client_authentication_is_enforced() {
    let harness = Harness::new();
    let (client_id, secret) = harness.register("client_secret_basic").await;
    let code = harness
        .code_for(&client_id, "alice@acme.test", "artifacts:read", None)
        .await;
    let wrong_secret = harness
        .exchange(
            &post_credentials(&client_id, Some("oas_wrong")),
            &code,
            VERIFIER,
        )
        .await;
    assert!(matches!(wrong_secret, Err(OAuthError::InvalidClient)));
    let no_secret = harness
        .exchange(&post_credentials(&client_id, None), &code, VERIFIER)
        .await;
    assert!(matches!(no_secret, Err(OAuthError::InvalidClient)));
    let basic = ClientCredentials {
        client_id: Some(client_id),
        secret,
        auth: PresentedAuth::Basic,
    };
    assert!(harness.exchange(&basic, &code, VERIFIER).await.is_ok());
}

#[tokio::test]
async fn another_client_can_neither_burn_nor_revoke_a_code() {
    let harness = Harness::new();
    let (client_id, secret) = harness.register("client_secret_post").await;
    let (attacker, attacker_secret) = harness.register("client_secret_post").await;
    let credentials = post_credentials(&client_id, secret.as_deref());
    let attacker = post_credentials(&attacker, attacker_secret.as_deref());
    let code = harness
        .code_for(&client_id, "alice@acme.test", "artifacts:read", None)
        .await;

    let stolen = harness.exchange(&attacker, &code, VERIFIER).await;
    assert!(matches!(stolen, Err(OAuthError::InvalidGrant(_))));
    let issued = harness
        .exchange(&credentials, &code, VERIFIER)
        .await
        .expect("the legitimate client still redeems its code");

    let late = harness.exchange(&attacker, &code, VERIFIER).await;
    assert!(matches!(late, Err(OAuthError::InvalidGrant(_))));
    assert!(
        harness.authenticate(&issued.access_token).await.is_ok(),
        "another client presenting the code does not revoke the grant"
    );
}

#[tokio::test]
async fn an_expired_code_is_rejected() {
    let harness = Harness::new();
    let (client_id, secret) = harness.register("client_secret_post").await;
    let code = harness
        .code_for(&client_id, "alice@acme.test", "artifacts:read", None)
        .await;
    harness.clock.advance_millis(121_000);
    let expired = harness
        .exchange(
            &post_credentials(&client_id, secret.as_deref()),
            &code,
            VERIFIER,
        )
        .await;
    assert!(matches!(expired, Err(OAuthError::InvalidGrant(_))));
}

#[tokio::test]
async fn a_replayed_code_revokes_the_grant_it_issued() {
    let harness = Harness::new();
    let (client_id, secret) = harness.register("client_secret_post").await;
    let credentials = post_credentials(&client_id, secret.as_deref());
    let code = harness
        .code_for(&client_id, "alice@acme.test", "artifacts:read", None)
        .await;
    let first = harness
        .exchange(&credentials, &code, VERIFIER)
        .await
        .expect("first redemption");
    assert!(harness.authenticate(&first.access_token).await.is_ok());

    let replay = harness.exchange(&credentials, &code, VERIFIER).await;
    assert!(matches!(replay, Err(OAuthError::InvalidGrant(_))));
    assert!(
        harness.authenticate(&first.access_token).await.is_err(),
        "the access token from the first redemption stops working"
    );
    let refresh = harness
        .refresh(
            &credentials,
            first.refresh_token.as_deref().expect("refresh token"),
            None,
        )
        .await;
    assert!(matches!(refresh, Err(OAuthError::InvalidGrant(_))));
}

#[tokio::test]
async fn refresh_rotates_and_reuse_revokes_the_whole_family() {
    let harness = Harness::new();
    let (client_id, secret) = harness.register("client_secret_post").await;
    let credentials = post_credentials(&client_id, secret.as_deref());
    let code = harness
        .code_for(
            &client_id,
            "alice@acme.test",
            "artifacts:read artifacts:publish",
            None,
        )
        .await;
    let first = harness
        .exchange(&credentials, &code, VERIFIER)
        .await
        .expect("token");
    let rt1 = first.refresh_token.clone().expect("rt1");

    harness.clock.advance_millis(60_000);
    let second = harness
        .refresh(&credentials, &rt1, None)
        .await
        .expect("rotation");
    let rt2 = second.refresh_token.clone().expect("rt2");
    assert_ne!(rt1, rt2, "refresh tokens rotate");
    assert_eq!(second.scope, "artifacts:publish artifacts:read");
    assert!(harness.authenticate(&second.access_token).await.is_ok());

    // A downscoped refresh narrows only the access token; a wider scope is refused without
    // spending the refresh token.
    let wider = harness
        .refresh(&credentials, &rt2, Some("artifacts:delete"))
        .await;
    assert!(matches!(wider, Err(OAuthError::InvalidScope)));
    let narrow = harness
        .refresh(&credentials, &rt2, Some("artifacts:read"))
        .await
        .expect("downscoped refresh");
    assert_eq!(narrow.scope, "artifacts:read");
    let rt3 = narrow.refresh_token.clone().expect("rt3");

    // Reusing rt1 (already spent) revokes the grant: rt3 and every access token stop working.
    let reuse = harness.refresh(&credentials, &rt1, None).await;
    assert!(matches!(reuse, Err(OAuthError::InvalidGrant(_))));
    let after = harness.refresh(&credentials, &rt3, None).await;
    assert!(matches!(after, Err(OAuthError::InvalidGrant(_))));
    assert!(harness.authenticate(&narrow.access_token).await.is_err());
    assert!(harness.authenticate(&second.access_token).await.is_err());

    // Another client cannot use this client's refresh token.
    let (other, other_secret) = harness.register("client_secret_post").await;
    let code = harness
        .code_for(&client_id, "alice@acme.test", "artifacts:read", None)
        .await;
    let fresh = harness
        .exchange(&credentials, &code, VERIFIER)
        .await
        .expect("token");
    let stolen = harness
        .refresh(
            &post_credentials(&other, other_secret.as_deref()),
            fresh.refresh_token.as_deref().expect("rt"),
            None,
        )
        .await;
    assert!(matches!(stolen, Err(OAuthError::InvalidGrant(_))));
}

#[tokio::test]
async fn revocation_by_refresh_or_access_token_ends_the_grant() {
    let harness = Harness::new();
    let (client_id, secret) = harness.register("client_secret_post").await;
    let credentials = post_credentials(&client_id, secret.as_deref());

    for revoke_with_refresh in [true, false] {
        let code = harness
            .code_for(&client_id, "alice@acme.test", "artifacts:read", None)
            .await;
        let issued = harness
            .exchange(&credentials, &code, VERIFIER)
            .await
            .expect("token");
        let refresh = issued.refresh_token.clone().expect("rt");
        let presented = if revoke_with_refresh {
            refresh.clone()
        } else {
            issued.access_token.clone()
        };
        harness
            .server
            .revoke(&credentials, Some(&presented))
            .await
            .expect("revoked");
        assert!(harness.authenticate(&issued.access_token).await.is_err());
        assert!(matches!(
            harness.refresh(&credentials, &refresh, None).await,
            Err(OAuthError::InvalidGrant(_))
        ));
    }
    // Unknown tokens succeed silently (RFC 7009 §2.2).
    assert!(
        harness
            .server
            .revoke(&credentials, Some("not-a-token"))
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn a_person_can_list_and_revoke_only_their_own_grants() {
    let harness = Harness::new();
    let (client_id, secret) = harness.register("client_secret_post").await;
    let credentials = post_credentials(&client_id, secret.as_deref());
    let code = harness
        .code_for(&client_id, "alice@acme.test", "artifacts:read", None)
        .await;
    let issued = harness
        .exchange(&credentials, &code, VERIFIER)
        .await
        .expect("token");
    let alice = Viewer {
        email: Some(EmailAddress::from("alice@acme.test")),
        org: Some(OrgId::from("acme")),
        is_admin: false,
    };
    let mallory = Viewer {
        email: Some(EmailAddress::from("mallory@acme.test")),
        org: Some(OrgId::from("acme")),
        is_admin: false,
    };
    let grants = harness
        .server
        .grants_for_viewer(&alice)
        .await
        .expect("grants");
    assert_eq!(grants.len(), 1);
    assert_eq!(grants[0].client_name, "AgentShelf");
    assert_eq!(
        grants[0].redirect_origins,
        vec!["https://client.example.test"]
    );
    assert!(
        harness
            .server
            .grants_for_viewer(&mallory)
            .await
            .expect("grants")
            .is_empty()
    );
    let grant = &grants[0];
    assert!(
        !harness
            .server
            .revoke_for_viewer(&mallory, &grant.grant_id, &grant.revoke_token)
            .await
            .expect("mallory attempt"),
        "another person's form token does not verify"
    );
    assert!(
        !harness
            .server
            .revoke_for_viewer(&alice, &grant.grant_id, "forged")
            .await
            .expect("forged attempt")
    );
    assert!(harness.authenticate(&issued.access_token).await.is_ok());
    assert!(
        harness
            .server
            .revoke_for_viewer(&alice, &grant.grant_id, &grant.revoke_token)
            .await
            .expect("revoke")
    );
    assert!(harness.authenticate(&issued.access_token).await.is_err());
}

#[tokio::test]
async fn membership_changes_take_effect_on_the_next_request() {
    let harness = Harness::new();
    let (client_id, secret) = harness.register("client_secret_post").await;
    let credentials = post_credentials(&client_id, secret.as_deref());
    let code = harness
        .code_for(&client_id, "alice@acme.test", "artifacts:read", None)
        .await;
    let issued = harness
        .exchange(&credentials, &code, VERIFIER)
        .await
        .expect("token");
    assert!(harness.authenticate(&issued.access_token).await.is_ok());
    harness.orgs.set("alice@acme.test", "globex", false);
    assert!(
        harness.authenticate(&issued.access_token).await.is_err(),
        "a person moved to another organization loses the old grant"
    );
    assert!(matches!(
        harness
            .refresh(
                &credentials,
                issued.refresh_token.as_deref().expect("rt"),
                None
            )
            .await,
        Err(OAuthError::InvalidGrant(_))
    ));
}

#[tokio::test]
async fn administrators_choose_one_registered_organization_never_admin() {
    let harness = Harness::new();
    harness.add_org("acme");
    harness.add_org("globex");
    let (client_id, secret) = harness.register("client_secret_post").await;
    let credentials = post_credentials(&client_id, secret.as_deref());

    let viewer = Viewer {
        email: Some(EmailAddress::from("root@ops.test")),
        org: Some(OrgId::from("admin")),
        is_admin: true,
    };
    let query = AuthorizeQuery {
        response_type: Some("code".to_owned()),
        client_id: Some(client_id.clone()),
        redirect_uri: Some(REDIRECT.to_owned()),
        code_challenge: Some(challenge(VERIFIER)),
        code_challenge_method: Some("S256".to_owned()),
        ..AuthorizeQuery::default()
    };
    for forbidden in [Some("admin"), Some("unknown"), None] {
        let AuthorizeOutcome::Consent(view) = harness
            .server
            .begin_authorization(&query, &viewer)
            .await
            .expect("begin")
        else {
            panic!("consent");
        };
        let outcome = harness
            .server
            .decide(
                &ConsentDecision {
                    ticket: view.ticket,
                    decision: "approve".to_owned(),
                    org: forbidden.map(str::to_owned),
                },
                &viewer,
            )
            .await
            .expect("decide");
        assert!(
            matches!(outcome, AuthorizeOutcome::ErrorPage(_)),
            "{forbidden:?} must be refused"
        );
    }

    let code = harness
        .code_for(
            &client_id,
            "root@ops.test",
            "artifacts:read",
            Some("globex"),
        )
        .await;
    let issued = harness
        .exchange(&credentials, &code, VERIFIER)
        .await
        .expect("token");
    let identity = harness
        .authenticate(&issued.access_token)
        .await
        .expect("accepted");
    assert_eq!(identity.org, OrgId::from("globex"));
    assert!(!identity.is_admin());

    // Losing administrator status ends admin-chosen grants.
    harness.orgs.set("root@ops.test", "ops.test", false);
    assert!(harness.authenticate(&issued.access_token).await.is_err());
}

#[tokio::test]
async fn authorization_errors_redirect_only_to_verified_redirect_uris() {
    let harness = Harness::new();
    let (client_id, _) = harness.register("client_secret_post").await;
    let viewer = Viewer {
        email: Some(EmailAddress::from("alice@acme.test")),
        org: Some(OrgId::from("acme")),
        is_admin: false,
    };
    let base = AuthorizeQuery {
        response_type: Some("code".to_owned()),
        client_id: Some(client_id.clone()),
        redirect_uri: Some(REDIRECT.to_owned()),
        state: Some("s1".to_owned()),
        code_challenge: Some(challenge(VERIFIER)),
        code_challenge_method: Some("S256".to_owned()),
        resource: Some(RESOURCE.to_owned()),
        ..AuthorizeQuery::default()
    };
    let outcome = |query: AuthorizeQuery| {
        let server = harness.server.clone();
        let viewer = viewer.clone();
        async move {
            server
                .begin_authorization(&query, &viewer)
                .await
                .expect("outcome")
        }
    };

    // Unverifiable client or redirect URI: an error page, never a redirect.
    for query in [
        AuthorizeQuery {
            redirect_uri: Some("https://evil.example.test/callback".to_owned()),
            ..base.clone()
        },
        AuthorizeQuery {
            redirect_uri: Some(format!("{REDIRECT}/")),
            ..base.clone()
        },
        AuthorizeQuery {
            client_id: Some("oacl_unknown".to_owned()),
            ..base.clone()
        },
    ] {
        assert!(matches!(
            outcome(query).await,
            AuthorizeOutcome::ErrorPage(_)
        ));
    }

    // Verified redirect URI: errors go back with state and iss.
    for (query, expected) in [
        (
            AuthorizeQuery {
                resource: Some("https://evil.example.test/mcp".to_owned()),
                ..base.clone()
            },
            "invalid_target",
        ),
        (
            AuthorizeQuery {
                code_challenge_method: Some("plain".to_owned()),
                ..base.clone()
            },
            "invalid_request",
        ),
        (
            AuthorizeQuery {
                code_challenge: None,
                ..base.clone()
            },
            "invalid_request",
        ),
        (
            AuthorizeQuery {
                response_type: Some("token".to_owned()),
                ..base.clone()
            },
            "unsupported_response_type",
        ),
        (
            AuthorizeQuery {
                scope: Some("audit:global".to_owned()),
                ..base.clone()
            },
            "invalid_scope",
        ),
    ] {
        let AuthorizeOutcome::Redirect(location) = outcome(query).await else {
            panic!("expected an error redirect for {expected}");
        };
        let url = url::Url::parse(&location).expect("url");
        let params: BTreeMap<_, _> = url.query_pairs().into_owned().collect();
        assert!(location.starts_with(REDIRECT));
        assert_eq!(params["error"], expected);
        assert_eq!(params["state"], "s1");
        assert_eq!(params["iss"], ISSUER);
    }
}

#[tokio::test]
async fn token_endpoint_binds_redirect_uri_and_resource() {
    let harness = Harness::new();
    let (client_id, secret) = harness.register("client_secret_post").await;
    let credentials = post_credentials(&client_id, secret.as_deref());

    let code = harness
        .code_for(&client_id, "alice@acme.test", "artifacts:read", None)
        .await;
    let mismatch = harness
        .server
        .token(
            &credentials,
            &TokenRequest {
                grant_type: Some("authorization_code".to_owned()),
                code: Some(code),
                redirect_uri: Some("https://client.example.test/other".to_owned()),
                code_verifier: Some(VERIFIER.to_owned()),
                ..TokenRequest::default()
            },
        )
        .await;
    assert!(matches!(mismatch, Err(OAuthError::InvalidGrant(_))));

    let code = harness
        .code_for(&client_id, "alice@acme.test", "artifacts:read", None)
        .await;
    let wrong_resource = harness
        .server
        .token(
            &credentials,
            &TokenRequest {
                grant_type: Some("authorization_code".to_owned()),
                code: Some(code),
                redirect_uri: Some(REDIRECT.to_owned()),
                code_verifier: Some(VERIFIER.to_owned()),
                resource: Some("https://other.example.test/mcp".to_owned()),
                ..TokenRequest::default()
            },
        )
        .await;
    assert!(matches!(wrong_resource, Err(OAuthError::InvalidTarget)));

    let unsupported = harness
        .server
        .token(
            &credentials,
            &TokenRequest {
                grant_type: Some("password".to_owned()),
                ..TokenRequest::default()
            },
        )
        .await;
    assert!(matches!(unsupported, Err(OAuthError::UnsupportedGrantType)));
}

#[tokio::test]
async fn the_verifier_rejects_a_wrong_audience_and_foreign_or_unbound_tokens() {
    let harness = Harness::new();
    let keys = SigningKeys::from_config(
        &AppConfig::from_source(
            &MapEnv::empty()
                .with("PUBLIC_BASE_URL", ISSUER)
                .with("MCP_OAUTH_AS_SIGNING_KEY", SIGNING_KEY),
        )
        .expect("config")
        .oauth_server,
    )
    .expect("keys");
    let now = 1_900_000_000_i64;
    let base = json!({
        "iss": ISSUER, "aud": RESOURCE, "sub": "oasub_x", "client_id": "oacl_x",
        "org": "acme", "scope": "artifacts:read", "gid": "oag_missing",
        "iat": now, "exp": now + 300,
    });
    let with = |patch: Value| {
        let mut claims = base.clone();
        for (key, value) in patch.as_object().expect("patch") {
            claims[key] = value.clone();
        }
        keys.sign_access_token(&claims).expect("signed")
    };
    let mut headers = HeaderMap::new();
    let mut verify = |token: String| {
        headers.insert(
            header::AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {token}")).expect("header"),
        );
        let headers = headers.clone();
        let authenticator = harness.authenticator.clone();
        async move { authenticator.authenticate(&headers).await }
    };
    for token in [
        with(json!({ "aud": "https://other.example.test/mcp" })),
        with(json!({ "aud": ISSUER })),
        with(json!({ "org": "admin" })),
        with(json!({ "aud": [RESOURCE, "https://other.example.test/mcp"] })),
        with(json!({})),
    ] {
        assert!(
            matches!(verify(token).await, Err(AppError::Unauthorized(_))),
            "wrong audience, admin org or an unknown grant is refused"
        );
    }

    // The rejection reason is the audience, not the grant lookup.
    let token = with(json!({ "aud": "https://other.example.test/mcp" }));
    let rejection = harness
        .authenticator
        .verify(&artifact_mcp::security::oauth::OAuthAccessToken::new(token))
        .await;
    assert_eq!(rejection, Err(OAuthTokenRejection::WrongAudience));
}

fn member(email: &str, org: &str) -> Viewer {
    Viewer {
        email: Some(EmailAddress::from(email)),
        org: Some(OrgId::from(org)),
        is_admin: false,
    }
}

fn request_for(client_id: &str) -> AuthorizeQuery {
    AuthorizeQuery {
        response_type: Some("code".to_owned()),
        client_id: Some(client_id.to_owned()),
        redirect_uri: Some(REDIRECT.to_owned()),
        state: Some("st".to_owned()),
        code_challenge: Some(challenge(VERIFIER)),
        code_challenge_method: Some("S256".to_owned()),
        resource: Some(RESOURCE.to_owned()),
        ..AuthorizeQuery::default()
    }
}

#[tokio::test]
async fn consent_grants_only_the_organization_the_page_showed() {
    let harness = Harness::new();
    let (client_id, _) = harness.register("client_secret_post").await;
    let AuthorizeOutcome::Consent(view) = harness
        .server
        .begin_authorization(&request_for(&client_id), &member("alice@acme.test", "acme"))
        .await
        .expect("begin")
    else {
        panic!("consent");
    };
    // Alice moves to another organization before pressing Allow.
    let outcome = harness
        .server
        .decide(
            &ConsentDecision {
                ticket: view.ticket,
                decision: "approve".to_owned(),
                org: None,
            },
            &member("alice@acme.test", "globex"),
        )
        .await
        .expect("decide");
    assert!(matches!(outcome, AuthorizeOutcome::ErrorPage(_)));
}

#[tokio::test]
async fn the_admin_organization_is_never_granted_to_a_member() {
    let harness = Harness::new();
    let (client_id, _) = harness.register("client_secret_post").await;
    for org in ["admin", ""] {
        let outcome = harness
            .server
            .begin_authorization(&request_for(&client_id), &member("odd@example.test", org))
            .await
            .expect("begin");
        assert!(matches!(outcome, AuthorizeOutcome::ErrorPage(_)), "{org:?}");
    }
}

#[tokio::test]
async fn redirect_uri_is_required_on_both_legs() {
    let harness = Harness::new();
    let (client_id, secret) = harness.register("client_secret_post").await;
    let without = AuthorizeQuery {
        redirect_uri: None,
        ..request_for(&client_id)
    };
    assert!(matches!(
        harness
            .server
            .begin_authorization(&without, &member("alice@acme.test", "acme"))
            .await
            .expect("begin"),
        AuthorizeOutcome::ErrorPage(_)
    ));
    let code = harness
        .code_for(&client_id, "alice@acme.test", "artifacts:read", None)
        .await;
    let omitted = harness
        .server
        .token(
            &post_credentials(&client_id, secret.as_deref()),
            &TokenRequest {
                grant_type: Some("authorization_code".to_owned()),
                code: Some(code),
                code_verifier: Some(VERIFIER.to_owned()),
                ..TokenRequest::default()
            },
        )
        .await;
    assert!(matches!(omitted, Err(OAuthError::InvalidGrant(_))));
}

#[tokio::test]
async fn a_scope_error_never_hides_refresh_token_reuse() {
    let harness = Harness::new();
    let (client_id, secret) = harness.register("client_secret_post").await;
    let credentials = post_credentials(&client_id, secret.as_deref());
    let code = harness
        .code_for(&client_id, "alice@acme.test", "artifacts:read", None)
        .await;
    let first = harness
        .exchange(&credentials, &code, VERIFIER)
        .await
        .expect("token");
    let rt1 = first.refresh_token.clone().expect("rt1");
    let second = harness
        .refresh(&credentials, &rt1, None)
        .await
        .expect("rotation");
    let reuse_with_wide_scope = harness
        .refresh(&credentials, &rt1, Some("artifacts:delete"))
        .await;
    assert!(matches!(
        reuse_with_wide_scope,
        Err(OAuthError::InvalidGrant(_))
    ));
    assert!(
        harness.authenticate(&second.access_token).await.is_err(),
        "reuse revoked the family even though the scope was also invalid"
    );
}

#[tokio::test]
async fn credentials_never_appear_in_debug_output() {
    let harness = Harness::new();
    let (client_id, _) = harness.register("client_secret_post").await;
    let viewer = member("alice@acme.test", "acme");
    let AuthorizeOutcome::Consent(view) = harness
        .server
        .begin_authorization(&request_for(&client_id), &viewer)
        .await
        .expect("begin")
    else {
        panic!("consent");
    };
    let ticket = view.ticket.clone();
    assert!(!format!("{view:?}").contains(&ticket));
    let decision = ConsentDecision {
        ticket: ticket.clone(),
        decision: "approve".to_owned(),
        org: None,
    };
    assert!(!format!("{decision:?}").contains(&ticket));
    let outcome = harness
        .server
        .decide(&decision, &viewer)
        .await
        .expect("decide");
    let AuthorizeOutcome::Redirect(location) = &outcome else {
        panic!("redirect");
    };
    let code = url::Url::parse(location)
        .expect("url")
        .query_pairs()
        .find(|(key, _)| key == "code")
        .map(|(_, value)| value.into_owned())
        .expect("code");
    assert!(!format!("{outcome:?}").contains(&code));
    let grants = harness
        .server
        .grants_for_viewer(&viewer)
        .await
        .expect("grants");
    for grant in grants {
        assert!(!format!("{grant:?}").contains(&grant.revoke_token));
    }
}

fn admin() -> Viewer {
    Viewer {
        email: Some(EmailAddress::from("root@ops.test")),
        org: Some(OrgId::from("admin")),
        is_admin: true,
    }
}

async fn all_organizations_choice(
    harness: &Harness,
    client_id: &str,
    scope: &str,
) -> Option<Vec<&'static str>> {
    let query = AuthorizeQuery {
        scope: Some(scope.to_owned()),
        ..request_for(client_id)
    };
    let AuthorizeOutcome::Consent(view) = harness
        .server
        .begin_authorization(&query, &admin())
        .await
        .expect("begin")
    else {
        panic!("consent");
    };
    let OrgChoice::Choose {
        all_organizations, ..
    } = view.org
    else {
        panic!("an administrator chooses");
    };
    all_organizations
}

#[tokio::test]
async fn all_organizations_grants_are_off_unless_enabled() {
    let harness = Harness::new();
    harness.add_org("acme");
    let (client_id, _) = harness.register("client_secret_post").await;
    assert_eq!(
        all_organizations_choice(&harness, &client_id, "artifacts:read").await,
        None,
        "the consent page offers no all-organizations choice"
    );
    let AuthorizeOutcome::Consent(view) = harness
        .server
        .begin_authorization(&request_for(&client_id), &admin())
        .await
        .expect("begin")
    else {
        panic!("consent");
    };
    let outcome = harness
        .server
        .decide(
            &ConsentDecision {
                ticket: view.ticket,
                decision: "approve".to_owned(),
                org: Some("*".to_owned()),
            },
            &admin(),
        )
        .await
        .expect("decide");
    assert!(matches!(outcome, AuthorizeOutcome::ErrorPage(_)));
}

#[tokio::test]
async fn an_all_organizations_grant_is_capped_and_ends_with_admin_status_or_the_switch() {
    let mut harness = Harness::with_admin_grants(true);
    harness.add_org("acme");
    let (client_id, secret) = harness.register("client_secret_post").await;
    let credentials = post_credentials(&client_id, secret.as_deref());
    assert_eq!(
        all_organizations_choice(&harness, &client_id, "artifacts:read artifacts:publish").await,
        Some(vec!["artifacts:read"])
    );
    assert_eq!(
        all_organizations_choice(&harness, &client_id, "artifacts:publish").await,
        None,
        "nothing requested is inside the cap"
    );

    let code = harness
        .code_for(
            &client_id,
            "root@ops.test",
            "artifacts:read artifacts:publish",
            Some("*"),
        )
        .await;
    let issued = harness
        .exchange(&credentials, &code, VERIFIER)
        .await
        .expect("token");
    assert_eq!(issued.scope, "artifacts:read");
    let token_claims = claims(&issued.access_token);
    assert_eq!(token_claims["org"], "admin");
    assert_eq!(token_claims["role"], "reader");
    let identity = harness
        .authenticate(&issued.access_token)
        .await
        .expect("accepted");
    assert!(identity.is_admin());
    assert!(identity.has_scope("artifacts:read"));
    assert!(!identity.has_scope("artifacts:publish"));
    assert!(!identity.has_scope("artifacts:delete"));

    // Turning the switch off ends existing all-organizations grants at the next request.
    harness.reconfigure(false);
    assert!(harness.authenticate(&issued.access_token).await.is_err());
    assert!(matches!(
        harness
            .refresh(
                &credentials,
                issued.refresh_token.as_deref().expect("rt"),
                None
            )
            .await,
        Err(OAuthError::InvalidGrant(_))
    ));

    // With the switch back on, losing administrator status ends a fresh grant too.
    harness.reconfigure(true);
    let code = harness
        .code_for(&client_id, "root@ops.test", "artifacts:read", Some("*"))
        .await;
    let issued = harness
        .exchange(&credentials, &code, VERIFIER)
        .await
        .expect("token");
    assert!(harness.authenticate(&issued.access_token).await.is_ok());
    harness.orgs.set("root@ops.test", "ops.test", false);
    assert!(harness.authenticate(&issued.access_token).await.is_err());
}

#[tokio::test]
async fn a_member_cannot_choose_all_organizations() {
    let harness = Harness::with_admin_grants(true);
    let (client_id, secret) = harness.register("client_secret_post").await;
    let code = harness
        .code_for(&client_id, "alice@acme.test", "artifacts:read", Some("*"))
        .await;
    let issued = harness
        .exchange(
            &post_credentials(&client_id, secret.as_deref()),
            &code,
            VERIFIER,
        )
        .await
        .expect("token");
    assert_eq!(claims(&issued.access_token)["org"], "acme");
}

#[tokio::test]
async fn a_cap_change_while_the_consent_page_is_open_needs_fresh_consent() {
    let mut harness = Harness::with_admin_grants(true);
    harness.add_org("acme");
    let (client_id, _) = harness.register("client_secret_post").await;
    let query = AuthorizeQuery {
        scope: Some("artifacts:read artifacts:publish".to_owned()),
        ..request_for(&client_id)
    };
    let AuthorizeOutcome::Consent(view) = harness
        .server
        .begin_authorization(&query, &admin())
        .await
        .expect("begin")
    else {
        panic!("consent");
    };
    // The page offered read only; the operator widens the cap before the person submits.
    harness.reconfigure_with(true, "artifacts:read,artifacts:publish");
    let outcome = harness
        .server
        .decide(
            &ConsentDecision {
                ticket: view.ticket,
                decision: "approve".to_owned(),
                org: Some("*".to_owned()),
            },
            &admin(),
        )
        .await
        .expect("decide");
    assert!(matches!(outcome, AuthorizeOutcome::ErrorPage(_)));
}

#[tokio::test]
async fn policy_changes_revoke_all_organizations_grants_for_good() {
    let mut harness = Harness::with_admin_grants(true);
    harness.add_org("acme");
    let (client_id, secret) = harness.register("client_secret_post").await;
    let credentials = post_credentials(&client_id, secret.as_deref());

    // Switch off, reconcile at startup, switch back on: the grant stays revoked.
    let code = harness
        .code_for(&client_id, "root@ops.test", "artifacts:read", Some("*"))
        .await;
    let first = harness
        .exchange(&credentials, &code, VERIFIER)
        .await
        .expect("token");
    harness.reconfigure(false);
    assert_eq!(
        harness
            .server
            .reconcile_admin_grants()
            .await
            .expect("reconcile"),
        1
    );
    harness.reconfigure(true);
    assert!(harness.authenticate(&first.access_token).await.is_err());
    assert!(matches!(
        harness
            .refresh(
                &credentials,
                first.refresh_token.as_deref().expect("rt"),
                None
            )
            .await,
        Err(OAuthError::InvalidGrant(_))
    ));

    // Demotion then re-promotion: the first rejected request revokes the grant.
    let code = harness
        .code_for(&client_id, "root@ops.test", "artifacts:read", Some("*"))
        .await;
    let second = harness
        .exchange(&credentials, &code, VERIFIER)
        .await
        .expect("token");
    harness.orgs.set("root@ops.test", "ops.test", false);
    assert!(harness.authenticate(&second.access_token).await.is_err());
    harness.orgs.set("root@ops.test", "admin", true);
    assert!(
        harness.authenticate(&second.access_token).await.is_err(),
        "re-promotion does not revive a revoked grant"
    );
}

#[tokio::test]
async fn exchange_and_refresh_after_a_policy_change_write_nothing() {
    let mut harness = Harness::with_admin_grants(true);
    harness.add_org("acme");
    let (client_id, secret) = harness.register("client_secret_post").await;
    let credentials = post_credentials(&client_id, secret.as_deref());

    // A code approved before the switch is turned off cannot be exchanged.
    let code = harness
        .code_for(&client_id, "root@ops.test", "artifacts:read", Some("*"))
        .await;
    harness.reconfigure(false);
    assert!(matches!(
        harness.exchange(&credentials, &code, VERIFIER).await,
        Err(OAuthError::InvalidGrant(_))
    ));
    assert!(
        harness
            .server
            .grants_for_viewer(&admin())
            .await
            .expect("grants")
            .is_empty(),
        "no grant was written"
    );

    // A refused refresh leaves the refresh token unspent, so turning the policy back on does
    // not matter: the grant was revoked, not rotated.
    harness.reconfigure(true);
    let code = harness
        .code_for(&client_id, "root@ops.test", "artifacts:read", Some("*"))
        .await;
    let issued = harness
        .exchange(&credentials, &code, VERIFIER)
        .await
        .expect("token");
    let grants = harness
        .server
        .grants_for_viewer(&admin())
        .await
        .expect("grants");
    assert_eq!(grants.len(), 1);
    assert_eq!(grants[0].last_used_at, None);
    harness.reconfigure(false);
    assert!(matches!(
        harness
            .refresh(
                &credentials,
                issued.refresh_token.as_deref().expect("rt"),
                None
            )
            .await,
        Err(OAuthError::InvalidGrant(_))
    ));
    harness.reconfigure(true);
    assert!(
        harness
            .server
            .grants_for_viewer(&admin())
            .await
            .expect("grants")
            .is_empty(),
        "the refused refresh revoked the grant instead of rotating it"
    );
}
