// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Neil Blackman
//! `gallery`, from `playwright/tests/01-gallery.spec.mjs`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use browser_tests::e2e::{Case, Ctx, Identity, encode_component, now_millis, unique_suffix};
use browser_tests::{Error, Locator, Page, Response, Role, e2e_case, expect, poll};
use serde_json::{Value, json};
use tokio::sync::watch;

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
            "vote-only Feedback and History open over the bookmarked scope",
            panel_navigation
        ),
        e2e_case!(
            SPEC,
            "a large library shows its newest cards first and then adds the others",
            large_library
        ),
        e2e_case!(
            SPEC,
            "an artifact follows the folder or search it was opened from and returns to it",
            follows_the_list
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
        e2e_case!(
            SPEC,
            "a late delete succeeds and keeps the next artifact's dialog open",
            late_delete_succeeds_next
        ),
        e2e_case!(
            SPEC,
            "a late delete failure toasts and leaves the next artifact's dialog unchanged",
            late_delete_failure_next
        ),
        e2e_case!(
            SPEC,
            "a late move succeeds and keeps the next artifact's dialog open",
            late_move_succeeds_next
        ),
        e2e_case!(
            SPEC,
            "a late move failure toasts and leaves the next artifact's dialog unchanged",
            late_move_failure_next
        ),
        e2e_case!(
            SPEC,
            "a late delete for the same artifact succeeds without closing its reopened dialog",
            late_delete_same_artifact
        ),
        e2e_case!(
            SPEC,
            "a late move for the same artifact succeeds without closing its reopened dialog",
            late_move_same_artifact
        ),
        e2e_case!(
            SPEC,
            "a late move succeeds after dismissal and updates its card",
            late_move_succeeds_after_dismissal
        ),
        e2e_case!(
            SPEC,
            "a late move succeeds while another move request is running",
            late_move_succeeds_while_other_running
        ),
    ]
    .into_iter()
    .chain(workspace_cases())
    .collect()
}

fn late_card<'p>(page: &'p Page, id: &str) -> Locator<'p> {
    page.locator(&format!(r#"#artifact-grid > [data-id="{id}"]"#))
}

async fn open_late_delete(page: &Page, id: &str) -> Result<(), Error> {
    let card = late_card(page, id);
    card.locator("[data-action=more]").click().await?;
    card.locator("[data-action=delete]").click().await?;
    expect(&page.locator("#delete-dialog:modal"))
        .to_be_visible()
        .await
}

async fn dismiss_late_delete(page: &Page) -> Result<(), Error> {
    page.locator("#delete-dialog .delete-cancel")
        .click()
        .await?;
    expect(&page.locator("#delete-dialog")).to_be_hidden().await
}

async fn open_late_move(
    page: &Page,
    id: &str,
    title: &str,
    destination: &str,
) -> Result<(), Error> {
    let card = late_card(page, id);
    card.locator("[data-action=more]").click().await?;
    card.locator(".menu-move").click().await?;
    card.get_by_label(format!("Move {title} to another organization"))
        .select_option(&[destination])
        .await?;
    card.get_by_role(Role::new("button").exact_name("Move"))
        .click()
        .await?;
    expect(&page.locator("#move-dialog:modal"))
        .to_be_visible()
        .await
}

async fn dismiss_late_move(page: &Page) -> Result<(), Error> {
    page.locator("#move-dialog .move-cancel").click().await?;
    expect(&page.locator("#move-dialog")).to_be_hidden().await?;
    // The card menu underneath the move dialog is still open as a modal
    // dialog, so close it before another card's menu can be opened.
    let menu_open = page
        .evaluate("!!document.querySelector('.card-menu[open]')")
        .await?
        .as_bool()
        .unwrap_or(false);
    if menu_open {
        page.locator(".card-menu[open] .menu-close").click().await?;
    }
    Ok(())
}

async fn publish_late_pair(t: &Ctx) -> Result<(String, String, String, String), Error> {
    let key = t.publisher_key().await?;
    let suffix = unique_suffix();
    let a_title = format!("Late dialog A {suffix}");
    let b_title = format!("Late dialog B {suffix}");
    let a = t
        .publish(&key, &a_title, "<!doctype html><h1>A</h1>", None)
        .await?;
    let b = t
        .publish(&key, &b_title, "<!doctype html><h1>B</h1>", None)
        .await?;
    Ok((
        a["id"].as_str().expect("A artifact id").to_owned(),
        a_title,
        b["id"].as_str().expect("B artifact id").to_owned(),
        b_title,
    ))
}

async fn wait_held(held: Arc<AtomicBool>) -> Result<(), Error> {
    let held = Arc::clone(&held);
    poll(
        "the held request",
        move || {
            let held = Arc::clone(&held);
            async move { Ok(held.load(Ordering::SeqCst)) }
        },
        |held| *held,
    )
    .await
    .map(|_| ())
}

/// Hold requests for exactly `method` on `path` until released, then
/// answer with a real fetch, or with a 500 naming `error` when `fail`.
async fn hold_request(
    page: &Page,
    method: &str,
    path: &str,
    fail: bool,
    error: &str,
) -> Result<(Arc<AtomicBool>, watch::Sender<bool>), Error> {
    let held = Arc::new(AtomicBool::new(false));
    let (release, released) = watch::channel(false);
    let held_for_route = Arc::clone(&held);
    let method_for_route = method.to_owned();
    let path_for_route = path.to_owned();
    let error_for_route = error.to_owned();
    page.route_glob(&format!("**{path}"), move |mut route| {
        let held = Arc::clone(&held_for_route);
        let mut released = released.clone();
        let method = method_for_route.clone();
        let path = path_for_route.clone();
        let error = error_for_route.clone();
        async move {
            if route.request().method != method || route.request().path != path {
                return route.continue_request().await;
            }
            held.store(true, Ordering::SeqCst);
            let _ = tokio::time::timeout(
                Duration::from_secs(10),
                released.wait_for(|released| *released),
            )
            .await;
            if fail {
                route
                    .fulfill(Response::json(500, &json!({"error": error})))
                    .await
            } else {
                let response = route.fetch().await?;
                route.fulfill(response).await
            }
        }
    })
    .await?;
    Ok((held, release))
}

async fn expect_moved_card(page: &Page, destination: &str, title: &str) -> Result<(), Error> {
    // The page is still filtered to the source organization, so the moved
    // card is hidden rather than absent; assert its text under the
    // destination instead of visibility.
    expect(
        &page
            .locator(&format!(r#".card[data-org="{destination}"]"#))
            .filter_has_text(title),
    )
    .to_contain_text(title)
    .await
}

async fn expect_no_reload(page: &Page) -> Result<(), Error> {
    tokio::time::sleep(Duration::from_millis(600)).await;
    let marker = page
        .evaluate("window.__lateMoveMarker === true")
        .await?
        .as_bool()
        .unwrap_or(false);
    assert!(marker, "page reloaded while the move dialog was open");
    Ok(())
}

async fn late_delete_succeeds_next(t: Ctx) -> Result<(), Error> {
    let (a_id, a_title, b_id, b_title) = publish_late_pair(&t).await?;
    let page = t.page().await?;
    page.goto(&format!("/?org={}", encode_component(&t.org)))
        .await?;
    expect(&late_card(&page, &a_id)).to_be_visible().await?;
    expect(&late_card(&page, &b_id)).to_be_visible().await?;
    let (held, release) = hold_request(
        &page,
        "DELETE",
        &format!("/{a_id}"),
        false,
        "Late delete failed",
    )
    .await?;
    open_late_delete(&page, &a_id).await?;
    expect(&page.locator("#delete-title"))
        .to_have_text(format!("Delete \"{a_title}\"?"))
        .await?;
    page.locator("#delete-confirm").click().await?;
    wait_held(held).await?;
    dismiss_late_delete(&page).await?;
    open_late_delete(&page, &b_id).await?;
    expect(&page.locator("#delete-title"))
        .to_have_text(format!("Delete \"{b_title}\"?"))
        .await?;
    expect(&page.locator("#delete-error"))
        .to_have_text("")
        .await?;
    let _ = release.send(true);
    expect(&late_card(&page, &a_id)).to_have_count(0).await?;
    expect(&page.locator("#delete-dialog:modal"))
        .to_be_visible()
        .await?;
    expect(&page.locator("#delete-title"))
        .to_have_text(format!("Delete \"{b_title}\"?"))
        .await?;
    expect(&page.locator("#delete-error"))
        .to_have_text("")
        .await?;
    expect(&page.locator("#delete-confirm"))
        .to_have_text("Delete artifact")
        .await?;
    expect(&page.locator("#delete-confirm"))
        .to_be_enabled()
        .await?;
    expect(&page.locator("#delete-dialog .delete-cancel"))
        .to_be_focused()
        .await
}

async fn late_delete_failure_next(t: Ctx) -> Result<(), Error> {
    let (a_id, a_title, b_id, b_title) = publish_late_pair(&t).await?;
    let page = t.page().await?;
    page.goto(&format!("/?org={}", encode_component(&t.org)))
        .await?;
    expect(&late_card(&page, &a_id)).to_be_visible().await?;
    expect(&late_card(&page, &b_id)).to_be_visible().await?;
    let (held, release) = hold_request(
        &page,
        "DELETE",
        &format!("/{a_id}"),
        true,
        "Late delete failed",
    )
    .await?;
    open_late_delete(&page, &a_id).await?;
    page.locator("#delete-confirm").click().await?;
    wait_held(held).await?;
    dismiss_late_delete(&page).await?;
    open_late_delete(&page, &b_id).await?;
    expect(&page.locator("#delete-title"))
        .to_have_text(format!("Delete \"{b_title}\"?"))
        .await?;
    let _ = release.send(true);
    expect(&page.locator("#toast"))
        .to_contain_text(&a_title)
        .await?;
    expect(&page.locator("#toast"))
        .to_contain_text("Late delete failed")
        .await?;
    expect(&late_card(&page, &a_id)).to_have_count(1).await?;
    expect(&page.locator("#delete-dialog:modal"))
        .to_be_visible()
        .await?;
    expect(&page.locator("#delete-title"))
        .to_have_text(format!("Delete \"{b_title}\"?"))
        .await?;
    expect(&page.locator("#delete-error"))
        .to_have_text("")
        .await?;
    expect(&page.locator("#delete-confirm"))
        .to_have_text("Delete artifact")
        .await?;
    expect(&page.locator("#delete-confirm"))
        .to_be_enabled()
        .await?;
    expect(&page.locator("#delete-dialog .delete-cancel"))
        .to_be_focused()
        .await
}

async fn late_move_succeeds_next(t: Ctx) -> Result<(), Error> {
    let (a_id, a_title, b_id, b_title) = publish_late_pair(&t).await?;
    let destination = format!("{}-late-{}", t.org, unique_suffix());
    create_org(&t, &destination).await?;
    let page = t.page().await?;
    page.goto(&format!("/?org={}", encode_component(&t.org)))
        .await?;
    expect(&late_card(&page, &a_id)).to_be_visible().await?;
    expect(&late_card(&page, &b_id)).to_be_visible().await?;
    let (held, release) = hold_request(
        &page,
        "POST",
        &format!("/{a_id}/move"),
        false,
        "Late move failed",
    )
    .await?;
    open_late_move(&page, &a_id, &a_title, &destination).await?;
    expect(&page.locator("#move-context"))
        .to_contain_text(&a_title)
        .await?;
    page.locator("#move-confirm").click().await?;
    wait_held(held).await?;
    dismiss_late_move(&page).await?;
    open_late_move(&page, &b_id, &b_title, &destination).await?;
    expect(&page.locator("#move-context"))
        .to_contain_text(&b_title)
        .await?;
    page.evaluate("window.__lateMoveMarker = true").await?;
    let _ = release.send(true);
    expect(&page.locator("#toast"))
        .to_contain_text(format!("Artifact moved to {destination}"))
        .await?;
    expect(&page.locator("#move-dialog:modal"))
        .to_be_visible()
        .await?;
    expect(&page.locator("#move-context"))
        .to_contain_text(&b_title)
        .await?;
    expect(&page.locator("#move-error"))
        .to_have_text("")
        .await?;
    expect(&page.locator("#move-confirm"))
        .to_have_text("Move artifact")
        .await?;
    expect(&page.locator("#move-confirm"))
        .to_be_enabled()
        .await?;
    expect(&page.locator("#move-dialog .move-cancel"))
        .to_be_focused()
        .await?;
    // The reload is deferred while B's dialog is open, then fires once
    // the user cancels it, updating A's card.
    expect_no_reload(&page).await?;
    dismiss_late_move(&page).await?;
    expect_moved_card(&page, &destination, &a_title).await
}

async fn late_move_failure_next(t: Ctx) -> Result<(), Error> {
    let (a_id, a_title, b_id, b_title) = publish_late_pair(&t).await?;
    let destination = format!("{}-late-{}", t.org, unique_suffix());
    create_org(&t, &destination).await?;
    let page = t.page().await?;
    page.goto(&format!("/?org={}", encode_component(&t.org)))
        .await?;
    expect(&late_card(&page, &a_id)).to_be_visible().await?;
    expect(&late_card(&page, &b_id)).to_be_visible().await?;
    let (held, release) = hold_request(
        &page,
        "POST",
        &format!("/{a_id}/move"),
        true,
        "Late move failed",
    )
    .await?;
    open_late_move(&page, &a_id, &a_title, &destination).await?;
    page.locator("#move-confirm").click().await?;
    wait_held(held).await?;
    dismiss_late_move(&page).await?;
    open_late_move(&page, &b_id, &b_title, &destination).await?;
    expect(&page.locator("#move-context"))
        .to_contain_text(&b_title)
        .await?;
    let _ = release.send(true);
    expect(&page.locator("#toast"))
        .to_contain_text(&a_title)
        .await?;
    expect(&page.locator("#toast"))
        .to_contain_text("Late move failed")
        .await?;
    expect(&page.locator("#move-dialog:modal"))
        .to_be_visible()
        .await?;
    expect(&page.locator("#move-context"))
        .to_contain_text(&b_title)
        .await?;
    expect(&page.locator("#move-error"))
        .to_have_text("")
        .await?;
    expect(&page.locator("#move-confirm"))
        .to_have_text("Move artifact")
        .await?;
    expect(&page.locator("#move-confirm"))
        .to_be_enabled()
        .await?;
    expect(&page.locator("#move-dialog .move-cancel"))
        .to_be_focused()
        .await
}

async fn late_delete_same_artifact(t: Ctx) -> Result<(), Error> {
    let key = t.publisher_key().await?;
    let title = format!("Late dialog same delete {}", unique_suffix());
    let artifact = t
        .publish(&key, &title, "<!doctype html><h1>same</h1>", None)
        .await?;
    let id = artifact["id"].as_str().expect("artifact id").to_owned();
    let page = t.page().await?;
    page.goto(&format!("/?org={}", encode_component(&t.org)))
        .await?;
    expect(&late_card(&page, &id)).to_be_visible().await?;
    let (held, release) = hold_request(
        &page,
        "DELETE",
        &format!("/{id}"),
        false,
        "Late delete failed",
    )
    .await?;
    open_late_delete(&page, &id).await?;
    page.locator("#delete-confirm").click().await?;
    wait_held(held).await?;
    dismiss_late_delete(&page).await?;
    open_late_delete(&page, &id).await?;
    expect(&page.locator("#delete-title"))
        .to_have_text(format!("Delete \"{title}\"?"))
        .await?;
    let _ = release.send(true);
    expect(&late_card(&page, &id)).to_have_count(0).await?;
    expect(&page.locator("#delete-dialog:modal"))
        .to_be_visible()
        .await?;
    expect(&page.locator("#delete-title"))
        .to_have_text(format!("Delete \"{title}\"?"))
        .await?;
    expect(&page.locator("#delete-error"))
        .to_have_text("")
        .await?;
    expect(&page.locator("#delete-confirm"))
        .to_have_text("Delete artifact")
        .await?;
    expect(&page.locator("#delete-confirm"))
        .to_be_enabled()
        .await?;
    expect(&page.locator("#delete-dialog .delete-cancel"))
        .to_be_focused()
        .await
}

async fn late_move_same_artifact(t: Ctx) -> Result<(), Error> {
    let key = t.publisher_key().await?;
    let title = format!("Late dialog same move {}", unique_suffix());
    let artifact = t
        .publish(&key, &title, "<!doctype html><h1>same</h1>", None)
        .await?;
    let id = artifact["id"].as_str().expect("artifact id").to_owned();
    let destination = format!("{}-late-{}", t.org, unique_suffix());
    create_org(&t, &destination).await?;
    let page = t.page().await?;
    page.goto(&format!("/?org={}", encode_component(&t.org)))
        .await?;
    expect(&late_card(&page, &id)).to_be_visible().await?;
    let (held, release) = hold_request(
        &page,
        "POST",
        &format!("/{id}/move"),
        false,
        "Late move failed",
    )
    .await?;
    open_late_move(&page, &id, &title, &destination).await?;
    page.locator("#move-confirm").click().await?;
    wait_held(held).await?;
    dismiss_late_move(&page).await?;
    open_late_move(&page, &id, &title, &destination).await?;
    expect(&page.locator("#move-context"))
        .to_contain_text(&title)
        .await?;
    page.evaluate("window.__lateMoveMarker = true").await?;
    let _ = release.send(true);
    expect(&page.locator("#toast"))
        .to_contain_text(format!("Artifact moved to {destination}"))
        .await?;
    expect(&page.locator("#move-dialog:modal"))
        .to_be_visible()
        .await?;
    expect(&page.locator("#move-context"))
        .to_contain_text(&title)
        .await?;
    expect(&page.locator("#move-error"))
        .to_have_text("")
        .await?;
    expect(&page.locator("#move-confirm"))
        .to_have_text("Move artifact")
        .await?;
    expect(&page.locator("#move-confirm"))
        .to_be_enabled()
        .await?;
    expect(&page.locator("#move-dialog .move-cancel"))
        .to_be_focused()
        .await?;
    expect_no_reload(&page).await?;
    dismiss_late_move(&page).await?;
    expect_moved_card(&page, &destination, &title).await
}

async fn late_move_succeeds_after_dismissal(t: Ctx) -> Result<(), Error> {
    let key = t.publisher_key().await?;
    let title = format!("Late dialog dismissed move {}", unique_suffix());
    let artifact = t
        .publish(&key, &title, "<!doctype html><h1>dismissed</h1>", None)
        .await?;
    let id = artifact["id"].as_str().expect("artifact id").to_owned();
    let destination = format!("{}-late-{}", t.org, unique_suffix());
    create_org(&t, &destination).await?;
    let page = t.page().await?;
    page.goto(&format!("/?org={}", encode_component(&t.org)))
        .await?;
    expect(&late_card(&page, &id)).to_be_visible().await?;
    let (held, release) = hold_request(
        &page,
        "POST",
        &format!("/{id}/move"),
        false,
        "Late move failed",
    )
    .await?;
    open_late_move(&page, &id, &title, &destination).await?;
    page.locator("#move-confirm").click().await?;
    wait_held(held).await?;
    dismiss_late_move(&page).await?;
    let _ = release.send(true);
    // The page is still filtered to the source organization, so the moved
    // card is hidden rather than absent; assert its text under the
    // destination instead of visibility.
    expect(
        &page
            .locator(&format!(r#".card[data-org="{destination}"]"#))
            .filter_has_text(&title),
    )
    .to_contain_text(&title)
    .await?;
    expect(&page.locator("#move-dialog")).to_be_hidden().await
}

async fn late_move_succeeds_while_other_running(t: Ctx) -> Result<(), Error> {
    let (a_id, a_title, b_id, b_title) = publish_late_pair(&t).await?;
    let destination = format!("{}-late-{}", t.org, unique_suffix());
    create_org(&t, &destination).await?;
    let page = t.page().await?;
    page.goto(&format!("/?org={}", encode_component(&t.org)))
        .await?;
    expect(&late_card(&page, &a_id)).to_be_visible().await?;
    expect(&late_card(&page, &b_id)).to_be_visible().await?;
    let (held_a, release_a) = hold_request(
        &page,
        "POST",
        &format!("/{a_id}/move"),
        false,
        "Late move failed",
    )
    .await?;
    let (held_b, release_b) = hold_request(
        &page,
        "POST",
        &format!("/{b_id}/move"),
        false,
        "Late move failed",
    )
    .await?;
    open_late_move(&page, &a_id, &a_title, &destination).await?;
    page.locator("#move-confirm").click().await?;
    wait_held(held_a).await?;
    dismiss_late_move(&page).await?;
    open_late_move(&page, &b_id, &b_title, &destination).await?;
    page.locator("#move-confirm").click().await?;
    wait_held(held_b).await?;
    // A finishes while B's own request is still running: B's dialog is
    // untouched and still waiting, and no reload cuts B's request off.
    let _ = release_a.send(true);
    expect(&page.locator("#toast"))
        .to_contain_text(format!("Artifact moved to {destination}"))
        .await?;
    expect(&page.locator("#move-dialog:modal"))
        .to_be_visible()
        .await?;
    expect(&page.locator("#move-context"))
        .to_contain_text(&b_title)
        .await?;
    expect(&page.locator("#move-error"))
        .to_have_text("")
        .await?;
    expect(&page.locator("#move-confirm"))
        .to_have_text("Moving…")
        .await?;
    // B finishes: both cards end up in the destination.
    let _ = release_b.send(true);
    expect_moved_card(&page, &destination, &a_title).await?;
    expect_moved_card(&page, &destination, &b_title).await?;
    expect(&page.locator("#move-dialog")).to_be_hidden().await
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

async fn large_library(t: Ctx) -> Result<(), Error> {
    let org = format!("{}-large", t.org);
    create_org(&t, &org).await?;
    let key = t.publisher_key_for_org(&org).await?;
    for index in 0..65 {
        t.publish(
            &key,
            &format!("Large library {index:02}"),
            "<p>Card</p>",
            Some("Guides"),
        )
        .await?;
    }
    let email = "large-library@example.test";
    let added = t
        .api(
            "POST",
            &format!("/settings/orgs/{}/emails", encode_component(&org)),
            Some(json!({"email":email})),
        )
        .await?;
    assert_eq!(added.status, 200, "{}", added.text());
    let member = Identity::email(email);
    let first = t.request_as(&member).get("/?browse=1").await?.text();
    assert_eq!(first.matches("data-ui=\"artifact-card\"").count(), 60);
    let filtered = t
        .request_as(&member)
        .get("/?browse=1&sort=title")
        .await?
        .text();
    assert_eq!(filtered.matches("data-ui=\"artifact-card\"").count(), 65);

    let page = t.page_as(member).await?;
    // The first request for the others fails. The page keeps its totals and offers a retry.
    let failed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    page.route_glob("**/?cards=list", move |route| {
        let failed = failed.clone();
        async move {
            if failed.swap(true, std::sync::atomic::Ordering::SeqCst) {
                route.fallback();
                Ok(())
            } else {
                route.abort("Failed").await
            }
        }
    })
    .await?;
    page.goto("/?browse=1").await?;
    let more = page.locator("#cards-more");
    expect(&more)
        .to_contain_text("Could not load the rest of the library.")
        .await?;
    expect(&page.locator("#artifact-grid > .card"))
        .to_have_count(60)
        .await?;
    expect(&page.locator("#count"))
        .to_contain_text("65 artifacts")
        .await?;
    // A search made before the others arrive also applies to them.
    page.locator("#q").fill("large library 02").await?;
    expect(&page.locator("#empty")).to_be_hidden().await?;
    more.locator("button").click().await?;
    expect(&more).to_have_count(0).await?;
    expect(&page.locator("#artifact-grid > .card"))
        .to_have_count(65)
        .await?;
    expect(&page.locator("#artifact-grid > .card:visible"))
        .to_have_count(1)
        .await?;
    expect(&page.locator("#count"))
        .to_contain_text("1 / 65")
        .await?;
    page.locator("#q").fill("").await?;
    expect(&page.locator("#artifact-grid > .card:visible"))
        .to_have_count(65)
        .await?;
    let order = page
        .evaluate(
            r##"(() => {
              const cards = [...document.querySelectorAll("#artifact-grid > .card")];
              return { unique: new Set(cards.map(card => card.dataset.id)).size,
                ordered: cards.every((card, index) => !index || cards[index - 1].dataset.updated >= card.dataset.updated),
                ready: cards.every(card => card.classList.contains("settled") && card.draggable) };
            })()"##,
        )
        .await?;
    assert_eq!(order, json!({"unique":65,"ordered":true,"ready":true}));

    // Most of a folder's cards can be among the later ones. Returning still finds the place.
    let members = page
        .evaluate("[...document.querySelectorAll('#artifact-grid > .card')].filter((_, index) => index < 2 || index >= 60).map(card => card.dataset.id)")
        .await?;
    let folder = t
        .api(
            "POST",
            "/collections",
            Some(json!({"org": org, "name": "Late folder", "artifactIds": members})),
        )
        .await?;
    assert_eq!(folder.status, 201, "{}", folder.text());
    let folder = folder.json()["id"].as_str().expect("folder id").to_owned();
    page.set_viewport(390, 844, 1.0).await?;
    page.goto(&format!("/?collection={folder}")).await?;
    let filed = page.locator("#artifact-grid > .card:visible");
    expect(&filed).to_have_count(7).await?;
    let place = page
        .evaluate("(() => { scrollTo({ top: document.documentElement.scrollHeight - innerHeight - 500, behavior: 'instant' }); return scrollY; })()")
        .await?
        .as_f64()
        .expect("scroll position");
    assert!(place > 1500.0, "{place}");
    // The folder is ready before the later cards, as in a library of several hundred.
    page.route_glob("**/?cards=list", |route| async move {
        tokio::time::sleep(std::time::Duration::from_millis(700)).await;
        route.continue_request().await
    })
    .await?;
    // Open a card in view, so the click itself does not move the page.
    page.evaluate("[...document.querySelectorAll('#artifact-grid > .card:not([hidden]) .card-title a')].find(link => link.getBoundingClientRect().top > 100).click()")
        .await?;
    expect(&page.locator("#vframe")).to_be_visible().await?;
    page.locator(".vhome").click().await?;
    expect(&filed).to_have_count(7).await?;
    page.wait_for_function("place => Math.abs(scrollY - place) < 60", &[json!(place)])
        .await?;
    Ok(())
}

async fn follows_the_list(t: Ctx) -> Result<(), Error> {
    let org = format!("{}-list", t.org);
    create_org(&t, &org).await?;
    let member = enroll_member(&t, "list-member@example.test", &org).await?;
    let key = t.publisher_key_for_org(&org).await?;
    let mut ids = Vec::new();
    for index in 0..9 {
        let title = if index % 2 == 0 { "Launch" } else { "Other" };
        let row = t
            .publish(&key, &format!("{title} {index}"), "<p>List</p>", None)
            .await?;
        ids.push(row["id"].as_str().expect("artifact id").to_owned());
    }
    let folder = t
        .api(
            "POST",
            "/collections",
            Some(json!({"org": org, "name": "Launch plan", "artifactIds": &ids[1..4]})),
        )
        .await?;
    assert_eq!(folder.status, 201, "{}", folder.text());
    let folder = folder.json()["id"].as_str().expect("folder id").to_owned();
    let page = t.page_as(member).await?;
    page.set_viewport(1440, 900, 1.0).await?;
    let back = page.locator(".vhome");
    let position = page.locator(".vwork-pos");
    let strip = page.locator("#vrecent-title");

    // A folder: its name leads back, and the arrows and strip stay inside it.
    page.goto(&format!("/?collection={folder}")).await?;
    expect(&page.locator("#page-title"))
        .to_have_text("Launch plan")
        .await?;
    let cards = page.locator("#artifact-grid > .card:visible");
    expect(&cards).to_have_count(3).await?;
    cards.first().locator(".card-title a").click().await?;
    expect(&page.locator("html"))
        .to_have_attribute("data-workspace-layout", "studio")
        .await?;
    expect(&back).to_have_text("Launch plan").await?;
    expect(&position)
        .to_have_text("1 / 3 · Launch plan")
        .await?;
    expect(&strip).to_have_text("Launch plan").await?;
    expect(&page.locator("#vrecent-list a"))
        .to_have_count(3)
        .await?;
    expect(&page.locator("#vrecent-pager"))
        .to_be_hidden()
        .await?;
    page.keyboard().press("ArrowRight").await?;
    expect(&position)
        .to_have_text("2 / 3 · Launch plan")
        .await?;
    page.locator("#vrecent-list a").nth(2).click().await?;
    expect(&position)
        .to_have_text("3 / 3 · Launch plan")
        .await?;
    back.click().await?;
    expect(&page.locator("#page-title"))
        .to_have_text("Launch plan")
        .await?;
    expect(&cards).to_have_count(3).await?;

    // A search is a list too, and returning keeps it.
    page.goto("/").await?;
    page.locator("#q").fill("launch").await?;
    // The folder's name matches the search as well as five titles.
    expect(&cards).to_have_count(7).await?;
    cards.nth(1).locator(".card-title a").click().await?;
    expect(&back).to_have_text("Library").await?;
    expect(&position)
        .to_have_text("2 / 7 · Search: “launch”")
        .await?;
    expect(&page.locator("#vrecent-list a"))
        .to_have_count(6)
        .await?;
    page.keyboard().press("Escape").await?;
    expect(&page.locator("#q")).to_have_value("launch").await?;
    expect(&cards).to_have_count(7).await?;

    // An artifact outside the last list falls back to its organization.
    page.goto(&format!("/{}", ids[1])).await?;
    page.evaluate("sessionStorage.removeItem('artifact-viewer-set')")
        .await?;
    page.reload().await?;
    expect(&strip).to_have_text("Recently updated").await?;
    expect(&position).to_contain_text("/ 9").await?;
    assert!(page.page_errors().is_empty(), "{:?}", page.page_errors());
    Ok(())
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
    page.goto("/?browse=1&collectionStatus=uncollected").await?;
    expect(&page.locator(".studio-scope[data-scope-view=uncollected]"))
        .to_have_attribute("aria-current", "page")
        .await?;
    let scopes = page
        .evaluate(
            r#"(() => {
              const row = document.querySelector(".studio-scopes"), current = row.querySelector("[aria-current]").getBoundingClientRect();
              return { height: row.getBoundingClientRect().height, scrolls: row.scrollWidth > row.clientWidth,
                inView: current.left >= 0 && current.right <= innerWidth, page: document.documentElement.scrollWidth <= innerWidth };
            })()"#,
        )
        .await?;
    assert!(scopes["height"].as_f64().unwrap_or(99.0) < 60.0, "{scopes}");
    for check in ["scrolls", "inView", "page"] {
        assert_eq!(scopes[check], json!(true), "{check} {scopes}");
    }
    let bell = page.locator("#notif-toggle");
    expect(&bell)
        .to_have_attribute("href", "/?browse=1&inbox=1")
        .await?;
    bell.click().await?;
    expect(&page.locator("#feedback-inbox"))
        .to_be_visible()
        .await?;
    expect(&page.get_by_role(Role::new("heading").exact_name("Feedback inbox")))
        .to_be_visible()
        .await?;
    let bounds = page
        .locator(".feedback-inbox")
        .bounding_box()
        .await?
        .expect("feedback inbox");
    assert!(
        bounds.x >= 0.0 && bounds.x + bounds.width <= client_width,
        "{bounds:?}"
    );
    expect(&page.locator("#notif-seen")).to_be_visible().await?;
    assert!(
        !page
            .requests()
            .iter()
            .any(|request| request.url.ends_with("/notifications/seen"))
    );
    page.goto("/?browse=1&view=favorites").await?;
    expect(&page.locator("#page-title"))
        .to_have_text("Favorites")
        .await?;
    page.locator("#notif-toggle").click().await?;
    // The link is a plain Library link until the new page's script has run.
    browser_tests::poll(
        "the inbox return link",
        || {
            page.evaluate(
                r#"(() => { const target = new URL(document.querySelector(".feedback-inbox .inbox-back").href);
                    return target.pathname + target.search; })()"#,
            )
        },
        |href: &Value| *href == json!("/?browse=1&view=favorites"),
    )
    .await?;
    page.locator(".feedback-inbox .inbox-back").click().await?;
    expect(&page.locator("#page-title"))
        .to_have_text("Favorites")
        .await?;
    page.goto(&format!(
        "/?browse=1&folders=1&org={}",
        encode_component(&t.org)
    ))
    .await?;
    expect(&page.locator("#q")).to_be_hidden().await?;
    expect(&page.locator("#folders-page"))
        .to_be_visible()
        .await?;
    expect(&page.locator("[data-folder-view=reel]"))
        .to_have_attribute("aria-pressed", "true")
        .await?;
    page.locator("[data-folder-view=sheets]").click().await?;
    expect(&page.locator("[data-folder-view=sheets]"))
        .to_have_attribute("aria-pressed", "true")
        .await?;
    page.locator("#folders-page .inbox-back").click().await?;
    expect(&page.locator("#q")).to_be_visible().await?;
    expect(&page.locator("#org-filter"))
        .to_have_value(&t.org)
        .await?;
    expect(&page.locator("#folders-page"))
        .to_be_hidden()
        .await?;
    expect(&page.locator("#page-title"))
        .to_have_text("All artifacts")
        .await?;

    // Each detour returns to Folders first, then to the filtered Library.
    page.goto(&format!(
        "/?browse=1&view=favorites&org={}&q=Juniper&sort=title",
        encode_component(&t.org)
    ))
    .await?;
    for (via, back) in [
        ("#notif-toggle", ".feedback-inbox .inbox-back"),
        ("[data-ui=nav-administration]", ".settings-back"),
    ] {
        page.locator("#workspace-nav-toggle").click().await?;
        page.locator("#workspace-nav [data-gallery-folders]")
            .click()
            .await?;
        page.locator("[data-folder-view=sheets]").click().await?;
        if back == ".settings-back" {
            page.locator("#workspace-nav-toggle").click().await?;
        }
        page.locator(via).click().await?;
        page.locator(back).click().await?;
        expect(&page.locator("[data-folder-view=sheets]"))
            .to_have_attribute("aria-pressed", "true")
            .await?;
        page.locator("#folders-page .inbox-back").click().await?;
        expect(&page.locator("#page-title"))
            .to_have_text("Favorites")
            .await?;
        expect(&page.locator("#q")).to_have_value("Juniper").await?;
        expect(&page.locator("#sort"))
            .to_have_value("title")
            .await?;
        expect(&page.locator("#org-filter"))
            .to_have_value(&t.org)
            .await?;
    }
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
    let category = toolbar.get_by_label("Filter by category");
    expect(&category).to_be_visible().await?;
    expect(&page.locator(".folder-views"))
        .to_be_visible()
        .await?;
    category.focus().await?;
    page.keyboard().press("Tab").await?;
    expect(&toolbar.get_by_label("Sort artifacts"))
        .to_be_focused()
        .await?;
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
    expect(&page.locator("dialog#library-view-menu:modal"))
        .to_be_visible()
        .await?;
    expect(&page.locator(r#"[data-library-view="all"]"#))
        .to_have_attribute("aria-pressed", "true")
        .await?;
    page.keyboard().press("Escape").await?;
    expect(&view).to_be_focused().await?;
    page.keyboard().press("/").await?;
    expect(&page.get_by_role("searchbox"))
        .to_be_focused()
        .await?;

    // Force the fast Escape → / ordering within one task, before the queued close event.
    page.evaluate(
        r#"new Promise(resolve => {
            const menu = document.getElementById('library-view-menu');
            const toggle = document.getElementById('library-view-toggle');
            toggle.focus();
            toggle.click();
            menu.addEventListener('close', () => resolve(true), { once: true });
            menu.close();
            document.getElementById('q').focus();
        })"#,
    )
    .await?;
    expect(&page.get_by_role("searchbox"))
        .to_be_focused()
        .await?;

    page.locator("[data-ui=nav-artifacts]").click().await?;
    expect(&page.locator("#page-title"))
        .to_have_text("All artifacts")
        .await?;
    page.locator("#q").fill("Juniper").await?;
    let favorites_href = page
        .locator(r#"[data-filter-view="favorites"]"#)
        .get_attribute("href")
        .await?
        .unwrap_or_default();
    assert!(!favorites_href.contains("q="), "{favorites_href}");
    assert!(!favorites_href.contains("category="), "{favorites_href}");
    page.locator("[data-ui=nav-personal-settings]")
        .click()
        .await?;
    expect(&page.locator("#account-appearance"))
        .to_be_visible()
        .await?;
    page.locator(r#"[data-filter-view="favorites"]"#)
        .click()
        .await?;
    expect(&page.locator("#page-title"))
        .to_have_text("Favorites")
        .await?;
    expect(&page.locator("#account-appearance"))
        .to_be_hidden()
        .await?;
    expect(&page.locator("#page-title")).to_be_visible().await?;
    expect(&page.locator("#q")).to_have_value("").await?;
    page.locator("[data-ui=nav-personal-settings]")
        .click()
        .await?;
    expect(&page.locator("#account-appearance"))
        .to_be_visible()
        .await?;
    page.go_back().await?;
    expect(&page.locator("#account-appearance"))
        .to_be_hidden()
        .await?;
    page.locator("#library-view-toggle").click().await?;
    page.locator(r#"[data-library-view="ribbons"]"#)
        .click()
        .await?;
    expect(&page.locator("#folders-page"))
        .to_be_visible()
        .await?;
    expect(&page.locator("#folders-page [data-folder-view='ribbons']"))
        .to_have_attribute("aria-pressed", "true")
        .await?;
    let folder_url = page.url();
    assert!(folder_url.contains("folders=1"), "{folder_url}");
    assert!(folder_url.contains("libraryView=ribbons"), "{folder_url}");
    page.locator("#folders-page .inbox-back").click().await?;
    expect(&page.locator("#folders-page"))
        .to_be_hidden()
        .await?;
    expect(&page.locator("#page-title"))
        .to_have_text("All artifacts")
        .await?;
    page.locator("#library-view-toggle").click().await?;
    page.locator(r#"[data-library-view="sheets"]"#)
        .click()
        .await?;
    expect(&page.locator("#folders-page"))
        .to_be_visible()
        .await?;
    expect(&page.locator("#folders-page [data-folder-view='sheets']"))
        .to_have_attribute("aria-pressed", "true")
        .await?;
    page.locator("[data-filter-view=favorites]").click().await?;
    expect(&page.locator("#page-title"))
        .to_have_text("Favorites")
        .await?;
    assert!(!page.url().contains("libraryView="));
    assert!(!page.url().contains("folders="));
    expect(&page.locator("#collection-surface"))
        .to_be_hidden()
        .await?;
    page.locator("#q").fill("Juniper").await?;
    page.locator(".folder-views").click().await?;
    expect(&page.locator("#folders-page"))
        .to_be_visible()
        .await?;
    expect(&page.locator("[data-folder-view=reel]"))
        .to_have_attribute("aria-pressed", "true")
        .await?;
    let return_url = page
        .locator("#folders-page .inbox-back")
        .get_attribute("href")
        .await?
        .expect("folder return link");
    assert!(return_url.contains("view=favorites"), "{return_url}");
    page.locator("#folders-page .inbox-back").click().await?;
    expect(&page.locator("#q")).to_have_value("Juniper").await?;
    expect(&page.locator("#page-title"))
        .to_have_text("Favorites")
        .await?;
    Ok(())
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
    expect(&filter_category.locator("option"))
        .to_have_texts(&["Category", "Destination only (0)", "+ Category"])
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
    card.locator(".menu-move").click().await?;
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
    expect(&page.locator("#move-copy"))
        .to_contain_text("public share links will be revoked")
        .await?;
    page.locator("#move-confirm").click().await?;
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

    // The Library viewer has the workspace bell on wide screens.
    page.set_viewport(1440, 900, 1.0).await?;
    page.locator("#q").fill(&title).await?;
    open.click().await?;
    page.locator(".artifact-workspace-header .viewer-inbox")
        .click()
        .await?;
    expect(&page.locator("#feedback-inbox"))
        .to_be_visible()
        .await?;
    page.locator(".feedback-inbox .inbox-back").click().await?;
    expect(&page.locator(".vhome")).to_be_visible().await?;
    assert!(
        page.url().ends_with(viewer_href.as_str()),
        "inbox return lost the viewer URL: {} != {viewer_href}",
        page.url()
    );
    page.keyboard().press("Escape").await?;
    expect(&page.locator("#q")).to_have_value(&title).await?;
    open.click().await?;
    expect(&page.locator(".vhome")).to_be_visible().await?;
    page.keyboard().press("/").await?;
    expect(&page.locator("#q")).to_be_focused().await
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
    // The grid shows the facts and the version shortcut without a switch to list.
    page.locator(r#".layout-toggle [data-layout="grid"]"#)
        .click()
        .await?;
    expect(&page.locator("#artifact-grid"))
        .to_have_attribute("data-layout", "grid")
        .await?;
    expect(&results.first().locator(".facts .view-badge"))
        .to_be_visible()
        .await?;
    expect(&results.first().locator(".facts"))
        .to_contain_text("10 views")
        .await?;
    expect(&results.first().locator(".card-history"))
        .to_be_visible()
        .await?;
    expect(&results.first().locator(".card-history"))
        .to_have_attribute("href", &format!("/{hot}?panel=history"))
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
    expect(&page.locator("#count > :first-child"))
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
    let original_url = page.url().to_owned();
    let review = card.locator(".card-review");
    review.press("Enter").await?;
    expect(&page.locator("#inspector-feedback"))
        .to_be_visible()
        .await?;
    assert_eq!(page.url(), original_url);
    expect(&page.locator("#vframe")).to_have_count(0).await?;
    page.locator("#vfb-compose-open").click().await?;
    page.locator("#vfb-body").fill("A gallery note").await?;
    page.locator(".vfb-send").click().await?;
    expect(&page.locator(".vfb-item"))
        .to_contain_text("A gallery note")
        .await?;
    page.keyboard().press("Escape").await?;
    expect(&review).to_be_focused().await?;
    expect(&card).to_be_visible().await?;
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
                // The drawer keeps the same Library-first order as the desktop rail.
                let starters = drawer.locator("[data-ui=nav-starters]");
                starters.focus().await?;
                page.keyboard().press("Tab").await?;
                expect(&drawer.locator("[data-ui=nav-administration]"))
                    .to_be_focused()
                    .await?;
                drawer.locator("#workspace-nav-close").focus().await?;
                for selector in ["#org-filter", "[data-ui=nav-artifacts]"] {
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
    // A short viewport forces the same overflow as a long folder list.
    for width in [1280, 390] {
        page.set_viewport(width, 360, 1.0).await?;
        page.goto(&library).await?;
        if width == 390 {
            page.locator("#workspace-nav-toggle").click().await?;
        }
        expect(&page.locator("#workspace-nav .workspace-account"))
            .to_be_visible()
            .await?;
        let pinned = page
            .evaluate(
                r#"(() => {
                    const account = document.querySelector('#workspace-nav .workspace-account');
                    const last = document.querySelector('#workspace-nav [data-open-personal]');
                    const nav = document.querySelector('#workspace-nav nav');
                    nav.scrollTop = 0;
                    const before = account.getBoundingClientRect();
                    const overflow = last.getBoundingClientRect().bottom > before.top;
                    nav.scrollTop = nav.scrollHeight;
                    const after = account.getBoundingClientRect();
                    return overflow && Math.abs(before.bottom - innerHeight) <= 1
                        && before.top === after.top && last.getBoundingClientRect().bottom <= after.top;
                })()"#,
            )
            .await?;
        assert_eq!(pinned, json!(true), "account moved at {width}px");
        if width == 390 {
            page.keyboard().press("Escape").await?;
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
        "#category-filter",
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

// ---------------------------------------------------------------------------------------------
// workspace-gallery: the Library and Studio Browse surfaces of the same gallery.

const WORKSPACE_SPEC: &str = "workspace-gallery";
const APPEARANCE: &str = "/api/me/appearance";

fn workspace_cases() -> Vec<Case> {
    vec![
        e2e_case!(
            WORKSPACE_SPEC,
            "library light captures a member's real organization at 320, 390 and 1440",
            library_light_captures
        ),
        e2e_case!(
            WORKSPACE_SPEC,
            "library dark captures a member's real organization at 320, 390 and 1440",
            library_dark_captures
        ),
        e2e_case!(
            WORKSPACE_SPEC,
            "library grid switches to large two-column previews, keeps card facts and opens history by keyboard",
            library_large_previews
        ),
        e2e_case!(
            WORKSPACE_SPEC,
            "an administrator's grid cards show aggregate reactions and review status at both addresses",
            admin_grid_captures
        ),
        e2e_case!(
            WORKSPACE_SPEC,
            "browse keeps admin scope and folders on narrow screens",
            admin_browse
        ),
    ]
}

struct GalleryFixture {
    member: Identity,
    org: String,
    thumbnails: Vec<(String, Vec<u8>)>,
    ids: Vec<String>,
}

async fn enroll_member(t: &Ctx, email: &str, org: &str) -> Result<Identity, Error> {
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

async fn create_org(t: &Ctx, name: &str) -> Result<(), Error> {
    let created = t
        .api("POST", "/settings/orgs", Some(json!({"name": name})))
        .await?;
    assert!(created.ok(), "{}", created.text());
    Ok(())
}

async fn set_appearance(t: &Ctx, identity: &Identity, value: Value) -> Result<(), Error> {
    let reply = t
        .request_as(identity)
        .send(
            "PATCH",
            APPEARANCE,
            Some(browser_tests::http::Body::Json(value)),
            &[
                ("X-Artifact-Mutation", "1"),
                ("Sec-Fetch-Site", "same-origin"),
            ],
        )
        .await?;
    assert_eq!(reply.status, 200, "{}", reply.text());
    Ok(())
}

/// One fixture artifact with a high-contrast cover: `ink` on `background`, with `accent` rules.
struct Cover {
    title: &'static str,
    category: &'static str,
    description: &'static str,
    kicker: &'static str,
    background: &'static str,
    ink: &'static str,
    accent: &'static str,
    stats: [(&'static str, &'static str); 3],
}

const COVERS: [Cover; 4] = [
    Cover {
        title: "Juniper Pass trail",
        category: "Guides",
        description: "A high-country day hike with a lakeside detour and two water stops.",
        kicker: "Trail guide · Overlook loop",
        background: "#1f3d36",
        ink: "#fff6e6",
        accent: "#f0b469",
        stats: [("Distance", "9.2 km"), ("Climb", "640 m"), ("Time", "4 h")],
    },
    Cover {
        title: "Capacity monitor",
        category: "Dashboards",
        description: "CPU, memory and cluster load across four regions, refreshed hourly.",
        kicker: "Cluster health · Live",
        background: "#12252a",
        ink: "#eaf7f2",
        accent: "#5cc2a5",
        stats: [("CPU", "68%"), ("Memory", "74%"), ("Nodes", "12")],
    },
    Cover {
        title: "Field notes on fennel",
        category: "Guides",
        description: "An illustrated field guide to wild fennel along the coast path.",
        kicker: "Field notes · Botany",
        background: "#f6f0df",
        ink: "#1d2a1c",
        accent: "#4f6f36",
        stats: [("Plates", "14"), ("Sites", "6"), ("Season", "Late summer")],
    },
    Cover {
        title: "Launch calendar",
        category: "Planning",
        description: "Milestones and owners for the spring launch, week by week.",
        kicker: "Spring launch · Planning",
        background: "#f2eefb",
        ink: "#221b3a",
        accent: "#5a45a8",
        stats: [("Milestones", "9"), ("Owners", "5"), ("Launch", "May 12")],
    },
];

fn cover_html(cover: &Cover) -> String {
    let Cover {
        title,
        kicker,
        background,
        ink,
        accent,
        stats,
        ..
    } = cover;
    let stats = stats
        .iter()
        .map(|(label, value)| {
            format!("<article><span>{label}</span><strong>{value}</strong></article>")
        })
        .collect::<String>();
    format!(
        r#"<!doctype html><html lang="en"><meta charset="utf-8"><title>{title}</title>
<style>
  body {{ margin:0; min-height:100vh; background:{background}; color:{ink}; font:26px system-ui, sans-serif }}
  header {{ padding:56px 72px 20px; border-top:14px solid {accent} }}
  p {{ margin:0; color:{accent}; font-weight:700; letter-spacing:.16em; font-size:20px; text-transform:uppercase }}
  h1 {{ margin:16px 0 0; font:600 86px/1 Georgia, serif; letter-spacing:-.02em }}
  main {{ display:grid; grid-template-columns:repeat(3, 1fr); gap:22px; padding:28px 72px }}
  article {{ padding:22px 24px; border:3px solid {accent}; border-radius:18px }}
  span {{ display:block; font-size:20px; letter-spacing:.08em; text-transform:uppercase }}
  strong {{ display:block; margin-top:10px; font:700 52px/1.05 Georgia, serif }}
</style><header><p>{kicker}</p><h1>{title}</h1></header><main>{stats}</main></html>"#
    )
}

/// A plain cover for artifacts that only need an identity in the gallery.
fn simple_cover(title: &'static str, category: &'static str) -> String {
    cover_html(&Cover {
        title,
        category,
        description: "",
        kicker: category,
        background: "#1f3d36",
        ink: "#fff6e6",
        accent: "#f0b469",
        stats: [("Status", "Draft"), ("Owner", "Team"), ("Pages", "3")],
    })
}

/// Publish with a real description; the shared helper always supplies a placeholder.
async fn publish_described(t: &Ctx, key: &str, cover: &Cover) -> Result<String, Error> {
    let reply = t
        .mcp_call(
            key,
            "publish_artifact",
            json!({
                "title": cover.title,
                "description": cover.description,
                "html": cover_html(cover),
                "category": cover.category,
            }),
        )
        .await?;
    let text = reply.json();
    let text = text
        .pointer("/result/content/0/text")
        .and_then(Value::as_str)
        .unwrap_or("{}")
        .to_owned();
    let artifact: Value = serde_json::from_str(&text)
        .map_err(|error| Error::Protocol(format!("publish_artifact returned {text:?}: {error}")))?;
    Ok(artifact["id"].as_str().expect("fixture id").to_owned())
}

async fn member_post(t: &Ctx, member: &Identity, path: &str, body: Value) -> Result<(), Error> {
    let reply = t
        .request_as(member)
        .send(
            "POST",
            path,
            Some(browser_tests::http::Body::Json(body)),
            &[
                ("X-Artifact-Mutation", "1"),
                ("Sec-Fetch-Site", "same-origin"),
            ],
        )
        .await?;
    assert!(reply.ok(), "{path}: {} {}", reply.status, reply.text());
    Ok(())
}

/// Publish a real two-organization fixture and enroll a member of the first organization.
/// Juniper Pass gets a second revision and views; the member favorites Field notes and marks
/// Capacity monitor as needing work, so cards carry real facts and personal status.
async fn gallery_fixture(t: &Ctx, page: &Page, label: &str) -> Result<GalleryFixture, Error> {
    let org = format!("{}-{label}", t.org);
    let other = format!("{}-{label}-x", t.org);
    create_org(t, &org).await?;
    create_org(t, &other).await?;
    let member = enroll_member(t, &format!("{label}-member@example.test"), &org).await?;
    let key = t.publisher_key_for_org(&org).await?;
    let mut thumbnails = Vec::new();
    let mut ids = Vec::new();
    page.set_viewport(1200, 640, 1.0).await?;
    for cover in &COVERS {
        let id = publish_described(t, &key, cover).await?;
        // The e2e server disables the renderer. Render each published fixture locally to
        // supply its cover for the comparison captures only.
        page.set_content(&cover_html(cover)).await?;
        thumbnails.push((id.clone(), page.screenshot().await?));
        ids.push(id);
    }
    let revised = t
        .mcp_call(
            &key,
            "update_artifact",
            json!({"id": ids[0], "html": format!("{}<!-- second revision -->", cover_html(&COVERS[0]))}),
        )
        .await?;
    assert!(revised.ok(), "{}", revised.status);
    let viewer = t.request_as(&member);
    for (id, views) in [(&ids[0], 3), (&ids[1], 2), (&ids[2], 1)] {
        for _ in 0..views {
            assert_eq!(viewer.get(&format!("/{id}")).await?.status, 200);
        }
    }
    member_post(
        t,
        &member,
        &format!("/{}/react", ids[2]),
        json!({"favorite": true, "vote": 1}),
    )
    .await?;
    member_post(
        t,
        &member,
        &format!("/{}/react", ids[1]),
        json!({"favorite": false, "vote": -1}),
    )
    .await?;
    let foreign = t.publisher_key_for_org(&other).await?;
    t.publish(
        &foreign,
        "Northwind quarterly report",
        &simple_cover("Northwind", "Reports"),
        Some("Reports"),
    )
    .await?;
    Ok(GalleryFixture {
        member,
        org,
        thumbnails,
        ids,
    })
}

async fn serve_thumbnails(t: &Ctx, page: &Page, fixture: &GalleryFixture) -> Result<(), Error> {
    for (id, png) in &fixture.thumbnails {
        let png = png.clone();
        page.route(&format!("{}/thumbnails/{id}?", t.base_url()), move |_| {
            Response::ok("image/png", png.clone())
        })
        .await?;
    }
    Ok(())
}

async fn settle(page: &Page) -> Result<(), Error> {
    page.mouse().move_to(1.0, 1.0, 1).await?;
    page.evaluate(
        r#"(async () => {
        await document.fonts.ready;
        const shown = image => image.getBoundingClientRect().top < innerHeight && image.getClientRects().length;
        await Promise.all(Array.from(document.querySelectorAll('#artifact-grid .card:not([hidden]) .pv'))
          .filter(shown)
          .map(image => Promise.race([image.decode().catch(() => {}), new Promise(done => setTimeout(done, 2000))])));
        // Chrome can suspend offscreen preview transitions under content-visibility: auto.
        // As with image decoding, only the visible cards need to settle for this capture.
        await Promise.all(document.getAnimations().filter(animation =>
          animation.effect.getTiming().iterations === 1 && shown(animation.effect.target)
        ).map(animation => animation.finished.catch(() => {})));
        return true;
    })()"#,
    )
    .await?;
    Ok(())
}

async fn capture_evidence(page: &Page, name: &str) -> Result<(), Error> {
    settle(page).await?;
    capture_library(
        page,
        &Path::new(env!("CARGO_TARGET_TMPDIR")).join("ui-evidence"),
        name,
    )
    .await
}

async fn check_page_width(page: &Page, label: &str) -> Result<(), Error> {
    let widths = page
        .evaluate(
            r#"({ page: document.documentElement.clientWidth, content: document.documentElement.scrollWidth })"#,
        )
        .await?;
    assert!(
        widths["content"].as_u64() <= widths["page"].as_u64().map(|width| width + 1),
        "{label} {widths}"
    );
    Ok(())
}

/// Capture one layout and theme of a member's real organization. The member never sees the
/// second organization's publication. Every width is checked for horizontal overflow.
async fn capture_layout(t: Ctx, layout: &str, theme: &str, label: &str) -> Result<(), Error> {
    let setup = t.page().await?;
    let fixture = gallery_fixture(&t, &setup, label).await?;
    let page = t.page_as(fixture.member.clone()).await?;
    serve_thumbnails(&t, &page, &fixture).await?;
    set_appearance(
        &t,
        &fixture.member,
        json!({"libraryTheme": theme, "studioTheme": theme}),
    )
    .await?;
    let route = "/";
    for (width, height) in [
        (1440, 920),
        (1024, 768),
        (768, 1024),
        (390, 844),
        (320, 760),
    ] {
        page.set_viewport(width, height, 1.0).await?;
        page.goto(route).await?;
        let root = page.locator("html");
        expect(&root)
            .to_have_attribute("data-workspace-layout", layout)
            .await?;
        expect(&root).to_have_attribute("data-theme", theme).await?;
        expect(
            &page
                .locator(".card-title")
                .get_by_text("Juniper Pass trail"),
        )
        .to_be_visible()
        .await?;
        assert_eq!(
            page.evaluate("document.body.textContent.includes('Northwind')")
                .await?,
            json!(false)
        );
        check_page_width(&page, &format!("{layout} {width} {theme}")).await?;
        check_grid_cards(&page, &fixture, false).await?;
        check_starter_shortcut(&page).await?;
        if layout == "library" && width > 910 {
            check_rail_identity(&page, &format!("{label}-member@example.test")).await?;
        }
        if [1440, 390, 320].contains(&width) {
            capture_evidence(
                &page,
                &format!("workspace-gallery-{layout}-{theme}-{width}.png"),
            )
            .await?;
        }
    }

    Ok(())
}

/// The artifact grid offers the saved preview size from its own View menu. Large gives two
/// desktop columns and one on phones, survives a reload, and still enlarges Ribbons previews.
/// The version shortcut follows the title in keyboard order and opens the history panel.
async fn large_previews_and_history(
    t: Ctx,
    layout: &str,
    theme: &str,
    label: &str,
) -> Result<(), Error> {
    let setup = t.page().await?;
    let fixture = gallery_fixture(&t, &setup, label).await?;
    let page = t.page_as(fixture.member.clone()).await?;
    serve_thumbnails(&t, &page, &fixture).await?;
    set_appearance(
        &t,
        &fixture.member,
        json!({"libraryTheme": theme, "studioTheme": theme}),
    )
    .await?;
    let route = "/";
    page.set_viewport(1440, 920, 1.0).await?;
    page.goto(route).await?;
    expect(&page.locator("html"))
        .to_have_attribute("data-collection-density", "compact")
        .await?;
    assert_eq!(grid_columns(&page).await?, 3, "{layout} compact grid");

    // The artifact grid itself offers Large, without a detour through a folder view.
    set_preview_size(&page, "large").await?;
    assert_eq!(grid_columns(&page).await?, 2, "{layout} large grid");
    check_grid_cards(&page, &fixture, false).await?;
    check_page_width(&page, &format!("{layout} large 1440")).await?;
    capture_evidence(
        &page,
        &format!("workspace-gallery-{layout}-{theme}-large-previews-1440.png"),
    )
    .await?;

    // The saved size returns after a reload and List keeps its single column.
    page.goto(route).await?;
    expect(&page.locator("html"))
        .to_have_attribute("data-collection-density", "large")
        .await?;
    assert_eq!(grid_columns(&page).await?, 2, "{layout} large after reload");
    set_grid_layout(&page, "list").await?;
    assert_eq!(grid_columns(&page).await?, 1, "{layout} large list");
    assert!(
        size_row_hidden(&page).await?,
        "{layout} list offers no grid previews"
    );
    set_grid_layout(&page, "grid").await?;
    assert_eq!(grid_columns(&page).await?, 2, "{layout} large grid again");

    // Phones keep one column and fit the page.
    for (width, height) in [(390, 844), (320, 760)] {
        page.set_viewport(width, height, 1.0).await?;
        assert_eq!(grid_columns(&page).await?, 1, "{layout} large {width}");
        check_page_width(&page, &format!("{layout} large {width}")).await?;
        check_grid_cards(&page, &fixture, false).await?;
    }
    page.set_viewport(1440, 920, 1.0).await?;

    // Ribbons still uses the same saved size, then Compact restores three columns.
    choose_presentation(&page, "ribbons").await?;
    assert!(
        !size_row_hidden(&page).await?,
        "{layout} ribbons keeps preview size"
    );
    expect(&page.locator("#folders-page"))
        .to_be_visible()
        .await?;
    expect(&page.locator("[data-folder-view=ribbons]"))
        .to_have_attribute("aria-pressed", "true")
        .await?;
    page.go_back().await?;
    expect(&page.locator("#folders-page"))
        .to_be_hidden()
        .await?;
    assert_eq!(
        grid_columns(&page).await?,
        2,
        "{layout} large after Folders"
    );
    set_preview_size(&page, "compact").await?;
    assert_eq!(
        grid_columns(&page).await?,
        3,
        "{layout} compact after reset"
    );

    // The version shortcut follows the title in keyboard order and opens the history panel.
    let juniper = card(&page, &fixture.ids[0]);
    juniper.locator(".card-title a").focus().await?;
    page.keyboard().press("Tab").await?;
    let history = juniper.locator(".card-history");
    expect(&history).to_be_focused().await?;
    page.keyboard().press("Enter").await?;
    expect(&page.locator("#vinspector:modal .vhist-item.current"))
        .to_be_visible()
        .await?;
    page.keyboard().press("Escape").await?;
    wait_for_path(&page, "/").await?;
    expect(&history).to_be_focused().await?;
    Ok(())
}

/// Switch the artifact grid between grid and list and wait for the saved preference.
async fn set_grid_layout(page: &Page, layout: &str) -> Result<(), Error> {
    let saved = page.wait_for_response(|response| {
        response.url.ends_with("/gallery/preferences") && response.request.method == "PUT"
    });
    page.locator(&format!(r#".layout-toggle [data-layout="{layout}"]"#))
        .click()
        .await?;
    assert_eq!(saved.await?.status, 200);
    expect(&page.locator("#artifact-grid"))
        .to_have_attribute("data-layout", layout)
        .await
}

/// Whether the View menu currently omits the preview size row.
async fn size_row_hidden(page: &Page) -> Result<bool, Error> {
    let hidden = page
        .evaluate("document.getElementById('library-view-size').hidden")
        .await?;
    Ok(hidden == json!(true))
}

/// Count the artifact grid's rendered columns.
async fn grid_columns(page: &Page) -> Result<usize, Error> {
    let columns = page
        .evaluate(
            "getComputedStyle(document.getElementById('artifact-grid')).gridTemplateColumns.trim().split(/\\s+/).length",
        )
        .await?;
    Ok(columns.as_u64().unwrap_or(0) as usize)
}

fn card<'p>(page: &'p Page, id: &str) -> browser_tests::Locator<'p> {
    page.locator(&format!(r#"#artifact-grid .card[data-id="{id}"]"#))
}

/// Grid cards show the full hierarchy without switching to list: organization and category,
/// title, supplied description, server-provided facts, the version shortcut, the publisher
/// line and the actions. A member sees their own votes, never the aggregate reactions.
async fn check_grid_cards(page: &Page, fixture: &GalleryFixture, admin: bool) -> Result<(), Error> {
    expect(&page.locator("#artifact-grid"))
        .to_have_attribute("data-layout", "grid")
        .await?;
    let juniper = card(page, &fixture.ids[0]);
    expect(&juniper.locator(".card-overline .org-tag"))
        .to_contain_text("Guides")
        .await?;
    expect(&juniper.locator(".desc")).to_be_visible().await?;
    expect(&juniper.locator(".desc"))
        .to_have_text(COVERS[0].description)
        .await?;
    expect(&juniper.locator(".facts")).to_be_visible().await?;
    expect(&juniper.locator(".facts .view-badge"))
        .to_have_text("3 views")
        .await?;
    let history = juniper.locator(".card-history");
    expect(&history).to_be_visible().await?;
    expect(&history).to_have_text("v2").await?;
    expect(&history)
        .to_have_attribute("href", &format!("/{}?panel=history", fixture.ids[0]))
        .await?;
    expect(&juniper.locator(".card-byline time"))
        .to_be_visible()
        .await?;
    for action in ["favorite", "share", "more"] {
        expect(&juniper.locator(&format!(r#"[data-action="{action}"]"#)))
            .to_be_visible()
            .await?;
    }
    let capacity = card(page, &fixture.ids[1]);
    let notes = card(page, &fixture.ids[2]);
    if admin {
        expect(&capacity.locator(".sentiment"))
            .to_have_attribute(
                "aria-label",
                "Aggregate reactions: 0 favorites, 0 positive, 1 negative",
            )
            .await?;
        expect(&notes.locator(".sentiment"))
            .to_have_attribute(
                "aria-label",
                "Aggregate reactions: 1 favorites, 1 positive, 0 negative",
            )
            .await?;
        expect(&capacity.locator(".card-review"))
            .to_have_text("Needs review")
            .await?;
        expect(&capacity.locator(".your-vote"))
            .to_have_count(0)
            .await?;
    } else {
        expect(&page.locator("#artifact-grid .sentiment"))
            .to_have_count(0)
            .await?;
        // The member's needs-work vote appears once, as the review link in the footer.
        expect(&capacity.locator(".card-footer .card-review"))
            .to_have_text("Needs work")
            .await?;
        expect(&capacity.locator(".your-vote.negative"))
            .to_be_hidden()
            .await?;
        expect(&notes.locator(".your-vote.positive"))
            .to_have_text("Approved")
            .await?;
        expect(&notes.locator(r#"[data-action="favorite"]"#))
            .to_have_attribute("aria-pressed", "true")
            .await?;
    }
    expect(&capacity.locator(".desc"))
        .to_have_text(COVERS[1].description)
        .await?;
    expect(&capacity.locator(".facts .view-badge"))
        .to_have_text("2 views")
        .await?;
    expect(&notes.locator(".facts .view-badge"))
        .to_have_text("1 view")
        .await?;
    expect(&capacity.locator(".card-history"))
        .to_have_text("v1")
        .await
}

/// The starter catalogue shortcut is in the header at every width, labeled or icon-only.
async fn check_starter_shortcut(page: &Page) -> Result<(), Error> {
    let starter = page.get_by_role(Role::new("link").exact_name("Use a starter"));
    expect(&starter.first()).to_be_visible().await?;
    expect(&page.locator(r#".workspace-header [data-ui="use-starter"]"#))
        .to_have_attribute("href", "/starters?catalog=1")
        .await
}

/// A long account email stays on one line in the rail, with the full value available.
async fn check_rail_identity(page: &Page, email: &str) -> Result<(), Error> {
    let identity = page.locator(".workspace-rail .workspace-identity > strong");
    expect(&identity).to_have_text(email).await?;
    expect(&identity).to_have_attribute("title", email).await?;
    let single_line = page
        .evaluate(
            r#"(() => {
            const node = document.querySelector('.workspace-rail .workspace-identity > strong');
            return node.getBoundingClientRect().height < parseFloat(getComputedStyle(node).fontSize) * 2;
        })()"#,
        )
        .await?;
    assert_eq!(single_line, json!(true), "{email} wraps in the rail");
    Ok(())
}

async fn choose_presentation(page: &Page, view: &str) -> Result<(), Error> {
    let toggle = page.locator("#library-view-toggle");
    if toggle.get_attribute("aria-expanded").await?.as_deref() != Some("true") {
        toggle.click().await?;
    }
    page.locator(&format!(r#"[data-library-view="{view}"]"#))
        .click()
        .await?;
    expect(&toggle)
        .to_have_attribute("aria-expanded", "false")
        .await
}

async fn set_preview_size(page: &Page, size: &str) -> Result<(), Error> {
    let toggle = page.locator("#library-view-toggle");
    toggle.click().await?;
    let saved = page.wait_for_response(|response| {
        response.url.ends_with("/gallery/preferences") && response.request.method == "PUT"
    });
    page.locator(&format!(r#"[data-preview-size="{size}"]"#))
        .click()
        .await?;
    assert_eq!(saved.await?.status, 200);
    expect(&page.locator("html"))
        .to_have_attribute("data-collection-density", size)
        .await?;
    page.locator(".library-view-close").click().await?;
    expect(&toggle).to_be_focused().await?;
    Ok(())
}

async fn library_large_previews(t: Ctx) -> Result<(), Error> {
    large_previews_and_history(t, "library", "light", "wslibg").await
}

async fn library_light_captures(t: Ctx) -> Result<(), Error> {
    capture_layout(t, "library", "light", "wslibl").await
}

async fn library_dark_captures(t: Ctx) -> Result<(), Error> {
    capture_layout(t, "library", "dark", "wslibd").await
}

/// The administrator sees aggregate reactions and Needs review on the same cards.
async fn admin_grid_captures(t: Ctx) -> Result<(), Error> {
    let setup = t.page().await?;
    let fixture = gallery_fixture(&t, &setup, "wsadmgrid").await?;
    async {
        let page = t.page().await?;
        serve_thumbnails(&t, &page, &fixture).await?;
        let scope = encode_component(&fixture.org);
        // The admin account's theme stays as other suites expect it.
        for (layout, route) in [
            ("library", format!("/?org={scope}")),
            ("library", format!("/?browse=1&org={scope}")),
        ] {
            for (width, height) in [(1440, 920), (390, 844)] {
                page.set_viewport(width, height, 1.0).await?;
                page.goto(&route).await?;
                expect(&page.locator("html"))
                    .to_have_attribute("data-workspace-layout", layout)
                    .await?;
                let theme = page
                    .locator("html")
                    .get_attribute("data-theme")
                    .await?
                    .unwrap_or_default();
                check_grid_cards(&page, &fixture, true).await?;
                check_page_width(&page, &format!("admin {layout} {theme} {width}")).await?;
                if layout == "library" && width > 910 {
                    check_rail_identity(&page, "admin@example.test").await?;
                }
                capture_evidence(
                    &page,
                    &format!("workspace-gallery-{layout}-admin-grid-{theme}-{width}.png"),
                )
                .await?;
            }
        }
        Ok::<(), Error>(())
    }
    .await
}

async fn wait_for_path(page: &Page, path: &str) -> Result<(), Error> {
    let wanted = path.to_owned();
    browser_tests::poll(
        "the page address",
        || async { Ok::<_, Error>(page.url()) },
        move |url: &String| {
            url.split('?')
                .next()
                .is_some_and(|base| base.ends_with(&wanted))
        },
    )
    .await
    .map(|_| ())
}

async fn hide(t: &Ctx, id: &str) -> Result<(), Error> {
    let reply = t
        .api(
            "POST",
            &format!("/{id}/visibility"),
            Some(json!({"hidden": true})),
        )
        .await?;
    assert_eq!(reply.status, 200, "{}", reply.text());
    Ok(())
}

async fn admin_browse(t: Ctx) -> Result<(), Error> {
    let first = format!("{}-wsadm", t.org);
    let second = format!("{}-wsadm-x", t.org);
    create_org(&t, &first).await?;
    create_org(&t, &second).await?;
    let member = enroll_member(&t, "wsadm-member@example.test", &first).await?;
    let first_key = t.publisher_key_for_org(&first).await?;
    let second_key = t.publisher_key_for_org(&second).await?;
    let home = t
        .publish(
            &first_key,
            "Admin scope home",
            &simple_cover("Home", "Guides"),
            None,
        )
        .await?;
    let home = home["id"].as_str().expect("home id").to_owned();
    let away = t
        .publish(
            &second_key,
            "Admin scope away",
            &simple_cover("Away", "Reports"),
            None,
        )
        .await?;
    let away = away["id"].as_str().expect("away id");
    let hidden = t
        .publish(
            &second_key,
            "Hidden update",
            &simple_cover("Hidden", "Reports"),
            None,
        )
        .await?;
    hide(&t, hidden["id"].as_str().expect("hidden id")).await?;
    let folder = t
        .api(
            "POST",
            "/collections",
            Some(json!({"org": first, "name": "Studio shelf", "artifactIds": [home]})),
        )
        .await?;
    assert_eq!(folder.status, 201, "{}", folder.text());
    let folder_id = folder.json()["id"].as_str().expect("folder id").to_owned();

    // The admin account is shared, and a saved theme cannot be unset, so this journey leaves it alone.
    async {
        let page = t.page().await?;
        // The scope row belongs to narrow screens, whose navigation stays in the menu.
        page.set_viewport(768, 920, 1.0).await?;
        page.goto(&format!("/?browse=1&org={}", encode_component(&first)))
            .await?;
        let scope = page.locator("[data-studio-org]");
        expect(&scope).to_have_value(&first).await?;
        expect(&page.locator(r#"[data-scope-view="hidden"]"#))
            .to_be_visible()
            .await?;
        expect(&page.locator(".card-title").get_by_text("Admin scope home"))
            .to_be_visible()
            .await?;
        expect(&page.locator(".card-title").get_by_text("Admin scope away"))
            .to_be_hidden()
            .await?;
        capture_evidence(&page, "workspace-gallery-admin-768.png").await?;

        // Inline scope changes share the drawer's filter without opening it.
        scope.select_option(&[&second]).await?;
        expect(&page.locator("#workspace-drawer"))
            .to_be_hidden()
            .await?;
        expect(&page.locator("#org-filter"))
            .to_have_value(&second)
            .await?;
        expect(&page.locator(".card-title").get_by_text("Admin scope home"))
            .to_be_hidden()
            .await?;
        expect(&page.locator(".card-title").get_by_text("Admin scope away"))
            .to_be_visible()
            .await?;
        page.locator("#workspace-nav-toggle").click().await?;
        page.locator("#org-filter").select_option(&["all"]).await?;
        expect(&scope).to_have_value("all").await?;
        page.keyboard().press("Escape").await?;
        expect(&page.locator(".card-title").get_by_text("Admin scope home"))
            .to_be_visible()
            .await?;

        // Scope links keep Browse and the filter in the address.
        page.locator(r#"[data-scope-view="favorites"]"#)
            .click()
            .await?;
        expect(&page.locator("#page-title"))
            .to_have_text("Favorites")
            .await?;
        let url = page.url();
        assert!(
            url.contains("browse=1") && url.contains("view=favorites"),
            "{url}"
        );
        page.locator(r#"[data-scope-view="all"]"#).click().await?;
        expect(&page.locator("#page-title"))
            .to_have_text("All artifacts")
            .await?;

        // Folders stay in the workspace menu. Removing one keeps its artifacts.
        page.goto(&format!(
            "/?browse=1&org={}&collection={}",
            encode_component(&first),
            encode_component(&folder_id)
        ))
        .await?;
        expect(&page.locator("#page-title"))
            .to_have_text("Studio shelf")
            .await?;
        page.locator("#workspace-nav-toggle").click().await?;
        expect(&page.locator(&format!(
            r#"#workspace-drawer [data-rail-folder="{folder_id}"]"#
        )))
        .to_be_visible()
        .await?;
        page.keyboard().press("Escape").await?;
        let removed = t
            .api(
                "DELETE",
                &format!("/collections/{folder_id}?org={}", encode_component(&first)),
                None,
            )
            .await?;
        assert!(removed.ok(), "{}", removed.text());
        page.goto(&format!("/?browse=1&org={}", encode_component(&first)))
            .await?;
        expect(&page.locator(".card-title").get_by_text("Admin scope home"))
            .to_be_visible()
            .await?;
        page.set_viewport(390, 844, 1.0).await?;
        check_page_width(&page, "admin 390").await?;
        capture_evidence(&page, "workspace-gallery-admin-390.png").await?;

        // A member sees only their organization, without administration scopes.
        let viewer = t.page_as(member.clone()).await?;
        set_appearance(
            &t,
            &member,
            json!({"libraryTheme": "light", "studioTheme": "light"}),
        )
        .await?;
        viewer.set_viewport(768, 920, 1.0).await?;
        viewer.goto("/?browse=1").await?;
        expect(&viewer.locator("[data-studio-org]"))
            .to_have_count(0)
            .await?;
        expect(&viewer.locator(r#"[data-scope-view="hidden"]"#))
            .to_have_count(0)
            .await?;
        expect(
            &viewer
                .locator(".card-title")
                .get_by_text("Admin scope home"),
        )
        .to_be_visible()
        .await?;
        assert_eq!(
            viewer
                .evaluate("document.body.textContent.includes('Admin scope away')")
                .await?,
            json!(false)
        );

        // An artifact opened from a link scopes its navigation to its own organization. Another
        // choice there opens that organization's list.
        page.goto(&format!("/{away}")).await?;
        page.locator("#vmore-toggle").click().await?;
        page.locator("[data-open-navigation]").click().await?;
        let filter = page.locator("#org-filter");
        expect(&filter).to_be_enabled().await?;
        expect(&filter).to_have_value(&second).await?;
        filter.select_option(&[&first]).await?;
        expect(&scope).to_have_value(&first).await?;
        expect(&page.locator(".card-title").get_by_text("Admin scope home"))
            .to_be_visible()
            .await?;
        Ok::<(), Error>(())
    }
    .await
}
