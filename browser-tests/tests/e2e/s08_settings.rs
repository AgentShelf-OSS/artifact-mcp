// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Neil Blackman
//! `settings administration`, from `playwright/tests/08-settings.spec.mjs`.

use std::path::Path;

use browser_tests::e2e::{
    CREDENTIAL_VARIABLE, Case, Ctx, Fixture, IDENTITY_HEADER, Identity, encode_component,
};
use browser_tests::server::{Server, ServerOptions, binary_from_env};
use browser_tests::{Error, Page, Role, chrome_from_env, e2e_case, expect, regex};
use serde_json::{Value, json};

const SPEC: &str = "08-settings";

pub fn cases() -> Vec<Case> {
    vec![
        e2e_case!(SPEC, "settings page renders for an admin", settings_renders),
        e2e_case!(
            SPEC,
            "administration keeps compact usable controls in dark phone layout",
            dark_phone_layout
        ),
        e2e_case!(
            SPEC,
            "org lifecycle: create, add domain and email, set colour, delete",
            org_lifecycle
        ),
        e2e_case!(
            SPEC,
            "publisher key: create shows the secret once, then revoke",
            publisher_key_once
        ),
        e2e_case!(
            SPEC,
            "existing publisher keys can fill missing metadata without changing identity",
            key_metadata_edit
        ),
        e2e_case!(
            SPEC,
            "publisher owner assignment previews a null-only legacy backfill",
            owner_backfill_preview
        ),
        e2e_case!(SPEC, "webhook add and delete", webhook_add_delete),
        e2e_case!(
            SPEC,
            "Discord threading settings keep the organization token write-only and explain inheritance",
            discord_threading_settings
        ),
        e2e_case!(
            SPEC,
            "a non-admin viewer cannot reach settings",
            non_admin_settings
        ),
        e2e_case!(
            SPEC,
            "connection credentials are chosen from the server's managed variables",
            connection_credential_picker
        ),
        e2e_case!(
            SPEC,
            "two organizations stay scoped across all four settings tabs",
            organization_scope_and_evidence
        ),
        e2e_case!(
            SPEC,
            "bound connections show impact, protect deletion and recover from a stale version",
            bound_connection
        ),
        e2e_case!(
            SPEC,
            "operator connections can be inspected without configuration write controls",
            operator_connection
        ),
    ]
}

async fn settings_renders(t: Ctx) -> Result<(), Error> {
    let page = t.page().await?;
    page.goto("/settings").await?;
    expect(&page.get_by_role(Role::new("heading").exact_name("Organizations")))
        .to_be_visible()
        .await?;
    expect(&page.get_by_role(Role::new("tab").exact_name("Organizations")))
        .to_be_visible()
        .await
}

async fn dark_phone_layout(t: Ctx) -> Result<(), Error> {
    let page = t.page().await?;
    page.set_viewport(390, 844, 1.0).await?;
    page.add_init_script(r#"(() => localStorage.setItem("artifact-theme", "dark"))()"#)
        .await?;
    page.goto("/settings").await?;

    expect(&page.locator("html"))
        .to_have_attribute("data-theme", "dark")
        .await?;
    expect(&page.get_by_role(Role::new("heading").exact_name("Organizations")))
        .to_be_visible()
        .await?;
    let dimensions = page
        .evaluate(
            r#"(() => {
      const root = document.documentElement;
      const clientWidth = root.clientWidth;
      return {
        clientWidth,
        scrollWidth: root.scrollWidth,
        offenders: Array.from(document.querySelectorAll("*"), (node) => {
          const rect = node.getBoundingClientRect();
          const style = getComputedStyle(node);
          return {
            selector: `${node.tagName.toLowerCase()}${node.id ? `#${node.id}` : ""}${typeof node.className === "string" && node.className ? `.${node.className.trim().replace(/\s+/g, ".")}` : ""}`,
            left: Math.round(rect.left),
            right: Math.round(rect.right),
            width: Math.round(rect.width),
            clientWidth: node.clientWidth,
            scrollWidth: node.scrollWidth,
            overflowX: style.overflowX,
            minWidth: style.minWidth,
          };
        })
          .filter((entry) => entry.left < -1 || entry.right > clientWidth + 1 || (entry.overflowX === "visible" && entry.scrollWidth > entry.clientWidth + 1))
          .sort((a, b) => Math.max(b.right, b.scrollWidth) - Math.max(a.right, a.scrollWidth))
          .slice(0, 12),
        targetHeights: Array.from(document.querySelectorAll(".admin-tab, .new-org-trigger, .primary-button, .secondary-button, .field input, .field select"), (node) => node.getBoundingClientRect())
          .filter((rect) => rect.width > 0 && rect.height > 0)
          .map((rect) => rect.height),
      };
    })()"#,
        )
        .await?;
    let client_width = dimensions["clientWidth"].as_f64().unwrap_or(0.0);
    let scroll_width = dimensions["scrollWidth"].as_f64().unwrap_or(f64::MAX);
    assert!(
        scroll_width <= client_width + 1.0,
        "{}",
        dimensions["offenders"]
    );
    let min_height = dimensions["targetHeights"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_f64)
        .fold(f64::INFINITY, f64::min);
    assert!(min_height >= 44.0, "{}", dimensions["targetHeights"]);
    Ok(())
}

async fn org_lifecycle(t: Ctx) -> Result<(), Error> {
    let name = format!("pwtmp-{}", t.run_id);
    let page = t.page().await?;
    page.goto("/settings").await?;
    page.locator(HEADER_SCOPE).click().await?;
    page.locator("#new-org-trigger").click().await?;
    expect(&page.locator("#o-name")).to_be_focused().await?;
    page.locator("#o-name").fill(&name).await?;
    page.locator("#o-label").fill("Temp").await?;
    page.locator("#org-gen").click().await?;
    expect(&page.locator("#settings-content"))
        .to_have_attribute("data-settings-org", name.as_str())
        .await?;
    page.locator("#settings-tab-notifications").click().await?;
    expect(&page.locator("[data-delivery-scope]"))
        .to_contain_text("Organization: Temp")
        .await?;
    expect(&page.locator(&format!(r#"[data-notification-org="{name}"]"#)))
        .to_contain_text("No delivery destinations configured.")
        .await?;

    let domain = t
        .api(
            "POST",
            &format!("/settings/orgs/{name}/domains"),
            Some(json!({"domain": format!("{name}.example")})),
        )
        .await?;
    assert_eq!(domain.status, 200);
    let undomain = t
        .api(
            "DELETE",
            &format!("/settings/orgs/{name}/domains/{name}.example"),
            None,
        )
        .await?;
    assert!([200, 204].contains(&undomain.status), "{}", undomain.status);

    let email = format!("a@{name}.example");
    let mail = t
        .api(
            "POST",
            &format!("/settings/orgs/{name}/emails"),
            Some(json!({"email": email})),
        )
        .await?;
    assert_eq!(mail.status, 200);
    let unmail = t
        .api(
            "DELETE",
            &format!("/settings/orgs/{name}/emails/{}", encode_component(&email)),
            None,
        )
        .await?;
    assert!([200, 204].contains(&unmail.status), "{}", unmail.status);

    let colour = t
        .api(
            "POST",
            &format!("/settings/orgs/{name}/color"),
            Some(json!({"color": "#356B9F"})),
        )
        .await?;
    assert_eq!(colour.status, 200);

    let removed = t
        .api("DELETE", &format!("/settings/orgs/{name}"), None)
        .await?;
    assert!([200, 204].contains(&removed.status), "{}", removed.status);
    Ok(())
}

async fn publisher_key_once(t: Ctx) -> Result<(), Error> {
    let client_id = format!("pwk-{}-2", t.run_id);
    let page = t.page().await?;
    page.goto(&format!("/settings#tab=keys&org={}", t.org))
        .await?;
    page.locator("#open-key-issue").click().await?;
    expect(&page.locator("#key-issue-dialog:modal"))
        .to_be_visible()
        .await?;
    page.locator("#name").fill(&client_id).await?;
    expect(&page.locator("#org"))
        .to_have_value(t.org.as_str())
        .await?;
    page.locator("#gen").click().await?;
    expect(&page.locator("#reveal"))
        .to_have_class(regex("show", ""))
        .await?;
    assert_eq!(
        page.evaluate("Boolean(document.querySelector('#secret').textContent)")
            .await?,
        true
    );
    // Verify the clipboard payload with a fixture-local boolean. Keep the secret out of logs.
    page.evaluate(r#"(() => {
        Object.defineProperty(navigator, 'clipboard', {
            configurable: true,
            value: {writeText: async value => {
                window.copiedIssuedKey = Boolean(value) && value === document.querySelector('#secret').textContent;
            }}
        });
    })()"#).await?;
    page.locator("#copy").press("Enter").await?;
    expect(&page.locator("#copy"))
        .to_have_text("Copied")
        .await?;
    assert_eq!(page.evaluate("window.copiedIssuedKey").await?, true);
    page.keyboard().press("Escape").await?;
    expect(&page.locator("#key-issue-dialog"))
        .to_be_hidden()
        .await?;
    assert_eq!(
        page.evaluate("Boolean(document.querySelector('#secret').textContent)")
            .await?,
        false
    );
    page.locator("#settings-tab-organizations").click().await?;
    assert_eq!(
        page.evaluate("Boolean(document.querySelector('#secret').textContent)")
            .await?,
        false
    );
    page.reload().await?;
    assert_eq!(
        page.evaluate("Boolean(document.querySelector('#secret').textContent)")
            .await?,
        false
    );

    let revoked = t
        .api(
            "POST",
            &format!("/settings/keys/{}/revoke", encode_component(&client_id)),
            Some(json!({})),
        )
        .await?;
    assert!([200, 204].contains(&revoked.status), "{}", revoked.status);
    Ok(())
}

async fn key_metadata_edit(t: Ctx) -> Result<(), Error> {
    let page = t.page().await?;
    let org = &t.org;
    let client_id = format!("pwedit-{}", t.run_id);
    let owner_email = format!("editor-{}@example.test", t.run_id);
    let member = t
        .api(
            "POST",
            &format!("/settings/orgs/{}/emails", encode_component(org)),
            Some(json!({"email": owner_email})),
        )
        .await?;
    assert_eq!(member.status, 200, "{}", member.text());
    let created = t
        .api(
            "POST",
            "/settings/keys",
            Some(json!({"clientId": client_id, "org": org, "label": "", "role": "author", "ownerEmail": ""})),
        )
        .await?;
    assert_eq!(created.status, 200, "{}", created.text());

    page.goto(&format!("/settings#tab=keys&org={}", encode_component(org)))
        .await?;
    let row = page.locator(&format!(r#"#keys tr[data-id="{client_id}"]"#));
    expect(&row).to_be_visible().await?;
    expect(&row.locator(".key-label"))
        .to_have_text("Not labeled")
        .await?;
    row.get_by_role(Role::new("button").exact_name("Manage"))
        .click()
        .await?;

    let editor = page.locator(".key-edit-dialog");
    expect(&page.locator(".key-edit-dialog:modal"))
        .to_be_visible()
        .await?;
    expect(&editor).to_be_visible().await?;
    expect(&editor.get_by_text(regex(format!("organization {org}"), "")))
        .to_be_visible()
        .await?;
    expect(&editor.locator(r#"input[name="label"]"#))
        .to_have_value("")
        .await?;
    editor
        .locator(r#"input[name="label"]"#)
        .fill("Alex publisher")
        .await?;
    editor
        .locator(r#"select[name="role"]"#)
        .select_option(&["collaborator"])
        .await?;
    editor
        .locator(r#"input[name="ownerEmail"]"#)
        .fill(&owner_email)
        .await?;

    let key_path = format!("/settings/keys/{client_id}");
    let update_request = page.wait_for_request(move |candidate| {
        candidate.method == "PATCH" && candidate.url.ends_with(&key_path)
    });
    editor
        .get_by_role(Role::new("button").name("Save changes"))
        .click()
        .await?;
    let sent = update_request.await?;
    assert_eq!(
        sent.post_data_json(),
        Some(json!({"label": "Alex publisher", "role": "collaborator", "ownerEmail": owner_email}))
    );
    expect(&editor.locator(".key-edit-status"))
        .to_contain_text("Saved")
        .await?;
    expect(&row.locator(".key-label"))
        .to_have_text("Alex publisher")
        .await?;
    expect(&row.locator(".key-role"))
        .to_have_text("collaborator")
        .await?;
    let owner_card = page.locator(&format!(r#"[data-key-owner-id="{client_id}"]"#));
    expect(&owner_card.locator(r#"input[type="email"]"#))
        .to_have_value(owner_email.as_str())
        .await?;

    page.reload().await?;
    page.get_by_role(Role::new("tab").name(regex("Publisher keys", "")))
        .click()
        .await?;
    let persisted = page.locator(&format!(r#"#keys tr[data-id="{client_id}"]"#));
    expect(&persisted.locator(".key-label"))
        .to_have_text("Alex publisher")
        .await?;
    expect(&persisted.locator(".key-role"))
        .to_have_text("collaborator")
        .await?;
    persisted
        .get_by_role(Role::new("button").exact_name("Manage"))
        .click()
        .await?;
    expect(&page.locator(r#".key-edit-dialog input[name="ownerEmail"]"#))
        .to_have_value(owner_email.as_str())
        .await
}

async fn owner_backfill_preview(t: Ctx) -> Result<(), Error> {
    let page = t.page().await?;
    let org = &t.org;
    let client_id = format!("pwowner-{}", t.run_id);
    let owner_email = format!("owner-{}@example.test", t.run_id);
    let member = t
        .api(
            "POST",
            &format!("/settings/orgs/{}/emails", encode_component(org)),
            Some(json!({"email": owner_email})),
        )
        .await?;
    assert_eq!(member.status, 200, "{}", member.text());
    let issue = t
        .api(
            "POST",
            "/settings/keys",
            Some(json!({
                "clientId": client_id, "org": org, "label": "Backfill fixture"
            })),
        )
        .await?;
    assert_eq!(issue.status, 200);
    let issued = issue.json();
    let secret = issued["secret"].as_str().expect("one-time test key");
    let artifact = t
        .publish(secret, "Backfill fixture", "<p>Legacy example</p>", None)
        .await?;
    let artifact = artifact["id"].as_str().expect("published artifact ID");

    page.goto(&format!("/settings#tab=keys&org={}", encode_component(org)))
        .await?;
    let owner_card = page.locator(&format!(r#"[data-key-owner-id="{client_id}"]"#));
    expect(&owner_card).to_be_hidden().await?;
    page.locator(&format!(r#"tr[data-id="{client_id}"] .key-edit"#))
        .click()
        .await?;
    page.locator(".key-ownership-disclosure summary")
        .click()
        .await?;
    expect(&owner_card).to_be_visible().await?;
    owner_card
        .locator(r#"input[type="email"]"#)
        .fill(&owner_email)
        .await?;
    owner_card
        .get_by_role(Role::new("button").name("Save owner"))
        .click()
        .await?;
    expect(&owner_card.locator(".owner-current"))
        .to_have_text(format!("Human-owned author key: {owner_email}"))
        .await?;
    let preview = owner_card.get_by_role(Role::new("button").name("Preview ownership update"));
    let confirm = owner_card.get_by_role(Role::new("button").name("Confirm backfill"));
    preview.click().await?;
    expect(&owner_card.locator(".backfill-count"))
        .to_contain_text("1 null-owner artifact")
        .await?;
    owner_card
        .get_by_role(Role::new("button").name("Cancel preview"))
        .click()
        .await?;
    expect(&confirm).to_be_hidden().await?;

    let path = format!("/settings/keys/{client_id}/owner/backfill");
    let payload = json!({"ownerEmail":owner_email,"confirm":false});
    let before = t.api("POST", &path, Some(payload.clone())).await?.json();
    assert_eq!(before["matched"], 1);
    assert_eq!(before["updated"], 0);
    preview.click().await?;
    confirm.click().await?;
    let dialog = page.get_by_role(Role::new("dialog").exact_name("Confirm ownership backfill"));
    dialog
        .get_by_role(Role::new("button").exact_name("Cancel"))
        .click()
        .await?;
    let cancelled = t.api("POST", &path, Some(payload.clone())).await?.json();
    assert_eq!(cancelled["matched"], 1);
    confirm.click().await?;
    dialog
        .get_by_role(Role::new("button").exact_name("Confirm backfill"))
        .click()
        .await?;
    expect(&owner_card.locator(".inline-status"))
        .to_contain_text("Backfill complete: 1 artifact owner")
        .await?;
    let after = t.api("POST", &path, Some(payload)).await?.json();
    assert_eq!(after["matched"], 0);
    assert!(t.api("DELETE", &format!("/{artifact}"), None).await?.ok());
    Ok(())
}

async fn webhook_add_delete(t: Ctx) -> Result<(), Error> {
    const TOKEN: &str = "synthetic-settings-webhook-token";
    let path = format!("/settings/orgs/{}/webhooks", encode_component(&t.org));
    let page = t.page().await?;
    page.goto(&format!(
        "/settings#tab=notifications&org={}",
        encode_component(&t.org)
    ))
    .await?;
    let panel = page.locator(&format!(r#"[data-notification-org="{}"]"#, t.org));
    page.locator("#open-webhook-add").click().await?;
    expect(&panel.locator(".webhook-add-dialog:modal"))
        .to_be_visible()
        .await?;
    panel
        .locator(r#"[name="label"]"#)
        .fill("Synthetic release rule")
        .await?;
    panel
        .locator(r#"[name="url"]"#)
        .fill(&format!("https://discord.com/api/webhooks/1/{TOKEN}"))
        .await?;
    let expected = path.clone();
    let added = page.wait_for_response(move |response| {
        response.url.ends_with(&expected) && response.status == 200
    });
    panel
        .get_by_role(Role::new("button").exact_name("Add webhook"))
        .click()
        .await?;
    let added = page.response_text(&added.await?).await?;
    assert!(!added.contains(TOKEN), "webhook response exposed the token");
    let hook: Value = serde_json::from_str(&added).expect("webhook summary");
    assert_eq!(hook["url"], "https://discord.com…oken");
    let row = panel
        .locator(".webhook")
        .filter_has_text("https://discord.com…oken");
    expect(&row).to_be_visible().await?;
    page.reload().await?;
    expect(&row).to_be_visible().await?;
    let rendered = page.evaluate("document.documentElement.outerHTML").await?;
    assert!(
        !rendered.as_str().unwrap_or_default().contains(TOKEN),
        "settings HTML exposed the webhook token"
    );
    expect(&page.locator(r#"[data-discussion-org]:not([hidden]) [name="botToken"]"#))
        .to_have_value("")
        .await?;
    row.locator("summary").click().await?;
    expect(&row.locator("[data-event]"))
        .to_have_count(6)
        .await?;
    for event in [
        "published",
        "updated",
        "restored",
        "deleted",
        "feedback",
        "resolved",
    ] {
        let control = row.locator(&format!("[data-event={event}]"));
        control.press("Space").await?;
        expect(&control)
            .to_have_attribute("aria-pressed", "false")
            .await?;
    }
    let state = row.locator("[data-webhook-state]");
    expect(&state).to_have_text("No events").await?;
    page.reload().await?;
    expect(&state).to_have_text("No events").await?;
    row.locator("summary").press("Enter").await?;

    // Pausing keeps the selection, unlike deselecting every event.
    let published = row.locator("[data-event=published]");
    published.press("Space").await?;
    expect(&state).to_have_text("Enabled").await?;
    row.get_by_role(Role::new("button").exact_name("Pause"))
        .click()
        .await?;
    expect(&state).to_have_text("Paused").await?;
    page.reload().await?;
    expect(&state).to_have_text("Paused").await?;
    row.locator("summary").press("Enter").await?;
    expect(&published)
        .to_have_attribute("aria-pressed", "true")
        .await?;
    row.get_by_role(Role::new("button").exact_name("Resume"))
        .click()
        .await?;
    expect(&state).to_have_text("Enabled").await?;
    expect(&published)
        .to_have_attribute("aria-pressed", "true")
        .await?;
    row.get_by_role(Role::new("button").name("Remove webhook"))
        .click()
        .await?;
    page.get_by_role(Role::new("dialog").exact_name("Remove delivery rule"))
        .get_by_role(Role::new("button").exact_name("Remove rule"))
        .click()
        .await?;
    expect(&row).to_have_count(0).await
}

async fn discord_threading_settings(t: Ctx) -> Result<(), Error> {
    let page = t.page().await?;
    let discussion_org = format!("{}-discussion", t.org);
    let created = t
        .api(
            "POST",
            "/settings/orgs",
            Some(json!({"name": discussion_org, "label": "Discussion Test"})),
        )
        .await?;
    assert_eq!(created.status, 200, "{}", created.text());
    let disabled = t
        .api(
            "PUT",
            &format!(
                "/settings/orgs/{}/discord-threading",
                encode_component(&discussion_org)
            ),
            Some(json!({"botToken": "", "enabled": false})),
        )
        .await?;
    assert_eq!(disabled.status, 200, "{}", disabled.text());
    let disabled_body = disabled.json();
    assert_eq!(disabled_body["enabled"], json!(false));
    // `not.toMatch(/botToken|ciphertext|nonce|tag/i)`.
    let serialized = disabled_body.to_string().to_lowercase();
    for word in ["bottoken", "ciphertext", "nonce", "tag"] {
        assert!(!serialized.contains(word), "{disabled_body}");
    }

    page.goto(&format!(
        "/settings#tab=notifications&org={}",
        encode_component(&discussion_org)
    ))
    .await?;
    let card = page.locator(&format!(r#"[data-discussion-org="{discussion_org}"]"#));
    let token = card.locator(r#"input[name="botToken"]"#);
    expect(&card.get_by_role(Role::new("heading").name("Discord notification threads")))
        .to_be_visible()
        .await?;
    card.locator(".discussion-disclosure summary")
        .click()
        .await?;
    expect(&token).to_have_attribute("type", "password").await?;
    expect(&token).to_have_value("").await?;
    expect(&card.get_by_role(
        Role::new("checkbox").name(regex("Enable Discord threads for this organization", "i")),
    ))
    .to_be_visible()
    .await?;
    expect(&card.get_by_text(regex(
        "Eligible artifacts use this organization default",
        "i",
    )))
    .to_be_visible()
    .await?;
    expect(&card.get_by_text(regex("exact canonical artifact URL", "i")))
        .to_be_visible()
        .await?;

    let removed = t
        .api(
            "DELETE",
            &format!("/settings/orgs/{}", encode_component(&discussion_org)),
            None,
        )
        .await?;
    assert_eq!(removed.status, 200, "{}", removed.text());
    Ok(())
}

async fn non_admin_settings(t: Ctx) -> Result<(), Error> {
    let response = t
        .request_as(&Identity::email("nobody@outsider.example"))
        .get(&format!("{}/settings", t.base_url()))
        .await?;
    assert_eq!(response.status, 403);
    let email = format!("settings-viewer-{}@example.test", t.run_id);
    let enrolled = t
        .api(
            "POST",
            &format!("/settings/orgs/{}/emails", t.org),
            Some(json!({ "email": email })),
        )
        .await?;
    assert_eq!(enrolled.status, 200);
    let identity = Identity::email(email);
    let client = t.request_as(&identity);
    let viewer = t.page_as(identity).await?;
    for layout in ["library", "studio"] {
        let patched = client
            .send(
                "PATCH",
                "/api/me/appearance",
                Some(browser_tests::http::Body::Json(
                    json!({"workspaceLayout": layout}),
                )),
                &[
                    ("X-Artifact-Mutation", "1"),
                    ("Sec-Fetch-Site", "same-origin"),
                ],
            )
            .await?;
        assert_eq!(patched.status, 200);
        viewer.goto("/?browse=1").await?;
        expect(&viewer.locator("html"))
            .to_have_attribute("data-workspace-layout", layout)
            .await?;
        expect(&viewer.locator("[data-ui=nav-administration]"))
            .to_have_count(0)
            .await?;
        for route in ["/settings", "/settings/connections"] {
            assert_eq!(client.get(route).await?.status, 403, "{layout} {route}");
        }
    }
    Ok(())
}

/// The values and labels of the credential dropdown in each credential row, in order.
const CREDENTIAL_OPTIONS: &str = r#"(() => [...document.querySelectorAll('#conn-headers select[data-field="env"]')]
  .map(select => [...select.options].map(option => [option.value, option.textContent])))()"#;

async fn connection_credential_picker(t: Ctx) -> Result<(), Error> {
    let id = format!("pwcred-{}", t.run_id);
    let unset = format!("{CREDENTIAL_VARIABLE}_UNSET");
    let created = t
        .api(
            "POST",
            "/settings/data-sources",
            Some(json!({"enabled": false, "definition": {
                "id": id, "org": t.org, "kind": "http", "base_url": "http://127.0.0.1:9",
                "headers_env": {"Authorization": unset},
                "operations": {"status": {"path": "/status"}}
            }})),
        )
        .await?;
    assert_eq!(created.status, 201, "{}", created.text());

    // The API lists only the prefixed variable the server has; its environment is otherwise
    // PATH, DATA_DIR, and other settings that must never appear here.
    let listed = t.api("GET", "/settings/data-sources", None).await?;
    assert_eq!(listed.status, 200, "{}", listed.text());
    assert_eq!(
        listed.json()["credential_variables"],
        json!([CREDENTIAL_VARIABLE])
    );

    let page = t.page().await?;
    page.goto(&format!(
        "/settings#tab=organizations&org={}",
        encode_component(&t.org)
    ))
    .await?;
    page.locator(r#"[data-admin-tab="connections"]"#)
        .click()
        .await?;
    page.locator(&format!(r#"[data-connection-id="{id}"]"#))
        .click()
        .await?;

    // A saved name the server lacks stays selected and is marked.
    let saved = page.locator(r#"#conn-headers select[data-field="env"]"#);
    expect(&saved).to_have_value(unset.as_str()).await?;
    let options = page.evaluate(CREDENTIAL_OPTIONS).await?;
    assert_eq!(
        options,
        json!([[
            ["", "Choose a variable"],
            [CREDENTIAL_VARIABLE, CREDENTIAL_VARIABLE],
            [unset, format!("{unset} (unavailable)")]
        ]]),
        "saved connection"
    );

    // Saving it unchanged keeps the reference.
    page.get_by_role(Role::new("button").name("Save connection"))
        .click()
        .await?;
    expect(&page.locator("#conn-status"))
        .to_have_text("Connection saved.")
        .await?;
    let stored = t
        .api(
            "GET",
            &format!("/settings/data-sources/{}", encode_component(&id)),
            None,
        )
        .await?;
    assert_eq!(stored.status, 200, "{}", stored.text());
    let stored = stored.json();
    assert_eq!(
        stored["definition"]["headers_env"],
        json!({"Authorization": unset})
    );
    let version = stored["version"].clone();

    // A new reference offers only the managed variables, never other process variables.
    page.locator("#conn-detail-close").click().await?;
    page.get_by_role(Role::new("button").name("New connection"))
        .click()
        .await?;
    page.get_by_role(Role::new("button").name("Add reference"))
        .click()
        .await?;
    let options = page.evaluate(CREDENTIAL_OPTIONS).await?;
    assert_eq!(
        options,
        json!([[
            ["", "Choose a variable"],
            [CREDENTIAL_VARIABLE, CREDENTIAL_VARIABLE]
        ]]),
        "new connection"
    );
    let picked = page.locator(r#"#conn-headers select[data-field="env"]"#);
    // Until a variable is picked, the form cannot be submitted.
    assert_eq!(
        picked
            .evaluate("select => select.checkValidity()", json!(null))
            .await?,
        json!(false)
    );
    picked.select_option(&[CREDENTIAL_VARIABLE]).await?;
    expect(&picked).to_have_value(CREDENTIAL_VARIABLE).await?;

    let deleted = t
        .api(
            "DELETE",
            &format!("/settings/data-sources/{}", encode_component(&id)),
            Some(json!({"expected_version": version})),
        )
        .await?;
    assert!([200, 204].contains(&deleted.status), "{}", deleted.text());
    Ok(())
}

const TABS: [&str; 4] = ["organizations", "keys", "notifications", "connections"];
const HEADER_SCOPE: &str = ".settings-header-scope";
const ORG_PICKER: &str = "#settings-org-dialog";

async fn choose_org(page: &Page, org: &str) -> Result<(), Error> {
    page.locator(HEADER_SCOPE).click().await?;
    let picker = page.locator(ORG_PICKER);
    expect(&picker.locator("#org-search"))
        .to_be_focused()
        .await?;
    picker
        .locator(&format!(r#"[data-org-select="{org}"]"#))
        .click()
        .await?;
    expect(&picker).to_be_hidden().await?;
    expect(&page.locator(HEADER_SCOPE)).to_be_focused().await?;
    expect(&page.locator("#settings-content"))
        .to_have_attribute("data-settings-org", org)
        .await
}

async fn new_source(t: &Fixture, id: &str, org: &str, enabled: bool) -> Result<Value, Error> {
    let response = t
        .api(
            "POST",
            "/settings/data-sources",
            Some(json!({"enabled": enabled, "definition": {
                "id": id, "org": org, "kind": "http", "base_url": "http://127.0.0.1:9",
                "operations": {"summary": {"path": "/summary"}}
            }})),
        )
        .await?;
    assert_eq!(response.status, 201, "could not create connection fixture");
    Ok(response.json())
}

async fn seed_scope(t: &Fixture, org: &str, name: &str) -> Result<String, Error> {
    let value = t.api("POST", "/settings/keys", Some(json!({
        "clientId": format!("{org}-publisher"), "org": org, "label": format!("{name} publisher")
    }))).await?;
    assert_eq!(value.status, 200, "could not create publisher fixture");
    let value = t
        .api(
            "POST",
            &format!("/settings/orgs/{org}/categories"),
            Some(json!({
                "name": format!("{name} notes")
            })),
        )
        .await?;
    assert_eq!(value.status, 200, "could not create category fixture");
    let value = t
        .api(
            "POST",
            &format!("/settings/orgs/{org}/webhooks"),
            Some(json!({
                "url": "https://discord.com/api/webhooks/12/synthetic-settings-destination",
                "label": format!("{name} updates"), "events": ["feedback"]
            })),
        )
        .await?;
    assert_eq!(value.status, 200, "could not create webhook fixture");
    let hook = value.json()["id"]
        .as_str()
        .expect("webhook fixture ID")
        .to_owned();
    new_source(t, &format!("{org}-metrics"), org, false).await?;
    Ok(hook)
}

async fn organization_scope_and_evidence(t: Ctx) -> Result<(), Error> {
    let before = t.request().get("/api/me/appearance").await?;
    assert_eq!(before.status, 200, "could not read shared admin appearance");
    let before = before.json();
    assert!(before.is_object(), "expected shared admin appearance");

    // Appearance is stored per account. Give the theme journey its own database.
    let chrome = chrome_from_env().expect("e2e browser");
    let binary = binary_from_env()
        .map_err(Error::Protocol)?
        .expect("e2e server binary");
    let isolated = Fixture::setup(chrome, binary).await?;
    let journey = check_organization_scope(&isolated).await;
    isolated.dispose_pages().await;
    let teardown = isolated.teardown().await;
    drop(isolated);
    journey?;
    teardown?;

    let after = t.request().get("/api/me/appearance").await?;
    assert_eq!(after.status, 200, "could not read shared admin appearance");
    assert_eq!(
        after.json(),
        before,
        "the settings journey changed shared admin appearance"
    );
    Ok(())
}

async fn check_organization_scope(t: &Fixture) -> Result<(), Error> {
    let primary = &t.org;
    let secondary = format!("settings-peer-{}", t.run_id);
    let response = t
        .api(
            "POST",
            "/settings/orgs",
            Some(json!({
                "name": secondary, "label": "Design Studio", "domain": "studio.example"
            })),
        )
        .await?;
    assert_eq!(response.status, 200);
    let primary_hook = seed_scope(t, primary, "Operations").await?;
    let secondary_hook = seed_scope(t, &secondary, "Design").await?;

    let page = t.page().await?;
    page.set_viewport(390, 844, 1.0).await?;
    page.goto(&format!(
        "/settings/connections#tab=organizations&org={primary}"
    ))
    .await?;
    page.locator(HEADER_SCOPE).click().await?;
    page.locator("#org-search").fill("Design Studio").await?;
    expect(&page.locator("#settings-content"))
        .to_have_attribute("data-settings-org", primary.as_str())
        .await?;
    page.keyboard().press("Escape").await?;
    expect(&page.locator(HEADER_SCOPE)).to_be_focused().await?;

    for tab in TABS {
        let tab_button = page.locator(&format!("#settings-tab-{tab}"));
        tab_button.click().await?;
        choose_org(&page, &secondary).await?;
        expect(&tab_button)
            .to_have_attribute("aria-selected", "true")
            .await?;
        expect(&page.locator(HEADER_SCOPE))
            .to_contain_text("Design Studio")
            .await?;
        let panel = page.locator(&format!("#{tab}-workspace"));
        match tab {
            "organizations" => {
                expect(&panel.locator(".org-profile:visible"))
                    .to_contain_text("Design Studio")
                    .await?;
                let visible = panel.locator("[data-org-detail]:not([hidden])");
                let forest = visible.get_by_role(Role::new("button").exact_name("Forest"));
                expect(&forest)
                    .to_have_attribute("aria-pressed", "false")
                    .await?;
                forest.click().await?;
                expect(&forest)
                    .to_have_attribute("aria-pressed", "true")
                    .await?;
                visible
                    .locator(".org-values-open[data-kind=category]")
                    .click()
                    .await?;
                expect(&visible.locator(".org-values-dialog[open]"))
                    .to_be_visible()
                    .await?;
                let category = panel
                    .locator(r#"[data-org-detail]:not([hidden]) .chip-add[data-kind="category"]"#);
                category.locator("input").fill("Studio handbook").await?;
                category.locator("button").click().await?;
                expect(&panel.locator("[data-org-detail]:not([hidden])"))
                    .to_contain_text("Studio handbook")
                    .await?;
                page.keyboard().press("Escape").await?;
            }
            "keys" => {
                let row = panel.locator(&format!(r#"#keys [data-id="{secondary}-publisher"]"#));
                expect(&row).to_be_visible().await?;
                let other = panel.locator(&format!(r#"#keys [data-id="{primary}-publisher"]"#));
                expect(&other).to_be_hidden().await?;
                panel.locator("#key-all-organizations").click().await?;
                expect(&other).to_be_visible().await?;
                row.locator(".key-edit").click().await?;
                expect(&panel.locator(".key-edit-dialog"))
                    .to_be_visible()
                    .await?;
                panel.locator(".key-edit-close").click().await?;
                panel.locator("#open-key-issue").click().await?;
                expect(&panel.locator("#key-issue-dialog:modal"))
                    .to_be_visible()
                    .await?;
                expect(&panel.locator("#org"))
                    .to_have_value(secondary.as_str())
                    .await?;
                panel.locator("#key-issue-close").click().await?;
            }
            "notifications" => {
                let delivery = panel.locator("[data-notification-org]:not([hidden])");
                expect(&delivery).to_contain_text("Design updates").await?;
                panel.locator("#open-webhook-add").click().await?;
                expect(&panel.locator(".webhook-add-dialog:modal"))
                    .to_be_visible()
                    .await?;
                delivery
                    .locator(r#"[name="url"]"#)
                    .fill("https://example.invalid/draft")
                    .await?;
                delivery.locator(".webhook-add-close").click().await?;
            }
            "connections" => {
                let peer = panel.locator(&format!(r#"[data-connection-id="{secondary}-metrics"]"#));
                expect(&peer).to_be_visible().await?;
                let other = panel.locator(&format!(r#"[data-connection-id="{primary}-metrics"]"#));
                expect(&other).to_be_hidden().await?;
                panel.locator("#conn-all-organizations").click().await?;
                expect(&other).to_be_visible().await?;
                peer.click().await?;
                expect(&panel.locator("#conn-title"))
                    .to_have_text(format!("{secondary}-metrics"))
                    .await?;
                panel.locator("#conn-detail-close").click().await?;
                panel.locator("#conn-new").click().await?;
                expect(&panel.locator("#conn-detail-dialog:modal"))
                    .to_be_visible()
                    .await?;
                expect(&panel.locator("#conn-org"))
                    .to_have_value(secondary.as_str())
                    .await?;
                panel.locator("#conn-detail-close").click().await?;
            }
            _ => unreachable!(),
        }
        choose_org(&page, primary).await?;
        expect(&tab_button)
            .to_have_attribute("aria-selected", "true")
            .await?;
        expect(&page.locator(HEADER_SCOPE))
            .to_contain_text("Playwright Test")
            .await?;
        match tab {
            "organizations" => {
                let visible = panel.locator("[data-org-detail]:not([hidden])");
                expect(&visible).to_contain_text("Operations notes").await?;
                expect(&visible.get_by_role(Role::new("button").exact_name("Forest")))
                    .to_have_attribute("aria-pressed", "false")
                    .await?;
                expect(&visible.get_by_text("Studio handbook"))
                    .to_have_count(0)
                    .await?;
            }
            "keys" => {
                expect(&panel.locator(".key-edit-dialog"))
                    .to_have_count(0)
                    .await?;
                expect(&panel.locator("#key-issue")).to_be_hidden().await?;
            }
            "notifications" => {
                let delivery = panel.locator("[data-notification-org]:not([hidden])");
                expect(&delivery)
                    .to_contain_text("Operations updates")
                    .await?;
                expect(&delivery.locator(".webhook-add"))
                    .to_be_hidden()
                    .await?;
                expect(&delivery.locator(r#"[name="url"]"#))
                    .to_have_value("")
                    .await?;
            }
            "connections" => {
                expect(&panel.locator("#conn-detail"))
                    .to_be_hidden()
                    .await?;
                expect(&panel.locator(&format!(r#"[data-connection-id="{primary}-metrics"]"#)))
                    .to_be_visible()
                    .await?;
            }
            _ => unreachable!(),
        }
    }
    choose_org(&page, &secondary).await?;
    page.reload().await?;
    let hash = page.evaluate("location.pathname + location.hash").await?;
    assert_eq!(
        hash,
        format!("/settings/connections#tab=connections&org={secondary}")
    );
    expect(&page.locator("#settings-tab-connections"))
        .to_have_attribute("aria-selected", "true")
        .await?;
    page.locator("#settings-tab-connections")
        .press("Home")
        .await?;
    expect(&page.locator("#settings-tab-organizations"))
        .to_be_focused()
        .await?;
    page.keyboard().press("ArrowRight").await?;
    expect(&page.locator("#settings-tab-keys"))
        .to_be_focused()
        .await?;
    expect(&page.locator("#settings-tab-keys"))
        .to_have_attribute("aria-selected", "true")
        .await?;

    check_views_and_capture(t, &page, &secondary).await?;

    for (org, hook) in [
        (primary.as_str(), primary_hook),
        (secondary.as_str(), secondary_hook),
    ] {
        assert!(
            t.api(
                "DELETE",
                &format!("/settings/orgs/{org}/webhooks/{hook}"),
                None
            )
            .await?
            .ok()
        );
        let source = format!("/settings/data-sources/{org}-metrics");
        let current = t.api("GET", &source, None).await?;
        assert!(current.ok());
        assert!(
            t.api(
                "DELETE",
                &source,
                Some(json!({"expected_version":current.json()["version"]}))
            )
            .await?
            .ok()
        );
    }
    assert!(
        t.api("DELETE", &format!("/settings/orgs/{secondary}"), None)
            .await?
            .ok()
    );
    page.goto(&format!(
        "/settings/connections#tab=notifications&org={secondary}"
    ))
    .await?;
    let directory = page.locator("#settings-org-dialog");
    expect(&directory.locator(&format!(r#"[data-org-select="{secondary}"]"#)))
        .to_have_count(0)
        .await?;
    let fallback = directory
        .locator("[data-org-select]")
        .first()
        .get_attribute("data-org-select")
        .await?
        .expect("the directory still has an organization");
    expect(&page.locator("#settings-content"))
        .to_have_attribute("data-settings-org", fallback.as_str())
        .await?;
    expect(&page.locator("#settings-tab-notifications"))
        .to_have_attribute("aria-selected", "true")
        .await?;
    Ok(())
}

async fn check_views_and_capture(t: &Fixture, page: &Page, org: &str) -> Result<(), Error> {
    let evidence = Path::new(env!("CARGO_TARGET_TMPDIR")).join("ui-evidence");
    set_settings_appearance(t, "library", "light").await?;
    page.goto(&format!("/settings#tab=organizations&org={org}"))
        .await?;
    for layout in ["library", "studio"] {
        for theme in ["light", "dark"] {
            if layout == "studio" && theme == "light" {
                page.locator("#workspace-rail [data-open-personal]")
                    .press("Enter")
                    .await?;
                page.locator("#account-appearance input[value=library]")
                    .press("ArrowRight")
                    .await?;
                expect(&page.locator("#account-appearance input[value=studio]"))
                    .to_be_focused()
                    .await?;
                expect(&page.locator(".appearance-sync [role=status]"))
                    .to_have_text("Appearance saved.")
                    .await?;
                expect(&page.locator("html"))
                    .to_have_attribute("data-workspace-layout", "studio")
                    .await?;
                page.locator("#account-appearance [data-personal-back]")
                    .press("Enter")
                    .await?;
                expect(&page.locator("#settings-content"))
                    .to_have_attribute("data-settings-tab", "connections")
                    .await?;
                expect(&page.locator("#settings-content"))
                    .to_have_attribute("data-settings-org", org)
                    .await?;
            }
            set_settings_appearance(t, layout, theme).await?;
            page.reload().await?;
            expect(&page.locator("html"))
                .to_have_attribute("data-workspace-layout", layout)
                .await?;
            expect(&page.locator("html"))
                .to_have_attribute("data-theme", theme)
                .await?;
            for (index, tab) in TABS.into_iter().enumerate() {
                let tab_button = page.locator(&format!("#settings-tab-{tab}"));
                if index == 0 {
                    tab_button.press("Home").await?;
                } else {
                    page.keyboard().press("ArrowRight").await?;
                }
                expect(&tab_button).to_be_focused().await?;
                expect(&tab_button)
                    .to_have_attribute("tabindex", "0")
                    .await?;
                expect(&page.locator("#settings-content"))
                    .to_have_attribute("data-settings-org", org)
                    .await?;
                match tab {
                    "organizations" => {
                        expect(&page.locator("#settings-directory-slot [aria-current=true]"))
                            .to_have_attribute("data-org-select", org)
                            .await?;
                        expect(&page.locator(
                            "[data-org-detail]:not([hidden]) .org-preset[aria-pressed=true]",
                        ))
                        .to_have_attribute("aria-label", "Forest")
                        .await?;
                    }
                    "keys" => {
                        expect(&page.locator("#key-result-count"))
                            .to_have_text("1 shown")
                            .await?;
                        expect(&page.locator("#key-owner-records"))
                            .to_be_hidden()
                            .await?;
                        expect(&page.locator("#keys tr[data-id]:not([hidden]) .key-edit"))
                            .to_be_visible()
                            .await?;
                    }
                    "notifications" => {
                        expect(&page.locator(
                            "[data-discussion-org]:not([hidden]) [data-discussion-connection]",
                        ))
                        .to_contain_text("No organization credential is configured")
                        .await?;
                        expect(&page.locator(
                            "[data-notification-org]:not([hidden]) [data-webhook-events]",
                        ))
                        .to_have_text("feedback")
                        .await?;
                    }
                    "connections" => {
                        expect(&page.locator(&format!(r#"[data-connection-id="{org}-metrics"]"#)))
                            .to_be_visible()
                            .await?;
                        expect(&page.locator("#conn-result-count"))
                            .to_have_text("1 shown")
                            .await?;
                    }
                    _ => unreachable!(),
                }
                for width in [320, 390, 768, 1024, 1440] {
                    page.set_viewport(width, 900, 1.0).await?;
                    let dimensions = page.evaluate(r#"(() => {
                        const root = document.documentElement;
                        const unlabeled = [...document.querySelectorAll('#settings-content :is(input,select,textarea)')]
                            .filter(control => control.getClientRects().length && !control.labels?.length &&
                                !control.hasAttribute('aria-label') && !control.hasAttribute('aria-labelledby'))
                            .map(control => control.id || control.name || control.type);
                        return { width: root.clientWidth, scroll: root.scrollWidth, unlabeled };
                    })()"#).await?;
                    assert_eq!(
                        dimensions["scroll"], dimensions["width"],
                        "{layout} {theme} {tab} {width}px {dimensions}"
                    );
                    assert_eq!(
                        dimensions["unlabeled"],
                        json!([]),
                        "{layout} {theme} {tab} {width}px"
                    );
                    if matches!(width, 390 | 1440) && tab != "connections" {
                        page.evaluate("window.scrollTo(0, 0)").await?;
                        capture(
                            page,
                            &evidence,
                            &format!("admin-{tab}-{layout}-{theme}-{width}.png"),
                        )
                        .await?;
                    }
                }
            }
        }
    }
    assert!(page.page_errors().is_empty(), "{:?}", page.page_errors());
    set_settings_appearance(t, "library", "light").await?;
    Ok(())
}

async fn set_settings_appearance(t: &Fixture, layout: &str, theme: &str) -> Result<(), Error> {
    let response = t
        .api(
            "PATCH",
            "/api/me/appearance",
            Some(json!({
                "workspaceLayout": layout, "libraryTheme": theme, "studioTheme": theme
            })),
        )
        .await?;
    assert_eq!(response.status, 200, "{}", response.text());
    Ok(())
}

async fn capture(page: &Page, dir: &Path, filename: &str) -> Result<(), Error> {
    page.evaluate("document.fonts.ready.then(() => true)")
        .await?;
    let png = page.screenshot().await?;
    std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::write(dir.join(filename), png))
        .map_err(|error| Error::Protocol(format!("could not save {filename}: {error}")))
}

async fn bound_connection(t: Ctx) -> Result<(), Error> {
    let id = format!("bound-metrics-{}", t.run_id);
    let source = format!("/settings/data-sources/{id}");
    let created = new_source(&t, &id, &t.org, true).await?;
    let key = t.publisher_key().await?;
    let artifact = t
        .publish(&key, "Bound dashboard", "<p>Fixture</p>", None)
        .await?;
    let artifact_id = artifact["id"].as_str().expect("fixture artifact ID");
    let bindings = format!("/settings/data-bindings/{artifact_id}");
    let response = t
        .api(
            "PUT",
            &bindings,
            Some(json!({"bindings": {
                "metrics": {"source": id, "operations": ["summary"]}
            }})),
        )
        .await?;
    assert!(
        response.ok(),
        "could not bind the fixture: {}",
        response.status
    );
    let page = t.page().await?;
    page.goto(&format!(
        "/settings/connections#tab=connections&org={}",
        t.org
    ))
    .await?;
    page.locator(&format!(r#"[data-connection-id="{id}"]"#))
        .click()
        .await?;
    expect(&page.locator("#conn-artifacts"))
        .to_contain_text("Bound dashboard")
        .await?;
    expect(&page.locator("#conn-delete"))
        .to_be_disabled()
        .await?;
    page.locator("#conn-toggle").click().await?;
    let dialog = page.get_by_role(Role::new("dialog").exact_name("Disable connection"));
    expect(&dialog)
        .to_contain_text("1 artifact uses this connection")
        .await?;
    dialog
        .get_by_role(Role::new("button").exact_name("Cancel"))
        .click()
        .await?;
    let after_cancel = t.api("GET", &source, None).await?.json();
    assert_eq!(after_cancel["version"], created["version"]);
    assert_eq!(after_cancel["enabled"], true);
    assert!(
        !page
            .requests()
            .iter()
            .any(|request| request.method == "POST" && request.url.ends_with("/disable"))
    );

    page.locator("#conn-enabled").click().await?;
    page.locator("#conn-save").click().await?;
    expect(&dialog)
        .to_contain_text("1 artifact uses this connection")
        .await?;
    dialog
        .get_by_role(Role::new("button").exact_name("Cancel"))
        .click()
        .await?;
    let after_form_cancel = t.api("GET", &source, None).await?.json();
    assert_eq!(after_form_cancel["version"], created["version"]);
    assert_eq!(after_form_cancel["enabled"], true);
    page.locator("#conn-enabled").click().await?;

    let disabled = t
        .api(
            "POST",
            &format!("{source}/disable"),
            Some(json!({"expected_version":created["version"]})),
        )
        .await?;
    assert!(disabled.ok());
    page.locator("#conn-save").click().await?;
    expect(&page.locator("#conn-stale")).to_be_visible().await?;
    expect(&page.locator("#conn-save")).to_be_disabled().await?;
    page.locator("#conn-reload").click().await?;
    expect(&page.locator("#conn-toggle"))
        .to_have_text("Enable connection")
        .await?;
    expect(&page.locator("#conn-stale")).to_be_hidden().await?;
    expect(&page.locator("#conn-artifacts"))
        .to_contain_text("Bound dashboard")
        .await?;
    expect(&page.locator("#conn-delete"))
        .to_be_disabled()
        .await?;

    page.locator("#conn-toggle").click().await?;
    expect(&page.locator("#conn-toggle"))
        .to_have_text("Disable connection")
        .await?;
    page.locator("#conn-toggle").click().await?;
    dialog
        .get_by_role(Role::new("button").exact_name("Disable connection"))
        .click()
        .await?;
    expect(&page.locator("#conn-toggle"))
        .to_have_text("Enable connection")
        .await?;
    expect(&page.locator("#conn-delete"))
        .to_be_disabled()
        .await?;
    let current = t.api("GET", &source, None).await?.json();
    assert_eq!(current["enabled"], false);

    assert!(
        t.api("PUT", &bindings, Some(json!({"bindings":{}})))
            .await?
            .ok()
    );
    assert!(
        t.api(
            "DELETE",
            &source,
            Some(json!({"expected_version":current["version"]}))
        )
        .await?
        .ok()
    );
    assert!(
        t.api("DELETE", &format!("/{artifact_id}"), None)
            .await?
            .ok()
    );
    Ok(())
}

async fn operator_connection(t: Ctx) -> Result<(), Error> {
    let binary = binary_from_env()
        .map_err(Error::Protocol)?
        .expect("e2e server binary");
    let operator = t
        .server()
        .log_path()
        .with_file_name("operator-sources-settings.json");
    std::fs::write(
        &operator,
        json!({"sources":[{
            "id":"operator-metrics", "org":"operator-fixture", "kind":"http",
            "base_url":"http://127.0.0.1:9", "operations":{"summary":{"path":"/summary"}}
        }]})
        .to_string(),
    )
    .map_err(|error| Error::Protocol(error.to_string()))?;
    let mut options = ServerOptions::new(binary);
    options.admin_email.clone_from(&t.admin);
    options.env.push((
        "ARTIFACT_DATA_SOURCES_FILE".into(),
        operator.display().to_string(),
    ));
    let server = Server::start(&options).await?;
    let mut page = t.page().await?;
    page.set_base_url(server.base_url());
    let api = browser_tests::http::Client::new(server.base_url(), &[(IDENTITY_HEADER, &t.admin)]);
    let org = api
        .send(
            "POST",
            "/settings/orgs",
            Some(browser_tests::http::Body::Json(
                json!({"name":"operator-fixture","label":"Operator fixture"}),
            )),
            &[
                ("x-artifact-mutation", "1"),
                ("sec-fetch-site", "same-origin"),
            ],
        )
        .await?;
    assert_eq!(org.status, 200);
    page.goto("/settings/connections#tab=connections&org=operator-fixture")
        .await?;
    page.locator(r#"[data-connection-id="operator-metrics"]"#)
        .click()
        .await?;
    expect(&page.locator("#conn-notice"))
        .to_contain_text("comes from the operator file")
        .await?;
    for id in [
        "conn-save",
        "conn-toggle",
        "conn-delete",
        "conn-add-header",
        "conn-add-operation",
        "conn-add-subscription",
    ] {
        expect(&page.locator(&format!("#{id}")))
            .to_be_hidden()
            .await?;
    }
    expect(&page.locator("#conn-url")).to_be_disabled().await?;
    expect(&page.locator("#conn-test")).to_be_visible().await?;
    expect(&page.locator("#conn-impact-section"))
        .to_be_visible()
        .await?;
    server.stop().await;
    Ok(())
}
