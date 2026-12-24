// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Neil Blackman

use std::path::{Path, PathBuf};

use browser_tests::e2e::{Case, Ctx, Identity, encode_component};
use browser_tests::{Error, Page, Role, e2e_case, expect};
use serde_json::json;

const SPEC: &str = "workspace-shell";
const ARTIFACTS: &str = r#"[data-ui="nav-artifacts"]"#;
const SETTINGS: &str = r#"[data-ui="nav-administration"]"#;
const STARTERS: &str = r#"[data-ui="nav-starters"]"#;
const PERSONAL: &str = r#"[data-ui="nav-personal-settings"]"#;
const TRIGGER: &str = "#workspace-nav-toggle";
const DRAWER: &str = "#workspace-drawer";

pub fn cases() -> Vec<Case> {
    vec![
        e2e_case!(
            SPEC,
            "starter and administration headers return to the current workspace",
            starter_returns
        ),
        e2e_case!(
            SPEC,
            "navigation shows authorized destinations and verifies identity",
            destinations
        ),
        e2e_case!(
            SPEC,
            "the full desktop brand fits beside a persistent scrollbar",
            desktop_brand
        ),
        e2e_case!(
            SPEC,
            "phone drawer owns keyboard focus and cleans up at desktop widths",
            phone_drawer
        ),
        e2e_case!(
            SPEC,
            "saved theme follows real navigation between Artifacts and Settings",
            theme_persists
        ),
        e2e_case!(
            SPEC,
            "workspace fits 320 pixels in both themes with optional reference captures",
            phone_width_and_evidence
        ),
    ]
}

async fn starter_returns(t: Ctx) -> Result<(), Error> {
    let page = t.page().await?;
    page.set_viewport(1440, 900, 1.0).await?;
    page.goto("/starters?catalog=1&q=decision").await?;
    page.locator(SETTINGS).click().await?;
    page.locator(".settings-back").click().await?;
    expect(&page.locator("#starter-search"))
        .to_be_visible()
        .await?;
    assert!(page.url().contains("q=decision"));

    page.set_viewport(320, 780, 1.0).await?;
    page.goto("/starters/kanban-tracker").await?;
    for surface in ["sample", "administration"] {
        expect(&page.locator(".workspace-header .workspace-browse"))
            .to_be_visible()
            .await?;
        let inbox = page.locator("#notif-toggle");
        expect(&inbox).to_be_visible().await?;
        no_horizontal_overflow(&page, surface).await?;
        inbox.click().await?;
        page.locator("#feedback-inbox .inbox-back").click().await?;
        if surface == "sample" {
            expect(&page.locator("[data-use-starter]"))
                .to_be_visible()
                .await?;
            page.locator(TRIGGER).click().await?;
            page.locator(SETTINGS).click().await?;
            page.locator("#settings-tab-notifications").click().await?;
        }
    }
    let picker = page.locator("#notifications-workspace [data-settings-org-picker]");
    picker.click().await?;
    let dialog = page.locator("#settings-org-dialog");
    expect(&dialog).to_be_visible().await?;
    page.mouse().click(3.0, 3.0).await?;
    expect(&dialog).to_be_hidden().await?;
    expect(&picker).to_be_focused().await?;
    page.locator(".settings-back").click().await?;
    expect(&page.locator("[data-use-starter]"))
        .to_be_visible()
        .await
}

async fn destinations(t: Ctx) -> Result<(), Error> {
    let admin = t.page().await?;
    admin.set_viewport(1440, 920, 1.0).await?;
    admin.goto("/").await?;
    expect(&admin.locator(ARTIFACTS))
        .to_have_attribute("href", "/")
        .await?;
    expect(&admin.locator(ARTIFACTS))
        .to_have_attribute("aria-current", "page")
        .await?;
    expect(&admin.locator(STARTERS))
        .to_have_attribute("href", "/starters?catalog=1")
        .await?;
    expect(&admin.locator(SETTINGS))
        .to_have_attribute("href", "/settings")
        .await?;
    expect(&admin.locator(PERSONAL)).to_be_visible().await?;
    admin.locator(PERSONAL).click().await?;
    expect(&admin.locator("[data-ui=personal-settings]"))
        .to_be_visible()
        .await?;
    expect(&admin.locator("[data-ui=connected-apps]"))
        .to_have_count(0)
        .await?;
    admin.locator("[data-personal-back]").click().await?;
    admin.locator("[data-open-account]").first().click().await?;
    expect(&admin.locator("#workspace-account-dialog"))
        .to_be_visible()
        .await?;
    expect(&admin.locator("#workspace-account-dialog [href='/settings']"))
        .to_be_visible()
        .await?;
    admin.keyboard().press("Escape").await?;
    admin.locator(SETTINGS).click().await?;
    expect(&admin.locator("#settings-content"))
        .to_be_visible()
        .await?;
    expect(&admin.locator(SETTINGS))
        .to_have_attribute("aria-current", "page")
        .await?;
    expect(&admin.locator("#workspace-nav [aria-current=page]"))
        .to_have_count(1)
        .await?;
    expect(&admin.locator(".workspace-identity small"))
        .to_have_text("Admin")
        .await?;
    expect(&admin.locator("#workspace-folders"))
        .to_have_count(1)
        .await?;

    let email = "workspace-member@example.test";
    let membership = t
        .api(
            "POST",
            &format!("/settings/orgs/{}/emails", encode_component(&t.org)),
            Some(json!({"email": email})),
        )
        .await?;
    assert_eq!(membership.status, 200);
    let identity = Identity::email(email);
    let member = t.page_as(identity.clone()).await?;
    member.set_viewport(1440, 920, 1.0).await?;
    member.goto("/").await?;
    expect(&member.locator(".workspace-identity strong"))
        .to_have_text(email)
        .await?;
    expect(&member.locator(".workspace-org-label"))
        .to_have_text(t.org.as_str())
        .await?;
    expect(&member.locator(SETTINGS)).to_have_count(0).await?;
    expect(&member.locator(r#"[data-filter-view="hidden"]"#))
        .to_have_count(0)
        .await?;
    member.set_viewport(390, 844, 1.0).await?;
    member.locator(TRIGGER).click().await?;
    expect(&member.locator(DRAWER).locator(STARTERS))
        .to_be_visible()
        .await?;
    expect(&member.locator(DRAWER).locator(PERSONAL))
        .to_be_visible()
        .await?;
    expect(&member.locator(DRAWER).locator(SETTINGS))
        .to_have_count(0)
        .await?;
    member.locator(DRAWER).locator(PERSONAL).click().await?;
    expect(&member.locator("[data-ui=personal-settings]"))
        .to_be_visible()
        .await?;
    expect(&member.locator("[data-ui=connected-apps]"))
        .to_have_count(0)
        .await?;
    member.locator("[data-personal-back]").click().await?;
    member
        .locator(".workspace-header [data-open-account]")
        .click()
        .await?;
    expect(&member.locator("#workspace-account-dialog"))
        .to_be_visible()
        .await?;
    expect(&member.locator("#workspace-account-dialog [href='/settings']"))
        .to_have_count(0)
        .await?;
    member.keyboard().press("Escape").await?;
    assert_eq!(t.request_as(&identity).get("/settings").await?.status, 403);
    Ok(())
}

async fn desktop_brand(t: Ctx) -> Result<(), Error> {
    let page = t.page().await?;
    page.goto("/").await?;
    for width in [1024, 1440] {
        page.set_viewport(width, 800, 1.0).await?;
        let fits = page
            .evaluate(
                r#"(async () => {
            const rail = document.querySelector('#workspace-rail');
            // Headless Chrome uses overlay scrollbars. Reserve a classic scrollbar's width.
            rail.style.overflow = 'hidden';
            rail.style.paddingInlineEnd = '17px';
            const name = rail.querySelector('.workspace-brand strong');
            await document.fonts.ready;
            return name.textContent === 'Artifact Index' && name.clientWidth > 0 &&
                name.scrollWidth <= name.clientWidth &&
                name.clientHeight <= Math.ceil(parseFloat(getComputedStyle(name).lineHeight)) &&
                rail.scrollWidth <= rail.clientWidth;
        })()"#,
            )
            .await?;
        assert_eq!(fits, json!(true), "desktop brand at {width}px");
    }
    Ok(())
}

async fn phone_drawer(t: Ctx) -> Result<(), Error> {
    let page = t.page().await?;
    page.set_viewport(390, 844, 1.0).await?;
    page.goto("/").await?;
    let drawer = page.get_by_role(Role::new("dialog").exact_name("Navigation"));
    let trigger = page.get_by_role(Role::new("button").exact_name("Open navigation"));
    let close = drawer.get_by_role(Role::new("button").exact_name("Close navigation"));
    let skip_link = page.get_by_role(Role::new("link").exact_name("Skip to artifacts"));
    page.keyboard().press("Tab").await?;
    expect(&skip_link).to_be_focused().await?;
    page.keyboard().press("Enter").await?;
    expect(&page.locator("#stage")).to_be_focused().await?;

    trigger.focus().await?;
    page.keyboard().press("Enter").await?;
    expect(&page.locator(TRIGGER))
        .to_have_attribute("aria-expanded", "true")
        .await?;
    expect(&drawer).to_be_visible().await?;
    assert_eq!(
        page.evaluate("document.querySelector('#workspace-drawer').matches(':modal')")
            .await?,
        json!(true)
    );
    expect(&close).to_be_focused().await?;
    expect(&drawer.locator(ARTIFACTS))
        .to_have_attribute("aria-current", "page")
        .await?;
    expect(&drawer.locator(SETTINGS)).to_be_visible().await?;
    page.keyboard().press("Tab").await?;
    expect(&drawer.locator("#org-filter"))
        .to_be_focused()
        .await?;
    drawer.locator(STARTERS).focus().await?;
    page.keyboard().press("/").await?;
    expect(&drawer.locator(STARTERS)).to_be_focused().await?;
    expect(&page.locator("#q")).not().to_be_focused().await?;
    page.keyboard().press("Escape").await?;
    expect(&page.locator(DRAWER)).to_be_hidden().await?;
    expect(&trigger)
        .to_have_attribute("aria-expanded", "false")
        .await?;
    expect(&trigger).to_be_focused().await?;
    page.keyboard().press("/").await?;
    expect(&page.locator("#q")).to_be_focused().await?;

    // A delayed native dialog close event must not steal focus after the user
    // has already moved to Search.
    trigger.click().await?;
    let focus_after_close = page
        .evaluate(
            r#"new Promise(resolve => {
                const drawer = document.querySelector('#workspace-drawer');
                drawer.close();
                document.querySelector('#q').focus();
                setTimeout(() => resolve(document.activeElement.id), 30);
            })"#,
        )
        .await?;
    assert_eq!(focus_after_close, json!("q"));

    trigger.press("Enter").await?;
    close.press("Enter").await?;
    expect(&trigger).to_be_focused().await?;
    expect(&trigger)
        .to_have_attribute("aria-expanded", "false")
        .await?;

    trigger.press("Enter").await?;
    page.set_viewport(1440, 920, 1.0).await?;
    expect(&page.locator("#workspace-rail").locator(ARTIFACTS))
        .to_be_visible()
        .await?;
    expect(&page.locator(DRAWER)).to_be_hidden().await?;
    expect(&page.locator(TRIGGER))
        .to_have_attribute("aria-expanded", "false")
        .await?;
    expect(&page.locator(TRIGGER)).to_be_hidden().await?;
    expect(&page.locator("#workspace-nav"))
        .to_have_count(1)
        .await?;
    expect(&page.locator(ARTIFACTS)).to_be_focused().await?;
    page.set_viewport(390, 844, 1.0).await?;
    expect(&page.locator(TRIGGER)).to_be_visible().await?;
    expect(&page.locator(SETTINGS)).to_be_hidden().await?;
    expect(&page.locator("#workspace-rail").locator(ARTIFACTS))
        .to_have_count(0)
        .await?;
    Ok(())
}

async fn theme_persists(t: Ctx) -> Result<(), Error> {
    let page = t.page().await?;
    page.set_viewport(1440, 920, 1.0).await?;
    page.goto("/").await?;
    assert_eq!(
        t.api(
            "PATCH",
            "/api/me/appearance",
            Some(json!({"libraryTheme": "light"}))
        )
        .await?
        .status,
        200
    );
    page.goto("/").await?;
    let root = page.locator("html");
    let theme = page.locator("#theme");
    expect(&theme).to_have_count(1).await?;
    expect(&root)
        .to_have_attribute("data-theme", "light")
        .await?;
    theme.click().await?;
    expect(&root)
        .to_have_attribute("data-theme", "dark")
        .await?;
    expect(&page.locator(".appearance-save-notice [role=status]"))
        .to_have_text("Appearance saved.")
        .await?;
    page.locator(SETTINGS).click().await?;
    expect(&page.locator("#settings-content"))
        .to_be_visible()
        .await?;
    expect(&root)
        .to_have_attribute("data-theme", "dark")
        .await?;
    page.get_by_role(Role::new("link").exact_name("Skip to administration"))
        .press("Enter")
        .await?;
    expect(&page.locator("#settings-content"))
        .to_be_focused()
        .await?;
    theme.click().await?;
    expect(&root)
        .to_have_attribute("data-theme", "light")
        .await?;
    expect(&page.locator(".appearance-save-notice [role=status]"))
        .to_have_text("Appearance saved.")
        .await?;
    page.locator(ARTIFACTS).click().await?;
    expect(&page.locator("#stage")).to_be_visible().await?;
    expect(&root).to_have_attribute("data-theme", "light").await
}

async fn no_horizontal_overflow(page: &Page, surface: &str) -> Result<(), Error> {
    let widths = page
        .evaluate(
            r#"({
        page: document.documentElement.clientWidth,
        body: document.documentElement.scrollWidth,
        drawer: document.querySelector('#workspace-drawer').clientWidth,
        drawerScroll: document.querySelector('#workspace-drawer').scrollWidth
    })"#,
        )
        .await?;
    let width = |name: &str| widths[name].as_u64().expect("layout width");
    assert!(width("body") <= width("page") + 1, "{surface} {widths}");
    assert!(
        width("drawerScroll") <= width("drawer") + 1,
        "{surface} {widths}"
    );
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

async fn phone_width_and_evidence(t: Ctx) -> Result<(), Error> {
    let evidence = std::env::var_os("ARTIFACT_UI_EVIDENCE")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from);
    if evidence.is_some() {
        let key = t.publisher_key().await?;
        for (title, category) in [
            ("Infrastructure map", "Diagram"),
            ("Design review", "Report"),
            ("Field notes", "Guide"),
        ] {
            t.publish(
                &key,
                title,
                "<!doctype html><h1>Workspace example</h1>",
                Some(category),
            )
            .await?;
        }
    }
    let page = t.page().await?;
    page.set_viewport(320, 844, 1.0).await?;
    page.goto("/").await?;
    let gallery = format!("/?org={}&libraryView=all", encode_component(&t.org));
    for theme in ["light", "dark"] {
        assert_eq!(
            t.api(
                "PATCH",
                "/api/me/appearance",
                Some(json!({"libraryTheme": theme}))
            )
            .await?
            .status,
            200
        );
        for (section, route, main) in [
            ("gallery", gallery.as_str(), "#stage"),
            ("settings", "/settings", "#settings-content"),
        ] {
            page.set_viewport(320, 844, 1.0).await?;
            page.goto(route).await?;
            expect(&page.locator(main)).to_be_visible().await?;
            expect(&page.locator("html"))
                .to_have_attribute("data-theme", theme)
                .await?;
            no_horizontal_overflow(&page, section).await?;
            page.locator(TRIGGER).click().await?;
            no_horizontal_overflow(&page, section).await?;
            page.keyboard().press("Escape").await?;
            expect(&page.locator(DRAWER)).to_be_hidden().await?;
            if let Some(dir) = &evidence {
                page.set_viewport(1440, 920, 1.0).await?;
                expect(&page.locator("#workspace-rail").locator(ARTIFACTS))
                    .to_be_visible()
                    .await?;
                capture(&page, dir, &format!("{section}-1440-{theme}.png")).await?;
                page.set_viewport(390, 844, 1.0).await?;
                expect(&page.locator(TRIGGER)).to_be_visible().await?;
                capture(&page, dir, &format!("{section}-390-{theme}.png")).await?;
                page.locator(TRIGGER).click().await?;
                capture(&page, dir, &format!("{section}-drawer-390-{theme}.png")).await?;
            }
        }
    }
    Ok(())
}
