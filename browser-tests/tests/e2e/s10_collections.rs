// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Neil Blackman
//! `collection organization`, from `playwright/tests/10-collections.spec.mjs`: folder API
//! memberships, the shared library toolbar, saved preferences, the Reel Shelf, ribbons, contact
//! sheets and the folder view.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use browser_tests::e2e::{Case, Ctx, encode_component};
use browser_tests::{
    Error, Page, Response, Role, WaitState, e2e_case, expect, poll, poll_with_timeout, regex,
};
use serde_json::{Value, json};

const SPEC: &str = "10-collections";

pub fn cases() -> Vec<Case> {
    vec![
        e2e_case!(
            SPEC,
            "creates a folder, adds multiple artifacts atomically, and removes a membership",
            creates_adds_and_removes
        ),
        e2e_case!(
            SPEC,
            "uses the shared toolbar to switch views and preserves the selected organization",
            toolbar_switches_views
        ),
        e2e_case!(
            SPEC,
            "keeps bulk selection actions visible in folder previews and carries selection into a new folder",
            folder_preview_bulk_selection
        ),
        e2e_case!(
            SPEC,
            "restores the active presentation and exact library URL after a preference write failure",
            preference_write_failure
        ),
        e2e_case!(
            SPEC,
            "recovers from an initial folder projection failure with Retry",
            projection_retry
        ),
        e2e_case!(
            SPEC,
            "supports keyboard reel preview, pinning, paging, and action picker",
            keyboard_reel
        ),
        e2e_case!(
            SPEC,
            "repositions the temporary reel around the shelf and dismisses on a second click",
            reel_placement
        ),
        e2e_case!(
            SPEC,
            "collapses and reorders ribbons with persisted preferences",
            ribbons_collapse_and_reorder
        ),
        e2e_case!(
            SPEC,
            "conceals unknown and foreign collection targets",
            conceals_unknown_targets
        ),
        e2e_case!(
            SPEC,
            "creates a folder from the artifact folder picker and keeps the artifact reference",
            picker_creates_folder
        ),
        e2e_case!(
            SPEC,
            "reaches every member through mobile reel paging and preserves an explicit cover",
            mobile_reel_paging
        ),
        e2e_case!(
            SPEC,
            "uses distinct contact sheet compositions for one through four previews",
            sheet_compositions
        ),
        e2e_case!(
            SPEC,
            "dragging an artifact onto a folder adds a reference without copying the artifact",
            drag_adds_reference
        ),
        e2e_case!(
            SPEC,
            "favorite state stays synchronized between the canonical card and reel preview",
            favorite_synchronized
        ),
        e2e_case!(
            SPEC,
            "opens a folder into its focused artifact view and returns to the collection shelf",
            open_folder_and_return
        ),
        e2e_case!(
            SPEC,
            "folder rail keeps stable counts, query scope, refresh, and Back",
            rail_navigation
        ),
        e2e_case!(
            SPEC,
            "folder rail clears during organization switching and recovers from a deleted selection",
            rail_organization_and_delete
        ),
        e2e_case!(
            SPEC,
            "folder rail fits 320px and captures desktop and phone comparisons",
            rail_evidence
        ),
    ]
}

fn html(title: &str) -> String {
    format!(
        "<!doctype html><meta name=\"viewport\" content=\"width=device-width\"><main><h1>{title}</h1><p>Collection QA artifact.</p></main>"
    )
}

fn id_of(value: &Value) -> String {
    value["id"].as_str().unwrap_or("").to_owned()
}

/// The strings of a JSON array (empty when it is not one).
fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

/// `collections.find((row) => row.id === id)?.artifactIds`.
fn member_ids(projection: &Value, id: &str) -> Option<Vec<String>> {
    projection["collections"]
        .as_array()?
        .iter()
        .find(|row| row["id"] == json!(id))
        .map(|row| strings(&row["artifactIds"]))
}

/// The `beforeEach` hook: reset the run organization's library preferences.
async fn before_each(t: &Ctx) -> Result<(), Error> {
    let org = t.org.clone();
    t.api(
        "PUT",
        &format!("/gallery/preferences?org={}", encode_component(&org)),
        Some(json!({
            "view": "reel",
            "previewSize": "compact",
            "artifactLayout": "grid",
            "collectionOrderByOrg": {org.clone(): []},
            "collapsedCollectionIdsByOrg": {org: []},
        })),
    )
    .await?;
    Ok(())
}

/// `makeArtifacts`: Alpha (UI/UX) and Beta (Research); returns their ids.
async fn make_artifacts(t: &Ctx, key: &str) -> Result<(String, String), Error> {
    let alpha = t
        .publish(key, "Collection QA Alpha", &html("Alpha"), Some("UI/UX"))
        .await?;
    let beta = t
        .publish(key, "Collection QA Beta", &html("Beta"), Some("Research"))
        .await?;
    Ok((id_of(&alpha), id_of(&beta)))
}

/// `makeMany`: `count` artifacts in UI/UX; returns their ids.
async fn make_many(t: &Ctx, key: &str, count: usize) -> Result<Vec<String>, Error> {
    let mut ids = Vec::new();
    for index in 1..=count {
        let artifact = t
            .publish(
                key,
                &format!("Collection QA {index}"),
                &html(&format!("Artifact {index}")),
                Some("UI/UX"),
            )
            .await?;
        ids.push(id_of(&artifact));
    }
    Ok(ids)
}

/// `POST /collections`; returns the response.
async fn create_collection(
    t: &Ctx,
    body: Value,
) -> Result<browser_tests::http::HttpResponse, Error> {
    t.api("POST", "/collections", Some(body)).await
}

/// `getProjection`.
async fn get_projection(t: &Ctx) -> Result<Value, Error> {
    let response = t
        .api(
            "GET",
            &format!(
                "/collections?org={}&include=projection",
                encode_component(&t.org)
            ),
            None,
        )
        .await?;
    assert!(response.ok(), "{} {}", response.status, response.text());
    Ok(response.json())
}

/// The run organization's saved library preferences.
async fn preferences(t: &Ctx) -> Result<Value, Error> {
    Ok(t.api(
        "GET",
        &format!("/gallery/preferences?org={}", encode_component(&t.org)),
        None,
    )
    .await?
    .json())
}

fn library(view: &str, org: &str) -> String {
    format!("/?libraryView={view}&org={}", encode_component(org))
}

/// On small screens the same organization selector moves into the navigation drawer.
async fn select_org(page: &Page, org: &str) -> Result<(), Error> {
    let filter = page.locator("#org-filter");
    let drawer = page.locator("#workspace-drawer");
    if !filter.is_visible().await? && !drawer.is_visible().await? {
        page.locator("#workspace-nav-toggle").click().await?;
    }
    filter.select_option(&[org]).await?;
    expect(&filter).to_have_value(org).await?;
    if drawer.is_visible().await? {
        page.locator("#workspace-nav-close").click().await?;
    }
    Ok(())
}

/// View-menu folder choices open the Folders page. Once there, use its page-level view tabs.
async fn view_button(page: &Page, view: &str) -> Result<(), Error> {
    if view != "all" && page.locator("#folders-page").is_visible().await? {
        page.locator(&format!("#folders-page [data-folder-view='{view}']"))
            .click()
            .await?;
        return Ok(());
    }
    let button = page.locator(&format!("[data-library-view='{view}']"));
    let opened = !button.is_visible().await?;
    if opened {
        page.locator("#library-view-toggle").click().await?;
    }
    button.click().await?;
    if opened && !page.locator("#folders-page").is_visible().await? {
        page.keyboard().press("Escape").await?;
    }
    Ok(())
}

async fn sleep_ms(ms: u64) {
    tokio::time::sleep(Duration::from_millis(ms)).await;
}

/// `new URL(url).searchParams.has(name)`.
fn has_query_param(url: &str, name: &str) -> bool {
    let without_fragment = url.split('#').next().unwrap_or("");
    let Some((_, query)) = without_fragment.split_once('?') else {
        return false;
    };
    query
        .split('&')
        .any(|pair| pair.split('=').next() == Some(name))
}

async fn creates_adds_and_removes(t: Ctx) -> Result<(), Error> {
    before_each(&t).await?;
    let key = t.publisher_key().await?;
    let (alpha, beta) = make_artifacts(&t, &key).await?;
    let created = create_collection(
        &t,
        json!({"org": t.org, "name": "QA collection", "artifactIds": [alpha]}),
    )
    .await?;
    assert_eq!(created.status, 201, "{}", created.text());
    let collection = created.json();
    assert!(
        strings(&collection["artifactIds"]).contains(&alpha),
        "{collection}"
    );
    let collection_id = id_of(&collection);
    let memberships = format!(
        "/collections/{collection_id}/memberships?org={}",
        encode_component(&t.org)
    );
    let add = t
        .api(
            "POST",
            &memberships,
            Some(json!({"artifactIds": [alpha, beta]})),
        )
        .await?;
    assert!(add.ok(), "{} {}", add.status, add.text());
    assert!(
        strings(&add.json()["added"]).contains(&beta),
        "{}",
        add.text()
    );
    let invalid = t
        .api(
            "POST",
            &memberships,
            Some(json!({"artifactIds": [beta, "missing-artifact"]})),
        )
        .await?;
    assert_eq!(invalid.status, 404, "{}", invalid.text());
    let members = member_ids(&get_projection(&t).await?, &collection_id)
        .expect("the collection is in the projection");
    assert!(
        members.contains(&alpha) && members.contains(&beta),
        "{members:?}"
    );
    let remove = t
        .api(
            "DELETE",
            &memberships,
            Some(json!({"artifactIds": [alpha]})),
        )
        .await?;
    assert!(remove.ok(), "{} {}", remove.status, remove.text());
    let members = member_ids(&get_projection(&t).await?, &collection_id)
        .expect("the collection is in the projection");
    assert!(!members.contains(&alpha), "{members:?}");
    Ok(())
}

async fn toolbar_switches_views(t: Ctx) -> Result<(), Error> {
    before_each(&t).await?;
    let key = t.publisher_key().await?;
    let page = t.page().await?;
    let (alpha, _) = make_artifacts(&t, &key).await?;
    let created = create_collection(
        &t,
        json!({"org": t.org, "name": "View QA", "artifactIds": [alpha]}),
    )
    .await?;
    assert!(created.ok(), "{} {}", created.status, created.text());
    let collection_id = id_of(&created.json());
    page.goto(&library("reel", &t.org)).await?;
    select_org(&page, &t.org).await?;
    expect(&page.locator("#org-filter"))
        .to_have_value(t.org.as_str())
        .await?;
    for (view, surface) in [
        ("reel", ".collection-grid"),
        ("sheets", ".collection-sheet"),
        ("ribbons", ".collection-ribbons"),
    ] {
        view_button(&page, view).await?;
        expect(&page.locator(&format!("[data-library-view='{view}']")))
            .to_have_attribute("aria-pressed", "true")
            .await?;
        expect(&page.locator(surface)).to_be_visible().await?;
    }
    poll(
        "the saved library view",
        || async { Ok(preferences(&t).await?["view"].clone()) },
        |view| *view == "ribbons",
    )
    .await?;
    for scope in [
        format!("collection={collection_id}"),
        "collectionStatus=uncollected".to_owned(),
    ] {
        page.goto(&format!(
            "/?browse=1&org={}&view=favorites&q=Juniper&{scope}",
            encode_component(&t.org)
        ))
        .await?;
        page.locator("#workspace-nav [data-gallery-folders]")
            .click()
            .await?;
        let return_url = page
            .locator("#folders-page .inbox-back")
            .get_attribute("href")
            .await?
            .expect("folder return link");
        assert!(return_url.contains(&scope), "{scope}: {return_url}");
        assert!(return_url.contains("q=Juniper"), "{return_url}");
    }
    Ok(())
}

async fn folder_preview_bulk_selection(t: Ctx) -> Result<(), Error> {
    before_each(&t).await?;
    let key = t.publisher_key().await?;
    let page = t.page().await?;
    let artifact = t
        .publish(
            &key,
            "Folder preview selection QA",
            &html("Folder preview selection"),
            Some("UI/UX"),
        )
        .await?;
    let artifact_id = id_of(&artifact);
    let collection = create_collection(
        &t,
        json!({
            "org": t.org,
            "name": "Folder preview selection source",
            "artifactIds": [artifact_id],
        }),
    )
    .await?;
    assert!(
        collection.ok(),
        "{} {}",
        collection.status,
        collection.text()
    );

    page.goto(&format!(
        "/?browse=1&folders=1&org={}&libraryView=reel",
        encode_component(&t.org)
    ))
    .await?;

    for view in ["reel", "ribbons"] {
        if view == "reel" {
            page.locator("[data-collection-peek]")
                .filter_has_text("Folder preview selection source")
                .press("Enter")
                .await?;
        } else {
            page.locator("#folders-page [data-folder-view='ribbons']")
                .click()
                .await?;
        }

        let checkbox = page.locator(&format!(
            "#collection-surface [data-collection-select='{artifact_id}']"
        ));
        expect(&checkbox).to_be_visible().await?;
        assert_eq!(
            page.evaluate("getComputedStyle(document.querySelector('#collection-surface .facts > span'), '::before').content").await?,
            json!("none"),
            "folder cards must not prefix file size with an author label"
        );
        checkbox.check().await?;
        let selection = page.locator("#collection-selection");
        expect(&selection).to_be_visible().await?;
        expect(&selection).to_contain_text("1 selected").await?;
        expect(&selection.locator("[data-bulk-collect]"))
            .to_be_visible()
            .await?;
        expect(&selection.locator("[data-bulk-clear]"))
            .to_be_visible()
            .await?;

        selection.locator("[data-bulk-clear]").click().await?;
        expect(&checkbox).not().to_be_checked().await?;
        expect(&selection).to_be_hidden().await?;

        checkbox.check().await?;
        selection.locator("[data-bulk-collect]").click().await?;
        let picker = page.locator(".collection-picker-dialog");
        expect(&picker).to_be_visible().await?;
        picker.locator("[data-picker-new]").click().await?;
        let editor = page.locator(".collection-create-dialog");
        expect(&editor).to_be_visible().await?;
        expect(&editor.locator(".collection-preview-face span"))
            .to_contain_text("1 artifact")
            .await?;
        editor
            .locator("[data-dialog-close]")
            .first()
            .click()
            .await?;
        expect(&picker).to_be_visible().await?;
        picker
            .locator("[data-dialog-close]")
            .first()
            .click()
            .await?;
        expect(&selection).to_be_visible().await?;
        expect(&selection).to_contain_text("1 selected").await?;
        selection.locator("[data-bulk-clear]").click().await?;
    }
    Ok(())
}

async fn preference_write_failure(t: Ctx) -> Result<(), Error> {
    before_each(&t).await?;
    let key = t.publisher_key().await?;
    let page = t.page().await?;
    let (alpha, _) = make_artifacts(&t, &key).await?;
    let created = create_collection(
        &t,
        json!({"org": t.org, "name": "Preference recovery QA", "artifactIds": [alpha]}),
    )
    .await?;
    assert!(created.ok(), "{} {}", created.status, created.text());
    page.route_glob("**/gallery/preferences*", |route| async move {
        if route.request().method == "PUT" {
            return route
                .fulfill(Response::json(
                    503,
                    &json!({"message": "Preference write blocked for QA"}),
                ))
                .await;
        }
        route.continue_request().await
    })
    .await?;
    for (path, active_view) in [
        (format!("/?org={}", encode_component(&t.org)), "all"),
        (library("all", &t.org), "all"),
        (library("sheets", &t.org), "sheets"),
    ] {
        page.goto(&path).await?;
        expect(&page.locator("#collection-rail-create"))
            .to_be_visible()
            .await?;
        let original_url = page.url();
        view_button(&page, "ribbons").await?;
        expect(&page.locator(".collection-status"))
            .to_contain_text("Preference write blocked for QA")
            .await?;
        expect(&page.locator(&format!("[data-library-view='{active_view}']")))
            .to_have_attribute("aria-pressed", "true")
            .await?;
        assert_eq!(page.url(), original_url);

        page.locator(".layout-toggle [data-layout='list']")
            .click()
            .await?;
        expect(&page.locator(".collection-status"))
            .to_contain_text("Preference write blocked for QA")
            .await?;
        expect(&page.locator("#artifact-grid"))
            .to_have_attribute("data-layout", "grid")
            .await?;
        expect(&page.locator("#collection-surface"))
            .to_have_attribute("data-view", active_view)
            .await?;
        assert_eq!(page.url(), original_url);
    }
    page.unroute("**/gallery/preferences*").await?;
    view_button(&page, "ribbons").await?;
    poll(
        "the saved library view",
        || async { Ok(preferences(&t).await?["view"].clone()) },
        |view| *view == "ribbons",
    )
    .await?;
    Ok(())
}

async fn projection_retry(t: Ctx) -> Result<(), Error> {
    before_each(&t).await?;
    let key = t.publisher_key().await?;
    let page = t.page().await?;
    let (alpha, _) = make_artifacts(&t, &key).await?;
    let created = create_collection(
        &t,
        json!({"org": t.org, "name": "Retry loading QA", "artifactIds": [alpha]}),
    )
    .await?;
    assert!(created.ok(), "{} {}", created.status, created.text());
    let failed = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&failed);
    page.route_glob("**/collections*include=projection*", move |route| {
        let flag = Arc::clone(&flag);
        async move {
            if !flag.load(Ordering::SeqCst) && route.request().method == "GET" {
                flag.store(true, Ordering::SeqCst);
                return route
                    .fulfill(Response::json(
                        503,
                        &json!({"message": "Projection temporarily unavailable"}),
                    ))
                    .await;
            }
            route.continue_request().await
        }
    })
    .await?;
    page.goto(&library("reel", &t.org)).await?;
    expect(&page.locator(".collection-retry"))
        .to_be_visible()
        .await?;
    expect(&page.locator(".collection-status"))
        .to_contain_text("Projection temporarily unavailable")
        .await?;
    page.locator(".collection-retry").click().await?;
    expect(
        &page
            .locator("[data-collection-peek]")
            .filter_has_text("Retry loading QA"),
    )
    .to_be_visible()
    .await?;
    assert!(failed.load(Ordering::SeqCst), "the projection failed once");
    Ok(())
}

async fn keyboard_reel(t: Ctx) -> Result<(), Error> {
    before_each(&t).await?;
    let key = t.publisher_key().await?;
    let page = t.page().await?;
    let (alpha, beta) = make_artifacts(&t, &key).await?;
    let created = create_collection(
        &t,
        json!({"org": t.org, "name": "Interaction QA", "artifactIds": [alpha, beta]}),
    )
    .await?;
    assert!(created.ok(), "{} {}", created.status, created.text());
    page.goto(&library("reel", &t.org)).await?;
    // The URL already selects the organization and reel. Closing the View menu
    // over the shelf can trigger a hover preview during keyboard setup.
    expect(&page.locator("#org-filter"))
        .to_have_value(t.org.as_str())
        .await?;
    expect(&page.locator("[data-library-view='reel']"))
        .to_have_attribute("aria-pressed", "true")
        .await?;
    let folder_id = id_of(&created.json());
    let folder = page.locator(&format!("[data-collection-peek='{folder_id}']"));
    folder.focus().await?;
    expect(&folder).to_be_focused().await?;
    page.keyboard().press("Enter").await?;
    let reel = page.locator(".collection-reel:not([hidden])");
    expect(&reel).to_be_visible().await?;
    expect(&reel)
        .to_have_attribute("aria-label", "Preview reel for Interaction QA")
        .await?;
    expect(&reel).to_have_class(regex("is-pinned", "")).await?;
    expect(&folder).to_be_focused().await?;
    expect(&reel.locator(".collection-reel-card"))
        .to_have_count(2)
        .await?;
    expect(&reel)
        .to_have_attribute("data-placement", "below")
        .await?;
    let card = reel.locator(".collection-reel-card").first();
    card.locator("[data-action='more']").click().await?;
    card.locator(".menu-organize").click().await?;
    expect(&card.locator("[data-collection-folder-picker]"))
        .to_be_visible()
        .await?;
    expect(&card.locator("[data-collection-folder-panel]"))
        .to_be_visible()
        .await?;
    page.keyboard().press("Escape").await
}

async fn reel_placement(t: Ctx) -> Result<(), Error> {
    before_each(&t).await?;
    let key = t.publisher_key().await?;
    let page = t.page().await?;
    let (alpha, _) = make_artifacts(&t, &key).await?;
    let created = create_collection(
        &t,
        json!({"org": t.org, "name": "Placement QA", "artifactIds": [alpha]}),
    )
    .await?;
    assert!(created.ok(), "{} {}", created.status, created.text());
    page.set_viewport(1200, 680, 1.0).await?;
    page.goto(&library("reel", &t.org)).await?;
    select_org(&page, &t.org).await?;
    view_button(&page, "reel").await?;
    let folder = page
        .locator("[data-collection-peek]")
        .filter_has_text("Placement QA");
    folder.hover().await?;
    let reel = page.locator(".collection-reel:not([hidden])");
    expect(&reel).to_be_visible().await?;
    expect(&reel)
        .to_have_attribute("data-placement", regex("above|below", ""))
        .await?;
    page.evaluate(
        "window.scrollTo(0, Math.max(0, window.scrollY + document.querySelector(\"[data-collection-peek]\").getBoundingClientRect().top - 220))",
    )
    .await?;
    sleep_ms(150).await;
    folder.hover().await?;
    expect(&reel)
        .to_have_attribute("data-placement", regex("above|below", ""))
        .await?;
    let placement_after_scroll = reel.get_attribute("data-placement").await?;
    let geometry = reel
        .evaluate(
            "(node) => ({ top: node.getBoundingClientRect().top, bottom: node.getBoundingClientRect().bottom })",
            Value::Null,
        )
        .await?;
    let top = geometry["top"].as_f64().unwrap_or(f64::NAN);
    let bottom = geometry["bottom"].as_f64().unwrap_or(f64::NAN);
    assert!(bottom > top, "{geometry}");
    if placement_after_scroll.as_deref() == Some("below") {
        assert!(top >= 0.0, "{geometry}");
    }
    page.evaluate("window.scrollTo(0, 0)").await?;
    sleep_ms(100).await;
    folder.click().await?;
    folder.click().await?;
    expect(&page.locator(".collection-reel:not([hidden])"))
        .to_have_count(0)
        .await
}

async fn ribbons_collapse_and_reorder(t: Ctx) -> Result<(), Error> {
    before_each(&t).await?;
    let key = t.publisher_key().await?;
    let page = t.page().await?;
    let (alpha, _) = make_artifacts(&t, &key).await?;
    for name in ["Ribbon A", "Ribbon B"] {
        let created = create_collection(
            &t,
            json!({"org": t.org, "name": name, "artifactIds": [alpha]}),
        )
        .await?;
        assert!(created.ok(), "{} {}", created.status, created.text());
    }
    page.goto(&library("reel", &t.org)).await?;
    select_org(&page, &t.org).await?;
    view_button(&page, "ribbons").await?;
    let before_order = strings(
        &page
            .locator("[data-ribbon-id]")
            .evaluate_all(
                "(nodes) => nodes.map((node) => node.dataset.ribbonId)",
                Value::Null,
            )
            .await?,
    );
    let first_before = before_order.first().cloned().unwrap_or_default();
    let ribbon = page.locator("[data-ribbon-id]").first();
    let id = ribbon
        .get_attribute("data-ribbon-id")
        .await?
        .unwrap_or_default();
    let collapse = ribbon.locator("[data-ribbon-collapse]");
    collapse.focus().await?;
    collapse.press("Enter").await?;
    expect(&collapse)
        .to_have_attribute("aria-expanded", "false")
        .await?;
    expect(&ribbon.locator(".collection-ribbon-fan"))
        .to_be_visible()
        .await?;
    ribbon
        .locator("[data-ribbon-drag]")
        .press("ArrowDown")
        .await?;
    poll(
        "the first ribbon id",
        || async {
            page.locator("[data-ribbon-id]")
                .first()
                .get_attribute("data-ribbon-id")
                .await
        },
        |first| first.as_deref() != Some(first_before.as_str()),
    )
    .await?;
    sleep_ms(300).await;
    page.reload().await?;
    select_org(&page, &t.org).await?;
    view_button(&page, "ribbons").await?;
    expect(&page.locator("[data-ribbon-id]").first())
        .not()
        .to_have_attribute("data-ribbon-id", first_before.as_str())
        .await?;
    expect(&page.locator(&format!("[data-ribbon-id='{id}'] [data-ribbon-collapse]")))
        .to_have_attribute("aria-expanded", "false")
        .await?;
    let org = t.org.clone();
    poll(
        "the collapsed ribbon is saved",
        || async {
            let body = preferences(&t).await?;
            let saved = if body["preferences"].is_null() {
                &body
            } else {
                &body["preferences"]
            };
            Ok(strings(&saved["collapsedCollectionIdsByOrg"][&org]).contains(&id))
        },
        |saved| *saved,
    )
    .await?;
    Ok(())
}

async fn conceals_unknown_targets(t: Ctx) -> Result<(), Error> {
    before_each(&t).await?;
    let key = t.publisher_key().await?;
    let (alpha, _) = make_artifacts(&t, &key).await?;
    let created = create_collection(
        &t,
        json!({"org": t.org, "name": "Concealment QA", "artifactIds": [alpha]}),
    )
    .await?;
    let collection = created.json();
    let unknown = t
        .api(
            "GET",
            "/collections?org=unknown-tenant&include=projection",
            None,
        )
        .await?;
    assert_eq!(unknown.status, 404, "{}", unknown.text());
    let foreign = t
        .api(
            "GET",
            &format!("/collections/{}?org=unknown-tenant", id_of(&collection)),
            None,
        )
        .await?;
    assert_eq!(foreign.status, 404, "{}", foreign.text());
    Ok(())
}

async fn picker_creates_folder(t: Ctx) -> Result<(), Error> {
    before_each(&t).await?;
    let key = t.publisher_key().await?;
    let page = t.page().await?;
    let (alpha, _) = make_artifacts(&t, &key).await?;
    let base = create_collection(
        &t,
        json!({"org": t.org, "name": "Picker source", "artifactIds": [alpha]}),
    )
    .await?;
    assert!(base.ok(), "{} {}", base.status, base.text());
    page.goto(&library("reel", &t.org)).await?;
    select_org(&page, &t.org).await?;
    view_button(&page, "reel").await?;
    page.locator("[data-collection-peek]")
        .filter_has_text("Picker source")
        .hover()
        .await?;
    let card = page.locator(".collection-reel-card .card").first();
    card.locator("[data-action='more']").click().await?;
    card.locator(".menu-organize").click().await?;
    page.locator("[data-picker-new]").click().await?;
    let dialog = page.locator(".collection-create-dialog");
    dialog
        .locator("input[name=name]")
        .fill("Created from picker")
        .await?;
    dialog
        .get_by_role(Role::new("button").name("Create folder"))
        .click()
        .await?;
    sleep_ms(300).await;
    page.evaluate("window.ArtifactCollections?.refresh?.()")
        .await?;
    poll_with_timeout(
        "a folder named Created from picker holds the artifact",
        Duration::from_millis(15_000),
        || async {
            let projection = get_projection(&t).await?;
            Ok(projection["collections"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|row| {
                    row["name"] == "Created from picker"
                        && strings(&row["artifactIds"]).contains(&alpha)
                }))
        },
        |found| *found,
    )
    .await?;
    Ok(())
}

async fn mobile_reel_paging(t: Ctx) -> Result<(), Error> {
    before_each(&t).await?;
    let key = t.publisher_key().await?;
    let page = t.page().await?;
    let artifacts = make_many(&t, &key, 5).await?;
    let created = create_collection(
        &t,
        json!({
            "org": t.org,
            "name": "Mobile reel QA",
            "artifactIds": artifacts,
            "coverArtifactId": artifacts[3],
        }),
    )
    .await?;
    assert!(created.ok(), "{} {}", created.status, created.text());
    let body = created.json();
    assert_eq!(body["coverArtifactId"], json!(artifacts[3]), "{body}");
    page.set_viewport(390, 760, 1.0).await?;
    page.goto(&library("reel", &t.org)).await?;
    select_org(&page, &t.org).await?;
    view_button(&page, "reel").await?;
    page.locator("[data-collection-peek]")
        .filter_has_text("Mobile reel QA")
        .focus()
        .await?;
    let folder = page
        .locator("[data-collection-peek]")
        .filter_has_text("Mobile reel QA");
    folder.press("Enter").await?;
    let reel = page.locator(".collection-reel:not([hidden])");
    let mut seen = BTreeSet::new();
    poll(
        "the first reel image has loaded",
        || async {
            reel.locator("img")
                .first()
                .evaluate(
                    "(node) => node.complete && node.naturalWidth > 0",
                    Value::Null,
                )
                .await
        },
        |loaded| *loaded == json!(true),
    )
    .await?;
    let compact_card = reel
        .locator(".collection-reel-card .card")
        .first()
        .bounding_box()
        .await?;
    assert!(
        compact_card.is_some_and(|card| card.height < 350.0),
        "{compact_card:?}"
    );
    for _ in 0..artifacts.len() {
        let ids = reel
            .locator("[data-collection-artifact]")
            .evaluate_all(
                "(nodes) => nodes.map((node) => node.dataset.collectionArtifact)",
                Value::Null,
            )
            .await?;
        seen.extend(strings(&ids));
        let next = reel.locator("[data-reel-next]");
        // `isDisabled()` waits for the element, then reads its state.
        next.wait_for(WaitState::Attached).await?;
        if !next.is_enabled().await? {
            break;
        }
        next.click().await?;
    }
    let expected: BTreeSet<String> = artifacts.iter().cloned().collect();
    assert_eq!(seen, expected);
    view_button(&page, "sheets").await?;
    let sheet = page
        .locator(".collection-sheet-card")
        .filter_has_text("Mobile reel QA");
    expect(&sheet.locator(".collection-sheet-cover img").first())
        .to_have_attribute("src", regex(artifacts[3].as_str(), ""))
        .await
}

async fn sheet_compositions(t: Ctx) -> Result<(), Error> {
    before_each(&t).await?;
    let key = t.publisher_key().await?;
    let page = t.page().await?;
    let artifacts = make_many(&t, &key, 4).await?;
    for count in 1..=4 {
        let created = create_collection(
            &t,
            json!({
                "org": t.org,
                "name": format!("Composition {count} QA"),
                "artifactIds": artifacts[..count],
            }),
        )
        .await?;
        assert!(created.ok(), "{} {}", created.status, created.text());
    }
    page.goto(&library("sheets", &t.org)).await?;
    select_org(&page, &t.org).await?;
    view_button(&page, "sheets").await?;
    for count in 1..=4 {
        let sheet = page
            .locator(".collection-sheet-card")
            .filter_has_text(format!("Composition {count} QA"));
        let data_count = if count == 4 {
            "more".to_owned()
        } else {
            count.to_string()
        };
        expect(&sheet.locator(&format!(
            ".collection-sheet-cover[data-count='{data_count}']"
        )))
        .to_be_visible()
        .await?;
        expect(&sheet.locator(".sheet-shot"))
            .to_have_count(count)
            .await?;
    }
    Ok(())
}

async fn drag_adds_reference(t: Ctx) -> Result<(), Error> {
    before_each(&t).await?;
    let key = t.publisher_key().await?;
    let page = t.page().await?;
    let (alpha, _) = make_artifacts(&t, &key).await?;
    let source = create_collection(
        &t,
        json!({"org": t.org, "name": "Drag source", "artifactIds": [alpha]}),
    )
    .await?;
    let target = create_collection(&t, json!({"org": t.org, "name": "Drag target"})).await?;
    assert!(
        source.ok() && target.ok(),
        "{} {}",
        source.status,
        target.status
    );
    let source_id = id_of(&source.json());
    let target_id = id_of(&target.json());
    page.goto(&library("reel", &t.org)).await?;
    select_org(&page, &t.org).await?;
    view_button(&page, "reel").await?;
    page.locator("[data-collection-peek]")
        .filter_has_text("Drag source")
        .hover()
        .await?;
    page.call(
        r#"({ artifactId, targetId }) => {
            const card = document.querySelector(`[data-collection-artifact='${artifactId}']`);
            const target = document.querySelector(`[data-collection-id='${targetId}']`);
            const data = new DataTransfer(); data.setData("text/plain", artifactId);
            card.dispatchEvent(new DragEvent("dragstart", { bubbles: true, dataTransfer: data }));
            target.dispatchEvent(new DragEvent("dragover", { bubbles: true, dataTransfer: data }));
            target.dispatchEvent(new DragEvent("drop", { bubbles: true, dataTransfer: data }));
        }"#,
        &[json!({"artifactId": alpha, "targetId": target_id})],
    )
    .await?;
    poll(
        "the target folder holds the artifact",
        || async {
            Ok(member_ids(&get_projection(&t).await?, &target_id)
                .is_some_and(|members| members.contains(&alpha)))
        },
        |added| *added,
    )
    .await?;
    let projection = get_projection(&t).await?;
    let source_members = member_ids(&projection, &source_id).unwrap_or_default();
    assert!(source_members.contains(&alpha), "{source_members:?}");
    Ok(())
}

async fn favorite_synchronized(t: Ctx) -> Result<(), Error> {
    before_each(&t).await?;
    let key = t.publisher_key().await?;
    let page = t.page().await?;
    let (alpha, _) = make_artifacts(&t, &key).await?;
    let created = create_collection(
        &t,
        json!({"org": t.org, "name": "Favorite QA", "artifactIds": [alpha]}),
    )
    .await?;
    assert!(created.ok(), "{} {}", created.status, created.text());
    page.goto(&library("reel", &t.org)).await?;
    select_org(&page, &t.org).await?;
    view_button(&page, "all").await?;
    let canonical = page.locator(&format!("#artifact-grid .card[data-id='{alpha}']"));
    // The gallery loads thumbnails lazily. Bring this card into view before waiting for its image.
    expect(&canonical).to_be_visible().await?;
    canonical.scroll_into_view_if_needed().await?;
    expect(&canonical)
        .to_have_class(regex("preview-ready", ""))
        .await?;
    canonical
        .locator("[data-action='favorite']")
        .click()
        .await?;
    expect(&canonical.locator("[data-action='favorite']"))
        .to_have_attribute("aria-pressed", "true")
        .await?;
    view_button(&page, "reel").await?;
    page.evaluate("window.ArtifactCollections?.refresh?.()")
        .await?;
    page.locator("[data-collection-peek]")
        .filter_has_text("Favorite QA")
        .hover()
        .await?;
    let preview = page.locator(&format!(
        ".collection-reel-card [data-collection-artifact='{alpha}']"
    ));
    expect(&preview)
        .to_have_class(regex("preview-ready", ""))
        .await?;
    let preview_box = preview.bounding_box().await?;
    assert!(
        preview_box.is_some_and(|preview| preview.height < 350.0),
        "{preview_box:?}"
    );
    expect(&preview.locator("[data-action='favorite']"))
        .to_have_attribute("aria-pressed", "true")
        .await
}

async fn open_folder_and_return(t: Ctx) -> Result<(), Error> {
    before_each(&t).await?;
    let key = t.publisher_key().await?;
    let page = t.page().await?;
    page.set_viewport(1280, 720, 1.0).await?;
    let (alpha, beta) = make_artifacts(&t, &key).await?;
    let created = create_collection(
        &t,
        json!({"org": t.org, "name": "Open folder QA", "description": "Routes for March", "artifactIds": [alpha]}),
    )
    .await?;
    assert!(created.ok(), "{} {}", created.status, created.text());
    page.goto(&library("reel", &t.org)).await?;
    select_org(&page, &t.org).await?;
    view_button(&page, "reel").await?;
    page.locator("[data-collection-peek]")
        .filter_has_text("Open folder QA")
        .hover()
        .await?;
    page.get_by_role(Role::new("button").name("Open folder ↗"))
        .click()
        .await?;
    expect(&page.locator("[data-collection-back]"))
        .to_be_visible()
        .await?;
    expect(&page.locator("#page-title"))
        .to_have_text("Open folder QA")
        .await?;
    expect(&page.locator(&format!("#artifact-grid .card[data-id='{alpha}']")))
        .to_be_visible()
        .await?;
    expect(&page.locator(".folder-description"))
        .to_have_text("Routes for March")
        .await?;
    let organize = page.locator("[data-organize-folder]");
    let picker = page.locator(".folder-members");
    let save = picker.locator("button[type=submit]");
    let folder = id_of(&created.json());
    organize.click().await?;
    // The suite shares an organization. Check the two rows created by this case.
    for id in [&alpha, &beta] {
        expect(&picker.locator(&format!("input[value='{id}'] + .picker-thumbnail")))
            .to_have_attribute("src", regex(id.as_str(), ""))
            .await?;
    }
    let desktop_columns = page
        .evaluate("getComputedStyle(document.querySelector('.folder-members .picker-list')).gridTemplateColumns")
        .await?;
    assert_eq!(
        desktop_columns
            .as_str()
            .unwrap_or_default()
            .split_whitespace()
            .count(),
        2
    );
    picker
        .locator(&format!("input[value='{alpha}']"))
        .click()
        .await?;
    save.click().await?;
    expect(&picker).to_be_hidden().await?;
    expect(&organize).to_be_focused().await?;
    assert_eq!(
        member_ids(&get_projection(&t).await?, &folder),
        Some(vec![])
    );
    organize.click().await?;
    picker
        .locator(&format!("input[value='{beta}']"))
        .check()
        .await?;
    save.click().await?;
    expect(&picker).to_be_hidden().await?;
    expect(&page.locator(&format!("#artifact-grid .card[data-id='{beta}']")))
        .to_be_visible()
        .await?;
    assert_eq!(
        member_ids(&get_projection(&t).await?, &folder),
        Some(vec![beta])
    );
    page.locator("[data-collection-back]").click().await?;
    expect(&page.locator("[data-library-view='reel']"))
        .to_have_attribute("aria-pressed", "true")
        .await?;
    expect(&page.locator(".collection-grid"))
        .to_be_visible()
        .await?;
    let url = page.url();
    assert!(!has_query_param(&url, "collection"), "{url}");
    Ok(())
}

async fn rail_navigation(t: Ctx) -> Result<(), Error> {
    let key = t.publisher_key().await?;
    let (alpha, beta) = make_artifacts(&t, &key).await?;
    let page = t.page().await?;
    let favorite = t
        .api(
            "POST",
            &format!("/{beta}/react"),
            Some(json!({"favorite": true})),
        )
        .await?;
    assert!(favorite.ok(), "{}", favorite.status);
    let folder = create_collection(&t, json!({"org": t.org, "name": "Rail navigation", "color": "#c8d8cf", "artifactIds": [alpha]})).await?;
    let empty = create_collection(&t, json!({"org": t.org, "name": "Empty rail folder"})).await?;
    assert!(folder.ok() && empty.ok());
    let id = id_of(&folder.json());
    let empty_id = id_of(&empty.json());
    let org = encode_component(&t.org);
    let projection = get_projection(&t).await?;
    let unfiled_count = projection["uncollectedCount"].to_string();
    let rail = page.locator("#workspace-folders");
    let folder = rail.locator(&format!("[data-rail-folder='{id}']"));
    let unfiled = rail.locator("[data-filter-view='uncollected']");
    let title = page.locator("#page-title");
    let search = page.get_by_role("searchbox");
    let first = page.locator(&format!("#artifact-grid > [data-id='{alpha}']"));
    let second = page.locator(&format!("#artifact-grid > [data-id='{beta}']"));

    page.goto(&format!(
        "/?org={org}&view=favorites&q=Rail+navigation&category=Research&libraryView=sheets"
    ))
    .await?;
    expect(&unfiled.locator("small"))
        .to_have_text(&unfiled_count)
        .await?;
    expect(&folder.locator("small")).to_have_text("1").await?;
    expect(&folder)
        .to_have_attribute("style", "--collection-color:#c8d8cf")
        .await?;
    folder.press("Enter").await?;
    expect(&folder)
        .to_have_attribute("aria-current", "page")
        .await?;
    expect(&title).to_have_text("Rail navigation").await?;
    expect(&search).to_have_value("").await?;
    expect(&page.locator("#category-filter"))
        .to_have_value("all")
        .await?;
    expect(&first).to_be_visible().await?;
    assert!(!has_query_param(&page.url(), "q"));
    assert!(!has_query_param(&page.url(), "category"));

    // Filters chosen inside the folder still work and can be cleared individually.
    search.fill("Rail navigation").await?;
    page.locator("#category-filter")
        .select_option(&["Research"])
        .await?;
    expect(&search).to_have_value("Rail navigation").await?;
    expect(&page.locator("#empty-title"))
        .to_have_text("No matching artifacts")
        .await?;
    assert!(!has_query_param(&page.url(), "view"));
    page.locator("[data-filter-chip=category]").click().await?;
    expect(&first).to_be_visible().await?;
    expect(&second).to_be_hidden().await?;
    expect(&search).to_have_value("Rail navigation").await?;
    page.locator("[data-filter-chip=q]").click().await?;
    expect(&search).to_have_value("").await?;
    assert!(has_query_param(&page.url(), "collection"));
    page.reload().await?;
    expect(&folder)
        .to_have_attribute("aria-current", "page")
        .await?;
    expect(&first).to_be_visible().await?;
    let edit = page.get_by_role(Role::new("button").exact_name("Edit folder"));
    edit.press("Enter").await?;
    expect(&page.get_by_role(Role::new("dialog").exact_name("Edit folder")))
        .to_be_visible()
        .await?;
    page.keyboard().press("Escape").await?;
    expect(&edit).to_be_focused().await?;
    page.go_back().await?;
    expect(&title).to_have_text("Favorites").await?;
    expect(&search).to_have_value("Rail navigation").await?;
    expect(&page.locator("#category-filter"))
        .to_have_value("Research")
        .await?;
    page.goto(&format!("/?org={org}&collection={id}&q=Rail+navigation"))
        .await?;
    page.set_viewport(390, 350, 1.0).await?;
    expect(&first).to_be_visible().await?;
    let scroll = page
        .evaluate("window.scrollTo({ top: 180, behavior: 'instant' }); window.scrollY")
        .await?;
    assert!(scroll.as_f64().unwrap() >= 150.0, "{scroll}");
    first.locator(".preview-hit").click().await?;
    page.route_glob("**/collections*include=projection*", |route| async move {
        sleep_ms(350).await;
        route.continue_request().await
    })
    .await?;
    page.locator(".vhome").click().await?;
    expect(&folder)
        .to_have_attribute("aria-current", "page")
        .await?;
    expect(&first).to_be_visible().await?;
    expect(&search).to_have_value("Rail navigation").await?;
    page.wait_for_function("(y) => window.scrollY >= y - 4", &[scroll])
        .await?;
    page.set_viewport(1280, 720, 1.0).await?;
    page.goto(&format!(
        "/?org={org}&collection={id}&view=favorites&libraryView=sheets"
    ))
    .await?;
    expect(&title).to_have_text("Rail navigation").await?;
    expect(&first).to_be_hidden().await?;
    assert!(has_query_param(&page.url(), "view"));
    page.goto(&format!("/?org={org}&collection={empty_id}"))
        .await?;
    expect(&page.locator("#empty-title"))
        .to_have_text("This folder is empty")
        .await?;
    unfiled.click().await?;
    expect(&unfiled)
        .to_have_attribute("aria-current", "page")
        .await?;
    expect(&title).to_have_text("Unfiled").await?;
    expect(&first).to_be_hidden().await?;
    expect(&second).to_be_visible().await
}

async fn rail_organization_and_delete(t: Ctx) -> Result<(), Error> {
    let page = t.page().await?;
    let companion = format!("{}-other", t.org);
    let _ = t
        .api(
            "POST",
            "/settings/orgs",
            Some(json!({"name": companion, "label": "Companion"})),
        )
        .await?;
    let first = create_collection(&t, json!({"org": t.org, "name": "Same rail folder"})).await?;
    let second =
        create_collection(&t, json!({"org": companion, "name": "Same rail folder"})).await?;
    assert!(first.ok() && second.ok());
    let first_id = id_of(&first.json());
    let second_id = id_of(&second.json());
    let org = encode_component(&t.org);
    let other = encode_component(&companion);
    let first_link = page.locator(&format!("[data-rail-folder='{first_id}']"));
    let second_link = page.locator(&format!("[data-rail-folder='{second_id}']"));
    page.goto("/").await?;
    expect(&first_link.locator(".collection-rail-org"))
        .to_have_text(&t.org)
        .await?;
    expect(&second_link.locator(".collection-rail-org"))
        .to_have_text(&companion)
        .await?;
    page.goto(&format!("/?org={org}&collection={first_id}"))
        .await?;
    expect(&first_link)
        .to_have_attribute("aria-current", "page")
        .await?;

    page.route_glob(
        &format!("**/collections?org={other}&include=projection"),
        |route| async move {
            route
                .fulfill(Response::json(
                    503,
                    &json!({"message": "Organization projection unavailable"}),
                ))
                .await
        },
    )
    .await?;
    page.set_viewport(390, 844, 1.0).await?;
    select_org(&page, &companion).await?;
    expect(&first_link).to_have_count(0).await?;
    expect(&second_link).to_have_count(0).await?;
    expect(&page.locator("[data-library-total=uncollected]"))
        .to_have_text("")
        .await?;
    expect(&page.locator(".collection-retry"))
        .to_be_visible()
        .await?;
    select_org(&page, &t.org).await?;
    let nav = page.locator("#workspace-nav-toggle");
    nav.press("Enter").await?;
    expect(&first_link)
        .to_have_attribute("aria-current", "page")
        .await?;
    expect(&second_link).to_have_count(0).await?;
    first_link.press("Enter").await?;
    expect(&nav).to_be_focused().await?;

    let removed = t
        .api(
            "DELETE",
            &format!("/collections/{first_id}?org={org}"),
            None,
        )
        .await?;
    assert!(removed.ok(), "{}", removed.status);
    page.evaluate("ArtifactCollections.refresh()").await?;
    expect(&first_link).to_have_count(0).await?;
    expect(&page.locator("#page-title"))
        .to_have_text("All artifacts")
        .await?;
    assert!(!has_query_param(&page.url(), "collection"));
    Ok(())
}

async fn rail_evidence(t: Ctx) -> Result<(), Error> {
    let evidence = std::env::var_os("ARTIFACT_UI_EVIDENCE")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from);
    let page = t.page().await?;
    let key = t.publisher_key().await?;
    let mut ids = Vec::new();
    for (title, category, ink) in [
        ("Field operations guide", "Guides", "#324c4b"),
        ("Service health dashboard", "Operations", "#30445c"),
        ("Budget and usage review", "Reports", "#705044"),
    ] {
        let html = format!(
            r#"<!doctype html><html lang="en"><meta charset="utf-8"><title>{title}</title>
          <style>body{{margin:0;background:#f7f3ec;color:#17273b;font:28px system-ui}}
          header{{padding:45px 54px;color:#fff;background:{ink}}}h1{{font:600 64px Georgia;margin:.2em 0}}
          main{{padding:32px 54px}}section{{display:flex;gap:18px}}article{{flex:1;background:#fff;padding:24px;border-radius:10px}}</style>
          <header>{category}<h1>{title}</h1></header><main><h2>Weekly overview</h2>
          <section><article>Current activity</article><article>Owner updates</article><article>Next steps</article></section></main>"#
        );
        let artifact = t.publish(&key, title, &html, Some(category)).await?;
        let id = id_of(&artifact);
        if evidence.is_some() {
            page.set_viewport(1200, 750, 1.0).await?;
            page.set_content(&html).await?;
            let png = page.screenshot().await?;
            page.route(&format!("{}/thumbnails/{id}?", t.base_url()), move |_| {
                Response::ok("image/png", png.clone())
            })
            .await?;
        }
        ids.push(id);
    }
    let mut selected = String::new();
    for (name, color, members) in [
        ("Field operations", "#c8d8cf", &ids[..]),
        ("Planning and budget", "#e4d3b4", &ids[2..]),
        ("Service reviews and follow-up", "#e2c9ce", &ids[1..2]),
    ] {
        let created = create_collection(
            &t,
            json!({"org": t.org, "name": name, "color": color, "artifactIds": members}),
        )
        .await?;
        assert!(created.ok(), "{}", created.status);
        if selected.is_empty() {
            selected = id_of(&created.json());
        }
    }
    let url = format!("/?org={}&collection={selected}", encode_component(&t.org));
    page.goto(&url).await?;
    for theme in ["light", "dark"] {
        page.evaluate(&format!(
            "localStorage.setItem('artifact-theme', '{theme}')"
        ))
        .await?;
        for (width, height) in [(320, 844), (1440, 920), (390, 844)] {
            page.set_viewport(width, height, 1.0).await?;
            page.goto(&url).await?;
            expect(&page.locator("#page-title"))
                .to_have_text("Field operations")
                .await?;
            expect(&page.locator("html"))
                .to_have_attribute("data-theme", theme)
                .await?;
            assert_rail_width(&page).await?;
            if let Some(dir) = evidence.as_ref().filter(|_| width != 320) {
                page.evaluate(r#"(async () => {
                    await document.fonts.ready;
                    await Promise.all(Array.from(document.querySelectorAll('#artifact-grid .card:not([hidden]) .pv'), image => image.decode()));
                    await Promise.all(document.getAnimations().filter(animation => animation.effect.getTiming().iterations === 1).map(animation => animation.finished.catch(() => {})));
                })()"#).await?;
                capture_rail(&page, dir, &format!("folder-{width}-{theme}.png")).await?;
            }
            if width <= 390 {
                page.locator("#workspace-nav-toggle").click().await?;
                expect(&page.locator("#workspace-drawer [aria-current=page]"))
                    .to_contain_text("Field operations")
                    .await?;
                assert_rail_width(&page).await?;
                if let Some(dir) = evidence.as_ref().filter(|_| width == 390) {
                    capture_rail(&page, dir, &format!("folder-drawer-{width}-{theme}.png")).await?;
                }
            }
        }
    }
    Ok(())
}

async fn assert_rail_width(page: &Page) -> Result<(), Error> {
    let widths = page
        .evaluate(
            r#"Array.from(document.querySelectorAll(
        'html, .library-main, .workspace-drawer[open], #workspace-folders'
    ), node => [node.clientWidth, node.scrollWidth])"#,
        )
        .await?;
    for dimensions in widths.as_array().expect("element widths") {
        assert!(
            dimensions[1].as_u64().unwrap() <= dimensions[0].as_u64().unwrap() + 1,
            "horizontal overflow: {widths}"
        );
    }
    Ok(())
}

async fn capture_rail(page: &Page, directory: &std::path::Path, name: &str) -> Result<(), Error> {
    let path = directory.join(name);
    let png = page.screenshot().await?;
    std::fs::create_dir_all(directory)
        .and_then(|()| std::fs::write(&path, png))
        .map_err(|error| Error::Protocol(format!("{}: {error}", path.display())))
}
