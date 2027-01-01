use std::path::Path;

use browser_tests::{
    Error, Page,
    e2e::{Case, Ctx, Identity, encode_component},
    e2e_case, expect,
    http::{Body, HttpResponse},
};
use serde_json::{Value, json};

const SPEC: &str = "workspace-appearance";
const APPEARANCE: &str = "/api/me/appearance";
const PRIVATE_RESPONSE: &str = "private, no-store, no-transform";
const DIALOG: &str = "#account-appearance";
const SAVED: &str = ".appearance-sync [role=status]";
const LONG_DOCUMENT: &str = include_str!("../fixtures/workspace/long-document.html");

pub fn cases() -> Vec<Case> {
    vec![
        e2e_case!(
            SPEC,
            "switches the mounted review and remembers account choices",
            mounted_review
        ),
        e2e_case!(
            SPEC,
            "leaves the focus alone when a timer of the feedback form runs late",
            late_form_timer
        ),
        e2e_case!(
            SPEC,
            "keeps Browse, admission and administration on their authorized routes",
            entry_and_admission
        ),
    ]
}

async fn enroll(t: &Ctx, email: &str, org: &str) -> Result<Identity, Error> {
    let reply = t
        .api(
            "POST",
            &format!("/settings/orgs/{}/emails", encode_component(org)),
            Some(json!({"email": email})),
        )
        .await?;
    assert_eq!(reply.status, 200, "{}", reply.text());
    Ok(Identity::email(email))
}

async fn patch(t: &Ctx, identity: &Identity, value: Value) -> Result<HttpResponse, Error> {
    t.request_as(identity)
        .send(
            "PATCH",
            APPEARANCE,
            Some(Body::Json(value)),
            &[
                ("X-Artifact-Mutation", "1"),
                ("Sec-Fetch-Site", "same-origin"),
            ],
        )
        .await
}

async fn theme_and_layout(page: &Page, layout: &str, theme: &str) -> Result<(), Error> {
    let root = page.locator("html");
    expect(&root)
        .to_have_attribute("data-workspace-layout", layout)
        .await?;
    expect(&root).to_have_attribute("data-theme", theme).await
}

async fn set_theme(page: &Page, theme: &str) -> Result<(), Error> {
    page.locator(&format!(
        r#"{DIALOG} [name="workspace-color"][value="{theme}"]"#
    ))
    .click()
    .await?;
    expect(&page.locator(SAVED))
        .to_have_text("Appearance saved.")
        .await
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

async fn check_overflow(page: &Page, label: &str) -> Result<(), Error> {
    let widths = page
        .evaluate(
            r#"({
      page: document.documentElement.clientWidth,
      pageContent: document.documentElement.scrollWidth,
      modal: document.querySelector('#account-appearance').clientWidth,
      modalContent: document.querySelector('#account-appearance').scrollWidth
    })"#,
        )
        .await?;
    let width = |key: &str| widths[key].as_u64().expect("width");
    assert!(
        width("pageContent") <= width("page") + 1,
        "{label} {widths}"
    );
    assert!(
        width("modalContent") <= width("modal") + 1,
        "{label} {widths}"
    );
    Ok(())
}

async fn open_personal(page: &Page) -> Result<(), Error> {
    page.locator(".workspace-header [data-open-account], .artifact-workspace-header .viewer-studio-appearance").click().await?;
    page.locator("#workspace-account-dialog [data-open-personal]")
        .click()
        .await?;
    expect(&page.locator(DIALOG)).to_be_visible().await?;
    Ok(())
}

async fn mounted_review(t: Ctx) -> Result<(), Error> {
    let identity = enroll(&t, "appearance-owner@example.test", &t.org).await?;
    let other = enroll(&t, "appearance-peer@example.test", &t.org).await?;
    let key = t.publisher_key().await?;
    let row = t
        .publish(
            &key,
            "Field notes from Juniper Pass",
            LONG_DOCUMENT,
            Some("Field notes"),
        )
        .await?;
    let route = format!("/{}", row["id"].as_str().expect("published id"));
    let page = t.page_as(identity.clone()).await?;
    page.set_viewport(1440, 920, 1.0).await?;
    page.goto(&format!("{route}?panel=feedback")).await?;
    let root = page.locator("html");
    expect(&root)
        .to_have_attribute("data-workspace-layout", "studio")
        .await?;
    expect(&page.locator(".artifact-workspace-header .vhome"))
        .to_be_visible()
        .await?;
    let inner = page.frame_locator("#vframe");
    inner
        .locator("#field-note")
        .fill("Check the upper basin")
        .await?;
    let scroll = inner.locator("body").evaluate(
        "body => { body.ownerDocument.defaultView.scrollTo(0, 650); return body.ownerDocument.defaultView.scrollY; }",
        Value::Null,
    ).await?;
    assert_eq!(scroll, json!(650));
    page.locator("#vfb-compose-open").click().await?;
    page.locator("#vfb-body")
        .fill("Draft feedback on section two")
        .await?;
    page.evaluate("window.appearanceTestFrame = document.querySelector('#vframe')")
        .await?;

    // Settings opens over the artifact. Its theme applies at once and keeps this frame and draft.
    let account = page.locator(".artifact-workspace-header .viewer-studio-appearance");
    account.press("Enter").await?;
    page.locator("#workspace-account-dialog [data-open-personal]")
        .press("Enter")
        .await?;
    let back = page.locator("#account-appearance [data-personal-back]");
    expect(&back).to_be_focused().await?;
    page.keyboard().press("Escape").await?;
    expect(&account).to_be_focused().await?;
    open_personal(&page).await?;
    set_theme(&page, "dark").await?;
    theme_and_layout(&page, "studio", "dark").await?;
    set_theme(&page, "light").await?;
    theme_and_layout(&page, "studio", "light").await?;
    back.press("Enter").await?;
    expect(&account).to_be_focused().await?;
    expect(&page.locator("#vinspector"))
        .to_have_attribute("aria-hidden", "false")
        .await?;
    expect(&page.locator("#vfb-body"))
        .to_have_value("Draft feedback on section two")
        .await?;
    expect(&inner.locator("#field-note"))
        .to_have_value("Check the upper basin")
        .await?;
    assert_eq!(
        inner
            .locator("body")
            .evaluate(
                "body => body.ownerDocument.defaultView.scrollY",
                Value::Null
            )
            .await?,
        scroll
    );
    assert_eq!(
        page.evaluate("document.querySelector('#vframe') === window.appearanceTestFrame")
            .await?,
        json!(true)
    );

    page.locator("#vinspector-close").click().await?;
    for theme in ["light", "dark"] {
        page.set_viewport(1440, 920, 1.0).await?;
        open_personal(&page).await?;
        set_theme(&page, theme).await?;
        for width in [320, 390, 768, 1024, 1440] {
            page.set_viewport(width, 900, 1.0).await?;
            check_overflow(&page, &format!("{theme} {width}")).await?;
            if [390, 1440].contains(&width) {
                capture(&page, &format!("foundation-review-{theme}-{width}.png")).await?;
            }
        }
        page.locator("[data-personal-back]").click().await?;
    }

    // One theme covers the artifact and the library, in every browser and only for this account.
    let fresh = t.page_as(identity.clone()).await?;
    fresh.goto(&route).await?;
    theme_and_layout(&fresh, "studio", "dark").await?;
    fresh.goto("/").await?;
    theme_and_layout(&fresh, "library", "dark").await?;
    let saved = t.request_as(&identity).get(APPEARANCE).await?.json();
    assert_eq!(
        (&saved["libraryTheme"], &saved["studioTheme"]),
        (&json!("dark"), &json!("dark"))
    );

    // An account that used Studio with its own theme keeps that theme on every page.
    assert_eq!(
        patch(
            &t,
            &identity,
            json!({"workspaceLayout": "studio", "libraryTheme": "dark", "studioTheme": "light"})
        )
        .await?
        .status,
        200
    );
    fresh.reload().await?;
    theme_and_layout(&fresh, "library", "light").await?;
    fresh.goto(&route).await?;
    theme_and_layout(&fresh, "studio", "light").await?;
    let peer = t.request_as(&other).get(APPEARANCE).await?.json();
    assert_eq!(peer["libraryTheme"], Value::Null);
    Ok(())
}

/// From `holdTimers` on, keep back every timer without a delay, as a busy page does, until
/// `releaseTimers` runs them.
const HOLD_TIMERS: &str = r"(() => {
  const own = window.setTimeout, held = [];
  window.holdTimers = () => {
    window.setTimeout = (run, wait, ...rest) => wait ? own(run, wait, ...rest) : held.push(() => run(...rest));
    return true;
  };
  window.releaseTimers = () => { window.setTimeout = own; held.splice(0).forEach(run => run()); return true; };
})()";

async fn late_form_timer(t: Ctx) -> Result<(), Error> {
    let key = t.publisher_key().await?;
    let row = t.publish(&key, "Late timer", LONG_DOCUMENT, None).await?;
    let route = format!("/{}", row["id"].as_str().expect("published id"));
    let page = t.page().await?;
    page.add_init_script(HOLD_TIMERS).await?;
    page.set_viewport(1440, 920, 1.0).await?;
    page.goto(&format!("{route}?panel=feedback")).await?;
    let compose = page.locator("#vfb-compose-open");
    expect(&compose).to_be_visible().await?;
    page.evaluate("holdTimers()").await?;
    compose.click().await?;
    page.locator("#vfb-body").fill("Draft feedback").await?;
    open_personal(&page).await?;
    page.keyboard().press("Escape").await?;
    let account = page.locator(".artifact-workspace-header .viewer-studio-appearance");
    expect(&account).to_be_focused().await?;
    page.evaluate("releaseTimers()").await?;
    expect(&account).to_be_focused().await?;

    // The form still takes the focus when it opens.
    page.locator("#vfb-compose-back").click().await?;
    compose.click().await?;
    expect(&page.locator("#vfb-body")).to_be_focused().await
}

async fn entry_and_admission(t: Ctx) -> Result<(), Error> {
    let entry_org = format!("{}-appearance", t.org);
    let created = t
        .api("POST", "/settings/orgs", Some(json!({"name": entry_org})))
        .await?;
    assert!(created.ok(), "{}", created.text());
    let identity = enroll(&t, "studio-entry@example.test", &entry_org).await?;
    let outside = enroll(&t, "studio-outside@example.test", &t.org).await?;
    let member = t.request_as(&identity);
    let head = patch(&t, &identity, json!({"workspaceLayout":"studio"})).await?;
    assert_eq!(head.status, 200);
    assert_eq!(head.header("cache-control"), Some(PRIVATE_RESPONSE));
    let empty = member.get("/").await?;
    assert_eq!(empty.status, 200);
    assert!(empty.text().contains("data-workspace-layout=\"library\""));
    let key = t.publisher_key_for_org(&entry_org).await?;
    let visible = t
        .publish(&key, "Visible field recording", LONG_DOCUMENT, None)
        .await?;
    let hidden = t
        .publish(&key, "Hidden field recording", LONG_DOCUMENT, None)
        .await?;
    let visible_route = format!("/{}", visible["id"].as_str().expect("visible id"));
    let hidden_route = format!("/{}", hidden["id"].as_str().expect("hidden id"));
    let hidden_reply = t
        .api(
            "POST",
            &format!("{hidden_route}/visibility"),
            Some(json!({"hidden": true})),
        )
        .await?;
    assert_eq!(hidden_reply.status, 200, "{}", hidden_reply.text());

    assert_eq!(
        t.request_as(&outside).get(&visible_route).await?.status,
        404
    );
    // The start page is always the list, also for an account that used to start in Studio.
    let start = member.get("/").await?;
    assert_eq!(start.status, 200);
    assert!(start.text().contains("Visible field recording"));
    assert!(!start.text().contains("Hidden field recording"));
    assert_eq!(member.get(&visible_route).await?.status, 200);
    assert_eq!(member.get("/settings").await?.status, 403);
    assert_eq!(
        t.request_as(&Identity::Anonymous)
            .get(APPEARANCE)
            .await?
            .status,
        401
    );
    let denied = member
        .send(
            "PATCH",
            APPEARANCE,
            Some(Body::Json(json!({"workspaceLayout":"library"}))),
            &[
                ("X-Artifact-Mutation", "1"),
                ("Sec-Fetch-Site", "cross-site"),
            ],
        )
        .await?;
    assert_eq!(denied.status, 403);
    assert_eq!(denied.header("cache-control"), Some(PRIVATE_RESPONSE));
    assert_eq!(
        patch(&t, &identity, json!({"workspaceLayout":"grid"}))
            .await?
            .status,
        400
    );

    let page = t.page_as(identity).await?;
    page.set_viewport(1440, 920, 1.0).await?;
    page.goto(&visible_route).await?;
    expect(&page.locator("#vframe")).to_be_visible().await?;
    expect(&page.locator("#workspace-nav-toggle"))
        .to_be_visible()
        .await?;
    page.locator("#workspace-nav-toggle").click().await?;
    expect(&page.locator("#workspace-drawer [data-ui=nav-administration]"))
        .to_have_count(0)
        .await?;
    page.keyboard().press("Escape").await?;
    page.locator(".vhome").click().await?;
    expect(&page.locator("#stage")).to_be_visible().await?;
    page.locator("#q").fill("Visible field").await?;
    let all = page.locator("#workspace-rail [data-ui=nav-artifacts]");
    expect(&all).to_have_attribute("href", "/").await?;
    all.click().await?;
    expect(&page.locator("#q")).to_have_value("").await?;
    page.goto("/?view=favorites").await?;
    expect(&page.locator("#stage")).to_be_visible().await?;
    open_personal(&page).await?;
    expect(&page.locator("[data-ui=connected-apps]"))
        .to_have_count(0)
        .await?;

    let admin = t.page().await?;
    let gallery_prefs = format!("/gallery/preferences?org={}", encode_component(&t.org));
    let before = t.request().get("/gallery/preferences").await?.json();
    let mut legacy = before.clone();
    legacy["view"] = json!("sheets");
    legacy["previewSize"] = json!("large");
    legacy["artifactLayout"] = json!("list");
    let previous = t.request().get(APPEARANCE).await?.json()["workspaceLayout"].clone();
    let result = async {
        assert_eq!(
            t.api(
                "PATCH",
                APPEARANCE,
                Some(json!({"workspaceLayout":"studio"}))
            )
            .await?
            .status,
            200
        );
        let write = t.api("PUT", &gallery_prefs, Some(legacy.clone())).await?;
        assert_eq!(write.json(), legacy);
        assert_eq!(write.status, 200, "{}", write.text());
        assert_eq!(
            t.request().get(APPEARANCE).await?.json()["workspaceLayout"],
            "studio"
        );
        admin.goto("/settings").await?;
        expect(&admin.locator("html"))
            .to_have_attribute("data-workspace-layout", "library")
            .await?;
        let settings = admin.locator("#settings-content");
        expect(&settings).to_be_visible().await?;
        admin.locator(".settings-header-scope").click().await?;
        admin
            .locator(&format!(
                r#"#settings-org-dialog [data-org-select="{entry_org}"]"#
            ))
            .click()
            .await?;
        expect(&settings)
            .to_have_attribute("data-settings-org", &entry_org)
            .await?;
        assert_eq!(
            t.request().get(APPEARANCE).await?.json()["workspaceLayout"],
            "studio"
        );
        admin.locator("[data-admin-tab=keys]").click().await?;
        expect(&admin.locator("[data-workspace=keys]"))
            .to_be_visible()
            .await?;
        open_personal(&admin).await?;
        admin.locator("[data-personal-back]").click().await?;
        expect(&admin.locator("[data-workspace=keys]"))
            .to_be_visible()
            .await?;
        expect(&settings)
            .to_have_attribute("data-settings-org", &entry_org)
            .await?;
        admin.goto("/starters?catalog=1").await?;
        expect(&admin.locator("#starters-content"))
            .to_be_visible()
            .await?;
        expect(&admin.locator("html"))
            .to_have_attribute("data-workspace-layout", "library")
            .await
    }
    .await;
    let restore = t
        .api(
            "PATCH",
            APPEARANCE,
            Some(json!({"workspaceLayout":previous})),
        )
        .await?;
    assert_eq!(restore.status, 200);
    assert_eq!(
        t.api("PUT", "/gallery/preferences", Some(before))
            .await?
            .status,
        200
    );
    result
}
