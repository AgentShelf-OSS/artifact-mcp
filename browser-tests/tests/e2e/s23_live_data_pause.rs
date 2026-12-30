// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Neil Blackman
//! Live data pauses while the viewer page is hidden (issue #65).
//!
//! The pause rules have unit tests in `browser-tests/js/shell-data.test.js`. These journeys check
//! that the browser's page events reach them, with a real server and `EventSource`.

use browser_tests::e2e::{Case, Ctx};
use browser_tests::{Error, Page, e2e_case, expect};
use serde_json::json;

const SPEC: &str = "23-live-data-pause";
const STATUS: &str = "#status";

const ARTIFACT: &str = r#"<!doctype html><title>pause</title>
<output id="status">waiting</output><output id="events"></output><script>
artifact.data.subscribe("reviews", "events", event => {
  if (event.event === "data:status") document.getElementById("status").textContent = event.data.state;
  else document.getElementById("events").textContent += event.event === "data:resync" ? "resync " : event.id + " ";
});
</script>"#;

pub fn cases() -> Vec<Case> {
    vec![
        e2e_case!(
            SPEC,
            "a page kept in the back/forward cache pauses and then continues after the last event",
            page_cache_pauses_and_continues
        ),
        e2e_case!(
            SPEC,
            "a page that opens in the background pauses until it is visible",
            background_page_pauses
        ),
    ]
}

/// An artifact with one bound push source; returns the artifact ID and the publisher's key.
async fn live_artifact(t: &Ctx) -> Result<(String, String), Error> {
    let key = t.publisher_key().await?;
    let artifact = t
        .publish(&key, &format!("PW Pause {}", t.org), ARTIFACT, None)
        .await?;
    let id = artifact["id"].as_str().unwrap_or("").to_owned();
    let source = source_id(&id);
    let created = t
        .api(
            "POST",
            "/settings/data-sources",
            Some(json!({"definition": {
                "id": source, "org": t.org, "kind": "push",
                "operations": {"status": {"key": "status"}},
                "subscriptions": {"events": {"transport": "push"}}
            }})),
        )
        .await?;
    assert_eq!(created.status, 201, "{}", created.text());
    let bound = t
        .api(
            "PUT",
            &format!("/settings/data-bindings/{id}"),
            Some(json!({"bindings": {"reviews": {
                "source": source, "operations": ["status"], "subscriptions": ["events"]
            }}})),
        )
        .await?;
    assert_eq!(bound.status, 200, "{}", bound.text());
    Ok((id, key))
}

fn source_id(id: &str) -> String {
    format!("pause-{}", id.to_lowercase())
}

/// Remove the binding and the source: an organization that owns a source cannot be deleted at
/// the end of the run.
async fn remove_source(t: &Ctx, id: &str) -> Result<(), Error> {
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
            &format!("/settings/data-sources/{}", source_id(id)),
            Some(json!({"expected_version": 1})),
        )
        .await?;
    assert!(removed.ok(), "{}", removed.text());
    Ok(())
}

async fn append(t: &Ctx, key: &str, id: &str, event: &str) -> Result<(), Error> {
    let reply = t
        .mcp_call(
            key,
            "append_artifact_events",
            json!({"id": id, "binding": "reviews", "subscription": "events",
                "events": [{"id": event, "event": "message", "data": {}}]}),
        )
        .await?;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert!(
        !reply.text().contains("\"isError\":true"),
        "{}",
        reply.text()
    );
    Ok(())
}

async fn expect_status(page: &Page, state: &str) -> Result<(), Error> {
    expect(&page.frame_locator("#vframe").locator(STATUS))
        .to_have_text(state)
        .await
}

async fn page_cache_pauses_and_continues(t: Ctx) -> Result<(), Error> {
    let (id, key) = live_artifact(&t).await?;
    let page = t.page().await?;
    page.goto(&format!("{}/{id}", t.base_url())).await?;
    expect_status(&page, "connected").await?;
    let events = page.frame_locator("#vframe").locator("#events");
    append(&t, &key, &id, "first").await?;
    expect(&events).to_have_text("first ").await?;

    page.evaluate("window.dispatchEvent(new PageTransitionEvent('pagehide', {persisted: true}))")
        .await?;
    expect_status(&page, "paused").await?;
    append(&t, &key, &id, "second").await?;
    // The server looks for new events every 250 ms, so an open stream would deliver by now.
    tokio::time::sleep(std::time::Duration::from_millis(1000)).await;
    expect(&events).to_have_text("first ").await?;

    page.evaluate("window.dispatchEvent(new PageTransitionEvent('pageshow', {persisted: true}))")
        .await?;
    expect_status(&page, "connected").await?;
    expect(&events).to_have_text("first second ").await?;
    page.close().await;
    remove_source(&t, &id).await
}

async fn background_page_pauses(t: Ctx) -> Result<(), Error> {
    let (id, _) = live_artifact(&t).await?;
    let page = t.page().await?;
    // The test browser shows every page, so the script reports the state that a background tab
    // has. It also shortens the 30 second wait.
    page.add_init_script(
        "if (window === top) {
           window.testVisibility = 'hidden';
           Object.defineProperty(document, 'visibilityState', {get: () => window.testVisibility});
           const setTimer = window.setTimeout;
           window.setTimeout = (run, ms, ...rest) => setTimer(run, ms === 30000 ? 300 : ms, ...rest);
         }",
    )
    .await?;
    page.goto(&format!("{}/{id}", t.base_url())).await?;
    expect_status(&page, "paused").await?;

    page.evaluate("window.dispatchEvent(new PageTransitionEvent('pageshow', {persisted: true}))")
        .await?;
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    expect_status(&page, "paused").await?;

    page.evaluate(
        "window.testVisibility = 'visible'; document.dispatchEvent(new Event('visibilitychange'))",
    )
    .await?;
    expect_status(&page, "connected").await?;
    page.close().await;
    remove_source(&t, &id).await
}
