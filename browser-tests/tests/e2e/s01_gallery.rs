// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Neil Blackman
//! `gallery`, from `playwright/tests/01-gallery.spec.mjs`.

use std::path::{Path, PathBuf};

use browser_tests::e2e::{Case, Ctx, Identity, encode_component, now_millis};
use browser_tests::{Error, Page, Response, Role, e2e_case, expect};
use serde_json::{Value, json};

const SPEC: &str = "01-gallery";

pub fn cases() -> Vec<Case> {
    vec![
        e2e_case!(
            SPEC,
            "library fits 320px and captures the desktop and phone layouts",
            library_evidence
        ),
        e2e_case!(
            SPEC,
            "search, category, counts and numeric view sorting stay within the chosen scope",
            scoped_results
        ),
        e2e_case!(
            "library-panel-integration",
            "vote-only Feedback and History links open the viewer panels and return to the bookmarked scope",
            panel_navigation
        ),
        e2e_case!(
            SPEC,
            "renders and lists an artifact published into the throwaway org",
            renders_and_lists
        ),
        e2e_case!(
            SPEC,
            "signed-out visitors get the sign-in page, not the gallery",
            signed_out_visitors
        ),
        e2e_case!(
            SPEC,
            "notifications seen endpoint accepts a post",
            notifications_seen
        ),
        e2e_case!(
            SPEC,
            "phone-width dark gallery has no horizontal document overflow",
            phone_dark_gallery
        ),
        e2e_case!(
            SPEC,
            "library places scope in the rail, search in the header, and filters by the results",
            toolbar_filters
        ),
        e2e_case!(
            SPEC,
            "reset clears gallery filters, search, and sorting without a page error",
            reset_clears_filters
        ),
        e2e_case!(
            SPEC,
            "tablet toolbar keeps organization and category filters reachable",
            tablet_toolbar
        ),
        e2e_case!(
            SPEC,
            "organization changes scope both category pickers and allow inline category creation",
            organization_scopes_categories
        ),
        e2e_case!(
            SPEC,
            "viewer Back link restores the library scroll snapshot",
            back_link_restores_scroll
        ),
    ]
}

fn secret(body: &Value) -> String {
    body["secret"]
        .as_str()
        .or_else(|| body["key"].as_str())
        .unwrap_or("")
        .to_owned()
}

async fn renders_and_lists(t: Ctx) -> Result<(), Error> {
    let key = t.publisher_key().await?;
    let page = t.page().await?;
    let title = format!("PW Gallery {}", t.org);
    let artifact = t
        .publish(&key, &title, "<!doctype html><h1>g</h1>", None)
        .await?;
    assert!(
        artifact["id"].as_str().is_some_and(|id| !id.is_empty()),
        "publish should return an id"
    );
    page.goto("/").await?;
    expect(&page.get_by_text(&title)).to_be_visible().await
}

async fn signed_out_visitors(t: Ctx) -> Result<(), Error> {
    // A context with `extraHTTPHeaders: {}` sends no identity.
    let response = t.request_as(&Identity::Anonymous).get("/").await?;
    assert_eq!(response.status, 403);
    Ok(())
}

async fn notifications_seen(t: Ctx) -> Result<(), Error> {
    let response = t
        .api("POST", "/notifications/seen", Some(json!({})))
        .await?;
    assert!([200, 204].contains(&response.status), "{}", response.status);
    Ok(())
}

fn min_height(dimensions: &Value) -> f64 {
    dimensions["targetHeights"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_f64)
        .fold(f64::INFINITY, f64::min)
}

async fn phone_dark_gallery(t: Ctx) -> Result<(), Error> {
    let page = t.page().await?;
    page.set_viewport(390, 844, 1.0).await?;
    page.add_init_script(r#"(() => localStorage.setItem("artifact-theme", "dark"))()"#)
        .await?;
    page.goto("/").await?;

    expect(&page.locator("html"))
        .to_have_attribute("data-theme", "dark")
        .await?;
    expect(&page.get_by_role("searchbox"))
        .to_be_visible()
        .await?;
    let dimensions = page
        .evaluate(
            r#"({
              clientWidth: document.documentElement.clientWidth,
              scrollWidth: document.documentElement.scrollWidth,
              targetHeights: Array.from(document.querySelectorAll(".filter-choice, .reset-filters, .layout-toggle button, .select-control select"), (node) => node.getBoundingClientRect())
                .filter((rect) => rect.width > 0 && rect.height > 0)
                .map((rect) => rect.height),
            })"#,
        )
        .await?;
    let client_width = dimensions["clientWidth"].as_f64().unwrap_or(0.0);
    let scroll_width = dimensions["scrollWidth"].as_f64().unwrap_or(f64::MAX);
    assert!(scroll_width <= client_width + 1.0, "{dimensions}");
    assert!(min_height(&dimensions) >= 44.0, "{dimensions}");
    Ok(())
}

async fn toolbar_filters(t: Ctx) -> Result<(), Error> {
    let page = t.page().await?;
    page.goto("/").await?;

    let toolbar = page.locator(".collection-tools");
    let scope = page.locator("#workspace-nav");
    expect(&page.locator(".workspace-header").get_by_role("searchbox"))
        .to_be_visible()
        .await?;
    for view in ["favorites", "review", "hidden", "uncollected"] {
        expect(&scope.locator(&format!(r#"[data-filter-view="{view}"]"#)))
            .to_be_visible()
            .await?;
    }
    expect(&scope.get_by_label("Filter by organization"))
        .to_be_visible()
        .await?;
    let filters = toolbar.get_by_role(Role::new("button").exact_name("Filters"));
    let category = toolbar.get_by_label("Filter by category");
    expect(&category).to_be_hidden().await?;
    filters.press("Enter").await?;
    page.keyboard().press("Tab").await?;
    expect(&category).to_be_focused().await?;
    page.keyboard().press("Escape").await?;
    expect(&category).to_be_hidden().await?;
    expect(&filters).to_be_focused().await?;
    expect(&toolbar.get_by_label("Sort artifacts"))
        .to_be_visible()
        .await?;
    expect(&toolbar.get_by_role(Role::new("group").exact_name("Artifact layout")))
        .to_be_visible()
        .await?;
    expect(&page.locator("[data-reset-filters]"))
        .to_be_hidden()
        .await?;
    let view = page.locator("#library-view-toggle");
    view.press("Enter").await?;
    expect(&page.locator(r#"[data-library-view="all"]"#))
        .to_have_attribute("aria-pressed", "true")
        .await?;
    page.keyboard().press("Escape").await?;
    expect(&view).to_be_focused().await?;
    page.keyboard().press("/").await?;
    expect(&page.get_by_role("searchbox")).to_be_focused().await
}

async fn reset_clears_filters(t: Ctx) -> Result<(), Error> {
    let key = t.publisher_key().await?;
    let page = t.page().await?;
    let title = format!("PW Reset {}", t.org);
    let other_org = format!("{}-reset-other", t.org);
    let created = t
        .api(
            "POST",
            "/settings/orgs",
            Some(json!({"name": other_org, "label": "Playwright reset organization"})),
        )
        .await?;
    assert!(
        [200, 201, 400].contains(&created.status),
        "{}",
        created.status
    );
    let key_response = t
        .api(
            "POST",
            "/settings/keys",
            Some(json!({"clientId": format!("pw-reset-{}", now_millis()), "org": other_org, "label": "playwright reset"})),
        )
        .await?;
    let other_key = secret(&key_response.json());
    t.publish(
        &other_key,
        &format!("PW Reset {other_org}"),
        "<!doctype html><h1>other</h1>",
        Some("Specs"),
    )
    .await?;
    t.publish(
        &key,
        &title,
        "<!doctype html><h1>reset</h1>",
        Some("Reports"),
    )
    .await?;
    page.goto("/").await?;

    let controls = page.locator("#library-controls");
    page.get_by_label("Filter by organization")
        .select_option(&[&t.org])
        .await?;
    page.locator("#library-filters-toggle").click().await?;
    controls
        .get_by_label("Filter by category")
        .select_option(&["Reports"])
        .await?;
    page.get_by_role(Role::new("searchbox").name("Search artifacts"))
        .fill("PW Reset")
        .await?;
    controls
        .get_by_label("Sort artifacts")
        .select_option(&["title"])
        .await?;
    let clear = page.locator("[data-reset-filters]");
    expect(&clear).to_be_visible().await?;
    clear.click().await?;

    expect(&page.get_by_role(Role::new("searchbox").name("Search artifacts")))
        .to_have_value("")
        .await?;
    expect(&page.get_by_label("Filter by organization"))
        .to_have_value(&t.org)
        .await?;
    expect(&controls.get_by_label("Filter by category"))
        .to_have_value("all")
        .await?;
    expect(&controls.get_by_label("Sort artifacts"))
        .to_have_value("recent")
        .await?;
    expect(&page.locator(r#"[data-filter-view="all"]"#))
        .to_have_attribute("aria-current", "page")
        .await?;
    expect(&clear).to_be_hidden().await?;
    assert_eq!(page.page_errors(), Vec::<String>::new());
    Ok(())
}

async fn tablet_toolbar(t: Ctx) -> Result<(), Error> {
    let key = t.publisher_key().await?;
    let page = t.page().await?;
    let other_org = format!("{}-other", t.org);
    let created = t
        .api(
            "POST",
            "/settings/orgs",
            Some(json!({"name": other_org, "label": "Playwright other organization"})),
        )
        .await?;
    assert!(
        [200, 201, 400].contains(&created.status),
        "{}",
        created.status
    );
    let key_response = t
        .api(
            "POST",
            "/settings/keys",
            Some(json!({"clientId": format!("pw-tablet-{}", now_millis()), "org": other_org, "label": "playwright tablet"})),
        )
        .await?;
    let other_key = secret(&key_response.json());
    t.publish(
        &other_key,
        &format!("PW Tablet {other_org}"),
        "<!doctype html><h1>other</h1>",
        Some("Specs"),
    )
    .await?;
    t.publish(
        &key,
        &format!("PW Tablet {}", t.org),
        "<!doctype html><h1>tablet</h1>",
        Some("Reports"),
    )
    .await?;
    page.set_viewport(768, 1024, 1.0).await?;
    page.goto("/").await?;

    let organization = page.get_by_label("Filter by organization");
    let category = page
        .locator("#library-controls")
        .get_by_label("Filter by category");
    page.locator("#workspace-nav-toggle").click().await?;
    expect(&organization).to_be_visible().await?;
    organization.select_option(&[&t.org]).await?;
    expect(&organization).to_have_value(&t.org).await?;
    page.locator("#workspace-nav-close").click().await?;
    page.locator("#library-filters-toggle").click().await?;
    expect(&category).to_be_visible().await?;
    category.select_option(&["Reports"]).await?;
    expect(&organization).to_have_value(t.org.as_str()).await?;
    expect(&category).to_have_value("Reports").await
}

async fn organization_scopes_categories(t: Ctx) -> Result<(), Error> {
    let key = t.publisher_key().await?;
    let page = t.page().await?;
    let org = &t.org;
    let destination = org.replacen("pwtest-", "pwcat-", 1);
    let title = format!("PW Category move {org}");
    let created = t
        .api(
            "POST",
            "/settings/orgs",
            Some(json!({"name": destination, "label": "Playwright category destination"})),
        )
        .await?;
    assert!([200, 201].contains(&created.status), "{}", created.status);
    t.api(
        "POST",
        &format!("/settings/orgs/{org}/categories"),
        Some(json!({"name": "Source only"})),
    )
    .await?;
    t.api(
        "POST",
        &format!("/settings/orgs/{destination}/categories"),
        Some(json!({"name": "Destination only"})),
    )
    .await?;
    t.publish(
        &key,
        &title,
        "<!doctype html><h1>move</h1>",
        Some("Source only"),
    )
    .await?;
    page.goto("/").await?;

    let organization = page.get_by_label("Filter by organization");
    let filter_category = page
        .locator("#library-controls")
        .get_by_label("Filter by category");
    organization.select_option(&[&destination]).await?;
    page.locator("#library-filters-toggle").click().await?;
    expect(&filter_category.locator("option"))
        .to_have_texts(&["All categories", "Destination only (0)", "+ Category"])
        .await?;
    filter_category
        .select_option(&["__create_category__"])
        .await?;
    page.locator("#category-dialog")
        .get_by_label("Category name")
        .fill("Filter created")
        .await?;
    page.locator("#category-dialog")
        .get_by_role(Role::new("button").name("Create category"))
        .click()
        .await?;
    expect(&filter_category.locator(r#"option[value="Filter created"]"#))
        .to_have_text("Filter created (0)")
        .await?;

    organization.select_option(&[org]).await?;
    let card = page.locator(".card").filter_has_text(&title);
    card.get_by_role(Role::new("button").name(format!("More actions for {title}")))
        .click()
        .await?;
    card.get_by_label(format!("Move {title} to another organization"))
        .select_option(&[&destination])
        .await?;
    let card_category = card.get_by_label(format!("Change category for {title}"));
    expect(&card_category.locator("option"))
        .to_have_texts(&[
            "Uncategorized",
            "Destination only",
            "Filter created",
            "+ Category",
        ])
        .await?;
    card_category
        .select_option(&["__create_category__"])
        .await?;
    page.locator("#category-dialog")
        .get_by_label("Category name")
        .fill("Move created")
        .await?;
    page.locator("#category-dialog")
        .get_by_role(Role::new("button").name("Create category"))
        .click()
        .await?;
    expect(&card_category).to_have_value("Move created").await?;
    expect(&card.locator(".move-question"))
        .to_contain_text(format!("to {destination} in Move created"))
        .await?;
    card.get_by_role(Role::new("button").exact_name("Move"))
        .click()
        .await?;
    expect(
        &page
            .locator(&format!(r#".card[data-org="{destination}"]"#))
            .filter_has_text(&title),
    )
    .to_contain_text("Move created")
    .await
}

async fn back_link_restores_scroll(t: Ctx) -> Result<(), Error> {
    let key = t.publisher_key().await?;
    let page = t.page().await?;
    let title = format!("PW Return {}", t.org);
    let titles: Vec<String> = (0..4).map(|index| format!("{title} {index}")).collect();
    let html: Vec<String> = (0..4)
        .map(|index| format!("<!doctype html><h1>{index}</h1>"))
        .collect();
    // Published concurrently, as `Promise.all` did.
    let (zero, one, two, three) = tokio::join!(
        t.publish(&key, &titles[0], &html[0], None),
        t.publish(&key, &titles[1], &html[1], None),
        t.publish(&key, &titles[2], &html[2], None),
        t.publish(&key, &titles[3], &html[3], None),
    );
    for published in [zero, one, two, three] {
        published?;
    }
    page.set_viewport(900, 320, 1.0).await?;
    page.goto("/").await?;
    expect(&page.get_by_text(format!("{title} 0")))
        .to_be_visible()
        .await?;
    page.evaluate("window.scrollTo(0, 280)").await?;
    let before = page.evaluate("window.scrollY").await?;

    let open = page
        .locator(".card")
        .filter_has_text(format!("{title} 0"))
        .get_by_role(Role::new("link").exact_name(&format!("{title} 0")));
    let viewer_href = open.get_attribute("href").await?.unwrap_or_default();
    open.click().await?;
    expect(&page.locator(".vhome")).to_be_visible().await?;
    page.locator(".vhome").click().await?;
    expect(&page.locator(".collection-tools"))
        .to_be_visible()
        .await?;
    page.wait_for_function("(expected) => window.scrollY >= expected - 4", &[before])
        .await?;

    open.click().await?;
    expect(&page.locator(".vhome")).to_be_visible().await?;
    page.go_back().await?;
    expect(&page.locator(".collection-tools"))
        .to_be_visible()
        .await?;
    assert_eq!(
        page.evaluate(r#"sessionStorage.getItem("artifact-library-return")"#)
            .await?,
        Value::Null
    );

    page.goto(&viewer_href).await?;
    page.locator(".vhome").click().await?;
    expect(&page.locator(".collection-tools"))
        .to_be_visible()
        .await?;
    assert_eq!(page.evaluate("window.scrollY").await?, json!(0));
    Ok(())
}

async fn scoped_results(t: Ctx) -> Result<(), Error> {
    let key = t.publisher_key().await?;
    let hot = t
        .publish(
            &key,
            "Rail fixture Hot",
            "<h1>Hot</h1>",
            Some("Rail reports"),
        )
        .await?;
    let cold = t
        .publish(
            &key,
            "Rail fixture Cold",
            "<h1>Cold</h1>",
            Some("Rail reports"),
        )
        .await?;
    let hot = hot["id"].as_str().expect("hot artifact ID");
    let cold = cold["id"].as_str().expect("cold artifact ID");
    let email = format!("gallery-views-{}@example.test", now_millis());
    let member = t
        .api(
            "POST",
            &format!("/settings/orgs/{}/emails", t.org),
            Some(json!({"email": email})),
        )
        .await?;
    assert!(member.ok(), "{}", member.status);
    let viewer = t.request_as(&Identity::email(&email));
    for (id, views) in [(hot, 10), (cold, 2)] {
        for _ in 0..views {
            assert_eq!(viewer.get(&format!("/{id}")).await?.status, 200);
        }
    }

    let created = t
        .api(
            "POST",
            "/collections",
            Some(json!({
                "org": t.org, "name": "Regional operations", "artifactIds": [hot]
            })),
        )
        .await?;
    assert!(created.ok(), "{}", created.status);
    let folder = created.json();
    let folder = folder["id"].as_str().expect("folder ID");
    let vote = t
        .api(
            "POST",
            &format!("/{hot}/react"),
            Some(json!({"favorite": false, "vote": -1})),
        )
        .await?;
    assert!(vote.ok(), "{}", vote.status);
    let base = format!(
        "/?org={}&q=Rail+fixture&category=Rail+reports&sort=views",
        encode_component(&t.org)
    );
    let page = t.page().await?;
    page.goto(&base).await?;
    let results = page.locator("#artifact-grid > article:visible");
    expect(&results.locator(".card-title"))
        .to_have_texts(&["Rail fixture Hot", "Rail fixture Cold"])
        .await?;
    expect(&results.first())
        .to_have_attribute("data-views", "10")
        .await?;
    expect(&results.first().locator(".card-review"))
        .to_have_attribute("href", &format!("/{hot}?panel=feedback"))
        .await?;
    let save_layout = page.wait_for_response(|response| {
        response.url.ends_with("/gallery/preferences") && response.request.method == "PUT"
    });
    page.locator(r#".layout-toggle [data-layout="list"]"#)
        .click()
        .await?;
    assert_eq!(save_layout.await?.status, 200);
    expect(&results.first().locator(".facts"))
        .to_contain_text("10 views")
        .await?;
    expect(&results.first().locator(".card-history"))
        .to_have_attribute("href", &format!("/{hot}?panel=history"))
        .await?;

    let before = page
        .locator(r#"[data-library-total="all"]"#)
        .text_content()
        .await?;
    page.goto(&format!(
        "/?org={}&q=Regional+operations&category=Rail+reports&collection={folder}",
        encode_component(&t.org)
    ))
    .await?;
    expect(&results.locator(".card-title"))
        .to_have_texts(&["Rail fixture Hot"])
        .await?;
    expect(&page.locator("#artifact-grid"))
        .to_have_attribute("data-layout", "list")
        .await?;
    expect(&page.locator("#page-title"))
        .to_have_text("Regional operations")
        .await?;
    expect(&page.locator("#count .sr-only"))
        .to_have_text("1 of 1 shown")
        .await?;
    expect(&page.locator("#count [aria-hidden='true']"))
        .to_have_text("1")
        .await?;
    page.get_by_role(Role::new("button").name("Remove Search:"))
        .click()
        .await?;
    expect(&page.locator("#page-title"))
        .to_have_text("Regional operations")
        .await?;
    page.get_by_role(Role::new("button").name("Remove Category:"))
        .click()
        .await?;
    expect(&results.locator(".card-title"))
        .to_have_texts(&["Rail fixture Hot"])
        .await?;
    assert_eq!(
        page.locator(r#"[data-library-total="all"]"#)
            .text_content()
            .await?,
        before
    );

    let favorite = page.locator(&format!(
        r#"#artifact-grid > [data-id="{hot}"] [data-action=favorite]"#
    ));
    let favorites = page.locator(r#"[data-library-total="favorites"]"#);
    let prior = favorites
        .text_content()
        .await?
        .expect("favorites count")
        .parse::<usize>()
        .expect("numeric favorites count");
    favorite.click().await?;
    expect(&favorites)
        .to_have_text(&(prior + 1).to_string())
        .await?;
    page.locator(r#"[data-filter-view="favorites"]"#)
        .click()
        .await?;
    assert!(!page.url().contains("collection="));
    expect(&page.locator("#page-title"))
        .to_have_text("Favorites")
        .await?;
    expect(&page.locator(r#"[data-filter-view="favorites"]"#))
        .to_have_attribute("aria-current", "page")
        .await?;
    favorite.click().await?;
    expect(&favorites).to_have_text(&prior.to_string()).await?;

    page.locator(r#"[data-filter-view="uncollected"]"#)
        .click()
        .await?;
    expect(&page.locator("#page-title"))
        .to_have_text("Unfiled")
        .await?;
    expect(&page.locator(&format!(r#"#artifact-grid > [data-id="{hot}"]"#)))
        .to_be_hidden()
        .await?;
    expect(&page.locator(&format!(r#"#artifact-grid > [data-id="{cold}"]"#)))
        .to_be_visible()
        .await?;
    page.locator(r#"[data-ui="nav-artifacts"]"#).click().await?;
    assert!(!page.url().contains("collectionStatus="));

    let save_layout = page.wait_for_response(|response| {
        response.url.ends_with("/gallery/preferences") && response.request.method == "PUT"
    });
    page.locator(r#".layout-toggle [data-layout="grid"]"#)
        .click()
        .await?;
    assert_eq!(save_layout.await?.status, 200);
    page.goto(&format!("{base}&libraryView=sheets")).await?;
    expect(&page.locator("#collection-surface"))
        .to_have_attribute("data-view", "sheets")
        .await
}

async fn panel_navigation(t: Ctx) -> Result<(), Error> {
    let key = t.publisher_key().await?;
    let artifact = t
        .publish(
            &key,
            "Panel link fixture",
            "<h1>Panel fixture</h1>",
            Some("Panels"),
        )
        .await?;
    let id = artifact["id"].as_str().expect("artifact ID");
    let vote = t
        .api(
            "POST",
            &format!("/{id}/react"),
            Some(json!({"favorite": false, "vote": -1})),
        )
        .await?;
    assert!(vote.ok(), "{}", vote.status);
    let page = t.page().await?;
    page.goto(&format!(
        "/?org={}&view=review&q=Panel+link+fixture",
        encode_component(&t.org)
    ))
    .await?;
    let card = page.locator(&format!(r#"#artifact-grid > [data-id="{id}"]"#));
    card.locator(".card-review").press("Enter").await?;
    expect(&page.locator("#inspector-feedback"))
        .to_be_visible()
        .await?;
    page.locator(".vhome").click().await?;
    expect(&page.get_by_role("searchbox"))
        .to_have_value("Panel link fixture")
        .await?;
    expect(&page.locator("#page-title"))
        .to_have_text("Needs review")
        .await?;
    card.locator("[data-action=more]").click().await?;
    card.get_by_role(Role::new("link").name("History · v1"))
        .click()
        .await?;
    expect(&page.locator(".vhist-item.current"))
        .to_contain_text("v1")
        .await
}

async fn library_evidence(t: Ctx) -> Result<(), Error> {
    let evidence = std::env::var_os("ARTIFACT_UI_EVIDENCE")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from);
    let key = t.publisher_key().await?;
    let page = t.page().await?;
    let other_org = format!("{}-archive", t.org);
    let created = t
        .api(
            "POST",
            "/settings/orgs",
            Some(json!({
                "name": other_org, "label": "Archive organization"
            })),
        )
        .await?;
    assert!(created.ok(), "{}", created.status);
    let fixtures = [
        (
            "Service health dashboard",
            "Operations",
            "#24394d",
            "Healthy · 12 services online",
        ),
        (
            "Field operations guide",
            "Guides",
            "#635042",
            "Before the visit · Prepare the handoff",
        ),
        (
            "Budget and usage review",
            "Reports",
            "#28564b",
            "December forecast · Cost by service",
        ),
    ];
    for (title, category, color, subtitle) in fixtures {
        let html = format!(
            r#"<!doctype html><html lang="en"><meta charset="utf-8"><title>{title}</title>
        <style>
          body {{ margin:0; background:#f7f4ec; color:#24313a; font:30px system-ui }}
          header {{ background:{color}; color:white; padding:56px 64px }}
          h1 {{ font:600 65px Georgia; margin:12px 0 }}
          main {{ padding:38px 64px }} section {{ display:flex; gap:18px }}
          article {{ flex:1; min-height:100px; padding:26px; background:white; border-radius:14px }}
        </style><header>{category}<h1>{title}</h1></header>
        <main><h2>{subtitle}</h2><section><article>Overview</article><article>Current activity</article><article>Next steps</article></section></main>
        </html>"#
        );
        let artifact = t.publish(&key, title, &html, Some(category)).await?;
        let id = artifact["id"].as_str().expect("fixture ID");
        if category != "Reports" {
            let reaction = t.api("POST", &format!("/{id}/react"), Some(json!({
                "favorite": category == "Guides", "vote": if category == "Operations" { -1 } else { 0 }
            }))).await?;
            assert!(reaction.ok(), "{}", reaction.status);
        }
        if evidence.is_some() {
            // The e2e server disables the renderer. Capture the published fixture's HTML locally
            // to supply its cover bytes for the visual comparison only.
            page.set_viewport(1200, 750, 1.0).await?;
            page.set_content(&html).await?;
            let png = page.screenshot().await?;
            page.route(&format!("{}/thumbnails/{id}?", t.base_url()), move |_| {
                Response::ok("image/png", png.clone())
            })
            .await?;
        }
    }

    let library = format!("/?org={}", encode_component(&t.org));
    page.goto(&library).await?;
    for theme in ["light", "dark"] {
        page.evaluate(&format!(
            "localStorage.setItem('artifact-theme', '{theme}')"
        ))
        .await?;
        for (width, height) in [(320, 844), (1440, 920), (390, 844)] {
            page.set_viewport(width, height, 1.0).await?;
            page.goto(&library).await?;
            expect(&page.get_by_role("searchbox"))
                .to_be_visible()
                .await?;
            let root = page.locator("html");
            expect(&root).to_have_attribute("data-theme", theme).await?;
            expect(
                &page
                    .locator(".card-title")
                    .get_by_text("Service health dashboard"),
            )
            .to_be_visible()
            .await?;
            check_library_width(&page).await?;
            check_toolbar_row(&page).await?;
            let org = page.locator("#org-filter");
            expect(&page.locator("#org-filter"))
                .to_have_count(1)
                .await?;
            expect(&org).to_have_value(&t.org).await?;
            expect(&page.locator("#library-active-filters"))
                .to_be_hidden()
                .await?;
            if let Some(dir) = evidence.as_ref().filter(|_| width != 320) {
                page.mouse().move_to(1.0, 1.0, 1).await?;
                page.evaluate(r#"(async () => {
                    await document.fonts.ready;
                    await Promise.all(Array.from(document.querySelectorAll('#artifact-grid .pv'), image => image.decode()));
                    await Promise.all(document.getAnimations().filter(animation =>
                      animation.effect.getTiming().iterations === 1
                    ).map(animation => animation.finished.catch(() => {})));
                    return true;
                })()"#).await?;
                capture_library(&page, dir, &format!("library-{width}-{theme}.png")).await?;
            }
            if width <= 390 {
                let drawer = page.locator("#workspace-drawer");
                let nav = page.locator("#workspace-nav-toggle");
                nav.click().await?;
                let all_artifacts = drawer.locator("[data-ui=nav-artifacts]");
                expect(&all_artifacts).to_be_visible().await?;
                expect(&drawer.locator("#workspace-nav-close"))
                    .to_be_focused()
                    .await?;
                check_library_width(&page).await?;
                if let Some(dir) = evidence.as_ref().filter(|_| width == 390) {
                    capture_library(&page, dir, &format!("library-drawer-{width}-{theme}.png"))
                        .await?;
                }
                for selector in [
                    "[data-ui=nav-starters]",
                    "[data-ui=nav-administration]",
                    "#org-filter",
                    "[data-ui=nav-artifacts]",
                ] {
                    page.keyboard().press("Tab").await?;
                    expect(&drawer.locator(selector)).to_be_focused().await?;
                }
                page.keyboard().press("Shift+Tab").await?;
                expect(&org).to_be_focused().await?;
                org.select_option(&[&other_org]).await?;
                expect(&page.locator("[data-library-total=all]"))
                    .to_have_text("0")
                    .await?;
                if width == 390 {
                    page.set_viewport(1440, 920, 1.0).await?;
                    expect(&drawer).to_be_hidden().await?;
                    expect(&page.locator("#workspace-rail #org-filter"))
                        .to_be_focused()
                        .await?;
                    expect(&org).to_have_value(&other_org).await?;
                    expect(&page.locator("#workspace-rail nav > :first-child #org-filter"))
                        .to_have_count(1)
                        .await?;
                    page.set_viewport(width, height, 1.0).await?;
                    nav.click().await?;
                }
                org.press("Home").await?;
                expect(&drawer).to_be_hidden().await?;
                expect(&org).to_have_value("all").await?;
                expect(&nav).to_be_focused().await?;
                page.locator("#library-filters-toggle").click().await?;
                expect(&page.get_by_label("Filter by category"))
                    .to_be_visible()
                    .await?;
                check_library_width(&page).await?;
                page.keyboard().press("Escape").await?;
                let view = page.locator("#library-view-toggle");
                view.click().await?;
                let create = page.get_by_role(Role::new("button").exact_name("New folder"));
                expect(&create).to_be_visible().await?;
                check_library_width(&page).await?;
                create.click().await?;
                let dialog = page.locator(".collection-create-dialog");
                expect(&dialog).to_be_visible().await?;
                dialog
                    .get_by_role(Role::new("button").exact_name("Cancel"))
                    .click()
                    .await?;
                expect(&create).to_be_focused().await?;
            }
        }
    }
    page.set_viewport(320, 844, 1.0).await?;
    page.command(
        "Emulation.setScriptExecutionDisabled",
        json!({"value": true}),
    )
    .await?;
    page.goto(&library).await?;
    let document = page.command("DOM.getDocument", json!({})).await?;
    let link = page.command(
        "DOM.querySelector",
        json!({"nodeId": document["root"]["nodeId"], "selector": "#workspace-rail a[data-ui=nav-starters]"}),
    ).await?;
    let layout = page
        .command("DOM.getBoxModel", json!({"nodeId": link["nodeId"]}))
        .await?;
    assert!(
        layout["model"]["width"]
            .as_u64()
            .is_some_and(|width| width > 0)
    );
    Ok(())
}

async fn check_toolbar_row(page: &Page) -> Result<(), Error> {
    let toolbar = page.locator(".collection-tools");
    let bounds = toolbar.bounding_box().await?.expect("visible toolbar");
    for selector in [
        "#library-filters-toggle",
        "#sort",
        "[data-layout=grid]",
        "[data-layout=list]",
        "#library-view-toggle",
    ] {
        let control = toolbar
            .locator(selector)
            .bounding_box()
            .await?
            .expect(selector);
        assert!(
            control.x >= bounds.x && control.x + control.width <= bounds.x + bounds.width + 1.0,
            "{selector} is outside the toolbar: {control:?}, {bounds:?}"
        );
        assert!(
            (control.y + control.height / 2.0 - bounds.y - bounds.height / 2.0).abs() <= 1.0,
            "{selector} is on a different row: {control:?}, {bounds:?}"
        );
    }
    let sort_labels = page.evaluate(r#"(() => {
      const sort = document.getElementById('sort');
      const style = getComputedStyle(sort);
      const context = document.createElement('canvas').getContext('2d');
      context.font = `${style.fontWeight} ${style.fontSize} ${style.fontFamily}`;
      const available = sort.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight);
      return Array.from(sort.options, option => ({
        label: option.text, width: context.measureText(option.text).width, available
      }));
    })()"#).await?;
    for option in sort_labels.as_array().expect("sort labels") {
        assert!(
            option["width"].as_f64().unwrap() <= option["available"].as_f64().unwrap() + 1.0,
            "clipped sort option: {option}"
        );
    }
    Ok(())
}

async fn capture_library(page: &Page, directory: &Path, name: &str) -> Result<(), Error> {
    let path = directory.join(name);
    let png = page.screenshot().await?;
    std::fs::create_dir_all(directory)
        .and_then(|()| std::fs::write(&path, png))
        .map_err(|error| Error::Protocol(format!("{}: {error}", path.display())))
}

async fn check_library_width(page: &Page) -> Result<(), Error> {
    let widths = page
        .evaluate(
            r#"Array.from(document.querySelectorAll(
        "html, .library-main, .workspace-drawer[open], .workspace-header-content"
      ), node => [node.clientWidth, node.scrollWidth])"#,
        )
        .await?;
    if widths
        .as_array()
        .expect("viewport widths")
        .iter()
        .any(|pair| {
            pair[1].as_u64().expect("scroll width") > pair[0].as_u64().expect("client width") + 1
        })
    {
        let overflowing = page.evaluate(r#"(() => {
            const main = document.querySelector('.library-main');
            const right = main.getBoundingClientRect().right;
            return Array.from(main.querySelectorAll('*'))
                .filter(node => node.getBoundingClientRect().right > right + 1)
                .slice(0, 16).map(node => node.tagName + '#' + node.id + '.' + node.getAttribute('class'));
        })()"#).await?;
        return Err(Error::Assertion(format!(
            "Gallery widths {widths}, overflowing children {overflowing}"
        )));
    }
    Ok(())
}
