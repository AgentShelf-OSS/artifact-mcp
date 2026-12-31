//! Case registration for artifact review and presentation.
//!
//! These journeys sign in with isolated identities and set their initial layout and theme
//! explicitly. They prove that Expand, Present, compare and slide navigation change only the
//! trusted chrome: the mounted frame, its document, drafts and reading place stay intact.

use std::path::Path;

use browser_tests::{
    Error, Page, Response, Role,
    e2e::{Case, Ctx, Identity, encode_component},
    e2e_case, expect,
    http::Body,
    poll, regex,
};
use serde_json::{Value, json};

use crate::press_control;

const SPEC: &str = "artifact-review";
const LONG_DOCUMENT: &str = include_str!("../fixtures/artifact-viewer/long-document.html");
const DECK: &str = include_str!("../fixtures/artifact-viewer/deck.html");
const ACTIONS: &str = "#vheading,.vreact.fav,#vcomment-toggle,#vfeedback-open,#vshare-toggle,#vmore-toggle,#vexpand,#vpresent";
const TABLET_ACTIONS: &str =
    "#vcomment-toggle,#vfeedback-open,#vshare-toggle,#vmore-toggle,#vexpand,#vpresent";
const EXPANDED_ACTIONS: &str = "#vcollapse,.vreact.fav,#vcomment-toggle,#vfeedback-open,#vshare-toggle,#vmore-toggle,#vpresent";

pub fn cases() -> Vec<Case> {
    vec![
        e2e_case!(
            SPEC,
            "Studio pages through recently updated artifacts and keeps the page",
            recent_pages
        ),
        e2e_case!(
            SPEC,
            "Compare keeps its Escape helper on an earlier bundle's inner pages",
            compare_bundle_pages
        ),
        e2e_case!(
            SPEC,
            "expands and presents a long document in the same mounted frame",
            long_document
        ),
        e2e_case!(
            SPEC,
            "drives an opted-in deck, compares revisions and ignores unsafe messages",
            deck_and_compare
        ),
        e2e_case!(
            SPEC,
            "keeps every review action reachable from 320 to 1440 in both themes",
            responsive_layouts
        ),
        e2e_case!(
            SPEC,
            "gives the artifact the page on small screens and keeps every control in reach",
            compact_page
        ),
        e2e_case!(
            SPEC,
            "keeps role parity and standalone raw, history and public delivery",
            roles_and_delivery
        ),
        e2e_case!(
            SPEC,
            "keeps one direct return to the library at every width",
            back_returns
        ),
        e2e_case!(
            SPEC,
            "keeps the deck, notifications, inspector and reader settings reachable",
            reader_and_deck
        ),
        e2e_case!(
            SPEC,
            "tracks direct inspector tabs and clears their URL when closed",
            inspector_route_state
        ),
    ]
}

async fn enroll(t: &Ctx, email: &str) -> Result<Identity, Error> {
    let reply = t
        .api(
            "POST",
            &format!("/settings/orgs/{}/emails", encode_component(&t.org)),
            Some(json!({"email": email})),
        )
        .await?;
    assert_eq!(reply.status, 200, "{}", reply.text());
    Ok(Identity::email(email))
}

async fn appearance(t: &Ctx, identity: &Identity, value: Value) -> Result<(), Error> {
    let reply = t
        .request_as(identity)
        .send(
            "PATCH",
            "/api/me/appearance",
            Some(Body::Json(value)),
            &[
                ("X-Artifact-Mutation", "1"),
                ("Sec-Fetch-Site", "same-origin"),
            ],
        )
        .await?;
    assert_eq!(reply.status, 200, "{}", reply.text());
    Ok(())
}

async fn capture(page: &Page, name: &str) -> Result<(), Error> {
    // Let fonts load and panel transitions settle before the capture.
    page.evaluate(
        "document.fonts.ready.then(() => new Promise(resolve => setTimeout(() => resolve(true), 260)))",
    )
    .await?;
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("ui-evidence");
    let png = page.screenshot().await?;
    std::fs::create_dir_all(&dir)
        .and_then(|()| std::fs::write(dir.join(name), png))
        .map_err(|error| Error::Protocol(format!("{}: {error}", dir.display())))
}

async fn view(page: &Page, expected: &str) -> Result<(), Error> {
    expect(&page.locator("html"))
        .to_have_attribute("data-viewer-view", expected)
        .await
}

/// Mark the mounted frame and count its loads and raw requests from here on.
async fn watch_frame(page: &Page) -> Result<(), Error> {
    page.evaluate(
        "(() => { const frame = document.querySelector('#vframe'); window.reviewFrame = frame; window.reviewLoads = 0; frame.addEventListener('load', () => { window.reviewLoads += 1; }); return true; })()",
    )
    .await?;
    Ok(())
}

async fn same_frame(page: &Page) -> Result<(), Error> {
    assert_eq!(
        page.evaluate(
            "({ same: document.querySelector('#vframe') === window.reviewFrame, parent: document.querySelector('#vframe').parentElement.id, loads: window.reviewLoads })"
        )
        .await?,
        json!({"same": true, "parent": "vstage", "loads": 0})
    );
    Ok(())
}

fn raw_requests(page: &Page, id: &str) -> usize {
    let prefix = format!("/raw/{id}");
    page.requests()
        .iter()
        .filter(|request| request.url.contains(&prefix) && !request.url.contains("/rev/"))
        .count()
}

async fn guest_section(page: &Page) -> Result<Value, Error> {
    page.frame_locator("#vframe")
        .locator("body")
        .evaluate(
            "body => { const win = body.ownerDocument.defaultView; const node = body.ownerDocument.elementFromPoint(win.innerWidth / 2, 4); const section = node && node.closest('section,header'); return section ? section.id : ''; }",
            Value::Null,
        )
        .await
}

/// Wait until the guest document shows `section` at the top of its viewport, then check that the
/// viewer recorded the same place. The sandboxed frame may run in its own process and learn its
/// new size after the viewer's restore message, so the helper settles asynchronously; the value
/// itself must still match exactly.
async fn settled_section(page: &Page, section: &str) -> Result<(), Error> {
    poll(
        &format!("the guest document shows #{section} at the top"),
        || guest_section(page),
        |value| value == section,
    )
    .await?;
    poll(
        &format!("the viewer records #{section} as the reading place"),
        || page.evaluate("document.documentElement.dataset.viewerSection || ''"),
        |value| value == section,
    )
    .await?;
    Ok(())
}

async fn long_document(t: Ctx) -> Result<(), Error> {
    let identity = enroll(&t, "review-reader@example.test").await?;
    appearance(
        &t,
        &identity,
        json!({"libraryTheme": "light", "studioTheme": "light"}),
    )
    .await?;
    let key = t.publisher_key().await?;
    let row = t
        .publish(&key, "Field notes", LONG_DOCUMENT, Some("Guides"))
        .await?;
    let id = row["id"].as_str().expect("published id").to_owned();
    let page = t.page_as(identity.clone()).await?;
    page.set_viewport(1440, 920, 1.0).await?;
    page.goto(&format!("/{id}")).await?;
    view(&page, "review").await?;
    let inner = page.frame_locator("#vframe");
    inner
        .locator("#field-note")
        .fill("Fennel near the gate")
        .await?;
    let sentinel = inner.locator("body").get_attribute("data-sentinel").await?;
    assert!(sentinel.is_some());
    expect(&page.locator("#vdeck-nav")).to_be_hidden().await?;
    expect(&page.locator("#vguide-title"))
        .to_have_text("Review this artifact")
        .await?;
    capture(&page, "artifact-review-library-light-1440-normal.png").await?;

    // Anchored feedback saved in review belongs to the current revision and survives Present.
    press_control(&page, "#vcomment-toggle").await?;
    expect(&page.locator("#vguide-title"))
        .to_have_text("Point to the detail")
        .await?;
    inner
        .locator("body")
        .evaluate(
            "() => parent.postMessage({ type: 'anchor:picked', version: 2, kind: 'element', path: '#botanical-plate > h2', nodeId: 'botanical-plate', quote: 'Botanical plate', x: 0.2, y: 0.3, approx: false }, '*')",
            Value::Null,
        )
        .await?;
    let composer = page.locator("#vanchor-composer");
    expect(&composer).to_be_visible().await?;
    composer
        .get_by_label("Anchored feedback")
        .fill("Measure the tallest clump.")
        .await?;
    composer
        .get_by_role(Role::new("button").name("Add comment"))
        .click()
        .await?;
    expect(&composer.get_by_role(Role::new("button").name("Saved")))
        .to_be_disabled()
        .await?;
    page.keyboard().press("Escape").await?;
    expect(&composer).to_be_hidden().await?;
    expect(&page.locator("#vguide-title"))
        .to_have_text("review-reader@example.test left a note")
        .await?;
    expect(&page.locator("#vguide-copy"))
        .to_have_text("Measure the tallest clump.")
        .await?;
    expect(&page.locator("#vfeedback-open .vfb-count"))
        .to_have_text("1")
        .await?;
    watch_frame(&page).await?;
    let requests = raw_requests(&page, &id);
    inner
        .locator("#botanical-plate")
        .evaluate("node => { node.scrollIntoView({ block: 'start' }); node.ownerDocument.defaultView.scrollBy(0, 40); return true; }", Value::Null)
        .await?;
    assert_eq!(guest_section(&page).await?, json!("botanical-plate"));

    // Expand with the keyboard. Comments stay available beside the larger artifact.
    page.locator("#vexpand").focus().await?;
    page.keyboard().press("Enter").await?;
    view(&page, "expanded").await?;
    expect(&page.locator("#vcollapse")).to_be_focused().await?;
    expect(&page.locator(".artifact-workspace-header"))
        .to_be_hidden()
        .await?;
    expect(&page.locator("#vstory")).to_be_hidden().await?;
    expect(&page.locator("#vcomment-toggle"))
        .to_be_visible()
        .await?;
    settled_section(&page, "botanical-plate").await?;
    page.locator("#vfeedback-open").click().await?;
    expect(&page.locator("#vinspector"))
        .to_have_attribute("aria-hidden", "false")
        .await?;
    page.locator("#vfb-compose-open").click().await?;
    page.locator("#vfb-body").fill("Draft on the plate").await?;
    capture(&page, "artifact-review-library-light-1440-expanded.png").await?;

    expect(&page.locator("#vinspector.is-edge[aria-modal=true]"))
        .to_be_visible()
        .await?;
    page.keyboard().press("Escape").await?;
    expect(&page.locator("#vfeedback-open"))
        .to_be_focused()
        .await?;
    // Present hides private chrome and makes it inert, then restores the review exactly.
    press_control(&page, "#vpresent").await?;
    view(&page, "present").await?;
    expect(&page.locator("#vpresent-exit"))
        .to_be_focused()
        .await?;
    expect(&page.locator(".vbar")).to_be_hidden().await?;
    expect(&page.locator(".vbar"))
        .to_have_attribute_present("inert")
        .await?;
    expect(&page.locator("#vinspector")).to_be_hidden().await?;
    expect(&page.locator("#vanchor-overlay"))
        .to_be_hidden()
        .await?;
    expect(&page.locator(".vshow-deck")).to_be_hidden().await?;
    settled_section(&page, "botanical-plate").await?;
    capture(&page, "artifact-review-library-light-1440-presented.png").await?;
    // An ordinary document keeps its keys; the host does not browse away.
    let before = page.url();
    page.keyboard().press("ArrowRight").await?;
    assert_eq!(page.url(), before);
    page.keyboard().press("Escape").await?;
    view(&page, "expanded").await?;
    expect(&page.locator("#vpresent")).to_be_focused().await?;
    page.locator("#vfeedback-open").click().await?;
    expect(&page.locator("#vinspector"))
        .to_have_attribute("aria-hidden", "false")
        .await?;
    page.locator("#vfb-compose-open").click().await?;
    expect(&page.locator("#vfb-body"))
        .to_have_value("Draft on the plate")
        .await?;
    page.locator("#vinspector-close").click().await?;

    // Escape that the document leaves unhandled also ends Present.
    press_control(&page, "#vpresent").await?;
    view(&page, "present").await?;
    inner
        .locator("#motion")
        .evaluate("node => { node.scrollIntoView({ block: 'start' }); node.ownerDocument.defaultView.scrollBy(0, 30); return true; }", Value::Null)
        .await?;
    inner.locator("#motion h2").click().await?;
    page.keyboard().press("Escape").await?;
    view(&page, "expanded").await?;
    settled_section(&page, "motion").await?;
    // Escape from the focused artifact also collapses Expanded.
    inner.locator("#motion h2").click().await?;
    page.keyboard().press("Escape").await?;
    view(&page, "review").await?;

    same_frame(&page).await?;
    assert_eq!(raw_requests(&page, &id), requests);
    assert_eq!(
        inner.locator("body").get_attribute("data-sentinel").await?,
        sentinel
    );
    expect(&page.locator("#vfb-list .vfb-thread"))
        .to_have_count(1)
        .await?;
    expect(&page.locator("#vfb-list .vfb-anchor-state"))
        .to_have_text("Pinned comment")
        .await?;
    expect(&inner.locator("#field-note"))
        .to_have_value("Fennel near the gate")
        .await?;

    // Narrow Expand offers zoom and pan without reloading the document.
    page.set_viewport(390, 844, 1.0).await?;
    press_control(&page, "#vexpand").await?;
    view(&page, "expanded").await?;
    let zoom = page.get_by_role(Role::new("button").exact_name("Zoom in"));
    zoom.click().await?;
    expect(&page.locator("#vzoom-level"))
        .to_have_text("125%")
        .await?;
    let widths = page
        .evaluate("({ frame: document.querySelector('#vframe').getBoundingClientRect().width, stage: document.querySelector('#vstage').clientWidth })")
        .await?;
    assert!(
        widths["frame"].as_f64().expect("frame width")
            > widths["stage"].as_f64().expect("stage width") * 1.2,
        "{widths}"
    );
    page.evaluate("document.querySelector('#vstage').scrollLeft = 60")
        .await?;
    capture(&page, "artifact-review-library-light-390-expanded-zoom.png").await?;
    press_control(&page, "#vpresent").await?;
    view(&page, "present").await?;
    capture(&page, "artifact-review-library-light-390-presented.png").await?;
    page.locator("#vpresent-exit").click().await?;
    view(&page, "expanded").await?;
    expect(&page.locator("#vzoom-level"))
        .to_have_text("125%")
        .await?;
    assert_eq!(
        page.evaluate("document.querySelector('#vstage').scrollLeft")
            .await?,
        json!(60)
    );
    same_frame(&page).await?;
    Ok(())
}

async fn deck_and_compare(t: Ctx) -> Result<(), Error> {
    let identity = enroll(&t, "review-presenter@example.test").await?;
    appearance(
        &t,
        &identity,
        json!({"libraryTheme": "light", "studioTheme": "light"}),
    )
    .await?;
    let key = t.publisher_key().await?;
    let first = DECK.replace("92 tonnes", "84 tonnes");
    let row = t
        .publish(&key, "Energy report", &first, Some("Reports"))
        .await?;
    let id = row["id"].as_str().expect("published id").to_owned();
    let updated = t
        .mcp_call(&key, "update_artifact", json!({"id": id, "html": DECK}))
        .await?;
    assert!(updated.ok(), "{}", updated.status);

    let page = t.page_as(identity.clone()).await?;
    page.set_viewport(1440, 920, 1.0).await?;
    page.goto(&format!("/{id}")).await?;
    expect(&page.locator("html"))
        .to_have_attribute("data-workspace-layout", "studio")
        .await?;
    let position = page.locator("#vdeck-position");
    expect(&position).to_have_text("Slide 1 / 5").await?;
    let inner = page.frame_locator("#vframe");
    inner
        .locator("#deck-note")
        .fill("Open with the headline")
        .await?;
    let sentinel = inner.locator("body").get_attribute("data-sentinel").await?;
    watch_frame(&page).await?;
    let requests = raw_requests(&page, &id);

    // Host controls and the deck's own controls stay in step.
    page.get_by_role(Role::new("button").exact_name("Next slide"))
        .first()
        .click()
        .await?;
    expect(&position).to_have_text("Slide 2 / 5").await?;
    inner.locator("#author-next").click().await?;
    expect(&position).to_have_text("Slide 3 / 5").await?;
    expect(&inner.locator("#tonnes"))
        .to_have_text("92 tonnes")
        .await?;
    page.locator("#vpresent").focus().await?;
    page.keyboard().press("ArrowLeft").await?;
    expect(&position).to_have_text("Slide 2 / 5").await?;
    page.keyboard().press("ArrowRight").await?;
    expect(&position).to_have_text("Slide 3 / 5").await?;
    capture(&page, "artifact-review-studio-dark-1440-deck.png").await?;

    // Stale, malformed and out-of-range messages from the frame change nothing.
    inner
        .locator("body")
        .evaluate(
            "body => { const parent = body.ownerDocument.defaultView.parent; for (const message of [{ type: 'artifact-deck:state', version: 1, instance: 'stale', index: 0, count: 5 }, { type: 'artifact-deck:state', version: 2, instance: 'stale', index: 1, count: 5 }, { type: 'artifact-deck:state', version: 1, index: 9, count: 5 }, { type: 'view:position', requestId: '<bad>', y: 1, section: 'x' }]) parent.postMessage(message, '*'); return true; }",
            Value::Null,
        )
        .await?;
    page.evaluate("new Promise(resolve => setTimeout(() => resolve(true), 150))")
        .await?;
    expect(&position).to_have_text("Slide 3 / 5").await?;

    // Present keeps the audience's slide when the review returns.
    press_control(&page, "#vpresent").await?;
    view(&page, "present").await?;
    expect(&page.locator(".vshow-deck")).to_be_visible().await?;
    page.keyboard().press("ArrowRight").await?;
    expect(&page.locator(".vshow-deck .vdeck-position"))
        .to_have_text("Slide 4 / 5")
        .await?;
    capture(&page, "artifact-review-studio-dark-1440-presented-deck.png").await?;
    page.keyboard().press("Escape").await?;
    view(&page, "review").await?;
    expect(&position).to_have_text("Slide 4 / 5").await?;
    expect(&page.locator("#vpresent")).to_be_focused().await?;
    expect(&inner.locator("#deck-note"))
        .to_have_value("Open with the headline")
        .await?;
    page.get_by_role(Role::new("button").exact_name("Previous slide"))
        .first()
        .click()
        .await?;
    expect(&position).to_have_text("Slide 3 / 5").await?;

    // Compare v1 in its own sandboxed frame. Only the scoped deck handshake and Escape are accepted.
    page.locator("#vmore-toggle").click().await?;
    page.get_by_role(Role::new("menuitem").exact_name("Compare versions"))
        .click()
        .await?;
    let reveal = page.locator("#vcompare-reveal");
    expect(&reveal).to_be_focused().await?;
    let compare = page.locator("#vcompare-frame");
    expect(&compare)
        .to_have_attribute("src", format!("/raw/{id}/rev/1?compare=1").as_str())
        .await?;
    expect(&compare)
        .to_have_attribute("sandbox", "allow-scripts")
        .await?;
    let earlier = page.frame_locator("#vcompare-frame");
    expect(&earlier.locator("#tonnes"))
        .to_have_text("84 tonnes")
        .await?;
    expect(&earlier.locator("#author-position"))
        .to_have_text("3 / 5")
        .await?;
    reveal.press("ArrowLeft").await?;
    reveal.press("ArrowLeft").await?;
    expect(&reveal)
        .to_have_attribute("aria-valuetext", "Earlier version covers 48%")
        .await?;
    expect(&page.locator("#vguide-title"))
        .to_have_text("What changed?")
        .await?;
    // The comparison frame cannot drive the review deck or any other bridge.
    earlier
        .locator("body")
        .evaluate(
            "body => { const parent = body.ownerDocument.defaultView.parent; parent.postMessage({ type: 'view:position', requestId: 'v9', y: 1, section: 'foreign' }, '*'); parent.postMessage({ type: 'state:get', key: 'x' }, '*'); return true; }",
            Value::Null,
        )
        .await?;
    capture(&page, "artifact-review-studio-dark-1440-compared.png").await?;
    expect(&position).to_have_text("Slide 3 / 5").await?;
    expect(&inner.locator("#tonnes"))
        .to_have_text("92 tonnes")
        .await?;
    for pane in [&earlier, &inner] {
        pane.locator("body")
            .evaluate(
                "body => { body.tabIndex = -1; body.focus(); return true; }",
                Value::Null,
            )
            .await?;
        page.keyboard().press("Escape").await?;
        expect(&page.locator("#vcompare-layer"))
            .to_be_hidden()
            .await?;
        expect(&page.locator("#vmore-toggle"))
            .to_be_focused()
            .await?;
        page.locator("#vmore-toggle").click().await?;
        page.get_by_role(Role::new("menuitem").exact_name("Compare versions"))
            .click()
            .await?;
        expect(&reveal).to_be_focused().await?;
    }
    page.locator("#vcompare-close").click().await?;
    expect(&page.locator("#vcompare-layer"))
        .to_be_hidden()
        .await?;
    // History delivery stays the unchanged revision without the viewer helper.
    let history = t
        .request_as(&identity)
        .get(&format!("/raw/{id}/rev/1"))
        .await?;
    assert_eq!(history.status, 200);
    assert!(history.text().contains("84 tonnes"));
    assert!(!history.text().contains("view:escape"));

    same_frame(&page).await?;
    assert_eq!(raw_requests(&page, &id), requests);
    assert_eq!(
        inner.locator("body").get_attribute("data-sentinel").await?,
        sentinel
    );

    page.set_viewport(390, 844, 1.0).await?;
    capture(&page, "artifact-review-studio-dark-390-deck.png").await?;
    // Direct links intentionally mount a fresh frame after the continuity assertions.
    page.goto(&format!("/{id}?compare=1")).await?;
    expect(&page.locator("#vcompare-bar"))
        .to_be_visible()
        .await?;
    page.locator("#vcompare-close").click().await?;
    assert_eq!(
        page.evaluate("new URL(location.href).searchParams.get('compare')")
            .await?,
        Value::Null
    );
    page.reload().await?;
    expect(&page.locator("#vcompare-bar"))
        .to_be_hidden()
        .await?;
    Ok(())
}

async fn check_layout(page: &Page, actions: &str, label: &str) -> Result<(), Error> {
    let result = page.call(
        r#"async selectors => {
          const inspector = document.querySelector('#vinspector');
          await Promise.all(inspector.getAnimations().map(animation => animation.finished));
          await document.fonts.ready;
          // A resize moves controls between the bar and the sheet in the next frame.
          await new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)));
          const width = document.documentElement.clientWidth;
          const missing = [];
          const targets = [];
          const overlaps = [];
          const sheeted = [];
          for (const selector of selectors.split(',')) {
            const node = document.querySelector(selector);
            // Controls in the More sheet are checked below. A phone deck keeps its heading for
            // screen readers only.
            if (node?.closest('#vmore-dialog:not([open])')) { sheeted.push(selector); continue; }
            if (selector === '#vheading' && width <= 600 && document.documentElement.dataset.viewerDeck === '1') continue;
            const box = node?.getBoundingClientRect();
            const hit = box && document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2);
            if (!box || !(box.width > 0 && box.height > 0 && box.x >= -.5 && box.right <= width + .5 &&
                box.y >= 0 && box.bottom <= innerHeight && node.contains(hit))) {
              missing.push({selector, box: box?.toJSON(), hit: hit?.id});
            } else if (width <= 760 && (box.height < 44 || box.width < 44)) {
              missing.push({selector, box: box.toJSON()});
            }
            if (!box?.width || !box.height) continue;
            for (const [other, rect] of targets) {
              if (Math.min(box.right, rect.right) - Math.max(box.left, rect.left) > 1 &&
                  Math.min(box.bottom, rect.bottom) - Math.max(box.top, rect.top) > 1) {
                overlaps.push([other, selector]);
              }
            }
            targets.push([selector, box]);
          }
          const bar = document.querySelector('.vbar');
          const overflowingLabels = [];
          for (const button of bar.querySelectorAll('.vreview-tools button')) {
            const box = button.getBoundingClientRect();
            if (!box.width || !box.height) continue;
            const textNodes = document.createTreeWalker(button, NodeFilter.SHOW_TEXT);
            const range = document.createRange();
            for (let text = textNodes.nextNode(); text; text = textNodes.nextNode()) {
              if (!text.textContent.trim()) continue;
              const style = getComputedStyle(text.parentElement);
              if (style.clip !== 'auto' || style.clipPath !== 'none') continue;
              range.selectNodeContents(text);
              const label = range.getBoundingClientRect();
              if (label.width && (label.left < box.left - 1 || label.right > box.right + 1)) {
                overflowingLabels.push({button: button.id, label: text.textContent.trim()});
              }
            }
          }
          const barOverflow = bar.scrollWidth - bar.clientWidth;
          const edge = bar.getBoundingClientRect().right;
          const beyondBar = barOverflow > 1 ? [...bar.querySelectorAll('*')].flatMap(node => {
            const bounds = node.getBoundingClientRect();
            return bounds.width && bounds.right > edge ? [[node.id || node.className, bounds.right]] : [];
          }) : [];
          return {missing, overlaps, overflowingLabels, sheeted, overflow: document.documentElement.scrollWidth - width,
                  bar: barOverflow, beyondBar};
        }"#,
        &[json!(actions)],
    ).await?;
    assert_eq!(result["missing"], json!([]), "{label} {result}");
    assert_eq!(result["overlaps"], json!([]), "{label} {result}");
    assert_eq!(result["overflowingLabels"], json!([]), "{label} {result}");
    assert!(
        result["overflow"].as_i64().unwrap_or(99) <= 1,
        "{label} {result}"
    );
    assert!(
        result["bar"].as_i64().unwrap_or(99) <= 1,
        "{label} {result}"
    );
    if result["sheeted"] == json!([]) {
        return Ok(());
    }
    let more = page.locator("#vmore-toggle");
    more.click().await?;
    let unreachable = page
        .call(
            r#"selectors => {
              const dialog = document.querySelector('#vmore-dialog');
              return selectors.filter(selector => {
                const node = document.querySelector(selector);
                node.scrollIntoView({block: 'nearest'});
                const box = node.getBoundingClientRect();
                const hit = document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2);
                const named = [...node.querySelectorAll('span')].some(label => label.getBoundingClientRect().width > 8);
                return !dialog.contains(node) || box.width < 44 || box.height < 44 || !node.contains(hit)
                  || box.left < 0 || box.right > innerWidth || !named;
              });
            }"#,
            &[result["sheeted"].clone()],
        )
        .await?;
    assert_eq!(unreachable, json!([]), "{label} in the More sheet");
    page.keyboard().press("Escape").await?;
    expect(&more).to_be_focused().await?;
    Ok(())
}

/// A small screen gives the artifact the page: one bar, one scroll area, everything else in the
/// More sheet, and focus that always lands on something visible.
async fn compact_page(t: Ctx) -> Result<(), Error> {
    let identity = enroll(&t, "review-compact@example.test").await?;
    let key = t.publisher_key().await?;
    let mut ids = Vec::new();
    for title in ["First walk", "Second walk"] {
        let row = t
            .publish(&key, title, LONG_DOCUMENT, Some("Guides"))
            .await?;
        ids.push(row["id"].as_str().expect("published id").to_owned());
    }
    let page = t.page_as(identity.clone()).await?;
    let more = page.locator("#vmore-toggle");
    for theme in ["light", "dark"] {
        appearance(&t, &identity, json!({"studioTheme": theme})).await?;
        for (width, height, least) in [
            (320, 640, 0.90),
            (360, 740, 0.92),
            (390, 844, 0.92),
            (412, 915, 0.92),
            (673, 841, 0.92),
            (844, 390, 0.86),
            (900, 1100, 0.92),
        ] {
            page.set_viewport(width, height, 1.0).await?;
            page.goto(&format!("/{}", ids[0])).await?;
            expect(&page.frame_locator("#vframe").locator("#field-note"))
                .to_be_visible()
                .await?;
            let result = page
                .evaluate(
                    r#"(() => {
                    const frame = document.querySelector('#vframe').getBoundingClientRect();
                    const scrolls = [document.scrollingElement, document.querySelector('.artifact-workspace-main'),
                        document.querySelector('#vdesk')].some(node => node.scrollHeight > node.clientHeight + 1);
                    const small = [...document.querySelectorAll('.artifact-workspace-main :is(a, button)')].filter(node => {
                        const box = node.getBoundingClientRect();
                        return box.width && box.height && (box.width < 44 || box.height < 44);
                    }).map(node => node.id || node.className);
                    return {share: frame.width * frame.height / (innerWidth * innerHeight), scrolls, small,
                        left: frame.left, right: innerWidth - frame.right, bottom: innerHeight - frame.bottom,
                        overflow: document.documentElement.scrollWidth - innerWidth};
                })()"#,
                )
                .await?;
            let label = format!("{theme} {width}x{height} {result}");
            assert!(result["share"].as_f64().unwrap_or(0.0) >= least, "{label}");
            assert_eq!(result["scrolls"], json!(false), "{label}");
            assert_eq!(result["small"], json!([]), "{label}");
            for edge in ["left", "right", "bottom", "overflow"] {
                assert!(result[edge].as_f64().unwrap_or(9.0) <= 1.0, "{label}");
            }
        }
    }

    // Pin mode has its own bar with a way out, and focus returns to the visible control.
    page.set_viewport(390, 844, 1.0).await?;
    page.goto(&format!("/{}", ids[0])).await?;
    let pin_bar = page.locator("#vpin-bar");
    let cancel = page.locator("#vpin-cancel");
    expect(&pin_bar).to_be_hidden().await?;
    press_control(&page, "#vcomment-toggle").await?;
    expect(&page.locator("#vmore-dialog"))
        .to_be_hidden()
        .await?;
    expect(&page.locator("#vpin-hint"))
        .to_have_text("Tap the spot for your note")
        .await?;
    expect(&cancel).to_be_focused().await?;
    cancel.click().await?;
    expect(&pin_bar).to_be_hidden().await?;
    expect(&more).to_be_focused().await?;

    // Present, Zoom and Share start from the sheet and give focus back.
    press_control(&page, "#vpresent").await?;
    view(&page, "present").await?;
    page.keyboard().press("Escape").await?;
    view(&page, "review").await?;
    expect(&more).to_be_focused().await?;
    press_control(&page, "#vexpand").await?;
    view(&page, "expanded").await?;
    page.locator("#vcollapse").click().await?;
    view(&page, "review").await?;
    expect(&more).to_be_focused().await?;
    press_control(&page, "#vshare-toggle").await?;
    expect(&page.locator("#inspector-title"))
        .to_have_text("Share First walk")
        .await?;
    page.keyboard().press("Escape").await?;
    expect(&more).to_be_focused().await?;

    // The library drawer opens from the sheet and closes back to the same button.
    more.click().await?;
    page.locator("[data-open-navigation]").click().await?;
    expect(&page.locator("#workspace-drawer"))
        .to_be_visible()
        .await?;
    page.keyboard().press("Escape").await?;
    expect(&more).to_be_focused().await?;

    // Turning the screen moves the same controls between the bar and the sheet without
    // reloading the artifact.
    watch_frame(&page).await?;
    let placed = "new Promise(done => requestAnimationFrame(() => requestAnimationFrame(() => done(['.vreact.fav.vtool', '#vcomment-toggle', '#vexpand', '.vwork-nav'].map(selector => !!document.querySelector(selector).closest('#vmore-dialog'))))))";
    assert_eq!(
        page.evaluate(placed).await?,
        json!([true, true, true, true])
    );
    page.set_viewport(700, 844, 1.0).await?;
    assert_eq!(
        page.evaluate(placed).await?,
        json!([false, false, true, true])
    );
    page.set_viewport(1440, 900, 1.0).await?;
    assert_eq!(
        page.evaluate(placed).await?,
        json!([false, false, false, false])
    );
    expect(&page.locator("#vguide")).to_be_visible().await?;
    expect(&page.locator("#vrecent-list a").first())
        .to_be_visible()
        .await?;
    expect(&page.locator("#vexpand"))
        .to_have_text("Expand")
        .await?;
    page.set_viewport(390, 844, 1.0).await?;
    same_frame(&page).await?;

    // Previous and next stay one tap into the sheet.
    more.click().await?;
    let next = page.locator(".vwork-nav a[rel=next]");
    let target = next.get_attribute("href").await?.expect("next link");
    next.click().await?;
    expect(&page.locator("#shell-config"))
        .to_have_attribute(
            "data-artifact-id",
            json!(target.trim_start_matches('/')).to_string(),
        )
        .await?;
    Ok(())
}

async fn responsive_layouts(t: Ctx) -> Result<(), Error> {
    let identity = enroll(&t, "review-layouts-with-a-long-identity@example.test").await?;
    let key = t.publisher_key().await?;
    // Fill all six Studio slots so the narrow desktop check can detect clipping.
    for title in ["Trail map", "Launch plans", "Weather", "Signal studies"] {
        t.publish(&key, title, LONG_DOCUMENT, Some("Guides"))
            .await?;
    }
    let row = t
        .publish(&key, "Field notes", LONG_DOCUMENT, Some("Guides"))
        .await?;
    let id = row["id"].as_str().expect("published id").to_owned();
    let page = t.page_as(identity.clone()).await?;
    for layout in ["studio"] {
        for theme in ["light", "dark"] {
            appearance(
                &t,
                &identity,
                json!({"workspaceLayout": layout, "libraryTheme": theme, "studioTheme": theme}),
            )
            .await?;
            for width in [320, 390, 410, 430, 768, 912, 1024, 1440] {
                page.set_viewport(width, 900, 1.0).await?;
                page.goto(&format!("/{id}")).await?;
                expect(&page.locator("html"))
                    .to_have_attribute("data-theme", theme)
                    .await?;
                expect(&page.frame_locator("#vframe").locator("#field-note"))
                    .to_be_visible()
                    .await?;
                if width <= 900 {
                    check_layout(&page, ACTIONS, &format!("{layout} {theme} {width}")).await?;
                } else if (901..1200).contains(&width) {
                    check_layout(
                        &page,
                        &format!(".vreact.fav,{TABLET_ACTIONS}"),
                        &format!("{layout} {theme} {width}"),
                    )
                    .await?;
                    let tablet_toolbar = page.evaluate(r#"(() => {
                        const hidden = selector => {
                            const element = document.querySelector(selector);
                            return !element || getComputedStyle(element).display === 'none'
                                || element.getBoundingClientRect().width === 0;
                        };
                        const toolbar = document.querySelector('.vbar');
                        const bounds = toolbar.getBoundingClientRect();
                        const labels = [...toolbar.querySelectorAll(
                            '.vreview-tools :is(.vcomment-toggle, .vfeedback-open, .vexpand) > span:not(.vfb-count)'
                        )];
                        return hidden('#vheading') && hidden('.vwork-name')
                            && labels.length >= 3 && labels.every(label => {
                                const style = getComputedStyle(label);
                                const box = label.getBoundingClientRect();
                                return style.display !== 'none' && box.width > 10
                                    && box.left >= bounds.left && box.right <= bounds.right;
                            }) && toolbar.scrollWidth <= toolbar.clientWidth;
                    })()"#).await?;
                    assert_eq!(
                        tablet_toolbar,
                        json!(true),
                        "Studio tablet toolbar should retain named actions at {width}px"
                    );
                } else {
                    check_layout(&page, ACTIONS, &format!("{layout} {theme} {width}")).await?;
                }
                if layout == "studio" && width == 912 {
                    let beside = page
                        .evaluate(
                            r#"(() => {
                        const frame = document.querySelector('#vframe').getBoundingClientRect();
                        const story = document.querySelector('#vstory').getBoundingClientRect();
                        return story.width > 0 && story.left >= frame.right - 1
                            && Math.abs(story.top - frame.top) < 8;
                    })()"#,
                        )
                        .await?;
                    assert_eq!(
                        beside,
                        json!(true),
                        "Studio guidance beside artifact at 912px"
                    );
                }
                let more = page.locator("#vmore-toggle");
                more.click().await?;
                expect(&page.locator("#vmore-heading"))
                    .to_have_text("Field notes")
                    .await?;
                let centered = page.evaluate(r#"(() => {
                    const dialog = document.querySelector('#vmore-dialog');
                    const box = dialog.getBoundingClientRect();
                    const [details, history] = [...dialog.querySelectorAll('[role=menuitem]')].map(el => el.getBoundingClientRect());
                    const sheet = innerWidth <= 900;
                    return dialog.matches(':modal') && dialog.scrollWidth <= dialog.clientWidth
                        && Math.abs(box.left + box.width / 2 - innerWidth / 2) < 2
                        && (sheet ? Math.abs(box.bottom - innerHeight) < 2 : Math.abs(box.top + box.height / 2 - innerHeight / 2) < 2)
                        && (sheet || history.left > details.left && history.top === details.top);
                })()"#).await?;
                assert_eq!(centered, json!(true), "{layout} {theme} {width}");
                page.keyboard().press("Escape").await?;
                expect(&more).to_be_focused().await?;
                if [320, 390, 1440].contains(&width) {
                    capture(
                        &page,
                        &format!("viewer-library-width-{layout}-{theme}-{width}-normal.png"),
                    )
                    .await?;
                }
                press_control(&page, "#vexpand").await?;
                view(&page, "expanded").await?;
                if width > 900 {
                    expect(&page.locator("#vstory")).to_be_hidden().await?;
                }
                check_layout(
                    &page,
                    EXPANDED_ACTIONS,
                    &format!("{layout} {theme} {width} expanded"),
                )
                .await?;
                page.locator("#vcollapse").click().await?;
                view(&page, "review").await?;
            }
        }
    }
    page.set_viewport(1440, 900, 1.0).await?;
    page.goto(&format!("/{id}")).await?;
    let stage = page
        .evaluate(
            "(() => { const f = document.querySelector('#vframe').getBoundingClientRect(); const context = document.querySelector('#vstory').getBoundingClientRect(); return { left: f.left, width: f.width, right: f.right, bottom: f.bottom, strip: document.querySelector('#vrecent').getBoundingClientRect().top, context: context.left, contextWidth: context.width, rails: document.querySelectorAll('.workspace-rail').length }; })()",
        )
        .await?;
    let measure = |key: &str| stage[key].as_f64().expect("layout dimension");
    assert_eq!(stage["rails"], json!(0), "{stage}");
    assert!(
        measure("left") <= 48.0 && measure("width") >= 920.0,
        "{stage}"
    );
    assert!(
        measure("context") > measure("right") && measure("contextWidth") >= 320.0,
        "{stage}"
    );
    assert!(measure("strip") >= measure("bottom"), "{stage}");

    // Navigation stays in one drawer at every width.
    let navigation = page.locator("#workspace-nav-toggle");
    let drawer = page.locator("#workspace-drawer");
    let primary = drawer.get_by_role(Role::new("navigation").exact_name("Primary"));
    let browse = primary.get_by_role(Role::new("link").exact_name("All artifacts"));
    let starters = primary.get_by_role(Role::new("link").exact_name("Starters"));
    expect(&drawer).to_be_hidden().await?;
    navigation.press("Enter").await?;
    expect(&drawer).to_be_visible().await?;
    expect(&page.locator("#workspace-nav-close"))
        .to_be_focused()
        .await?;
    expect(&drawer.get_by_role(Role::new("link").exact_name("Artifact Index home")))
        .to_be_visible()
        .await?;
    let account = drawer.locator(".workspace-identity strong");
    let email = "review-layouts-with-a-long-identity@example.test";
    expect(&account).to_have_text(email).await?;
    expect(&account).to_have_attribute("title", email).await?;
    let readable = account
        .evaluate(
            "node => node.offsetHeight < 26 && (node.scrollWidth <= node.clientWidth || (getComputedStyle(node).textOverflow === 'ellipsis' && getComputedStyle(node).overflow === 'hidden'))",
            Value::Null,
        )
        .await?;
    assert_eq!(readable, json!(true), "the drawer identity must fit");
    expect(&drawer.locator(".workspace-identity small"))
        .to_have_text("Member")
        .await?;
    expect(&page.locator("#workspace-account-dialog .workspace-account-signout"))
        .to_have_attribute("href", "/cdn-cgi/access/logout")
        .await?;
    expect(&primary.get_by_role(Role::new("link").exact_name("Administration")))
        .to_have_count(0)
        .await?;
    expect(&browse)
        .to_have_attribute("href", "/?browse=1&view=all")
        .await?;
    expect(&starters)
        .to_have_attribute("href", "/starters?catalog=1")
        .await?;
    capture(&page, "artifact-review-1440-navigation.png").await?;
    page.keyboard().press("Escape").await?;
    expect(&drawer).to_be_hidden().await?;
    expect(&navigation).to_be_focused().await?;
    page.locator("#vexpand").press("Enter").await?;
    view(&page, "expanded").await?;
    page.locator("#vcollapse").press("Enter").await?;
    view(&page, "review").await?;

    let settings = page.locator(".artifact-workspace-header .viewer-studio-appearance");
    settings.press("Enter").await?;
    page.locator("#workspace-account-dialog [data-open-personal]")
        .press("Enter")
        .await?;
    let personal = page.locator("[data-ui=personal-settings]");
    expect(&personal).to_be_visible().await?;
    let back_to_work = page.locator("[data-personal-back]");
    expect(&back_to_work).to_be_focused().await?;
    back_to_work.click().await?;
    expect(&personal).to_be_hidden().await?;
    expect(&settings).to_be_focused().await?;
    page.locator("#vmore-toggle").click().await?;
    page.locator("#vmore-menu [data-action-settings]")
        .click()
        .await?;
    expect(&personal).to_be_visible().await?;
    expect(&back_to_work).to_be_focused().await?;
    back_to_work.click().await?;
    expect(&personal).to_be_hidden().await?;
    navigation.press("Enter").await?;
    starters.press("Enter").await?;
    expect(&page.locator("h1:visible"))
        .to_contain_text("Starters")
        .await?;
    assert!(page.url().contains("/starters?catalog=1"), "{}", page.url());
    expect(&page.locator(".starter-back"))
        .to_have_attribute("aria-label", "Back to Library")
        .await?;
    expect(&page.locator(".starter-back"))
        .to_have_attribute("href", "/")
        .await?;
    page.locator(".starter-back").click().await?;
    expect(&page.locator("#q")).to_be_visible().await?;

    // The strip lists recent artifacts from the authorized library API.
    let sibling = t
        .publish(
            &key,
            "Studio transition check",
            LONG_DOCUMENT,
            Some("Guides"),
        )
        .await?;
    let sibling_id = sibling["id"]
        .as_str()
        .expect("published sibling id")
        .to_owned();
    page.goto(&format!("/{id}")).await?;
    expect(&page.locator(&format!("#vrecent-list a[href=\"/{id}\"]")))
        .to_have_attribute("aria-current", "page")
        .await?;
    let preview = page.locator(&format!("#vrecent-list a[href=\"/{id}\"] img"));
    let src = preview.get_attribute("src").await?.unwrap();
    let digest = src
        .strip_prefix(&format!("/thumbnails/{id}?v="))
        .and_then(|query| query.strip_suffix("&view=gallery720"))
        .unwrap();
    assert_eq!(digest.len(), 64);
    assert!(digest.bytes().all(|byte| byte.is_ascii_hexdigit()));
    page.set_viewport(1440, 900, 1.0).await?;
    expect(&page.locator(&format!("#vrecent-list a[href=\"/{sibling_id}\"]")))
        .to_be_visible()
        .await?;

    page.locator(".viewer-shortcut[aria-label=Starters]")
        .click()
        .await?;
    expect(&page.locator("#starters-content"))
        .to_be_visible()
        .await?;
    page.go_back().await?;
    expect(&page.locator(&format!("#vrecent-list a[href=\"/{id}\"]")))
        .to_have_attribute("aria-current", "page")
        .await?;

    // Selecting the current artifact is a no-op. Keep its live frame so clicking
    // the selected thumbnail cannot restart its work.
    let current_url = page.url();
    page.evaluate(
        "window.__reviewSwitch = { frame: document.querySelector('#vframe'), loads: 0 }; window.__reviewSwitch.frame.addEventListener('load', () => window.__reviewSwitch.loads++);",
    )
    .await?;
    page.locator(&format!("#vrecent-list a[href=\"/{id}\"]"))
        .click()
        .await?;
    assert_eq!(page.url(), current_url, "current artifact click navigated");
    assert_eq!(
        page.evaluate("(() => { const state = window.__reviewSwitch; return !!state && document.querySelector('#vframe') === state.frame && state.loads === 0; })()")
            .await?,
        json!(true),
        "current artifact click recreated the frame or document"
    );

    // A different recent artifact still navigates and becomes the selected item.
    page.locator(&format!("#vrecent-list a[href=\"/{sibling_id}\"]"))
        .click()
        .await?;
    expect(&page.locator("html"))
        .to_have_attribute("data-workspace-layout", "studio")
        .await?;
    expect(&page.locator(&format!("#vrecent-list a[href=\"/{sibling_id}\"]")))
        .to_have_attribute("aria-current", "page")
        .await?;
    let dimensions = page
        .evaluate("({width: document.documentElement.clientWidth, scrollWidth: document.documentElement.scrollWidth})")
        .await?;
    assert!(
        dimensions["scrollWidth"].as_f64().unwrap_or(f64::MAX)
            <= dimensions["width"].as_f64().unwrap_or(0.0) + 1.0,
        "Studio navigation overflowed: {dimensions}"
    );
    // Recent items fit their own width and follow the guidance without overlap.
    expect(&page.locator("#vrecent-list a"))
        .to_have_count(6)
        .await?;
    for (width, height) in [(1280, 720), (1024, 844), (990, 420), (912, 500), (912, 844)] {
        page.set_viewport(width, height, 1.0).await?;
        expect(&page.locator("#vguide")).to_be_visible().await?;
        expect(&page.locator("#vrecent")).to_be_visible().await?;
        assert_eq!(
            page.evaluate(
                r#"(() => {
                const list = document.querySelector('#vrecent-list');
                const desk = document.querySelector('#vdesk');
                desk.scrollTop = desk.scrollHeight;
                const actions = document.querySelector('.vstory-actions').getBoundingClientRect();
                const recent = document.querySelector('#vrecent').getBoundingClientRect();
                if (list.scrollWidth > list.clientWidth + 1 || actions.bottom > recent.top + 1) return false;
                const top = list.firstElementChild.getBoundingClientRect().top;
                return [...list.children].every(item => item.getBoundingClientRect().top === top)
                    && [...document.querySelectorAll('#vrecent a')].every(link => {
                        const box = link.getBoundingClientRect();
                        return link.contains(document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2));
                    });
            })()"#
            )
            .await?,
            json!(true),
            "recent items clipped at {width}x{height}"
        );
    }

    // Compact widths leave the guidance and the strip out, and keep one scroll area.
    page.set_viewport(320, 844, 1.0).await?;
    expect(&page.locator("#vguide")).to_be_hidden().await?;
    expect(&page.locator("#vrecent")).to_be_hidden().await?;
    let arrows = ".vwork-nav a[rel=prev],.vwork-nav a[rel=next]";
    check_layout(&page, &format!("{ACTIONS},{arrows}"), "phone navigation").await?;
    press_control(&page, "#vexpand").await?;
    view(&page, "expanded").await?;
    check_layout(
        &page,
        &format!("{EXPANDED_ACTIONS},{arrows}"),
        "expanded phone navigation",
    )
    .await?;
    assert_eq!(
        page.evaluate("document.querySelector('#vdesk').scrollTop")
            .await?,
        json!(0)
    );
    page.locator("#vmore-toggle").click().await?;
    let next = page.locator(".vwork-nav a[rel=next]");
    let target = next.get_attribute("href").await?.expect("next link");
    assert!(target.ends_with("?view=expanded"), "{target}");
    let next_id = target.trim_start_matches('/').split('?').next().unwrap();
    next.click().await?;
    expect(&page.locator("#shell-config"))
        .to_have_attribute("data-artifact-id", json!(next_id).to_string())
        .await?;
    view(&page, "expanded").await?;
    page.locator("#vcollapse").focus().await?;
    page.keyboard().press("ArrowLeft").await?;
    expect(&page.locator("#shell-config"))
        .to_have_attribute("data-artifact-id", json!(sibling_id).to_string())
        .await?;
    view(&page, "expanded").await?;
    page.locator("#vcollapse").click().await?;
    view(&page, "review").await?;
    assert!(!page.url().contains("view=expanded"));
    page.set_viewport(1440, 900, 1.0).await?;

    // Guidance can be dismissed and stays dismissed for this browser.
    page.get_by_role(Role::new("button").exact_name("Dismiss review guidance"))
        .focus()
        .await?;
    page.keyboard().press("Enter").await?;
    expect(&page.locator("#vguide")).to_be_hidden().await?;
    expect(&page.locator(".vstory-actions [data-inspector-open=history]"))
        .to_be_focused()
        .await?;
    page.reload().await?;
    expect(&page.locator("#vguide")).to_be_hidden().await?;
    Ok(())
}

/// Assert that `selector` is on screen, at least `min` pixels square, and that a click at its
/// centre reaches it rather than a sheet, banner or header laid over it.
async fn back_target(page: &Page, selector: &str, min: f64, label: &str) -> Result<(), Error> {
    let result = page
        .evaluate(&format!(
            "(() => {{ const node = document.querySelector('{selector}'); if (!node) return {{ missing: true }}; const box = node.getBoundingClientRect(); const hit = document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2); return {{ width: box.width, height: box.height, left: box.left, right: box.right, top: box.top, bottom: box.bottom, viewWidth: document.documentElement.clientWidth, viewHeight: innerHeight, hit: !!hit && (hit === node || node.contains(hit)), hitNode: hit ? (hit.id || hit.className || hit.tagName) : null, text: node.textContent.trim() }}; }})()"
        ))
        .await?;
    let number = |key: &str| result[key].as_f64().unwrap_or(f64::NAN);
    assert_eq!(result["hit"], json!(true), "{label} {result}");
    assert!(
        number("width") >= min && number("height") >= min,
        "{label} {result}"
    );
    assert!(
        number("left") >= -0.5
            && number("top") >= -0.5
            && number("right") <= number("viewWidth") + 0.5
            && number("bottom") <= number("viewHeight") + 0.5,
        "{label} {result}"
    );
    assert!(
        !result["text"].as_str().unwrap_or("").is_empty(),
        "{label} {result}"
    );
    Ok(())
}

async fn back_returns(t: Ctx) -> Result<(), Error> {
    let identity = enroll(&t, "review-back@example.test").await?;
    let key = t.publisher_key().await?;
    let row = t
        .publish(&key, "Return route notes", LONG_DOCUMENT, Some("Guides"))
        .await?;
    let id = row["id"].as_str().expect("published id").to_owned();
    let page = t.page_as(identity.clone()).await?;
    enable_reader(&page, &id).await?;
    // One link leads back to the list at every width.
    for (layout, back) in [("studio", ".vhome")] {
        appearance(
            &t,
            &identity,
            json!({"libraryTheme": "light", "studioTheme": "light"}),
        )
        .await?;
        for (width, height) in [
            (320, 844),
            (390, 844),
            (390, 350),
            (768, 1024),
            (900, 320),
            (910, 700),
            (1024, 768),
            (1440, 900),
        ] {
            page.set_viewport(width, height, 1.0).await?;
            page.goto(&format!("/{id}")).await?;
            expect(&page.locator("html"))
                .to_have_attribute("data-workspace-layout", layout)
                .await?;
            expect(&page.locator(back)).to_be_visible().await?;
            let min = if width <= 760 { 44.0 } else { 34.0 };
            back_target(&page, back, min, &format!("{layout} {width}x{height}")).await?;
            if height <= 350 {
                page.locator("#vmore-toggle").press("ArrowDown").await?;
                expect(&page.locator("[data-reader-menu=compact]"))
                    .to_be_visible()
                    .await?;
                page.keyboard().press("Escape").await?;
                expect(&page.locator("#vmore-menu")).to_be_hidden().await?;
                let visible = page
                    .frame_locator("#vframe")
                    .locator("#cover h1")
                    .evaluate("heading => ({ bottom: heading.getBoundingClientRect().bottom, height: heading.ownerDocument.defaultView.innerHeight })", Value::Null)
                    .await?;
                let frame_height = visible["height"].as_f64().expect("frame viewport height");
                assert!(
                    frame_height >= 160.0 && visible["bottom"].as_f64().unwrap() <= frame_height,
                    "{layout} {width}x{height} {visible}"
                );
            }
            if [(320, 844), (390, 350), (900, 320)].contains(&(width, height)) {
                capture(
                    &page,
                    &format!("artifact-review-{layout}-{width}x{height}-return.png"),
                )
                .await?;
            }
        }

        // Keyboard: the return is a real link that Enter follows.
        page.set_viewport(390, 350, 1.0).await?;
        page.goto(&format!("/{id}")).await?;
        page.locator(back).focus().await?;
        expect(&page.locator(back)).to_be_focused().await?;
        page.keyboard().press("Enter").await?;
        expect(&page.locator("#q")).to_be_visible().await?;
        assert!(!page.url().contains(&id), "{layout} {}", page.url());

        // Pointer: a short desktop window still reaches the return.
        page.set_viewport(900, 320, 1.0).await?;
        page.goto(&format!("/{id}")).await?;
        page.locator(back).click().await?;
        expect(&page.locator("#q")).to_be_visible().await?;
        assert!(!page.url().contains(&id), "{layout} {}", page.url());
    }
    Ok(())
}

async fn enable_reader(page: &Page, id: &str) -> Result<(), Error> {
    // Stub the operator capability only. The real viewer, authorization, reader and frame run.
    page.route_glob(&format!("**/{id}/speech/voices"), |route| async move {
        route
            .fulfill(Response::json(
                200,
                &json!({"enabled":true,"voices":[{"id":"fixture_voice","name":"Fixture Voice"}]}),
            ))
            .await
    })
    .await
}

const DECK_AND_BELL: &str =
    "#vpush-toggle,#vdeck-nav [data-deck-step='-1'],#vdeck-nav [data-deck-step='1']";

async fn check_deck_toolbar(page: &Page, layout: &str, expanded: bool) -> Result<(), Error> {
    let (mode, actions) = if expanded {
        ("expanded", EXPANDED_ACTIONS)
    } else {
        ("review", ACTIONS)
    };
    for pane in ["closed", "feedback", "share"] {
        match pane {
            "feedback" => page.locator("#vfeedback-open").click().await?,
            "share" => press_control(page, "#vshare-toggle").await?,
            _ => {}
        }
        if pane != "closed" {
            expect(&page.locator(&format!("#inspector-{pane}")))
                .to_be_visible()
                .await?;
        }
        for width in [
            320, 390, 460, 601, 640, 760, 768, 844, 900, 901, 1024, 1101, 1152, 1200, 1280, 1321,
            1366, 1440,
        ] {
            let height = if expanded && width == 844 && pane != "share" {
                390
            } else {
                844
            };
            page.set_viewport(width, height, 1.0).await?;
            let listen = if width > 1100 { ",#vreader-toggle" } else { "" };
            // Both inspector styles are modal. Only Expanded feedback belongs at the edge.
            let targets = if pane != "closed" {
                assert_eq!(
                    page.locator("#vinspector.is-edge").count().await?,
                    usize::from(expanded && pane == "feedback")
                );
                expect(&page.locator(".artifact-workspace-main"))
                    .to_have_attribute("inert", "")
                    .await?;
                expect(&page.locator("#vinspector"))
                    .to_have_attribute("aria-modal", "true")
                    .await?;
                expect(&page.locator(".inspector-tabs"))
                    .to_be_hidden()
                    .await?;
                if pane == "feedback" {
                    "#vinspector-close,#vfb-compose-open,#vfb-pin-open".to_owned()
                } else {
                    "#vinspector-close,[data-share-copy],.vshare-done".to_owned()
                }
            } else {
                format!("{actions},{DECK_AND_BELL}{listen}")
            };
            check_layout(page, &targets, &format!("{layout} {width} {mode} {pane}")).await?;
            if expanded && pane == "feedback" {
                let geometry = page.evaluate(r#"(() => {
                    const box = document.getElementById('vinspector').getBoundingClientRect();
                    const backdrop = getComputedStyle(document.querySelector('.vinspector-backdrop'));
                    return {left: box.left, right: box.right, bottom: box.bottom,
                            height: box.height, width: box.width, blur: backdrop.backdropFilter};
                })()"#).await?;
                let number = |key: &str| geometry[key].as_f64().unwrap();
                assert_eq!(geometry["blur"], "none", "{geometry}");
                if width <= 900 {
                    assert!(
                        number("left").abs() <= 0.5
                            && (number("right") - f64::from(width)).abs() <= 0.5
                            && (number("bottom") - f64::from(height)).abs() <= 0.5
                            && number("height") <= f64::from(height) * 0.64 + 1.0,
                        "expanded feedback bottom sheet at {width}px: {geometry}"
                    );
                } else {
                    assert!(
                        (number("width") - 390.0).abs() <= 0.5
                            && (number("right") + 18.0 - f64::from(width)).abs() <= 0.5,
                        "expanded feedback side sheet at {width}px: {geometry}"
                    );
                }
            }
            if expanded && pane == "feedback" && width == 844 {
                page.locator("#vfb-compose-open").click().await?;
                check_layout(
                    page,
                    "#vfb-body,#vfb-compose-back,.vfb-send",
                    "landscape feedback form",
                )
                .await?;
                page.locator("#vfb-compose-back").click().await?;
            }
            if expanded && pane == "closed" && width == 844 {
                let zoom = page.locator("#vzoom-tools [data-zoom-step='1']");
                zoom.click().await?;
                expect(&page.locator("#vzoom-level"))
                    .to_have_text("125%")
                    .await?;
                page.locator("#vzoom-tools [data-zoom-step='0']")
                    .click()
                    .await?;
                expect(&page.locator("#vzoom-level"))
                    .to_have_text("100%")
                    .await?;
            }
            if expanded && pane == "closed" {
                if width <= 900 {
                    expect(&page.locator("#vzoom-tools"))
                        .to_be_visible()
                        .await?;
                } else {
                    expect(&page.locator("#vzoom-tools")).to_be_hidden().await?;
                }
            }
            if expanded && pane == "closed" && [320, 390, 460, 768, 1024].contains(&width) {
                page.locator("#vdeck-nav [data-deck-step='1']")
                    .click()
                    .await?;
                expect(&page.locator("#vdeck-position"))
                    .to_have_text("Slide 2 / 5")
                    .await?;
                page.locator("#vdeck-nav [data-deck-step='-1']")
                    .click()
                    .await?;
                expect(&page.locator("#vdeck-position"))
                    .to_have_text("Slide 1 / 5")
                    .await?;
            }
            if matches!(
                (mode, pane, width),
                ("review", "closed", 601)
                    | ("review", "share", 390 | 768 | 1024)
                    | ("review", "feedback", 1200 | 1440)
                    | ("expanded", "feedback", 390 | 768 | 1152)
            ) {
                capture(
                    page,
                    &format!("viewer-library-width-{layout}-{mode}-{width}-{pane}.png"),
                )
                .await?;
            }
        }
        if pane != "closed" {
            page.keyboard().press("Escape").await?;
            let opener = if pane == "feedback" {
                "#vfeedback-open"
            } else {
                "#vshare-toggle"
            };
            expect(&page.locator(opener)).to_be_focused().await?;
            check_layout(
                page,
                &format!("{actions},{DECK_AND_BELL},#vreader-toggle"),
                "after closing review dialog",
            )
            .await?;
        }
    }
    same_frame(page).await
}

async fn inspector_route_state(t: Ctx) -> Result<(), Error> {
    let key = t.publisher_key().await?;
    let row = t
        .publish(
            &key,
            "Inspector route state",
            "<!doctype html><h1>Inspector route state</h1>",
            None,
        )
        .await?;
    let id = row["id"].as_str().expect("published id");
    let page = t.page().await?;

    page.goto(&format!("/{id}?panel=history")).await?;
    expect(&page.locator("#tab-history"))
        .to_have_attribute("aria-selected", "true")
        .await?;
    page.locator("#tab-details").click().await?;
    expect(&page.locator("#tab-details"))
        .to_have_attribute("aria-selected", "true")
        .await?;
    assert_eq!(
        page.evaluate("new URL(location.href).searchParams.get('panel')")
            .await?,
        json!("details")
    );
    page.reload().await?;
    expect(&page.locator("#tab-details"))
        .to_have_attribute("aria-selected", "true")
        .await?;
    page.locator("#vinspector-close").click().await?;
    assert_eq!(
        page.evaluate("new URL(location.href).searchParams.get('panel')")
            .await?,
        Value::Null
    );
    page.reload().await?;
    expect(&page.locator("#vinspector")).to_be_hidden().await?;

    // The compact player and a direct-link inspector can coexist on desktop.
    enable_reader(&page, id).await?;
    page.set_viewport(1440, 900, 1.0).await?;
    page.goto(&format!("/{id}?panel=history")).await?;
    page.locator("#vreader-toggle").click().await?;
    expect(&page.locator("#vreader-mini"))
        .to_be_visible()
        .await?;
    page.locator("#tab-share").click().await?;
    page.locator("#vinspector-close").click().await?;
    assert_eq!(
        page.evaluate("new URL(location.href).searchParams.get('panel')")
            .await?,
        json!("listen")
    );
    page.reload().await?;
    expect(&page.locator("#vreader-mini"))
        .to_be_visible()
        .await?;
    expect(&page.locator("#vinspector")).to_be_hidden().await?;

    page.set_viewport(320, 780, 1.0).await?;
    page.locator("#vmore-toggle").click().await?;
    expect(&page.locator("#vdelete-trigger"))
        .to_be_visible()
        .await?;
    let menu = page
        .evaluate(
            r#"(() => {
            const dialog = document.querySelector('#vmore-dialog');
            return [dialog.querySelectorAll('[role=menuitem]').length,
                dialog.scrollHeight - dialog.clientHeight];
        })()"#,
        )
        .await?;
    assert_eq!(
        menu,
        json!([17, 0]),
        "all 17 actions should fit the narrow menu without scrolling"
    );
    page.keyboard().press("Escape").await?;
    page.set_viewport(1440, 900, 1.0).await?;

    let feedback = t
        .api(
            "POST",
            &format!("/{id}/feedback"),
            Some(json!({"body": "Open this from a notification."})),
        )
        .await?;
    assert_eq!(feedback.status, 201);
    let feedback_id = feedback.json()["id"]
        .as_str()
        .expect("feedback id")
        .to_owned();
    page.goto(&format!("/{id}?panel=history&feedback={feedback_id}"))
        .await?;
    expect(&page.locator("#tab-feedback"))
        .to_have_attribute("aria-selected", "true")
        .await?;
    page.locator("#vinspector-close").click().await?;
    assert_eq!(
        page.evaluate("new URL(location.href).searchParams.get('feedback')")
            .await?,
        Value::Null
    );
    page.reload().await?;
    expect(&page.locator("#vinspector")).to_be_hidden().await?;

    page.goto(&format!("/{id}?panel=pin")).await?;
    expect(&page.locator("body"))
        .to_have_class(regex("vpinning", ""))
        .await?;
    page.keyboard().press("Escape").await?;
    assert_eq!(
        page.evaluate("new URL(location.href).searchParams.get('panel')")
            .await?,
        Value::Null
    );
    page.reload().await?;
    expect(&page.locator("body"))
        .not()
        .to_have_class(regex("vpinning", ""))
        .await?;
    Ok(())
}

async fn reader_and_deck(t: Ctx) -> Result<(), Error> {
    let identity = enroll(&t, "review-deck-reader@example.test").await?;
    let key = t.publisher_key().await?;
    let row = t
        .publish(&key, "Energy report", DECK, Some("Reports"))
        .await?;
    let id = row["id"].as_str().expect("published id");
    let page = t.page_as(identity.clone()).await?;
    enable_reader(&page, id).await?;
    page.route_glob("**/push/config", |route| async move {
        route
            .fulfill(Response::json(
                200,
                &json!({"enabled":true,"vapid_public_key":"AQ"}),
            ))
            .await
    })
    .await?;
    page.route_glob(&format!("**/{id}/push"), |route| async move {
        route
            .fulfill(Response::json(200, &json!({"opted_in":false})))
            .await
    })
    .await?;

    for layout in ["studio"] {
        appearance(
            &t,
            &identity,
            json!({"libraryTheme":"light","studioTheme":"light","studioDiscoveryDismissed":true}),
        )
        .await?;
        page.set_viewport(320, 844, 1.0).await?;
        page.goto(&format!("/{id}")).await?;
        expect(&page.locator("#vdeck-nav")).to_be_visible().await?;
        expect(&page.locator("#vpush-toggle"))
            .not()
            .to_have_attribute("hidden", "")
            .await?;
        watch_frame(&page).await?;
        check_layout(
            &page,
            &format!("{ACTIONS},{DECK_AND_BELL}"),
            &format!("{layout} 320 before opening Listen"),
        )
        .await?;
        page.locator("#vmore-toggle").click().await?;
        page.locator("[data-reader-menu=compact]").click().await?;
        expect(&page.locator("#vreader-mini-play"))
            .to_be_enabled()
            .await?;
        check_deck_toolbar(&page, layout, false).await?;

        page.locator("#vreader-mini-close").click().await?;
        page.locator("#vreader-toggle").click().await?;
        expect(&page.locator("#vreader-mini-play"))
            .to_be_enabled()
            .await?;
        press_control(&page, "#vexpand").await?;
        view(&page, "expanded").await?;
        check_deck_toolbar(&page, layout, true).await?;
        page.locator("#vcollapse").click().await?;
        view(&page, "review").await?;
        same_frame(&page).await?;
    }

    page.set_viewport(1440, 900, 1.0).await?;
    page.goto(&format!("/{id}")).await?;
    expect(&page.locator("#vreader-toggle"))
        .to_be_visible()
        .await?;
    watch_frame(&page).await?;
    page.locator("#vreader-toggle").press("Enter").await?;
    let settings = page.get_by_role(Role::new("button").exact_name("Reader settings"));
    settings.press("Enter").await?;
    expect(&page.locator("#vreader-minimize"))
        .to_be_focused()
        .await?;
    // Listen fills the workspace, with its settings beside the player and the document below it.
    let widths = page
        .evaluate(
            r#"Object.fromEntries(['#vframe', '#vreader-panel',
        '.vreader-playback', '.vreader-side'].map(selector => [selector,
        document.querySelector(selector).getBoundingClientRect().toJSON()]))"#,
        )
        .await?;
    let edge = |part: &str, key: &str| widths[part][key].as_f64().expect("layout dimension");
    assert!(
        edge("#vframe", "width") >= 760.0
            && edge("#vframe", "top") >= edge(".vreader-playback", "bottom")
            && edge("#vreader-panel", "width") >= 1000.0
            && edge("#vreader-panel", "right") <= 1440.0,
        "{widths}"
    );
    assert!(
        edge(".vreader-playback", "right") < edge(".vreader-side", "left")
            && edge(".vreader-playback", "bottom") <= 900.0,
        "{widths}"
    );
    capture(
        &page,
        "viewer-library-width-library-1440-reader-settings.png",
    )
    .await?;

    let devices = page.get_by_role(Role::new("button").exact_name("Device permissions"));
    devices.press("Enter").await?;
    let device_page = page.locator("#viewer-devices");
    let device_back = page.locator("#viewer-devices-back");
    expect(&device_page).to_be_visible().await?;
    expect(&device_back).to_be_focused().await?;
    let tag = device_page
        .evaluate("node => node.tagName", Value::Null)
        .await?;
    assert_ne!(
        tag.as_str(),
        Some("DIALOG"),
        "Device permissions is a workspace page, not a dialog"
    );
    let listen = page.locator("#viewer-devices-listen");
    expect(&listen).to_be_visible().await?;
    listen.click().await?;
    expect(&device_page).to_be_hidden().await?;
    expect(&page.locator("#vreader-panel"))
        .to_be_visible()
        .await?;
    expect(&page.locator("#vreader-minimize"))
        .to_be_focused()
        .await?;
    devices.press("Enter").await?;
    expect(&device_page).to_be_visible().await?;
    page.keyboard().press("Escape").await?;
    expect(&devices).to_be_focused().await?;
    page.keyboard().press("Escape").await?;
    expect(&settings).to_be_focused().await?;
    same_frame(&page).await?;

    // The Studio reading controls retain their two-column layout through tablet
    // widths even though the content area is narrower than the viewport.
    appearance(
        &t,
        &identity,
        json!({"libraryTheme":"light","studioTheme":"light"}),
    )
    .await?;
    page.set_viewport(912, 900, 1.0).await?;
    page.goto(&format!("/{id}")).await?;
    page.locator("#vmore-toggle").click().await?;
    page.locator("[data-reader-menu=full]").click().await?;
    expect(&page.locator("#vreader-panel"))
        .to_be_visible()
        .await?;
    let studio_widths = page
        .evaluate(
            r#"(() => {
        const rect = selector => document.querySelector(selector).getBoundingClientRect();
        const playback = rect('.vreader-playback');
        const side = rect('.vreader-side');
        const preview = rect('.vdesk');
        return {playbackRight:playback.right, sideLeft:side.left, sideTop:side.top,
            playbackTop:playback.top, playbackBottom:playback.bottom, previewTop:preview.top,
            overflow:document.documentElement.scrollWidth-innerWidth};
    })()"#,
        )
        .await?;
    assert!(
        studio_widths["sideLeft"].as_f64().unwrap()
            > studio_widths["playbackRight"].as_f64().unwrap(),
        "{studio_widths}"
    );
    assert!(
        (studio_widths["sideTop"].as_f64().unwrap()
            - studio_widths["playbackTop"].as_f64().unwrap())
        .abs()
            < 12.0,
        "{studio_widths}"
    );
    assert!(
        studio_widths["playbackBottom"].as_f64().unwrap()
            <= studio_widths["previewTop"].as_f64().unwrap(),
        "the player comes before the preview: {studio_widths}"
    );
    assert_eq!(studio_widths["overflow"], json!(0), "{studio_widths}");
    Ok(())
}

async fn roles_and_delivery(t: Ctx) -> Result<(), Error> {
    let member = enroll(&t, "review-member@example.test").await?;
    appearance(
        &t,
        &member,
        json!({"libraryTheme": "light", "studioTheme": "light"}),
    )
    .await?;
    let key = t.publisher_key().await?;
    let row = t
        .publish(&key, "Energy report", DECK, Some("Reports"))
        .await?;
    let id = row["id"].as_str().expect("published id").to_owned();

    // An organization viewer reviews and files, but cannot hide, move or delete.
    let page = t.page_as(member.clone()).await?;
    page.set_viewport(1440, 920, 1.0).await?;
    page.goto(&format!("/{id}")).await?;
    page.locator("#vmore-toggle").click().await?;
    let menu = page.locator("#vmore-menu");
    expect(&menu.get_by_role(Role::new("menuitem").exact_name("Organize")))
        .to_be_visible()
        .await?;
    for hidden in ["Hide", "Move to org", "Delete artifact"] {
        expect(&menu.get_by_role(Role::new("menuitem").exact_name(hidden)))
            .to_have_count(0)
            .await?;
    }
    menu.get_by_role(Role::new("menuitem").exact_name("Organize"))
        .click()
        .await?;
    let dialog = page.locator("#vreview-dialog");
    expect(&dialog).to_be_visible().await?;
    expect(&page.locator("#vreview-dialog .vreview-dialog-note"))
        .to_be_visible()
        .await?;
    capture(&page, "artifact-review-library-light-1440-folders.png").await?;
    page.get_by_role(Role::new("button").exact_name("New folder"))
        .click()
        .await?;
    expect(&dialog.get_by_label("Folder name"))
        .to_be_visible()
        .await?;
    page.get_by_role(Role::new("button").exact_name("Cancel"))
        .click()
        .await?;
    expect(&page.get_by_role(Role::new("button").exact_name("New folder")))
        .to_be_visible()
        .await?;
    page.get_by_role(Role::new("button").exact_name("Done"))
        .click()
        .await?;
    expect(&dialog).to_be_hidden().await?;
    expect(&page.locator("#vmore-toggle"))
        .to_be_focused()
        .await?;

    // The administrator sees management actions in the same viewer.
    let admin = t.page().await?;
    admin.set_viewport(1440, 920, 1.0).await?;
    admin.goto(&format!("/{id}")).await?;
    admin
        .get_by_role(Role::new("button").exact_name("Open navigation"))
        .press("Enter")
        .await?;
    expect(&admin.locator("#workspace-nav [data-ui=nav-administration]"))
        .to_have_attribute("href", "/settings")
        .await?;
    expect(&admin.locator("#workspace-nav .workspace-identity small"))
        .to_have_text("Admin")
        .await?;
    admin.keyboard().press("Escape").await?;
    admin.locator("#vmore-toggle").click().await?;
    let menu = admin.locator("#vmore-menu");
    for visible in ["Hide", "Move to org", "Delete artifact"] {
        expect(&menu.get_by_role(Role::new("menuitem").exact_name(visible)))
            .to_be_visible()
            .await?;
    }
    // Backdrop dismissal is Cancel, including for destructive actions.
    for (name, dialog) in [
        ("Delete artifact", "#delete-dialog"),
        ("Organize", "#vreview-dialog"),
        ("Move to org", "#vreview-dialog"),
        ("Hide", "#vreview-dialog"),
    ] {
        menu.get_by_role(Role::new("menuitem").exact_name(name))
            .click()
            .await?;
        expect(&admin.locator(dialog)).to_be_visible().await?;
        admin.mouse().click(4.0, 4.0).await?;
        expect(&admin.locator(dialog)).to_be_hidden().await?;
        expect(&admin.locator("#vmore-toggle"))
            .to_be_focused()
            .await?;
        admin.locator("#vmore-toggle").click().await?;
    }
    menu.get_by_role(Role::new("menuitem").exact_name("Hide"))
        .click()
        .await?;
    let hide_dialog = admin.locator("#vreview-dialog");
    expect(&hide_dialog).to_be_visible().await?;
    expect(&hide_dialog.get_by_text(regex("Existing public links keep working", "i")))
        .to_be_visible()
        .await?;
    hide_dialog
        .get_by_role(Role::new("button").exact_name("Cancel"))
        .click()
        .await?;
    expect(&hide_dialog).to_be_hidden().await?;
    admin.locator("#vmore-toggle").click().await?;
    let menu = admin.locator("#vmore-menu");
    expect(&menu.get_by_role(Role::new("menuitem").exact_name("Hide")))
        .to_be_visible()
        .await?;
    menu.get_by_role(Role::new("menuitem").exact_name("Move to org"))
        .click()
        .await?;
    expect(&hide_dialog.get_by_text(regex("revokes active public links", "i")))
        .to_be_visible()
        .await?;
    admin.keyboard().press("Escape").await?;
    expect(&hide_dialog).to_be_hidden().await?;
    expect(&admin.locator("#vmore-toggle"))
        .to_be_focused()
        .await?;
    admin.locator("#vmore-toggle").click().await?;
    admin
        .locator("#vmore-menu")
        .get_by_role(Role::new("menuitem").exact_name("Hide"))
        .click()
        .await?;
    hide_dialog
        .get_by_role(Role::new("button").exact_name("Hide artifact"))
        .click()
        .await?;
    let hidden_card = admin.locator(&format!("#artifact-grid .card[data-id=\"{id}\"]"));
    expect(&hidden_card).to_be_visible().await?;
    assert!(admin.url().contains("view=hidden"), "{}", admin.url());
    admin.goto(&format!("/{id}")).await?;
    admin.locator("#vmore-toggle").click().await?;
    let menu = admin.locator("#vmore-menu");
    menu.get_by_role(Role::new("menuitem").exact_name("Unhide"))
        .click()
        .await?;
    expect(&menu.get_by_role(Role::new("menuitem").exact_name("Hide")))
        .to_be_visible()
        .await?;

    // Only the signed-in viewer representation carries the view helper.
    let viewer = t
        .request_as(&member)
        .get(&format!("/raw/{id}?anchor=1&reader=1"))
        .await?;
    assert!(viewer.text().contains("view:escape"));
    let raw = t.request_as(&member).get(&format!("/raw/{id}")).await?;
    assert_eq!(raw.status, 200);
    assert!(!raw.text().contains("view:escape"));
    assert!(raw.text().contains("artifact-deck:hello"));
    let share = t
        .api(
            "POST",
            &format!("/{id}/share"),
            Some(json!({"expires": "24h"})),
        )
        .await?;
    assert_eq!(share.status, 200, "{}", share.text());
    let body = share.json();
    let token = body["token"]
        .as_str()
        .or_else(|| body["share"]["token"].as_str())
        .expect("share token")
        .to_owned();
    let public = t.request().get(&format!("/s/{token}")).await?;
    assert_eq!(public.status, 200);
    assert!(!public.text().contains("view:escape"));

    // A standalone deck keeps its own controls.
    let standalone = t.page_as(member).await?;
    standalone.goto(&format!("/raw/{id}")).await?;
    standalone.locator("#author-next").click().await?;
    expect(&standalone.locator("#author-position"))
        .to_have_text("2 / 5")
        .await?;
    standalone.keyboard().press("ArrowRight").await?;
    expect(&standalone.locator("#author-position"))
        .to_have_text("3 / 5")
        .await?;
    Ok(())
}

async fn recent_pages(t: Ctx) -> Result<(), Error> {
    let org = format!("{}-recent", t.org);
    let created = t
        .api("POST", "/settings/orgs", Some(json!({"name": org})))
        .await?;
    assert!(created.ok(), "{}", created.text());
    let key = t.publisher_key_for_org(&org).await?;
    let mut ids = Vec::new();
    for index in 0..14 {
        let row = t
            .publish(&key, &format!("Recent {index:02}"), "<p>Recent</p>", None)
            .await?;
        ids.push(row["id"].as_str().expect("artifact id").to_owned());
    }
    let page = t.page().await?;
    let studio = t
        .api(
            "PATCH",
            "/api/me/appearance",
            Some(json!({"studioDiscoveryDismissed":true})),
        )
        .await?;
    assert_eq!(studio.status, 200);
    page.goto(&format!("/{}", ids[13])).await?;
    let items = page.locator("#vrecent-list a");
    let range = page.locator("#vrecent-pager [role=status]");
    let newer = page.get_by_label("Newer artifacts");
    let older = page.get_by_label("Older artifacts");
    expect(&range).to_have_text("1–6 of 14").await?;
    expect(&items).to_have_count(6).await?;
    expect(&newer).to_be_disabled().await?;
    // Artifacts published in the same second are ordered by ID, so read the newest from the list.
    let newest = items
        .first()
        .get_attribute("href")
        .await?
        .expect("newest artifact link");
    older.click().await?;
    expect(&range).to_have_text("7–12 of 14").await?;
    // Opening an artifact from this page keeps the page.
    items.first().click().await?;
    expect(&range).to_have_text("7–12 of 14").await?;
    expect(&page.locator("#vrecent-list a[aria-current=page]"))
        .to_have_count(1)
        .await?;
    older.click().await?;
    expect(&range).to_have_text("13–14 of 14").await?;
    expect(&items).to_have_count(2).await?;
    // The last page disables this arrow, and focus moves to the other one.
    expect(&older).to_be_disabled().await?;
    expect(&newer).to_be_focused().await?;
    for width in [1440, 912] {
        page.set_viewport(width, 844, 1.0).await?;
        let fits = page
            .evaluate("document.documentElement.scrollWidth <= innerWidth && [...document.querySelectorAll('.vrecent-head h2, .vrecent-head > a, #vrecent-pager span')].every(e => e.getBoundingClientRect().height < 24) && [...document.querySelectorAll('#vrecent-pager button')].every(b => b.getBoundingClientRect().height >= 30)")
            .await?;
        assert_eq!(fits, json!(true), "{width}");
    }
    // Any other artifact starts from the newest.
    page.goto(&newest).await?;
    expect(&range).to_have_text("1–6 of 14").await?;
    Ok(())
}

async fn compare_bundle_pages(t: Ctx) -> Result<(), Error> {
    let key = t.publisher_key().await?;
    let files = json!({
        "index.html": "<!doctype html><a href=\"two.html\">Two</a>",
        "two.html": "<!doctype html><p>Second page</p>"
    });
    let reply = t
        .mcp_call(
            &key,
            "publish_bundle",
            json!({"title":"Compared bundle","files":files,"entry":"index.html"}),
        )
        .await?
        .json();
    let text = reply["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or("{}")
        .to_owned();
    let row: Value = serde_json::from_str(&text).unwrap_or_else(|_| panic!("{reply}"));
    let id = row["id"].as_str().expect("bundle id");
    let updated = t
        .mcp_call(
            &key,
            "update_artifact",
            json!({"id":id,"files":{"index.html":"<!doctype html><p>Second version</p>"},"entry":"index.html"}),
        )
        .await?;
    assert!(updated.ok(), "{}", updated.text());
    for path in ["", "two.html"] {
        let base = format!("/raw/{id}/rev/1/{path}");
        let plain = t.request().get(&base).await?;
        assert!(!plain.text().contains("view:escape"), "{base}");
        let compared = t.request().get(&format!("{base}?compare=1")).await?;
        assert!(compared.text().contains("view:escape"), "{base}");
    }
    Ok(())
}
