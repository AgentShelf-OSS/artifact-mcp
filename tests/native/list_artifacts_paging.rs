//! Paging for the modern `list_artifacts` tool (issue #47): an explicit page, or one
//! default page of 50 rows when no `limit` is given.
//!
//! Rows are seeded directly so `created_at` ties and page boundaries are deterministic. Every
//! call goes through the production dispatcher with the modern protocol era, so schema
//! validation, scope resolution and the handler are all exercised; the identities below are
//! exactly what the key and OAuth authenticators produce for the corresponding grants.

use std::collections::BTreeSet;
use std::sync::Arc;

use artifact_mcp::{
    AppDeps,
    config::AppConfig,
    error::{AppError, McpError},
    mcp::{
        dispatch::{ProtocolEra, dispatch_for_era},
        protocol::OrderedJson,
    },
    model::{ClientId, OrgId, PublisherIdentity, Role},
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::{Value, json};

use super::u08_support::{Fixture, TEST_CLIENT, TEST_ORG};

fn deps_for(fixture: &Fixture) -> AppDeps {
    let mut config = AppConfig::defaults();
    config.data_dir = fixture.data_dir().to_path_buf();
    config.oauth.built_in_admin_grants = true;
    let mut deps = super::u18_admin_routes::collection_test_deps(config);
    deps.artifacts = Arc::new(fixture.store.clone());
    deps
}

fn identity(client: &str, org: &str, role: Role) -> PublisherIdentity {
    PublisherIdentity {
        client_id: ClientId::from(client),
        org: OrgId::from(org),
        label: "paging test".to_owned(),
        role,
        scopes: None,
    }
}

fn org_reader() -> PublisherIdentity {
    identity("org-reader", TEST_ORG, Role::Reader)
}

fn publisher() -> PublisherIdentity {
    identity(TEST_CLIENT, TEST_ORG, Role::Author)
}

fn admin_grant() -> PublisherIdentity {
    // What a built-in administrator all-organizations grant authenticates as: an
    // OAuth identity for the `admin` organization carrying a read scope.
    let mut admin = identity("admin-grant", "admin", Role::Reader);
    admin.scopes = Some(BTreeSet::from(["artifacts:read".to_owned()]));
    admin
}

fn beta_reader() -> PublisherIdentity {
    identity("beta-reader", "beta", Role::Reader)
}

/// Insert one row directly; `created_at` is a sortable `YYYY-MM-DD HH:MM:SS` string.
fn seed(
    fixture: &Fixture,
    id: &str,
    client: &str,
    org: &str,
    created_at: &str,
    archived_at: Option<&str>,
) {
    let archived_sql = match archived_at {
        Some(value) => format!("'{value}'"),
        None => "NULL".to_owned(),
    };
    fixture.execute(&format!(
        "INSERT INTO artifacts (id, client_id, org, title, description, bytes, created_at, \
         updated_at, uploader_label, is_bundle, entry, revision, category, hidden, \
         body_sha256, archived_at) \
         VALUES ('{id}', '{client}', '{org}', 'T {id}', '', 0, '{created_at}', '{created_at}', \
                 'paging', 0, 'index.html', 1, '', 0, 'digest', {archived_sql})",
    ));
}

/// Seed rows for the usual client and organization: `(id, created_at, archived_at)`.
fn seed_rows(fixture: &Fixture, rows: &[(&str, &str, Option<&str>)]) {
    for (id, created_at, archived_at) in rows {
        seed(fixture, id, TEST_CLIENT, TEST_ORG, created_at, *archived_at);
    }
}

/// `row-0`, `row-1`, … with `created_at` at second `index`, for the usual client and org.
fn seed_numbered(fixture: &Fixture, count: usize) {
    for index in 0..count {
        seed(
            fixture,
            &format!("row-{index}"),
            TEST_CLIENT,
            TEST_ORG,
            &format!("2026-01-01 00:00:0{index}"),
            None,
        );
    }
}

/// `row-0`, `row-1`, … with `created_at` at minute `index`, for the usual client and org.
/// Unlike `seed_numbered`, this works past nine rows, so page-boundary counts fit in it.
fn seed_minute_numbered(fixture: &Fixture, count: usize) {
    for index in 0..count {
        seed(
            fixture,
            &format!("row-{index}"),
            TEST_CLIENT,
            TEST_ORG,
            &format!("2026-01-01 00:{index:02}:00"),
            None,
        );
    }
}

/// A legacy-era `list_artifacts` call, with no modern request metadata.
async fn legacy_list(deps: &AppDeps, auth: &PublisherIdentity, args: Value) -> Value {
    let message: OrderedJson = serde_json::from_value(json!({
        "jsonrpc": "2.0",
        "id": "legacy-list",
        "method": "tools/call",
        "params": { "name": "list_artifacts", "arguments": args }
    }))
    .expect("request parses");
    dispatch_for_era(&message, auth, deps, ProtocolEra::Legacy)
        .await
        .expect("legacy list_artifacts succeeds")
}

fn modern_meta() -> Value {
    json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientInfo": {"name": "paging-test", "version": "1"},
        "io.modelcontextprotocol/clientCapabilities": {}
    })
}

async fn call(deps: &AppDeps, auth: &PublisherIdentity, args: Value) -> Result<Value, McpError> {
    let message: OrderedJson = serde_json::from_value(json!({
        "jsonrpc": "2.0",
        "id": "paging-test",
        "method": "tools/call",
        "params": { "name": "list_artifacts", "arguments": args, "_meta": modern_meta() }
    }))
    .expect("request parses");
    dispatch_for_era(&message, auth, deps, ProtocolEra::Modern).await
}

fn structured(response: &Value) -> &Value {
    &response["structuredContent"]
}

fn ids(response: &Value) -> Vec<String> {
    structured(response)["artifacts"]
        .as_array()
        .expect("artifacts array")
        .iter()
        .map(|row| row["id"].as_str().expect("row id").to_owned())
        .collect()
}

fn next_cursor(response: &Value) -> Option<String> {
    structured(response)
        .get("next_cursor")
        .and_then(Value::as_str)
        .map(str::to_owned)
}

async fn list(deps: &AppDeps, auth: &PublisherIdentity, args: Value) -> Value {
    call(deps, auth, args)
        .await
        .expect("list_artifacts succeeds")
}

fn validation_error(result: Result<Value, McpError>, needle: &str) {
    match result {
        Err(McpError::Protocol(artifact_mcp::error::JsonRpcError::InvalidParams(message))) => {
            assert!(
                message.contains(needle),
                "error should name {needle:?}: {message}"
            );
        }
        other => panic!("expected an invalid-params error naming {needle:?}, got {other:?}"),
    }
}

/// Follow `next_cursor` from `base` (which must carry `limit` or a starting `cursor`) until
/// the empty cursor, returning every page's ids. Guards against a cursor loop.
async fn read_all_pages(
    deps: &AppDeps,
    auth: &PublisherIdentity,
    mut base: Value,
) -> Vec<Vec<String>> {
    let mut pages = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..100 {
        if let Some(next) = cursor.take() {
            base.as_object_mut()
                .expect("arguments object")
                .insert("cursor".to_owned(), Value::String(next));
        }
        let response = list(deps, auth, base.clone()).await;
        let next = next_cursor(&response).expect("paged answer carries next_cursor");
        pages.push(ids(&response));
        if next.is_empty() {
            return pages;
        }
        cursor = Some(next);
    }
    panic!("paging did not terminate");
}

fn flatten(pages: &[Vec<String>]) -> Vec<String> {
    pages.iter().flat_map(Vec::clone).collect()
}

#[tokio::test]
async fn paged_listing_orders_newest_first_with_id_tiebreak_across_boundary() {
    let fixture = Fixture::new("paging-order");
    let deps = deps_for(&fixture);
    // Two current rows and two archived rows share a timestamp. With limit 3 the
    // first page ends between b-tie and a-tie, and the second between arc-b and
    // arc-a: both page ends fall inside a tie, so only the `id` comparison can
    // put the next row first on the following page.
    seed_rows(
        &fixture,
        &[
            ("a-old", "2026-01-01 00:00:01", None),
            ("b-tie", "2026-01-01 00:00:05", None),
            ("a-tie", "2026-01-01 00:00:05", None),
            ("c-new", "2026-01-01 00:00:09", None),
            ("d-newer", "2026-01-01 00:00:12", None),
            ("arc-c", "2026-01-01 00:00:03", Some("2026-01-02 00:00:00")),
            ("arc-b", "2026-01-01 00:00:07", Some("2026-01-02 00:00:00")),
            ("arc-a", "2026-01-01 00:00:07", Some("2026-01-02 00:00:00")),
        ],
    );

    let pages = read_all_pages(
        &deps,
        &publisher(),
        json!({ "limit": 3, "include_archived": true }),
    )
    .await;
    assert_eq!(
        pages,
        vec![
            vec!["d-newer".to_owned(), "c-new".to_owned(), "b-tie".to_owned()],
            vec!["a-tie".to_owned(), "a-old".to_owned(), "arc-b".to_owned()],
            vec!["arc-a".to_owned(), "arc-c".to_owned()],
        ],
        "current first, then archived; created_at newest first, id descending inside a tie"
    );
}

#[tokio::test]
async fn exactly_limit_remaining_ends_with_empty_cursor_not_a_trailing_page() {
    let fixture = Fixture::new("paging-exact");
    let deps = deps_for(&fixture);
    for (index, id) in ["r1", "r2", "r3", "r4"].iter().enumerate() {
        seed(
            &fixture,
            id,
            TEST_CLIENT,
            TEST_ORG,
            &format!("2026-01-01 00:00:0{}", index + 1),
            None,
        );
    }
    let pages = read_all_pages(&deps, &publisher(), json!({ "limit": 2 })).await;
    assert_eq!(pages.len(), 2, "no trailing empty page");
    assert_eq!(flatten(&pages), vec!["r4", "r3", "r2", "r1"]);
}

#[tokio::test]
async fn empty_library_paged_returns_empty_page_with_empty_cursor() {
    let fixture = Fixture::new("paging-empty");
    let deps = deps_for(&fixture);
    let response = list(&deps, &publisher(), json!({ "limit": 5 })).await;
    assert_eq!(ids(&response), Vec::<String>::new());
    assert_eq!(structured(&response)["count"], 0);
    assert_eq!(next_cursor(&response), Some(String::new()));
    assert!(structured(&response).get("archived_count").is_none());
}

#[tokio::test]
async fn cursor_without_limit_uses_page_size_50() {
    let fixture = Fixture::new("paging-default-size");
    let deps = deps_for(&fixture);
    seed_minute_numbered(&fixture, 60);
    let first = list(&deps, &publisher(), json!({ "limit": 1 })).await;
    assert_eq!(ids(&first), vec!["row-59"]);
    let cursor = next_cursor(&first).expect("first page cursor");
    assert!(!cursor.is_empty());
    let second = list(&deps, &publisher(), json!({ "cursor": cursor })).await;
    let expected_second: Vec<String> = (9..=58).rev().map(|index| format!("row-{index}")).collect();
    assert_eq!(ids(&second), expected_second, "cursor-only page size is 50");
    assert_eq!(structured(&second)["count"], 50);
    let cursor = next_cursor(&second).expect("second page cursor");
    assert!(!cursor.is_empty());
    let third = list(&deps, &publisher(), json!({ "cursor": cursor })).await;
    let expected_third: Vec<String> = (0..=8).rev().map(|index| format!("row-{index}")).collect();
    assert_eq!(ids(&third), expected_third);
    assert_eq!(next_cursor(&third), Some(String::new()));
}

#[tokio::test]
async fn empty_cursor_alone_uses_the_default_page() {
    let fixture = Fixture::new("paging-empty-cursor");
    let deps = deps_for(&fixture);
    seed_rows(
        &fixture,
        &[
            ("one", "2026-01-01 00:00:01", None),
            ("two", "2026-01-01 00:00:02", None),
        ],
    );
    let response = list(&deps, &publisher(), json!({ "cursor": "" })).await;
    assert_eq!(ids(&response), vec!["two", "one"]);
    assert_eq!(
        next_cursor(&response),
        Some(String::new()),
        "an empty cursor is the first page, so the answer is a page"
    );

    let fixture = Fixture::new("paging-empty-cursor-51");
    let deps = deps_for(&fixture);
    seed_minute_numbered(&fixture, 51);
    let response = list(&deps, &publisher(), json!({ "cursor": "" })).await;
    assert_eq!(ids(&response).len(), 50);
    assert_eq!(structured(&response)["count"], 50);
    let cursor = next_cursor(&response).expect("empty-cursor page cursor");
    assert!(!cursor.is_empty());
    let rest = list(&deps, &publisher(), json!({ "cursor": cursor })).await;
    assert_eq!(ids(&rest), vec!["row-0"]);
    assert_eq!(next_cursor(&rest), Some(String::new()));
}

#[tokio::test]
async fn limit_may_change_between_pages() {
    let fixture = Fixture::new("paging-changing-limit");
    let deps = deps_for(&fixture);
    seed_numbered(&fixture, 6);
    let first = list(&deps, &publisher(), json!({ "limit": 2 })).await;
    assert_eq!(ids(&first), vec!["row-5", "row-4"]);
    let cursor = next_cursor(&first).expect("cursor");
    let second = list(&deps, &publisher(), json!({ "limit": 3, "cursor": cursor })).await;
    assert_eq!(ids(&second), vec!["row-3", "row-2", "row-1"]);
}

#[tokio::test]
async fn invalid_limits_are_refused_naming_limit() {
    let fixture = Fixture::new("paging-bad-limit");
    let deps = deps_for(&fixture);
    for bad in [
        json!(0),
        json!(101),
        json!(-1),
        json!(1.5),
        json!("2"),
        json!(true),
    ] {
        validation_error(
            call(&deps, &publisher(), json!({ "limit": bad })).await,
            "limit",
        );
    }
    for good in [json!(1), json!(100)] {
        assert!(
            call(&deps, &publisher(), json!({ "limit": good }))
                .await
                .is_ok()
        );
    }
}

#[tokio::test]
async fn invalid_cursors_are_refused_naming_cursor() {
    let fixture = Fixture::new("paging-bad-cursor");
    let deps = deps_for(&fixture);
    let encoded = |value: Value| URL_SAFE_NO_PAD.encode(value.to_string().as_bytes());
    let cases = [
        "!!!not-base64!!!".to_owned(),
        encoded(json!("not an object")),
        encoded(
            json!({ "v": 2, "tool": "list_artifacts", "archived": false, "ts": "2026-01-01 00:00:01", "id": "x", "include_archived": false }),
        ),
        encoded(
            json!({ "v": 1, "tool": "list_collections", "archived": false, "ts": "2026-01-01 00:00:01", "id": "x", "include_archived": false }),
        ),
        encoded(
            json!({ "v": 1, "tool": "list_artifacts", "archived": false, "ts": "2026-01-01 00:00:01", "id": "x" }),
        ),
        encoded(
            json!({ "v": 1, "tool": "list_artifacts", "archived": "no", "ts": "2026-01-01 00:00:01", "id": "x", "include_archived": false }),
        ),
        encoded(
            json!({ "v": 1, "tool": "list_artifacts", "archived": false, "ts": "2026-01-01 00:00:01", "id": "x", "include_archived": false, "extra": 1 }),
        ),
        "a".repeat(1025),
    ];
    for bad in cases {
        validation_error(
            call(&deps, &publisher(), json!({ "limit": 2, "cursor": bad })).await,
            "cursor",
        );
    }
    validation_error(
        call(&deps, &publisher(), json!({ "limit": 2, "cursor": 42 })).await,
        "cursor",
    );
}

#[tokio::test]
async fn cursor_minted_for_one_include_archived_value_is_refused_for_the_other() {
    let fixture = Fixture::new("paging-cursor-archived-flag");
    let deps = deps_for(&fixture);
    seed_rows(
        &fixture,
        &[
            ("cur-1", "2026-01-01 00:00:01", None),
            ("cur-2", "2026-01-01 00:00:02", None),
            ("old-1", "2026-01-01 00:00:03", Some("2026-01-02 00:00:00")),
        ],
    );
    let with_archived = list(
        &deps,
        &publisher(),
        json!({ "limit": 1, "include_archived": true }),
    )
    .await;
    let cursor = next_cursor(&with_archived).expect("cursor");
    validation_error(
        call(
            &deps,
            &publisher(),
            json!({ "limit": 1, "cursor": cursor.clone(), "include_archived": false }),
        )
        .await,
        "cursor",
    );
    // The same cursor still works when the flag matches.
    let continued = list(
        &deps,
        &publisher(),
        json!({ "limit": 1, "cursor": cursor, "include_archived": true }),
    )
    .await;
    assert_eq!(ids(&continued), vec!["cur-1"]);

    let without = list(&deps, &publisher(), json!({ "limit": 1 })).await;
    let cursor = next_cursor(&without).expect("cursor");
    validation_error(
        call(
            &deps,
            &publisher(),
            json!({ "limit": 1, "cursor": cursor, "include_archived": true }),
        )
        .await,
        "cursor",
    );
}

#[tokio::test]
async fn archived_rows_follow_current_and_archived_count_is_the_scope_total() {
    let fixture = Fixture::new("paging-archived");
    let deps = deps_for(&fixture);
    seed_rows(
        &fixture,
        &[
            ("cur-1", "2026-01-01 00:00:01", None),
            ("cur-2", "2026-01-01 00:00:02", None),
            ("arc-1", "2026-01-01 00:00:03", Some("2026-01-02 00:00:00")),
            ("arc-2", "2026-01-01 00:00:04", Some("2026-01-02 00:00:00")),
        ],
    );

    let first = list(
        &deps,
        &publisher(),
        json!({ "limit": 1, "include_archived": true }),
    )
    .await;
    assert_eq!(ids(&first), vec!["cur-2"]);
    assert_eq!(
        structured(&first)["archived_count"],
        2,
        "scope total, not page count"
    );
    let pages = read_all_pages(
        &deps,
        &publisher(),
        json!({ "limit": 2, "include_archived": true }),
    )
    .await;
    assert_eq!(flatten(&pages), vec!["cur-2", "cur-1", "arc-2", "arc-1"]);

    // Without include_archived, archived rows never appear, but archived_count still
    // reports the scope total, exactly as the default first page does.
    let current_only = list(&deps, &publisher(), json!({ "limit": 10 })).await;
    assert_eq!(ids(&current_only), vec!["cur-2", "cur-1"]);
    assert_eq!(structured(&current_only)["archived_count"], 2);
}

#[tokio::test]
async fn last_current_row_on_a_page_is_followed_by_archived_rows() {
    let fixture = Fixture::new("paging-current-then-archived");
    let deps = deps_for(&fixture);
    seed_rows(
        &fixture,
        &[
            ("cur-1", "2026-01-01 00:00:01", None),
            ("cur-2", "2026-01-01 00:00:02", None),
            ("arc-1", "2026-01-01 00:00:03", Some("2026-01-02 00:00:00")),
        ],
    );
    let first = list(
        &deps,
        &publisher(),
        json!({ "limit": 2, "include_archived": true }),
    )
    .await;
    assert_eq!(ids(&first), vec!["cur-2", "cur-1"]);
    let cursor = next_cursor(&first).expect("archived rows still follow");
    assert!(!cursor.is_empty());
    let second = list(
        &deps,
        &publisher(),
        json!({ "limit": 2, "cursor": cursor, "include_archived": true }),
    )
    .await;
    assert_eq!(ids(&second), vec!["arc-1"]);
    assert_eq!(next_cursor(&second), Some(String::new()));
}

#[tokio::test]
async fn pending_durability_intent_rows_are_hidden_from_pages_and_archived_count() {
    let fixture = Fixture::new("paging-durability-pending");
    let deps = deps_for(&fixture);
    seed_rows(
        &fixture,
        &[
            ("row-0", "2026-01-01 00:00:00", None),
            ("row-1", "2026-01-01 00:00:01", None),
            ("row-2", "2026-01-01 00:00:02", None),
            ("pending-current", "2026-01-01 00:00:09", None),
            ("arc-1", "2026-01-01 00:00:03", Some("2026-01-02 00:00:00")),
            (
                "pending-archived",
                "2026-01-01 00:00:08",
                Some("2026-01-02 00:00:00"),
            ),
        ],
    );
    for (intent, id) in [
        ("intent-1", "pending-current"),
        ("intent-2", "pending-archived"),
    ] {
        fixture.execute(&format!(
            "INSERT INTO artifact_durability_intents (id, artifact_id, operation, state) \
             VALUES ('{intent}', '{id}', 'publish', 'prepared')"
        ));
    }

    let pages = read_all_pages(
        &deps,
        &publisher(),
        json!({ "limit": 2, "include_archived": true }),
    )
    .await;
    assert_eq!(
        pages,
        vec![
            vec!["row-2".to_owned(), "row-1".to_owned()],
            vec!["row-0".to_owned(), "arc-1".to_owned()],
        ],
        "pending rows are hidden and do not shorten a page"
    );
    let first = list(
        &deps,
        &publisher(),
        json!({ "limit": 2, "include_archived": true }),
    )
    .await;
    assert_eq!(
        structured(&first)["archived_count"],
        1,
        "the pending archived row is not counted"
    );

    // The default first page hides the same rows, exactly as before.
    let first_page = list(&deps, &publisher(), json!({ "include_archived": true })).await;
    assert_eq!(ids(&first_page), vec!["row-2", "row-1", "row-0", "arc-1"]);
    assert_eq!(structured(&first_page)["archived_count"], 1);
    assert_eq!(next_cursor(&first_page), Some(String::new()));
}

#[tokio::test]
async fn deleting_the_cursor_row_between_pages_skips_and_repeats_nothing() {
    let fixture = Fixture::new("paging-cursor-deleted");
    let deps = deps_for(&fixture);
    seed_numbered(&fixture, 5);
    let first = list(&deps, &publisher(), json!({ "limit": 2 })).await;
    assert_eq!(ids(&first), vec!["row-4", "row-3"]);
    let cursor = next_cursor(&first).expect("cursor");
    fixture.execute("DELETE FROM artifacts WHERE id = 'row-3'");
    let second = list(&deps, &publisher(), json!({ "limit": 2, "cursor": cursor })).await;
    assert_eq!(ids(&second), vec!["row-2", "row-1"]);
    let cursor = next_cursor(&second).expect("cursor");
    let third = list(&deps, &publisher(), json!({ "limit": 2, "cursor": cursor })).await;
    assert_eq!(ids(&third), vec!["row-0"]);
}

#[tokio::test]
async fn archiving_the_cursor_row_keeps_every_other_row_exactly_once() {
    let fixture = Fixture::new("paging-cursor-archived");
    let deps = deps_for(&fixture);
    seed_numbered(&fixture, 5);
    let first = list(
        &deps,
        &publisher(),
        json!({ "limit": 2, "include_archived": true }),
    )
    .await;
    assert_eq!(ids(&first), vec!["row-4", "row-3"]);
    let cursor = next_cursor(&first).expect("cursor");
    fixture.execute("UPDATE artifacts SET archived_at = '2026-01-02 00:00:00' WHERE id = 'row-3'");
    let rest = read_all_pages(
        &deps,
        &publisher(),
        json!({ "limit": 2, "cursor": cursor, "include_archived": true }),
    )
    .await;
    let mut seen = flatten(&rest);
    seen.sort();
    // The remaining current rows and the cursor row (now in the archived section) each
    // appear once after the first page; nothing else is repeated or omitted.
    assert_eq!(seen, vec!["row-0", "row-1", "row-2", "row-3"]);
    assert_eq!(
        flatten(&rest),
        vec!["row-2", "row-1", "row-0", "row-3"],
        "current rows after the cursor position, then the archived section"
    );
}

#[tokio::test]
async fn moving_the_cursor_row_to_another_org_keeps_the_remaining_scope_exact() {
    let fixture = Fixture::new("paging-cursor-moved");
    let deps = deps_for(&fixture);
    fixture.create_org("beta");
    seed_numbered(&fixture, 5);
    let first = list(&deps, &publisher(), json!({ "limit": 2 })).await;
    assert_eq!(ids(&first), vec!["row-4", "row-3"]);
    let cursor = next_cursor(&first).expect("cursor");
    fixture.execute("UPDATE artifacts SET org = 'beta' WHERE id = 'row-3'");
    let second = list(
        &deps,
        &publisher(),
        json!({ "limit": 10, "cursor": cursor }),
    )
    .await;
    assert_eq!(ids(&second), vec!["row-2", "row-1", "row-0"]);
    assert_eq!(next_cursor(&second), Some(String::new()));
}

#[tokio::test]
async fn publishing_between_pages_does_not_disturb_the_remaining_rows() {
    let fixture = Fixture::new("paging-publish-between");
    let deps = deps_for(&fixture);
    seed_numbered(&fixture, 4);
    let first = list(&deps, &publisher(), json!({ "limit": 2 })).await;
    assert_eq!(ids(&first), vec!["row-3", "row-2"]);
    let cursor = next_cursor(&first).expect("cursor");
    seed(
        &fixture,
        "brand-new",
        TEST_CLIENT,
        TEST_ORG,
        "2026-01-01 00:00:09",
        None,
    );
    let second = list(
        &deps,
        &publisher(),
        json!({ "limit": 10, "cursor": cursor }),
    )
    .await;
    assert_eq!(ids(&second), vec!["row-1", "row-0"]);
}

#[tokio::test]
async fn each_scope_reads_all_its_pages_and_matches_the_whole_list() {
    let fixture = Fixture::new("paging-scopes");
    let deps = deps_for(&fixture);
    fixture.create_org("beta");
    let cases = [
        ("acme-a", "client-1", TEST_ORG, "2026-01-01 00:00:01"),
        ("acme-b", "client-2", TEST_ORG, "2026-01-01 00:00:02"),
        ("acme-c", "client-2", TEST_ORG, "2026-01-01 00:00:03"),
        ("acme-d", "client-1", TEST_ORG, "2026-01-01 00:00:04"),
        ("beta-a", "client-9", "beta", "2026-01-01 00:00:05"),
        ("beta-b", "client-9", "beta", "2026-01-01 00:00:06"),
    ];
    for (id, client, org, created_at) in cases {
        seed(&fixture, id, client, org, created_at, None);
    }
    let reader = org_reader();
    let author = publisher();
    let admin = admin_grant();
    let beta = beta_reader();
    let expectations: Vec<(&PublisherIdentity, Vec<&str>)> = vec![
        (&reader, vec!["acme-d", "acme-c", "acme-b", "acme-a"]),
        (&author, vec!["acme-d", "acme-a"]),
        (
            &admin,
            vec!["beta-b", "beta-a", "acme-d", "acme-c", "acme-b", "acme-a"],
        ),
        (&beta, vec!["beta-b", "beta-a"]),
    ];
    for (auth, expected) in expectations {
        // An explicit limit of 100 fetches the whole set in one page, so the
        // comparison below does not depend on the modern default page size.
        let whole_list = list(&deps, auth, json!({ "limit": 100 })).await;
        let mut whole_list_ids = ids(&whole_list);
        whole_list_ids.sort();
        let pages = read_all_pages(&deps, auth, json!({ "limit": 3 })).await;
        let mut paged_ids = flatten(&pages);
        paged_ids.sort();
        assert_eq!(
            paged_ids, whole_list_ids,
            "paged set matches whole-list set"
        );
        let mut expected = expected;
        expected.sort_unstable();
        assert_eq!(paged_ids, expected, "scope sees exactly its own rows");
        let unique: BTreeSet<&String> = paged_ids.iter().collect();
        assert_eq!(unique.len(), paged_ids.len(), "no row appears on two pages");
    }
}

#[tokio::test]
async fn a_cursor_minted_in_one_org_shows_another_org_only_its_own_rows() {
    let fixture = Fixture::new("paging-cross-org-cursor");
    let deps = deps_for(&fixture);
    fixture.create_org("beta");
    seed(
        &fixture,
        "acme-1",
        TEST_CLIENT,
        TEST_ORG,
        "2026-01-01 00:00:01",
        None,
    );
    seed(
        &fixture,
        "acme-2",
        TEST_CLIENT,
        TEST_ORG,
        "2026-01-01 00:00:05",
        None,
    );
    seed(
        &fixture,
        "beta-1",
        "client-9",
        "beta",
        "2026-01-01 00:00:02",
        None,
    );
    seed(
        &fixture,
        "beta-2",
        "client-9",
        "beta",
        "2026-01-01 00:00:03",
        None,
    );
    let first = list(&deps, &org_reader(), json!({ "limit": 1 })).await;
    assert_eq!(ids(&first), vec!["acme-2"]);
    let cursor = next_cursor(&first).expect("cursor");
    let foreign = list(
        &deps,
        &beta_reader(),
        json!({ "limit": 10, "cursor": cursor }),
    )
    .await;
    assert!(
        ids(&foreign).iter().all(|id| id.starts_with("beta-")),
        "scope is recomputed from the caller's credentials: {:?}",
        ids(&foreign)
    );
}

#[tokio::test]
async fn modern_default_on_few_rows_is_a_single_page() {
    let fixture = Fixture::new("paging-default-few");
    let deps = deps_for(&fixture);
    seed_rows(
        &fixture,
        &[
            ("one", "2026-01-01 00:00:01", None),
            ("two", "2026-01-01 00:00:02", None),
        ],
    );
    let response = list(&deps, &publisher(), json!({})).await;
    assert_eq!(ids(&response), vec!["two", "one"]);
    assert_eq!(structured(&response)["count"], 2);
    assert_eq!(next_cursor(&response), Some(String::new()));
}

#[tokio::test]
async fn modern_no_arguments_returns_first_50_and_cursor_reaches_every_row_exactly_once() {
    let fixture = Fixture::new("paging-default-51");
    let deps = deps_for(&fixture);
    seed_minute_numbered(&fixture, 51);
    let first = list(&deps, &publisher(), json!({})).await;
    let expected_first: Vec<String> = (1..=50).rev().map(|index| format!("row-{index}")).collect();
    assert_eq!(ids(&first), expected_first);
    assert_eq!(structured(&first)["count"], 50);
    let cursor = next_cursor(&first).expect("first page cursor");
    assert!(!cursor.is_empty());
    let pages = read_all_pages(&deps, &publisher(), json!({})).await;
    assert_eq!(pages.len(), 2, "51 rows at the default page size");
    assert_eq!(pages[0], expected_first);
    assert_eq!(pages[1], vec!["row-0"]);
    let mut all = flatten(&pages);
    let unique: BTreeSet<&String> = all.iter().collect();
    assert_eq!(unique.len(), 51, "every row appears exactly once");
    all.sort();
    let mut expected: Vec<String> = (0..51).map(|index| format!("row-{index}")).collect();
    expected.sort();
    assert_eq!(all, expected);
}

#[tokio::test]
async fn modern_no_arguments_on_50_or_fewer_returns_all_rows_with_empty_cursor() {
    for count in [0, 50] {
        let fixture = Fixture::new(&format!("paging-default-{count}"));
        let deps = deps_for(&fixture);
        seed_minute_numbered(&fixture, count);
        let response = list(&deps, &publisher(), json!({})).await;
        let expected: Vec<String> = (0..count)
            .rev()
            .map(|index| format!("row-{index}"))
            .collect();
        assert_eq!(ids(&response), expected, "{count} rows");
        assert_eq!(structured(&response)["count"], count, "{count} rows");
        assert_eq!(
            next_cursor(&response),
            Some(String::new()),
            "{count} rows fit on one page"
        );
    }
}

#[tokio::test]
async fn modern_no_arguments_with_include_archived_returns_first_page_in_paged_order() {
    let fixture = Fixture::new("paging-default-archived");
    let deps = deps_for(&fixture);
    seed_minute_numbered(&fixture, 51);
    seed(
        &fixture,
        "arc-0",
        TEST_CLIENT,
        TEST_ORG,
        "2026-01-01 00:00:01",
        Some("2026-01-02 00:00:00"),
    );
    seed(
        &fixture,
        "arc-1",
        TEST_CLIENT,
        TEST_ORG,
        "2026-01-01 00:00:02",
        Some("2026-01-02 00:00:00"),
    );
    let expected_first: Vec<String> = (1..=50).rev().map(|index| format!("row-{index}")).collect();

    let absent = list(&deps, &publisher(), json!({})).await;
    assert_eq!(ids(&absent), expected_first, "include_archived absent");
    assert_eq!(structured(&absent)["archived_count"], 2);
    assert!(!next_cursor(&absent).expect("cursor").is_empty());

    let false_page = list(&deps, &publisher(), json!({ "include_archived": false })).await;
    assert_eq!(ids(&false_page), expected_first, "include_archived false");
    assert_eq!(structured(&false_page)["archived_count"], 2);
    let rest = list(
        &deps,
        &publisher(),
        json!({ "include_archived": false, "cursor": next_cursor(&false_page).expect("cursor") }),
    )
    .await;
    assert_eq!(ids(&rest), vec!["row-0"]);
    assert_eq!(next_cursor(&rest), Some(String::new()));

    let pages = read_all_pages(&deps, &publisher(), json!({ "include_archived": true })).await;
    assert_eq!(pages.len(), 2);
    assert_eq!(pages[0], expected_first);
    assert_eq!(pages[1], vec!["row-0", "arc-1", "arc-0"]);
}

#[tokio::test]
async fn legacy_no_arguments_returns_full_list_without_next_cursor() {
    let fixture = Fixture::new("paging-legacy-full-list");
    let deps = deps_for(&fixture);
    seed_minute_numbered(&fixture, 51);
    let response = legacy_list(&deps, &publisher(), json!({})).await;
    let expected: Vec<String> = (0..51).rev().map(|index| format!("row-{index}")).collect();
    assert_eq!(ids(&response), expected);
    assert_eq!(structured(&response)["count"], 51);
    assert!(
        structured(&response).get("next_cursor").is_none(),
        "legacy answers keep the whole-list shape"
    );
}

#[tokio::test]
async fn legacy_era_still_refuses_paging_arguments() {
    let fixture = Fixture::new("paging-legacy");
    let deps = deps_for(&fixture);
    let message: OrderedJson = serde_json::from_value(json!({
        "jsonrpc": "2.0",
        "id": "legacy",
        "method": "tools/call",
        "params": { "name": "list_artifacts", "arguments": { "limit": 2 } }
    }))
    .expect("request parses");
    let result = dispatch_for_era(&message, &publisher(), &deps, ProtocolEra::Legacy).await;
    match result {
        Err(McpError::Tool(AppError::Validation(message)))
        | Err(McpError::Protocol(artifact_mcp::error::JsonRpcError::InvalidParams(message))) => {
            assert!(message.contains("limit"), "{message}");
        }
        other => panic!("expected a validation error naming limit, got {other:?}"),
    }
}

#[tokio::test]
async fn modern_schema_advertises_paging_and_next_cursor() {
    let fixture = Fixture::new("paging-schema");
    let deps = deps_for(&fixture);
    let message: OrderedJson = serde_json::from_value(json!({
        "jsonrpc": "2.0",
        "id": "tools",
        "method": "tools/list",
        "params": { "_meta": modern_meta() }
    }))
    .expect("request parses");
    let response = dispatch_for_era(&message, &publisher(), &deps, ProtocolEra::Modern)
        .await
        .expect("tools/list succeeds");
    let tool = response["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .find(|tool| tool["name"] == "list_artifacts")
        .expect("list_artifacts advertised");
    assert_eq!(
        tool["inputSchema"]["properties"]["limit"]["type"],
        "integer"
    );
    assert_eq!(tool["inputSchema"]["properties"]["limit"]["minimum"], 1);
    assert_eq!(tool["inputSchema"]["properties"]["limit"]["maximum"], 100);
    assert_eq!(
        tool["inputSchema"]["properties"]["cursor"]["type"],
        "string"
    );
    assert_eq!(
        tool["description"],
        "List artifacts available to this API key: organization-wide for reader/collaborator keys, own-only for author keys, with URLs and uploader labels. Modern answers are one page at a time: omit limit and cursor for the first 50 rows, then pass back next_cursor to get the rest. count is the number of rows on that page, and current artifacts come before archived ones."
    );
    assert_eq!(
        tool["inputSchema"]["properties"]["limit"]["description"],
        "Page size, from 1 to 100. Omit limit for 50 rows on a page. Pages list current artifacts first, then archived ones, each newest first. A paged answer always includes next_cursor, empty on the last page; pass it back as cursor to get the rest."
    );
    assert_eq!(
        tool["inputSchema"]["properties"]["cursor"]["description"],
        "The next_cursor from the previous page. Omit limit for 50 rows on a page, and an empty cursor is the first page. It is only valid with the same include_archived value."
    );
    assert_eq!(
        tool["outputSchema"]["properties"]["count"]["description"],
        "Number of artifacts on this page."
    );
    assert_eq!(
        tool["outputSchema"]["properties"]["next_cursor"]["type"],
        "string"
    );
    assert_eq!(
        tool["outputSchema"]["properties"]["next_cursor"]["description"],
        "Opaque cursor for the next page; empty when there is no next page."
    );
}

#[tokio::test]
async fn three_hundred_rows_match_across_page_sizes_and_order() {
    let fixture = Fixture::new("paging-three-hundred");
    let deps = deps_for(&fixture);
    fixture.create_org("beta");
    // (id, client, org, created_at second, archived) — ties every tenth row.
    let mut expected: Vec<(bool, String, String)> = Vec::new(); // (archived, ts, id)
    let mut inserts = String::new();
    for index in 0..300 {
        let org = if index % 7 == 0 { "beta" } else { TEST_ORG };
        let client = if index % 3 == 0 {
            "client-2"
        } else {
            TEST_CLIENT
        };
        let id = format!("bulk-{index:04}");
        let second = (index / 10) * 10; // ten rows per timestamp
        let archived = index % 11 == 0;
        let archived_sql = if archived {
            "'2026-02-01 00:00:00'".to_owned()
        } else {
            "NULL".to_owned()
        };
        inserts.push_str(&format!(
            "INSERT INTO artifacts (id, client_id, org, title, description, bytes, created_at, \
             updated_at, uploader_label, is_bundle, entry, revision, category, hidden, \
             body_sha256, archived_at) \
             VALUES ('{id}', '{client}', '{org}', 'Bulk {id}', '', 0, \
                     '2026-01-01 00:00:{second:03}', '2026-01-01 00:00:{second:03}', \
                     'paging', 0, 'index.html', 1, '', 0, 'digest', {archived_sql});\n"
        ));
        expected.push((archived, format!("2026-01-01 00:00:{second:03}"), id));
    }
    fixture.execute(&inserts);
    let admin = admin_grant();
    // No single call returns all 300 rows now (the maximum page is 100), so the
    // reference set is gathered at that page size, with the same order.
    let whole_pages = read_all_pages(
        &deps,
        &admin,
        json!({ "limit": 100, "include_archived": true }),
    )
    .await;
    assert_eq!(whole_pages.len(), 3, "300 rows at 100 per page");
    let whole_list_ids = flatten(&whole_pages);
    assert_eq!(whole_list_ids.len(), 300);
    let first_whole = list(
        &deps,
        &admin,
        json!({ "limit": 100, "include_archived": true }),
    )
    .await;
    assert_eq!(structured(&first_whole)["count"], 100);
    assert_eq!(structured(&first_whole)["archived_count"], 28); // index % 11 == 0, 0..300
    expected.sort_by(|a, b| {
        a.0.cmp(&b.0) // current (false) before archived (true)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| b.2.cmp(&a.2))
    });
    let expected_ids: Vec<String> = expected.into_iter().map(|(_, _, id)| id).collect();

    let pages = read_all_pages(
        &deps,
        &admin,
        json!({ "limit": 37, "include_archived": true }),
    )
    .await;
    assert_eq!(pages.len(), 9, "300 rows at 37 per page");
    assert!(pages.iter().all(|page| page.len() <= 37));
    assert_eq!(
        flatten(&pages),
        expected_ids,
        "paged order is current first, then archived; created_at desc, id desc within each"
    );
    let mut seen = flatten(&pages);
    seen.sort();
    let mut whole_ids = whole_list_ids;
    whole_ids.sort();
    assert_eq!(seen, whole_ids, "page sizes agree on the set");
}
