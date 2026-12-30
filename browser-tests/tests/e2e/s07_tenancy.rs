// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Neil Blackman
//! `visibility & tenancy`, from `playwright/tests/07-tenancy.spec.mjs`.

use std::path::Path;

use browser_tests::e2e::{Case, Ctx, Identity, encode_component, unique_suffix};
use browser_tests::http::Body;
use browser_tests::{Error, Locator, Page, Role, e2e_case, expect, regex};
use serde_json::json;

const SPEC: &str = "07-tenancy";

pub fn cases() -> Vec<Case> {
    vec![
        e2e_case!(SPEC, "hide and unhide an artifact", hide_and_unhide),
        e2e_case!(
            SPEC,
            "archive artifacts, find them again and restore them",
            archive_and_restore
        ),
        e2e_case!(
            SPEC,
            "Tidy up suggests finished work once a week and records the decision",
            tidy_up
        ),
        e2e_case!(
            SPEC,
            "a nonexistent artifact and a concealed one answer identically",
            nonexistent_and_concealed
        ),
        e2e_case!(SPEC, "delete removes the artifact", delete_removes),
        e2e_case!(
            SPEC,
            "gallery eye and delete controls are admin-or-recorded-owner only",
            owner_controls
        ),
    ]
}

async fn hide_and_unhide(t: Ctx) -> Result<(), Error> {
    let key = t.publisher_key().await?;
    let artifact = t
        .publish(
            &key,
            &format!("PW Vis {}", t.org),
            "<!doctype html><h1>v</h1>",
            None,
        )
        .await?;
    let path = format!("/{}/visibility", artifact["id"].as_str().unwrap_or(""));
    let page = t.page().await?;
    page.goto(&format!("/?org={}", encode_component(&t.org)))
        .await?;
    let row = card(&page, artifact["id"].as_str().expect("artifact ID"));
    let hidden_total = page.locator(r#"[data-library-total="hidden"]"#);
    let previous = hidden_total
        .text_content()
        .await?
        .expect("hidden count")
        .parse::<usize>()
        .expect("numeric hidden count");
    for (hidden, total) in [(true, previous + 1), (false, previous)] {
        let route = path.clone();
        let change = page.wait_for_response(move |response| {
            response.url.ends_with(&route) && response.request.method == "POST"
        });
        row.locator("[data-action=more]").click().await?;
        row.locator("[data-action=visibility]").click().await?;
        if hidden {
            expect(&page.locator("#visibility-dialog:modal"))
                .to_be_visible()
                .await?;
            page.locator("#visibility-confirm").click().await?;
        } else {
            expect(&page.locator("#visibility-dialog"))
                .to_be_hidden()
                .await?;
        }
        assert_eq!(change.await?.status, 200);
        expect(&hidden_total)
            .to_have_text(&total.to_string())
            .await?;
        expect(&row)
            .to_have_attribute("data-hidden", if hidden { "1" } else { "0" })
            .await?;
        page.keyboard().press("Escape").await?;
    }
    Ok(())
}

async fn archive_and_restore(t: Ctx) -> Result<(), Error> {
    let key = t.publisher_key().await?;
    let word = format!("zephyr{}", unique_suffix());
    let mut ids = Vec::new();
    for name in ["one", "two", "three"] {
        let artifact = t
            .publish(&key, &format!("{word} {name}"), "<h1>Archive me</h1>", None)
            .await?;
        ids.push(artifact["id"].as_str().expect("artifact ID").to_owned());
    }
    let folder = t
        .api(
            "POST",
            "/collections",
            Some(json!({"org": t.org, "name": word, "artifactIds": ids})),
        )
        .await?;
    assert_eq!(folder.status, 201, "{}", folder.text());

    let page = t.page().await?;
    page.goto(&format!("/?org={}&q={word}", encode_component(&t.org)))
        .await?;
    let archived = page.locator(r#"#workspace-nav [data-library-total="archived"]"#);
    let toast = page.locator("#toast");
    let rail = page.locator("#workspace-nav");
    let folder_count = rail.locator_has_text("[data-rail-folder]", word.as_str());
    expect(&folder_count.locator("small"))
        .to_have_text("3")
        .await?;

    // One artifact from its menu, and straight back with Undo.
    let one = card(&page, &ids[0]);
    one.locator("[data-action=more]").click().await?;
    one.locator("[data-action=archive]").click().await?;
    expect(&one).to_be_hidden().await?;
    expect(&archived).to_have_text("1").await?;
    expect(&folder_count.locator("small"))
        .to_have_text("2")
        .await?;
    toast.locator("button").click().await?;
    expect(&one).to_be_visible().await?;
    expect(&toast).to_have_text("Artifact restored").await?;
    expect(&folder_count.locator("small"))
        .to_have_text("3")
        .await?;

    // Two together from the selection bar. The search then points to the archive.
    for id in &ids[..2] {
        let row = card(&page, id);
        row.hover().await?;
        row.locator("[data-collection-select]").click().await?;
    }
    page.locator("[data-bulk-archive]").click().await?;
    expect(&toast.locator("button")).to_be_visible().await?;
    expect(&page.locator("#collection-selection"))
        .to_be_hidden()
        .await?;
    expect(&card(&page, &ids[2])).to_be_visible().await?;
    let matches = page.locator("#archive-matches");
    expect(&matches).to_have_text("2 more in Archive").await?;
    matches.click().await?;
    expect(&page.locator("#page-title"))
        .to_have_text("Archive")
        .await?;
    for (id, shown) in [(&ids[0], true), (&ids[1], true), (&ids[2], false)] {
        let row = card(&page, id);
        if shown {
            expect(&row).to_be_visible().await?;
        } else {
            expect(&row).to_be_hidden().await?;
        }
    }

    // The link still opens it, and Restore there returns it to the library and its folder.
    one.locator(".card-title a").click().await?;
    let notice = page.locator("#varchived");
    expect(&notice).to_be_visible().await?;
    notice.locator("button").click().await?;
    expect(&notice).to_be_hidden().await?;
    expect(&page.locator("#vmore-toggle"))
        .to_be_focused()
        .await?;
    page.goto(&format!("/?org={}&q={word}", encode_component(&t.org)))
        .await?;
    expect(&card(&page, &ids[0])).to_be_visible().await?;
    expect(&card(&page, &ids[1])).to_be_hidden().await?;
    expect(&archived).to_have_text("1").await?;
    expect(
        &page
            .locator("#workspace-nav")
            .locator_has_text("[data-rail-folder]", word.as_str())
            .locator("small"),
    )
    .to_have_text("2")
    .await
}

async fn tidy_up(t: Ctx) -> Result<(), Error> {
    let key = t.publisher_key().await?;
    let org = encode_component(&t.org);
    let mut ids = Vec::new();
    // This category is suggested at any age, so the journey does not have to wait for weeks.
    for index in 0..5 {
        let title = format!("Finished {index} {}", unique_suffix());
        let artifact = t
            .publish(&key, &title, "<h1>Done</h1>", Some("Archive"))
            .await?;
        ids.push(artifact["id"].as_str().expect("artifact ID").to_owned());
    }

    let page = t.page().await?;
    page.goto(&format!("/?org={org}")).await?;
    let notice = page.locator("#tidy-notice");
    expect(&notice)
        .to_contain_text("Arty found 5 artifacts that look finished.")
        .await?;
    notice.locator(".tidy-review").click().await?;
    expect(&page.locator("#page-title"))
        .to_have_text("Tidy up")
        .await?;
    let shown = page.locator("#artifact-grid .card:not([hidden])");
    expect(&shown).to_have_count(5).await?;
    expect(&card(&page, &ids[0]).locator(".tidy-reason"))
        .to_have_text("Someone put it in the Archive category.")
        .await?;

    // Keep one, archive the rest. Neither is suggested again.
    let kept = card(&page, &ids[0]);
    kept.hover().await?;
    kept.locator("[data-collection-select]").click().await?;
    page.locator("[data-bulk-keep]").click().await?;
    expect(&page.locator("#toast"))
        .to_have_text("Artifact kept in the library")
        .await?;
    expect(&shown).to_have_count(4).await?;
    page.locator("[data-tidy-select]").click().await?;
    page.locator("[data-bulk-archive]").click().await?;
    expect(&page.locator("#toast"))
        .to_contain_text("4 artifacts archived")
        .await?;
    expect(&shown).to_have_count(0).await?;

    page.goto(&format!("/?org={org}")).await?;
    expect(&card(&page, &ids[0])).to_be_visible().await?;
    expect(&card(&page, &ids[1])).to_be_hidden().await?;
    expect(&page.locator(r#"#workspace-nav [data-filter-view="tidy"]"#))
        .to_be_hidden()
        .await?;
    expect(&notice).to_be_hidden().await
}

async fn nonexistent_and_concealed(t: Ctx) -> Result<(), Error> {
    const MISSING: &str = "/zzzznotreal99";
    const TITLE: &str = "Private tenancy fixture";

    // invariant 3: existence must not leak. Both must be the same 404 shape.
    let missing = t.request().get(MISSING).await?;
    assert_eq!(missing.status, 404);
    let missing_api = t.request().get("/zzzznotreal99/shares").await?;
    assert_eq!(missing_api.status, 404);
    assert!(
        missing_api.text().contains("Not found"),
        "{}",
        missing_api.text()
    );

    let key = t.publisher_key().await?;
    let artifact = t
        .publish(&key, TITLE, "<h1>Tenant fixture</h1>", None)
        .await?;
    let concealed = format!("/{}", artifact["id"].as_str().expect("artifact ID"));
    assert_eq!(t.request().get(&concealed).await?.status, 200);
    for identity in [
        Identity::Anonymous,
        Identity::email("nobody@outsider.example"),
    ] {
        let client = t.request_as(&identity);
        let absent = client.get(MISSING).await?;
        let foreign = client.get(&concealed).await?;
        assert_eq!(absent.status, 404);
        assert_eq!(foreign.status, absent.status);
        assert_eq!(foreign.body, absent.body);
        assert!(!foreign.text().contains(TITLE));
        for header in ["content-type", "cache-control", "etag"] {
            assert_eq!(foreign.header(header), absent.header(header), "{header}");
        }
    }

    for theme in ["light", "dark"] {
        let page = t.page().await?;
        page.command(
            "Emulation.setEmulatedMedia",
            json!({"features": [{"name": "prefers-color-scheme", "value": theme}]}),
        )
        .await?;
        let response = page.goto(MISSING).await?.expect("missing link response");
        assert_eq!(response.status, 404);
        expect(&page.locator(r#"main[data-ui="not-found"]"#))
            .to_be_visible()
            .await?;
        expect(&page.get_by_role(Role::new("heading").level(1)))
            .to_have_text("We couldn’t open that artifact")
            .await?;
        expect(&page.locator("#gateway-message"))
            .to_have_text("It may have been deleted, or the link is no longer valid.")
            .await?;
        assert_eq!(
            page.evaluate("getComputedStyle(document.documentElement).colorScheme")
                .await?,
            theme
        );

        for width in [1440, 1024, 768, 390, 320] {
            page.set_viewport(width, 900, 1.0).await?;
            let fits = page
                .evaluate(
                    r#"(() => {
                      const root = document.documentElement;
                      const button = document.querySelector('.go').getBoundingClientRect();
                      return root.scrollWidth <= root.clientWidth && button.left >= 0 &&
                          button.right <= root.clientWidth && button.height >= 44;
                    })()"#,
                )
                .await?;
            assert!(fits.as_bool().unwrap_or(false), "{theme} at {width}px");
            if width == 320 || width == 1440 {
                page.evaluate("document.fonts.ready.then(() => true)")
                    .await?;
                let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("ui-evidence");
                let png = page.screenshot().await?;
                std::fs::create_dir_all(&dir)
                    .and_then(|()| {
                        std::fs::write(dir.join(format!("missing-page-{theme}-{width}.png")), png)
                    })
                    .map_err(|error| Error::Protocol(format!("{}: {error}", dir.display())))?;
            }
        }

        let recovery = page.get_by_role(Role::new("link").exact_name("Back to artifacts"));
        expect(&recovery).to_have_attribute("href", "/").await?;
        page.keyboard().press("Tab").await?;
        expect(&recovery).to_be_focused().await?;
        let root = format!("{}/", t.base_url());
        let navigation =
            page.wait_for_request(move |request| request.is_navigation && request.url == root);
        page.keyboard().press("Enter").await?;
        navigation.await?;
    }
    Ok(())
}

async fn delete_removes(t: Ctx) -> Result<(), Error> {
    let key = t.publisher_key().await?;
    let artifact = t
        .publish(
            &key,
            &format!("PW Del {}", t.org),
            "<!doctype html><h1>d</h1>",
            None,
        )
        .await?;
    let id = artifact["id"].as_str().unwrap_or("").to_owned();
    let page = t.page().await?;
    page.goto(&format!("/?org={}", encode_component(&t.org)))
        .await?;
    let artifact_card = card(&page, &id);
    let total = page.locator(r#"[data-library-total="all"]"#);
    let before = total
        .text_content()
        .await?
        .expect("library total")
        .parse::<usize>()
        .expect("numeric library total");
    artifact_card.locator("[data-action=more]").click().await?;
    artifact_card
        .locator("[data-action=delete]")
        .click()
        .await?;
    let route = format!("/{id}");
    let deletion = page.wait_for_response(move |response| {
        response.url.ends_with(&route) && response.request.method == "DELETE"
    });
    page.locator("#delete-confirm").click().await?;
    let deleted = deletion.await?;
    assert!([200, 204].contains(&deleted.status), "{}", deleted.status);
    expect(&artifact_card).to_have_count(0).await?;
    expect(&total)
        .to_have_text(&(before - 1).to_string())
        .await?;
    let after = t.request().get(&format!("/{id}")).await?;
    assert_eq!(after.status, 404);
    Ok(())
}

/// `memberPage(email)`: a new context and page for `email`, on the gallery.
async fn member_page(t: &Ctx, email: &str) -> Result<Page, Error> {
    let page = t.page_as(Identity::email(email)).await?;
    page.goto(&format!("{}/", t.base_url())).await?;
    Ok(page)
}

fn card<'p>(page: &'p Page, id: &str) -> Locator<'p> {
    page.locator(&format!(r#"[data-id="{id}"]"#))
}

/// Open Share in the viewer and on the gallery card. Both show the internal link, and only a
/// viewer who can manage the artifact sees the public link controls or requests the links.
/// Ends on the gallery with the dialog closed.
async fn check_share_panels(page: &Page, id: &str, can_manage: bool) -> Result<(), Error> {
    let list_path = format!("/{id}/shares");
    let list_requests = || {
        page.requests()
            .iter()
            .filter(|request| request.method == "GET" && request.url.ends_with(&list_path))
            .count()
    };
    let before = list_requests();
    page.goto(&format!("/{id}?panel=share")).await?;
    check_share_panel(&page.locator("#inspector-share"), id, can_manage).await?;
    page.goto("/").await?;
    let dialog = page.locator("#share-dialog");
    card(page, id)
        .locator(r#"[data-action="share"]"#)
        .click()
        .await?;
    check_share_panel(&dialog, id, can_manage).await?;
    assert_eq!(list_requests() - before, if can_manage { 2 } else { 0 });
    page.keyboard().press("Escape").await?;
    expect(&dialog).to_be_hidden().await
}

async fn check_share_panel(panel: &Locator<'_>, id: &str, can_manage: bool) -> Result<(), Error> {
    expect(&panel.locator("[data-share-internal]"))
        .to_have_value(regex(format!("/{id}$"), ""))
        .await?;
    let public_links = panel.locator("[data-share-public]");
    if can_manage {
        expect(&public_links).to_be_visible().await?;
        expect(&panel.locator("[data-share-list-state]"))
            .to_have_text("No active public links.")
            .await
    } else {
        expect(&public_links).to_be_hidden().await
    }
}

async fn owner_controls(t: Ctx) -> Result<(), Error> {
    let org = &t.org;
    let suffix = unique_suffix();
    let client_id = format!("pwowned-{}-{suffix}", t.run_id);
    let owner_email = format!("owner-{suffix}@example.test");
    let member_email = format!("member-{suffix}@example.test");

    for email in [&owner_email, &member_email] {
        let member = t
            .api(
                "POST",
                &format!("/settings/orgs/{}/emails", encode_component(org)),
                Some(json!({"email": email})),
            )
            .await?;
        assert_eq!(member.status, 200, "{}", member.text());
    }

    let created = t
        .api(
            "POST",
            "/settings/keys",
            Some(json!({"clientId": client_id, "org": org, "label": "owner-browser-qa"})),
        )
        .await?;
    assert_eq!(created.status, 200, "{}", created.text());
    let created_body = created.json();
    let key = created_body["secret"]
        .as_str()
        .or_else(|| created_body["key"].as_str())
        .unwrap_or("")
        .to_owned();
    assert!(!key.is_empty(), "{created_body}");

    let assigned = t
        .api(
            "POST",
            &format!("/settings/keys/{}/owner", encode_component(&client_id)),
            Some(json!({"ownerEmail": owner_email})),
        )
        .await?;
    assert_eq!(assigned.status, 200, "{}", assigned.text());

    let artifact = t
        .publish(
            &key,
            &format!("PW owner controls {suffix}"),
            "<!doctype html><h1>owner controls</h1>",
            None,
        )
        .await?;
    let id = artifact["id"].as_str().unwrap_or("").to_owned();
    let visibility_path = format!("/{id}/visibility");

    let owner = member_page(&t, &owner_email).await?;
    let owner_card = card(&owner, &id);
    expect(&owner.locator(r#"[data-filter-view="review"]"#))
        .to_contain_text("My needs-work votes")
        .await?;
    expect(&owner.locator(r#"[data-filter-view="hidden"]"#))
        .to_have_count(0)
        .await?;
    expect(&owner_card)
        .to_have_attribute("data-owned", "1")
        .await?;
    // Public links follow the Hide/Delete policy: the owner can manage them.
    check_share_panels(&owner, &id, true).await?;
    // Hide and Show live in the card's More menu.
    expect(&owner_card.locator(r#"[data-action="visibility"]"#))
        .to_have_count(0)
        .await?;
    owner_card
        .locator(r#"[data-action="more"]"#)
        .click()
        .await?;
    expect(&owner_card.locator(r#"[data-action="visibility"]"#))
        .to_be_visible()
        .await?;
    expect(&owner_card.get_by_role(Role::new("button").name("Delete artifact")))
        .to_be_visible()
        .await?;
    let eye = owner_card.locator(r#"[data-action="visibility"]"#);
    let path = visibility_path.clone();
    let hidden_request = owner.wait_for_response(move |response| {
        response.url.ends_with(&path) && response.request.method == "POST"
    });
    eye.click().await?;
    expect(&owner.locator("#visibility-dialog"))
        .to_be_visible()
        .await?;
    owner.locator("#visibility-confirm").click().await?;
    assert_eq!(hidden_request.await?.status, 200);
    expect(&eye)
        .to_have_attribute("aria-label", regex("^Show in gallery: ", ""))
        .await?;
    expect(&eye)
        .to_have_attribute("title", "Show in gallery")
        .await?;
    expect(&eye.locator("svg path").first())
        .to_have_attribute("d", regex(r"M2\.062 12\.348", ""))
        .await?;
    expect(&owner.locator("#toast"))
        .to_have_text("Artifact hidden from Gallery")
        .await?;
    owner.reload().await?;
    owner_card
        .locator(r#"[data-action="more"]"#)
        .click()
        .await?;
    expect(&owner_card).to_be_visible().await?;
    expect(&owner_card.locator(r#"[data-action="visibility"]"#))
        .to_have_attribute("aria-label", regex("^Show in gallery: ", ""))
        .await?;
    let hidden_member = member_page(&t, &member_email).await?;
    expect(&card(&hidden_member, &id)).to_have_count(0).await?;
    hidden_member.close().await;
    let show_eye = owner_card.locator(r#"[data-action="visibility"]"#);
    let path = visibility_path.clone();
    let shown_request = owner.wait_for_response(move |response| {
        response.url.ends_with(&path) && response.request.method == "POST"
    });
    show_eye.click().await?;
    assert_eq!(shown_request.await?.status, 200);
    expect(&show_eye)
        .to_have_attribute("title", "Hide from gallery")
        .await?;
    expect(&show_eye.locator("svg path").first())
        .to_have_attribute("d", "m3 3 18 18")
        .await?;
    expect(&owner.locator("#toast"))
        .to_have_text("Artifact shown in Gallery")
        .await?;
    owner.reload().await?;
    owner_card
        .locator(r#"[data-action="more"]"#)
        .click()
        .await?;
    expect(&owner_card.locator(r#"[data-action="visibility"]"#))
        .to_have_attribute("aria-label", regex("^Hide from gallery: ", ""))
        .await?;

    let non_owner = member_page(&t, &member_email).await?;
    let non_owner_card = card(&non_owner, &id);
    expect(&non_owner_card)
        .to_have_attribute("data-owned", "0")
        .await?;
    // Another member can copy the internal link, but gets no public link controls.
    check_share_panels(&non_owner, &id, false).await?;
    non_owner_card
        .locator(r#"[data-action="more"]"#)
        .click()
        .await?;
    expect(&non_owner_card.locator(r#"[data-action="visibility"]"#))
        .to_have_count(0)
        .await?;
    expect(&non_owner_card.get_by_role(Role::new("button").name("Delete artifact")))
        .to_have_count(0)
        .await?;
    let denied = t
        .request_as(&Identity::email(&member_email))
        .send(
            "POST",
            &format!("{}{visibility_path}", t.base_url()),
            Some(Body::Json(json!({"hidden": true}))),
            &[
                ("content-type", "application/json"),
                ("X-Artifact-Mutation", "1"),
                ("Sec-Fetch-Site", "same-origin"),
            ],
        )
        .await?;
    assert_eq!(denied.status, 403);
    // The share routes refuse that member too.
    let member_request = t.request_as(&Identity::email(&member_email));
    let mutation_headers = [
        ("content-type", "application/json"),
        ("X-Artifact-Mutation", "1"),
        ("Sec-Fetch-Site", "same-origin"),
    ];
    let share_denied = member_request
        .send(
            "POST",
            &format!("{}/{id}/share", t.base_url()),
            Some(Body::Json(json!({"expires": "never"}))),
            &mutation_headers,
        )
        .await?;
    assert_eq!(share_denied.status, 403, "{}", share_denied.text());
    let list_denied = member_request
        .get(&format!("{}/{id}/shares", t.base_url()))
        .await?;
    assert_eq!(list_denied.status, 403);
    non_owner.close().await;
    owner.close().await;

    // Let Chrome generate Sec-Fetch-Site for each request. Forcing it through
    // extra headers makes Chrome reject subresources before they reach the server.
    let admin = t.page().await?;
    admin.goto(&format!("{}/", t.base_url())).await?;
    let admin_card = card(&admin, &id);
    admin_card
        .locator(r#"[data-action="more"]"#)
        .click()
        .await?;
    expect(&admin_card.locator(r#"[data-action="visibility"]"#))
        .to_be_visible()
        .await?;
    expect(&admin_card.get_by_role(Role::new("button").name("Delete artifact")))
        .to_be_visible()
        .await
}
