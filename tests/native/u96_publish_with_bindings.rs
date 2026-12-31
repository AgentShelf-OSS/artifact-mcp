//! Issue #70 part 3 through the real MCP route: `publish_artifact`,
//! `publish_bundle` and `update_artifact` accept an optional `bindings`
//! manifest that is applied together with the content, or not at all.
//! Without `bindings` the replies are exactly the old ones.

use super::u20_runtime::runtime;
use artifact_mcp::config::{AppConfig, Secret, SeedKeys};
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use std::sync::Arc;
use tower::ServiceExt;

const ACME: &str = "acme-secret";
const BETA: &str = "beta-secret";
const ADMIN: &str = "admin-secret";
const ADMIN_EMAIL: &str = "admin@acme.test";

const BIND_A: &str =
    r#"{"reviews": {"source": "push", "operations": ["status"], "subscriptions": ["events"]}}"#;
const BIND_B: &str = r#"{"reviews": {"source": "push", "operations": ["status", "ping"], "subscriptions": ["events"]}}"#;

struct Observer;
impl runtime::StartupObserver for Observer {
    fn stage(&self, _: runtime::StartupStage) {}
}

fn config_for(data_dir: std::path::PathBuf) -> AppConfig {
    let mut config = AppConfig {
        data_dir,
        audit_ledger_hmac_key: Some(Secret::new("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=")),
        public_base_url: "http://conformance.test".to_owned(),
        seed_keys: SeedKeys::parse(
            "publisher:acme:acme-secret,other:beta:beta-secret,administrator:admin:admin-secret",
        ),
        ..AppConfig::defaults()
    };
    config.access.trust_headers = true;
    config.access.header_trust_allow_insecure = true;
    config
        .access
        .domain_orgs
        .insert("acme.test".into(), "acme".into());
    config.access.admin_emails.insert(ADMIN_EMAIL.to_owned());
    config
}

async fn mcp(app: &Router, key: &str, request_id: u64, name: &str, arguments: Value) -> Value {
    let response = app
        .clone()
        .oneshot(
            Request::post("/mcp")
                .header("authorization", format!("Bearer {key}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "jsonrpc": "2.0",
                        "id": request_id,
                        "method": "tools/call",
                        "params": { "name": name, "arguments": arguments }
                    })
                    .to_string(),
                ))
                .expect("MCP request"),
        )
        .await
        .expect("MCP response");
    assert_eq!(response.status(), StatusCode::OK, "{name}");
    serde_json::from_slice(&to_bytes(response.into_body(), usize::MAX).await.unwrap())
        .expect("MCP JSON response")
}

fn bind_a() -> Value {
    serde_json::from_str::<Value>(BIND_A).unwrap()
}

fn bind_b() -> Value {
    serde_json::from_str::<Value>(BIND_B).unwrap()
}

fn structured(reply: &Value) -> &Value {
    &reply["result"]["structuredContent"]
}

fn error_text(reply: &Value) -> String {
    // Tool errors carry their text in the content block; argument-schema
    // errors carry it in the JSON-RPC error message instead.
    reply["result"]["content"][0]["text"]
        .as_str()
        .or_else(|| reply["error"]["message"].as_str())
        .unwrap_or_default()
        .to_owned()
}

fn assert_error(reply: &Value, expected: &str) {
    assert_eq!(error_text(reply), expected, "{reply}");
}

async fn create_org(app: &Router, name: &str) {
    let response = app
        .clone()
        .oneshot(
            Request::post("/settings/orgs")
                .header("cf-access-authenticated-user-email", ADMIN_EMAIL)
                .header("x-artifact-mutation", "1")
                .header("sec-fetch-site", "same-origin")
                .header("content-type", "application/json")
                .body(Body::from(json!({ "name": name }).to_string()))
                .expect("create-org request"),
        )
        .await
        .expect("create-org response");
    assert_eq!(response.status(), StatusCode::OK);
}

async fn create_source(app: &Router, org: &str, id: &str) {
    let response = app
        .clone()
        .oneshot(
            Request::post("/settings/data-sources")
                .header("cf-access-authenticated-user-email", ADMIN_EMAIL)
                .header("x-artifact-mutation", "1")
                .header("sec-fetch-site", "same-origin")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"definition": {
                        "id": id, "org": org, "kind": "push",
                        "operations": { "status": {"key": "status"}, "ping": {"key": "ping"} },
                        "subscriptions": { "events": { "transport": "push" } }
                    }})
                    .to_string(),
                ))
                .expect("create source request"),
        )
        .await
        .expect("create source response");
    assert_eq!(response.status(), StatusCode::CREATED);
}

async fn stored_bindings(app: &Router, key: &str, id: &str) -> Value {
    let reply = mcp(app, key, 900, "get_data_bindings", json!({ "id": id })).await;
    structured(&reply)["bindings"].clone()
}

async fn publish(
    app: &Router,
    key: &str,
    request_id: u64,
    title: &str,
    html: &str,
    bindings: Option<Value>,
) -> Value {
    let mut arguments = json!({ "html": html, "title": title });
    if let Some(bindings) = bindings {
        arguments["bindings"] = bindings;
    }
    mcp(app, key, request_id, "publish_artifact", arguments).await
}

#[tokio::test]
async fn publish_with_bindings_applies_them_and_reports_them() {
    let dir = super::u03_support::TempDataDir::new("publish-with-bindings-new");
    runtime::run_with_bind(
        config_for(dir.path().to_owned()),
        Arc::new(Observer),
        |_host, _port, app| async move {
            create_source(&app, "acme", "push").await;
            let reply = publish(&app, ACME, 1, "Bound", "<h1>bound</h1>", Some(bind_a())).await;
            let result = structured(&reply);
            let id = result["id"].as_str().expect("published id").to_owned();
            assert_eq!(
                result["bindings"],
                bind_a(),
                "the reply reports the manifest as set_data_bindings would: {reply}"
            );
            assert_eq!(stored_bindings(&app, ACME, &id).await, bind_a());
            Ok(())
        },
    )
    .await
    .expect("runtime");
}

#[tokio::test]
async fn publish_without_bindings_answers_exactly_as_before() {
    let dir = super::u03_support::TempDataDir::new("publish-with-bindings-plain");
    runtime::run_with_bind(
        config_for(dir.path().to_owned()),
        Arc::new(Observer),
        |_host, _port, app| async move {
            let reply = publish(&app, ACME, 1, "Plain", "<h1>plain</h1>", None).await;
            assert!(
                structured(&reply).get("bindings").is_none(),
                "no bindings argument means no bindings field: {reply}"
            );
            let id = structured(&reply)["id"].as_str().unwrap().to_owned();
            assert_eq!(stored_bindings(&app, ACME, &id).await, json!({}));
            Ok(())
        },
    )
    .await
    .expect("runtime");
}

#[tokio::test]
async fn publish_with_empty_bindings_clears_and_reports_an_empty_manifest() {
    let dir = super::u03_support::TempDataDir::new("publish-with-bindings-empty");
    runtime::run_with_bind(
        config_for(dir.path().to_owned()),
        Arc::new(Observer),
        |_host, _port, app| async move {
            create_source(&app, "acme", "push").await;
            let first = publish(&app, ACME, 1, "Empty", "<h1>one</h1>", Some(bind_a())).await;
            let id = structured(&first)["id"].as_str().unwrap().to_owned();
            let reply = mcp(
                &app,
                ACME,
                2,
                "update_artifact",
                json!({ "id": id, "bindings": {} }),
            )
            .await;
            assert_eq!(structured(&reply)["bindings"], json!({}), "{reply}");
            assert_eq!(structured(&reply)["revision"], 1, "no new revision");
            assert_eq!(stored_bindings(&app, ACME, &id).await, json!({}));
            Ok(())
        },
    )
    .await
    .expect("runtime");
}

#[tokio::test]
async fn keyed_publish_creates_then_updates_with_bindings() {
    let dir = super::u03_support::TempDataDir::new("publish-with-bindings-keyed");
    runtime::run_with_bind(
        config_for(dir.path().to_owned()),
        Arc::new(Observer),
        |_host, _port, app| async move {
            create_source(&app, "acme", "push").await;
            let first = mcp(
                &app,
                ACME,
                1,
                "publish_artifact",
                json!({ "html": "<h1>one</h1>", "title": "Keyed", "artifact_key": "dash-1",
                        "bindings": bind_a() }),
            )
            .await;
            assert_eq!(structured(&first)["bindings"], bind_a());
            assert_eq!(structured(&first)["revision"], 1);
            let id = structured(&first)["id"].as_str().unwrap().to_owned();

            // The same call again updates instead of failing on the taken key.
            let second = mcp(
                &app,
                ACME,
                2,
                "publish_artifact",
                json!({ "html": "<h1>two</h1>", "title": "Keyed", "artifact_key": "dash-1",
                        "bindings": bind_b() }),
            )
            .await;
            assert_eq!(structured(&second)["id"], id);
            assert_eq!(structured(&second)["bindings"], bind_b());
            assert_eq!(structured(&second)["revision"], 2);
            assert_eq!(stored_bindings(&app, ACME, &id).await, bind_b());
            Ok(())
        },
    )
    .await
    .expect("runtime");
}

#[tokio::test]
async fn keyed_publish_on_an_existing_plain_artifact_applies_bindings() {
    let dir = super::u03_support::TempDataDir::new("publish-with-bindings-keyed-existing");
    runtime::run_with_bind(
        config_for(dir.path().to_owned()),
        Arc::new(Observer),
        |_host, _port, app| async move {
            create_source(&app, "acme", "push").await;
            let first = mcp(
                &app,
                ACME,
                1,
                "publish_artifact",
                json!({ "html": "<h1>plain</h1>", "title": "Keyed", "artifact_key": "dash-2" }),
            )
            .await;
            assert!(structured(&first).get("bindings").is_none());
            let id = structured(&first)["id"].as_str().unwrap().to_owned();

            let second = mcp(
                &app,
                ACME,
                2,
                "publish_artifact",
                json!({ "html": "<h1>bound</h1>", "title": "Keyed", "artifact_key": "dash-2",
                        "bindings": bind_a() }),
            )
            .await;
            assert_eq!(structured(&second)["id"], id);
            assert_eq!(structured(&second)["revision"], 2);
            assert_eq!(stored_bindings(&app, ACME, &id).await, bind_a());
            Ok(())
        },
    )
    .await
    .expect("runtime");
}

#[tokio::test]
async fn update_with_bindings_changes_content_and_manifest_together() {
    let dir = super::u03_support::TempDataDir::new("publish-with-bindings-update");
    runtime::run_with_bind(
        config_for(dir.path().to_owned()),
        Arc::new(Observer),
        |_host, _port, app| async move {
            create_source(&app, "acme", "push").await;
            let first = publish(&app, ACME, 1, "Updatable", "<h1>one</h1>", Some(bind_a())).await;
            let id = structured(&first)["id"].as_str().unwrap().to_owned();

            let reply = mcp(
                &app,
                ACME,
                2,
                "update_artifact",
                json!({ "id": id, "html": "<h1>two</h1>",
                        "bindings": bind_b() }),
            )
            .await;
            assert_eq!(structured(&reply)["revision"], 2);
            assert_eq!(structured(&reply)["bindings"], bind_b());
            assert_eq!(stored_bindings(&app, ACME, &id).await, bind_b());

            // Without `bindings` the reply has no bindings field and the manifest stays.
            let plain = mcp(
                &app,
                ACME,
                3,
                "update_artifact",
                json!({ "id": id, "html": "<h1>three</h1>" }),
            )
            .await;
            assert!(structured(&plain).get("bindings").is_none(), "{plain}");
            assert_eq!(structured(&plain)["revision"], 3);
            assert_eq!(stored_bindings(&app, ACME, &id).await, bind_b());
            Ok(())
        },
    )
    .await
    .expect("runtime");
}

#[tokio::test]
async fn update_with_bindings_only_makes_no_new_revision() {
    let dir = super::u03_support::TempDataDir::new("publish-with-bindings-only");
    runtime::run_with_bind(
        config_for(dir.path().to_owned()),
        Arc::new(Observer),
        |_host, _port, app| async move {
            create_source(&app, "acme", "push").await;
            let first = publish(
                &app,
                ACME,
                1,
                "BindingsOnly",
                "<h1>same</h1>",
                Some(bind_a()),
            )
            .await;
            let id = structured(&first)["id"].as_str().unwrap().to_owned();

            let reply = mcp(
                &app,
                ACME,
                2,
                "update_artifact",
                json!({ "id": id, "bindings": bind_b() }),
            )
            .await;
            assert_eq!(
                structured(&reply)["revision"],
                1,
                "bindings only, no revision: {reply}"
            );
            assert_eq!(structured(&reply)["bindings"], bind_b());
            assert_eq!(stored_bindings(&app, ACME, &id).await, bind_b());

            // The same HTML with different bindings also makes no new revision.
            let same_html = mcp(
                &app,
                ACME,
                3,
                "update_artifact",
                json!({ "id": id, "html": "<h1>same</h1>",
                        "bindings": bind_a() }),
            )
            .await;
            assert_eq!(structured(&same_html)["revision"], 1);
            assert_eq!(stored_bindings(&app, ACME, &id).await, bind_a());

            // Other HTML with the same bindings makes a new revision and keeps the manifest.
            let new_html = mcp(
                &app,
                ACME,
                4,
                "update_artifact",
                json!({ "id": id, "html": "<h1>changed</h1>",
                        "bindings": bind_a() }),
            )
            .await;
            assert_eq!(structured(&new_html)["revision"], 2);
            assert_eq!(stored_bindings(&app, ACME, &id).await, bind_a());
            Ok(())
        },
    )
    .await
    .expect("runtime");
}

#[tokio::test]
async fn bundle_with_bindings_applies_them() {
    let dir = super::u03_support::TempDataDir::new("publish-with-bindings-bundle");
    runtime::run_with_bind(
        config_for(dir.path().to_owned()),
        Arc::new(Observer),
        |_host, _port, app| async move {
            create_source(&app, "acme", "push").await;
            let reply = mcp(
                &app,
                ACME,
                1,
                "publish_bundle",
                json!({ "title": "Bundle", "entry": "index.html",
                        "files": { "index.html": "<h1>bundle</h1>", "app.js": "console.log(1)" },
                        "bindings": bind_a() }),
            )
            .await;
            let id = structured(&reply)["id"]
                .as_str()
                .expect("bundle id")
                .to_owned();
            assert_eq!(structured(&reply)["bindings"], bind_a());
            assert_eq!(stored_bindings(&app, ACME, &id).await, bind_a());
            Ok(())
        },
    )
    .await
    .expect("runtime");
}

#[tokio::test]
async fn unknown_source_publishes_nothing_and_changes_nothing() {
    let dir = super::u03_support::TempDataDir::new("publish-with-bindings-unknown-source");
    runtime::run_with_bind(
        config_for(dir.path().to_owned()),
        Arc::new(Observer),
        |_host, _port, app| async move {
            create_source(&app, "acme", "push").await;
            let bad = json!({ "reviews": { "source": "missing", "operations": ["status"] } });
            let reply = mcp(
                &app,
                ACME,
                1,
                "publish_artifact",
                json!({ "html": "<h1>no</h1>", "title": "Unknown", "artifact_key": "unknown-1",
                        "bindings": bad }),
            )
            .await;
            assert_error(&reply, "bad_params");

            // The key was not taken: the same key publishes cleanly without bindings.
            let retry = mcp(
                &app,
                ACME,
                2,
                "publish_artifact",
                json!({ "html": "<h1>yes</h1>", "title": "Unknown", "artifact_key": "unknown-1" }),
            )
            .await;
            let id = structured(&retry)["id"].as_str().unwrap().to_owned();
            assert_eq!(stored_bindings(&app, ACME, &id).await, json!({}));

            // A failed update with bindings leaves content, manifest and revision as they were.
            let bound = mcp(
                &app,
                ACME,
                3,
                "update_artifact",
                json!({ "id": id, "bindings": bind_a() }),
            )
            .await;
            assert_eq!(structured(&bound)["revision"], 1);
            let failed = mcp(
                &app,
                ACME,
                4,
                "update_artifact",
                json!({ "id": id, "html": "<h1>bad</h1>", "bindings": bad }),
            )
            .await;
            assert_error(&failed, "bad_params");
            assert_eq!(stored_bindings(&app, ACME, &id).await, bind_a());
            let after = mcp(
                &app,
                ACME,
                5,
                "update_artifact",
                json!({ "id": id, "html": "<h1>good</h1>" }),
            )
            .await;
            assert_eq!(
                structured(&after)["revision"],
                2,
                "the failed update made no revision"
            );
            Ok(())
        },
    )
    .await
    .expect("runtime");
}

#[tokio::test]
async fn source_of_another_organization_is_refused() {
    let dir = super::u03_support::TempDataDir::new("publish-with-bindings-foreign-source");
    runtime::run_with_bind(
        config_for(dir.path().to_owned()),
        Arc::new(Observer),
        |_host, _port, app| async move {
            create_org(&app, "beta").await;
            create_source(&app, "beta", "push").await;
            let reply = publish(&app, ACME, 1, "Foreign", "<h1>no</h1>", Some(bind_a())).await;
            assert_error(&reply, "bad_params");
            Ok(())
        },
    )
    .await
    .expect("runtime");
}

#[tokio::test]
async fn operation_the_source_does_not_have_is_refused() {
    let dir = super::u03_support::TempDataDir::new("publish-with-bindings-bad-operation");
    runtime::run_with_bind(
        config_for(dir.path().to_owned()),
        Arc::new(Observer),
        |_host, _port, app| async move {
            create_source(&app, "acme", "push").await;
            let reply = publish(
                &app,
                ACME,
                1,
                "BadOp",
                "<h1>no</h1>",
                Some(json!({ "reviews": { "source": "push", "operations": ["merge_pr"] } })),
            )
            .await;
            assert_error(&reply, "bad_params");
            Ok(())
        },
    )
    .await
    .expect("runtime");
}

#[tokio::test]
async fn a_caller_without_permission_gets_the_old_denial_and_changes_nothing() {
    let dir = super::u03_support::TempDataDir::new("publish-with-bindings-no-permission");
    runtime::run_with_bind(
        config_for(dir.path().to_owned()),
        Arc::new(Observer),
        |_host, _port, app| async move {
            create_source(&app, "acme", "push").await;
            let first = publish(&app, ACME, 1, "Private", "<h1>mine</h1>", Some(bind_a())).await;
            let id = structured(&first)["id"].as_str().unwrap().to_owned();

            let reply = mcp(
                &app,
                BETA,
                2,
                "update_artifact",
                json!({ "id": id, "html": "<h1>stolen</h1>",
                        "bindings": bind_b() }),
            )
            .await;
            // The old denial for a caller in another organization: the
            // artifact's existence is not revealed, and nothing about the
            // bindings is said either.
            assert_error(&reply, &format!("Unknown artifact: {id}"));
            assert!(
                !error_text(&reply).contains("binding"),
                "the denial says nothing about bindings: {}",
                error_text(&reply)
            );
            assert_eq!(stored_bindings(&app, ACME, &id).await, bind_a());
            let after = mcp(
                &app,
                ACME,
                3,
                "update_artifact",
                json!({ "id": id, "html": "<h1>still mine</h1>" }),
            )
            .await;
            assert_eq!(
                structured(&after)["revision"],
                2,
                "the refused update made no revision"
            );
            Ok(())
        },
    )
    .await
    .expect("runtime");
}

#[tokio::test]
async fn stale_expected_revision_changes_nothing() {
    let dir = super::u03_support::TempDataDir::new("publish-with-bindings-stale-revision");
    runtime::run_with_bind(
        config_for(dir.path().to_owned()),
        Arc::new(Observer),
        |_host, _port, app| async move {
            create_source(&app, "acme", "push").await;
            let first = publish(&app, ACME, 1, "Guarded", "<h1>one</h1>", Some(bind_a())).await;
            let id = structured(&first)["id"].as_str().unwrap().to_owned();

            let reply = mcp(
                &app,
                ACME,
                2,
                "update_artifact",
                json!({ "id": id, "html": "<h1>two</h1>", "expected_revision": 99,
                        "bindings": bind_b() }),
            )
            .await;
            assert!(
                error_text(&reply).contains("Artifact changed during update"),
                "{reply}"
            );
            assert_eq!(stored_bindings(&app, ACME, &id).await, bind_a());
            let after = mcp(
                &app,
                ACME,
                3,
                "update_artifact",
                json!({ "id": id, "html": "<h1>two</h1>", "expected_revision": 1,
                        "bindings": bind_b() }),
            )
            .await;
            assert_eq!(structured(&after)["revision"], 2);
            assert_eq!(stored_bindings(&app, ACME, &id).await, bind_b());
            Ok(())
        },
    )
    .await
    .expect("runtime");
}

#[tokio::test]
async fn two_keyed_publications_creating_the_same_key_both_succeed() {
    let dir = super::u03_support::TempDataDir::new("publish-with-bindings-race");
    runtime::run_with_bind(
        config_for(dir.path().to_owned()),
        Arc::new(Observer),
        |_host, _port, app| async move {
            create_source(&app, "acme", "push").await;
            let arguments = |html: &str| {
                json!({ "html": html, "title": "Race", "artifact_key": "race-1",
                        "bindings": bind_a() })
            };
            let second = app.clone();
            let (first, retry) = tokio::join!(
                mcp(
                    &app,
                    ACME,
                    1,
                    "publish_artifact",
                    arguments("<h1>first</h1>")
                ),
                mcp(
                    &second,
                    ACME,
                    2,
                    "publish_artifact",
                    arguments("<h1>second</h1>")
                ),
            );
            for reply in [&first, &retry] {
                assert!(
                    structured(reply).get("id").is_some(),
                    "both concurrent keyed publications succeed: {reply}"
                );
                assert_eq!(structured(reply)["bindings"], bind_a());
            }
            let id = structured(&first)["id"].as_str().unwrap().to_owned();
            assert_eq!(
                structured(&retry)["id"],
                id,
                "one artifact, one create and one update"
            );
            assert_eq!(stored_bindings(&app, ACME, &id).await, bind_a());
            Ok(())
        },
    )
    .await
    .expect("runtime");
}

#[tokio::test]
async fn malformed_bindings_values_are_bad_params_and_change_nothing() {
    let dir = super::u03_support::TempDataDir::new("publish-with-bindings-malformed");
    runtime::run_with_bind(
        config_for(dir.path().to_owned()),
        Arc::new(Observer),
        |_host, _port, app| async move {
            create_source(&app, "acme", "push").await;
            // A non-object `bindings` is rejected by the same argument
            // schema `set_data_bindings` uses; an object that fails to parse
            // as a manifest is `bad_params`.
            for (request_id, bad) in [
                (1u64, Value::Null),
                (2, json!([])),
                (3, json!("bindings")),
            ] {
                let reply = mcp(
                    &app,
                    ACME,
                    request_id,
                    "publish_artifact",
                    json!({ "html": "<h1>no</h1>", "title": "Malformed", "artifact_key": "malformed-1",
                            "bindings": bad }),
                )
                .await;
                assert_error(&reply, "Invalid arguments: bindings must be an object");
            }
            let reply = mcp(
                &app,
                ACME,
                4,
                "publish_artifact",
                json!({ "html": "<h1>no</h1>", "title": "Malformed", "artifact_key": "malformed-1",
                        "bindings": { "reviews": { "operations": ["status"] } } }),
            )
            .await;
            assert_error(&reply, "bad_params");
            // Nothing was published under the key.
            let retry = mcp(
                &app,
                ACME,
                5,
                "publish_artifact",
                json!({ "html": "<h1>yes</h1>", "title": "Malformed", "artifact_key": "malformed-1" }),
            )
            .await;
            let id = structured(&retry)["id"].as_str().unwrap().to_owned();
            let failed = mcp(
                &app,
                ACME,
                6,
                "update_artifact",
                json!({ "id": id, "bindings": Value::Null }),
            )
            .await;
            assert_error(&failed, "Invalid arguments: bindings must be an object");
            assert_eq!(structured(&retry)["revision"], 1);
            Ok(())
        },
    )
    .await
    .expect("runtime");
}

#[tokio::test]
async fn org_key_and_administrator_with_org_both_bind_to_the_target_organization() {
    let dir = super::u03_support::TempDataDir::new("publish-with-bindings-orgs");
    runtime::run_with_bind(
        config_for(dir.path().to_owned()),
        Arc::new(Observer),
        |_host, _port, app| async move {
            create_source(&app, "acme", "push").await;
            create_org(&app, "beta").await;
            create_source(&app, "beta", "push-beta").await;
            let by_org_key =
                publish(&app, ACME, 1, "OrgKey", "<h1>acme</h1>", Some(bind_a())).await;
            assert_eq!(structured(&by_org_key)["org"], "acme");

            // Source ids are unique across organizations, so the beta
            // manifest names its own source.
            let bind_beta = json!({
                "reviews": { "source": "push-beta", "operations": ["status"],
                             "subscriptions": ["events"] }
            });
            let by_admin = mcp(
                &app,
                ADMIN,
                2,
                "publish_artifact",
                json!({ "html": "<h1>beta</h1>", "title": "AdminForBeta", "org": "beta",
                        "bindings": bind_beta.clone() }),
            )
            .await;
            assert_eq!(structured(&by_admin)["org"], "beta");
            assert_eq!(structured(&by_admin)["bindings"], bind_beta);
            let id = structured(&by_admin)["id"].as_str().unwrap().to_owned();
            assert_eq!(stored_bindings(&app, ADMIN, &id).await, bind_beta);
            Ok(())
        },
    )
    .await
    .expect("runtime");
}
