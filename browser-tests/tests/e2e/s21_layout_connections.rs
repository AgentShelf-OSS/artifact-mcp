//! Signed-in registry, connection editor and artifact binding journeys.

use std::path::Path;

use browser_tests::{
    Error, Page, Role,
    e2e::{Case, Ctx, Identity},
    e2e_case, expect,
    http::Body,
};
use serde_json::{Value, json};

const SPEC: &str = "layout-connections";
const SOURCES: &str = "/settings/data-sources";
const MUTATION: &[(&str, &str)] = &[
    ("X-Artifact-Mutation", "1"),
    ("Sec-Fetch-Site", "same-origin"),
];

pub fn cases() -> Vec<Case> {
    vec![e2e_case!(
        SPEC,
        "registers, inspects and binds an existing artifact in both layouts",
        first_binding
    )]
}

async fn source(t: &Ctx, id: &str, org: &str, enabled: bool) -> Result<Value, Error> {
    let reply = t
        .api(
            "POST",
            SOURCES,
            Some(json!({
                "enabled": enabled, "definition": {
                    "id": id, "org": org, "kind": "push",
                    "operations": {"capacity": {"key": "regional-capacity"}, "nodes": {}},
                    "subscriptions": {"changes": {"transport": "push"}}
                }
            })),
        )
        .await?;
    assert_eq!(reply.status, 201, "{}", reply.text());
    Ok(reply.json())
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

async fn assert_width(page: &Page, width: u32) -> Result<(), Error> {
    let sizes = page
        .evaluate(
            r#"(() => {
                const root = document.documentElement;
                const dialog = document.querySelector('#conn-binding-dialog');
                return [root.clientWidth, root.scrollWidth, dialog.clientWidth, dialog.scrollWidth];
            })()"#,
        )
        .await?;
    let sizes: Vec<u64> = serde_json::from_value(sizes).expect("computed widths");
    assert!(
        sizes[1] <= sizes[0] + 1 && sizes[3] <= sizes[2] + 1,
        "{width}px: {sizes:?}"
    );
    Ok(())
}

async fn layouts(t: &Ctx, page: &Page, id: &str, peer: &str) -> Result<(), Error> {
    let row = page.locator(&format!(r#"[data-connection-id="{id}"]"#));
    let peer_row = page.locator(&format!(r#"[data-connection-id="{peer}"]"#));
    let admin = t.request_as(&Identity::Admin);
    for layout in ["library", "studio"] {
        for theme in ["light", "dark"] {
            let appearance = admin
                .send(
                    "PATCH",
                    "/api/me/appearance",
                    Some(Body::Json(json!({
                        "workspaceLayout": layout, "libraryTheme": theme, "studioTheme": theme,
                        "studioDiscoveryDismissed": true
                    }))),
                    MUTATION,
                )
                .await?;
            assert_eq!(appearance.status, 200, "{}", appearance.text());
            page.set_viewport(1440, 960, 1.0).await?;
            page.goto(&format!(
                "/settings/connections?appearance={layout}-{theme}#tab=connections&org={}",
                t.org
            ))
            .await?;
            let root = page.locator("html");
            expect(&root)
                .to_have_attribute("data-workspace-layout", layout)
                .await?;
            expect(&root).to_have_attribute("data-theme", theme).await?;
            expect(&row).to_be_visible().await?;
            expect(&peer_row).to_be_hidden().await?;
            page.locator("#conn-all-organizations").check().await?;
            expect(&peer_row).to_be_visible().await?;
            page.locator("#conn-status-filter")
                .select_option(&["disabled"])
                .await?;
            expect(&row).to_be_hidden().await?;
            expect(&peer_row).to_be_visible().await?;
            page.locator("#conn-status-filter")
                .select_option(&["all"])
                .await?;
            page.locator("#conn-search").fill(id).await?;
            expect(&row).to_be_visible().await?;
            expect(&peer_row).to_be_hidden().await?;
            page.locator("#conn-refresh").click().await?;
            expect(&page.locator("#conn-status"))
                .to_have_text("Connection health refreshed.")
                .await?;

            for width in [320, 390, 768, 1024, 1440] {
                page.set_viewport(width, 960, 1.0).await?;
                assert_width(page, width).await?;
                if matches!(width, 320 | 1440) {
                    page.evaluate("window.scrollTo({top:0, behavior:'instant'})")
                        .await?;
                    capture(
                        page,
                        &format!("connections-{layout}-{theme}-{width}-registry.png"),
                    )
                    .await?;
                }
                row.press("Enter").await?;
                expect(&page.locator("#conn-title")).to_be_focused().await?;
                expect(&page.locator("#conn-artifacts"))
                    .to_have_text("No artifacts use this connection.")
                    .await?;
                assert_width(page, width).await?;
                if matches!(width, 320 | 1440) {
                    page.evaluate("document.querySelector('#conn-title').scrollIntoView({block:'start', behavior:'instant'})").await?;
                    capture(
                        page,
                        &format!("connections-{layout}-{theme}-{width}-editor.png"),
                    )
                    .await?;
                }
                page.locator("#conn-detail-close").press("Enter").await?;
                expect(&row).to_be_focused().await?;
            }
        }
    }
    Ok(())
}

async fn first_binding(t: Ctx) -> Result<(), Error> {
    let id = format!("capacity-{}", t.run_id);
    let peer_id = format!("paused-{}", t.run_id);
    let peer_org = format!("peer-{}", t.run_id);
    let created_org = t
        .api(
            "POST",
            "/settings/orgs",
            Some(json!({
                "name": peer_org, "label": "Peer organization"
            })),
        )
        .await?;
    assert_eq!(created_org.status, 200, "{}", created_org.text());
    let definition = source(&t, &id, &t.org, true).await?;
    let peer_definition = source(&t, &peer_id, &peer_org, false).await?;

    let key = t.publisher_key().await?;
    let artifact = t
        .publish(&key, "Capacity monitor", "<p>Fixture</p>", None)
        .await?;
    let artifact_id = artifact["id"].as_str().expect("artifact id");
    assert_eq!(
        t.api(
            "POST",
            &format!("/{artifact_id}/visibility"),
            Some(json!({"hidden":true})),
        )
        .await?
        .status,
        200
    );
    let peer_key = t.publisher_key_for_org(&peer_org).await?;
    let peer_artifact = t
        .publish(
            &peer_key,
            "Other organization's artifact",
            "<p>Fixture</p>",
            None,
        )
        .await?;
    let peer_artifact_id = peer_artifact["id"].as_str().expect("peer artifact id");
    let member_email = format!("member-{}@example.test", t.run_id);
    assert_eq!(
        t.api(
            "POST",
            &format!("/settings/orgs/{}/emails", t.org),
            Some(json!({
                "email": member_email
            }))
        )
        .await?
        .status,
        200
    );

    let route = format!("{SOURCES}/{id}");
    let candidates = format!("{route}/binding-candidates");
    let member_identity = Identity::email(&member_email);
    let member = t.request_as(&member_identity);
    assert_eq!(member.get("/settings/connections").await?.status, 403);
    assert_eq!(member.get(&candidates).await?.status, 403);
    assert_eq!(
        t.request_as(&Identity::Anonymous)
            .get(&candidates)
            .await?
            .status,
        403
    );
    let projection = t.api("GET", &candidates, None).await?;
    assert_eq!(
        projection.header("cache-control"),
        Some("private, no-store, no-transform")
    );
    let candidates_json = projection.json();
    let rows = candidates_json["artifacts"]
        .as_array()
        .expect("candidate array");
    assert!(rows.contains(&json!({"id":artifact_id,"title":"Capacity monitor"})));
    assert!(!rows.iter().any(|row| row["id"] == peer_artifact_id));

    let manifest = json!({"bindings": {"fleet": {
        "source":id, "operations":["capacity"], "subscriptions":["changes"]
    }}});
    let other_path = format!("/settings/data-bindings/{peer_artifact_id}");
    assert_eq!(
        t.api("PUT", &other_path, Some(manifest.clone()))
            .await?
            .status,
        400
    );
    let binding_path = format!("/settings/data-bindings/{artifact_id}");
    assert_eq!(
        member
            .send(
                "PUT",
                &binding_path,
                Some(Body::Json(manifest.clone())),
                MUTATION
            )
            .await?
            .status,
        403
    );
    let member_page = t.page_as(member_identity).await?;
    member_page.goto("/?browse=1").await?;
    expect(&member_page.get_by_role(Role::new("link").exact_name("Settings")))
        .to_be_hidden()
        .await?;

    let page = t.page().await?;
    layouts(&t, &page, &id, &peer_id).await?;
    let row = page.locator(&format!(r#"[data-connection-id="{id}"]"#));
    row.press("Enter").await?;
    expect(&page.locator("#conn-title")).to_be_focused().await?;
    page.locator("#conn-test").click().await?;
    expect(&page.locator("#conn-test-result"))
        .to_contain_text("Check passed")
        .await?;

    let add = page.locator("#conn-start-binding");
    let picker = page.locator("#conn-binding-artifact");
    add.press("Enter").await?;
    expect(&picker).to_be_focused().await?;
    page.keyboard().press("Escape").await?;
    expect(&add).to_be_focused().await?;
    add.press("Enter").await?;
    expect(&picker).to_be_focused().await?;
    picker.select_option(&[artifact_id]).await?;
    page.locator("#conn-binding-next").press("Enter").await?;
    let name = page.locator(r#"#conn-bindings [data-field="name"]"#);
    expect(&name).to_be_focused().await?;
    name.fill("fleet").await?;
    expect(&page.locator(r#"#conn-bindings [data-field="source"]"#))
        .to_have_value(id.as_str())
        .await?;
    page.locator(r#"[data-grant="operations"] input[value="capacity"]"#)
        .check()
        .await?;
    page.locator(r#"[data-grant="subscriptions"] input[value="changes"]"#)
        .check()
        .await?;
    for width in [320, 390, 768, 1024, 1440] {
        page.set_viewport(width, 960, 1.0).await?;
        assert_width(&page, width).await?;
        if matches!(width, 320 | 1440) {
            capture(
                &page,
                &format!("connections-studio-dark-{width}-binding.png"),
            )
            .await?;
        }
    }
    page.locator("#conn-binding-save").click().await?;
    expect(&page.locator("#conn-status"))
        .to_have_text("Artifact bindings saved.")
        .await?;
    let artifacts = page.locator("#conn-artifacts");
    expect(&artifacts)
        .to_contain_text("Capacity monitor")
        .await?;
    expect(&artifacts)
        .to_contain_text("fleet · operations: capacity · subscriptions: changes")
        .await?;
    expect(&page.locator("#conn-delete"))
        .to_be_disabled()
        .await?;
    capture(&page, "connections-studio-dark-1440-impact.png").await?;
    page.set_viewport(320, 960, 1.0).await?;
    page.evaluate(
        "document.querySelector('#conn-impact-section').scrollIntoView({block:'center', behavior:'instant'})",
    )
    .await?;
    assert_width(&page, 320).await?;
    capture(&page, "connections-studio-dark-320-impact.png").await?;
    let binding_response = t.api("GET", &binding_path, None).await?;
    assert_eq!(binding_response.json()["bindings"], manifest["bindings"]);
    let deleted = t
        .api(
            "DELETE",
            &route,
            Some(json!({"expected_version": definition["version"]})),
        )
        .await?;
    assert_eq!(deleted.status, 409);
    assert_eq!(deleted.json()["error"], "source_in_use");

    artifacts
        .get_by_role(Role::new("button").exact_name("Manage bindings"))
        .click()
        .await?;
    page.get_by_role(Role::new("button").exact_name("Remove binding"))
        .click()
        .await?;
    page.locator("#conn-binding-save").click().await?;
    expect(&artifacts)
        .to_have_text("No artifacts use this connection.")
        .await?;
    expect(&page.locator("#conn-delete"))
        .to_be_enabled()
        .await?;
    for (source, version) in [
        (id, &definition["version"]),
        (peer_id, &peer_definition["version"]),
    ] {
        let reply = t
            .api(
                "DELETE",
                &format!("{SOURCES}/{source}"),
                Some(json!({"expected_version": version})),
            )
            .await?;
        assert_eq!(reply.status, 200, "{}", reply.text());
    }
    for artifact in [artifact_id, peer_artifact_id] {
        let reply = t.api("DELETE", &format!("/{artifact}"), None).await?;
        assert!(reply.ok(), "{}", reply.text());
    }
    assert!(
        t.api("DELETE", &format!("/settings/orgs/{peer_org}"), None)
            .await?
            .ok()
    );
    Ok(())
}
