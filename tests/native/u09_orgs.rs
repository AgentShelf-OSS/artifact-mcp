//! U09 organization persistence: validation order, normalization, uniqueness, cascade, and the
//! `COLLATE NOCASE` membership semantics introduced by migration v21.
//!
//! Messages asserted here are the literal 400 bodies the admin routes return. The frozen
//! vectors pin Unicode and JavaScript-string normalization so existing organization
//! memberships keep resolving consistently.

use std::collections::BTreeMap;

use artifact_mcp::error::AppError;
use artifact_mcp::model::{CreateOrganization, OrgId};
use artifact_mcp::persistence::orgs::{self, OrgStore};

use crate::u09_support::{TestDb, seed_org, validation_message};

fn request(name: &str, label: &str, domain: Option<&str>) -> CreateOrganization {
    CreateOrganization {
        name: OrgId(name.to_owned()),
        label: label.to_owned(),
        domain: domain.map(str::to_owned),
    }
}

// ---------------------------------------------------------------------------
// create_org
// ---------------------------------------------------------------------------

#[test]
fn creates_an_org_case_folded_with_a_capped_label() {
    let db = TestDb::new("u09-create");
    let mut conn = db.conn();

    let long_label = "L".repeat(100);
    let created =
        orgs::create_org(&mut conn, &request("  ACME  ", &long_label, None)).expect("create org");

    assert_eq!(created.name, OrgId("acme".to_owned()));
    assert_eq!(created.label.len(), orgs::ORG_LABEL_MAX_LENGTH);
    // The result is a literal; neither field is read back from the row.
    assert_eq!(created.color, None);
    assert_eq!(created.created_at, None);
    assert_eq!(created.key_count, 0);
    assert!(created.domains.is_empty());
    assert!(orgs::org_exists(&conn, "acme").expect("exists"));
    // The lookups do not case-fold, so the original casing never resolves.
    assert!(!orgs::org_exists(&conn, "ACME").expect("exists"));
}

#[test]
fn rejects_malformed_reserved_and_duplicate_org_names_in_node_order() {
    let db = TestDb::new("u09-create-invalid");
    let mut conn = db.conn();

    for bad in ["", "  ", "-acme", "ac me", &format!("a{}", "b".repeat(41))] {
        assert_eq!(
            validation_message(orgs::create_org(&mut conn, &request(bad, "", None))),
            "Org name must be letters, numbers, dot, dash, or underscore (max 41).",
            "input {bad:?}"
        );
    }
    // Case folding happens before the reserved check, so "ADMIN" is reserved too.
    for reserved in ["admin", "ADMIN", " Admin "] {
        assert_eq!(
            validation_message(orgs::create_org(&mut conn, &request(reserved, "", None))),
            "\"admin\" is a reserved org name."
        );
    }

    orgs::create_org(&mut conn, &request("acme", "", None)).expect("create");
    assert_eq!(
        validation_message(orgs::create_org(&mut conn, &request("ACME", "", None))),
        "Organization \"acme\" already exists."
    );
    // A malformed name is reported before the duplicate check.
    assert_eq!(
        validation_message(orgs::create_org(&mut conn, &request("ac me", "", None))),
        "Org name must be letters, numbers, dot, dash, or underscore (max 41)."
    );
}

#[test]
fn rejects_new_domain_shaped_org_names() {
    let db = TestDb::new("u09-domain-shaped-org");
    let mut conn = db.conn();

    assert_eq!(
        validation_message(orgs::create_org(
            &mut conn,
            &request("tenant.example", "", None)
        )),
        "Org name must not be an email domain. Use a tenant id such as \"acme\" and add the domain separately."
    );
    assert!(!orgs::org_exists(&conn, "tenant.example").expect("exists"));
}

#[test]
fn creates_an_org_with_a_domain_atomically() {
    let db = TestDb::new("u09-create-domain");
    let mut conn = db.conn();

    let created = orgs::create_org(
        &mut conn,
        &request("acme", "Acme", Some("  ACME.Example  ")),
    )
    .expect("create with domain");
    assert_eq!(created.domains, ["acme.example"]);
    assert_eq!(
        orgs::org_for_domain(&conn, "ACME.EXAMPLE").expect("lookup"),
        Some(OrgId("acme".to_owned()))
    );

    // A malformed domain aborts the whole create: no org row is left behind.
    assert_eq!(
        validation_message(orgs::create_org(
            &mut conn,
            &request("globex", "", Some("not a domain"))
        )),
        "\"not a domain\" is not a valid email domain."
    );
    assert!(!orgs::org_exists(&conn, "globex").expect("exists"));

    // A taken domain always reports the cross-org form here.
    assert_eq!(
        validation_message(orgs::create_org(
            &mut conn,
            &request("globex", "", Some("acme.example"))
        )),
        "Domain \"acme.example\" is already mapped to \"acme\"."
    );
    assert!(!orgs::org_exists(&conn, "globex").expect("exists"));

    // An empty or whitespace-only domain is simply absent.
    let blank = orgs::create_org(&mut conn, &request("blank", "", Some("   "))).expect("create");
    assert!(blank.domains.is_empty());
}

// ---------------------------------------------------------------------------
// domains
// ---------------------------------------------------------------------------

#[test]
fn adds_and_removes_domains_with_node_conflict_messages() {
    let db = TestDb::new("u09-domains");
    let mut conn = db.conn();
    seed_org(&mut conn, "acme");
    seed_org(&mut conn, "globex");

    assert_eq!(
        validation_message(orgs::add_domain(&conn, "nope", "example.com")),
        "Unknown organization \"nope\"."
    );
    // The unknown org is reported before the domain is validated.
    assert_eq!(
        validation_message(orgs::add_domain(&conn, "nope", "bad domain")),
        "Unknown organization \"nope\"."
    );
    for bad in ["", "example", "-bad.example", "bad-.example", "a..b"] {
        assert_eq!(
            validation_message(orgs::add_domain(&conn, "acme", bad)),
            format!("\"{}\" is not a valid email domain.", bad.to_lowercase()),
            "input {bad:?}"
        );
    }

    assert_eq!(
        orgs::add_domain(&conn, "acme", " Example.COM ").expect("add"),
        "example.com"
    );
    assert_eq!(
        validation_message(orgs::add_domain(&conn, "acme", "EXAMPLE.com")),
        "\"example.com\" is already on this org."
    );
    assert_eq!(
        validation_message(orgs::add_domain(&conn, "globex", "example.com")),
        "Domain \"example.com\" is already mapped to \"acme\"."
    );

    assert!(orgs::remove_domain(&conn, "acme", " EXAMPLE.com ").expect("remove"));
    assert!(!orgs::remove_domain(&conn, "acme", "example.com").expect("remove"));
    assert_eq!(
        orgs::org_for_domain(&conn, "example.com").expect("lookup"),
        None
    );
}

#[test]
fn refuses_to_remove_a_legacy_same_name_domain_mapping() {
    let db = TestDb::new("u09-legacy-domain-org");
    let conn = db.conn();
    conn.execute(
        "INSERT INTO orgs (name, label) VALUES ('legacy.example', 'Legacy')",
        [],
    )
    .expect("insert legacy org");
    conn.execute(
        "INSERT INTO org_domains (domain, org) VALUES ('legacy.example', 'legacy.example')",
        [],
    )
    .expect("insert legacy domain mapping");

    assert_eq!(
        validation_message(orgs::remove_domain(
            &conn,
            "legacy.example",
            "legacy.example"
        )),
        "Cannot remove domain \"legacy.example\" from organization \"legacy.example\": implicit domain access would remain. Migrate to a non-domain organization first."
    );
    assert_eq!(
        orgs::org_for_domain(&conn, "legacy.example").expect("lookup"),
        Some(OrgId("legacy.example".to_owned()))
    );
}

// ---------------------------------------------------------------------------
// explicit email membership (v21, COLLATE NOCASE)
// ---------------------------------------------------------------------------

#[test]
fn adds_and_removes_explicit_email_members() {
    let db = TestDb::new("u09-emails");
    let mut conn = db.conn();
    seed_org(&mut conn, "acme");
    seed_org(&mut conn, "globex");

    assert_eq!(
        validation_message(orgs::add_email_member(&conn, "nope", "a@b.com")),
        "Unknown organization \"nope\"."
    );
    for bad in [
        "",
        "no-at-sign",
        "@example.com",
        "a@@example.com",
        "a@example",
        ".a@example.com",
        "a.@example.com",
        "a..b@example.com",
    ] {
        assert_eq!(
            validation_message(orgs::add_email_member(&conn, "acme", bad)),
            format!("\"{bad}\" is not a valid email address."),
            "input {bad:?}"
        );
    }

    assert_eq!(
        orgs::add_email_member(&conn, "acme", "  Person@Example.COM  ").expect("add"),
        "person@example.com"
    );
    assert_eq!(
        validation_message(orgs::add_email_member(&conn, "acme", "PERSON@example.com")),
        "\"person@example.com\" is already on this org."
    );
    assert_eq!(
        validation_message(orgs::add_email_member(
            &conn,
            "globex",
            "person@example.com"
        )),
        "Email \"person@example.com\" is already mapped to \"acme\"."
    );
    assert_eq!(
        orgs::org_for_email(&conn, " PERSON@EXAMPLE.com ").expect("lookup"),
        Some(OrgId("acme".to_owned()))
    );

    assert!(orgs::remove_email_member(&conn, "acme", "PERSON@Example.com").expect("remove"));
    assert!(!orgs::remove_email_member(&conn, "acme", "person@example.com").expect("remove"));
}

#[test]
fn membership_matching_survives_a_row_that_normalization_never_touched() {
    // The v21 column is `email TEXT PRIMARY KEY COLLATE NOCASE`, so case insensitivity is a
    // property of the schema as well as of `normEmail`. A row written by an older path (or by
    // hand) with mixed case must still resolve — and must still collide.
    let db = TestDb::new("u09-nocase");
    let mut conn = db.conn();
    seed_org(&mut conn, "acme");
    seed_org(&mut conn, "globex");
    conn.execute(
        "INSERT INTO org_email_members (email, org) VALUES (?, ?)",
        rusqlite::params!["Mixed.Case@Example.COM", "acme"],
    )
    .expect("insert raw row");

    assert_eq!(
        orgs::org_for_email(&conn, "mixed.case@example.com").expect("lookup"),
        Some(OrgId("acme".to_owned()))
    );
    assert_eq!(
        validation_message(orgs::add_email_member(
            &conn,
            "globex",
            "mixed.case@example.com"
        )),
        "Email \"mixed.case@example.com\" is already mapped to \"acme\"."
    );
    assert!(orgs::remove_email_member(&conn, "acme", "mixed.case@example.com").expect("remove"));
}

// ---------------------------------------------------------------------------
// categories
// ---------------------------------------------------------------------------

#[test]
fn registers_categories_idempotently_after_normalizing_them() {
    let db = TestDb::new("u09-categories");
    let mut conn = db.conn();
    seed_org(&mut conn, "acme");

    assert_eq!(
        validation_message(orgs::add_category(&conn, "nope", "Docs")),
        "Unknown organization \"nope\"."
    );
    // The unknown org is reported before the empty name.
    assert_eq!(
        validation_message(orgs::add_category(&conn, "nope", "   ")),
        "Unknown organization \"nope\"."
    );
    for blank in ["", "   ", "\u{feff}"] {
        assert_eq!(
            validation_message(orgs::add_category(&conn, "acme", blank)),
            "Category name is required."
        );
    }

    assert_eq!(
        orgs::add_category(&conn, "acme", "  Design   Docs \n").expect("add"),
        "Design Docs"
    );
    // `INSERT OR IGNORE`: re-adding succeeds and does not duplicate the row.
    assert_eq!(
        orgs::add_category(&conn, "acme", "Design Docs").expect("re-add"),
        "Design Docs"
    );
    orgs::add_category(&conn, "acme", "Alpha").expect("add");
    assert_eq!(
        orgs::categories(&conn, "acme").expect("list"),
        ["Alpha", "Design Docs"]
    );
    assert_eq!(
        orgs::add_category(&conn, "acme", &"x".repeat(80))
            .expect("add")
            .len(),
        orgs::CATEGORY_MAX_LENGTH
    );

    assert!(orgs::remove_category(&conn, "acme", " Design    Docs ").expect("remove"));
    assert!(!orgs::remove_category(&conn, "acme", "Design Docs").expect("remove"));
    // Category matching is case sensitive; only whitespace is normalized.
    assert!(!orgs::remove_category(&conn, "acme", "alpha").expect("remove"));
}

#[test]
fn categories_for_orgs_groups_results_and_keeps_empty_orgs() {
    let db = TestDb::new("u09-categories-grouped");
    let mut conn = db.conn();
    seed_org(&mut conn, "acme");
    seed_org(&mut conn, "globex");
    seed_org(&mut conn, "initech");
    orgs::add_category(&conn, "acme", "Zeta").expect("add category");
    orgs::add_category(&conn, "acme", "Alpha").expect("add category");
    orgs::add_category(&conn, "initech", "Reports").expect("add category");

    let grouped = orgs::categories_for_orgs(
        &conn,
        &[
            OrgId::from("acme"),
            OrgId::from("globex"),
            OrgId::from("initech"),
        ],
    )
    .expect("group categories");

    assert_eq!(grouped[&OrgId::from("acme")], ["Alpha", "Zeta"]);
    assert!(grouped[&OrgId::from("globex")].is_empty());
    assert_eq!(grouped[&OrgId::from("initech")], ["Reports"]);
    assert!(
        orgs::categories_for_orgs(&conn, &[])
            .expect("empty organization set")
            .is_empty()
    );
}

// ---------------------------------------------------------------------------
// color
// ---------------------------------------------------------------------------

#[test]
fn stores_clears_and_validates_org_colors() {
    let db = TestDb::new("u09-color");
    let mut conn = db.conn();
    seed_org(&mut conn, "acme");
    seed_org(&mut conn, "globex");

    assert_eq!(
        validation_message(orgs::set_color(&conn, "nope", Some("#abc"))),
        "Unknown organization \"nope\"."
    );
    for bad in ["356B9F", "#abcd", "#gggggg", "#", "red"] {
        assert_eq!(
            validation_message(orgs::set_color(&conn, "acme", Some(bad))),
            "Color must be a hex value like #356B9F.",
            "input {bad:?}"
        );
    }

    assert_eq!(
        orgs::set_color(&conn, "acme", Some(" #356B9F ")).expect("set"),
        Some("#356B9F".to_owned())
    );
    assert_eq!(
        orgs::set_color(&conn, "acme", Some("#abc")).expect("set"),
        Some("#abc".to_owned())
    );
    // An empty (or missing) color clears the override rather than failing validation.
    assert_eq!(
        orgs::set_color(&conn, "acme", Some("  ")).expect("clear"),
        None
    );
    assert_eq!(orgs::set_color(&conn, "acme", None).expect("clear"), None);

    orgs::set_color(&conn, "globex", Some("#000000")).expect("set");
    let map = orgs::color_map(&conn).expect("color map");
    assert_eq!(
        map,
        BTreeMap::from([
            (OrgId("acme".to_owned()), None),
            (OrgId("globex".to_owned()), Some("#000000".to_owned())),
        ])
    );
}

// ---------------------------------------------------------------------------
// listing
// ---------------------------------------------------------------------------

#[test]
fn lists_orgs_with_their_members_and_active_key_counts() {
    let db = TestDb::new("u09-list");
    let mut conn = db.conn();
    seed_org(&mut conn, "zeta");
    seed_org(&mut conn, "acme");
    orgs::add_domain(&conn, "acme", "acme.example").expect("domain");
    orgs::add_email_member(&conn, "acme", "person@example.com").expect("email");
    orgs::add_category(&conn, "acme", "Docs").expect("category");
    orgs::set_color(&conn, "acme", Some("#abc")).expect("color");
    conn.execute(
        "INSERT INTO api_keys (client_id, org, label, key_hash) VALUES ('live', 'acme', 'l', 'h1'),
         ('dead', 'acme', 'd', 'h2')",
        [],
    )
    .expect("insert keys");
    conn.execute(
        "UPDATE api_keys SET revoked_at = datetime('now') WHERE client_id = 'dead'",
        [],
    )
    .expect("revoke");

    let listed = orgs::list_orgs(&conn).expect("list orgs");
    assert_eq!(
        listed
            .iter()
            .map(|org| org.name.0.as_str())
            .collect::<Vec<_>>(),
        ["acme", "zeta"]
    );
    let acme = &listed[0];
    assert_eq!(acme.domains, ["acme.example"]);
    assert_eq!(acme.emails, ["person@example.com"]);
    assert_eq!(acme.categories, ["Docs"]);
    assert_eq!(acme.color, Some("#abc".to_owned()));
    assert!(acme.created_at.is_some(), "listed rows carry created_at");
    // Only unrevoked keys count.
    assert_eq!(acme.key_count, 1);
    assert_eq!(listed[1].key_count, 0);

    assert_eq!(
        orgs::org_names(&conn).expect("names"),
        [OrgId("acme".to_owned()), OrgId("zeta".to_owned())]
    );
}

// ---------------------------------------------------------------------------
// delete and cascade
// ---------------------------------------------------------------------------

#[test]
fn org_deletion_refuses_artifacts_then_revokes_keys_and_cascades_registry_rows() {
    let db = TestDb::new("u09-cascade");
    let mut conn = db.conn();
    seed_org(&mut conn, "acme");
    orgs::add_domain(&conn, "acme", "acme.example").expect("domain");
    orgs::add_email_member(&conn, "acme", "person@example.com").expect("email");
    orgs::add_category(&conn, "acme", "Docs").expect("category");
    conn.execute(
        "INSERT INTO org_webhooks (id, org, url) VALUES ('wh1', 'acme', 'https://example.invalid/x')",
        [],
    )
    .expect("insert webhook");
    conn.execute(
        "INSERT INTO api_keys (client_id, org, key_hash) VALUES ('k1', 'acme', 'hash')",
        [],
    )
    .expect("insert key");
    conn.execute(
        "INSERT INTO artifacts (id, client_id, org, title) VALUES ('abcdef', 'k1', 'acme', 't')",
        [],
    )
    .expect("insert artifact");

    assert_eq!(
        orgs::delete_org(&mut conn, " acme ").expect_err("artifact must block deletion"),
        AppError::Validation(
            "Cannot delete organization \"acme\" while it owns 1 artifact. Move its artifacts to another organization first."
                .to_owned()
        )
    );

    for (table, expected) in [
        ("orgs", 1_i64),
        ("org_domains", 1),
        ("org_email_members", 1),
        ("org_categories", 1),
        ("org_webhooks", 1),
        ("api_keys", 1),
        ("artifacts", 1),
    ] {
        let count: i64 = conn
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .expect("count rows");
        assert_eq!(count, expected, "table {table}");
    }
    let revoked: Option<String> = conn
        .query_row(
            "SELECT revoked_at FROM api_keys WHERE client_id = 'k1'",
            [],
            |row| row.get(0),
        )
        .expect("key revocation state");
    assert_eq!(revoked, None);

    conn.execute("DELETE FROM artifacts WHERE id = 'abcdef'", [])
        .expect("move/delete artifact before offboarding");
    assert!(orgs::delete_org(&mut conn, " acme ").expect("delete"));
    assert!(!orgs::delete_org(&mut conn, "acme").expect("second delete"));

    for table in [
        "orgs",
        "org_domains",
        "org_email_members",
        "org_categories",
        "org_webhooks",
    ] {
        let count: i64 = conn
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .expect("count rows");
        assert_eq!(count, 0, "table {table}");
    }
    let revoked: Option<String> = conn
        .query_row(
            "SELECT revoked_at FROM api_keys WHERE client_id = 'k1'",
            [],
            |row| row.get(0),
        )
        .expect("key revocation state");
    assert!(
        revoked.is_some(),
        "the key row remains as revoked audit history"
    );
    let violations: i64 = conn
        .query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |row| {
            row.get(0)
        })
        .expect("foreign key check");
    assert_eq!(violations, 0);
}

#[test]
fn org_deletion_rolls_key_revocation_back_if_the_registry_delete_fails() {
    let db = TestDb::new("u09-delete-rollback");
    let mut conn = db.conn();
    seed_org(&mut conn, "rollback-org");
    conn.execute(
        "INSERT INTO api_keys (client_id, org, key_hash) VALUES ('rollback-key', 'rollback-org', 'hash')",
        [],
    )
    .expect("insert key");
    conn.execute_batch(
        "CREATE TRIGGER block_rollback_org_delete
         BEFORE DELETE ON orgs WHEN OLD.name = 'rollback-org'
         BEGIN SELECT RAISE(ABORT, 'blocked delete'); END;",
    )
    .expect("install blocking trigger");

    assert_eq!(
        orgs::delete_org(&mut conn, "rollback-org").expect_err("trigger must abort deletion"),
        AppError::Internal
    );
    assert!(orgs::org_exists(&conn, "rollback-org").expect("org still exists"));
    let revoked: Option<String> = conn
        .query_row(
            "SELECT revoked_at FROM api_keys WHERE client_id = 'rollback-key'",
            [],
            |row| row.get(0),
        )
        .expect("key revocation state");
    assert_eq!(revoked, None, "revocation must roll back with the delete");
}

// ---------------------------------------------------------------------------
// pooled adapter
// ---------------------------------------------------------------------------

#[tokio::test]
async fn the_pooled_store_exposes_the_same_behaviour_as_the_sync_layer() {
    let db = TestDb::new("u09-store");
    let store = OrgStore::new(db.pool().clone());
    let acme = OrgId("acme".to_owned());

    let created = store
        .create_org(request("Acme", "Acme Inc", Some("acme.example")))
        .await
        .expect("create");
    assert_eq!(created.name, acme);
    assert!(store.org_exists(&acme).await.expect("exists"));
    assert_eq!(
        store.org_for_domain("ACME.example").await.expect("domain"),
        Some(acme.clone())
    );

    let email = artifact_mcp::model::EmailAddress("Person@Example.com".to_owned());
    assert_eq!(
        store
            .add_email_member(&acme, &email)
            .await
            .expect("member")
            .0,
        "person@example.com"
    );
    assert_eq!(
        store.org_for_email(&email).await.expect("lookup"),
        Some(acme.clone())
    );
    assert_eq!(
        store.add_category(&acme, " Docs ").await.expect("category"),
        "Docs"
    );
    assert_eq!(store.categories(&acme).await.expect("list"), ["Docs"]);
    assert_eq!(
        store.set_color(&acme, Some("#abc")).await.expect("color"),
        Some("#abc".to_owned())
    );
    assert_eq!(
        store.color_map().await.expect("map").get(&acme),
        Some(&Some("#abc".to_owned()))
    );
    assert_eq!(
        store.org_names().await.expect("names"),
        std::slice::from_ref(&acme)
    );
    assert_eq!(store.list_orgs().await.expect("orgs").len(), 1);

    assert!(store.remove_category(&acme, "Docs").await.expect("remove"));
    assert!(
        store
            .remove_email_member(&acme, &email)
            .await
            .expect("remove")
    );
    assert!(
        store
            .remove_domain(&acme, "acme.example")
            .await
            .expect("remove")
    );
    assert!(store.delete_org(&acme).await.expect("delete"));
    assert!(!store.org_exists(&acme).await.expect("exists"));

    // Errors travel through the pool unchanged.
    assert_eq!(
        validation_message(store.add_domain(&acme, "x.example").await),
        "Unknown organization \"acme\"."
    );
}

// ---------------------------------------------------------------------------
// frozen vectors
// ---------------------------------------------------------------------------

/// Domain and email normalization decides which org a viewer resolves to, so the Unicode case
/// folding and the `\s` rejection are pinned with literal values rather than re-derived.
#[test]
fn unicode_domain_and_email_normalization_match_the_frozen_node_vector() {
    let db = TestDb::new("u09-frozen-unicode");
    let mut conn = db.conn();
    seed_org(&mut conn, "acme");

    for (input, message) in [
        (
            ".example.com",
            "\".example.com\" is not a valid email domain.",
        ),
        (
            "example.com.",
            "\"example.com.\" is not a valid email domain.",
        ),
        // `toLowerCase` turns U+0130 into "i" + U+0307, which the domain pattern refuses.
        (
            "\u{130}.C\u{d6}M",
            "\"i\u{307}.c\u{f6}m\" is not a valid email domain.",
        ),
    ] {
        assert_eq!(
            validation_message(orgs::add_domain(&conn, "acme", input)),
            message,
            "input {input:?}"
        );
    }
    // The Kelvin sign folds to ASCII "k", so this is stored as an ordinary domain.
    assert_eq!(
        orgs::add_domain(&conn, "acme", "EXAMPLE.\u{212a}OM").expect("add"),
        "example.kom"
    );
    for lookup in ["example.kom", " EXAMPLE.\u{212a}OM "] {
        assert_eq!(
            orgs::org_for_domain(&conn, lookup).expect("lookup"),
            Some(OrgId("acme".to_owned())),
            "lookup {lookup:?}"
        );
    }

    for (input, message) in [
        (
            "a b@example.com",
            "\"a b@example.com\" is not a valid email address.",
        ),
        (
            "a\u{a0}b@example.com",
            "\"a\u{a0}b@example.com\" is not a valid email address.",
        ),
    ] {
        assert_eq!(
            validation_message(orgs::add_email_member(&conn, "acme", input)),
            message,
            "input {input:?}"
        );
    }
    assert_eq!(
        orgs::add_email_member(&conn, "acme", "Person@EXAMPLE.\u{212a}OM").expect("add"),
        "person@example.kom"
    );
    for lookup in ["person@example.kom", "PERSON@EXAMPLE.\u{212a}OM"] {
        assert_eq!(
            orgs::org_for_email(&conn, lookup).expect("lookup"),
            Some(OrgId("acme".to_owned())),
            "lookup {lookup:?}"
        );
    }

    // U+0085 is not JavaScript whitespace, so it survives category normalization.
    assert_eq!(
        orgs::add_category(&conn, "acme", "\u{85}kept").expect("add"),
        "\u{85}kept"
    );
}

/// `trim`, `toLowerCase`, `.length`, and the category collapse differ between JavaScript and
/// Rust's standard library; these are the values org and category normalization must produce.
#[test]
fn javascript_string_primitives_match_the_frozen_node_vector() {
    // (input, trim(), toLowerCase(), length, trim().replace(/\s+/g, " ").slice(0, 60))
    let cases: [(&str, &str, &str, usize, &str); 11] = [
        (" padded ", "padded", " padded ", 8, "padded"),
        (
            "\u{feff}zwnbsp\u{feff}",
            "zwnbsp",
            "\u{feff}zwnbsp\u{feff}",
            8,
            "zwnbsp",
        ),
        (
            "\u{85}nel\u{85}",
            "\u{85}nel\u{85}",
            "\u{85}nel\u{85}",
            5,
            "\u{85}nel\u{85}",
        ),
        (
            "\u{3000}ideographic\u{3000}",
            "ideographic",
            "\u{3000}ideographic\u{3000}",
            13,
            "ideographic",
        ),
        ("\u{a0}nbsp\u{a0}", "nbsp", "\u{a0}nbsp\u{a0}", 6, "nbsp"),
        ("\n\ttabs\r\n", "tabs", "\n\ttabs\r\n", 8, "tabs"),
        ("MiXeD CaSe", "MiXeD CaSe", "mixed case", 10, "MiXeD CaSe"),
        (
            "\u{130}STANBUL",
            "\u{130}STANBUL",
            "i\u{307}stanbul",
            8,
            "\u{130}STANBUL",
        ),
        (
            "\u{212a}elvin",
            "\u{212a}elvin",
            "kelvin",
            6,
            "\u{212a}elvin",
        ),
        ("STRASSE", "STRASSE", "strasse", 7, "STRASSE"),
        (
            "no  collapse",
            "no  collapse",
            "no  collapse",
            12,
            "no collapse",
        ),
    ];
    for (input, trimmed, lowered, length, collapsed) in cases {
        assert_eq!(orgs::js_trim(input), trimmed, "trim({input:?})");
        assert_eq!(input.to_lowercase(), lowered, "toLowerCase({input:?})");
        assert_eq!(orgs::utf16_len(input), length, "length({input:?})");
        assert_eq!(
            orgs::norm_category(input),
            collapsed,
            "normCategory({input:?})"
        );
    }
}
