//! Signed-in viewer journeys for the compact reader and its Device permissions page.

use std::path::Path;

use browser_tests::{
    Error, Page, Response, Role,
    e2e::{Case, Ctx, Identity, encode_component},
    e2e_case, expect,
    http::Body,
};
use serde_json::{Value, json};

const SPEC: &str = "artifact-reader-devices";
const DOCUMENT: &str = r#"<!doctype html><main><h1>Field observations</h1>
<section><h2>North ridge</h2><p id="ridge">The sun rose above the ridge at six.</p></section>
<section><h2>South overlook</h2><p>Clouds prevented further observations.</p></section>
</main>"#;

pub fn cases() -> Vec<Case> {
    vec![
        e2e_case!(
            SPEC,
            "shares scoped navigation and creates a folder without leaving Devices",
            viewer_navigation
        ),
        e2e_case!(
            SPEC,
            "keeps compact reader and review controls reachable",
            responsive
        ),
        e2e_case!(
            SPEC,
            "keeps workspace arrows local and returns from the inbox to the visible player",
            panel_return
        ),
        e2e_case!(
            SPEC,
            "reports independent device states for an admin and a viewer",
            device_states
        ),
    ]
}

async fn viewer(t: &Ctx, email: &str) -> Result<Identity, Error> {
    let response = t
        .api(
            "POST",
            &format!("/settings/orgs/{}/emails", encode_component(&t.org)),
            Some(json!({"email":email})),
        )
        .await?;
    assert_eq!(response.status, 200, "{}", response.text());
    Ok(Identity::email(email))
}

async fn publish(t: &Ctx) -> Result<String, Error> {
    let key = t.publisher_key().await?;
    let row = t
        .publish(&key, "Field observations", DOCUMENT, None)
        .await?;
    Ok(row["id"].as_str().expect("published artifact id").into())
}

async fn appearance(t: &Ctx, identity: &Identity, layout: &str, theme: &str) -> Result<(), Error> {
    let response = t
        .request_as(identity)
        .send(
            "PATCH",
            "/api/me/appearance",
            Some(Body::Json(json!({
                "workspaceLayout":layout, "libraryTheme":theme, "studioTheme":theme,
                "studioDiscoveryDismissed":true
            }))),
            &[
                ("X-Artifact-Mutation", "1"),
                ("Sec-Fetch-Site", "same-origin"),
            ],
        )
        .await?;
    assert_eq!(response.status, 200, "{}", response.text());
    Ok(())
}

async fn capture(page: &Page, name: &str) -> Result<(), Error> {
    page.evaluate("document.fonts.ready.then(() => true)")
        .await?;
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("ui-evidence");
    let png = page.screenshot().await?;
    std::fs::create_dir_all(&dir)
        .and_then(|()| std::fs::write(dir.join(name), png))
        .map_err(|error| Error::Protocol(format!("{}: {error}", dir.display())))
}

async fn check_controls(
    page: &Page,
    expanded: bool,
    width: u32,
    context: &str,
) -> Result<(), Error> {
    let failures = page.call(
        r#"({expanded, width}) => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(() => {
          const selectors = ['.vreact.fav', '#vcomment-toggle', '#vfeedback-open', '#vpush-toggle',
            '#vshare-toggle', '#vmore-toggle', '#vpresent', expanded ? '#vcollapse' : '#vexpand',
            '#vreader-mini-play', '#vreader-mini-forward', '#vreader-expand', '#vreader-mini-close'];
          if (width > 1100) selectors.push('#vreader-toggle');
          const failures = [];
          for (const selector of selectors) {
            const element = document.querySelector(selector);
            const box = element.getBoundingClientRect();
            const hit = document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2);
            if (box.width === 0 || box.x < 0 || box.right > innerWidth + .5 ||
                (width <= 760 && box.height < 44) ||
                !element.contains(hit)) failures.push([selector, box.toJSON(), hit?.id]);
          }
          if (document.documentElement.scrollWidth > innerWidth) failures.push('page overflow');
          resolve(failures);
        })))"#,
        &[json!({"expanded":expanded, "width":width})],
    ).await?;
    assert_eq!(
        failures,
        json!([]),
        "{context} {width} expanded={expanded}: {failures}"
    );
    Ok(())
}

async fn enable_test_voice(page: &Page, id: &str) -> Result<(), Error> {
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

async fn responsive(t: Ctx) -> Result<(), Error> {
    let identity = viewer(&t, "reader-layout@example.test").await?;
    let id = publish(&t).await?;
    let page = t.page_as(identity.clone()).await?;
    // Only the operator integrations are stubbed. The signed-in shell, frame, reader bridge,
    // notification broker and layout persistence run through the application.
    enable_test_voice(&page, &id).await?;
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
    for (layout, theme) in [
        ("library", "light"),
        ("library", "dark"),
        ("studio", "light"),
        ("studio", "dark"),
    ] {
        appearance(&t, &identity, layout, theme).await?;
        for width in [320, 390, 768, 1024, 1440] {
            page.set_viewport(width, 844, 1.0).await?;
            page.goto(&format!("/{id}")).await?;
            expect(&page.locator("html"))
                .to_have_attribute("data-theme", theme)
                .await?;
            expect(&page.locator("#vpush-toggle"))
                .to_be_visible()
                .await?;
            if width > 1100 {
                page.locator("#vreader-toggle").click().await?;
            } else {
                page.locator("#vmore-toggle").click().await?;
                page.locator("[data-reader-menu=compact]").click().await?;
            }
            expect(&page.locator("#vreader-mini-play"))
                .to_be_enabled()
                .await?;
            check_controls(&page, false, width, layout).await?;
            if [320, 1440].contains(&width) {
                capture(
                    &page,
                    &format!("artifact-reader-devices-{layout}-{theme}-{width}-player.png"),
                )
                .await?;
            }
            page.locator("#vreader-sections summary")
                .press("Enter")
                .await?;
            expect(&page.locator("#vreader-outline"))
                .to_be_enabled()
                .await?;
            assert!(
                page.locator("#vreader-outline").evaluate(
                    "select => [...select.options].some(option => option.textContent.includes('South overlook'))",
                    Value::Null,
                ).await? == json!(true)
            );
            expect(&page.locator("#vreader-mini-chapters button").first())
                .to_be_visible()
                .await?;
            page.locator("#vreader-sections summary")
                .press("Enter")
                .await?;
            page.locator("#vexpand").click().await?;
            expect(&page.locator("html"))
                .to_have_attribute("data-viewer-view", "expanded")
                .await?;
            check_controls(&page, true, width, layout).await?;
            if width == 390 {
                capture(
                    &page,
                    &format!("artifact-reader-devices-{layout}-{theme}-{width}-expanded.png"),
                )
                .await?;
            }
            page.locator("#vreader-expand").press("Enter").await?;
            expect(&page.locator("#vreader-minimize"))
                .to_be_focused()
                .await?;
            assert_eq!(
                page.evaluate("document.activeElement.matches(':focus-visible')")
                    .await?,
                json!(true)
            );
            expect(&page.locator("#vreader-panel"))
                .to_be_visible()
                .await?;
            if layout == "studio" {
                let label_clear = page.evaluate(r#"(() => {
                    const canvas = document.querySelector('#vcanvas');
                    const label = getComputedStyle(canvas, '::before');
                    const frame = document.querySelector('#vframe').getBoundingClientRect();
                    const bottom = parseFloat(label.top) + parseFloat(label.height)
                        + (label.boxSizing === "border-box" ? 0 : ['paddingTop', 'paddingBottom', 'borderTopWidth', 'borderBottomWidth']
                            .reduce((sum, key) => sum + parseFloat(label[key]), 0));
                    return label.content.includes("YOUR READING DESK")
                        && frame.top >= canvas.getBoundingClientRect().top + bottom;
                })()"#).await?;
                assert_eq!(label_clear, json!(true), "reading desk label at {width}px");
                let player_first = page.evaluate(r#"(() => {
                    const play = document.querySelector('#vreader-play').getBoundingClientRect();
                    return play.top >= 0 && play.bottom <= innerHeight
                        && play.bottom < document.querySelector('#vcanvas').getBoundingClientRect().top;
                })()"#).await?;
                assert_eq!(
                    player_first,
                    json!(true),
                    "Play is in view above the preview at {width}px"
                );
                // The player can load after the artifact, so it cannot rely on the frame's load event.
                expect(&page.locator("#vreader-status"))
                    .to_have_text("Ready")
                    .await?;
                expect(&page.locator("#vreader-continue-title"))
                    .to_have_text("Listen to this artifact")
                    .await?;
                expect(&page.locator("#vreader-continue"))
                    .to_have_text("Start listening")
                    .await?;
                expect(&page.locator("#vreader-lead"))
                    .to_have_text("Start from the beginning")
                    .await?;
            }
            if page.locator("#vreader-browse-voices").is_visible().await? {
                page.locator("#vreader-browse-voices").click().await?;
                expect(&page.locator("#vreader-voice-dialog"))
                    .to_be_visible()
                    .await?;
                expect(&page.locator("#vreader-voice-list button[aria-pressed=true]"))
                    .to_contain_text("Fixture Voice")
                    .await?;
                page.locator("#vreader-voice-dialog")
                    .press("Escape")
                    .await?;
                expect(&page.locator("#vreader-browse-voices"))
                    .to_be_focused()
                    .await?;
            }
            let speed_lines = page
                .evaluate(
                    r#"(() => {
                        const label = document.querySelector('#vreader-rate').labels[0];
                        const range = document.createRange();
                        range.selectNodeContents(label.firstChild);
                        return range.getClientRects().length;
                    })()"#,
                )
                .await?;
            assert_eq!(
                speed_lines,
                json!(1),
                "Speed label at {layout} {theme} {width}"
            );
            if [390, 1440].contains(&width) {
                capture(
                    &page,
                    &format!("artifact-reader-devices-{layout}-{theme}-{width}-settings.png"),
                )
                .await?;
            }
            page.locator("#vreader-minimize").press("Escape").await?;
            expect(&page.locator("#vreader-expand"))
                .to_be_focused()
                .await?;
            expect(&page.locator("html"))
                .to_have_attribute("data-viewer-view", "review")
                .await?;
            page.locator("#vexpand").click().await?;
            expect(&page.locator("#vcollapse")).to_be_visible().await?;
            page.locator("#vmore-toggle").press("Enter").await?;
            page.locator("[data-reader-menu=full]")
                .press("Enter")
                .await?;
            expect(&page.locator("#vreader-minimize"))
                .to_be_focused()
                .await?;
            expect(&page.locator(".vbar")).to_be_hidden().await?;
            let shortcut = if layout == "library" {
                ".vreader-intro-actions"
            } else {
                ".vreader-side"
            };
            expect(&page.locator(&format!("{shortcut} .vreader-permissions")))
                .to_be_visible()
                .await?;
            if layout == "library" {
                expect(&page.locator(".vreader-intro-actions #vreader-resume"))
                    .to_be_visible()
                    .await?;
            }
            // Keyboard activation alone misses a toolbar obscuring this hit target.
            page.locator("#vreader-minimize").click().await?;
            expect(&page.locator("#vreader-mini"))
                .to_be_visible()
                .await?;
            assert!(!page.url().contains("view=expanded"));
            expect(&page.locator("#vmore-toggle"))
                .to_be_focused()
                .await?;
        }
    }
    Ok(())
}

async fn panel_return(t: Ctx) -> Result<(), Error> {
    let identity = viewer(&t, "reader-return@example.test").await?;
    appearance(&t, &identity, "studio", "dark").await?;
    let id = publish(&t).await?;
    let page = t.page_as(identity).await?;
    page.set_viewport(390, 844, 1.0).await?;
    page.route_glob(&format!("**/{id}/speech/voices"), |route| async move {
        route
            .fulfill(Response::json(
                200,
                &json!({
                    "enabled":true,
                    "voices":[
                        {"id":"one","name":"George","tags":{"accent":"English","gender":"male"}},
                        {"id":"two","name":"Alba","tags":{"accent":"French","gender":"female"}}
                    ]
                }),
            ))
            .await
    })
    .await?;
    for (panel, close, expected) in [
        ("devices", "#viewer-devices-back", "listen"),
        ("reader", "#vreader-minimize", "listen"),
        ("listen", "#vreader-mini-close", ""),
    ] {
        page.goto(&format!("/{id}?panel={panel}")).await?;
        let button = page.locator(close);
        expect(&button).to_be_visible().await?;
        if panel != "listen" {
            assert_local_arrows(&page, close).await?;
        }
        if panel == "reader" {
            let browse = page.locator("#vreader-browse-voices");
            browse.click().await?;
            let search = page.locator("#vreader-voice-search");
            search.fill("absent").await?;
            let rows = page.locator("#vreader-voice-list button");
            expect(&rows).to_have_count(0).await?;
            expect(&page.locator("#vreader-voice"))
                .to_have_value("one")
                .await?;
            search.fill("french").await?;
            expect(&rows).to_have_count(1).await?;
            rows.click().await?;
            expect(&browse).to_be_focused().await?;
            expect(&page.locator("#vreader-voice"))
                .to_have_value("two")
                .await?;
            page.locator("#vreader-voice-save").click().await?;
            browse.click().await?;
            expect(&rows).to_have_count(2).await?;
            page.locator("#vreader-voice-saved").check().await?;
            expect(&rows).to_have_count(1).await?;
            expect(&rows).to_contain_text("Alba").await?;
            page.keyboard().press("Escape").await?;
        }
        button.click().await?;
        let mini = page.locator("#vreader-mini");
        if expected == "listen" {
            expect(&mini).to_be_visible().await?;
        } else {
            expect(&mini).to_be_hidden().await?;
        }
        assert_eq!(
            page.evaluate("new URL(location.href).searchParams.get('panel') || ''")
                .await?,
            json!(expected),
            "address after closing {panel}"
        );
        page.reload().await?;
        expect(&page.locator("#vdesk")).to_be_visible().await?;
        if expected == "listen" {
            expect(&mini).to_be_visible().await?;
        } else {
            expect(&mini).to_be_hidden().await?;
        }
        page.locator(".viewer-inbox").click().await?;
        page.locator("#feedback-inbox .inbox-back").click().await?;
        expect(&page.locator("#vdesk")).to_be_visible().await?;
        let query = page
            .evaluate("new URL(location.href).searchParams.get('panel') || ''")
            .await?;
        assert_eq!(query, json!(expected), "inbox return after {panel}");
        if expected == "listen" {
            expect(&mini).to_be_visible().await?;
        }
    }
    page.goto(&format!("/{id}?panel=reader")).await?;
    page.locator("#vreader-devices").click().await?;
    page.locator("#viewer-devices-back")
        .press("Shift+Tab")
        .await?;
    page.keyboard().press("Escape").await?;
    expect(&page.locator("#viewer-devices"))
        .to_be_visible()
        .await?;
    expect(&page.locator("#vreader-panel"))
        .to_be_hidden()
        .await?;
    page.locator("#viewer-devices-listen").click().await?;
    expect(&page.locator("#vreader-panel"))
        .to_be_visible()
        .await?;
    expect(&page.locator("#vreader-mini"))
        .to_be_hidden()
        .await?;
    assert_eq!(
        page.evaluate("new URL(location.href).searchParams.get('panel') || ''")
            .await?,
        json!("reader")
    );

    page.goto(&format!("/{id}?panel=reader")).await?;
    page.locator("#vreader-devices").click().await?;
    page.reload().await?;
    expect(&page.locator("#viewer-devices-back"))
        .to_be_visible()
        .await?;
    page.locator("#viewer-devices-listen").click().await?;
    page.reload().await?;
    expect(&page.locator("#vreader-minimize"))
        .to_be_visible()
        .await?;
    page.keyboard().press("Escape").await?;
    page.locator("#vmore-toggle").click().await?;
    page.locator("[data-action-settings]").click().await?;
    assert_local_arrows(&page, "[data-personal-back]").await
}

async fn assert_local_arrows(page: &Page, selector: &str) -> Result<(), Error> {
    // Supply a next link even in a single-artifact workspace. Catch the old handler
    // without leaving the fixture when the regression fires.
    let consumed = page.locator(selector).evaluate(r#"node => {
        const nav = document.querySelector('.vwork-nav') || document.body.appendChild(document.createElement('div'));
        nav.classList.add('vwork-nav');
        const next = document.createElement('a');
        next.rel = 'next';
        next.href = '#unwanted';
        nav.prepend(next);
        const key = new KeyboardEvent('keydown', {key:'ArrowRight', bubbles:true, cancelable:true});
        node.dispatchEvent(key);
        next.remove();
        return key.defaultPrevented;
    }"#, Value::Null).await?;
    assert_eq!(
        consumed,
        json!(false),
        "viewer handled ArrowRight on {selector}"
    );
    Ok(())
}

async fn viewer_navigation(t: Ctx) -> Result<(), Error> {
    let id = publish(&t).await?;
    for (identity, layout, width) in [
        (Identity::Admin, "studio", 390),
        (
            viewer(&t, "navigation-member@example.test").await?,
            "library",
            1440,
        ),
    ] {
        appearance(&t, &identity, layout, "light").await?;
        let page = t.page_as(identity).await?;
        page.set_viewport(width, 844, 1.0).await?;
        page.goto(&format!("/{id}?view=expanded&panel=devices"))
            .await?;
        expect(&page.locator("#viewer-devices-back"))
            .to_be_visible()
            .await?;
        expect(&page.locator("html"))
            .to_have_attribute("data-viewer-view", "review")
            .await?;
        let filter = page.locator("#org-filter");
        if layout == "studio" {
            page.locator("#workspace-nav-toggle").click().await?;
            expect(&filter).to_be_enabled().await?;
            expect(&filter).to_have_value(&t.org).await?;
            page.locator("#workspace-drawer [data-filter-view=all]")
                .click()
                .await?;
            expect(&page.locator("#page-title")).to_be_visible().await?;
            expect(&filter).to_have_value(&t.org).await?;
            page.locator("#q").fill("Field observations").await?;
            let card = page.locator(&format!(".card[data-id='{id}']"));
            card.locator("[data-action=more]").click().await?;
            card.locator("[data-viewer-panel=devices]").click().await?;
            expect(&page.locator("#viewer-devices-back"))
                .to_be_visible()
                .await?;
            page.locator("#workspace-nav-toggle").click().await?;
            expect(&filter).to_have_value(&t.org).await?;
            assert_eq!(
                page.evaluate("new URL(document.querySelector('[data-filter-view=favorites]').href).searchParams.get('org')").await?,
                json!(t.org)
            );
        } else {
            expect(&filter).to_have_count(0).await?;
            expect(&page.locator("[data-filter-view=hidden]"))
                .to_have_count(0)
                .await?;
        }
        let total = page.locator("[data-library-total=all]");
        expect(&total).to_be_visible().await?;
        let create = page.locator("#collection-rail-create");
        expect(&create).to_be_visible().await?;
        let name = format!("Reader folder {layout}");
        create.click().await?;
        expect(&page.locator("#viewer-new-folder"))
            .to_be_visible()
            .await?;
        page.mouse().click(3.0, 3.0).await?;
        expect(&page.locator("#viewer-new-folder"))
            .to_be_hidden()
            .await?;
        expect(&create).to_be_focused().await?;
        create.click().await?;
        page.locator("#viewer-new-folder [name=name]")
            .fill(&name)
            .await?;
        expect(&page.locator("#viewer-new-folder [data-folder-live-preview]"))
            .to_contain_text(&name)
            .await?;
        page.locator("#viewer-new-folder [type=submit]")
            .click()
            .await?;
        expect(&page.locator("#viewer-new-folder"))
            .to_be_hidden()
            .await?;
        expect(&page.locator("#collection-rail-rows"))
            .to_contain_text(&name)
            .await?;
        assert_eq!(
            page.evaluate(&format!("Array.from(document.querySelectorAll('[data-rail-folder]')).find(a => a.querySelector('span').textContent === '{name}').querySelector('small').textContent")).await?,
            json!("0")
        );
        if layout == "studio" {
            page.keyboard().press("Escape").await?;
        }
        expect(&page.locator("#viewer-devices-back"))
            .to_be_visible()
            .await?;
        assert!(page.url().contains(&id));
        if layout == "studio" {
            // Explicit All artifacts resets the previous query but keeps the chosen org.
            page.locator("#workspace-nav-toggle").click().await?;
            page.locator(".viewer-library [data-filter-view=all]")
                .click()
                .await?;
            expect(&page.locator("#q")).to_have_value("").await?;
            expect(&filter).to_have_value(&t.org).await?;
            // Enter on Devices, switch to Listen and return through Administration.
            enable_test_voice(&page, &id).await?;
            page.goto(&format!("/{id}?panel=devices")).await?;
            page.locator("#viewer-devices-listen").click().await?;
            expect(&page.locator("#vreader-minimize"))
                .to_be_visible()
                .await?;
            page.locator("#workspace-nav-toggle").click().await?;
            page.locator("[data-ui=nav-administration]").click().await?;
            page.locator("#settings-tab-notifications").click().await?;
            page.locator(".settings-back").click().await?;
            expect(&page.locator("#vreader-minimize"))
                .to_be_visible()
                .await?;
            expect(&page.locator("#viewer-devices"))
                .to_be_hidden()
                .await?;
        }
    }
    Ok(())
}

async fn device_states(t: Ctx) -> Result<(), Error> {
    let identity = viewer(&t, "reader-permissions@example.test").await?;
    let id = publish(&t).await?;
    for (identity, role, width) in [(identity, "viewer", 320), (Identity::Admin, "admin", 1440)] {
        let page = t.page_as(identity).await?;
        page.set_viewport(width, 844, 1.0).await?;
        page.goto(&format!("/{id}")).await?;
        expect(&page.locator("#vdelete-trigger"))
            .to_have_count(usize::from(role == "admin"))
            .await?;
        let more = page.locator("#vmore-toggle");
        more.press("Home").await?;
        let trigger = page.locator("#vmore-menu [aria-controls=viewer-devices]");
        trigger.focus().await?;
        expect(&trigger).to_be_focused().await?;
        trigger.press("Enter").await?;
        let devices = page.locator("#viewer-devices");
        expect(&devices).to_be_visible().await?;
        let thumbnail = devices
            .locator("#viewer-devices-art")
            .get_attribute("data-src")
            .await?
            .unwrap_or_default();
        assert!(
            thumbnail
                .split("?v=")
                .nth(1)
                .and_then(|value| value.strip_suffix("&view=gallery720"))
                .is_some_and(
                    |digest| digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit())
                )
        );
        let close = devices.locator("#viewer-devices-back");
        expect(&devices.locator(".viewer-devices-list > section"))
            .to_have_count(5)
            .await?;
        expect(&page.locator("dialog[open]"))
            .to_have_count(0)
            .await?;
        expect(&page.locator("#vdesk")).to_be_hidden().await?;
        expect(&close).to_be_focused().await?;
        for (field, label) in [
            ("geo", "Ask when requested"),
            ("push", "Unavailable"),
            ("native", "Android app unavailable"),
            ("csv", "No download requested"),
            ("cast", "Unavailable for this artifact"),
        ] {
            expect(&devices.locator(&format!("[data-device-status={field}]")))
                .to_have_text(label)
                .await?;
        }
        page.frame_locator("#vframe").locator("body").evaluate(
            r#"() => parent.postMessage(
                {type:'download:csv',filename:'device-status.csv',rows:[['Header'],['example']]}, '*')"#,
            Value::Null,
        )
        .await?;
        expect(&devices.locator("[data-device-status=csv]"))
            .to_have_text("Waiting for your download confirmation")
            .await?;
        let confirmation = page.get_by_role(Role::new("dialog").exact_name("Download CSV?"));
        expect(&confirmation).to_be_visible().await?;
        page.keyboard().press("Escape").await?;
        expect(&confirmation).to_have_count(0).await?;
        expect(&devices.locator("[data-device-status=csv]"))
            .to_have_text("No download requested")
            .await?;
        assert_eq!(devices.evaluate(
            "devices => devices.scrollWidth <= devices.clientWidth && document.documentElement.scrollWidth <= innerWidth",
            Value::Null,
        ).await?, json!(true));
        capture(
            &page,
            &format!("artifact-reader-devices-{role}-{width}-permissions.png"),
        )
        .await?;
        close.press("Escape").await?;
        expect(&devices).to_be_hidden().await?;
        expect(&more).to_be_focused().await?;
    }
    Ok(())
}
