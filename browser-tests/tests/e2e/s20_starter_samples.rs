// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Neil Blackman

use browser_tests::e2e::{Case, Ctx, Identity, unique_suffix};
use browser_tests::{Error, Page, Role, e2e_case, expect};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::time::Duration;

const SPEC: &str = "starter-samples";
const FRAME: &str = "#vframe";

#[derive(Clone, Copy)]
enum Sample {
    Kanban,
    Requests,
    Retro,
    Ops,
}

impl Sample {
    fn config(self) -> (&'static str, &'static str, i64) {
        match self {
            Self::Kanban => ("kanban-tracker", "board", 2),
            Self::Requests => ("request-queue", "requests", 1),
            Self::Retro => ("retro-board", "retro", 1),
            Self::Ops => ("ops-dashboard", "notes", 1),
        }
    }

    fn html(self) -> &'static str {
        match self {
            Self::Kanban => include_str!("../../../starters/kanban-tracker/index.html"),
            Self::Requests => include_str!("../../../starters/request-queue/index.html"),
            Self::Retro => include_str!("../../../starters/retro-board/index.html"),
            Self::Ops => include_str!("../../../starters/ops-dashboard/index.html"),
        }
    }

    fn seed(self) -> Value {
        match self {
            Self::Kanban => {
                json!({"v":0,"cards":[{"id":"legacy","title":"Existing card","status":"doing","kept":"fixture"}]})
            }
            Self::Requests => {
                json!({"v":0,"requests":[{"id":"legacy","title":"Existing request","status":"new","route":"IT","kept":"fixture"}]})
            }
            Self::Retro => {
                json!({"v":0,"notes":[{"id":"legacy","text":"Existing note","lane":"well","votes":["old-viewer","old-viewer"],"kept":"fixture"}]})
            }
            Self::Ops => {
                json!({"v":0,"notes":{"legacy":{"text":"Existing service note","kept":"fixture"}}})
            }
        }
    }
}

pub fn cases() -> Vec<Case> {
    vec![
        e2e_case!(
            SPEC,
            "keeps the open preview, draft and inspector through appearance changes",
            mounted_preview
        ),
        e2e_case!(
            SPEC,
            "Kanban migrates and merges two edits to one card",
            kanban
        ),
        e2e_case!(
            SPEC,
            "requests migrate and preserve a decision while accepting a new request",
            requests
        ),
        e2e_case!(
            SPEC,
            "retro migrates and merges two votes on one note",
            retro
        ),
        e2e_case!(
            SPEC,
            "ops migrates, queries a loopback binding and merges a note and acknowledgement",
            ops
        ),
    ]
}

async fn mounted_preview(t: Ctx) -> Result<(), Error> {
    let email = format!("starter-appearance-{}@example.test", unique_suffix());
    let enrollment = t
        .api(
            "POST",
            &format!("/settings/orgs/{}/emails", t.org),
            Some(json!({"email": email})),
        )
        .await?;
    assert_eq!(enrollment.status, 200, "{}", enrollment.text());
    let page = t.page_as(Identity::email(email)).await?;
    page.set_viewport(390, 844, 1.0).await?;
    page.goto("/starters/kanban-tracker").await?;
    let root = page.locator("html");
    expect(&root)
        .to_have_attribute("data-workspace-layout", "library")
        .await?;
    let frame = page.frame_locator("#starter-frame");
    expect(&frame.locator("body"))
        .to_have_attribute("data-revision", "1")
        .await?;
    page.locator("#starter-inspect").click().await?;
    expect(&page.locator("#starter-activity"))
        .to_contain_text("Read org/board, revision 1")
        .await?;
    frame
        .locator("[data-item=draft] [data-edit]")
        .first()
        .click()
        .await?;
    let draft = frame.get_by_role(Role::new("textbox").exact_name("Title"));
    draft
        .fill("Keep this draft across Appearance changes")
        .await?;
    expect(&draft).to_be_focused().await?;
    page.evaluate("window.savedStarterFrame = document.querySelector('#starter-frame'); true")
        .await?;
    page.evaluate("document.querySelector('#theme').click()")
        .await?;
    expect(&draft).to_be_focused().await?;

    let appearance = page.locator(".workspace-header [data-open-account]");
    appearance.click().await?;
    page.locator("#workspace-account-dialog [data-open-personal]")
        .click()
        .await?;
    let layout = page.locator("#account-appearance [name=workspace-layout][value=studio]");
    layout.check().await?;
    expect(&root)
        .to_have_attribute("data-workspace-layout", "studio")
        .await?;
    page.locator("#account-appearance [name=workspace-color][value=light]")
        .click()
        .await?;
    expect(&root)
        .to_have_attribute("data-theme", "light")
        .await?;
    expect(&page.locator("#account-appearance [data-appearance-status]"))
        .to_have_text("Appearance saved.")
        .await?;
    page.locator("[data-personal-back]").press("Enter").await?;
    expect(&appearance).to_be_focused().await?;
    expect(&draft)
        .to_have_value("Keep this draft across Appearance changes")
        .await?;
    expect(&page.locator("#starter-inspect"))
        .to_have_attribute("aria-expanded", "true")
        .await?;
    expect(&page.locator("#starter-activity"))
        .to_contain_text("Read org/board, revision 1")
        .await?;
    assert_eq!(
        page.evaluate("document.querySelector('#starter-frame') === window.savedStarterFrame")
            .await?,
        true
    );
    frame
        .get_by_role(Role::new("button").exact_name("Apply"))
        .press("Enter")
        .await?;
    expect(&frame.locator("body"))
        .to_have_attribute("data-revision", "2")
        .await?;
    page.locator("#workspace-nav-toggle").click().await?;
    expect(&page.locator("#workspace-drawer [data-ui=nav-starters]"))
        .to_be_visible()
        .await?;
    expect(&page.locator("[data-ui=nav-administration]"))
        .to_have_count(0)
        .await?;
    Ok(())
}

async fn kanban(t: Ctx) -> Result<(), Error> {
    journey(t, Sample::Kanban).await
}

async fn requests(t: Ctx) -> Result<(), Error> {
    journey(t, Sample::Requests).await
}

async fn retro(t: Ctx) -> Result<(), Error> {
    journey(t, Sample::Retro).await
}

async fn ops(t: Ctx) -> Result<(), Error> {
    journey(t, Sample::Ops).await
}

async fn apply_editor(page: &Page, name: &str, value: &str) -> Result<(), Error> {
    let frame = page.frame_locator(FRAME);
    frame
        .get_by_role(Role::new("textbox").exact_name(name))
        .fill(value)
        .await?;
    frame
        .get_by_role(Role::new("button").exact_name("Apply"))
        .click()
        .await
}

async fn perform_edit(page: &Page, sample: Sample, first: bool) -> Result<(), Error> {
    let frame = page.frame_locator(FRAME);
    let item = frame.locator("[data-item=legacy]");
    match (sample, first) {
        (Sample::Kanban, _) => {
            item.get_by_role(Role::new("button").exact_name("Edit card"))
                .click()
                .await?;
            if first {
                apply_editor(page, "Title", "Renamed card").await?;
            } else {
                apply_editor(page, "Owner label", "Launch team").await?;
            }
        }
        (Sample::Requests, true) => {
            item.get_by_role(Role::new("button").exact_name("Take for review"))
                .click()
                .await?
        }
        (Sample::Requests, false) => {
            frame.locator("#new-item").click().await?;
            apply_editor(page, "Request", "Second request").await?;
        }
        (Sample::Retro, _) => {
            item.get_by_role(Role::new("button").exact_name("Vote"))
                .click()
                .await?
        }
        (Sample::Ops, true) => {
            item.get_by_role(Role::new("button").exact_name("Edit service note"))
                .click()
                .await?;
            apply_editor(page, "Team note", "New service note").await?;
        }
        (Sample::Ops, false) => {
            item.get_by_role(Role::new("button").exact_name("Acknowledge"))
                .click()
                .await?
        }
    }
    Ok(())
}

fn validate_records(sample: Sample, items: &[Value]) {
    let first = &items[0];
    assert_eq!(first["id"], "legacy");
    assert_eq!(first["kept"], "fixture");
    match sample {
        Sample::Kanban => {
            assert_eq!(first["title"], "Renamed card");
            assert_eq!(first["owner"], "Launch team");
            assert_eq!(first["stage"], "Doing");
            assert_eq!(first["labels"], json!([]));
            let activity = first["activity"].as_array().unwrap();
            assert_eq!(activity.len(), 2);
            assert_ne!(activity[0]["actor"], activity[1]["actor"]);
        }
        Sample::Requests => {
            assert_eq!(first["status"], "In review");
            assert_eq!(first["history"][0]["actor"], first["reviewer"]);
            assert_eq!(items[1]["title"], "Second request");
            assert_ne!(first["reviewer"], items[1]["submitter"]);
        }
        Sample::Retro => {
            let votes = first["votes"].as_array().unwrap();
            assert_eq!(votes.len(), 3);
            assert_eq!(votes[0], "old-viewer");
            assert_ne!(votes[1], votes[2]);
        }
        Sample::Ops => {
            assert_eq!(first["note"], "New service note");
            assert_eq!(first["acknowledged"], true);
            assert_ne!(first["author"], first["acknowledgedBy"]);
        }
    }
}

async fn journey(t: Ctx, sample: Sample) -> Result<(), Error> {
    let (slug, key, version) = sample.config();
    let publisher = t.publisher_key().await?;
    let email = format!("sample-{}@example.test", unique_suffix());
    let added = t
        .api(
            "POST",
            &format!("/settings/orgs/{}/emails", t.org),
            Some(json!({"email":email,"display_name":"Sample teammate"})),
        )
        .await?;
    assert_eq!(added.status, 200, "{}", added.text());
    let artifact = t.publish(&publisher, slug, sample.html(), None).await?;
    let id = artifact["id"].as_str().expect("artifact id");
    let shell = format!("/{id}");
    let endpoint = format!("/{id}/state/{key}");
    let url = format!("{}{endpoint}", t.base_url());

    let first = t.page().await?;
    first.goto(&shell).await?;
    expect(&first.frame_locator(FRAME).locator("body"))
        .to_have_attribute("data-revision", "0")
        .await?;
    expect(&first.frame_locator(FRAME).locator("#state-status"))
        .to_contain_text("Shared workspace")
        .await?;
    let source = if matches!(sample, Sample::Ops) {
        expect(&first.frame_locator(FRAME).locator("#tool-status"))
            .to_contain_text("Disconnected")
            .await?;
        Some(attach_ops_source(&t, id).await?)
    } else {
        None
    };
    assert!(
        conditional_puts(&first, &url).is_empty(),
        "loading an absent key wrote state"
    );
    if matches!(sample, Sample::Ops) {
        first.reload().await?;
        expect(&first.frame_locator(FRAME).locator("#tool-status"))
            .to_contain_text("services from the status binding")
            .await?;
        perform_edit(&first, sample, true).await?;
    } else {
        let label = match sample {
            Sample::Kanban => "Title",
            Sample::Requests => "Request",
            Sample::Retro => "Note",
            Sample::Ops => unreachable!("handled by the bound service fixture"),
        };
        first
            .frame_locator(FRAME)
            .locator("#new-item")
            .click()
            .await?;
        apply_editor(&first, label, "First shared edit").await?;
    }
    expect(&first.frame_locator(FRAME).locator("body"))
        .to_have_attribute("data-revision", "1")
        .await?;
    assert_eq!(conditional_puts(&first, &url), [0]);
    first.close().await;
    let cleared = t.api("DELETE", &endpoint, None).await?;
    assert_eq!(cleared.status, 204, "{}", cleared.text());
    let seeded = t
        .api(
            "PUT",
            &endpoint,
            Some(json!({"value":sample.seed(),"if_revision":0})),
        )
        .await?;
    assert_eq!(seeded.status, 200, "{}", seeded.text());

    let first = t.page().await?;
    let migration_url = url.clone();
    let upgraded = first
        .wait_for_response(move |r| r.url == migration_url && r.request.method == "PUT" && r.ok());
    first.goto(&shell).await?;
    upgraded.await?;
    expect(&first.frame_locator(FRAME).locator("body"))
        .to_have_attribute("data-revision", "2")
        .await?;
    let saved = t.request().get(&endpoint).await?.json();
    assert_eq!(saved["value"]["v"], version);
    assert_eq!(saved["value"]["items"][0]["id"], "legacy");
    assert_eq!(saved["value"]["items"][0]["kept"], "fixture");
    if matches!(sample, Sample::Ops) {
        expect(&first.frame_locator(FRAME).locator("#tool-status"))
            .to_have_text("1 services from the status binding")
            .await?;
        assert!(
            first
                .requests()
                .iter()
                .any(|r| r.url.ends_with(&format!("/{id}/data/query"))
                    && r.post_data_json()
                        == Some(
                            json!({"binding":"service-status","operation":"status","params":{}})
                        ))
        );
    }

    let second = t.page_as(Identity::email(email)).await?;
    second.goto(&shell).await?;
    expect(&second.frame_locator(FRAME).locator("body"))
        .to_have_attribute("data-revision", "2")
        .await?;
    expect(&second.frame_locator(FRAME).locator("#state-status"))
        .to_contain_text("Sample teammate")
        .await?;
    perform_edit(&first, sample, true).await?;
    expect(&first.frame_locator(FRAME).locator("body"))
        .to_have_attribute("data-revision", "3")
        .await?;
    let conflict_url = url.clone();
    let conflict = second.wait_for_response(move |r| {
        r.url == conflict_url && r.request.method == "PUT" && r.status == 409
    });
    perform_edit(&second, sample, false).await?;
    conflict.await?;
    expect(&second.frame_locator(FRAME).locator("body"))
        .to_have_attribute("data-revision", "4")
        .await?;
    assert_eq!(conditional_puts(&first, &url), [1, 2]);
    assert_eq!(conditional_puts(&second, &url), [2, 3]);
    let saved = t.request().get(&endpoint).await?.json();
    assert_eq!(saved["revision"], 4);
    validate_records(sample, saved["value"]["items"].as_array().expect("items"));
    for page in [&first, &second] {
        let frame = page
            .frames()
            .into_iter()
            .find(|frame| frame.url.contains("/raw/"))
            .expect("raw frame");
        for request in page.requests() {
            assert!(
                request.url.starts_with(t.base_url()) || request.url.starts_with("data:"),
                "external request {}",
                request.url
            );
            if request.frame_id.as_deref() == Some(frame.id.as_str())
                && !request.url.starts_with("data:")
            {
                assert!(
                    request.is_navigation && request.url.contains("/raw/"),
                    "sample resource request {}",
                    request.url
                );
            }
        }
    }
    if matches!(sample, Sample::Kanban) {
        check_kanban_v1(&t, &endpoint, &shell, &url).await?;
    }
    if let Some(source) = source {
        let unbound = t
            .api(
                "PUT",
                &format!("/settings/data-bindings/{id}"),
                Some(json!({"bindings":{}})),
            )
            .await?;
        assert_eq!(unbound.status, 200, "{}", unbound.text());
        let removed = t
            .api(
                "DELETE",
                &format!("/settings/data-sources/{}", source.id),
                Some(json!({"expected_version":1})),
            )
            .await?;
        assert!(removed.ok(), "{}", removed.text());
    }
    Ok(())
}

async fn check_kanban_v1(t: &Ctx, endpoint: &str, shell: &str, url: &str) -> Result<(), Error> {
    let seeded = t.api("PUT", endpoint, Some(json!({
        "if_revision":4, "value":{"v":1,"items":[{"id":"v1-card","title":"V1 card","stage":"Doing","custom":"keep"}]}
    }))).await?;
    assert_eq!(seeded.status, 200, "{}", seeded.text());
    let page = t.page().await?;
    page.goto(shell).await?;
    expect(&page.frame_locator(FRAME).locator("body"))
        .to_have_attribute("data-revision", "6")
        .await?;
    assert_eq!(conditional_puts(&page, url), [5]);
    let saved = t.request().get(endpoint).await?.json();
    assert_eq!(
        saved["value"],
        json!({
            "v":2,"items":[{"id":"v1-card","title":"V1 card","stage":"Doing","custom":"keep","labels":[],"activity":[]}]
        })
    );
    Ok(())
}

fn conditional_puts(page: &Page, url: &str) -> Vec<i64> {
    page.requests()
        .iter()
        .filter(|r| r.url == url && r.method == "PUT")
        .map(|r| {
            r.post_data_json().expect("state payload")["if_revision"]
                .as_i64()
                .expect("conditional write")
        })
        .collect()
}

struct OpsSource {
    id: String,
    worker: tokio::task::JoinHandle<()>,
}

impl Drop for OpsSource {
    fn drop(&mut self) {
        self.worker.abort();
    }
}

async fn attach_ops_source(t: &Ctx, id: &str) -> Result<OpsSource, Error> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("loopback listener");
    listener
        .set_nonblocking(true)
        .expect("nonblocking listener");
    let address = listener.local_addr().expect("fixture address");
    let fixture = tokio::net::TcpListener::from_std(listener).expect("async listener");
    // A task inside the same disposable server namespace. Dropping the test runtime stops it.
    let worker = tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = fixture.accept().await else {
                break;
            };
            let mut stream = stream.into_std().expect("fixture stream");
            stream
                .set_nonblocking(false)
                .expect("blocking fixture stream");
            stream
                .set_read_timeout(Some(Duration::from_secs(1)))
                .expect("read timeout");
            let mut request = [0; 4096];
            let Ok(length) = stream.read(&mut request) else {
                continue;
            };
            if !request[..length].starts_with(b"GET /status ") {
                continue;
            }
            let body = r#"{"rows":[{"id":"legacy","name":"Fixture service","status":"healthy","p95_ms":21}]}"#;
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    let source = format!("sample-{}", unique_suffix());
    let created = t
        .api(
            "POST",
            "/settings/data-sources",
            Some(json!({
                "enabled":true, "definition":{
                    "id":source,"org":t.org,"kind":"http","base_url":format!("http://{address}"),
                    "operations":{"status":{"path":"/status"}}
                }
            })),
        )
        .await?;
    assert_eq!(created.status, 201, "{}", created.text());
    let bound = t.api("PUT", &format!("/settings/data-bindings/{id}"), Some(json!({
        "bindings":{"service-status":{"source":source,"operations":["status"],"subscriptions":[]}}
    }))).await?;
    assert_eq!(bound.status, 200, "{}", bound.text());
    Ok(OpsSource { id: source, worker })
}
