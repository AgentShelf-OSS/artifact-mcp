// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Neil Blackman
//! `artifact viewer`, from `playwright/tests/02-viewer.spec.mjs`.

use std::time::Duration;

use browser_tests::e2e::{Case, Ctx, Identity, encode_component, now_millis};
use browser_tests::{Error, LogEntry, Page, Role, e2e_case, expect, poll, regex};
use serde_json::{Value, json};

use crate::press_control;

const SPEC: &str = "02-viewer";

pub fn cases() -> Vec<Case> {
    vec![
        e2e_case!(
            SPEC,
            "viewer identity and private state stay isolated while org state is shared",
            identity_and_private_state
        ),
        e2e_case!(
            SPEC,
            "shell saves state across reload and another browser in the same organization",
            state_across_reload_and_browsers
        ),
        e2e_case!(
            SPEC,
            "shell renders, iframe is sandboxed without allow-same-origin",
            iframe_is_sandboxed
        ),
        e2e_case!(
            SPEC,
            "same-document artifact links do not show the external-link confirmation",
            same_document_links
        ),
        e2e_case!(
            SPEC,
            "viewer chrome keeps menus, focus, and mobile targets predictable",
            viewer_chrome
        ),
        e2e_case!(
            SPEC,
            "viewer dialogs open in place, so an early click is not lost",
            dialogs_open_in_place
        ),
        e2e_case!(
            SPEC,
            "anchored comment composer keeps a v2 draft separate from prompt copy",
            anchored_composer_draft
        ),
        e2e_case!(
            SPEC,
            "anchored composer stays centered at desktop, tablet, and mobile sizes",
            anchored_composer_clamped
        ),
        e2e_case!(
            SPEC,
            "raw delivery carries the CSP sandbox and never allow-same-origin",
            raw_csp_sandbox
        ),
        e2e_case!(SPEC, "download returns an attachment", download_attachment),
        e2e_case!(
            SPEC,
            "CSV download requires fresh confirmation and saves the exact bytes",
            csv_confirmation
        ),
        e2e_case!(
            SPEC,
            "CSV requests are frame-scoped and pending confirmation expires on navigation",
            csv_frame_lifecycle
        ),
        e2e_case!(
            SPEC,
            "Text download requires confirmation and saves the exact text; HTML is refused",
            text_confirmation
        ),
        e2e_case!(
            SPEC,
            "history lists revisions after an update",
            history_after_update
        ),
        e2e_case!(
            SPEC,
            "panel-only feedback links preserve named feedback precedence",
            feedback_panel_links
        ),
        e2e_case!(
            SPEC,
            "discussion details expose guarded policy controls without an untrusted thread link",
            discussion_details
        ),
        e2e_case!(
            SPEC,
            "an artifact owner can manage discussion status while a same-org non-owner cannot",
            discussion_owner_only
        ),
    ]
}

fn id_of(artifact: &Value) -> String {
    artifact["id"].as_str().unwrap_or("").to_owned()
}

fn parse_json(text: Option<String>) -> Result<Value, Error> {
    let text = text.unwrap_or_default();
    serde_json::from_str(&text).map_err(|error| Error::Protocol(format!("{text:?}: {error}")))
}

/// Console errors (Playwright's `console` events of type `error`), plus uncaught exceptions
/// (`pageerror`) when `with_page_errors`, without the expected `status of 503` resource errors.
fn console_errors(page: &Page, with_page_errors: bool) -> Vec<String> {
    page.log()
        .into_iter()
        .filter_map(|entry| match entry {
            LogEntry::Console { level, text, .. } if level == "error" => Some(text),
            LogEntry::Exception { text, .. } if with_page_errors => Some(text),
            _ => None,
        })
        .filter(|message| !message.contains("status of 503"))
        .collect()
}

fn is_viewer_handle(id: &str) -> bool {
    // `/^[a-f0-9]{16}$/`
    id.len() == 16
        && id
            .bytes()
            .all(|byte| matches!(byte, b'a'..=b'f' | b'0'..=b'9'))
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64().is_some_and(|n| n != 0.0),
        Value::String(text) => !text.is_empty(),
        _ => true,
    }
}

const SCOPED_STATE_HTML: &str = r#"<!doctype html><body>
        <output id="ready"></output><output id="private">Loading</output><output id="shared">Loading</output>
        <input id="note" aria-label="Note"><button id="save-private">Save private note</button><button id="save-shared">Share note</button>
        <script>
          addEventListener('message', event => {
            if (event.source !== parent) return;
            const m = event.data;
            if (m?.type === 'state:ready' && m.enabled) {
              document.querySelector('#ready').textContent = JSON.stringify(m);
              for (const scope of ['viewer','org']) parent.postMessage({type:'state:get',scope,key:'note'},'*');
            }
            if (m?.type === 'state:value') document.querySelector(m.scope === 'viewer' ? '#private' : '#shared').textContent = m.value ?? 'Empty';
            if (m?.type === 'state:saved') document.body.setAttribute('data-saved-' + m.scope, String(m.revision));
            if (m?.type === 'state:error') document.body.setAttribute('data-state-error', m.reason);
          });
          document.querySelector('#save-private').onclick = () => parent.postMessage({type:'state:set',scope:'viewer',key:'note',value:document.querySelector('#note').value},'*');
          document.querySelector('#save-shared').onclick = () => parent.postMessage({type:'state:set',scope:'org',key:'note',value:document.querySelector('#note').value},'*');
          parent.postMessage({type:'state:hello'},'*');
        </script></body>"#;

async fn identity_and_private_state(t: Ctx) -> Result<(), Error> {
    let key = t.publisher_key().await?;
    let org = &t.org;
    let emails = [
        format!("scope-one-{org}@example.test"),
        format!("scope-two-{org}@example.test"),
    ];
    let names = ["First Reader", "Second Reader"];
    for index in 0..emails.len() {
        let added = t
            .api(
                "POST",
                &format!("/settings/orgs/{org}/emails"),
                Some(json!({"email": emails[index], "display_name": names[index]})),
            )
            .await?;
        assert_eq!(added.status, 200, "{}", added.text());
    }
    let artifact = t
        .publish(
            &key,
            &format!("PW Scoped State {org}"),
            SCOPED_STATE_HTML,
            None,
        )
        .await?;
    let id = id_of(&artifact);
    let mut pages = Vec::new();
    let mut handles = Vec::new();
    for index in 0..emails.len() {
        let page = t.page_as(Identity::email(&emails[index])).await?;
        page.goto(&format!("{}/{id}", t.base_url())).await?;
        let frame = page.frame_locator("#vframe");
        expect(&frame.locator("#ready"))
            .to_contain_text(names[index])
            .await?;
        let ready = parse_json(frame.locator("#ready").text_content().await?)?;
        assert_eq!(ready["scopes"], json!(["org", "viewer"]));
        let handle = ready["viewer"]["id"].as_str().unwrap_or("").to_owned();
        assert!(is_viewer_handle(&handle), "{handle:?}");
        assert_eq!(ready["viewer"]["name"], json!(names[index]));
        handles.push(handle);
        expect(&frame.locator("#private"))
            .to_have_text("Empty")
            .await?;
        frame
            .get_by_role(Role::new("textbox").exact_name("Note"))
            .fill(&format!("Diary {index}"))
            .await?;
        frame
            .get_by_role(Role::new("button").name("Save private note"))
            .click()
            .await?;
        expect(&frame.locator("body"))
            .to_have_attribute("data-saved-viewer", "1")
            .await?;
        pages.push(page);
    }
    assert_ne!(handles[0], handles[1]);
    let first_frame = pages[0].frame_locator("#vframe");
    first_frame
        .get_by_role(Role::new("textbox").exact_name("Note"))
        .fill("Shared reading note")
        .await?;
    first_frame
        .get_by_role(Role::new("button").name("Share note"))
        .click()
        .await?;
    expect(&first_frame.locator("body"))
        .to_have_attribute("data-saved-org", "1")
        .await?;
    for (index, page) in pages.iter().enumerate() {
        page.reload().await?;
        let frame = page.frame_locator("#vframe");
        expect(&frame.locator("#private"))
            .to_have_text(format!("Diary {index}"))
            .await?;
        expect(&frame.locator("#shared"))
            .to_have_text("Shared reading note")
            .await?;
        let ready = parse_json(frame.locator("#ready").text_content().await?)?;
        assert_eq!(ready["viewer"]["id"], json!(handles[index]));
        // `toContainEqual`: one entry deep-equals the expected object.
        let expected = json!({"key": "note", "revision": 1});
        assert!(
            ready["viewerKeys"]
                .as_array()
                .is_some_and(|keys| keys.contains(&expected)),
            "{}",
            ready["viewerKeys"]
        );
        let document = frame
            .locator("html")
            .evaluate("(element) => element.outerHTML", Value::Null)
            .await?;
        let document = document.as_str().unwrap_or("");
        for email in &emails {
            assert!(
                !document.contains(email.as_str()),
                "the frame shows {email}"
            );
        }
        expect(&frame.locator("body"))
            .not()
            .to_have_attribute("data-state-error", regex(".+", ""))
            .await?;
    }
    Ok(())
}

async fn state_across_reload_and_browsers(t: Ctx) -> Result<(), Error> {
    let key = t.publisher_key().await?;
    let org = &t.org;
    let emails = [
        format!("state-one-{org}@example.test"),
        format!("state-two-{org}@example.test"),
    ];
    for email in &emails {
        let added = t
            .api(
                "POST",
                &format!("/settings/orgs/{org}/emails"),
                Some(json!({"email": email})),
            )
            .await?;
        assert_eq!(added.status, 200, "{}", added.text());
    }
    let artifact = t
        .publish(
            &key,
            &format!("PW State {org}"),
            r#"<!doctype html><body><button id="save">Save note</button><output id="value"></output><script>
        addEventListener('message', event => {
          if (event.source !== parent) return;
          const m = event.data;
          if (m?.type === 'state:ready') { document.body.dataset.enabled = String(m.enabled); if (m.enabled) parent.postMessage({type:'state:get',key:'note'},'*'); }
          if (m?.type === 'state:value') document.querySelector('#value').textContent = m.value ?? '';
          if (m?.type === 'state:saved') document.body.dataset.saved = String(m.revision);
        });
        document.querySelector('#save').onclick = () => parent.postMessage({type:'state:set',key:'note',value:'persisted'},'*');
        parent.postMessage({type:'state:hello'},'*');
      </script></body>"#,
            None,
        )
        .await?;
    let id = id_of(&artifact);
    let page = t.page_as(Identity::email(&emails[0])).await?;
    page.goto(&format!("{}/{id}", t.base_url())).await?;
    expect(&page.frame_locator("#vframe").locator("body"))
        .to_have_attribute("data-enabled", "true")
        .await?;
    page.frame_locator("#vframe")
        .get_by_role(Role::new("button").name("Save note"))
        .click()
        .await?;
    expect(&page.frame_locator("#vframe").locator("body"))
        .to_have_attribute("data-saved", "1")
        .await?;
    page.reload().await?;
    expect(&page.frame_locator("#vframe").locator("#value"))
        .to_have_text("persisted")
        .await?;
    let other = t.page_as(Identity::email(&emails[1])).await?;
    other.goto(&format!("{}/{id}", t.base_url())).await?;
    expect(&other.frame_locator("#vframe").locator("#value"))
        .to_have_text("persisted")
        .await?;
    let state = t.request().get(&format!("/{id}/state/note")).await?;
    assert_eq!(state.json()["revision"], json!(1));
    Ok(())
}

async fn iframe_is_sandboxed(t: Ctx) -> Result<(), Error> {
    let key = t.publisher_key().await?;
    let page = t.page().await?;
    let artifact = t
        .publish(
            &key,
            &format!("PW Shell {}", t.org),
            r#"<!doctype html><button>Full screen</button><script>
              const button = document.querySelector('button');
              button.onclick = () => document.documentElement.requestFullscreen();
              document.onfullscreenchange = () => {
                if (document.fullscreenElement) button.textContent = 'Full screen active';
              };
            </script>"#,
            None,
        )
        .await?;
    page.goto(&format!("/{}", id_of(&artifact))).await?;
    let frame = page.locator("#vframe");
    expect(&frame).to_be_visible().await?;
    let sandbox = frame.get_attribute("sandbox").await?.unwrap_or_default();
    assert!(!sandbox.is_empty(), "iframe must be sandboxed");
    assert!(!sandbox.contains("allow-same-origin"), "{sandbox}");
    assert!(!sandbox.contains("allow-downloads"), "{sandbox}");

    let button = page.frame_locator("#vframe").locator("button");
    button.click().await?;
    expect(&button).to_have_text("Full screen active").await?;
    Ok(())
}

const TEXT_HTML: &str = r#"<!doctype html><button id="export-text">Export diary</button><button id="export-html">Export HTML</button><script>
  document.querySelector('#export-text').onclick = () => parent.postMessage({
    type: 'download:text', filename: 'diary.md', text: '# Diary\n\nDay one: rain.\n',
  }, '*');
  document.querySelector('#export-html').onclick = () => parent.postMessage({
    type: 'download:text', filename: 'diary.html', text: '<p>not a text file</p>',
  }, '*');
</script>"#;

const CSV_HTML: &str = r#"<!doctype html><button id="export">Export sample</button><script>
  document.querySelector('#export').onclick = () => parent.postMessage({
    type: 'download:csv', filename: 'sample.csv',
    rows: [['Title','Value'], ['RÉSUMÉ, "draft"','line 1\nline 2'], ['  =SUM(1,2)','\ttext']],
  }, '*');
</script>"#;

const CSV_TEST_OBSERVER: &str = r#"
if (self === top) {
  window.csvCheckpoint = 0;
  addEventListener('message', event => {
    if (event.data === 'csv-test-checkpoint') window.csvCheckpoint++;
  });
  window.csvUrls = [];
  window.revokedCsvUrls = [];
  const create = URL.createObjectURL.bind(URL), revoke = URL.revokeObjectURL.bind(URL);
  URL.createObjectURL = blob => {
    const url = create(blob);
    if (blob.type === 'text/csv;charset=utf-8') csvUrls.push(url);
    return url;
  };
  URL.revokeObjectURL = url => {
    if (csvUrls.includes(url)) revokedCsvUrls.push(url);
    revoke(url);
  };
}"#;

async fn open_csv_fixture(t: &Ctx) -> Result<(Page, String), Error> {
    let key = t.publisher_key().await?;
    let artifact = t
        .publish(&key, "CSV export fixture", CSV_HTML, None)
        .await?;
    let path = format!("/{}", id_of(&artifact));
    let page = t.page().await?;
    page.add_init_script(CSV_TEST_OBSERVER).await?;
    page.goto(&path).await?;
    expect(&page.frame_locator("#vframe").locator("#export"))
        .to_be_visible()
        .await?;
    Ok((page, path))
}

async fn send_csv_message(page: &Page, message: Value) -> Result<(), Error> {
    let checkpoint = page.evaluate("csvCheckpoint").await?;
    page.frame_locator("#vframe")
        .locator("body")
        .evaluate(
            "(_, data) => { parent.postMessage(data, '*'); parent.postMessage('csv-test-checkpoint', '*'); }",
            message,
        )
        .await?;
    page.wait_for_function("before => csvCheckpoint > before", &[checkpoint])
        .await?;
    Ok(())
}

fn csv_request(filename: &str) -> Value {
    json!({"type": "download:csv", "filename": filename, "rows": [["Header"], ["example"]]})
}

async fn capture_csv_dialog(page: &Page, name: &str) -> Result<(), Error> {
    if let Some(dir) = std::env::var_os("ARTIFACT_UI_EVIDENCE") {
        let dir = std::path::PathBuf::from(dir);
        let screenshot = page.screenshot().await?;
        std::fs::create_dir_all(&dir)
            .and_then(|()| std::fs::write(dir.join(name), screenshot))
            .map_err(|error| Error::Protocol(format!("writing CSV dialog evidence: {error}")))?;
    }
    Ok(())
}

async fn csv_confirmation(t: Ctx) -> Result<(), Error> {
    let (page, _) = open_csv_fixture(&t).await?;
    let browser = t.ensure_browser().await?;
    let downloads = t.server().log_path().with_file_name("viewer-csv-downloads");
    let target = page.command("Target.getTargetInfo", json!({})).await?;
    browser
        .command(
            "Browser.setDownloadBehavior",
            json!({"behavior": "allow", "browserContextId": target["targetInfo"]["browserContextId"],
                   "downloadPath": downloads, "eventsEnabled": true}),
        )
        .await?;
    let mut starts = browser.subscribe("Browser.downloadWillBegin");
    let mut progress = browser.subscribe("Browser.downloadProgress");
    let dialog = page.get_by_role(Role::new("dialog").exact_name("Download CSV?"));
    let cancel = dialog.get_by_role(Role::new("button").exact_name("Cancel"));
    let confirm = dialog.get_by_role(Role::new("button").exact_name("Download CSV"));
    let export = page.frame_locator("#vframe").locator("#export");
    expect(&dialog).to_have_count(0).await?;
    assert_eq!(page.evaluate("csvUrls.length").await?, json!(0));

    page.set_viewport(1440, 920, 1.0).await?;
    export.click().await?;
    expect(&dialog).to_contain_text("sample.csv").await?;
    expect(&dialog).to_contain_text("2 data rows").await?;
    expect(&dialog.locator(".viewer-csv-preview"))
        .to_contain_text("RÉSUMÉ, \"draft\"")
        .await?;
    expect(&dialog.locator(".viewer-csv-preview"))
        .to_contain_text("'  =SUM(1,2)")
        .await?;
    expect(&dialog.locator(".viewer-csv-preview table tbody tr"))
        .to_have_count(2)
        .await?;
    expect(&cancel).to_be_focused().await?;
    capture_csv_dialog(&page, "viewer-csv-desktop.png").await?;
    send_csv_message(&page, csv_request("second.csv")).await?;
    send_csv_message(&page, json!({"type":"download:confirm"})).await?;
    confirm
        .evaluate("button => button.click()", Value::Null)
        .await?;
    expect(&dialog).to_have_count(1).await?;
    expect(&dialog).to_contain_text("sample.csv").await?;
    assert_eq!(page.evaluate("csvUrls.length").await?, json!(0));
    page.keyboard().press("Escape").await?;
    expect(&dialog).to_have_count(0).await?;
    expect(&page.locator("#vframe")).to_be_focused().await?;
    assert_eq!(page.evaluate("csvUrls.length").await?, json!(0));

    page.set_viewport(390, 844, 1.0).await?;
    export.press("Enter").await?;
    expect(&cancel).to_be_focused().await?;
    assert_eq!(
        page.evaluate("document.documentElement.scrollWidth <= innerWidth")
            .await?,
        json!(true)
    );
    capture_csv_dialog(&page, "viewer-csv-phone.png").await?;
    page.keyboard().press("Enter").await?;
    expect(&dialog).to_have_count(0).await?;
    assert_eq!(page.evaluate("csvUrls.length").await?, json!(0));

    export.press("Enter").await?;
    expect(&cancel).to_be_focused().await?;
    page.keyboard().press("Tab").await?;
    expect(&confirm).to_be_focused().await?;
    page.keyboard().press("Enter").await?;
    let download = starts.next(Duration::from_secs(5)).await?;
    assert_eq!(download["suggestedFilename"], json!("sample.csv"));
    assert!(
        download["url"]
            .as_str()
            .is_some_and(|url| url.starts_with("blob:"))
    );
    progress
        .next_matching(Duration::from_secs(5), |event| {
            event["guid"] == download["guid"] && event["state"] == "completed"
        })
        .await?;
    let contents = std::fs::read(downloads.join("sample.csv"))
        .map_err(|error| Error::Protocol(format!("reading browser CSV download: {error}")))?;
    assert_eq!(
        contents,
        "\"Title\",\"Value\"\r\n\"RÉSUMÉ, \"\"draft\"\"\",\"line 1\nline 2\"\r\n\"'  =SUM(1,2)\",\"'\ttext\"\r\n"
            .as_bytes()
    );
    page.wait_for_function("() => revokedCsvUrls.length === 1", &[])
        .await?;
    expect(&page.locator("#vframe")).to_be_focused().await?;

    export.press("Enter").await?;
    expect(&cancel).to_be_focused().await?;
    dialog
        .get_by_role(Role::new("button").exact_name("Close"))
        .click()
        .await?;
    expect(&dialog).to_have_count(0).await?;
    assert_eq!(page.evaluate("csvUrls.length").await?, json!(1));
    Ok(())
}

async fn csv_frame_lifecycle(t: Ctx) -> Result<(), Error> {
    let (page, path) = open_csv_fixture(&t).await?;
    let dialog = page.get_by_role(Role::new("dialog").exact_name("Download CSV?"));
    send_csv_message(&page, csv_request("../invalid.csv")).await?;
    page.evaluate(
        r#"new Promise(resolve => {
          const foreign = document.createElement('iframe');
          foreign.sandbox = 'allow-scripts';
          foreign.srcdoc = `<script>
            parent.postMessage({type:'download:csv',filename:'foreign.csv',rows:[['Header']]}, '*');
            parent.postMessage('foreign-checked', '*');
          </script>`;
          function done(event) {
            if (event.source !== foreign.contentWindow || event.data !== 'foreign-checked') return;
            removeEventListener('message', done);
            foreign.remove();
            resolve();
          }
          addEventListener('message', done);
          document.body.append(foreign);
        })"#,
    )
    .await?;
    expect(&dialog).to_have_count(0).await?;

    send_csv_message(&page, csv_request("reload.csv")).await?;
    expect(&dialog).to_contain_text("reload.csv").await?;
    page.frame_locator("#vframe")
        .locator("body")
        .evaluate(
            "() => { setTimeout(() => location.reload(), 0); }",
            Value::Null,
        )
        .await?;
    expect(&dialog).to_have_count(0).await?;

    send_csv_message(&page, csv_request("navigate.csv")).await?;
    expect(&dialog).to_contain_text("navigate.csv").await?;
    page.evaluate("location.hash = 'navigation'").await?;
    expect(&dialog).to_have_count(0).await?;

    send_csv_message(&page, csv_request("replace.csv")).await?;
    expect(&dialog).to_contain_text("replace.csv").await?;
    page.evaluate("{ const frame = document.getElementById('vframe'); frame.replaceWith(frame.cloneNode()); }")
        .await?;
    send_csv_message(&page, csv_request("replacement.csv")).await?;
    expect(&dialog).to_have_count(0).await?;
    assert_eq!(page.evaluate("csvUrls.length").await?, json!(0));

    for query in ["v=1", "revision=1"] {
        page.goto(&format!("{path}?{query}")).await?;
        send_csv_message(&page, csv_request("historical.csv")).await?;
        expect(&dialog).to_have_count(0).await?;
        assert_eq!(page.evaluate("csvUrls.length").await?, json!(0));
    }
    Ok(())
}

async fn open_text_fixture(t: &Ctx) -> Result<(Page, String), Error> {
    let key = t.publisher_key().await?;
    let artifact = t
        .publish(&key, "Text export fixture", TEXT_HTML, None)
        .await?;
    let path = format!("/{}", id_of(&artifact));
    let page = t.page().await?;
    page.add_init_script(CSV_TEST_OBSERVER).await?;
    page.goto(&path).await?;
    expect(&page.frame_locator("#vframe").locator("#export-text"))
        .to_be_visible()
        .await?;
    Ok((page, path))
}

async fn text_confirmation(t: Ctx) -> Result<(), Error> {
    let (page, _) = open_text_fixture(&t).await?;
    let browser = t.ensure_browser().await?;
    let downloads = t
        .server()
        .log_path()
        .with_file_name("viewer-text-downloads");
    let target = page.command("Target.getTargetInfo", json!({})).await?;
    browser
        .command(
            "Browser.setDownloadBehavior",
            json!({"behavior": "allow", "browserContextId": target["targetInfo"]["browserContextId"],
                   "downloadPath": downloads, "eventsEnabled": true}),
        )
        .await?;
    let mut starts = browser.subscribe("Browser.downloadWillBegin");
    let mut progress = browser.subscribe("Browser.downloadProgress");
    let dialog = page.get_by_role(Role::new("dialog").exact_name("Download text file?"));
    let confirm = dialog.get_by_role(Role::new("button").exact_name("Download text file"));
    let export = page.frame_locator("#vframe").locator("#export-text");
    expect(&dialog).to_have_count(0).await?;

    export.click().await?;
    expect(&dialog).to_contain_text("diary.md").await?;
    expect(&dialog).to_contain_text("24 bytes").await?;
    expect(&dialog.locator(".viewer-text-preview"))
        .to_contain_text("# Diary")
        .await?;
    expect(&dialog.locator(".viewer-text-preview"))
        .to_contain_text("Day one: rain.")
        .await?;
    confirm.click().await?;
    let download = starts.next(Duration::from_secs(5)).await?;
    assert_eq!(download["suggestedFilename"], json!("diary.md"));
    assert!(
        download["url"]
            .as_str()
            .is_some_and(|url| url.starts_with("blob:"))
    );
    progress
        .next_matching(Duration::from_secs(5), |event| {
            event["guid"] == download["guid"] && event["state"] == "completed"
        })
        .await?;
    let contents = std::fs::read(downloads.join("diary.md"))
        .map_err(|error| Error::Protocol(format!("reading browser text download: {error}")))?;
    assert_eq!(contents, "# Diary\n\nDay one: rain.\n".as_bytes());

    // Messages arrive in order and an open dialog blocks the next request. If the HTML request
    // opened one, the Markdown request that follows it could not show its own.
    expect(&dialog).to_have_count(0).await?;
    page.frame_locator("#vframe")
        .locator("#export-html")
        .click()
        .await?;
    export.click().await?;
    expect(&dialog).to_contain_text("diary.md").await?;
    page.keyboard().press("Escape").await?;
    expect(&dialog).to_have_count(0).await?;
    Ok(())
}

async fn same_document_links(t: Ctx) -> Result<(), Error> {
    let key = t.publisher_key().await?;
    let page = t.page().await?;
    let artifact = t
        .publish(
            &key,
            &format!("PW Internal Link {}", t.org),
            r##"<!doctype html><a href="#details">Jump to details</a><div id="details">Details</div>"##,
            None,
        )
        .await?;
    let id = id_of(&artifact);
    page.goto(&format!("/{id}")).await?;
    // The viewer page holds more than one child frame (for example the idle compare frame at
    // about:blank), and frame order is not stable. Resolve #vframe by its exact live document:
    // the current raw path for this artifact with the viewer's anchor query, never a
    // historical /raw/{id}/rev/{n} preview.
    let raw_path = format!("/raw/{id}");
    let is_artifact_frame = |url: &str| {
        let document = url.split('#').next().unwrap_or_default();
        let (path, query) = document.split_once('?').unwrap_or((document, ""));
        path.ends_with(&raw_path) && query.split('&').any(|pair| pair == "anchor=1")
    };
    let artifact_frame = poll(
        "the viewer resolves the #vframe artifact frame",
        || async {
            Ok(page
                .frames()
                .into_iter()
                .filter(|frame| frame.parent_id.as_deref() == Some(page.main_frame_id()))
                .filter(|frame| is_artifact_frame(&frame.url))
                .map(|frame| frame.id)
                .collect::<Vec<_>>())
        },
        |frames| frames.len() == 1,
    )
    .await?
    .remove(0);

    page.frame_locator("#vframe")
        .get_by_role(Role::new("link").name("Jump to details"))
        .click()
        .await?;

    poll(
        "the artifact frame URL contains #details",
        || async { Ok(page.frame_url(&artifact_frame).unwrap_or_default()) },
        |url| url.contains("#details"),
    )
    .await?;
    expect(&page.get_by_role(Role::new("dialog").name("Confirm external link")))
        .to_have_count(0)
        .await
}

async fn viewer_chrome(t: Ctx) -> Result<(), Error> {
    let key = t.publisher_key().await?;
    let page = t.page().await?;
    let artifact = t
        .publish(
            &key,
            &format!("PW Chrome {}", t.org),
            "<!doctype html><h1>chrome</h1>",
            None,
        )
        .await?;
    let id = id_of(&artifact);

    for (width, height) in [(1440, 900), (768, 1024), (390, 844), (320, 844)] {
        page.set_viewport(width, height, 1.0).await?;
        page.goto(&format!("/{id}")).await?;

        let title = page.locator("#vheading");
        let more = page.get_by_role(Role::new("button").name("More artifact actions"));
        let more_menu = page.get_by_role(Role::new("menu").name("More artifact actions"));
        let comment = page.locator("#vcomment-toggle");
        let revision = page.locator(".vstory-actions [data-inspector-open=history]");
        let inspector = page.locator("#vinspector");
        let focus = "(button) => button.focus()";
        let contains_focus = "(panel) => panel.contains(document.activeElement)";

        expect(&inspector).to_have_attribute("inert", "").await?;
        inspector
            .locator("#vinspector-close")
            .evaluate(focus, Value::Null)
            .await?;
        assert!(!truthy(
            &inspector.evaluate(contains_focus, Value::Null).await?
        ));

        expect(&title)
            .to_contain_text(format!("PW Chrome {}", t.org))
            .await?;
        expect(&title)
            .not()
            .to_have_attribute("role", "button")
            .await?;

        // Compact widths open history from the More sheet, which hands focus back to More.
        let compact = width <= 900;
        let revision = if compact {
            more.press("Enter").await?;
            page.locator("#vmore-menu [data-inspector-open=history]")
        } else {
            revision
        };
        revision.press("Space").await?;
        expect(&page.locator("#inspector-title"))
            .to_have_text("Version history")
            .await?;
        expect(&page.locator(".inspector-tabs"))
            .to_be_hidden()
            .await?;
        expect(&page.locator("#vinspector-close"))
            .to_be_focused()
            .await?;
        expect(&inspector.locator(".vhist-item.current"))
            .to_contain_text("v1")
            .await?;
        expect(&revision)
            .to_have_attribute("aria-expanded", "true")
            .await?;
        page.keyboard().press("Escape").await?;
        expect(if compact { &more } else { &revision })
            .to_be_focused()
            .await?;

        more.press("Enter").await?;
        expect(&more_menu).to_be_visible().await?;
        page.keyboard().press("ArrowDown").await?;
        expect(&more_menu.get_by_role(Role::new("menuitem").name("Details")))
            .to_be_focused()
            .await?;
        page.keyboard().press("End").await?;
        expect(&more_menu.get_by_role(Role::new("menuitem").name("Delete artifact")))
            .to_be_focused()
            .await?;
        page.keyboard().press("Escape").await?;
        expect(&more).to_be_focused().await?;

        more.press("Enter").await?;
        page.keyboard().press("ArrowDown").await?;
        more_menu
            .get_by_role(Role::new("menuitem").name("Details"))
            .click()
            .await?;
        expect(&inspector)
            .not()
            .to_have_attribute("inert", "")
            .await?;
        expect(&page.locator(".inspector-tabs"))
            .to_be_hidden()
            .await?;
        expect(&page.locator("#inspector-title"))
            .to_have_text(&format!("PW Chrome {}", t.org))
            .await?;
        expect(&page.locator("#vcat")).to_be_visible().await?;
        expect(&page.locator("#vdetails-folders"))
            .to_have_text("Unfiled")
            .await?;
        expect(&page.locator("#inspector-details .vreact.up"))
            .to_be_visible()
            .await?;
        page.get_by_role(Role::new("button").name("Close inspector"))
            .click()
            .await?;
        expect(&inspector).to_have_attribute("inert", "").await?;
        expect(&more).to_be_focused().await?;
        inspector
            .locator("#vinspector-close")
            .evaluate(focus, Value::Null)
            .await?;
        assert!(!truthy(
            &inspector.evaluate(contains_focus, Value::Null).await?
        ));

        press_control(&page, "#vcomment-toggle").await?;
        expect(&comment)
            .to_have_attribute("aria-pressed", "true")
            .await?;
        page.keyboard().press("Escape").await?;
        expect(&comment)
            .to_have_attribute("aria-pressed", "false")
            .await?;
        expect(if width <= 600 { &more } else { &comment })
            .to_be_focused()
            .await?;

        let scroll_width = page
            .evaluate("document.documentElement.scrollWidth")
            .await?;
        assert!(
            scroll_width.as_f64().unwrap_or(f64::MAX) <= f64::from(width),
            "{scroll_width}"
        );
        let back = page.get_by_role(Role::new("link").exact_name("Library"));
        expect(&back).to_be_visible().await?;
        if width <= 760 {
            for target in [back.clone(), page.locator("#vfeedback-open"), more.clone()] {
                let bounds = target.bounding_box().await?;
                let bounds = bounds.unwrap_or_else(|| panic!("{} has no box", target.describe()));
                assert!(bounds.width >= 44.0, "{}: {bounds:?}", target.describe());
                assert!(bounds.height >= 44.0, "{}: {bounds:?}", target.describe());
            }
        }
    }

    assert_eq!(console_errors(&page, true), Vec::<String>::new());
    Ok(())
}

/// A dialog fades in where it stays. If it starts elsewhere, a click during the opening
/// transition is pressed on one spot and released after the button has moved.
async fn dialogs_open_in_place(t: Ctx) -> Result<(), Error> {
    let key = t.publisher_key().await?;
    let page = t.page().await?;
    let artifact = t
        .publish(
            &key,
            &format!("PW Dialog Motion {}", t.org),
            "<!doctype html><h1>motion</h1>",
            None,
        )
        .await?;
    page.goto(&format!("/{}", id_of(&artifact))).await?;
    for mode in ["details", "history", "share"] {
        // One task: measure before the browser can advance the transition.
        let travel = page
            .evaluate(&format!(
                r#"(() => {{
                    const panel = document.getElementById('vinspector');
                    document.querySelector("[data-inspector-open={mode}]").click();
                    const place = () => panel.getBoundingClientRect();
                    const start = place();
                    const motion = panel.getAnimations();
                    motion.forEach((animation) => animation.finish());
                    const end = place();
                    const moved = Math.hypot(start.left - end.left, start.top - end.top);
                    document.getElementById('vinspector-close').click();
                    return {{ transitions: motion.length, moved }};
                }})()"#
            ))
            .await?;
        assert!(
            travel["transitions"].as_u64().unwrap_or(0) > 0,
            "{mode} opens with a transition: {travel}"
        );
        assert!(
            travel["moved"].as_f64().unwrap_or(f64::MAX) <= 12.0,
            "{mode} opens in place: {travel}"
        );
    }
    Ok(())
}

async fn anchored_composer_draft(t: Ctx) -> Result<(), Error> {
    let key = t.publisher_key().await?;
    let page = t.page().await?;
    let artifact = t
        .publish(
            &key,
            &format!("PW Anchor {}", t.org),
            "<!doctype html><main><p>anchor target</p></main>",
            None,
        )
        .await?;
    let id = id_of(&artifact);
    page.set_viewport(390, 844, 1.0).await?;
    page.goto(&format!("/{id}")).await?;
    let frame = page.frame_locator("#vframe");
    frame
        .locator("body")
        .evaluate(
            "() => parent.postMessage({ type: 'anchor:ready' }, '*')",
            Value::Null,
        )
        .await?;
    press_control(&page, "#vcomment-toggle").await?;
    frame
        .locator("body")
        .evaluate(
            "() => parent.postMessage({ type: 'anchor:picked', version: 2, kind: 'element', path: 'main > p', nodeId: 'target', quote: 'anchor target', x: 0.2, y: 0.3, approx: false }, '*')",
            Value::Null,
        )
        .await?;
    let composer = page.locator("#vanchor-composer");
    expect(&composer).to_be_visible().await?;
    assert!(
        composer
            .evaluate("element => element.open", Value::Null)
            .await?
            .as_bool()
            .unwrap_or(false)
    );
    assert_eq!(
        composer.get_attribute("aria-modal").await?.as_deref(),
        Some("true")
    );
    assert_eq!(
        page.evaluate("document.activeElement.id").await?.as_str(),
        Some("vanchor-body")
    );
    expect(&composer.locator("#vanchor-composer-title"))
        .to_have_text("Pin a note")
        .await?;
    composer
        .get_by_label("Anchored feedback")
        .fill("Please revise the target copy.")
        .await?;
    expect(&composer.get_by_role(Role::new("button").name("Copy prompt")))
        .to_be_visible()
        .await?;
    composer
        .get_by_role(Role::new("button").name("Choose another spot"))
        .click()
        .await?;
    expect(&composer).to_be_hidden().await?;
    assert!(
        page.locator("body")
            .evaluate(
                "element => element.classList.contains('vpinning')",
                Value::Null
            )
            .await?
            .as_bool()
            .unwrap_or(false)
    );
    frame
        .locator("body")
        .evaluate(
            "() => parent.postMessage({ type: 'anchor:picked', version: 2, kind: 'element', path: 'main > p', nodeId: 'target', quote: 'anchor target', x: 0.7, y: 0.65, approx: false }, '*')",
            Value::Null,
        )
        .await?;
    expect(&composer).to_be_visible().await?;
    expect(&composer.get_by_label("Anchored feedback"))
        .to_have_value("Please revise the target copy.")
        .await?;
    for (width, height) in [(844, 390), (390, 844)] {
        page.set_viewport(width, height, 1.0).await?;
        let bounds = composer.bounding_box().await?.expect("modal has bounds");
        assert!(
            (bounds.x + bounds.width / 2.0 - f64::from(width) / 2.0).abs() < 2.0,
            "{bounds:?}"
        );
        assert!(
            (bounds.y + bounds.height / 2.0 - f64::from(height) / 2.0).abs() < 2.0,
            "{bounds:?}"
        );
    }
    page.mouse().click(4.0, 4.0).await?;
    expect(&composer).to_be_hidden().await?;
    press_control(&page, "#vcomment-toggle").await?;
    expect(&composer.get_by_label("Anchored feedback"))
        .to_have_value("Please revise the target copy.")
        .await?;
    page.keyboard().press("Escape").await?;
    expect(&composer).to_be_hidden().await?;
    press_control(&page, "#vcomment-toggle").await?;
    expect(&composer).to_be_visible().await?;
    expect(&composer.get_by_label("Anchored feedback"))
        .to_have_value("Please revise the target copy.")
        .await?;
    for target in [
        composer.get_by_role(Role::new("button").name("Copy prompt")),
        composer.get_by_role(Role::new("button").name("Add comment")),
        composer.get_by_role(Role::new("button").name("Cancel anchored comment")),
        composer.get_by_role(Role::new("button").name("Choose another spot")),
    ] {
        let bounds = target.bounding_box().await?;
        let bounds = bounds.unwrap_or_else(|| panic!("{} has no box", target.describe()));
        assert!(bounds.width >= 44.0, "{}: {bounds:?}", target.describe());
        assert!(bounds.height >= 44.0, "{}: {bounds:?}", target.describe());
    }
    composer
        .get_by_role(Role::new("button").name("Copy prompt"))
        .click()
        .await?;
    expect(&composer).to_be_visible().await?;
    expect(&composer.get_by_label("Anchored feedback"))
        .to_have_value("Please revise the target copy.")
        .await?;
    let feedback_path = format!("/{id}/feedback");
    let posted_feedback = page.wait_for_request(move |request| {
        request.method == "POST" && request.url.ends_with(&feedback_path)
    });
    composer
        .get_by_role(Role::new("button").name("Add comment"))
        .click()
        .await?;
    let feedback_request = posted_feedback.await?;
    // `toMatchObject`: every expected property is present and equal.
    let anchor = feedback_request
        .post_data_json()
        .map(|body| body["anchor"].clone())
        .unwrap_or(Value::Null);
    let expected = json!({
        "version": 2, "kind": "element", "path": "main > p", "nodeId": "target",
        "quote": "anchor target", "approx": false, "x": 0.7, "y": 0.65,
    });
    for (field, value) in expected.as_object().into_iter().flatten() {
        assert_eq!(&anchor[field], value, "anchor.{field} in {anchor}");
    }
    expect(&composer.get_by_text(regex("Saved feedback", "")))
        .to_be_visible()
        .await?;
    expect(&composer.get_by_role(Role::new("button").name("Saved")))
        .to_be_disabled()
        .await?;
    expect(&composer.locator("#vanchor-reselect"))
        .to_be_hidden()
        .await?;
    expect(&composer.locator("#vanchor-dismiss"))
        .to_be_enabled()
        .await?;
    expect(&composer.get_by_label("Anchored feedback"))
        .to_have_value("Please revise the target copy.")
        .await?;
    page.keyboard().press("Escape").await?;
    expect(&composer).to_be_hidden().await?;
    expect(&page.locator("#vmore-toggle"))
        .to_be_focused()
        .await?;
    let scroll_width = page
        .evaluate("document.documentElement.scrollWidth")
        .await?;
    assert!(
        scroll_width.as_f64().unwrap_or(f64::MAX) <= 390.0,
        "{scroll_width}"
    );
    assert_eq!(console_errors(&page, false), Vec::<String>::new());
    Ok(())
}

async fn anchored_composer_clamped(t: Ctx) -> Result<(), Error> {
    let key = t.publisher_key().await?;
    let page = t.page().await?;
    let artifact = t
        .publish(
            &key,
            &format!("PW Anchor placement {}", t.org),
            "<!doctype html><main><p>anchor target</p></main>",
            None,
        )
        .await?;
    let id = id_of(&artifact);
    for (width, height) in [(1440, 900), (768, 1024), (390, 844)] {
        page.set_viewport(width, height, 1.0).await?;
        page.goto(&format!("/{id}")).await?;
        let frame = page.frame_locator("#vframe");
        frame
            .locator("body")
            .evaluate(
                "() => parent.postMessage({ type: 'anchor:ready' }, '*')",
                Value::Null,
            )
            .await?;
        press_control(&page, "#vcomment-toggle").await?;
        frame
            .locator("body")
            .evaluate(
                "() => parent.postMessage({ type: 'anchor:picked', version: 2, kind: 'region', path: 'main', nodeId: 'near-edge', quote: 'anchor target', x: 0.94, y: 0.82, w: 0.04, h: 0.05 }, '*')",
                Value::Null,
            )
            .await?;
        let composer = page.locator("#vanchor-composer");
        expect(&composer).to_be_visible().await?;
        let bounds = composer.bounding_box().await?;
        let bounds = bounds.unwrap_or_else(|| panic!("the composer has no box"));
        let (width, height) = (f64::from(width), f64::from(height));
        assert!(bounds.x >= 0.0, "{bounds:?}");
        assert!(bounds.x + bounds.width <= width, "{bounds:?} in {width}");
        assert!(bounds.y + bounds.height <= height, "{bounds:?} in {height}");
        assert!(
            (bounds.x + bounds.width / 2.0 - width / 2.0).abs() < 2.0,
            "{bounds:?} in {width}"
        );
        assert!(
            (bounds.y + bounds.height / 2.0 - height / 2.0).abs() < 2.0,
            "{bounds:?} in {height}"
        );
        page.keyboard().press("Escape").await?;
    }
    assert_eq!(console_errors(&page, false), Vec::<String>::new());
    Ok(())
}

async fn raw_csp_sandbox(t: Ctx) -> Result<(), Error> {
    let key = t.publisher_key().await?;
    let artifact = t
        .publish(
            &key,
            &format!("PW Raw {}", t.org),
            "<!doctype html><h1>raw</h1>",
            None,
        )
        .await?;
    let response = t
        .request()
        .get(&format!("/raw/{}", id_of(&artifact)))
        .await?;
    assert_eq!(response.status, 200);
    let csp = response.header("content-security-policy").unwrap_or("");
    assert!(csp.contains("sandbox"), "{csp}");
    assert!(!csp.contains("allow-same-origin"), "{csp}");
    Ok(())
}

async fn download_attachment(t: Ctx) -> Result<(), Error> {
    let key = t.publisher_key().await?;
    let artifact = t
        .publish(
            &key,
            &format!("PW Dl {}", t.org),
            "<!doctype html><h1>dl</h1>",
            None,
        )
        .await?;
    let response = t
        .request()
        .get(&format!("/raw/{}?download=1", id_of(&artifact)))
        .await?;
    assert_eq!(response.status, 200);
    Ok(())
}

async fn history_after_update(t: Ctx) -> Result<(), Error> {
    let key = t.publisher_key().await?;
    let artifact = t
        .publish(
            &key,
            &format!("PW Hist {}", t.org),
            "<!doctype html><h1>v1</h1>",
            None,
        )
        .await?;
    let id = id_of(&artifact);
    let updated = t
        .mcp_call(
            &key,
            "update_artifact",
            json!({"id": id, "html": "<!doctype html><h1>v2</h1>"}),
        )
        .await?;
    assert!(updated.ok(), "{}", updated.status);
    let history = t.request().get(&format!("/{id}/history")).await?;
    assert_eq!(history.status, 200);
    let page = t.page().await?;
    page.goto(&format!("/{id}?panel=history&revision=1"))
        .await?;
    expect(&page.locator(".vhist-item.current"))
        .to_contain_text("v2")
        .await?;
    expect(&page.frame_locator("#vframe").locator("h1"))
        .to_have_text("v2")
        .await?;
    let retained = format!("/raw/{id}/rev/1");
    let view = page.locator(".vh-view[data-rev='1']");
    view.click().await?;
    expect(&page.locator("#vh-preview")).to_be_visible().await?;
    expect(&page.locator("#vh-preview-frame"))
        .to_have_attribute("src", retained.as_str())
        .await?;
    expect(&page.locator("#vh-preview-frame"))
        .to_have_attribute("sandbox", "allow-scripts")
        .await?;
    page.locator("#vh-preview-back").click().await?;
    expect(&page.locator("#vh-preview")).to_be_hidden().await?;
    expect(&view).to_be_focused().await?;
    let compare = page.locator(".vh-compare[data-rev='1']");
    expect(&compare).to_be_visible().await?;
    compare.click().await?;
    expect(&page.locator("#vcompare-bar"))
        .to_be_visible()
        .await?;
    expect(&page.locator("#vcompare-revision"))
        .to_have_value("1")
        .await?;
    page.locator("[data-compare-snap='100']").click().await?;
    expect(&page.locator("#vcompare-reveal"))
        .to_have_attribute("aria-valuetext", "Earlier version covers 100%")
        .await?;
    page.locator("[data-compare-snap='0']").click().await?;
    expect(&page.locator("#vcompare-reveal"))
        .to_have_attribute("aria-valuetext", "Earlier version covers 0%")
        .await?;
    // Recover the divider from the edge and drag across both sandboxed frames.
    let layer = page
        .locator("#vcompare-layer")
        .bounding_box()
        .await?
        .unwrap();
    let y = layer.y + layer.height / 2.0;
    let mouse = page.mouse();
    mouse.move_to(layer.x + 12.0, y, 1).await?;
    mouse.down().await?;
    for percent in [75, 25, 50] {
        let x = layer.x + layer.width * f64::from(percent) / 100.0;
        mouse.move_to(x, y, 3).await?;
        expect(&page.locator("#vcompare-reveal"))
            .to_have_value(&percent.to_string())
            .await?;
    }
    mouse.up().await?;
    expect(&page.locator("#vcompare-reveal"))
        .to_have_attribute("aria-valuetext", "Earlier version covers 50%")
        .await?;
    expect(&page.locator("#vcompare-frame"))
        .to_have_attribute("src", format!("{retained}?compare=1").as_str())
        .await?;
    page.locator("#vcompare-close").click().await?;
    expect(&page.locator("#vcompare-bar"))
        .to_be_hidden()
        .await?;
    expect(&compare).to_be_focused().await?;
    page.locator("#vpresent").click().await?;
    expect(&page.locator("html"))
        .to_have_attribute("data-viewer-view", "present")
        .await?;
    page.locator("#vpresent-exit").click().await?;
    expect(&page.locator("#vinspector"))
        .to_have_class(regex("open", ""))
        .await?;
    let docked = page
        .locator("#vinspector")
        .evaluate("node => !node.classList.contains('is-sheet')", Value::Null)
        .await?;
    assert_eq!(
        docked,
        Value::Bool(true),
        "Present must restore the direct history layout"
    );
    expect(&page.locator("#tab-history"))
        .to_have_attribute("aria-selected", "true")
        .await?;
    let raw = t.request().get(&retained).await?;
    assert_eq!(raw.status, 200);
    assert!(raw.text().contains("<h1>v1</h1>"));
    Ok(())
}

async fn feedback_panel_links(t: Ctx) -> Result<(), Error> {
    let key = t.publisher_key().await?;
    let artifact = t
        .publish(
            &key,
            "Feedback links",
            "<!doctype html><h1>Guide</h1>",
            None,
        )
        .await?;
    let id = id_of(&artifact);
    let page = t.page().await?;
    page.goto(&format!("/{id}?panel=feedback")).await?;
    expect(&page.locator("#inspector-feedback"))
        .to_contain_text("No feedback yet")
        .await?;
    expect(&page.locator("#tab-feedback"))
        .to_have_attribute("aria-selected", "true")
        .await?;
    let feedback = t
        .api(
            "POST",
            &format!("/{id}/feedback"),
            Some(json!({"body": "Open this thread from the notification."})),
        )
        .await?;
    assert_eq!(feedback.status, 201);
    let feedback = feedback.json();
    let feedback_id = feedback["id"].as_str().expect("feedback ID");
    page.reload().await?;
    let item = page.locator(&format!(".vfb-item[data-id=\"{feedback_id}\"]"));
    page.locator("[data-feedback-thread-open]")
        .first()
        .click()
        .await?;
    let delete = item.get_by_role(Role::new("button").exact_name("Delete"));
    delete.click().await?;
    let confirm = page.locator("dialog.artifact-confirm-dialog");
    expect(&confirm).to_be_visible().await?;
    expect(&confirm.get_by_role(Role::new("heading").exact_name("Delete this comment?")))
        .to_be_visible()
        .await?;
    confirm
        .get_by_role(Role::new("button").exact_name("Cancel"))
        .click()
        .await?;
    expect(&confirm).to_be_hidden().await?;
    expect(&item).to_be_visible().await?;
    page.goto(&format!(
        "/{id}?panel=history&feedback={}",
        encode_component(feedback_id)
    ))
    .await?;
    let item = page.locator(&format!(".vfb-item[data-id=\"{feedback_id}\"]"));
    expect(&item).to_have_class(regex("pin-focus", "")).await?;
    expect(&page.locator("#tab-feedback"))
        .to_have_attribute("aria-selected", "true")
        .await?;
    Ok(())
}

async fn discussion_details(t: Ctx) -> Result<(), Error> {
    let key = t.publisher_key().await?;
    let page = t.page().await?;
    let artifact = t
        .publish(
            &key,
            &format!("PW Discussion {}", t.org),
            "<!doctype html><h1>discussion</h1>",
            None,
        )
        .await?;
    page.goto(&format!("/{}", id_of(&artifact))).await?;
    page.locator("#vmore-toggle").click().await?;
    page.get_by_role(Role::new("menuitem").name("Details"))
        .click()
        .await?;
    page.locator("#vcat-new").click().await?;
    page.locator("#vcat-input").fill("Field guides").await?;
    page.locator("#vcat-edit .vcat-save").click().await?;
    expect(&page.locator("#vcat"))
        .to_have_value("Field guides")
        .await?;
    expect(&page.locator("#vstory-category"))
        .to_have_text("Field guides")
        .await?;
    page.locator("#vcat").select_option(&[""]).await?;
    expect(&page.locator("#vstory-category"))
        .to_have_text("HTML")
        .await?;
    expect(&page.get_by_role(Role::new("link").name(regex("Open Thread", "i"))))
        .to_have_count(0)
        .await?;

    expect(&page.locator("#vdiscussion-state"))
        .to_have_text("Artifact MCP only")
        .await?;
    expect(&page.locator("#vdiscussion-actions"))
        .to_be_hidden()
        .await?;
    page.locator("#vdiscussion summary").click().await?;
    expect(&page.get_by_role(Role::new("button").name("Keep discussion in Artifact MCP")))
        .to_be_visible()
        .await?;
    expect(&page.get_by_role(Role::new("button").name("Enable two-way Discord sync")))
        .to_be_visible()
        .await?;
    expect(&page.get_by_text(regex("Artifact MCP remains canonical", "i")))
        .to_be_visible()
        .await?;

    page.get_by_role(Role::new("button").name("Keep discussion in Artifact MCP"))
        .click()
        .await?;
    expect(&page.locator("#vdiscussion-state"))
        .to_have_text("Artifact MCP only")
        .await?;
    expect(&page.get_by_role(Role::new("button").name("Use organization default")))
        .to_be_focused()
        .await
}

async fn discussion_owner_only(t: Ctx) -> Result<(), Error> {
    let org = &t.org;
    let owner = format!("{org}-discussion-owner@example.test");
    let member = format!("{org}-discussion-member@example.test");
    for email in [&owner, &member] {
        let added = t
            .api(
                "POST",
                &format!("/settings/orgs/{}/emails", encode_component(org)),
                Some(json!({"email": email})),
            )
            .await?;
        assert_eq!(added.status, 200, "{}", added.text());
    }
    let key = t
        .api(
            "POST",
            "/settings/keys",
            Some(json!({
                "clientId": format!("pw-discussion-owner-{}", now_millis()),
                "org": org,
                "label": "discussion owner",
                "ownerEmail": owner,
            })),
        )
        .await?;
    assert_eq!(key.status, 200, "{}", key.text());
    let secret = key.json()["secret"].as_str().unwrap_or("").to_owned();
    let artifact = t
        .publish(
            &secret,
            &format!("PW Discussion owner {org}"),
            "<!doctype html><h1>owner</h1>",
            None,
        )
        .await?;
    let id = id_of(&artifact);
    let owner_page = t.page_as(Identity::email(&owner)).await?;
    owner_page.goto(&format!("{}/{id}", t.base_url())).await?;
    owner_page.locator("#vmore-toggle").click().await?;
    owner_page
        .get_by_role(Role::new("menuitem").name("Details"))
        .click()
        .await?;
    expect(&owner_page.locator("#vdiscussion-actions"))
        .to_be_attached()
        .await?;
    owner_page.close().await;

    let page = t.page_as(Identity::email(&member)).await?;
    page.goto(&format!("{}/{id}", t.base_url())).await?;
    page.locator("#vmore-toggle").click().await?;
    page.get_by_role(Role::new("menuitem").name("Details"))
        .click()
        .await?;
    expect(&page.locator("#vdiscussion"))
        .to_be_visible()
        .await?;
    expect(&page.locator("#vdiscussion-actions button"))
        .to_have_count(0)
        .await
}
