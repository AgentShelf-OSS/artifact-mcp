//! Capacity rejection through the real router: a verified viewer's
//! `GET /{id}/data/events` past the viewer limit gets a 200 stream with a
//! single `data:status` event, and dropping a held response frees its slot.

use super::u20_runtime::runtime;
use artifact_mcp::config::{AppConfig, LiveDataLimits, Secret, SeedKeys};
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

async fn open_events(app: &Router, id: &str, email: &str) -> axum::response::Response {
    let subscriptions =
        "%5B%7B%22binding%22%3A%22reviews%22%2C%22subscription%22%3A%22events%22%7D%5D";
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/{id}/data/events?subscriptions={subscriptions}"))
                .header("cf-access-authenticated-user-email", email)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert!(
        response
            .headers()
            .get("content-type")
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("text/event-stream")
    );
    response
}

async fn read_rejected(response: axum::response::Response) -> String {
    assert!(
        response.headers()["cache-control"]
            .to_str()
            .unwrap()
            .contains("no-store"),
        "same cache headers as the normal stream"
    );
    assert_eq!(response.headers()["x-accel-buffering"], "no");
    String::from_utf8(to_bytes(response.into_body(), 4096).await.unwrap().to_vec()).unwrap()
}

const REJECTED_BODY: &str = "retry: 30000\nevent: data:status\ndata: {\"reason\":\"capacity_exceeded\",\"state\":\"unavailable\"}\n\n";

#[tokio::test]
async fn capacity_rejection_through_the_router_uses_verified_viewer_and_artifact_org() {
    let dir = super::u03_support::TempDataDir::new("live-data-capacity");
    let mut config = AppConfig {
        data_dir: dir.path().to_owned(),
        listen_host: "127.0.0.1".to_owned(),
        audit_ledger_hmac_key: Some(Secret::new("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=")),
        live_data: LiveDataLimits {
            max_streams: 10,
            max_streams_per_org: 2,
            max_streams_per_viewer: 1,
        },
        ..AppConfig::defaults()
    };
    config.access.trust_headers = true;
    config
        .access
        .domain_orgs
        .insert("acme.test".into(), "acme".into());
    config.access.admin_emails.insert("admin@acme.test".into());
    config.access.admin_emails.insert("root@other.test".into());
    config.ingress.state_per_window = 300;
    config.ingress.verified_viewers_per_window = 500;
    config.seed_keys = SeedKeys::parse("publisher:acme:capacity-test-publisher-secret");

    runtime::run_with_bind(config, Arc::new(Observer), move |_, _, app| async move {
        async fn publish(app: &Router, title: &str) -> String {
            let (status, published) = call(
                app,
                "POST",
                "/mcp",
                None,
                Some(json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"publish_artifact","arguments":{"html":"<h1>Capacity</h1>","title":title}}})),
                Some("capacity-test-publisher-secret"),
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            published["result"]["structuredContent"]["id"]
                .as_str()
                .expect("published artifact id")
                .to_owned()
        }
        let first = publish(&app, "First").await;
        let second = publish(&app, "Second").await;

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

        for id in [&first, &second] {
            let (status, _) = call(
                &app,
                "PUT",
                &format!("/settings/data-bindings/{id}"),
                Some("admin@acme.test"),
                Some(json!({"bindings": {"reviews": {"source": "push", "operations": ["status"], "subscriptions": ["events"]}}})),
                None,
            )
            .await;
            assert_eq!(status, StatusCode::OK, "bindings for {id}");
        }

        // Alice holds one stream on the first artifact: her viewer slot is
        // taken, so a second request from the same verified email is
        // rejected even on a different artifact of the same organization.
        let held = open_events(&app, &first, "alice@acme.test").await;
        let rejected = open_events(&app, &second, "alice@acme.test").await;
        assert_eq!(read_rejected(rejected).await, REJECTED_BODY);

        // Bob is a different verified viewer: the viewer limit does not
        // stop him, and the organization still has room.
        let held_other = open_events(&app, &second, "bob@acme.test").await;

        // Dropping Alice's first response releases her slot exactly once.
        drop(held);
        let reopened = open_events(&app, &second, "alice@acme.test").await;
        assert!(
            timeout(Duration::from_millis(300), to_bytes(reopened.into_body(), 4096))
                .await
                .is_err(),
            "reopened stream stays live instead of ending with a rejection"
        );

        // An administrator from outside acme watches an acme artifact: the stream counts against
        // the artifact's owner, not against the viewer's own organization.
        let held_again = open_events(&app, &first, "alice@acme.test").await;
        let outside = open_events(&app, &first, "root@other.test").await;
        assert_eq!(read_rejected(outside).await, REJECTED_BODY);
        drop(held_other);
        drop(held_again);
        Ok(())
    })
    .await
    .expect("capacity route test runtime");
}
