// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Neil Blackman
//! Publishing HTML and bindings together (issue #70): one `publish_artifact` or
//! `update_artifact` call installs both, and an open tab learns about it without a reload.

use browser_tests::e2e::{Case, Ctx};
use browser_tests::{Error, Page, e2e_case, expect};
use serde_json::json;

const SPEC: &str = "24-live-data-publish";
const STATUS: &str = "#status";

const ARTIFACT_V1: &str = r#"<!doctype html><title>publish bindings</title>
<output id="status">waiting</output><script>
artifact.data.subscribe("reviews", "events", event => {
  if (event.event === "data:status") document.getElementById("status").textContent = event.data.state;
});
</script>"#;

const ARTIFACT_V2: &str = r#"<!doctype html><title>publish bindings</title>
<output id="version">v2</output><output id="status">waiting</output><script>
artifact.data.subscribe("reviews", "events", event => {
  if (event.event === "data:status") document.getElementById("status").textContent = event.data.state;
});
</script>"#;

pub fn cases() -> Vec<Case> {
    vec![
        e2e_case!(
            SPEC,
            "a changed binding with new HTML makes the open tab stale until it reloads",
            changed_binding_makes_open_tab_stale
        ),
        e2e_case!(
            SPEC,
            "new HTML with the same bindings leaves the open tab connected",
            same_bindings_leaves_open_tab_connected
        ),
    ]
}

fn bindings(source: &str, operations: &[&str]) -> serde_json::Value {
    json!({"reviews": {"source": source, "operations": operations, "subscriptions": ["events"]}})
}

fn source_id(id: &str) -> String {
    format!("publish-{}", id.to_lowercase())
}

/// Create the push source, then publish the first HTML with its bindings in one call.
async fn live_artifact(t: &Ctx) -> Result<(String, String, String), Error> {
    let key = t.publisher_key().await?;
    let probe = t
        .publish(
            &key,
            &format!("PW Publish Probe {}", t.org),
            "<p>probe</p>",
            None,
        )
        .await?;
    let source = source_id(probe["id"].as_str().unwrap_or(""));
    let created = t
        .api(
            "POST",
            "/settings/data-sources",
            Some(json!({"definition": {
                "id": source, "org": t.org, "kind": "push",
                "operations": {"status": {"key": "status"}, "ping": {"key": "ping"}},
                "subscriptions": {"events": {"transport": "push"}}
            }})),
        )
        .await?;
    assert_eq!(created.status, 201, "{}", created.text());
    let reply = t
        .mcp_call(
            &key,
            "publish_artifact",
            json!({"title": format!("PW Publish {}", t.org), "html": ARTIFACT_V1,
                   "bindings": bindings(&source, &["status"])}),
        )
        .await?;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert!(
        !reply.text().contains("\"isError\":true"),
        "{}",
        reply.text()
    );
    let id = reply
        .json()
        .pointer("/result/structuredContent/id")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("")
        .to_owned();
    assert!(!id.is_empty(), "{}", reply.text());
    Ok((id, source, key))
}

/// Remove the binding and the source: an organization that owns a source cannot be deleted at
/// the end of the run.
async fn remove_source(t: &Ctx, id: &str, source: &str) -> Result<(), Error> {
    let unbound = t
        .api(
            "PUT",
            &format!("/settings/data-bindings/{id}"),
            Some(json!({"bindings": {}})),
        )
        .await?;
    assert_eq!(unbound.status, 200, "{}", unbound.text());
    let removed = t
        .api(
            "DELETE",
            &format!("/settings/data-sources/{source}"),
            Some(json!({"expected_version": 1})),
        )
        .await?;
    assert!(removed.ok(), "{}", removed.text());
    Ok(())
}

async fn expect_status(page: &Page, state: &str) -> Result<(), Error> {
    expect(&page.frame_locator("#vframe").locator(STATUS))
        .to_have_text(state)
        .await
}

async fn changed_binding_makes_open_tab_stale(t: Ctx) -> Result<(), Error> {
    let (id, source, key) = live_artifact(&t).await?;
    let page = t.page().await?;
    page.goto(&format!("{}/{id}", t.base_url())).await?;
    expect_status(&page, "connected").await?;

    let reply = t
        .mcp_call(
            &key,
            "update_artifact",
            json!({"id": id, "html": ARTIFACT_V2,
                   "bindings": bindings(&source, &["status", "ping"])}),
        )
        .await?;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert!(
        !reply.text().contains("\"isError\":true"),
        "{}",
        reply.text()
    );
    expect(&page.locator("#vstale")).to_be_visible().await?;
    expect(&page.frame_locator("#vframe").locator("#version"))
        .to_have_count(0)
        .await?;

    page.locator("[data-stale-reload]").click().await?;
    expect(&page.frame_locator("#vframe").locator("#version"))
        .to_have_text("v2")
        .await?;
    expect_status(&page, "connected").await?;
    page.close().await;
    remove_source(&t, &id, &source).await
}

async fn same_bindings_leaves_open_tab_connected(t: Ctx) -> Result<(), Error> {
    let (id, source, key) = live_artifact(&t).await?;
    let page = t.page().await?;
    page.goto(&format!("{}/{id}", t.base_url())).await?;
    expect_status(&page, "connected").await?;

    let reply = t
        .mcp_call(
            &key,
            "update_artifact",
            json!({"id": id, "html": ARTIFACT_V2,
                   "bindings": bindings(&source, &["status"])}),
        )
        .await?;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert!(
        !reply.text().contains("\"isError\":true"),
        "{}",
        reply.text()
    );
    // An open stream is not checked again, so make the tab ask the server once more.
    for (event, status) in [("pagehide", "paused"), ("pageshow", "connected")] {
        page.evaluate(&format!(
            "window.dispatchEvent(new PageTransitionEvent('{event}', {{persisted: true}}))"
        ))
        .await?;
        expect_status(&page, status).await?;
    }
    expect(&page.locator("#vstale")).to_be_hidden().await?;
    page.close().await;
    remove_source(&t, &id, &source).await
}
