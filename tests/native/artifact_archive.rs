//! ADR-0028: archived artifacts leave every list, keep their links, and come back intact.

use std::{collections::BTreeSet, path::PathBuf, sync::Arc};

use artifact_mcp::{
    artifacts::lifecycle::{FaultPoint, ScriptedFaults, testing::RawLifecycleTestExt as _},
    config::{AppConfig, Secret, SeedKeys},
    model::{ArchiveAction, ArtifactContent, ArtifactId, ArtifactUpdate},
    ports::ArtifactService as _,
    security::access::AccessPolicy,
};
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use tower::ServiceExt;

use super::u08_support::{Fixture, mutation_audit};
use super::u20_runtime::runtime;

const ADMIN: &str = "admin@example.test";
const MEMBER: &str = "reader@acme.test";

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "artifact-mcp-archive-{label}-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).expect("create archive test directory");
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ignored = std::fs::remove_dir_all(&self.0);
    }
}

struct Observer;

impl runtime::StartupObserver for Observer {
    fn stage(&self, _stage: runtime::StartupStage) {}
}

fn config_for(data_dir: &std::path::Path) -> AppConfig {
    let mut config = AppConfig {
        data_dir: data_dir.to_path_buf(),
        audit_ledger_hmac_key: Some(Secret::new("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=")),
        public_base_url: "http://conformance.test".to_owned(),
        seed_keys: SeedKeys::parse(
            "administrator:admin:admin-secret,owner:acme:owner-secret,foreign:other:foreign-secret",
        ),
        ..AppConfig::defaults()
    };
    config.access.trust_headers = true;
    config.access.header_trust_allow_insecure = true;
    config.access.admin_emails = BTreeSet::from([ADMIN.to_owned()]);
    config
}

async fn tool(router: &Router, key: &str, name: &str, arguments: Value) -> Value {
    let body = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": {
            "name": name,
            "arguments": arguments,
            "_meta": {
                "io.modelcontextprotocol/protocolVersion": "2026-07-28",
                "io.modelcontextprotocol/clientCapabilities": {}
            }
        }
    });
    let response = router
        .clone()
        .oneshot(
            Request::post("/mcp")
                .header("authorization", format!("Bearer {key}"))
                .header("content-type", "application/json")
                .header("mcp-protocol-version", "2026-07-28")
                .header("mcp-method", "tools/call")
                .header("mcp-name", name)
                .body(Body::from(body.to_string()))
                .expect("MCP request"),
        )
        .await
        .expect("MCP response");
    let bytes = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("MCP body");
    serde_json::from_slice::<Value>(&bytes).expect("MCP JSON")["result"].take()
}

async fn web(
    router: &Router,
    email: &str,
    method: &str,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, String) {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header("cf-access-authenticated-user-email", email)
        .header("x-artifact-mutation", "1")
        .header("sec-fetch-site", "same-origin")
        .header("content-type", "application/json")
        .body(body.map_or_else(Body::empty, |value| Body::from(value.to_string())))
        .expect("web request");
    let response = router.clone().oneshot(request).await.expect("web response");
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("web body");
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

async fn web_json(
    router: &Router,
    email: &str,
    method: &str,
    path: &str,
    body: Option<Value>,
) -> Value {
    let (status, text) = web(router, email, method, path, body).await;
    assert!(status.is_success(), "{method} {path}: {status} {text}");
    serde_json::from_str(&text).expect("JSON response")
}

async fn publish(router: &Router, key: &str, title: &str) -> String {
    let published = tool(
        router,
        key,
        "publish_artifact",
        json!({ "html": format!("<p>{title}</p>"), "title": title, "category": "Reports" }),
    )
    .await;
    published["structuredContent"]["id"]
        .as_str()
        .unwrap_or_else(|| panic!("published id: {published}"))
        .to_owned()
}

/// IDs from `list_artifacts`, in the listed order.
fn listed(result: &Value) -> Vec<&str> {
    result["structuredContent"]["artifacts"]
        .as_array()
        .expect("artifact rows")
        .iter()
        .map(|row| row["id"].as_str().expect("row id"))
        .collect()
}

#[tokio::test]
async fn archiving_changes_only_the_lists_and_is_audited_once_per_artifact() {
    let fixture = Fixture::new("archive-metadata");
    let first = fixture.publish_single("first").await;
    let second = fixture.publish_single("second").await;
    let viewer = artifact_mcp::model::Viewer {
        email: Some(ADMIN.into()),
        org: Some("admin".into()),
        is_admin: true,
    };
    let authorized = |meta: &artifact_mcp::model::ArtifactMeta| {
        AccessPolicy::authorize_viewer(&viewer, Some(meta.clone())).expect("authorized")
    };

    let archived = fixture
        .store
        .set_archived(
            vec![authorized(&first)],
            ArchiveAction::Archive,
            mutation_audit(),
        )
        .await
        .expect("archive");
    assert_eq!(archived, std::slice::from_ref(&first.id));
    let row = fixture.reload(&first).expect("archived row");
    assert!(row.archived_at.is_some());
    assert_eq!(row.updated_at, first.updated_at, "not a content change");
    assert_eq!(row.revision, first.revision);

    // Only the artifact that is not archived yet changes and is audited.
    let again = fixture
        .store
        .set_archived(
            vec![authorized(&first), authorized(&second)],
            ArchiveAction::Archive,
            mutation_audit(),
        )
        .await
        .expect("archive both");
    assert_eq!(again, std::slice::from_ref(&second.id));
    let ids = |archived| fixture.store.list_org_ids(&first.org, true, archived);
    assert_eq!(ids(false).await.expect("library"), Vec::<ArtifactId>::new());
    assert_eq!(ids(true).await.expect("archive").len(), 2);

    let restored = fixture
        .store
        .set_archived(
            vec![authorized(&first)],
            ArchiveAction::Undo,
            mutation_audit(),
        )
        .await
        .expect("restore");
    assert_eq!(restored, std::slice::from_ref(&first.id));
    assert_eq!(fixture.reload(&first).expect("row"), first);
    assert_eq!(
        ids(false).await.expect("library"),
        std::slice::from_ref(&first.id)
    );
    for (operation, expected) in [("artifact.archive", 2), ("artifact.unarchive", 1)] {
        assert_eq!(
            fixture.count(&format!(
                "SELECT COUNT(*) FROM security_audit_events WHERE operation = '{operation}'"
            )),
            expected,
            "{operation}"
        );
    }
}

#[tokio::test]
async fn an_update_returns_an_artifact_to_the_library_and_a_failed_one_does_not() {
    for (label, faults, returns) in [
        ("archive-update", ScriptedFaults::new(), true),
        (
            "archive-update-fault",
            ScriptedFaults::new().fail_once(FaultPoint::UpdateSwap),
            false,
        ),
    ] {
        let fixture = Fixture::with_faults(label, Arc::new(faults));
        let meta = fixture.publish_single("old").await;
        fixture.count("UPDATE artifacts SET archived_at = '2026-12-24 08:00:00' RETURNING 1");
        let archived = fixture.reload(&meta).expect("archived row");
        let result = fixture
            .store
            .update_for(
                &archived,
                ArtifactUpdate {
                    expected_revision: 1,
                    acting_client_id: None,
                    title: None,
                    description: None,
                    category: None,
                    content: Some(ArtifactContent::SingleHtml("new".to_owned())),
                    starter_slug: None,
                },
                mutation_audit(),
            )
            .await;
        assert_eq!(result.is_ok(), returns, "{label}");
        if let Ok(updated) = result {
            assert_eq!(updated.meta.archived_at, None, "{label}");
        }
        let row = fixture.reload(&meta).expect("row");
        assert_eq!(row.archived_at.is_none(), returns, "{label}");
    }
}

#[tokio::test]
async fn archived_artifacts_leave_every_list_and_return_to_their_folder() {
    let temp = TempDir::new("lists");
    runtime::run_with_bind(
        config_for(&temp.0),
        Arc::new(Observer),
        |_host, _port, router| async move {
            web_json(&router, ADMIN, "POST", "/settings/orgs", Some(json!({ "name": "acme", "domain": "acme.test" }))).await;
            web_json(&router, ADMIN, "POST", "/settings/orgs", Some(json!({ "name": "other" }))).await;
            let kept = publish(&router, "owner-secret", "Kept report").await;
            let old = publish(&router, "owner-secret", "Old report").await;
            let foreign = publish(&router, "foreign-secret", "Foreign report").await;
            let folder = web_json(&router, MEMBER, "POST", "/collections",
                Some(json!({ "org": "acme", "name": "Reports", "artifactIds": [kept, old] }))).await;
            let folder = folder["id"].as_str().expect("folder id").to_owned();

            // One request reports what changed and does not say why the others were refused.
            let result = tool(&router, "owner-secret", "archive_artifacts",
                json!({ "artifact_ids": [old, foreign, "missing00000"] })).await;
            assert_eq!(result["structuredContent"], json!({
                "archived": true, "changed": [old], "unchanged": [], "refused": [foreign, "missing00000"]
            }));

            let result = tool(&router, "owner-secret", "list_artifacts", json!({})).await;
            assert_eq!(listed(&result), [&kept]);
            assert_eq!(result["structuredContent"]["archived_count"], 1);
            let result = tool(&router, "owner-secret", "list_artifacts", json!({ "include_archived": true })).await;
            assert_eq!(listed(&result), [&kept, &old]);
            assert!(result["structuredContent"]["artifacts"][1]["archived_at"].is_string());

            let library = web_json(&router, MEMBER, "GET", "/api/library", None).await;
            assert_eq!(library["orgs"][0]["artifacts"].as_array().expect("library rows").len(), 1);
            let totals = web_json(&router, MEMBER, "GET", "/api/library?view=navigation", None).await;
            assert_eq!((&totals["orgs"][0]["all"], &totals["orgs"][0]["archived"]), (&json!(1), &json!(1)));
            let folders = web_json(&router, MEMBER, "GET", "/collections?org=acme&include=projection", None).await;
            assert_eq!(folders["collections"][0]["artifactIds"], json!([kept]));
            assert_eq!(folders["collections"][0]["artifactCount"], 1);
            assert_eq!(folders["uncollectedCount"], 0);
            let collection = tool(&router, "owner-secret", "get_collection", json!({ "id": folder })).await;
            assert_eq!(collection["structuredContent"]["collection"]["artifact_count"], 1, "{collection}");

            // The page keeps the card for the Archive view, after the library cards.
            let (_, gallery) = web(&router, MEMBER, "GET", "/", None).await;
            let card = |id: &str| gallery.find(&format!("data-id=\"{id}\"")).expect("card");
            assert!(card(&kept) < card(&old));
            assert_eq!(gallery.matches("data-archived=\"1\"").count(), 1);
            assert!(gallery.contains("data-library-total=\"all\">1<"));
            assert!(gallery.contains("data-library-total=\"archived\">1<"));

            // The link still opens it, says so, and steps through the archive.
            let (status, viewer) = web(&router, MEMBER, "GET", &format!("/{old}"), None).await;
            assert_eq!(status, StatusCode::OK);
            assert!(viewer.contains("id=\"varchived\" role=\"status\">"));
            assert!(viewer.contains("<strong>1</strong> / 1"));

            let restored = web_json(&router, ADMIN, "POST", "/api/archive",
                Some(json!({ "artifactIds": [old, kept], "action": "undo" }))).await;
            assert_eq!(restored, json!({
                "changed": [old], "unchanged": [kept], "refused": []
            }));
            let folders = web_json(&router, MEMBER, "GET", "/collections?org=acme&include=projection", None).await;
            assert_eq!(folders["collections"][0]["artifactCount"], 2);
            let result = tool(&router, "owner-secret", "list_artifacts", json!({})).await;
            assert_eq!(listed(&result).len(), 2);
            assert!(result["structuredContent"].get("archived_count").is_none());
            Ok(())
        },
    )
    .await
    .expect("archive runtime");
}

#[tokio::test]
async fn only_people_who_manage_an_artifact_can_archive_it() {
    let temp = TempDir::new("access");
    runtime::run_with_bind(
        config_for(&temp.0),
        Arc::new(Observer),
        |_host, _port, router| async move {
            web_json(
                &router,
                ADMIN,
                "POST",
                "/settings/orgs",
                Some(json!({ "name": "acme", "domain": "acme.test" })),
            )
            .await;
            let id = publish(&router, "owner-secret", "Team report").await;

            // A member who can open it but did not publish it, a stranger, and a missing id.
            let mut answers = Vec::new();
            for (email, target) in [
                (MEMBER, id.as_str()),
                ("someone@elsewhere.test", id.as_str()),
                (MEMBER, "missing00000"),
            ] {
                answers.push(
                    web(
                        &router,
                        email,
                        "POST",
                        "/api/archive",
                        Some(json!({ "artifactIds": [target], "action": "archive" })),
                    )
                    .await,
                );
            }
            assert_eq!(answers[0].0, StatusCode::FORBIDDEN, "{answers:?}");
            assert!(
                answers.iter().all(|answer| *answer == answers[0]),
                "{answers:?}"
            );

            let too_many: Vec<_> = (0..101).map(|index| format!("artifact{index}")).collect();
            for body in [
                json!({ "artifactIds": [], "action": "archive" }),
                json!({ "artifactIds": too_many, "action": "archive" }),
                json!({ "artifactIds": [7], "action": "archive" }),
                json!({ "artifactIds": [id] }),
                json!({ "artifactIds": [id], "action": "delete" }),
            ] {
                let (status, text) = web(&router, ADMIN, "POST", "/api/archive", Some(body)).await;
                assert_eq!(status, StatusCode::BAD_REQUEST, "{text}");
            }
            let refused = tool(
                &router,
                "foreign-secret",
                "archive_artifacts",
                json!({ "artifact_ids": [id] }),
            )
            .await;
            assert_eq!(refused["isError"], true, "{refused}");
            let result = tool(&router, "owner-secret", "list_artifacts", json!({})).await;
            assert_eq!(listed(&result), [&id]);
            Ok(())
        },
    )
    .await
    .expect("archive runtime");
}

fn change(database: &std::path::Path, sql: &str, value: &str) {
    rusqlite::Connection::open(database)
        .expect("open database")
        .execute(sql, [value])
        .expect("change the database");
}

/// The card's suggestion reason, if the page suggests archiving it.
fn suggestion<'a>(gallery: &'a str, id: &str) -> Option<&'a str> {
    let start = gallery.find(&format!("data-id=\"{id}\"")).expect("card");
    let card = gallery[start..]
        .split("</article>")
        .next()
        .expect("card end");
    card.split("class=\"tidy-reason\">")
        .nth(1)?
        .split('<')
        .next()
}

#[tokio::test]
async fn tidy_up_suggests_unused_work_until_someone_opens_or_keeps_it() {
    let temp = TempDir::new("tidy");
    let database = temp.0.join("artifacts.db");
    runtime::run_with_bind(
        config_for(&temp.0),
        Arc::new(Observer),
        |_host, _port, router| async move {
            web_json(
                &router,
                ADMIN,
                "POST",
                "/settings/orgs",
                Some(json!({ "name": "acme", "domain": "acme.test" })),
            )
            .await;
            let mut ids = Vec::new();
            for title in [
                "Fresh plan",
                "Forgotten",
                "Favorite",
                "Shared",
                "Discussed",
                "Opened by admin",
                "Kept",
                "Restored",
            ] {
                ids.push(publish(&router, "owner-secret", title).await);
            }
            let [
                fresh,
                forgotten,
                favorite,
                shared,
                discussed,
                opened,
                kept,
                restored,
            ] = ids.as_slice()
            else {
                panic!("eight artifacts");
            };
            web_json(
                &router,
                MEMBER,
                "POST",
                &format!("/{favorite}/react"),
                Some(json!({ "favorite": true })),
            )
            .await;
            web_json(
                &router,
                ADMIN,
                "POST",
                &format!("/{shared}/share"),
                Some(json!({ "expires": "never" })),
            )
            .await;
            web_json(
                &router,
                MEMBER,
                "POST",
                &format!("/{discussed}/feedback"),
                Some(json!({ "body": "Later" })),
            )
            .await;
            // Everything but the first was made 70 days ago.
            change(
                &database,
                "UPDATE artifact_revisions SET created_at = datetime('now', '-70 days') \
                 WHERE artifact_id <> ?1",
                fresh,
            );

            let page = |email: &'static str| {
                let router = router.clone();
                async move { web(&router, email, "GET", "/?cards=all", None).await.1 }
            };
            let suggested = |gallery: &str| -> Vec<String> {
                ids.iter()
                    .filter(|id| suggestion(gallery, id).is_some())
                    .cloned()
                    .collect()
            };
            // Visits are recorded only since today, so nobody can say yet that one was not opened.
            assert!(suggested(&page(ADMIN).await).is_empty());
            change(
                &database,
                "UPDATE schema_migrations SET applied_at = datetime('now', '-70 days') \
                 WHERE version <> ?1",
                "0",
            );
            let gallery = page(ADMIN).await;
            assert_eq!(
                suggested(&gallery),
                [forgotten, opened, kept, restored].map(Clone::clone)
            );
            assert_eq!(
                suggestion(&gallery, forgotten),
                Some("Nobody has opened it. Last changed 70 days ago.")
            );
            assert!(gallery.contains("data-library-total=\"tidy\">4<"));
            // A member cannot archive this publisher's work, so nothing is suggested to them.
            assert!(suggested(&page(MEMBER).await).is_empty());

            // An administrator's visit counts as use, without joining the audience numbers.
            assert_eq!(
                web(&router, ADMIN, "GET", &format!("/{opened}"), None)
                    .await
                    .0,
                StatusCode::OK
            );
            let answer = web_json(
                &router,
                ADMIN,
                "POST",
                "/api/archive",
                Some(json!({ "artifactIds": [kept], "action": "keep" })),
            )
            .await;
            assert_eq!(
                answer,
                json!({ "changed": [], "unchanged": [kept], "refused": [] })
            );
            for action in ["archive", "keep"] {
                web_json(
                    &router,
                    ADMIN,
                    "POST",
                    "/api/archive",
                    Some(json!({ "artifactIds": [restored], "action": action })),
                )
                .await;
            }
            // Undo is not a decision to keep.
            for action in ["archive", "undo"] {
                web_json(
                    &router,
                    ADMIN,
                    "POST",
                    "/api/archive",
                    Some(json!({ "artifactIds": [forgotten], "action": action })),
                )
                .await;
            }
            let gallery = page(ADMIN).await;
            assert_eq!(suggested(&gallery), std::slice::from_ref(forgotten));
            let stats = tool(
                &router,
                "owner-secret",
                "artifact_stats",
                json!({ "id": opened }),
            )
            .await;
            assert_eq!(stats["structuredContent"]["views"], 0, "{stats}");
            Ok(())
        },
    )
    .await
    .expect("tidy runtime");
}
