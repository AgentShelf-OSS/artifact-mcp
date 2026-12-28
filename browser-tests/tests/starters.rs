// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Neil Blackman
//! Real Starters pages against the disposable browser fixture.

use std::{path::Path, sync::Arc};

use browser_tests::{
    Error, Page, Role, chrome_from_env,
    e2e::{Ctx, Fixture, Identity},
    expect,
    http::Body,
    server::binary_from_env,
};
use serde_json::{Value, json};

const CATALOG: &str = "/starters?catalog=1";
const SAMPLE: &str = "/starters/kanban-tracker";
const FRAME: &str = "#starter-frame";
const CSV_DIALOG: &str = "#starter-csv-confirm";
const KANBAN: &str = include_str!("../../starters/kanban-tracker/index.html");
const TOOL_SAMPLES: [(&str, &str); 4] = [
    ("kanban-tracker", KANBAN),
    (
        "request-queue",
        include_str!("../../starters/request-queue/index.html"),
    ),
    (
        "retro-board",
        include_str!("../../starters/retro-board/index.html"),
    ),
    (
        "ops-dashboard",
        include_str!("../../starters/ops-dashboard/index.html"),
    ),
];

async fn fixture() -> Result<Option<Ctx>, Error> {
    let Some(chrome) = chrome_from_env() else {
        return Ok(None);
    };
    let Some(binary) = binary_from_env().map_err(Error::Launch)? else {
        return Ok(None);
    };
    Ok(Some(Ctx::new(Arc::new(
        Fixture::setup(chrome, binary).await?,
    ))))
}

async fn ready(page: &Page, revision: &str) -> Result<(), Error> {
    let frame = page.frame_locator(FRAME);
    expect(&frame.locator("body"))
        .to_have_attribute("data-revision", revision)
        .await?;
    expect(&frame.locator("#state-status"))
        .to_contain_text("Sample viewer")
        .await
}

async fn assert_no_overflow(page: &Page) -> Result<(), Error> {
    assert_eq!(
        page.evaluate("document.documentElement.scrollWidth <= innerWidth + 1")
            .await?,
        true
    );
    if page.locator(FRAME).count().await? == 1 {
        let body = page.frame_locator(FRAME).locator("body");
        assert_eq!(
            body.evaluate(
                "() => document.documentElement.scrollWidth <= innerWidth + 1",
                Value::Null
            )
            .await?,
            true
        );
    }
    Ok(())
}

#[tokio::test]
async fn authenticated_catalog_preview_assets_and_role_scoped_navigation() -> Result<(), Error> {
    let Some(t) = fixture().await? else {
        return Ok(());
    };
    for path in [
        "/starters",
        CATALOG,
        SAMPLE,
        "/starters/kanban-tracker/preview/",
        "/starters/kanban-tracker/preview/index.html",
    ] {
        let response = t.request_as(&Identity::Anonymous).get(path).await?;
        assert_eq!(response.status, 403, "{path}");
        assert!(
            response
                .header("cache-control")
                .is_some_and(|value| value.split(", ").any(|directive| directive == "no-store"))
        );
        assert!(
            !response.text().contains("data-starter-state-client"),
            "{path}"
        );
    }
    for path in [
        "/starters/unknown",
        "/starters/unknown/preview/",
        "/starters/kanban-tracker/preview/missing.js",
        "/starters/kanban-tracker/preview/manifest.json",
        "/starters/kanban-tracker/preview/%2e%2e%2findex.html",
        "/starters/kanban-tracker/preview/%5Cindex.html",
        "/starters/kanban-tracker/preview//index.html",
    ] {
        let response = t.request().get(path).await?;
        assert_eq!(response.status, 404, "{path}");
        assert!(
            response
                .header("cache-control")
                .is_some_and(|value| value.split(", ").any(|directive| directive == "no-store")),
            "{path}"
        );
    }
    for path in [
        "/starters/kanban-tracker/preview/",
        "/starters/kanban-tracker/preview/index.html",
    ] {
        let response = t.request().get(path).await?;
        assert_eq!(response.status, 200, "{path}");
        assert_eq!(
            response.header("content-type"),
            Some("text/html; charset=utf-8")
        );
        assert_eq!(response.header("x-content-type-options"), Some("nosniff"));
        assert_eq!(response.header("referrer-policy"), Some("no-referrer"));
        assert!(
            response
                .header("cache-control")
                .is_some_and(|value| value.split(", ").any(|directive| directive == "no-store"))
        );
        let csp = response.header("content-security-policy").expect("CSP");
        assert!(csp.starts_with("sandbox allow-scripts; default-src 'none'; connect-src 'none'"));
        assert!(csp.contains("form-action 'none'"));
        assert!(
            !csp.contains("allow-same-origin")
                && !csp.contains("allow-popups")
                && !csp.contains("allow-forms")
        );
        assert_eq!(response.text(), KANBAN);
    }
    let email = "starter-member@example.test";
    let member = t
        .api(
            "POST",
            &format!("/settings/orgs/{}/emails", t.org),
            Some(json!({"email":email})),
        )
        .await?;
    assert_eq!(member.status, 200);
    let folder = t
        .api(
            "POST",
            "/collections",
            Some(json!({"org":t.org,"name":"Release references"})),
        )
        .await?;
    assert_eq!(folder.status, 201, "{}", folder.text());
    let member = t.page_as(Identity::email(email)).await?;
    member.set_viewport(1440, 920, 1.0).await?;
    member.goto("/starters").await?;
    expect(&member.locator("[data-ui=nav-starters]"))
        .to_have_attribute("aria-current", "page")
        .await?;
    expect(&member.locator("[data-ui=nav-administration]"))
        .to_have_count(0)
        .await?;
    expect(&member.locator("#workspace-status"))
        .to_contain_text("My needs-work votes")
        .await?;
    expect(&member.locator("#workspace-status a[href='/?view=hidden']"))
        .to_have_count(0)
        .await?;
    let folder_link = member.get_by_role(Role::new("link").exact_name("Release references"));
    expect(&folder_link)
        .to_have_attribute(
            "href",
            format!(
                "/?org={}&collection={}",
                t.org,
                folder.json()["id"].as_str().unwrap()
            ),
        )
        .await?;
    expect(&member.get_by_role(Role::new("link").exact_name("Unfiled")))
        .to_have_attribute("href", "/?collectionStatus=uncollected")
        .await?;
    Ok(())
}

#[tokio::test]
async fn catalog_filters_restore_on_back_and_prompt_uses_edits_and_keyboard() -> Result<(), Error> {
    let Some(t) = fixture().await? else {
        return Ok(());
    };
    let page = t.page().await?;
    page.add_init_script("Object.defineProperty(navigator, 'clipboard', {value: {writeText: () => Promise.reject(new Error('denied'))}});").await?;
    page.set_viewport(390, 844, 1.0).await?;
    page.goto(CATALOG).await?;
    let search = page.locator("#starter-search");
    let feature = page.locator("#starter-feature");
    let count = page.locator("#starter-count");
    page.keyboard().press("/").await?;
    expect(&search).to_be_focused().await?;
    search.fill("tReLLo").await?;
    feature.select_option(&["csv-export"]).await?;
    page.locator(".starter-tabs [data-kind=document]")
        .click()
        .await?;
    expect(&count).to_have_text("0").await?;
    expect(&page.locator("#starter-empty"))
        .to_be_visible()
        .await?;
    page.locator("#clear-starter-filters").click().await?;
    expect(&search).to_be_focused().await?;
    expect(&count).not().to_have_text("0").await?;

    search.fill("tReLLo").await?;
    feature.select_option(&["csv-export"]).await?;
    page.locator(".starter-tabs [data-kind=tool]")
        .click()
        .await?;
    expect(&count).to_have_text("1").await?;
    let preview = page.get_by_role(Role::new("link").exact_name("Preview Kanban tracker"));
    preview.click().await?;
    ready(&page, "1").await?;
    page.go_back().await?;
    expect(&search).to_have_value("tReLLo").await?;
    preview.click().await?;
    ready(&page, "1").await?;
    let back = page.get_by_role(Role::new("link").exact_name("All starters"));
    back.click().await?;
    expect(&search).to_have_value("tReLLo").await?;
    expect(&feature).to_have_value("csv-export").await?;
    expect(&page.locator(".starter-tabs [data-kind=tool]"))
        .to_have_attribute("aria-pressed", "true")
        .await?;
    let use_starter =
        page.get_by_role(Role::new("button").exact_name("Use starter for Kanban tracker"));
    use_starter.press("Enter").await?;
    let topic = page.locator("#starter-prompt [name=topic]");
    expect(&topic).to_be_focused().await?;
    page.get_by_role(Role::new("button").exact_name("Review prompt"))
        .click()
        .await?;
    expect(&page.locator("#starter-prompt-review"))
        .to_be_hidden()
        .await?;
    page.locator("#starter-example").click().await?;
    page.get_by_role(Role::new("button").exact_name("Review prompt"))
        .click()
        .await?;
    let text = page.locator("#starter-prompt-text");
    expect(&text)
        .to_have_value(include_str!("fixtures/starters/prompts/kanban-tracker.txt").trim_end())
        .await?;
    page.locator("#starter-edit-inputs").click().await?;
    expect(&topic).to_have_value("Product launch board").await?;
    topic.fill("Release plan {{sources}}").await?;
    expect(&page.locator("dialog[open]"))
        .to_have_count(0)
        .await?;
    expect(&page.locator("#starter-prompt-sample"))
        .to_be_visible()
        .await?;
    assert!(
        text.input_value()
            .await?
            .contains("Release plan {{sources}}")
    );
    text.fill("My edited prompt").await?;
    page.locator("#starter-copy-prompt").click().await?;
    expect(&page.locator("#starter-copy-status"))
        .to_contain_text("Prompt selected")
        .await?;
    assert_eq!(page.evaluate("document.activeElement.value.slice(document.activeElement.selectionStart, document.activeElement.selectionEnd)").await?, "My edited prompt");
    assert_no_overflow(&page).await?;
    assert_eq!(
        page.evaluate("document.querySelector('#starter-prompt').scrollWidth <= document.querySelector('#starter-prompt').clientWidth + 1").await?,
        true
    );
    page.keyboard().press("Escape").await?;
    expect(&use_starter).to_be_focused().await?;

    // Try sample and All starters are separate documents. The tab-scoped handoff must
    // preserve both the prompt inputs and a hand-edited prompt across each navigation.
    use_starter.click().await?;
    topic.fill("Release coordination").await?;
    page.locator("#starter-prompt [name=audience]")
        .fill("Launch team")
        .await?;
    page.locator("#starter-prompt [name=sources]")
        .fill("Schedule and sign-off criteria")
        .await?;
    page.get_by_role(Role::new("button").exact_name("Review prompt"))
        .click()
        .await?;
    text.fill("Manually edited release prompt").await?;
    page.locator("#starter-prompt-sample").click().await?;
    ready(&page, "1").await?;
    page.locator(".starter-title [data-use-starter]")
        .click()
        .await?;
    expect(&page.locator("#starter-prompt [name=topic]"))
        .to_have_value("Release coordination")
        .await?;
    expect(&page.locator("#starter-prompt [name=audience]"))
        .to_have_value("Launch team")
        .await?;
    expect(&page.locator("#starter-prompt [name=sources]"))
        .to_have_value("Schedule and sign-off criteria")
        .await?;
    expect(&page.locator("#starter-prompt-text"))
        .to_have_value("Manually edited release prompt")
        .await?;
    page.locator("#starter-prompt-all").click().await?;
    page.locator("[data-starter=kanban-tracker] [data-select-starter]")
        .click()
        .await?;
    page.locator("[data-starter=kanban-tracker] [data-use-starter]")
        .click()
        .await?;
    expect(&page.locator("#starter-prompt [name=topic]"))
        .to_have_value("Release coordination")
        .await?;
    expect(&page.locator("#starter-prompt-text"))
        .to_have_value("Manually edited release prompt")
        .await?;
    page.keyboard().press("Escape").await?;
    Ok(())
}

async fn edit_kanban(page: &Page, title: &str) -> Result<(), Error> {
    let frame = page.frame_locator(FRAME);
    frame
        .locator("[data-item=draft] [data-edit]")
        .first()
        .click()
        .await?;
    frame
        .get_by_role(Role::new("textbox").exact_name("Title"))
        .fill(title)
        .await?;
    frame
        .get_by_role(Role::new("button").exact_name("Apply"))
        .press("Enter")
        .await
}

#[tokio::test]
async fn preview_conflicts_reminders_and_session_isolation() -> Result<(), Error> {
    let Some(t) = fixture().await? else {
        return Ok(());
    };
    let key = t.publisher_key().await?;
    let artifact = t
        .publish(&key, "Stored fixture board", KANBAN, None)
        .await?;
    let id = artifact["id"].as_str().expect("fixture id");
    let endpoint = format!("/{id}/state/board");
    let before = json!({"v":2,"items":[{"id":"one","title":"Durable fixture"}]});
    assert_eq!(
        t.api(
            "PUT",
            &endpoint,
            Some(json!({"if_revision":0,"value":before}))
        )
        .await?
        .status,
        200
    );

    let seeded = t.request().get(&endpoint).await?.json();
    let page = t.page().await?;
    page.set_viewport(1440, 920, 1.0).await?;
    page.goto(SAMPLE).await?;
    ready(&page, "1").await?;
    let sandbox = page.locator(FRAME);
    expect(&sandbox)
        .to_have_attribute("sandbox", "allow-scripts")
        .await?;
    let body = page.frame_locator(FRAME).locator("body");
    let isolation = body
        .evaluate(
            r#"async () => {
      const checks = {origin: self.origin};
      try { document.cookie; checks.cookies = true; } catch (_) { checks.cookies = false; }
      try { parent.document; checks.parent = true; } catch (_) { checks.parent = false; }
      return checks;
    }"#,
            Value::Null,
        )
        .await?;
    assert_eq!(
        isolation,
        json!({"origin":"null","cookies":false,"parent":false})
    );
    // The teammate edits while this tab's editor is open. The starter skips its
    // background re-read during an open dialog, so the save conflicts and merges.
    let frame = page.frame_locator(FRAME);
    frame
        .locator("[data-item=draft] [data-edit]")
        .first()
        .click()
        .await?;
    page.locator("#starter-teammate").click().await?;
    frame
        .get_by_role(Role::new("textbox").exact_name("Title"))
        .fill("Changed only in this tab")
        .await?;
    frame
        .get_by_role(Role::new("button").exact_name("Apply"))
        .press("Enter")
        .await?;
    ready(&page, "3").await?;
    expect(&frame.locator("[data-item=prototype]"))
        .to_contain_text("Moved to Done · maya.chen")
        .await?;
    page.locator("#starter-inspect").click().await?;
    expect(&page.locator("#starter-activity"))
        .to_contain_text("Conflict on org/board")
        .await?;

    let edit = frame.locator("[data-item=draft] [data-edit]").first();
    edit.click().await?;
    let next_month = page
        .evaluate("new Date(Date.now() + 31 * 86400000).toISOString().slice(0,10)")
        .await?;
    frame
        .locator("#editor [name=due]")
        .fill(next_month.as_str().unwrap())
        .await?;
    frame.locator("#save-item").press("Enter").await?;
    ready(&page, "4").await?;
    frame
        .locator("[data-item=draft]")
        .get_by_role(Role::new("button").exact_name("Remind at 9 am"))
        .click()
        .await?;
    expect(&frame.locator("#reminder-status"))
        .to_have_text("Due-date reminder scheduled.")
        .await?;
    expect(&page.locator("#starter-activity"))
        .to_contain_text("Scheduled local reminder due.draft")
        .await?;
    frame
        .locator("[data-item=draft]")
        .get_by_role(Role::new("button").exact_name("Clear reminder"))
        .click()
        .await?;
    expect(&page.locator("#starter-activity"))
        .to_contain_text("Cleared local reminder due.draft")
        .await?;

    let tab = t.page().await?;
    tab.goto(SAMPLE).await?;
    ready(&tab, "1").await?;
    expect(&tab.frame_locator(FRAME).locator("[data-item=draft]"))
        .to_contain_text("Draft launch copy")
        .await?;
    page.locator("#starter-reset").click().await?;
    ready(&page, "1").await?;
    expect(&frame.locator("[data-item=prototype]"))
        .to_contain_text("Design")
        .await?;
    expect(&page.locator("#starter-activity"))
        .not()
        .to_contain_text("Scheduled local reminder")
        .await?;

    edit_kanban(&page, "Discard on reload").await?;
    ready(&page, "2").await?;
    page.reload().await?;
    ready(&page, "1").await?;
    edit_kanban(&page, "Discard on Back").await?;
    ready(&page, "2").await?;
    page.goto("/starters/ops-dashboard").await?;
    ready(&page, "1").await?;
    expect(&page.frame_locator(FRAME).locator("#tool-status"))
        .to_have_text("14 services from the status binding")
        .await?;
    // Every tool sample now ships a teammate fixture, including ops notes.
    expect(&page.locator("#starter-teammate"))
        .to_have_count(1)
        .await?;
    page.go_back().await?;
    ready(&page, "1").await?;
    expect(&frame.locator("[data-item=draft]"))
        .to_contain_text("Draft launch copy")
        .await?;
    let durable = t.request().get(&endpoint).await?.json();
    assert_eq!(durable, seeded);
    for browser_page in [&page, &tab] {
        for request in browser_page.requests() {
            if request.url.starts_with("data:") {
                continue;
            }
            assert_eq!(request.method, "GET", "{}", request.url);
            let path = request.url.strip_prefix(t.base_url()).unwrap_or("");
            // Only the parent workspace can load its font and fingerprinted
            // styles/scripts. The sandbox still gets no subresource requests.
            let parent_asset = request.frame_id.as_deref() == Some(browser_page.main_frame_id())
                && match (path, request.resource_type.as_str()) {
                    ("/fonts/fraunces-v1.woff2", "Font") => true,
                    (path, kind) => path
                        .strip_prefix("/assets/")
                        .and_then(|suffix| suffix.split_once('/'))
                        .is_some_and(|(digest, file)| {
                            digest.len() == 64
                                && digest.bytes().all(|byte| byte.is_ascii_hexdigit())
                                && matches!(
                                    (file, kind),
                                    ("portal.css" | "workspace.css", "Stylesheet")
                                        | ("workspace.js", "Script")
                                )
                        }),
                };
            let sample_navigation = request.is_navigation
                && matches!(
                    path,
                    SAMPLE
                        | "/starters/kanban-tracker/preview/"
                        | "/starters/ops-dashboard"
                        | "/starters/ops-dashboard/preview/"
                );
            assert!(
                parent_asset || sample_navigation,
                "{} {}",
                request.resource_type,
                request.url
            );
        }
    }
    Ok(())
}

const CAPTURE_BLOBS: &str = r#"
if (self === top) {
  window.csvFiles = [];
  const create = URL.createObjectURL.bind(URL);
  URL.createObjectURL = blob => {
    const url = create(blob);
    if (blob.type.startsWith("text/csv")) {
      const record = { type: blob.type, url, bytes: null };
      window.csvFiles.push(record);
      blob.text().then(bytes => record.bytes = bytes);
    }
    return url;
  };
  document.addEventListener("click", event => {
    const file = window.csvFiles.find(file => file.url === event.target.href);
    if (file) file.filename = event.target.download;
  }, true);
}
"#;

async fn request_csv(page: &Page, payload: Value) -> Result<(), Error> {
    page.frame_locator(FRAME)
        .locator("body")
        .evaluate("(_, data) => parent.postMessage(data, '*')", payload)
        .await?;
    Ok(())
}

#[tokio::test]
async fn preview_csv_requires_fresh_confirmation_and_exports_edited_bytes() -> Result<(), Error> {
    let Some(t) = fixture().await? else {
        return Ok(());
    };
    let page = t.page().await?;
    page.set_viewport(1440, 920, 1.0).await?;
    page.add_init_script(CAPTURE_BLOBS).await?;
    page.goto(SAMPLE).await?;
    ready(&page, "1").await?;
    let dialog = page.locator(CSV_DIALOG);
    let frame = page.frame_locator(FRAME);
    let export = frame.locator("#export-csv");
    let invalid =
        json!({"type":"download:csv","filename":"../bad.csv","rows":[["Title"],["Other"]]});
    request_csv(&page, invalid).await?;
    page.evaluate(
        "postMessage({type:'download:csv',filename:'foreign.csv',rows:[['Title']]}, '*')",
    )
    .await?;
    // Marker from the active frame follows the invalid request on the same message queue.
    request_csv(&page, json!({"type":"state:get","key":"board"})).await?;
    page.locator("#starter-inspect").click().await?;
    expect(&page.locator("#starter-activity li").first())
        .to_contain_text("Read org/board")
        .await?;
    expect(&dialog).to_be_hidden().await?;
    edit_kanban(&page, "  =RÉSUMÉ, \"quoted\"").await?;
    ready(&page, "2").await?;

    export.click().await?;
    expect(&dialog).to_be_visible().await?;
    expect(&dialog)
        .to_contain_text("kanban-tracker.csv")
        .await?;
    page.locator("#starter-csv-cancel").click().await?;
    expect(&dialog).to_be_hidden().await?;
    export.click().await?;
    expect(&dialog).to_be_visible().await?;
    page.keyboard().press("Escape").await?;
    expect(&dialog).to_be_hidden().await?;
    assert_eq!(page.evaluate("window.csvFiles.length").await?, 0);

    export.click().await?;
    expect(&dialog).to_be_visible().await?;
    page.evaluate("document.querySelector('#starter-csv-download').click()")
        .await?;
    expect(&dialog).to_be_visible().await?;
    assert_eq!(page.evaluate("window.csvFiles.length").await?, 0);
    page.locator("#starter-csv-download").click().await?;
    expect(&dialog).to_be_hidden().await?;
    let exported = page
        .wait_for_function("() => csvFiles[0]?.bytes ? csvFiles[0] : null", &[])
        .await
        .map_err(|error| {
            Error::Assertion(format!(
                "{error}. Browser exceptions: {:?}",
                page.page_errors()
            ))
        })?;
    assert_eq!(exported["filename"], "kanban-tracker.csv");
    assert_eq!(exported["type"], "text/csv;charset=utf-8");
    let bytes = exported["bytes"].as_str().unwrap();
    assert!(bytes.starts_with("\"Title\",\"Stage\",\"Labels\",\"Due date\"\r\n"));
    assert!(bytes.contains("\"'=RÉSUMÉ, \"\"quoted\"\"\",\"To do\""));
    assert!(bytes.contains("Review prototype"));
    assert!(!bytes.contains("sample-viewer"));
    ready(&page, "2").await?;

    request_csv(&page, json!({"type":"download:csv","filename":"newline.csv","rows":[["Header"],["\t=SUM(1,2)\nnext"]]})).await?;
    expect(&dialog).to_be_visible().await?;
    page.locator("#starter-csv-download").click().await?;
    let newline = page
        .wait_for_function("() => csvFiles[1]?.bytes ? csvFiles[1] : null", &[])
        .await?;
    assert_eq!(newline["bytes"], "\"Header\"\r\n\"'\t=SUM(1,2)\nnext\"\r\n");

    export.click().await?;
    expect(&dialog).to_be_visible().await?;
    page.evaluate(
        r#"(() => {
      window.oldSample = document.querySelector('#starter-frame').contentWindow;
      document.querySelector('#starter-reset').click();
      dispatchEvent(new MessageEvent('message', {origin:'null', source:oldSample,
        data:{type:'download:csv',filename:'stale.csv',rows:[['stale']]}}));
    })()"#,
    )
    .await?;
    ready(&page, "1").await?;
    expect(&dialog).to_be_hidden().await?;
    assert_eq!(page.evaluate("window.csvFiles.length").await?, 2);
    Ok(())
}

#[tokio::test]
async fn each_tool_can_export_and_simulate_a_teammate() -> Result<(), Error> {
    let Some(t) = fixture().await? else {
        return Ok(());
    };
    let page = t.page().await?;
    page.set_viewport(1440, 920, 1.0).await?;
    page.add_init_script(CAPTURE_BLOBS).await?;
    for (slug, header, row, count) in [
        (
            "kanban-tracker",
            "Title",
            "Draft launch copy",
            "16 data rows",
        ),
        (
            "request-queue",
            "Request",
            "Read-only analytics access",
            "12 data rows",
        ),
        (
            "retro-board",
            "Note",
            "Handoffs went smoothly",
            "11 data rows",
        ),
        (
            "ops-dashboard",
            "Service",
            "Review the morning backlog",
            "14 data rows",
        ),
    ] {
        page.goto(&format!("/starters/{slug}")).await?;
        ready(&page, "1").await?;
        let frame = page.frame_locator(FRAME);
        if slug == "ops-dashboard" {
            expect(&frame.locator("#tool-status"))
                .to_contain_text("14 services")
                .await?;
        }
        frame.locator("#export-csv").click().await?;
        let dialog = page.locator(CSV_DIALOG);
        expect(&dialog).to_contain_text(count).await?;
        page.locator("#starter-csv-download").press("Enter").await?;
        let exported = page
            .wait_for_function("() => csvFiles[0]?.bytes ? csvFiles[0] : null", &[])
            .await?;
        assert_eq!(exported["filename"], format!("{slug}.csv"));
        let bytes = exported["bytes"].as_str().expect("CSV bytes");
        assert!(bytes.starts_with(&format!("\"{header}\",")));
        assert!(bytes.contains(row));
        assert!(!bytes.contains("sample-viewer") && !bytes.contains("sample-teammate"));
        ready(&page, "1").await?;
        page.locator("#starter-inspect").press("Enter").await?;
        page.locator("#starter-teammate").press("Enter").await?;
        expect(&page.locator("#starter-activity"))
            .to_contain_text("Teammate edited org/")
            .await?;
        expect(&page.locator("#starter-stage-status"))
            .to_contain_text("A teammate edited a record.")
            .await?;
    }
    Ok(())
}

async fn capture(page: &Page, dir: &Path, name: &str) -> Result<(), Error> {
    page.evaluate("document.fonts.ready.then(() => true)")
        .await?;
    let png = page.screenshot().await?;
    let path = dir.join(name);
    std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::write(&path, png))
        .map_err(|error| Error::Protocol(format!("{}: {error}", path.display())))
}

async fn assert_cover_fits(page: &Page, slug: &str) -> Result<(), Error> {
    let cover = page.locator(&format!("#starter-detail-{slug} .starter-cover"));
    expect(&cover).to_be_visible().await?;
    let problems = cover
        .evaluate(
            r#"cover => {
                const bounds = cover.getBoundingClientRect();
                const walker = document.createTreeWalker(cover, NodeFilter.SHOW_TEXT);
                const text = [];
                const problems = [];
                while (walker.nextNode()) {
                    const node = walker.currentNode;
                    const label = node.textContent.trim();
                    if (!label) continue;
                    const range = document.createRange();
                    range.selectNodeContents(node);
                    const rects = [...range.getClientRects()];
                    if (!rects.length || (node.parentElement.matches(
                        '.cover-scores div > span:last-child, .cover-metric strong, ' +
                        '.cover-total strong:last-child, .cover-badge, [data-cover="ops"] li > span:last-child'
                    ) && rects.length !== 1)) problems.push(label);
                    for (const rect of rects) {
                        if (rect.bottom > bounds.bottom + 1 || rect.right > bounds.right + 1 ||
                            rect.top < bounds.top - 1 || rect.left < bounds.left - 1 ||
                            rect.width <= 0 || rect.height <= 0) {
                            problems.push(label);
                        }
                        for (const other of text) {
                            if (Math.min(rect.right, other.rect.right) - Math.max(rect.left, other.rect.left) > 1 &&
                                Math.min(rect.bottom, other.rect.bottom) - Math.max(rect.top, other.rect.top) > 1) {
                                problems.push(label + ' overlaps ' + other.label);
                            }
                        }
                    }
                    text.push(...rects.map(rect => ({rect, label})));
                }
                return text.length ? problems : ['Cover has no rendered text'];
            }"#,
            Value::Null,
        )
        .await?;
    assert_eq!(problems, json!([]), "{slug} cover");
    Ok(())
}

async fn assert_keyboard_outline(page: &Page, selector: &str) -> Result<(), Error> {
    let outline = page
        .locator(selector)
        .evaluate(
            r#"element => {
                const style = getComputedStyle(element);
                return [style.outlineStyle, style.outlineWidth, style.outlineColor];
            }"#,
            Value::Null,
        )
        .await?;
    assert_eq!(outline[0], "solid", "{selector}");
    assert_eq!(outline[1], "2px", "{selector}");
    assert_ne!(outline[2], "rgba(0, 0, 0, 0)", "{selector}");
    Ok(())
}

#[tokio::test]
async fn responsive_gallery_and_samples_in_both_layouts_and_themes() -> Result<(), Error> {
    let Some(t) = fixture().await? else {
        return Ok(());
    };
    let page = t.page().await?;
    let evidence = Path::new(env!("CARGO_TARGET_TMPDIR")).join("ui-evidence");
    for layout in ["library"] {
        for theme in ["light", "dark"] {
            let saved = t
                .request()
                .send(
                    "PATCH",
                    "/api/me/appearance",
                    Some(Body::Json(json!({
                        "workspaceLayout": layout, "libraryTheme": theme, "studioTheme": theme
                    }))),
                    &[
                        ("X-Artifact-Mutation", "1"),
                        ("Sec-Fetch-Site", "same-origin"),
                    ],
                )
                .await?;
            assert_eq!(saved.status, 200, "{}", saved.text());
            for (width, height) in [(320, 780), (390, 844), (768, 900), (1024, 900), (1440, 920)] {
                page.set_viewport(width, height, 1.0).await?;
                page.goto(CATALOG).await?;
                expect(&page.locator("html"))
                    .to_have_attribute("data-workspace-layout", layout)
                    .await?;
                expect(&page.locator("html"))
                    .to_have_attribute("data-theme", theme)
                    .await?;
                assert_no_overflow(&page).await?;
                assert_eq!(
                    page.evaluate(
                        r#"
                    document.documentElement.lang === 'en' &&
                    [...document.querySelectorAll('input, textarea, select')].every(e =>
                        e.labels?.length || e.getAttribute('aria-label'))
                "#
                    )
                    .await?,
                    true
                );
                expect(&page.locator("#starter-feature option[data-label]"))
                    .to_have_count(13)
                    .await?;
                expect(&page.locator(".starter-tabs [data-kind=document] small"))
                    .to_have_text("6")
                    .await?;
                expect(&page.locator(".starter-tabs [data-kind=tool] small"))
                    .to_have_text("4")
                    .await?;
                let record = [320, 390, 1440].contains(&width);
                if record {
                    capture(
                        &page,
                        &evidence,
                        &format!("starters-catalog-{layout}-{theme}-{width}.png"),
                    )
                    .await?;
                }
                expect(&page.locator(".starter-thumbnail > svg"))
                    .to_have_count(10)
                    .await?;
                if width <= 390 {
                    page.locator("#starter-feature").press("Tab").await?;
                    let all = ".starter-tabs [data-kind=all]";
                    expect(&page.locator(all)).to_be_focused().await?;
                    assert_keyboard_outline(&page, all).await?;
                    for _ in 0..3 {
                        page.keyboard().press("Tab").await?;
                    }
                    let first = ".starter-card[data-starter=decision-brief]";
                    expect(&page.locator(&format!("{first} .starter-select")))
                        .to_be_focused()
                        .await?;
                    assert_keyboard_outline(&page, first).await?;
                    capture(
                        &page,
                        &evidence,
                        &format!("starters-keyboard-{layout}-{theme}-{width}.png"),
                    )
                    .await?;
                }
                for slug in [
                    "decision-brief",
                    "report-audit",
                    "quote-proposal",
                    "guide-runbook",
                    "story-themed-ereader",
                    "kanban-tracker",
                    "request-queue",
                    "retro-board",
                    "ops-dashboard",
                    "dashboard-snapshot",
                ] {
                    page.locator(&format!(
                        ".starter-card[data-starter='{slug}'] .starter-select"
                    ))
                    .press("Enter")
                    .await?;
                    assert_cover_fits(&page, slug).await?;
                }
                let metric = page.locator(".starter-detail:not([hidden]) .cover-metric strong");
                expect(&metric).to_have_text("520").await?;
                assert_eq!(
                    metric
                        .evaluate(
                            "element => element.getBoundingClientRect().height >= 16",
                            Value::Null
                        )
                        .await?,
                    true,
                    "dashboard value at {width}px, {layout}/{theme}"
                );
                if record {
                    page.evaluate(
                        r#"document.querySelector('.starter-detail:not([hidden]) .starter-cover')
                            .scrollIntoView({block: 'center', behavior: 'instant'})"#,
                    )
                    .await?;
                    capture(
                        &page,
                        &evidence,
                        &format!("starters-dashboard-cover-{layout}-{theme}-{width}.png"),
                    )
                    .await?;
                }
                let option = page
                    .get_by_role(Role::new("button").exact_name("Open details for Decision brief"));
                option.press("Enter").await?;
                expect(&option)
                    .to_have_attribute("aria-pressed", "true")
                    .await?;
                expect(&page.locator("#starter-detail-title-decision-brief"))
                    .to_be_focused()
                    .await?;
                page.keyboard().press("Tab").await?;
                let preview =
                    page.get_by_role(Role::new("link").exact_name("Preview Decision brief"));
                expect(&preview).to_be_focused().await?;
                preview.press("Enter").await?;
                expect(
                    &page
                        .frame_locator(FRAME)
                        .get_by_role(Role::new("heading").level(1)),
                )
                .to_be_visible()
                .await?;
                assert_no_overflow(&page).await?;
                if record {
                    capture(
                        &page,
                        &evidence,
                        &format!("starters-document-{layout}-{theme}-{width}.png"),
                    )
                    .await?;
                }
                page.goto(SAMPLE).await?;
                ready(&page, "1").await?;
                assert_no_overflow(&page).await?;
                if record {
                    capture(
                        &page,
                        &evidence,
                        &format!("starters-tool-{layout}-{theme}-{width}.png"),
                    )
                    .await?;
                    page.locator(".starter-title [data-use-starter]")
                        .click()
                        .await?;
                    expect(&page.locator("#starter-prompt [name=topic]"))
                        .to_be_focused()
                        .await?;
                    page.locator("#starter-example").click().await?;
                    page.get_by_role(Role::new("button").exact_name("Review prompt"))
                        .click()
                        .await?;
                    capture(
                        &page,
                        &evidence,
                        &format!("starters-prompt-{layout}-{theme}-{width}.png"),
                    )
                    .await?;
                    page.keyboard().press("Escape").await?;
                }
            }
        }
    }
    Ok(())
}

#[tokio::test]
async fn integrated_ten_catalog_and_runbook() -> Result<(), Error> {
    let Some(t) = fixture().await? else {
        return Ok(());
    };
    macro_rules! example {
        ($slug:literal) => {
            (
                $slug,
                include_str!(concat!("fixtures/starters/prompts/", $slug, ".txt")),
            )
        };
    }
    let expected = [
        (
            example!("decision-brief"),
            "[data-cover=brief] meter[value='4.45']",
        ),
        (
            example!("report-audit"),
            "[data-cover=report] [data-status=resolved]",
        ),
        (
            example!("dashboard-snapshot"),
            "[data-cover=snapshot] svg .cover-chart-line",
        ),
        (
            example!("quote-proposal"),
            "[data-cover=proposal] .cover-total",
        ),
        (
            example!("guide-runbook"),
            "[data-cover=runbook] [data-done]",
        ),
        (
            example!("story-themed-ereader"),
            "[data-cover=reader] .reader-cover-art",
        ),
        (
            example!("kanban-tracker"),
            "[data-cover=kanban] .cover-lane",
        ),
        (
            example!("request-queue"),
            "[data-cover=queue] [data-status=Pending]",
        ),
        (example!("retro-board"), "[data-cover=retro] .cover-lane"),
        (
            example!("ops-dashboard"),
            "[data-cover=ops] [data-status=degraded]",
        ),
    ];
    let page = t.page().await?;
    page.goto(CATALOG).await?;
    expect(&page.locator("#starter-count"))
        .to_have_text("10")
        .await?;
    for ((slug, snapshot), miniature) in expected {
        let card = page.locator(&format!(".starter-card[data-starter='{slug}']"));
        card.locator("[data-select-starter]").click().await?;
        expect(
            &page
                .locator(&format!("#starter-detail-{slug}"))
                .locator(miniature)
                .first(),
        )
        .to_be_visible()
        .await?;
        page.locator(&format!("#starter-detail-{slug} [data-use-starter]"))
            .click()
            .await?;
        page.locator("#starter-example").click().await?;
        page.get_by_role(Role::new("button").exact_name("Review prompt"))
            .click()
            .await?;
        expect(&page.locator("#starter-prompt-text"))
            .to_have_value(snapshot.trim_end())
            .await?;
        page.keyboard().press("Escape").await?;
        assert_eq!(
            t.request()
                .get(&format!("/starters/{slug}/preview/"))
                .await?
                .status,
            200
        );
    }
    page.goto("/starters/story-themed-ereader").await?;
    let reader = page.frame_locator(FRAME);
    expect(&reader.locator(".wordmark b"))
        .to_have_text("The Bell at Low Tide")
        .await?;
    reader.locator("#next").click().await?;
    expect(&reader.locator(".chapter-head h1"))
        .to_have_text("Below the line")
        .await?;
    assert_eq!(
        reader
            .locator("body")
            .evaluate("() => location.hash", Value::Null)
            .await?,
        "#chapter-2"
    );
    reader
        .locator("#chapter-note")
        .fill("The bell followed the hidden channel.")
        .await?;
    reader
        .locator("#chapter-text p")
        .first()
        .evaluate(
            "el => { const text = el.firstChild; const range = document.createRange(); range.setStart(text, 0); range.setEnd(text, Math.min(34, text.length)); getSelection().removeAllRanges(); getSelection().addRange(range); }",
            Value::Null,
        )
        .await?;
    reader.locator("#mark-passage").click().await?;
    expect(&reader.locator("#chapter-text mark"))
        .to_be_visible()
        .await?;
    page.locator("#starter-inspect").click().await?;
    expect(&page.locator("#starter-activity"))
        .to_contain_text("Wrote viewer/reading, revision 3")
        .await?;
    reader.locator("#previous").click().await?;
    reader.locator("#next").click().await?;
    expect(&reader.locator("#chapter-note"))
        .to_have_value("The bell followed the hidden channel.")
        .await?;
    expect(&reader.locator("#chapter-text mark"))
        .to_be_visible()
        .await?;
    page.goto("/starters/guide-runbook").await?;
    page.locator("#starter-inspect").click().await?;
    expect(&page.locator("#starter-activity"))
        .to_contain_text("Read viewer/progress, revision 0")
        .await?;
    let frame = page.frame_locator(FRAME);
    let checkbox = frame.get_by_role(Role::new("checkbox")).first();
    expect(&checkbox).not().to_be_checked().await?;
    checkbox.click().await?;
    expect(&checkbox).to_be_checked().await?;
    expect(&page.locator("#starter-activity"))
        .to_contain_text("Wrote viewer/progress, revision 1")
        .await?;
    page.locator("#starter-reset").click().await?;
    expect(&checkbox).not().to_be_checked().await?;
    Ok(())
}

#[tokio::test]
async fn integrated_ten_csv() -> Result<(), Error> {
    let Some(t) = fixture().await? else {
        return Ok(());
    };
    let publisher = t.publisher_key().await?;
    for (slug, source) in TOOL_SAMPLES {
        let (version, key, record) = match slug {
            "kanban-tracker" => (
                2,
                "board",
                json!({"id":"fixture","title":"Export, kanban","stage":"Doing","actor":"private-fixture-handle"}),
            ),
            "request-queue" => (
                1,
                "requests",
                json!({"id":"fixture","title":"Export, request","status":"Pending","submitter":"private-fixture-handle"}),
            ),
            "retro-board" => (
                1,
                "retro",
                json!({"id":"fixture","title":"Export, retro","lane":"Improve","votes":["private-fixture-handle"]}),
            ),
            _ => (
                1,
                "notes",
                json!({"id":"fixture","note":"Export, ops","author":"private-fixture-handle"}),
            ),
        };
        let artifact = t.publish(&publisher, slug, source, None).await?;
        let id = artifact["id"].as_str().expect("published id");
        let state = format!("/{id}/state/{key}");
        let value = json!({"v":version,"items":[record]});
        assert_eq!(
            t.api("PUT", &state, Some(json!({"if_revision":0,"value":value})))
                .await?
                .status,
            200
        );
        let page = t.page().await?;
        page.add_init_script(CAPTURE_BLOBS).await?;
        page.goto(&format!("/{id}")).await?;
        let export = page.frame_locator("#vframe").locator("#export-csv");
        export.click().await?;
        let dialog = page.locator("dialog[open]");
        expect(&dialog)
            .to_contain_text(format!("{slug}.csv"))
            .await?;
        page.keyboard().press("Escape").await?;
        expect(&dialog).to_have_count(0).await?;
        assert_eq!(page.evaluate("window.csvFiles.length").await?, 0);
        export.click().await?;
        dialog.locator("button[type=submit]").click().await?;
        let exported = page
            .wait_for_function("() => csvFiles[0]?.bytes ? csvFiles[0] : null", &[])
            .await?;
        assert_eq!(exported["filename"], format!("{slug}.csv"));
        let text = exported["bytes"].as_str().expect("CSV text");
        assert!(text.contains("\"Export, "));
        assert!(!text.contains("private-fixture-handle"));
        let saved = t.request().get(&state).await?.json();
        assert_eq!(saved["revision"], 1);
        assert_eq!(saved["value"], value);
        page.close().await;
    }
    Ok(())
}
