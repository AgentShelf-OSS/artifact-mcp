//! Production-backed transport coverage for PBI-069 / GitHub issue #4.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    sync::Mutex,
    sync::atomic::{AtomicU64, Ordering},
};

use artifact_mcp::config::{AppConfig, OAuthConfig, Secret, SeedKeys};
use artifact_mcp::model::{ArtifactId, ClientId, OrgId, PublisherIdentity};
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

use super::u20_runtime::runtime;

const MODERN_VERSION: &str = "2026-07-28";
static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let sequence = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "artifact-mcp-u26-{}-{sequence}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).expect("create u26 temp directory");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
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

fn config_for(data_dir: &Path) -> AppConfig {
    AppConfig {
        data_dir: data_dir.to_path_buf(),
        audit_ledger_hmac_key: Some(Secret::new("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=")),
        public_base_url: "http://conformance.test".to_owned(),
        seed_keys: SeedKeys::parse("publisher:acme:owner-secret,foreign:other:foreign-secret"),
        oauth: OAuthConfig {
            issuer: "https://auth.conformance.test".to_owned(),
            audience: "http://conformance.test/mcp".to_owned(),
            jwks_url: "https://auth.conformance.test/jwks".to_owned(),
            ..OAuthConfig::default()
        },
        ..AppConfig::defaults()
    }
}

fn meta(version: &str) -> Value {
    json!({
        "io.modelcontextprotocol/protocolVersion": version,
        "io.modelcontextprotocol/clientInfo": {
            "name": "artifact-mcp-u26",
            "version": "1.0.0"
        },
        "io.modelcontextprotocol/clientCapabilities": {}
    })
}

fn apps_meta(version: &str) -> Value {
    json!({
        "io.modelcontextprotocol/protocolVersion": version,
        "io.modelcontextprotocol/clientInfo": {
            "name": "artifact-mcp-u26-apps",
            "version": "1.0.0"
        },
        "io.modelcontextprotocol/clientCapabilities": {
            "extensions": {
                "io.modelcontextprotocol/ui": {
                    "mimeTypes": ["text/html;profile=mcp-app"]
                }
            }
        }
    })
}

fn tasks_meta(version: &str) -> Value {
    json!({
        "io.modelcontextprotocol/protocolVersion": version,
        "io.modelcontextprotocol/clientInfo": {
            "name": "artifact-mcp-u26-tasks",
            "version": "1.0.0"
        },
        "io.modelcontextprotocol/clientCapabilities": {
            "extensions": {
                "io.modelcontextprotocol/tasks": {}
            }
        }
    })
}

async fn post(router: &Router, body: Value, headers: &[(&str, &str)]) -> (StatusCode, Value) {
    post_as(router, "owner-secret", body, headers).await
}

async fn post_as(
    router: &Router,
    key: &str,
    body: Value,
    headers: &[(&str, &str)],
) -> (StatusCode, Value) {
    let mut request = Request::post("/mcp")
        .header("authorization", format!("Bearer {key}"))
        .header("content-type", "application/json");
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let response = router
        .clone()
        .oneshot(
            request
                .body(Body::from(body.to_string()))
                .expect("MCP request"),
        )
        .await
        .expect("MCP response");
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("read MCP response");
    let value = serde_json::from_slice(&bytes).expect("MCP JSON response");
    (status, value)
}

async fn post_optional(
    router: &Router,
    body: Value,
    headers: &[(&str, &str)],
) -> (StatusCode, Option<Value>) {
    let mut request = Request::post("/mcp")
        .header("authorization", "Bearer owner-secret")
        .header("content-type", "application/json");
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let response = router
        .clone()
        .oneshot(
            request
                .body(Body::from(body.to_string()))
                .expect("MCP request"),
        )
        .await
        .expect("MCP response");
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("read MCP response")
        .to_vec();
    let value =
        (!bytes.is_empty()).then(|| serde_json::from_slice(&bytes).expect("MCP JSON response"));
    (status, value)
}

#[tokio::test]
async fn modern_and_legacy_mcp_share_one_endpoint_without_contract_leakage() {
    let temp = TempDir::new();
    runtime::run_with_bind(
        config_for(temp.path()),
        Arc::new(Observer),
        |_host, _port, router| async move {
            let (status, discover) = post(
                &router,
                json!({
                    "jsonrpc": "2.0",
                    "id": "discover",
                    "method": "server/discover",
                    "params": { "_meta": meta(MODERN_VERSION) }
                }),
                &[
                    ("mcp-protocol-version", MODERN_VERSION),
                    ("mcp-method", "server/discover"),
                ],
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(discover["result"]["resultType"], "complete");
            assert_eq!(
                discover["result"]["supportedVersions"],
                json!(["2026-07-28", "2025-06-18"])
            );
            assert_eq!(discover["result"]["cacheScope"], "private");
            let instructions = discover["result"]["instructions"]
                .as_str()
                .expect("instructions");
            assert!(instructions.chars().count() < 600);
            for keyword in ["documents", "internal tools", "list_starters"] {
                assert!(instructions.contains(keyword));
            }
            assert_eq!(
                discover["result"]["_meta"]["io.modelcontextprotocol/serverInfo"]["name"],
                "artifact-mcp"
            );
            assert_eq!(
                discover["result"]["capabilities"]["extensions"]
                    ["io.modelcontextprotocol/oauth-client-credentials"],
                json!({})
            );
            assert_eq!(
                discover["result"]["capabilities"]["extensions"]
                    ["io.modelcontextprotocol/tasks"],
                json!({})
            );
            assert!(
                discover["result"]["capabilities"]["extensions"]
                    .get("io.modelcontextprotocol/skills")
                    .is_none(),
                "draft Skills over MCP must remain absent until ADR-0004's gate passes"
            );

            let metadata_response = router
                .clone()
                .oneshot(
                    Request::get("/.well-known/oauth-protected-resource")
                        .body(Body::empty())
                        .expect("OAuth resource metadata request"),
                )
                .await
                .expect("OAuth resource metadata response");
            assert_eq!(metadata_response.status(), StatusCode::OK);
            let metadata = serde_json::from_slice::<Value>(
                &to_bytes(metadata_response.into_body(), usize::MAX)
                    .await
                    .expect("OAuth resource metadata body"),
            )
            .expect("OAuth resource metadata JSON");
            assert_eq!(metadata["resource"], "http://conformance.test/mcp");
            assert_eq!(
                metadata["authorization_servers"],
                json!(["https://auth.conformance.test"])
            );
            assert_eq!(
                metadata["scopes_supported"],
                json!([
                    "artifacts:read",
                    "artifacts:publish",
                    "artifacts:review",
                    "artifacts:visibility",
                    "artifacts:delete",
                    "audit:read",
                    "audit:export",
                    "audit:global"
                ])
            );

            let unauthorized = router
                .clone()
                .oneshot(
                    Request::post("/mcp")
                        .header("content-type", "application/json")
                        .body(Body::from(
                            json!({
                                "jsonrpc": "2.0",
                                "id": "unauthorized",
                                "method": "tools/list"
                            })
                            .to_string(),
                        ))
                        .expect("unauthorized MCP request"),
                )
                .await
                .expect("unauthorized MCP response");
            assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);
            assert!(
                unauthorized
                    .headers()
                    .get("www-authenticate")
                    .and_then(|value| value.to_str().ok())
                    .is_some_and(|value| value.contains(
                        "resource_metadata=\"http://conformance.test/.well-known/oauth-protected-resource\""
                    ))
            );

            let (status, listed) = post(
                &router,
                json!({
                    "jsonrpc": "2.0",
                    "id": "tools",
                    "method": "tools/list",
                    "params": { "_meta": meta(MODERN_VERSION) }
                }),
                &[
                    ("mcp-protocol-version", MODERN_VERSION),
                    ("mcp-method", "tools/list"),
                ],
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(listed["result"]["resultType"], "complete");
            assert_eq!(listed["result"]["cacheScope"], "private");
            assert_eq!(listed["result"]["tools"].as_array().map(Vec::len), Some(38));
            let tools = listed["result"]["tools"].as_array().expect("modern tools");
            for tool in tools {
                let input = &tool["inputSchema"];
                if matches!(tool["name"].as_str(), Some("publish_artifact" | "publish_bundle")) {
                    assert_eq!(input["properties"]["starter"]["type"], "string");
                    assert_eq!(input["properties"]["starter"]["maxLength"], 64);
                    assert!(!input["required"].as_array().expect("required fields").contains(&json!("starter")));
                } else {
                    assert!(input["properties"].get("starter").is_none());
                }
                // ADR-0028: modern clients can archive and ask for the archived rows.
                assert_eq!(
                    input["properties"].get("include_archived").is_some(),
                    tool["name"] == "list_artifacts"
                );
                if tool["name"] == "archive_artifacts" {
                    assert_eq!(input["properties"]["artifact_ids"]["maxItems"], 100);
                    assert_eq!(input["required"], json!(["artifact_ids"]));
                }
            }
            assert!(
                listed["result"]["tools"]
                    .as_array()
                    .expect("modern tools")
                    .iter()
                    .all(|tool| tool["outputSchema"]["type"] == "object")
            );
            assert!(
                listed["result"]["tools"]
                    .as_array()
                    .expect("fallback modern tools")
                    .iter()
                    .all(|tool| tool.get("_meta").is_none())
            );

            let (status, app_tools) = post(
                &router,
                json!({
                    "jsonrpc": "2.0",
                    "id": "app-tools",
                    "method": "tools/list",
                    "params": { "_meta": apps_meta(MODERN_VERSION) }
                }),
                &[
                    ("mcp-protocol-version", MODERN_VERSION),
                    ("mcp-method", "tools/list"),
                ],
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(
                app_tools["result"]["tools"].as_array().map(Vec::len),
                Some(39)
            );
            let linked_tools = app_tools["result"]["tools"]
                .as_array()
                .expect("app tools")
                .iter()
                .filter(|tool| tool["_meta"]["ui"].get("resourceUri").is_some())
                .map(|tool| tool["name"].as_str().expect("tool name"))
                .collect::<Vec<_>>();
            assert_eq!(
                linked_tools,
                [
                    "publish_artifact",
                    "publish_bundle",
                    "list_artifacts",
                    "read_artifact"
                ]
            );
            let submit_feedback = app_tools["result"]["tools"]
                .as_array()
                .expect("app tools")
                .iter()
                .find(|tool| tool["name"] == "submit_feedback")
                .expect("app-only feedback tool");
            assert_eq!(
                submit_feedback["_meta"]["ui"]["visibility"],
                json!(["app"])
            );
            assert!(
                app_tools["result"]["tools"]
                    .as_array()
                    .expect("app tools")
                    .iter()
                    .filter(|tool| tool["name"] != "submit_feedback")
                    .all(|tool| tool["_meta"]["ui"]["visibility"]
                        .as_array()
                        .is_some_and(|visibility| visibility.contains(&json!("model"))))
            );

            let (status, called) = post(
                &router,
                json!({
                    "jsonrpc": "2.0",
                    "id": "call",
                    "method": "tools/call",
                    "params": {
                        "name": "list_artifacts",
                        "arguments": {},
                        "_meta": meta(MODERN_VERSION)
                    }
                }),
                &[
                    ("mcp-protocol-version", MODERN_VERSION),
                    ("mcp-method", "tools/call"),
                    ("mcp-name", "list_artifacts"),
                ],
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(called["result"]["resultType"], "complete");
            assert_eq!(called["result"]["structuredContent"]["count"], 0);

            let (status, published) = post(
                &router,
                json!({
                    "jsonrpc": "2.0",
                    "id": "publish-resource",
                    "method": "tools/call",
                    "params": {
                        "name": "publish_bundle",
                        "arguments": {
                            "title": "Resource bundle",
                            "files": {
                                "index.html": "<h1>Revision one</h1>",
                                "docs/guide.html": "<p>Guide one</p>"
                            }
                        },
                        "_meta": apps_meta(MODERN_VERSION)
                    }
                }),
                &[
                    ("mcp-protocol-version", MODERN_VERSION),
                    ("mcp-method", "tools/call"),
                    ("mcp-name", "publish_bundle"),
                ],
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            let artifact_id = published["result"]["structuredContent"]["id"]
                .as_str()
                .expect("published artifact id")
                .to_owned();
            let artifact_uri = format!("artifact://{artifact_id}");
            assert_eq!(
                published["result"]["content"]
                    .as_array()
                    .and_then(|content| content.last())
                    .and_then(|item| item.get("uri")),
                Some(&Value::String(artifact_uri.clone()))
            );
            assert_eq!(
                published["result"]["_meta"]["com.agentshelf.artifact-mcp/review"]["artifacts"][0]
                    ["title"],
                "Resource bundle"
            );
            assert_eq!(
                published["result"]["_meta"]["com.agentshelf.artifact-mcp/review"]["artifacts"][0]
                    ["canManage"],
                true
            );

            let (status, direct_feedback) = post(
                &router,
                json!({
                    "jsonrpc": "2.0",
                    "id": "direct-feedback",
                    "method": "tools/call",
                    "params": {
                        "name": "submit_feedback",
                        "arguments": {
                            "id": artifact_id,
                            "body": "Direct model calls must not see this app-only tool."
                        },
                        "_meta": meta(MODERN_VERSION)
                    }
                }),
                &[
                    ("mcp-protocol-version", MODERN_VERSION),
                    ("mcp-method", "tools/call"),
                    ("mcp-name", "submit_feedback"),
                ],
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(direct_feedback["error"]["code"], -32_602);

            let (status, submitted_feedback) = post(
                &router,
                json!({
                    "jsonrpc": "2.0",
                    "id": "app-feedback",
                    "method": "tools/call",
                    "params": {
                        "name": "submit_feedback",
                        "arguments": {
                            "id": artifact_id,
                            "body": "The inline review action works."
                        },
                        "_meta": apps_meta(MODERN_VERSION)
                    }
                }),
                &[
                    ("mcp-protocol-version", MODERN_VERSION),
                    ("mcp-method", "tools/call"),
                    ("mcp-name", "submit_feedback"),
                ],
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(
                submitted_feedback["result"]["structuredContent"]["artifact_id"],
                artifact_id
            );
            assert_eq!(
                submitted_feedback["result"]["structuredContent"]["submitted"],
                true
            );

            let (status, templates) = post(
                &router,
                json!({
                    "jsonrpc": "2.0",
                    "id": "resource-templates",
                    "method": "resources/templates/list",
                    "params": { "_meta": apps_meta(MODERN_VERSION) }
                }),
                &[
                    ("mcp-protocol-version", MODERN_VERSION),
                    ("mcp-method", "resources/templates/list"),
                ],
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            assert!(
                templates["result"]["resourceTemplates"]
                    .as_array()
                    .expect("resource templates")
                    .iter()
                    .any(|template| template["uriTemplate"] == "artifact://{id}")
            );

            let (status, resources) = post(
                &router,
                json!({
                    "jsonrpc": "2.0",
                    "id": "resources",
                    "method": "resources/list",
                    "params": { "_meta": apps_meta(MODERN_VERSION) }
                }),
                &[
                    ("mcp-protocol-version", MODERN_VERSION),
                    ("mcp-method", "resources/list"),
                ],
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(resources["result"]["cacheScope"], "private");
            assert!(
                resources["result"]["resources"]
                    .as_array()
                    .expect("resource rows")
                    .iter()
                    .any(|resource| resource["uri"] == artifact_uri)
            );
            assert_eq!(
                resources["result"]["resources"][0]["uri"],
                "ui://artifact-mcp/review"
            );

            let app_uri = "ui://artifact-mcp/review";
            let (status, app_resource) = post(
                &router,
                json!({
                    "jsonrpc": "2.0",
                    "id": "app-resource",
                    "method": "resources/read",
                    "params": {
                        "uri": app_uri,
                        "_meta": apps_meta(MODERN_VERSION)
                    }
                }),
                &[
                    ("mcp-protocol-version", MODERN_VERSION),
                    ("mcp-method", "resources/read"),
                    ("mcp-name", app_uri),
                ],
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(
                app_resource["result"]["contents"][0]["mimeType"],
                "text/html;profile=mcp-app"
            );
            assert_eq!(
                app_resource["result"]["contents"][0]["_meta"]["ui"]["csp"],
                json!({
                    "connectDomains": [],
                    "resourceDomains": [],
                    "frameDomains": [],
                    "baseUriDomains": []
                })
            );
            let app_html = app_resource["result"]["contents"][0]["text"]
                .as_str()
                .expect("review app HTML");
            assert!(!app_html.contains("<iframe"));
            assert!(!app_html.contains(".innerHTML"));

            let thumbnail_uri = format!("{artifact_uri}/thumbnail");
            let (status, thumbnail) = post(
                &router,
                json!({
                    "jsonrpc": "2.0",
                    "id": "thumbnail-resource",
                    "method": "resources/read",
                    "params": {
                        "uri": thumbnail_uri.clone(),
                        "_meta": apps_meta(MODERN_VERSION)
                    }
                }),
                &[
                    ("mcp-protocol-version", MODERN_VERSION),
                    ("mcp-method", "resources/read"),
                    ("mcp-name", thumbnail_uri.as_str()),
                ],
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(
                thumbnail["result"]["contents"][0]["mimeType"],
                "image/svg+xml"
            );
            assert!(
                thumbnail["result"]["contents"][0]["blob"]
                    .as_str()
                    .is_some_and(|blob| !blob.is_empty())
            );
            assert_eq!(
                thumbnail["result"]["contents"][0]["_meta"]
                    ["com.agentshelf.artifact-mcp/trustedThumbnail"],
                true
            );

            let (status, fallback_app_read) = post(
                &router,
                json!({
                    "jsonrpc": "2.0",
                    "id": "fallback-app-resource",
                    "method": "resources/read",
                    "params": {
                        "uri": app_uri,
                        "_meta": meta(MODERN_VERSION)
                    }
                }),
                &[
                    ("mcp-protocol-version", MODERN_VERSION),
                    ("mcp-method", "resources/read"),
                    ("mcp-name", app_uri),
                ],
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(fallback_app_read["error"]["code"], -32_602);

            let current_uri = format!("{artifact_uri}/files/docs/guide.html");
            let (status, current_file) = post(
                &router,
                json!({
                    "jsonrpc": "2.0",
                    "id": "read-current-file",
                    "method": "resources/read",
                    "params": {
                        "uri": current_uri.clone(),
                        "_meta": meta(MODERN_VERSION)
                    }
                }),
                &[
                    ("mcp-protocol-version", MODERN_VERSION),
                    ("mcp-method", "resources/read"),
                    ("mcp-name", current_uri.as_str()),
                ],
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(
                current_file["result"]["contents"][0]["text"],
                "<p>Guide one</p>"
            );

            let (status, updated) = post(
                &router,
                json!({
                    "jsonrpc": "2.0",
                    "id": "update-resource",
                    "method": "tools/call",
                    "params": {
                        "name": "update_artifact",
                        "arguments": {
                            "id": artifact_id,
                            "expected_revision": 1,
                            "files": {
                                "index.html": "<h1>Revision two</h1>",
                                "docs/guide.html": "<p>Guide two</p>"
                            }
                        },
                        "_meta": meta(MODERN_VERSION)
                    }
                }),
                &[
                    ("mcp-protocol-version", MODERN_VERSION),
                    ("mcp-method", "tools/call"),
                    ("mcp-name", "update_artifact"),
                ],
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(updated["result"]["structuredContent"]["revision"], 2);

            let (status, revisions) = post(
                &router,
                json!({
                    "jsonrpc": "2.0",
                    "id": "list-revisions",
                    "method": "tools/call",
                    "params": {
                        "name": "list_revisions",
                        "arguments": { "id": artifact_id },
                        "_meta": apps_meta(MODERN_VERSION)
                    }
                }),
                &[
                    ("mcp-protocol-version", MODERN_VERSION),
                    ("mcp-method", "tools/call"),
                    ("mcp-name", "list_revisions"),
                ],
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(revisions["result"]["structuredContent"]["current"], 2);
            assert!(
                revisions["result"]["structuredContent"]["revisions"]
                    .as_array()
                    .is_some_and(|items| items
                        .iter()
                        .any(|revision| revision["revision"] == 1))
            );

            let historical_uri =
                format!("{artifact_uri}/revisions/1/files/docs/guide.html");
            let (status, historical_file) = post(
                &router,
                json!({
                    "jsonrpc": "2.0",
                    "id": "read-historical-file",
                    "method": "resources/read",
                    "params": {
                        "uri": historical_uri.clone(),
                        "_meta": meta(MODERN_VERSION)
                    }
                }),
                &[
                    ("mcp-protocol-version", MODERN_VERSION),
                    ("mcp-method", "resources/read"),
                    ("mcp-name", historical_uri.as_str()),
                ],
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(
                historical_file["result"]["contents"][0]["text"],
                "<p>Guide one</p>"
            );
            assert_eq!(
                historical_file["result"]["contents"][0]["_meta"]
                    ["com.agentshelf.artifact-mcp/revision"],
                1
            );

            let (status, hidden) = post(
                &router,
                json!({
                    "jsonrpc": "2.0",
                    "id": "hide-artifact",
                    "method": "tools/call",
                    "params": {
                        "name": "set_visibility",
                        "arguments": { "id": artifact_id, "hidden": true },
                        "_meta": apps_meta(MODERN_VERSION)
                    }
                }),
                &[
                    ("mcp-protocol-version", MODERN_VERSION),
                    ("mcp-method", "tools/call"),
                    ("mcp-name", "set_visibility"),
                ],
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(hidden["result"]["structuredContent"]["hidden"], true);
            assert_eq!(
                hidden["result"]["_meta"]["com.agentshelf.artifact-mcp/review"]["artifacts"][0]
                    ["hidden"],
                true
            );

            let (status, shared) = post(
                &router,
                json!({
                    "jsonrpc": "2.0",
                    "id": "share-artifact",
                    "method": "tools/call",
                    "params": {
                        "name": "create_share",
                        "arguments": { "id": artifact_id, "expires": "24h" },
                        "_meta": apps_meta(MODERN_VERSION)
                    }
                }),
                &[
                    ("mcp-protocol-version", MODERN_VERSION),
                    ("mcp-method", "tools/call"),
                    ("mcp-name", "create_share"),
                ],
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(shared["result"]["structuredContent"]["id"], artifact_id);
            assert!(
                shared["result"]["structuredContent"]["url"]
                    .as_str()
                    .is_some_and(|url| url.contains("/s/"))
            );

            let (status, concealed) = post_as(
                &router,
                "foreign-secret",
                json!({
                    "jsonrpc": "2.0",
                    "id": "foreign-resource",
                    "method": "resources/read",
                    "params": {
                        "uri": artifact_uri.clone(),
                        "_meta": meta(MODERN_VERSION)
                    }
                }),
                &[
                    ("mcp-protocol-version", MODERN_VERSION),
                    ("mcp-method", "resources/read"),
                    ("mcp-name", artifact_uri.as_str()),
                ],
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(concealed["error"]["code"], -32_602);

            let (status, concealed_feedback) = post_as(
                &router,
                "foreign-secret",
                json!({
                    "jsonrpc": "2.0",
                    "id": "foreign-feedback",
                    "method": "tools/call",
                    "params": {
                        "name": "submit_feedback",
                        "arguments": {
                            "id": artifact_id,
                            "body": "Cross-org probe"
                        },
                        "_meta": apps_meta(MODERN_VERSION)
                    }
                }),
                &[
                    ("mcp-protocol-version", MODERN_VERSION),
                    ("mcp-method", "tools/call"),
                    ("mcp-name", "submit_feedback"),
                ],
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(concealed_feedback["result"]["isError"], true);
            assert_eq!(
                concealed_feedback["result"]["content"][0]["text"],
                format!("Unknown artifact: {artifact_id}")
            );

            let (status, delete_target) = post(
                &router,
                json!({
                    "jsonrpc": "2.0",
                    "id": "publish-delete-target",
                    "method": "tools/call",
                    "params": {
                        "name": "publish_artifact",
                        "arguments": {
                            "html": "<h1>Delete target</h1>",
                            "title": "Delete target"
                        },
                        "_meta": apps_meta(MODERN_VERSION)
                    }
                }),
                &[
                    ("mcp-protocol-version", MODERN_VERSION),
                    ("mcp-method", "tools/call"),
                    ("mcp-name", "publish_artifact"),
                ],
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            let delete_id = delete_target["result"]["structuredContent"]["id"]
                .as_str()
                .expect("delete target id");
            let (status, deleted) = post(
                &router,
                json!({
                    "jsonrpc": "2.0",
                    "id": "delete-target",
                    "method": "tools/call",
                    "params": {
                        "name": "delete_artifact",
                        "arguments": { "id": delete_id },
                        "_meta": apps_meta(MODERN_VERSION)
                    }
                }),
                &[
                    ("mcp-protocol-version", MODERN_VERSION),
                    ("mcp-method", "tools/call"),
                    ("mcp-name", "delete_artifact"),
                ],
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(deleted["result"]["structuredContent"]["deleted"], true);
            assert_eq!(
                deleted["result"]["_meta"]["com.agentshelf.artifact-mcp/audit"],
                json!({
                    "action": "delete",
                    "artifactId": delete_id,
                    "actor": "agent:publisher",
                    "outcome": "deleted"
                })
            );

            let (status, initialized) = post(
                &router,
                json!({
                    "jsonrpc": "2.0",
                    "id": "legacy-initialize",
                    "method": "initialize",
                    "params": {
                        "protocolVersion": "2025-11-25",
                        "capabilities": {},
                        "clientInfo": {
                            "name": "legacy-client",
                            "version": "1.0.0"
                        }
                    }
                }),
                &[("mcp-protocol-version", "2025-11-25")],
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(initialized["result"]["protocolVersion"], "2025-06-18");
            assert!(initialized["result"].get("resultType").is_none());

            let (status, legacy_with_version_header) = post(
                &router,
                json!({
                    "jsonrpc": "2.0",
                    "id": "legacy-version-header",
                    "method": "tools/list",
                    "params": {
                        "_meta": { "progressToken": "legacy-progress" }
                    }
                }),
                &[("mcp-protocol-version", "2025-11-25")],
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            assert!(
                legacy_with_version_header["result"]
                    .get("resultType")
                    .is_none()
            );
            assert!(
                legacy_with_version_header["result"]["tools"]
                    .as_array()
                    .is_some_and(|tools| tools.len() == 34)
            );

            let (status, legacy) = post(
                &router,
                json!({ "jsonrpc": "2.0", "id": "legacy", "method": "tools/list" }),
                &[],
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            assert!(legacy["result"].get("resultType").is_none());
            assert!(legacy["result"].get("ttlMs").is_none());

            let (status, mismatch) = post(
                &router,
                json!({
                    "jsonrpc": "2.0",
                    "id": "mismatch",
                    "method": "tools/list",
                    "params": { "_meta": meta(MODERN_VERSION) }
                }),
                &[
                    ("mcp-protocol-version", MODERN_VERSION),
                    ("mcp-method", "tools/call"),
                ],
            )
            .await;
            assert_eq!(status, StatusCode::BAD_REQUEST);
            assert_eq!(mismatch["error"]["code"], -32_020);

            let (status, name_mismatch) = post(
                &router,
                json!({
                    "jsonrpc": "2.0",
                    "id": "name-mismatch",
                    "method": "tools/call",
                    "params": {
                        "name": "list_artifacts",
                        "arguments": {},
                        "_meta": meta(MODERN_VERSION)
                    }
                }),
                &[
                    ("mcp-protocol-version", MODERN_VERSION),
                    ("mcp-method", "tools/call"),
                    ("mcp-name", "read_artifact"),
                ],
            )
            .await;
            assert_eq!(status, StatusCode::BAD_REQUEST);
            assert_eq!(name_mismatch["error"]["code"], -32_020);

            let (status, unsupported) = post(
                &router,
                json!({
                    "jsonrpc": "2.0",
                    "id": "unsupported",
                    "method": "tools/list",
                    "params": { "_meta": meta("2099-01-01") }
                }),
                &[
                    ("mcp-protocol-version", "2099-01-01"),
                    ("mcp-method", "tools/list"),
                ],
            )
            .await;
            assert_eq!(status, StatusCode::BAD_REQUEST);
            assert_eq!(unsupported["error"]["code"], -32_022);
            assert_eq!(
                unsupported["error"]["data"]["supported"],
                json!(["2026-07-28", "2025-06-18"])
            );

            let (status, unknown) = post(
                &router,
                json!({
                    "jsonrpc": "2.0",
                    "id": "unknown",
                    "method": "example/unknown",
                    "params": { "_meta": meta(MODERN_VERSION) }
                }),
                &[
                    ("mcp-protocol-version", MODERN_VERSION),
                    ("mcp-method", "example/unknown"),
                ],
            )
            .await;
            assert_eq!(status, StatusCode::NOT_FOUND);
            assert_eq!(unknown["error"]["code"], -32_601);

            let (status, modern_batch) = post(
                &router,
                json!([{
                    "jsonrpc": "2.0",
                    "id": "batch",
                    "method": "tools/list",
                    "params": { "_meta": meta(MODERN_VERSION) }
                }]),
                &[("mcp-protocol-version", MODERN_VERSION)],
            )
            .await;
            assert_eq!(status, StatusCode::BAD_REQUEST);
            assert_eq!(modern_batch["error"]["code"], -32_600);

            Ok(())
        },
    )
    .await
    .expect("run production MCP transport");
}

#[tokio::test]
async fn mcp_validates_request_ids_before_dispatch_in_both_protocol_eras() {
    let temp = TempDir::new();
    runtime::run_with_bind(
        config_for(temp.path()),
        Arc::new(Observer),
        |_host, _port, router| async move {
            let invalid_ids = [
                Value::Null,
                json!(true),
                json!([]),
                json!({}),
                json!(1.5),
            ];
            for (era, headers, metadata) in [
                ("legacy", vec![], None),
                (
                    "modern",
                    vec![
                        ("mcp-protocol-version", MODERN_VERSION),
                        ("mcp-method", "tools/call"),
                        ("mcp-name", "publish_artifact"),
                    ],
                    Some(MODERN_VERSION),
                ),
            ] {
                for id in &invalid_ids {
                    let params = if let Some(version) = metadata {
                        json!({
                            "name": "publish_artifact",
                            "arguments": { "html": "<h1>must not publish</h1>" },
                            "_meta": meta(version),
                        })
                    } else {
                        json!({
                            "name": "publish_artifact",
                            "arguments": { "html": "<h1>must not publish</h1>" },
                        })
                    };
                    let (status, response) = post_optional(
                        &router,
                        json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": params }),
                        &headers,
                    )
                    .await;
                    assert_eq!(status, StatusCode::OK, "{era} invalid request id status");
                    let response = response.expect("invalid request must have a JSON-RPC error");
                    assert_eq!(response["error"]["code"], -32_600, "{era} invalid request id");
                    if era == "modern" {
                        assert!(response.get("id").is_none(), "modern error must omit unreadable id");
                    } else {
                        assert!(response["id"].is_null(), "legacy error id is null");
                    }
                }
            }

            let (status, listed) = post(
                &router,
                json!({ "jsonrpc": "2.0", "id": "list", "method": "tools/call", "params": { "name": "list_artifacts", "arguments": {} } }),
                &[],
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(listed["result"]["structuredContent"]["count"], 0, "invalid IDs must not dispatch mutations");

            let (_, seeded) = post(
                &router,
                json!({
                    "jsonrpc": "2.0",
                    "id": "seed",
                    "method": "tools/call",
                    "params": {
                        "name": "publish_artifact",
                        "arguments": { "html": "<h1>must survive invalid delete IDs</h1>" }
                    }
                }),
                &[],
            )
            .await;
            let seeded_id = seeded["result"]["structuredContent"]["id"]
                .as_str()
                .expect("seed artifact id")
                .to_owned();
            for id in &invalid_ids {
                let (status, response) = post_optional(
                    &router,
                    json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "method": "tools/call",
                        "params": {
                            "name": "delete_artifact",
                            "arguments": { "id": seeded_id }
                        }
                    }),
                    &[],
                )
                .await;
                assert_eq!(status, StatusCode::OK);
                let response = response.expect("invalid delete ID error");
                assert_eq!(response["error"]["code"], -32_600);
            }
            let (status, listed) = post(
                &router,
                json!({ "jsonrpc": "2.0", "id": "list-after-delete", "method": "tools/call", "params": { "name": "list_artifacts", "arguments": {} } }),
                &[],
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(listed["result"]["structuredContent"]["count"], 1, "invalid IDs must not dispatch deletes");

            for id in [json!(""), json!(0), json!(-1), json!(1.0)] {
                let (status, response) = post(
                    &router,
                    json!({ "jsonrpc": "2.0", "id": id, "method": "tools/list" }),
                    &[],
                )
                .await;
                assert_eq!(status, StatusCode::OK);
                assert!(response.get("result").is_some(), "valid legacy ID must be accepted");
            }
            for id in [json!(""), json!(0), json!(-1), json!(1.0)] {
                let (status, response) = post(
                    &router,
                    json!({ "jsonrpc": "2.0", "id": id, "method": "tools/list", "params": { "_meta": meta(MODERN_VERSION) } }),
                    &[
                        ("mcp-protocol-version", MODERN_VERSION),
                        ("mcp-method", "tools/list"),
                    ],
                )
                .await;
                assert_eq!(status, StatusCode::OK);
                assert!(response.get("result").is_some(), "valid modern ID must be accepted");
            }

            let (status, malformed) = post(
                &router,
                json!({ "jsonrpc": "2.0", "id": "preserve", "method": 42 }),
                &[],
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(malformed["error"]["code"], -32_600);
            assert_eq!(malformed["id"], "preserve");

            let (status, transport_invalid_id) = post(
                &router,
                json!({ "jsonrpc": "2.0", "id": {}, "method": "tools/list", "params": { "_meta": meta(MODERN_VERSION) } }),
                &[
                    ("mcp-protocol-version", MODERN_VERSION),
                    ("mcp-method", "tools/call"),
                ],
            )
            .await;
            assert_eq!(status, StatusCode::BAD_REQUEST);
            assert_eq!(transport_invalid_id["error"]["code"], -32_020);
            assert!(transport_invalid_id.get("id").is_none(), "transport errors must not echo unreadable modern IDs");

            let (status, notification) = post_optional(
                &router,
                json!({ "jsonrpc": "2.0", "method": "tools/list" }),
                &[],
            )
            .await;
            assert_eq!(status, StatusCode::ACCEPTED);
            assert!(notification.is_none(), "omitted ID remains a notification");

            let (status, batch) = post(
                &router,
                json!([
                    { "jsonrpc": "2.0", "id": "good", "method": "tools/list" },
                    { "jsonrpc": "2.0", "id": {}, "method": "tools/list" }
                ]),
                &[],
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            let batch = batch.as_array().expect("legacy read-only batch response");
            assert_eq!(batch.len(), 2);
            assert_eq!(batch[0]["id"], "good");
            assert!(batch[0].get("result").is_some());
            assert_eq!(batch[1]["error"]["code"], -32_600);
            assert!(batch[1]["id"].is_null(), "invalid batch member uses legacy null error ID");
            Ok(())
        },
    )
    .await
    .expect("run request-ID validation regression");
}

#[tokio::test]
async fn legacy_initialize_negotiates_only_supported_versions() {
    let temp = TempDir::new();
    runtime::run_with_bind(
        config_for(temp.path()),
        Arc::new(Observer),
        |_host, _port, router| async move {
            for (label, params, expected) in [
                (
                    "supported",
                    json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "test", "version": "1" } }),
                    Some("2025-06-18"),
                ),
                (
                    "unknown",
                    json!({ "protocolVersion": "2099-01-01", "capabilities": {}, "clientInfo": { "name": "test", "version": "1" } }),
                    Some("2025-06-18"),
                ),
                (
                    "modern-string",
                    json!({ "protocolVersion": MODERN_VERSION, "capabilities": {}, "clientInfo": { "name": "test", "version": "1" } }),
                    Some("2025-06-18"),
                ),
                (
                    "omitted",
                    json!({ "capabilities": {}, "clientInfo": { "name": "test", "version": "1" } }),
                    Some("2025-06-18"),
                ),
            ] {
                let (status, response) = post(
                    &router,
                    json!({ "jsonrpc": "2.0", "id": label, "method": "initialize", "params": params }),
                    &[],
                )
                .await;
                assert_eq!(status, StatusCode::OK, "{label}");
                assert_eq!(response["result"]["protocolVersion"], expected.unwrap());
            }
            let (status, invalid) = post(
                &router,
                json!({ "jsonrpc": "2.0", "id": "non-string", "method": "initialize", "params": { "protocolVersion": {}, "capabilities": {}, "clientInfo": { "name": "test", "version": "1" } } }),
                &[],
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(invalid["error"]["code"], -32_602);
            Ok(())
        },
    )
    .await
    .expect("run legacy version negotiation regression");
}

#[tokio::test]
async fn mcp_preflight_advertises_modern_request_headers() {
    let temp = TempDir::new();
    runtime::run_with_bind(
        config_for(temp.path()),
        Arc::new(Observer),
        |_host, _port, router| async move {
            let response = router
                .oneshot(
                    Request::builder()
                        .method("OPTIONS")
                        .uri("/mcp")
                        .body(Body::empty())
                        .expect("MCP preflight"),
                )
                .await
                .expect("MCP preflight response");
            assert_eq!(response.status(), StatusCode::NO_CONTENT);
            let allowed = response
                .headers()
                .get("access-control-allow-headers")
                .and_then(|value| value.to_str().ok())
                .expect("allowed request headers");
            for expected in ["mcp-protocol-version", "mcp-method", "mcp-name", "accept"] {
                assert!(
                    allowed.contains(expected),
                    "missing {expected} in {allowed}"
                );
            }
            Ok(())
        },
    )
    .await
    .expect("run production MCP preflight");
}

#[tokio::test]
async fn mcp_rejects_non_json_media_types_with_a_json_rpc_415_envelope() {
    let temp = TempDir::new();
    runtime::run_with_bind(
        config_for(temp.path()),
        Arc::new(Observer),
        |_host, _port, router| async move {
            let response = router
                .oneshot(
                    Request::post("/mcp")
                        .header("authorization", "Bearer owner-secret")
                        .header("content-type", "text/plain")
                        .body(Body::from(
                            json!({
                                "jsonrpc": "2.0",
                                "id": "wrong-media",
                                "method": "tools/list"
                            })
                            .to_string(),
                        ))
                        .expect("MCP request"),
                )
                .await
                .expect("MCP response");
            assert_eq!(response.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
            let body = serde_json::from_slice::<Value>(
                &to_bytes(response.into_body(), usize::MAX)
                    .await
                    .expect("MCP media rejection body"),
            )
            .expect("JSON-RPC media rejection");
            assert_eq!(body["jsonrpc"], "2.0");
            assert!(body["id"].is_null());
            assert_eq!(body["error"]["data"]["reason"], "unsupported_media_type");
            Ok(())
        },
    )
    .await
    .expect("run production MCP media-type rejection");
}

#[tokio::test]
async fn legacy_mcp_batches_are_read_only_and_reject_mixed_work_before_dispatch() {
    let temp = TempDir::new();
    runtime::run_with_bind(
        config_for(temp.path()),
        Arc::new(Observer),
        |_host, _port, router| async move {
            let (status, read_only) = post(
                &router,
                json!([
                    { "jsonrpc": "2.0", "id": "list", "method": "tools/list" },
                    { "jsonrpc": "2.0", "id": "ping", "method": "ping" }
                ]),
                &[],
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            assert!(read_only.is_array());

            let (status, mixed) = post(
                &router,
                json!([
                    { "jsonrpc": "2.0", "id": "list", "method": "tools/list" },
                    {
                        "jsonrpc": "2.0",
                        "id": "write",
                        "method": "tools/call",
                        "params": { "name": "submit_feedback", "arguments": {} }
                    }
                ]),
                &[],
            )
            .await;
            assert_eq!(status, StatusCode::BAD_REQUEST);
            assert_eq!(mixed["error"]["code"], -32_600);
            Ok(())
        },
    )
    .await
    .expect("run legacy batch admission");
}

#[tokio::test]
async fn mcp_metrics_emit_safe_success_failure_and_correlation_signals() {
    let temp = TempDir::new();
    runtime::run_with_bind(
        config_for(temp.path()),
        Arc::new(Observer),
        |_host, _port, router| async move {
            let response = router
                .clone()
                .oneshot(
                    Request::post("/mcp")
                        .header("authorization", "Bearer owner-secret")
                        .header("content-type", "application/json")
                        .body(Body::from(
                            json!({
                                "jsonrpc": "2.0",
                                "id": "legacy-list",
                                "method": "tools/list"
                            })
                            .to_string(),
                        ))
                        .expect("successful MCP request"),
                )
                .await
                .expect("successful MCP response");
            assert_eq!(response.status(), StatusCode::OK);
            let request_id = response
                .headers()
                .get("x-request-id")
                .and_then(|value| value.to_str().ok())
                .expect("opaque request id");
            assert!(request_id.starts_with("mcp_"));

            let unauthorized = router
                .clone()
                .oneshot(
                    Request::post("/mcp")
                        .header("authorization", "Bearer must-never-appear")
                        .header("content-type", "application/json")
                        .body(Body::from(
                            json!({
                                "jsonrpc": "2.0",
                                "id": "denied",
                                "method": "tools/list"
                            })
                            .to_string(),
                        ))
                        .expect("unauthorized MCP request"),
                )
                .await
                .expect("unauthorized MCP response");
            assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);
            assert!(unauthorized.headers().contains_key("x-request-id"));

            let metrics = router
                .oneshot(
                    Request::get("/metrics")
                        .body(Body::empty())
                        .expect("metrics request"),
                )
                .await
                .expect("metrics response");
            assert_eq!(metrics.status(), StatusCode::OK);
            assert!(
                metrics
                    .headers()
                    .get("cache-control")
                    .and_then(|value| value.to_str().ok())
                    .is_some_and(|value| value.contains("no-store"))
            );
            let body = String::from_utf8(
                to_bytes(metrics.into_body(), usize::MAX)
                    .await
                    .expect("metrics body")
                    .to_vec(),
            )
            .expect("UTF-8 metrics");
            assert!(body.contains(
                "operation=\"listing\",method=\"tools/list\",name=\"none\",outcome=\"success\""
            ));
            assert!(body.contains("outcome=\"authentication_failure\""));
            assert!(!body.contains("must-never-appear"));
            assert!(!body.contains("owner-secret"));
            assert!(!body.contains("legacy-list"));
            Ok(())
        },
    )
    .await
    .expect("run production MCP metrics");
}

#[tokio::test]
async fn durable_preview_tasks_recover_after_restart_and_enforce_ownership() {
    let temp = TempDir::new();
    let artifact_id = Arc::new(Mutex::new(None::<String>));
    let captured = Arc::clone(&artifact_id);
    runtime::run_with_bind(
        config_for(temp.path()),
        Arc::new(Observer),
        move |_host, _port, router| async move {
            let (_, published) = post(
                &router,
                json!({
                    "jsonrpc": "2.0",
                    "id": "publish-for-task",
                    "method": "tools/call",
                    "params": {
                        "name": "publish_artifact",
                        "arguments": { "html": "<h1>Durable preview</h1>" }
                    }
                }),
                &[],
            )
            .await;
            *captured.lock().expect("artifact id lock") = published["result"]["structuredContent"]
                ["id"]
                .as_str()
                .map(ToOwned::to_owned);
            Ok(())
        },
    )
    .await
    .expect("publish before restart");

    let artifact_id = artifact_id
        .lock()
        .expect("artifact id lock")
        .clone()
        .expect("published artifact id");
    let store = artifact_mcp::mcp::tasks::PreviewTaskStore::new(temp.path());
    let task = store
        .create(
            ArtifactId::from(artifact_id.as_str()),
            &PublisherIdentity {
                client_id: ClientId::from("publisher"),
                org: OrgId::from("acme"),
                label: "Publisher".to_owned(),
                role: artifact_mcp::model::Role::Author,
                scopes: None,
            },
        )
        .await
        .expect("durable task before restart");
    drop(store);

    let renderer = super::u16_support::StubRenderer::rendering(super::u16_support::sample_png());
    let mut config = config_for(temp.path());
    config.preview = renderer.config();
    // This recovery test permits 200 bounded polls on a slower CI worker.
    config.ingress.mcp_per_window = 256;
    config.ingress.reads_per_window = 256;
    let task_id = task.task_id.clone();
    runtime::run_with_bind(
        config,
        Arc::new(Observer),
        move |_host, _port, router| async move {
            let mut completed = None;
            for sequence in 0..200_u64 {
                let (status, response) = post(
                    &router,
                    json!({
                        "jsonrpc": "2.0",
                        "id": format!("poll-{sequence}"),
                        "method": "tasks/get",
                        "params": {
                            "taskId": task_id,
                            "_meta": tasks_meta(MODERN_VERSION)
                        }
                    }),
                    &[
                        ("mcp-protocol-version", MODERN_VERSION),
                        ("mcp-method", "tasks/get"),
                        ("mcp-name", task_id.as_str()),
                    ],
                )
                .await;
                assert_eq!(status, StatusCode::OK);
                if response["result"]["status"] == "completed" {
                    completed = Some(response);
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(25)).await;
            }
            let completed = completed.expect("recovered task completed");
            assert_eq!(
                completed["result"]["result"]["structuredContent"]["regenerated"],
                true
            );
            assert_eq!(
                completed["result"]["_meta"]["com.agentshelf.artifact-mcp/progress"],
                json!({ "current": 2, "total": 2 })
            );
            let (_, updated) = post(
                &router,
                json!({
                    "jsonrpc": "2.0",
                    "id": "update-task",
                    "method": "tasks/update",
                    "params": {
                        "taskId": task_id,
                        "inputResponses": {},
                        "_meta": tasks_meta(MODERN_VERSION)
                    }
                }),
                &[
                    ("mcp-protocol-version", MODERN_VERSION),
                    ("mcp-method", "tasks/update"),
                    ("mcp-name", task_id.as_str()),
                ],
            )
            .await;
            assert_eq!(updated["result"]["resultType"], "complete");

            let (_, created) = post(
                &router,
                json!({
                    "jsonrpc": "2.0",
                    "id": "create-task",
                    "method": "tools/call",
                    "params": {
                        "name": "regenerate_artifact_preview",
                        "arguments": { "id": artifact_id },
                        "_meta": tasks_meta(MODERN_VERSION)
                    }
                }),
                &[
                    ("mcp-protocol-version", MODERN_VERSION),
                    ("mcp-method", "tools/call"),
                    ("mcp-name", "regenerate_artifact_preview"),
                ],
            )
            .await;
            assert_eq!(created["result"]["resultType"], "task");
            assert_eq!(created["result"]["status"], "working");

            let (_, foreign) = post_as(
                &router,
                "foreign-secret",
                json!({
                    "jsonrpc": "2.0",
                    "id": "foreign-cancel",
                    "method": "tasks/cancel",
                    "params": {
                        "taskId": task_id,
                        "_meta": tasks_meta(MODERN_VERSION)
                    }
                }),
                &[
                    ("mcp-protocol-version", MODERN_VERSION),
                    ("mcp-method", "tasks/cancel"),
                    ("mcp-name", task_id.as_str()),
                ],
            )
            .await;
            assert_eq!(foreign["error"]["code"], -32_602);
            assert!(
                foreign["error"]["message"]
                    .as_str()
                    .is_some_and(|message| message.contains("Unknown task"))
            );

            let (_, foreign_regeneration) = post_as(
                &router,
                "foreign-secret",
                json!({
                    "jsonrpc": "2.0",
                    "id": "foreign-regenerate",
                    "method": "tools/call",
                    "params": {
                        "name": "regenerate_artifact_preview",
                        "arguments": { "id": artifact_id },
                        "_meta": tasks_meta(MODERN_VERSION)
                    }
                }),
                &[
                    ("mcp-protocol-version", MODERN_VERSION),
                    ("mcp-method", "tools/call"),
                    ("mcp-name", "regenerate_artifact_preview"),
                ],
            )
            .await;
            assert_eq!(foreign_regeneration["result"]["isError"], true);
            assert_eq!(
                foreign_regeneration["result"]["content"][0]["text"],
                format!("Unknown artifact: {artifact_id}")
            );
            Ok(())
        },
    )
    .await
    .expect("recover durable preview task after restart");
}

async fn modern_starter_http(
    router: &Router,
    key: &str,
    method: &str,
    mut params: Value,
) -> (StatusCode, Value) {
    let mut headers = vec![
        ("mcp-protocol-version", MODERN_VERSION),
        ("mcp-method", method),
    ];
    let name = if method == "resources/read" {
        params["uri"].as_str()
    } else {
        params["name"].as_str()
    }
    .map(ToOwned::to_owned);
    if let Some(name) = name.as_deref() {
        headers.push(("mcp-name", name));
    }
    params["_meta"] = meta(MODERN_VERSION);
    post_as(
        router,
        key,
        json!({"jsonrpc": "2.0", "id": "starter", "method": method, "params": params}),
        &headers,
    )
    .await
}

async fn modern_starter_request(router: &Router, key: &str, method: &str, params: Value) -> Value {
    let (status, response) = modern_starter_http(router, key, method, params).await;
    assert_eq!(status, StatusCode::OK, "{response}");
    response
}

async fn starter_tool(router: &Router, name: &str, arguments: Value) -> Value {
    modern_starter_request(
        router,
        "owner-secret",
        "tools/call",
        json!({"name": name, "arguments": arguments}),
    )
    .await
}

#[tokio::test]
async fn modern_starters_validate_authenticated_requests_and_preserve_legacy_rejection() {
    let temp = TempDir::new();
    runtime::run_with_bind(
        config_for(temp.path()),
        Arc::new(Observer),
        |_host, _port, router| async move {
            let (status, _) = modern_starter_http(
                &router,
                "invalid-test-token",
                "tools/call",
                json!({"name": "list_starters"}),
            )
            .await;
            assert_eq!(status, StatusCode::UNAUTHORIZED);
            for (name, args, expected) in [
                (
                    "list_starters",
                    json!({"kind": "documents"}),
                    "kind must be document or tool",
                ),
                (
                    "list_starters",
                    json!({"uses": ["bundle"]}),
                    "uses must be a string",
                ),
                (
                    "list_starters",
                    json!({"uses": "unknown-feature"}),
                    "uses must be a known starter capability",
                ),
                (
                    "list_starters",
                    json!({"org": "other"}),
                    "org is not allowed",
                ),
                ("read_starter", json!({}), "slug is required"),
                (
                    "read_starter",
                    json!({"slug": "org:decision-brief"}),
                    "Invalid built-in starter slug",
                ),
                (
                    "read_starter",
                    json!({"slug": "decision-brief", "path": "../manifest.json"}),
                    "Invalid starter bundle path",
                ),
                (
                    "read_starter",
                    json!({"slug": "decision-brief", "offset": -1}),
                    "offset must be a non-negative integer",
                ),
                (
                    "read_starter",
                    json!({"slug": "decision-brief", "limit": 0}),
                    "limit must be a positive integer",
                ),
                (
                    "read_starter",
                    json!({"slug": "decision-brief", "limit": 9_007_199_254_740_992_u64}),
                    "limit must be a positive integer",
                ),
            ] {
                let response = starter_tool(&router, name, args).await;
                assert_eq!(response["error"]["code"], -32602, "{response}");
                assert!(
                    response["error"]["message"]
                        .as_str()
                        .expect("message")
                        .contains(expected)
                );
            }
            let response =
                starter_tool(&router, "read_starter", json!({"slug": "no-such-starter"})).await;
            assert_eq!(response["result"]["isError"], true);
            assert_eq!(
                response["result"]["content"][0]["text"],
                "Unknown starter: no-such-starter"
            );
            for (uri, expected) in [
                (
                    "starter://org:decision-brief",
                    "Invalid starter resource URI",
                ),
                (
                    "starter://decision-brief/../index.html",
                    "Invalid starter resource URI",
                ),
                (
                    "starter://no-such-starter",
                    "Unknown starter: no-such-starter",
                ),
            ] {
                let response = modern_starter_request(
                    &router,
                    "owner-secret",
                    "resources/read",
                    json!({"uri": uri}),
                )
                .await;
                assert_eq!(response["error"]["code"], -32602);
                assert!(
                    response["error"]["message"]
                        .as_str()
                        .expect("message")
                        .contains(expected)
                );
            }

            let (status, legacy_call) = post_as(
                &router,
                "foreign-secret",
                json!({
                    "jsonrpc": "2.0", "id": "legacy-tool", "method": "tools/call",
                    "params": {"name": "list_starters"}
                }),
                &[],
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(legacy_call["error"]["code"], -32602);
            assert!(
                legacy_call["error"]["message"]
                    .as_str()
                    .unwrap()
                    .contains("Unknown tool: list_starters")
            );
            let (status, legacy_batch) = post(
                &router,
                json!([{
                    "jsonrpc": "2.0", "id": "legacy-batch", "method": "tools/call",
                    "params": {"name": "read_starter", "arguments": {"slug": "decision-brief"}}
                }]),
                &[],
            )
            .await;
            assert_eq!(status, StatusCode::BAD_REQUEST);
            assert_eq!(
                legacy_batch["error"]["message"],
                "Legacy batches may contain read-only requests only"
            );
            let (_, legacy_resource) = post(
                &router,
                json!({
                    "jsonrpc": "2.0", "id": "legacy-resource", "method": "resources/read",
                    "params": {"uri": "starter://decision-brief"}
                }),
                &[],
            )
            .await;
            assert_eq!(legacy_resource["error"]["code"], -32601);
            Ok(())
        },
    )
    .await
    .expect("run starter admission tests");
}

#[tokio::test]
async fn modern_starters_serve_packaged_manifests_and_sources_in_catalog_order() {
    use artifact_mcp::starters::builtin_catalog;

    let temp = TempDir::new();
    let mut config = config_for(temp.path());
    config.ingress.mutations_per_window = 64;
    runtime::run_with_bind(
        config, Arc::new(Observer), |_host, _port, router| async move {
            let (_, published) = post(
                &router, json!({
                    "jsonrpc": "2.0", "id": "resource-order", "method": "tools/call",
                    "params": {"name": "publish_artifact", "arguments": {"html": "<p>Private artifact</p>"}}
                }), &[],
            ).await;
            let id = published["result"]["structuredContent"]["id"].as_str().expect("artifact ID");
            let artifact_uri = format!("artifact://{id}");
            let catalog = builtin_catalog();
            let expected = catalog.list(None, None).collect::<Vec<_>>();
            let list = starter_tool(&router, "list_starters", json!({})).await;
            let payload = &list["result"]["structuredContent"];
            assert_eq!(payload["count"], expected.len());
            assert_eq!(payload["starters"], json!(expected));
            let text = list["result"]["content"][0]["text"].as_str().expect("manifest JSON text");
            assert_eq!(serde_json::from_str::<Value>(text).unwrap(), *payload);

            let uris = expected.iter().map(|manifest| format!("starter://{}", manifest.slug))
                .collect::<Vec<_>>();
            for (key, first) in [("owner-secret", Some(&artifact_uri)), ("foreign-secret", None)] {
                let response = modern_starter_request(&router, key, "resources/list", json!({})).await;
                assert_eq!(response["result"]["cacheScope"], "private");
                let resources = response["result"]["resources"].as_array().expect("resources");
                let actual = resources.iter().map(|resource| resource["uri"].as_str().unwrap())
                    .collect::<Vec<_>>();
                let expected = first.into_iter().chain(&uris).map(String::as_str).collect::<Vec<_>>();
                assert_eq!(actual, expected);
            }
            let resources = modern_starter_request(
                &router, "owner-secret", "resources/templates/list", json!({}),
            ).await;
            assert!(resources["result"]["resourceTemplates"].as_array().expect("templates")
                .iter().any(|template| template["uriTemplate"] == "starter://{slug}"));

            for entry in catalog.entries(None, None) {
                let manifest = entry.manifest();
                let slug = &manifest.slug;
                let response = starter_tool(&router, "read_starter", json!({"slug": slug})).await;
                let read = &response["result"]["structuredContent"];
                let response = modern_starter_request(
                    &router, "owner-secret", "resources/read",
                    json!({"uri": format!("starter://{slug}")}),
                ).await;
                let resource = &response["result"]["contents"][0];
                assert_eq!(read["slug"], *slug);
                assert_eq!(read["is_bundle"], entry.is_bundle());
                let file = entry.entry_file();
                if entry.is_bundle() {
                    let inventory: Value = serde_json::from_str(resource["text"].as_str().unwrap())
                        .expect("bundle resource inventory");
                    assert_eq!(inventory["files"], read["files"]);
                    assert_eq!(inventory["entry"], file.path);
                    let response = starter_tool(&router, "read_starter", json!({
                        "slug": slug, "path": file.path, "limit": 16
                    })).await;
                    let read = &response["result"]["structuredContent"];
                    assert_eq!(read["path"], file.path);
                    assert_eq!(read["bytes_total"], file.content.len());
                    assert!(read["bytes_returned"].as_u64().is_some_and(|bytes| bytes <= 16));
                } else {
                    assert_eq!(resource["text"], file.content);
                    assert_eq!(read["bytes_total"], file.content.len());
                    assert!(file.content.starts_with(read["content"].as_str().unwrap()));
                }
            }
            for (kind, uses) in [
                ("document", "listen"),
                ("tool", "viewer-state-org"),
                ("tool", "csv-export"),
                ("tool", "download-bridge"),
            ] {
                let response = starter_tool(&router, "list_starters", json!({"kind": kind, "uses": uses})).await;
                let matching = expected.iter().filter(|manifest| {
                    manifest.kind.as_str() == kind
                        && manifest.uses.iter().any(|capability| capability.as_str() == uses)
                }).collect::<Vec<_>>();
                let payload = &response["result"]["structuredContent"];
                assert_eq!(payload["count"], matching.len(), "{kind} with {uses}");
                assert_eq!(payload["starters"], json!(matching), "{kind} with {uses}");
            }
            Ok(())
        },
    ).await.expect("run starter catalog route");
}

#[tokio::test]
async fn starter_tools_and_resources_require_oauth_read_scope() {
    use super::u05_support::{KID_CURRENT, jwks, signed};
    use artifact_mcp::security::oauth::{SCOPE_PUBLISH, SCOPE_READ};

    let temp = TempDir::new();
    let mut config = config_for(temp.path());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind fixture JWKS");
    config.oauth.jwks_url = format!("http://{}/jwks", listener.local_addr().unwrap());
    config.oauth.allow_loopback_http = true;
    let router = Router::new().route(
        "/jwks",
        axum::routing::get(|| async { axum::Json(jwks(&[KID_CURRENT])) }),
    );
    let jwks_server = tokio::spawn(async { axum::serve(listener, router).await });
    let now = std::time::UNIX_EPOCH
        .elapsed()
        .expect("current Unix time")
        .as_secs();
    let issue_token = |scope| {
        signed(
            json!({"alg": "RS256", "kid": KID_CURRENT, "typ": "at+jwt"}),
            json!({
                "iss": config.oauth.issuer, "aud": config.oauth.audience,
                "client_id": "starter-test-client", "org": "acme", "role": "author",
                "scope": scope, "iat": now, "exp": now + 600
            }),
            KID_CURRENT,
        )
    };
    let read_token = issue_token(SCOPE_READ);
    let publish_token = issue_token(SCOPE_PUBLISH);
    let result = runtime::run_with_bind(
        config,
        Arc::new(Observer),
        |_host, _port, router| async move {
            for (method, params) in [
                ("tools/call", json!({"name": "list_starters"})),
                (
                    "tools/call",
                    json!({"name": "read_starter", "arguments": {"slug": "no-such-starter"}}),
                ),
                ("resources/list", json!({})),
                (
                    "resources/read",
                    json!({"uri": "starter://no-such-starter"}),
                ),
                ("resources/templates/list", json!({})),
            ] {
                let (status, denied) =
                    modern_starter_http(&router, &publish_token, method, params.clone()).await;
                assert_eq!(status, StatusCode::FORBIDDEN, "{denied}");
                assert_eq!(denied["error"]["data"]["requiredScope"], SCOPE_READ);

                let (status, accepted) =
                    modern_starter_http(&router, &read_token, method, params).await;
                assert_eq!(status, StatusCode::OK, "{accepted}");
                if method == "resources/read" {
                    assert!(
                        accepted["error"]["message"]
                            .as_str()
                            .unwrap()
                            .contains("Unknown starter")
                    );
                } else {
                    assert_eq!(accepted["result"]["resultType"], "complete", "{accepted}");
                }
            }
            Ok(())
        },
    )
    .await;
    jwks_server.abort();
    assert!(jwks_server.await.unwrap_err().is_cancelled());
    result.expect("run scoped starter requests");
}
