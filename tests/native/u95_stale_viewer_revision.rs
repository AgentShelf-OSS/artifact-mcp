//! Issue #70 part 2 through the real router: a viewer whose revision
//! is below the manifest's `min_revision` gets `stale_revision` on all
//! four data routes, malformed revisions are `bad_params`, and a
//! content-only update leaves `min_revision` alone.

use super::u20_runtime::runtime;
use artifact_mcp::config::{AppConfig, Secret, SeedKeys};
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::time::{Duration, timeout};
use tower::ServiceExt;

struct Observer;
impl runtime::StartupObserver for Observer {
    fn stage(&self, _: runtime::StartupStage) {}
}

async fn call(
    app: &Router,
    method: &str,
    path: &str,
    email: Option<&str>,
    value: Option<Value>,
    bearer: Option<&str>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json")
        .header("sec-fetch-site", "same-origin")
        .header("x-artifact-mutation", "1");
    if let Some(email) = email {
        builder = builder.header("cf-access-authenticated-user-email", email);
    }
    if let Some(bearer) = bearer {
        builder = builder.header("authorization", format!("Bearer {bearer}"));
    }
    let response = app
        .clone()
        .oneshot(
            builder
                .body(value.map_or_else(Body::empty, |value| Body::from(value.to_string())))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn raw(
    app: &Router,
    method: &str,
    path: &str,
    email: &str,
) -> (StatusCode, Option<String>, String) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(path)
                .header("cf-access-authenticated-user-email", email)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let cache_control = response
        .headers()
        .get("cache-control")
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let body = to_bytes(response.into_body(), 4096).await.unwrap();
    (
        status,
        cache_control,
        String::from_utf8(body.to_vec()).unwrap(),
    )
}

const SUBSCRIPTIONS: &str =
    "%5B%7B%22binding%22%3A%22reviews%22%2C%22subscription%22%3A%22events%22%7D%5D";

#[tokio::test]
async fn stale_revision_through_the_router_on_all_four_data_routes() {
    let dir = super::u03_support::TempDataDir::new("stale-viewer-revision");
    let data_dir = dir.path().to_owned();
    let mut config = AppConfig {
        data_dir: data_dir.clone(),
        listen_host: "127.0.0.1".to_owned(),
        audit_ledger_hmac_key: Some(Secret::new("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=")),
        ..AppConfig::defaults()
    };
    config.access.trust_headers = true;
    config
        .access
        .domain_orgs
        .insert("acme.test".into(), "acme".into());
    config.access.admin_emails.insert("admin@acme.test".into());
    config.ingress.state_per_window = 300;
    config.ingress.verified_viewers_per_window = 500;
    config.seed_keys = SeedKeys::parse("publisher:acme:stale-test-publisher-secret");

    runtime::run_with_bind(config, Arc::new(Observer), move |_, _, app| async move {
        async fn publish(app: &Router, title: &str) -> String {
            let (status, published) = call(
                app,
                "POST",
                "/mcp",
                None,
                Some(json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"publish_artifact","arguments":{"html":"<h1>Stale</h1>","title":title}}})),
                Some("stale-test-publisher-secret"),
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            published["result"]["structuredContent"]["id"]
                .as_str()
                .expect("published artifact id")
                .to_owned()
        }

        let id = publish(&app, "Stale").await;
        let (status, _) = call(
            &app,
            "POST",
            "/settings/data-sources",
            Some("admin@acme.test"),
            Some(json!({"definition": {"id": "push", "org": "acme", "kind": "push", "operations": {"status": {"key": "status"}}, "subscriptions": {"events": {"transport": "push"}}}})),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
        let (status, _) = call(
            &app,
            "PUT",
            &format!("/settings/data-bindings/{id}"),
            Some("admin@acme.test"),
            Some(json!({"bindings": {"reviews": {"source": "push", "operations": ["status"], "subscriptions": ["events"]}}})),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);

        // As part 1's combined publication would have left it.
        let pool =
            artifact_mcp::persistence::db::Database::open_at(&data_dir).expect("open db");
        let artifact_id = id.clone();
        artifact_mcp::persistence::db::interact(&pool, move |conn| {
            conn.execute(
                "UPDATE artifact_data_bindings SET min_revision = 2 WHERE artifact_id = ?1",
                rusqlite::params![artifact_id],
            )
            .map(|_| ())
            .map_err(|_| artifact_mcp::error::AppError::Internal)
        })
        .await
        .expect("raise min_revision");

        let viewer = "alice@acme.test";
        // GET /data: below is stale, equal and absent are current, and
        // every malformed revision is bad_params.
        let (status, cache_control, body) = raw(&app, "GET", &format!("/{id}/data?revision=1"), viewer).await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(serde_json::from_str::<Value>(&body).unwrap(), json!({"error": "stale_revision"}));
        assert!(cache_control.as_deref().unwrap_or_default().contains("no-store"), "stale answer carries no-store: {cache_control:?}");
        let (status, _, body) = raw(&app, "GET", &format!("/{id}/data?revision=2"), viewer).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(body.contains("\"reviews\""));
        let (status, _, _) = raw(&app, "GET", &format!("/{id}/data"), viewer).await;
        assert_eq!(status, StatusCode::OK, "no revision is a pre-release shell");
        let (status, _, _) = raw(&app, "GET", &format!("/{id}/data?other=1&revision=2"), viewer).await;
        assert_eq!(status, StatusCode::OK, "other parameters are ignored");
        for bad in [
            "revision=0",
            "revision=-1",
            "revision=1.5",
            "revision=%225%22",
            "revision=9007199254740992",
            "revision=1&revision=2",
            "revision=2&revision=2",
            "revision=",
        ] {
            let (status, _, body) = raw(&app, "GET", &format!("/{id}/data?{bad}"), viewer).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}: {body}");
            assert_eq!(serde_json::from_str::<Value>(&body).unwrap(), json!({"error": "bad_params"}), "{bad}");
        }

        // POST /data/query: stale is 409 before any snapshot read; a
        // current revision reaches the (empty) snapshot store.
        let query = |revision: Option<Value>| {
            let mut body = json!({"binding": "reviews", "operation": "status", "params": {}});
            if let Some(revision) = revision {
                body["revision"] = revision;
            }
            body
        };
        let (status, body) = call(&app, "POST", &format!("/{id}/data/query"), Some(viewer), Some(query(Some(json!(1)))), None).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body, json!({"error": "stale_revision"}));
        let (status, body) = call(&app, "POST", &format!("/{id}/data/query"), Some(viewer), Some(query(Some(json!(2)))), None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "current revision reaches the snapshot store");
        assert_eq!(body, json!({"error": "not_found"}));
        let (status, _) = call(&app, "POST", &format!("/{id}/data/query"), Some(viewer), Some(query(None)), None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "no revision is unchecked");
        for bad in [json!(0), json!("5"), json!(1.5), json!(-1), json!(9007199254740992u64)] {
            let (status, body) = call(&app, "POST", &format!("/{id}/data/query"), Some(viewer), Some(query(Some(bad))), None).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
            assert_eq!(body, json!({"error": "bad_params"}));
        }

        // POST /data/stream: stale is 409; a current revision reaches
        // the push source's non-streaming rejection.
        let (status, body) = call(&app, "POST", &format!("/{id}/data/stream"), Some(viewer), Some(query(Some(json!(1)))), None).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body, json!({"error": "stale_revision"}));
        let (status, body) = call(&app, "POST", &format!("/{id}/data/stream"), Some(viewer), Some(query(Some(json!(2)))), None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body, json!({"error": "bad_params"}), "push source does not stream");
        let (status, _) = call(&app, "POST", &format!("/{id}/data/stream"), Some(viewer), Some(query(Some(json!(0)))), None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        // GET /data/events: stale answers 200 with one status event and
        // no retry field; a current revision stays live.
        let (status, cache_control, body) = raw(
            &app,
            "GET",
            &format!("/{id}/data/events?subscriptions={SUBSCRIPTIONS}&revision=1"),
            viewer,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(cache_control.as_deref().unwrap_or_default().contains("no-store"), "stale answer carries no-store: {cache_control:?}");
        assert_eq!(
            body,
            "event: data:status\ndata: {\"reason\":\"stale_revision\",\"state\":\"unavailable\"}\n\n"
        );
        let (status, _, body) = raw(
            &app,
            "GET",
            &format!("/{id}/data/events?subscriptions={SUBSCRIPTIONS}&revision=0"),
            viewer,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/{id}/data/events?subscriptions={SUBSCRIPTIONS}&revision=2"))
                    .header("cf-access-authenticated-user-email", viewer)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert!(
            timeout(Duration::from_millis(300), to_bytes(response.into_body(), 4096))
                .await
                .is_err(),
            "current revision keeps the stream live"
        );

        // A content-only update does not touch the manifest or
        // min_revision: the old tab is still current at revision 2.
        let (status, _) = call(
            &app,
            "POST",
            "/mcp",
            None,
            Some(json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"update_artifact","arguments":{"id": id, "html": "<h1>Content only</h1>"}}})),
            Some("stale-test-publisher-secret"),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let (status, _, _) = raw(&app, "GET", &format!("/{id}/data?revision=2"), viewer).await;
        assert_eq!(status, StatusCode::OK, "content-only update keeps the old tab current");
        let (status, _, _) = raw(&app, "GET", &format!("/{id}/data?revision=1"), viewer).await;
        assert_eq!(status, StatusCode::CONFLICT, "content-only update did not lower min_revision");

        // An artifact with no bindings row has min_revision 0.
        let unbound = publish(&app, "Unbound").await;
        let (status, _, body) = raw(&app, "GET", &format!("/{unbound}/data?revision=1"), viewer).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(serde_json::from_str::<Value>(&body).unwrap(), json!({"bindings": {}}));
        Ok(())
    })
    .await
    .expect("stale revision route test runtime");
}
