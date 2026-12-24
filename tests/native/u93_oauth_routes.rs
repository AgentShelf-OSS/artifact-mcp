//! ADR-0027 built-in authorization server over HTTP, on the production router: discovery, DCR,
//! consent, token exchange, MCP calls with issued tokens, scope challenges, cross-organization
//! concealment, revocation, the grants page and the mutation gate.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use artifact_mcp::config::{AppConfig, MapEnv};
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{HeaderMap, Request, StatusCode, header},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use tower::ServiceExt;

use super::{
    u20_runtime::runtime,
    u93_oauth_server::{SIGNING_KEY, VERIFIER, challenge},
};

const BASE: &str = "http://localhost:3480";
const RESOURCE: &str = "http://localhost:3480/mcp";
const REDIRECT: &str = "http://127.0.0.1:47123/callback";
const MODERN: &str = "2026-07-28";
static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let sequence = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "artifact-mcp-u93-routes-{}-{sequence}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).expect("temp dir");
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Observer;

impl runtime::StartupObserver for Observer {
    fn stage(&self, _stage: runtime::StartupStage) {}
}

fn config(data_dir: &Path, with_server: bool) -> AppConfig {
    config_with(data_dir, with_server, false)
}

fn config_with(data_dir: &Path, with_server: bool, admin_grants: bool) -> AppConfig {
    let mut env = MapEnv::empty()
        .with("PUBLIC_BASE_URL", BASE)
        .with("TRUST_ACCESS_HEADERS", "1")
        .with("LISTEN_HOST", "127.0.0.1")
        .with("DATA_DIR", data_dir.to_str().expect("utf-8"))
        .with(
            "AUDIT_LEDGER_HMAC_KEY",
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
        )
        .with(
            "ARTIFACT_API_KEYS",
            "publisher:acme:owner-secret,foreign:other:foreign-secret",
        )
        .with("ORG_EMAIL_DOMAINS", "acme.test:acme,other.test:other")
        .with("ADMIN_EMAILS", "root@ops.test")
        .with("INGRESS_READ_TIMEOUT_MS", "300");
    if with_server {
        env = env
            .with("MCP_OAUTH_AS_SIGNING_KEY", SIGNING_KEY)
            .with("MCP_OAUTH_ALLOW_LOOPBACK_HTTP", "1")
            .with(
                "MCP_OAUTH_AS_ALLOW_ADMIN_GRANTS",
                if admin_grants { "1" } else { "0" },
            );
    }
    AppConfig::from_source(&env).expect("test configuration")
}

struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    body: Vec<u8>,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).expect("JSON body")
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    fn location(&self) -> url::Url {
        url::Url::parse(
            self.headers
                .get(header::LOCATION)
                .expect("Location header")
                .to_str()
                .expect("ASCII Location"),
        )
        .expect("absolute Location")
    }
}

async fn send(router: &Router, request: Request<Body>) -> Reply {
    let response = router.clone().oneshot(request).await.expect("response");
    let status = response.status();
    let headers = response.headers().clone();
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body")
        .to_vec();
    Reply {
        status,
        headers,
        body,
    }
}

fn no_store(headers: &HeaderMap) -> bool {
    headers
        .get(header::CACHE_CONTROL)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.split(',').any(|part| part.trim() == "no-store"))
}

fn form(pairs: &[(&str, &str)]) -> String {
    url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(pairs)
        .finish()
}

fn query(pairs: &[(&str, &str)]) -> String {
    form(pairs)
}

async fn register(router: &Router, method: &str) -> Value {
    let reply = send(
        router,
        Request::post("/oauth/register")
            .header("content-type", "application/json")
            .body(Body::from(
                json!({
                    "client_name": "AgentShelf",
                    "redirect_uris": [REDIRECT],
                    "grant_types": ["authorization_code", "refresh_token"],
                    "response_types": ["code"],
                    "token_endpoint_auth_method": method,
                })
                .to_string(),
            ))
            .expect("register request"),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.text());
    assert!(no_store(&reply.headers));
    reply.json()
}

fn ticket(html: &str) -> String {
    let marker = "name=\"ticket\" value=\"";
    let start = html.find(marker).expect("consent ticket") + marker.len();
    let end = html[start..].find('"').expect("ticket end") + start;
    html[start..end].to_owned()
}

async fn consent(router: &Router, client_id: &str, email: &str, scope: &str) -> Reply {
    let challenge = challenge(VERIFIER);
    send(
        router,
        Request::get(format!(
            "/oauth/authorize?{}",
            query(&[
                ("response_type", "code"),
                ("client_id", client_id),
                ("redirect_uri", REDIRECT),
                ("scope", scope),
                ("state", "xyz"),
                ("code_challenge", &challenge),
                ("code_challenge_method", "S256"),
                ("resource", RESOURCE),
                ("nonce", "ignored-by-a-non-OIDC-server"),
            ])
        ))
        .header("cf-access-authenticated-user-email", email)
        .body(Body::empty())
        .expect("authorize request"),
    )
    .await
}

async fn decide(router: &Router, email: &str, pairs: &[(&str, &str)], same_origin: bool) -> Reply {
    let mut request = Request::post("/oauth/authorize")
        .header("cf-access-authenticated-user-email", email)
        .header("content-type", "application/x-www-form-urlencoded");
    if same_origin {
        request = request.header("sec-fetch-site", "same-origin");
    }
    send(
        router,
        request
            .body(Body::from(form(pairs)))
            .expect("decision request"),
    )
    .await
}

/// Consent as `email` and return the authorization code.
async fn authorize(
    router: &Router,
    client_id: &str,
    email: &str,
    scope: &str,
    org: Option<&str>,
) -> String {
    let page = consent(router, client_id, email, scope).await;
    assert_eq!(page.status, StatusCode::OK, "{}", page.text());
    let csp = page
        .headers
        .get(header::CONTENT_SECURITY_POLICY)
        .expect("CSP")
        .to_str()
        .expect("CSP text");
    assert!(csp.contains("frame-ancestors 'none'"));
    assert!(csp.contains("form-action 'self' http://127.0.0.1:47123"));
    let ticket = ticket(&page.text());
    let mut pairs = vec![("ticket", ticket.as_str()), ("decision", "approve")];
    if let Some(org) = org {
        pairs.push(("org", org));
    }
    let reply = decide(router, email, &pairs, true).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.text());
    let location = reply.location();
    assert!(location.as_str().starts_with(REDIRECT));
    let params: BTreeMap<_, _> = location.query_pairs().into_owned().collect();
    assert_eq!(params["state"], "xyz");
    assert_eq!(params["iss"], BASE);
    params["code"].clone()
}

async fn token(router: &Router, pairs: &[(&str, &str)], basic: Option<(&str, &str)>) -> Reply {
    let mut request = Request::post("/oauth/token")
        .header("content-type", "application/x-www-form-urlencoded")
        .header("accept", "application/json");
    if let Some((id, secret)) = basic {
        request = request.header(
            header::AUTHORIZATION,
            format!("Basic {}", STANDARD.encode(format!("{id}:{secret}"))),
        );
    }
    send(
        router,
        request
            .body(Body::from(form(pairs)))
            .expect("token request"),
    )
    .await
}

async fn exchange_post(router: &Router, client: &Value, code: &str) -> Value {
    let reply = token(
        router,
        &[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", REDIRECT),
            ("code_verifier", VERIFIER),
            ("resource", RESOURCE),
            ("client_id", client["client_id"].as_str().expect("id")),
            (
                "client_secret",
                client["client_secret"].as_str().expect("secret"),
            ),
        ],
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    assert!(no_store(&reply.headers));
    reply.json()
}

async fn mcp(router: &Router, bearer: &str, tool: &str, arguments: Value) -> Reply {
    send(
        router,
        Request::post("/mcp")
            .header("authorization", format!("Bearer {bearer}"))
            .header("content-type", "application/json")
            .header("mcp-protocol-version", MODERN)
            .header("mcp-method", "tools/call")
            .header("mcp-name", tool)
            .body(Body::from(
                json!({
                    "jsonrpc": "2.0",
                    "id": tool,
                    "method": "tools/call",
                    "params": {
                        "name": tool,
                        "arguments": arguments,
                        "_meta": {
                            "io.modelcontextprotocol/protocolVersion": MODERN,
                            "io.modelcontextprotocol/clientInfo": {"name": "u93", "version": "1.0.0"},
                            "io.modelcontextprotocol/clientCapabilities": {}
                        }
                    }
                })
                .to_string(),
            ))
            .expect("MCP request"),
    )
    .await
}

async fn publish(router: &Router, key: &str, title: &str) -> String {
    let reply = mcp(
        router,
        key,
        "publish_artifact",
        json!({ "html": format!("<h1>{title}</h1>"), "title": title }),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    reply.json()["result"]["structuredContent"]["id"]
        .as_str()
        .expect("artifact id")
        .to_owned()
}

fn listed_titles(reply: &Reply) -> Vec<String> {
    let value = reply.json();
    value["result"]["structuredContent"]["artifacts"]
        .as_array()
        .unwrap_or_else(|| panic!("artifacts in {value}"))
        .iter()
        .map(|artifact| artifact["title"].as_str().expect("title").to_owned())
        .collect()
}

#[tokio::test]
async fn the_authorization_server_is_absent_unless_configured() {
    let temp = TempDir::new();
    runtime::run_with_bind(
        config(&temp.0, false),
        Arc::new(Observer),
        |_, _, router| async move {
            for path in [
                "/.well-known/oauth-authorization-server",
                "/oauth/jwks",
                "/oauth/userinfo",
            ] {
                let reply = send(
                    &router,
                    Request::get(path).body(Body::empty()).expect("req"),
                )
                .await;
                assert_eq!(reply.status, StatusCode::NOT_FOUND, "{path}");
            }
            let reply = send(
                &router,
                Request::post("/oauth/register")
                    .header("content-type", "application/json")
                    .body(Body::from("{}"))
                    .expect("req"),
            )
            .await;
            assert_eq!(reply.status, StatusCode::NOT_FOUND);
            Ok(())
        },
    )
    .await
    .expect("runtime");
}

#[tokio::test]
async fn an_oauth_client_completes_the_flow_and_lists_its_organization_artifacts() {
    let temp = TempDir::new();
    runtime::run_with_bind(
        config(&temp.0, true),
        Arc::new(Observer),
        |_, _, router| async move {
            publish(&router, "owner-secret", "Acme roadmap").await;
            let foreign_id = publish(&router, "foreign-secret", "Other secret plan").await;

            // Discovery: RFC 8414 metadata and RFC 9728 metadata agree on the issuer.
            let metadata = send(
                &router,
                Request::get("/.well-known/oauth-authorization-server")
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .json();
            assert_eq!(metadata["issuer"], BASE);
            assert_eq!(
                metadata["authorization_endpoint"],
                format!("{BASE}/oauth/authorize")
            );
            assert_eq!(metadata["token_endpoint"], format!("{BASE}/oauth/token"));
            assert_eq!(
                metadata["registration_endpoint"],
                format!("{BASE}/oauth/register")
            );
            assert_eq!(
                metadata["revocation_endpoint"],
                format!("{BASE}/oauth/revoke")
            );
            assert_eq!(
                metadata["userinfo_endpoint"],
                format!("{BASE}/oauth/userinfo")
            );
            assert_eq!(
                metadata["code_challenge_methods_supported"],
                json!(["S256"])
            );
            assert_eq!(
                metadata["grant_types_supported"],
                json!(["authorization_code", "refresh_token"])
            );
            let resource = send(
                &router,
                Request::get("/.well-known/oauth-protected-resource/mcp")
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .json();
            assert_eq!(resource["resource"], RESOURCE);
            assert_eq!(resource["authorization_servers"], json!([BASE]));
            let jwks = send(
                &router,
                Request::get("/oauth/jwks")
                    .body(Body::empty())
                    .expect("req"),
            )
            .await
            .json();
            assert_eq!(jwks["keys"][0]["alg"], "ES256");
            assert!(jwks["keys"][0].get("d").is_none());

            // DCR, consent, token exchange.
            let client = register(&router, "client_secret_post").await;
            let client_id = client["client_id"].as_str().expect("id");
            let code = authorize(
                &router,
                client_id,
                "alice@acme.test",
                "artifacts:read",
                None,
            )
            .await;
            let issued = exchange_post(&router, &client, &code).await;
            let access = issued["access_token"].as_str().expect("access token");
            assert_eq!(issued["token_type"], "Bearer");
            assert_eq!(issued["scope"], "artifacts:read");

            // The issued token lists only the caller's organization.
            let listed = mcp(&router, access, "list_artifacts", json!({})).await;
            assert_eq!(listed.status, StatusCode::OK, "{}", listed.text());
            assert_eq!(listed_titles(&listed), vec!["Acme roadmap".to_owned()]);
            // The token is pinned to its organization: naming another one is refused.
            let pinned = mcp(&router, access, "list_artifacts", json!({ "org": "other" })).await;
            assert!(!pinned.text().contains("Other secret plan"));
            assert_eq!(
                pinned.json()["error"]["message"],
                "Invalid arguments: org is not allowed"
            );

            // Cross-organization reads stay concealed: identical to a missing artifact.
            let foreign = mcp(
                &router,
                access,
                "read_artifact",
                json!({ "id": foreign_id }),
            )
            .await;
            assert!(!foreign.text().contains("Other secret plan"));
            let foreign = foreign.json();
            assert_eq!(foreign["result"]["isError"], json!(true));
            assert_eq!(
                foreign["result"]["content"][0]["text"],
                format!("Unknown artifact: {foreign_id}")
            );
            let missing = mcp(
                &router,
                access,
                "read_artifact",
                json!({ "id": "zzzzzzzzzzzz" }),
            )
            .await
            .json();
            assert_eq!(
                missing["result"]["content"][0]["text"],
                "Unknown artifact: zzzzzzzzzzzz"
            );

            // A read-only token gets 403 with the scope challenge for a publish.
            let denied = mcp(
                &router,
                access,
                "publish_artifact",
                json!({ "html": "<p>x</p>", "title": "Denied" }),
            )
            .await;
            assert_eq!(denied.status, StatusCode::FORBIDDEN);
            let challenge = denied
                .headers
                .get(header::WWW_AUTHENTICATE)
                .expect("challenge")
                .to_str()
                .expect("ASCII challenge");
            assert!(
                challenge.contains("error=\"insufficient_scope\""),
                "{challenge}"
            );
            assert!(
                challenge.contains("scope=\"artifacts:publish\""),
                "{challenge}"
            );
            assert!(challenge.contains("resource_metadata=\""), "{challenge}");

            // Listing raw share tokens needs the share-management scope, not read access.
            let shares = mcp(&router, access, "list_shares", json!({ "id": foreign_id })).await;
            assert_eq!(shares.status, StatusCode::FORBIDDEN);
            assert!(
                shares
                    .headers
                    .get(header::WWW_AUTHENTICATE)
                    .and_then(|value| value.to_str().ok())
                    .is_some_and(|value| value.contains("scope=\"artifacts:visibility\""))
            );

            // userinfo returns the stable subject.
            let userinfo = send(
                &router,
                Request::get("/oauth/userinfo")
                    .header("authorization", format!("Bearer {access}"))
                    .body(Body::empty())
                    .expect("req"),
            )
            .await;
            assert_eq!(userinfo.status, StatusCode::OK);
            assert!(
                userinfo.json()["sub"]
                    .as_str()
                    .expect("sub")
                    .starts_with("oasub_")
            );

            // Refresh with client_secret_basic rotates the refresh token.
            let refreshed = token(
                &router,
                &[
                    ("grant_type", "refresh_token"),
                    (
                        "refresh_token",
                        issued["refresh_token"].as_str().expect("rt"),
                    ),
                    ("resource", RESOURCE),
                ],
                Some((client_id, client["client_secret"].as_str().expect("secret"))),
            )
            .await;
            assert_eq!(refreshed.status, StatusCode::OK, "{}", refreshed.text());
            let refreshed = refreshed.json();
            assert_ne!(refreshed["refresh_token"], issued["refresh_token"]);
            let again = mcp(
                &router,
                refreshed["access_token"].as_str().expect("access"),
                "list_artifacts",
                json!({}),
            )
            .await;
            assert_eq!(listed_titles(&again), vec!["Acme roadmap".to_owned()]);
            Ok(())
        },
    )
    .await
    .expect("runtime");
}

#[tokio::test]
async fn a_publish_scope_token_publishes_as_the_person() {
    let temp = TempDir::new();
    runtime::run_with_bind(
        config(&temp.0, true),
        Arc::new(Observer),
        |_, _, router| async move {
            let client = register(&router, "client_secret_post").await;
            let code = authorize(
                &router,
                client["client_id"].as_str().expect("id"),
                "alice@acme.test",
                "artifacts:read artifacts:publish",
                None,
            )
            .await;
            let issued = exchange_post(&router, &client, &code).await;
            let access = issued["access_token"].as_str().expect("access");
            let published = mcp(
                &router,
                access,
                "publish_artifact",
                json!({ "html": "<h1>From OAuth</h1>", "title": "From OAuth" }),
            )
            .await;
            assert_eq!(published.status, StatusCode::OK, "{}", published.text());
            assert_eq!(
                published.json()["result"]["structuredContent"]["org"],
                "acme"
            );
            Ok(())
        },
    )
    .await
    .expect("runtime");
}

#[tokio::test]
async fn public_clients_registration_rules_and_token_errors() {
    let temp = TempDir::new();
    runtime::run_with_bind(
        config(&temp.0, true),
        Arc::new(Observer),
        |_, _, router| async move {
            let public = register(&router, "none").await;
            assert!(public.get("client_secret").is_none());
            assert_eq!(public["token_endpoint_auth_method"], "none");

            let bad = send(
                &router,
                Request::post("/oauth/register")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"redirect_uris": ["http://attacker.example/cb"]}).to_string(),
                    ))
                    .expect("req"),
            )
            .await;
            assert_eq!(bad.status, StatusCode::BAD_REQUEST);
            assert_eq!(bad.json()["error"], "invalid_redirect_uri");

            let client_id = public["client_id"].as_str().expect("id");
            let code = authorize(
                &router,
                client_id,
                "alice@acme.test",
                "artifacts:read",
                None,
            )
            .await;
            let wrong = token(
                &router,
                &[
                    ("grant_type", "authorization_code"),
                    ("code", &code),
                    ("redirect_uri", REDIRECT),
                    (
                        "code_verifier",
                        "wrong-verifier-wrong-verifier-wrong-verifier-123",
                    ),
                    ("client_id", client_id),
                ],
                None,
            )
            .await;
            assert_eq!(wrong.status, StatusCode::BAD_REQUEST);
            assert_eq!(wrong.json()["error"], "invalid_grant");

            let repeated = token(
                &router,
                &[("grant_type", "refresh_token"), ("grant_type", "x")],
                None,
            )
            .await;
            assert_eq!(repeated.json()["error"], "invalid_request");

            let unknown = token(
                &router,
                &[
                    ("grant_type", "authorization_code"),
                    ("code", "x"),
                    ("client_id", "oacl_nope"),
                ],
                None,
            )
            .await;
            assert_eq!(unknown.status, StatusCode::UNAUTHORIZED);
            assert_eq!(unknown.json()["error"], "invalid_client");
            Ok(())
        },
    )
    .await
    .expect("runtime");
}

#[tokio::test]
async fn consent_requires_same_origin_and_a_redirect_mismatch_never_redirects() {
    let temp = TempDir::new();
    runtime::run_with_bind(
        config(&temp.0, true),
        Arc::new(Observer),
        |_, _, router| async move {
            let client = register(&router, "client_secret_post").await;
            let client_id = client["client_id"].as_str().expect("id");

            let page = consent(&router, client_id, "alice@acme.test", "artifacts:read").await;
            let ticket = ticket(&page.text());
            let cross_site = decide(
                &router,
                "alice@acme.test",
                &[("ticket", &ticket), ("decision", "approve")],
                false,
            )
            .await;
            assert_eq!(cross_site.status, StatusCode::FORBIDDEN);

            // Another person cannot redeem Alice's ticket.
            let stolen = decide(
                &router,
                "bob@acme.test",
                &[("ticket", &ticket), ("decision", "approve")],
                true,
            )
            .await;
            assert_eq!(stolen.status, StatusCode::BAD_REQUEST);
            assert!(stolen.headers.get(header::LOCATION).is_none());

            // Deny returns access_denied to the client.
            let denied = decide(
                &router,
                "alice@acme.test",
                &[("ticket", &ticket), ("decision", "deny")],
                true,
            )
            .await;
            assert_eq!(denied.status, StatusCode::SEE_OTHER);
            let params: BTreeMap<_, _> = denied.location().query_pairs().into_owned().collect();
            assert_eq!(params["error"], "access_denied");

            let mismatch = send(
                &router,
                Request::get(format!(
                    "/oauth/authorize?{}",
                    query(&[
                        ("response_type", "code"),
                        ("client_id", client_id),
                        ("redirect_uri", "https://attacker.example/cb"),
                        ("code_challenge", &challenge(VERIFIER)),
                        ("code_challenge_method", "S256"),
                    ])
                ))
                .header("cf-access-authenticated-user-email", "alice@acme.test")
                .body(Body::empty())
                .expect("req"),
            )
            .await;
            assert_eq!(mismatch.status, StatusCode::BAD_REQUEST);
            assert!(mismatch.headers.get(header::LOCATION).is_none());

            let anonymous = send(
                &router,
                Request::get(format!("/oauth/authorize?client_id={client_id}"))
                    .body(Body::empty())
                    .expect("req"),
            )
            .await;
            assert_eq!(anonymous.status, StatusCode::UNAUTHORIZED);
            Ok(())
        },
    )
    .await
    .expect("runtime");
}

#[tokio::test]
async fn revocation_and_the_grants_page_end_access() {
    let temp = TempDir::new();
    runtime::run_with_bind(
        config(&temp.0, true),
        Arc::new(Observer),
        |_, _, router| async move {
            let client = register(&router, "client_secret_post").await;
            let client_id = client["client_id"].as_str().expect("id").to_owned();
            let secret = client["client_secret"].as_str().expect("secret").to_owned();

            // RFC 7009 revocation by refresh token.
            let code = authorize(
                &router,
                &client_id,
                "alice@acme.test",
                "artifacts:read",
                None,
            )
            .await;
            let issued = exchange_post(&router, &client, &code).await;
            let revoked = send(
                &router,
                Request::post("/oauth/revoke")
                    .header("content-type", "application/x-www-form-urlencoded")
                    .body(Body::from(form(&[
                        ("token", issued["refresh_token"].as_str().expect("rt")),
                        ("token_type_hint", "refresh_token"),
                        ("client_id", &client_id),
                        ("client_secret", &secret),
                    ])))
                    .expect("req"),
            )
            .await;
            assert_eq!(revoked.status, StatusCode::OK);
            let after = mcp(
                &router,
                issued["access_token"].as_str().expect("access"),
                "list_artifacts",
                json!({}),
            )
            .await;
            assert_eq!(after.status, StatusCode::UNAUTHORIZED);

            // Revocation from the grants page.
            let code = authorize(
                &router,
                &client_id,
                "alice@acme.test",
                "artifacts:read",
                None,
            )
            .await;
            let issued = exchange_post(&router, &client, &code).await;
            let page = send(
                &router,
                Request::get("/settings/oauth")
                    .header("cf-access-authenticated-user-email", "alice@acme.test")
                    .body(Body::empty())
                    .expect("req"),
            )
            .await;
            assert_eq!(page.status, StatusCode::OK);
            let html = page.text();
            assert!(html.contains("AgentShelf"));
            let action_start = html
                .find("action=\"/settings/oauth/grants/")
                .expect("revoke form")
                + "action=\"".len();
            let action_end = html[action_start..].find('"').expect("action end") + action_start;
            let action = html[action_start..action_end].to_owned();
            let token_marker = "name=\"token\" value=\"";
            let token_start = html.find(token_marker).expect("form token") + token_marker.len();
            let token_end = html[token_start..].find('"').expect("token end") + token_start;
            let form_token = html[token_start..token_end].to_owned();

            let bob = send(
                &router,
                Request::post(action.as_str())
                    .header("cf-access-authenticated-user-email", "bob@acme.test")
                    .header("sec-fetch-site", "same-origin")
                    .header("content-type", "application/x-www-form-urlencoded")
                    .body(Body::from(form(&[("token", &form_token)])))
                    .expect("req"),
            )
            .await;
            assert_eq!(
                bob.status,
                StatusCode::NOT_FOUND,
                "Bob cannot revoke Alice's grant"
            );

            let alice = send(
                &router,
                Request::post(action.as_str())
                    .header("cf-access-authenticated-user-email", "alice@acme.test")
                    .header("sec-fetch-site", "same-origin")
                    .header("content-type", "application/x-www-form-urlencoded")
                    .body(Body::from(form(&[("token", &form_token)])))
                    .expect("req"),
            )
            .await;
            assert_eq!(alice.status, StatusCode::SEE_OTHER, "{}", alice.text());
            let after = mcp(
                &router,
                issued["access_token"].as_str().expect("access"),
                "list_artifacts",
                json!({}),
            )
            .await;
            assert_eq!(after.status, StatusCode::UNAUTHORIZED);
            Ok(())
        },
    )
    .await
    .expect("runtime");
}

#[tokio::test]
async fn api_keys_keep_working_beside_the_authorization_server() {
    let temp = TempDir::new();
    runtime::run_with_bind(
        config(&temp.0, true),
        Arc::new(Observer),
        |_, _, router| async move {
            publish(&router, "owner-secret", "Key published").await;
            let listed = mcp(&router, "owner-secret", "list_artifacts", json!({})).await;
            assert_eq!(listed_titles(&listed), vec!["Key published".to_owned()]);
            Ok(())
        },
    )
    .await
    .expect("runtime");
}

async fn admin_json(router: &Router, method: &str, path: &str, body: Value) -> Reply {
    send(
        router,
        Request::builder()
            .method(method)
            .uri(path)
            .header("cf-access-authenticated-user-email", "root@ops.test")
            .header("x-artifact-mutation", "1")
            .header("sec-fetch-site", "same-origin")
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .expect("admin request"),
    )
    .await
}

#[tokio::test]
async fn removing_a_member_revokes_their_grants_even_when_the_domain_still_matches() {
    let temp = TempDir::new();
    runtime::run_with_bind(
        config(&temp.0, true),
        Arc::new(Observer),
        |_, _, router| async move {
            let created =
                admin_json(&router, "POST", "/settings/orgs", json!({ "name": "acme" })).await;
            // Seeded publisher keys may already have registered the organization.
            assert!(
                created.status.is_success() || created.text().contains("already exists"),
                "{}",
                created.text()
            );
            let added = admin_json(
                &router,
                "POST",
                "/settings/orgs/acme/emails",
                json!({ "email": "dana@acme.test" }),
            )
            .await;
            assert!(added.status.is_success(), "{}", added.text());

            let client = register(&router, "client_secret_post").await;
            let code = authorize(
                &router,
                client["client_id"].as_str().expect("id"),
                "dana@acme.test",
                "artifacts:read",
                None,
            )
            .await;
            let issued = exchange_post(&router, &client, &code).await;
            let access = issued["access_token"].as_str().expect("access");
            assert_eq!(
                mcp(&router, access, "list_artifacts", json!({}))
                    .await
                    .status,
                StatusCode::OK
            );

            let removed = admin_json(
                &router,
                "DELETE",
                "/settings/orgs/acme/emails/dana@acme.test",
                json!({}),
            )
            .await;
            assert!(removed.status.is_success(), "{}", removed.text());
            // dana@acme.test still resolves to acme by domain, but the grant is gone.
            assert_eq!(
                mcp(&router, access, "list_artifacts", json!({}))
                    .await
                    .status,
                StatusCode::UNAUTHORIZED
            );
            Ok(())
        },
    )
    .await
    .expect("runtime");
}

#[tokio::test]
async fn a_stalled_registration_body_times_out() {
    let temp = TempDir::new();
    runtime::run_with_bind(
        config(&temp.0, true),
        Arc::new(Observer),
        |_, _, router| async move {
            let stalled =
                futures_util::stream::pending::<Result<axum::body::Bytes, std::io::Error>>();
            let reply = tokio::time::timeout(
                std::time::Duration::from_secs(10),
                send(
                    &router,
                    Request::post("/oauth/register")
                        .header("content-type", "application/json")
                        .body(Body::from_stream(stalled))
                        .expect("req"),
                ),
            )
            .await
            .expect("the body deadline ends the request");
            assert_eq!(reply.status, StatusCode::REQUEST_TIMEOUT);
            Ok(())
        },
    )
    .await
    .expect("runtime");
}

#[tokio::test]
async fn an_administrator_all_organizations_grant_reads_every_organization_only() {
    let temp = TempDir::new();
    runtime::run_with_bind(
        config_with(&temp.0, true, true),
        Arc::new(Observer),
        |_, _, router| async move {
            publish(&router, "owner-secret", "Acme roadmap").await;
            publish(&router, "foreign-secret", "Other plan").await;
            for org in ["acme", "other"] {
                let created =
                    admin_json(&router, "POST", "/settings/orgs", json!({ "name": org })).await;
                assert!(
                    created.status.is_success() || created.text().contains("already exists"),
                    "{}",
                    created.text()
                );
            }
            let client = register(&router, "client_secret_post").await;
            let client_id = client["client_id"].as_str().expect("id");
            let page = consent(
                &router,
                client_id,
                "root@ops.test",
                "artifacts:read artifacts:publish",
            )
            .await;
            assert!(
                page.text()
                    .contains("All organizations (limited to artifacts:read)")
            );
            let code = authorize(
                &router,
                client_id,
                "root@ops.test",
                "artifacts:read artifacts:publish",
                Some("*"),
            )
            .await;
            let issued = exchange_post(&router, &client, &code).await;
            assert_eq!(issued["scope"], "artifacts:read");
            let access = issued["access_token"].as_str().expect("access");

            let mut titles =
                listed_titles(&mcp(&router, access, "list_artifacts", json!({})).await);
            titles.sort();
            assert_eq!(
                titles,
                vec!["Acme roadmap".to_owned(), "Other plan".to_owned()]
            );
            let denied = mcp(
                &router,
                access,
                "publish_artifact",
                json!({ "html": "<p>x</p>", "title": "No", "org": "acme" }),
            )
            .await;
            assert_eq!(denied.status, StatusCode::FORBIDDEN);

            let grants = send(
                &router,
                Request::get("/settings/oauth")
                    .header("cf-access-authenticated-user-email", "root@ops.test")
                    .body(Body::empty())
                    .expect("req"),
            )
            .await;
            assert!(grants.text().contains("All organizations"));
            Ok(())
        },
    )
    .await
    .expect("runtime");
}

fn csp(reply: &Reply) -> String {
    reply
        .headers
        .get(header::CONTENT_SECURITY_POLICY)
        .expect("CSP")
        .to_str()
        .expect("CSP text")
        .to_owned()
}

/// Every OAuth page inlines its styles and scripts under the restrictive page policy.
fn assert_self_contained(reply: &Reply) {
    let policy = csp(reply);
    assert!(
        policy.starts_with(
            "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'"
        )
    );
    assert!(policy.contains("frame-ancestors 'none'"));
    assert!(no_store(&reply.headers));
    let html = reply.text();
    assert!(!html.contains("<link rel=\"stylesheet\""));
    assert!(!html.contains("<script src"));
    assert!(!html.contains("<img"));
}

async fn save_appearance(router: &Router, email: &str, value: Value) {
    let reply = send(
        router,
        Request::patch("/api/me/appearance")
            .header("cf-access-authenticated-user-email", email)
            .header("sec-fetch-site", "same-origin")
            .header("x-artifact-mutation", "1")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(value.to_string()))
            .expect("appearance request"),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
}

async fn grants_page(router: &Router, email: Option<&str>) -> Reply {
    let mut request = Request::get("/settings/oauth");
    if let Some(email) = email {
        request = request.header("cf-access-authenticated-user-email", email);
    }
    send(router, request.body(Body::empty()).expect("grants request")).await
}

#[tokio::test]
async fn access_pages_follow_the_account_appearance_and_list_only_the_viewers_grants() {
    let temp = TempDir::new();
    runtime::run_with_bind(
        config(&temp.0, true),
        Arc::new(Observer),
        |_, _, router| async move {
            save_appearance(
                &router,
                "alice@acme.test",
                json!({"workspaceLayout": "studio", "studioTheme": "light"}),
            )
            .await;
            let client = register(&router, "client_secret_post").await;
            let client_id = client["client_id"].as_str().expect("id");

            // Consent uses Alice's saved Studio theme; Bob keeps the default Library layout.
            let alice = consent(&router, client_id, "alice@acme.test", "artifacts:read").await;
            assert_eq!(alice.status, StatusCode::OK);
            assert_self_contained(&alice);
            assert!(csp(&alice).contains("form-action 'self' http://127.0.0.1:47123"));
            let html = alice.text();
            assert!(
                html.contains(
                    r#"<html lang="en" data-workspace-layout="library" data-theme="light""#
                )
            );
            assert!(html.contains(r#"value="deny" formnovalidate"#));
            assert!(html.contains("Signed in as <strong>alice@acme.test</strong>"));
            assert!(html.contains("<code class=\"oauth-origin\">http://127.0.0.1:47123</code>"));
            let bob = consent(&router, client_id, "bob@acme.test", "artifacts:read").await;
            assert!(
                bob.text()
                    .contains(r#"<html lang="en" data-workspace-layout="library" data-theme="""#)
            );

            // Alice's grant appears only on Alice's Connected apps page.
            let code = authorize(
                &router,
                client_id,
                "alice@acme.test",
                "artifacts:read",
                None,
            )
            .await;
            exchange_post(&router, &client, &code).await;
            let alice_grants = grants_page(&router, Some("alice@acme.test")).await;
            assert_eq!(alice_grants.status, StatusCode::OK);
            assert_self_contained(&alice_grants);
            assert!(csp(&alice_grants).contains("form-action 'self';"));
            let html = alice_grants.text();
            assert!(html.contains(r#"data-workspace-layout="library" data-theme="light""#));
            assert!(html.contains("data-grant-id="));
            assert!(html.contains("Read artifacts, collections, revisions and data bindings"));
            assert!(html.contains("<small>Member</small>"));
            let bob_grants = grants_page(&router, Some("bob@acme.test")).await;
            assert_eq!(bob_grants.status, StatusCode::OK);
            let html = bob_grants.text();
            assert!(html.contains("No apps are connected"));
            assert!(!html.contains("data-grant-id="));

            // Errors keep their status, stay on this origin and never read an anonymous account.
            let anonymous = grants_page(&router, None).await;
            assert_eq!(anonymous.status, StatusCode::UNAUTHORIZED);
            assert_self_contained(&anonymous);
            let html = anonymous.text();
            assert!(html.starts_with("<!doctype html><html lang=\"en\"><head>"));
            assert!(html.contains("Sign in required"));
            assert!(!html.contains("href=\"/settings/oauth\""));
            let malformed = send(
                &router,
                Request::get("/oauth/authorize?client_id=a&client_id=b")
                    .header("cf-access-authenticated-user-email", "alice@acme.test")
                    .body(Body::empty())
                    .expect("req"),
            )
            .await;
            assert_eq!(malformed.status, StatusCode::BAD_REQUEST);
            assert!(malformed.headers.get(header::LOCATION).is_none());
            assert_self_contained(&malformed);
            let html = malformed.text();
            assert!(html.contains(r#"data-workspace-layout="library" data-theme="light""#));
            assert!(html.contains("This request cannot continue"));
            assert!(html.contains("href=\"/settings/oauth\""));
            Ok(())
        },
    )
    .await
    .expect("runtime");
}
