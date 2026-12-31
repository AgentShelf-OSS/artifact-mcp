// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Neil Blackman
//! `sharing`, from `playwright/tests/05-shares.spec.mjs`.

use std::path::{Path, PathBuf};

use browser_tests::e2e::{Case, Ctx, Identity};
use browser_tests::{Error, Page, Response, Role, e2e_case, expect};
use serde_json::{Value, json};

use crate::press_control;

const SPEC: &str = "05-shares";

pub fn cases() -> Vec<Case> {
    vec![
        e2e_case!(
            SPEC,
            "create, list, use publicly, revoke, then 404",
            share_lifecycle
        ),
        e2e_case!(SPEC, "rejects an invalid expiry", invalid_expiry),
        e2e_case!(
            SPEC,
            "gallery creates, copies and confirms public link revocation",
            gallery_share_controls
        ),
        e2e_case!(
            SPEC,
            "viewer creates public links and confirms revocation with keyboard focus",
            viewer_share_controls
        ),
        e2e_case!(
            SPEC,
            "viewer share and history fit narrow widths in both themes",
            viewer_evidence
        ),
        e2e_case!(
            SPEC,
            "public shares preserve HTML and do not enable state for unsigned or signed-in visitors",
            public_share_html
        ),
    ]
}

async fn gallery_share_controls(t: Ctx) -> Result<(), Error> {
    let key = t.publisher_key().await?;
    let title = "Gallery link fixture";
    let artifact = t
        .publish(&key, title, "<h1>Gallery guide</h1>", None)
        .await?;
    let id = artifact["id"].as_str().expect("artifact ID");
    let page = t.page().await?;
    page.set_viewport(390, 844, 1.0).await?;
    page.goto("/").await?;
    page.evaluate(
        r#"Object.defineProperty(navigator, 'clipboard', {
      value: { writeText: async value => { window.copiedFixtureLink = value; } }
    })"#,
    )
    .await?;
    let trigger = page.locator(&format!(
        r#"#artifact-grid [data-id="{id}"] [data-action="share"]"#
    ));
    let panel = page.locator("#share-dialog");
    let list = panel.locator("[data-share-list]");
    let list_path = format!("/{id}/shares");
    let loaded = page.wait_for_request(move |request| {
        request.method == "GET" && request.url.ends_with(&list_path)
    });
    trigger.click().await?;
    loaded.await?;
    expect(&panel).to_be_visible().await?;
    expect(&panel.locator("select"))
        .to_have_value("24h")
        .await?;
    panel
        .get_by_role(Role::new("button").exact_name("Copy internal link"))
        .click()
        .await?;
    expect(&panel.locator("[data-share-status]"))
        .to_have_text("Link copied.")
        .await?;
    assert_eq!(
        page.evaluate("window.copiedFixtureLink").await?,
        format!("{}/{id}", t.base_url())
    );

    let create = panel.get_by_role(Role::new("button").exact_name("Create public link"));
    let create_path = format!("/{id}/share");
    let creating = page.wait_for_request(move |request| {
        request.method == "POST" && request.url.ends_with(&create_path)
    });
    create.click().await?;
    assert_eq!(creating.await?.header("x-artifact-mutation"), Some("1"));
    let grant = list.locator("[data-share-token]");
    expect(&grant).to_have_count(1).await?;
    expect(&grant.locator("strong time"))
        .to_have_attribute_present("datetime")
        .await?;
    let token = grant
        .get_attribute("data-share-token")
        .await?
        .expect("share token");
    let canonical_url = format!("{}/s/{token}", t.base_url());
    expect(&grant.locator("input"))
        .to_have_value(canonical_url.as_str())
        .await?;
    grant
        .get_by_role(Role::new("button").name("Copy"))
        .click()
        .await?;
    expect(&panel.locator("[data-share-status]"))
        .to_have_text("Link copied.")
        .await?;
    assert_eq!(
        page.evaluate("window.copiedFixtureLink").await?,
        canonical_url
    );

    page.route_glob(&format!("**/{id}/share"), |route| async move {
        route
            .fulfill(Response::json(
                503,
                &json!({"error": "Fixture share creation failed"}),
            ))
            .await
    })
    .await?;
    create.click().await?;
    expect(&panel.locator("[data-share-status]"))
        .to_have_text("Fixture share creation failed")
        .await?;
    expect(&grant).to_have_count(1).await?;
    let route = format!("/{id}/shares/{token}");
    let confirm = page.get_by_role(Role::new("dialog").exact_name("Revoke public link?"));
    let cancel = confirm.get_by_role(Role::new("button").exact_name("Cancel"));
    let revoke = grant.locator(".artifact-share-revoke");
    let deletion_count = || {
        page.requests()
            .iter()
            .filter(|request| request.method == "DELETE" && request.url.ends_with(&route))
            .count()
    };
    for escape in [false, true] {
        revoke.click().await?;
        expect(&confirm)
            .to_contain_text(canonical_url.as_str())
            .await?;
        expect(&confirm).to_contain_text("Expires").await?;
        expect(&cancel).to_be_focused().await?;
        if escape {
            page.keyboard().press("Escape").await?;
        } else {
            cancel.click().await?;
        }
        expect(&confirm).to_have_count(0).await?;
        expect(&panel).to_be_visible().await?;
        expect(&revoke).to_be_focused().await?;
        assert_eq!(deletion_count(), 0);
    }
    revoke.click().await?;
    let request_path = route.clone();
    let deleting = page.wait_for_request(move |request| {
        request.method == "DELETE" && request.url.ends_with(&request_path)
    });
    confirm
        .get_by_role(Role::new("button").exact_name("Revoke link"))
        .click()
        .await?;
    assert_eq!(deleting.await?.header("x-artifact-mutation"), Some("1"));
    expect(&grant).to_have_count(0).await?;
    assert_eq!(deletion_count(), 1);
    page.keyboard().press("Escape").await?;
    expect(&panel).to_be_hidden().await?;
    expect(&trigger).to_be_focused().await
}

async fn viewer_share_controls(t: Ctx) -> Result<(), Error> {
    let key = t.publisher_key().await?;
    let artifact = t
        .publish(
            &key,
            "A shared guide",
            "<!doctype html><h1>Guide</h1>",
            None,
        )
        .await?;
    let id = artifact["id"].as_str().expect("artifact ID");
    let page = t.page().await?;
    page.set_viewport(390, 844, 1.0).await?;
    page.goto(&format!("/{id}?panel=feedback")).await?;
    // On a phone the inspector is a bottom sheet: with Feedback open, More above it still leads
    // to Share. Wait for the sheet to finish opening so the click proves that.
    expect(&page.locator("#vinspector"))
        .to_have_attribute("aria-hidden", "false")
        .await?;
    page.evaluate(
        "Promise.all(document.querySelector('#vinspector').getAnimations().map(a => a.finished)).then(() => true)",
    )
    .await?;
    press_control(&page, "#vshare-toggle").await?;
    let inspector = page.locator("#inspector-share");
    expect(&inspector.locator("[data-share-internal]"))
        .to_have_value(&format!("{}/{id}", t.base_url()))
        .await?;
    capture(
        &page,
        &Path::new(env!("CARGO_TARGET_TMPDIR")).join("ui-evidence"),
        "shares-viewer-390-sheet.png",
    )
    .await?;
    let create = page.get_by_role(Role::new("button").exact_name("Create public link"));
    let list = inspector.locator("[data-share-list]");
    for (index, expiry) in ["1h", "never"].into_iter().enumerate() {
        inspector.locator("select").select_option(&[expiry]).await?;
        let route = format!("/{id}/share");
        let creation = page.wait_for_request(move |request| {
            request.method == "POST" && request.url.ends_with(&route)
        });
        create.click().await?;
        let creation = creation.await?;
        assert_eq!(creation.header("x-artifact-mutation"), Some("1"));
        expect(&list.locator("[data-share-token]"))
            .to_have_count(index + 1)
            .await?;
        expect(&create).to_be_enabled().await?;
    }

    let listed = t.request().get(&format!("/{id}/shares")).await?.json();
    let grants = listed["shares"].as_array().expect("share list");
    let timed = grants
        .iter()
        .find(|grant| grant["expires_at"].is_string())
        .expect("timed grant");
    let timed_token = timed["token"].as_str().expect("timed token");
    let timed_row = list.locator(&format!("[data-share-token=\"{timed_token}\"]"));
    let timed_url = format!("{}/s/{timed_token}", t.base_url());
    expect(&timed_row.locator("input"))
        .to_have_value(timed_url.as_str())
        .await?;
    expect(&timed_row.locator("p time"))
        .to_have_attribute_present("datetime")
        .await?;
    expect(&timed_row.locator("strong time"))
        .to_have_attribute("datetime", timed["expires_at"].as_str().expect("expiry"))
        .await?;
    let revoke = timed_row.locator(".artifact-share-revoke");
    let dialog = page.get_by_role(Role::new("dialog").exact_name("Revoke public link?"));
    let cancel = dialog.get_by_role(Role::new("button").exact_name("Cancel"));
    let delete_route = format!("/{id}/shares/{timed_token}");
    let delete_count = || {
        page.requests()
            .iter()
            .filter(|request| request.method == "DELETE" && request.url.ends_with(&delete_route))
            .count()
    };
    for escape in [false, true] {
        revoke.click().await?;
        expect(&dialog).to_contain_text(timed_url.as_str()).await?;
        expect(&dialog).to_contain_text("Expires").await?;
        expect(&cancel).to_be_focused().await?;
        if escape {
            page.keyboard().press("Escape").await?;
        } else {
            cancel.click().await?;
        }
        expect(&dialog).to_have_count(0).await?;
        expect(&inspector).to_be_visible().await?;
        expect(&revoke).to_be_focused().await?;
        assert_eq!(delete_count(), 0);
    }

    revoke.click().await?;
    let route = delete_route.clone();
    let deletion = page.wait_for_request(move |request| {
        request.method == "DELETE" && request.url.ends_with(&route)
    });
    dialog
        .get_by_role(Role::new("button").exact_name("Revoke link"))
        .click()
        .await?;
    assert_eq!(deletion.await?.header("x-artifact-mutation"), Some("1"));
    expect(&timed_row).to_have_count(0).await?;
    let survivor = list.locator("[data-share-token]");
    expect(&survivor).to_contain_text("No expiration").await?;
    expect(&survivor.locator(".artifact-share-revoke"))
        .to_be_focused()
        .await?;
    assert_eq!(delete_count(), 1);
    let anonymous = t.request_as(&Identity::Anonymous);
    assert_eq!(anonymous.get(&timed_url).await?.status, 404);
    Ok(())
}

async fn check_viewer_width(page: &Page) -> Result<(), Error> {
    let widths = page
        .evaluate(
            r#"Object.fromEntries([
                document.documentElement, document.querySelector('.vbar'),
                document.querySelector('#inspector-share')
            ].map(node => [node.tagName + node.id, [node.clientWidth, node.scrollWidth]]))"#,
        )
        .await?;
    for (node, pair) in widths.as_object().expect("layout widths") {
        let client = pair[0].as_u64().expect("client width");
        let scroll = pair[1].as_u64().expect("scroll width");
        assert!(scroll <= client + 1, "{node} {widths}");
    }
    Ok(())
}

async fn capture(page: &Page, directory: &Path, name: &str) -> Result<(), Error> {
    page.evaluate(
        r#"(async () => {
            await document.fonts.ready;
            await Promise.all(document.querySelector('#vinspector').getAnimations().map(a => a.finished));
            return true;
        })()"#,
    )
    .await?;
    let png = page.screenshot().await?;
    let path = directory.join(name);
    std::fs::create_dir_all(directory)
        .and_then(|()| std::fs::write(&path, png))
        .map_err(|error| Error::Protocol(format!("{}: {error}", path.display())))
}

const EVIDENCE_HTML: &str = r#"<!doctype html><html lang="en"><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Field operations guide</title><style>
:root{color-scheme:light dark}
body{font:16px/1.6 system-ui;margin:0;background:light-dark(#f8f5ee,#171a1b);color:light-dark(#242321,#f2eee5)}
main{max-width:48rem;margin:auto;padding:clamp(1.5rem,6vw,4rem)}
h1{font:600 clamp(1.8rem,5vw,3.5rem)/1.1 Georgia;margin:.35em 0}
section{padding:1rem 0;border-top:1px solid light-dark(#c6bba5,#666157)}
</style><main><p>Operations · Guide</p><h1>Field operations guide</h1>
<p>Check the site, prepare the handoff, and record what needs follow-up.</p>
<section><h2>Before the visit</h2><p>Confirm the route and assign a point of contact.</p></section>
<section><h2>After the visit</h2><p>Summarize what changed and confirm who owns the next action.</p></section>
</main></html>"#;

async fn viewer_evidence(t: Ctx) -> Result<(), Error> {
    let evidence = std::env::var_os("ARTIFACT_UI_EVIDENCE")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from);
    let key = t.publisher_key().await?;
    let title = "Field operations guide";
    let artifact = t.publish(&key, title, EVIDENCE_HTML, Some("Guide")).await?;
    let id = artifact["id"].as_str().expect("artifact ID");
    let updated = t
        .mcp_call(
            &key,
            "update_artifact",
            json!({"id": id, "html": EVIDENCE_HTML.replace("Confirm the route", "Review the route")}),
        )
        .await?;
    assert!(updated.ok(), "{}", updated.status);
    for expiry in ["24h", "never"] {
        let share = t
            .api(
                "POST",
                &format!("/{id}/share"),
                Some(json!({"expires": expiry})),
            )
            .await?;
        assert_eq!(share.status, 200);
    }
    let page = t.page().await?;
    page.goto(&format!("/{id}")).await?;
    for theme in ["light", "dark"] {
        page.evaluate(&format!(
            "localStorage.setItem('artifact-theme', '{theme}')"
        ))
        .await?;
        for (width, height) in [(320, 844), (1440, 920), (390, 844)] {
            if width != 320 && evidence.is_none() {
                continue;
            }
            page.set_viewport(width, height, 1.0).await?;
            page.goto(&format!("/{id}")).await?;
            expect(&page.locator("html"))
                .to_have_attribute("data-theme", theme)
                .await?;
            expect(&page.frame_locator("#vframe").locator("h1"))
                .to_have_text(title)
                .await?;
            press_control(&page, "#vmore-menu [data-inspector-open=history]").await?;
            expect(&page.locator(".vhist-item.current"))
                .to_contain_text("v2")
                .await?;
            if let Some(dir) = evidence.as_ref().filter(|_| width != 320) {
                capture(&page, dir, &format!("viewer-history-{width}-{theme}.png")).await?;
            }
            page.keyboard().press("Escape").await?;
            press_control(&page, "#vshare-toggle").await?;
            expect(&page.locator(".inspector-tabs"))
                .to_be_hidden()
                .await?;
            expect(&page.locator("#inspector-title"))
                .to_have_text(&format!("Share {title}"))
                .await?;
            expect(&page.locator("[data-share-token]"))
                .to_have_count(2)
                .await?;
            check_viewer_width(&page).await?;
            if let Some(dir) = evidence.as_ref().filter(|_| width != 320) {
                page.evaluate(
                    r#"(() => {
                        const base = 'https://example.invalid';
                        document.querySelector('[data-share-internal]').value = base + '/field-guide';
                        document.querySelectorAll('[data-share-token] a').forEach((link, index) => {
                            link.textContent = base + '/s/sample-' + (index + 1);
                        });
                    })()"#,
                )
                .await?;
                capture(&page, dir, &format!("viewer-share-{width}-{theme}.png")).await?;
            }
        }
    }
    Ok(())
}

async fn share_lifecycle(t: Ctx) -> Result<(), Error> {
    let key = t.publisher_key().await?;
    let artifact = t
        .publish(
            &key,
            &format!("PW Share {}", t.org),
            "<!doctype html><h1>s</h1>",
            None,
        )
        .await?;
    let id = artifact["id"].as_str().unwrap_or("").to_owned();

    let created = t
        .api(
            "POST",
            &format!("/{id}/share"),
            Some(json!({"expires": "never"})),
        )
        .await?;
    assert_eq!(created.status, 200, "{}", created.text());
    let share = created.json();
    let token = share["token"]
        .as_str()
        .or_else(|| share["share"]["token"].as_str())
        .unwrap_or("")
        .to_owned();
    assert!(!token.is_empty(), "{share}");

    let listed = t.request().get(&format!("/{id}/shares")).await?;
    assert_eq!(listed.status, 200);

    // The public page must work with NO identity at all.
    let anonymous = t.request_as(&Identity::Anonymous);
    let public = anonymous
        .get(&format!("{}/s/{token}", t.base_url()))
        .await?;
    assert_eq!(public.status, 200, "public share must load unauthenticated");
    assert!(
        public
            .header("cache-control")
            .unwrap_or("")
            .contains("no-store"),
        "{:?}",
        public.header("cache-control")
    );

    let revoked = t
        .api("DELETE", &format!("/{id}/shares/{token}"), None)
        .await?;
    assert!([200, 204].contains(&revoked.status), "{}", revoked.status);

    let after = anonymous
        .get(&format!("{}/s/{token}", t.base_url()))
        .await?;
    assert_eq!(after.status, 404, "revoked share must 404");

    // An invented token must be indistinguishable from a revoked one.
    let bogus = anonymous
        .get(&format!("{}/s/{}", t.base_url(), "z".repeat(24)))
        .await?;
    assert_eq!(bogus.status, 404);
    Ok(())
}

async fn invalid_expiry(t: Ctx) -> Result<(), Error> {
    let key = t.publisher_key().await?;
    let artifact = t
        .publish(
            &key,
            &format!("PW ShareBad {}", t.org),
            "<!doctype html><h1>x</h1>",
            None,
        )
        .await?;
    let response = t
        .api(
            "POST",
            &format!("/{}/share", artifact["id"].as_str().unwrap_or("")),
            Some(json!({"expires": "not-a-date"})),
        )
        .await?;
    assert_eq!(response.status, 400);
    Ok(())
}

async fn public_share_html(t: Ctx) -> Result<(), Error> {
    let key = t.publisher_key().await?;
    let page = t.page().await?;
    let html = "<!doctype html><h1>share</h1>";
    let artifact = t
        .publish(&key, &format!("PW Share State {}", t.org), html, None)
        .await?;
    let id = artifact["id"].as_str().unwrap_or("").to_owned();
    let created = t
        .api(
            "POST",
            &format!("/{id}/share"),
            Some(json!({"expires": "never"})),
        )
        .await?;
    assert_eq!(created.status, 200);
    let token = created.json()["token"].as_str().unwrap_or("").to_owned();
    let anonymous_page = t.page_as(Identity::Anonymous).await?;
    for visitor in [&page, &anonymous_page] {
        let response = visitor
            .goto(&format!("{}/s/{token}", t.base_url()))
            .await?
            .expect("the share has a response");
        assert_eq!(response.status, 200);
        assert_eq!(visitor.response_text(&response).await?, html);
        // If public delivery ever gains a shell, it must keep state disabled.
        expect(&visitor.locator(r#"#shell-config[data-state-enabled="1"]"#))
            .to_have_count(0)
            .await?;
    }
    let state = t
        .request_as(&Identity::Anonymous)
        .get(&format!("{}/{id}/state/private", t.base_url()))
        .await?;
    assert_eq!(state.status, 404);
    let updated = t
        .mcp_call(
            &key,
            "update_artifact",
            json!({"id": id, "html": "<h1>updated</h1>"}),
        )
        .await?;
    let reply = updated.json();
    assert!(reply.get("result").is_some(), "{reply}");
    assert_ne!(reply["result"]["isError"], Value::Bool(true));
    let history = page
        .goto(&format!("{}/raw/{id}/rev/1", t.base_url()))
        .await?
        .expect("the revision has a response");
    assert_eq!(history.status, 200);
    assert_eq!(page.response_text(&history).await?, html);
    Ok(())
}
