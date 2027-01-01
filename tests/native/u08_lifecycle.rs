//! U08 lifecycle semantics: publish, update, restore, delete, re-tenant, and digest backfill.
//!
//! These are the *happy* and *rejected* paths. Crash safety lives in `u08_failpoints.rs` and
//! `u08_reconciliation.rs`.
//!
//! Persisted digests and normalized metadata are pinned by frozen vectors so existing
//! artifact records remain compatible.

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use artifact_mcp::artifacts::digest::bundle_manifest_digest;
use artifact_mcp::artifacts::lifecycle::{
    FaultInjector, FaultPoint, InjectedFault, testing::RawLifecycleTestExt,
};
use artifact_mcp::config::StorageLimits;
use artifact_mcp::error::AppError;
use artifact_mcp::model::{
    ArtifactContent, ArtifactId, ArtifactUpdate, OrgId, PublishArtifact, PublisherIdentity,
};
use artifact_mcp::ports::ArtifactService as _;

use crate::u08_support::{
    Fixture, TEST_CLIENT, TEST_ORG, bundle_content, bundle_update, html_update, mutation_audit,
    publisher, sha256_hex,
};

// ---------------------------------------------------------------------------
// publish
// ---------------------------------------------------------------------------

#[tokio::test]
async fn publish_installs_the_body_and_commits_matching_metadata() {
    let fixture = Fixture::new("publish-single");
    let meta = fixture.publish_single("<h1>one</h1>").await;

    assert_eq!(meta.revision, 1);
    assert_eq!(meta.bytes, "<h1>one</h1>".len() as u64);
    assert_eq!(meta.body_sha256, sha256_hex("<h1>one</h1>"));
    assert_eq!(meta.org.0, TEST_ORG);
    assert_eq!(meta.client_id.0, TEST_CLIENT);
    assert!(!meta.is_bundle);
    assert_eq!(meta.entry, "");
    assert_eq!(meta.category, "docs");

    assert_eq!(
        fixture.body_on_disk(&meta).as_deref(),
        Some("<h1>one</h1>"),
        "the body must be installed at the final path"
    );
    assert!(
        fixture.transient_entries().is_empty(),
        "a successful publish leaves no staging path: {:?}",
        fixture.entries()
    );
}

#[tokio::test]
async fn publish_bundle_selects_the_first_html_in_publisher_order() {
    // Contract delta 4: `{z.html, a.html}` with no index.html selects z.html, because
    // auto-selection walks the publisher's insertion order.
    let fixture = Fixture::new("publish-bundle-order");
    let published = fixture
        .publish_bundle(&[("z.html", "<b>z</b>"), ("a.html", "<b>a</b>")], None)
        .await;

    assert_eq!(published.meta.entry, "z.html");
    assert_eq!(published.file_count, Some(2));
    assert!(published.meta.is_bundle);
    assert_eq!(
        published.meta.bytes,
        ("<b>z</b>".len() + "<b>a</b>".len()) as u64
    );
    assert_eq!(
        published.meta.body_sha256,
        bundle_manifest_digest(&[
            ("z.html".to_owned(), "<b>z</b>".to_owned()),
            ("a.html".to_owned(), "<b>a</b>".to_owned()),
        ])
    );
    assert_eq!(
        fixture
            .bundle_file_on_disk(&published.meta, "a.html")
            .as_deref(),
        Some("<b>a</b>")
    );
}

#[tokio::test]
async fn publish_bundle_prefers_index_html_then_an_explicit_entry() {
    let fixture = Fixture::new("publish-bundle-entry");
    let implicit = fixture
        .publish_bundle(&[("z.html", "z"), ("index.html", "i")], None)
        .await;
    assert_eq!(implicit.meta.entry, "index.html");

    let explicit = fixture
        .publish_bundle(&[("z.html", "z"), ("index.html", "i")], Some("z.html"))
        .await;
    assert_eq!(explicit.meta.entry, "z.html");
}

#[tokio::test]
async fn bundle_files_are_never_round_tripped_through_a_sorted_container() {
    // Contract delta 4 in one assertion: a sorted container would answer "a.html".
    let fixture = Fixture::new("order-preservation");
    let published = fixture
        .publish_bundle(&[("z.html", "Z"), ("a.html", "A")], None)
        .await;
    assert_eq!(published.meta.entry, "z.html");

    // The same holds through an update, where `preferEntry` only applies when it still exists.
    let updated = fixture
        .store
        .update_for(
            &published.meta,
            ArtifactUpdate {
                expected_revision: 1,
                content: Some(bundle_content(&[("y.html", "Y"), ("b.html", "B")], None)),
                ..ArtifactUpdate::default()
            },
            mutation_audit(),
        )
        .await
        .expect("update succeeds");
    assert_eq!(updated.meta.entry, "y.html");
}

#[tokio::test]
async fn publish_reports_nodes_validation_messages() {
    let fixture = Fixture::new("publish-validation");

    let blank = fixture
        .try_publish(ArtifactContent::SingleHtml("   ".to_owned()))
        .await
        .expect_err("blank html is rejected");
    assert_eq!(blank, AppError::Validation("html is required".to_owned()));

    let empty_bundle = fixture
        .try_publish(bundle_content(&[], None))
        .await
        .expect_err("an empty bundle is rejected");
    assert_eq!(
        empty_bundle,
        AppError::Validation("files is empty".to_owned())
    );

    let no_entry = fixture
        .try_publish(bundle_content(&[("style.css", "body{}")], None))
        .await
        .expect_err("a bundle with no HTML is rejected");
    assert_eq!(
        no_entry,
        AppError::Validation(
            "no HTML entry found — include index.html or pass an 'entry'".to_owned()
        )
    );

    let bad_entry = fixture
        .try_publish(bundle_content(&[("a.html", "a")], Some("missing.html")))
        .await
        .expect_err("an unknown entry is rejected");
    assert_eq!(
        bad_entry,
        AppError::Validation("entry \"missing.html\" is not one of the files".to_owned())
    );

    assert!(
        fixture.entries().is_empty(),
        "a rejected publish writes nothing: {:?}",
        fixture.entries()
    );
    assert_eq!(fixture.count("SELECT COUNT(*) FROM artifacts"), 0);
}

// ---------------------------------------------------------------------------
// update
// ---------------------------------------------------------------------------

#[tokio::test]
async fn an_exact_no_op_update_creates_no_revision() {
    let fixture = Fixture::new("update-noop");
    let meta = fixture.publish_single("<p>same</p>").await;

    let result = fixture
        .store
        .update_for(
            &meta,
            ArtifactUpdate {
                expected_revision: 1,
                title: Some(meta.title.clone()),
                description: Some(meta.description.clone()),
                category: Some(meta.category.clone()),
                content: Some(ArtifactContent::SingleHtml("<p>same</p>".to_owned())),
                acting_client_id: None,
                starter_slug: None,
            },
            mutation_audit(),
        )
        .await
        .expect("a no-op update succeeds");

    assert!(!result.changed);
    assert_eq!(result.meta.revision, 1);
    assert_eq!(
        fixture.count("SELECT COUNT(*) FROM artifact_revisions"),
        1,
        "only the live attribution marker"
    );
    assert!(
        fixture.history_entries(&meta).is_empty(),
        "no history snapshot"
    );
    assert!(
        fixture.transient_entries().is_empty(),
        "no staged body left behind"
    );
    assert_eq!(
        fixture.reload(&meta).map(|row| row.updated_at),
        Some(meta.updated_at.clone()),
        "updated_at is untouched"
    );
}

#[tokio::test]
async fn update_bumps_the_revision_and_snapshots_the_outgoing_body() {
    let fixture = Fixture::new("update-body");
    let meta = fixture.publish_single("OLD").await;

    let result = fixture
        .store
        .update_for(&meta, html_update(1, "NEW"), mutation_audit())
        .await
        .expect("update succeeds");

    assert!(result.changed);
    assert_eq!(result.meta.revision, 2);
    assert_eq!(result.meta.body_sha256, sha256_hex("NEW"));
    assert_eq!(fixture.body_on_disk(&meta).as_deref(), Some("NEW"));
    // The OUTGOING revision (1) is what gets recorded and snapshotted.
    assert_eq!(
        fixture.scalar::<i64>("SELECT revision FROM artifact_revisions WHERE revision = 1"),
        1
    );
    assert_eq!(
        fixture.scalar::<String>("SELECT body_sha256 FROM artifact_revisions WHERE revision = 1"),
        sha256_hex("OLD")
    );
    assert_eq!(fixture.history_body(&meta, 1).as_deref(), Some("OLD"));
    assert!(fixture.transient_entries().is_empty());
}

#[tokio::test]
async fn update_rejects_a_stale_expected_revision() {
    let fixture = Fixture::new("update-conflict");
    let meta = fixture.publish_single("OLD").await;
    fixture
        .store
        .update_for(&meta, html_update(1, "NEW"), mutation_audit())
        .await
        .expect("first update succeeds");

    // `meta` still carries revision 1, which is now stale.
    let conflict = fixture
        .store
        .update_for(&meta, html_update(1, "NEWER"), mutation_audit())
        .await
        .expect_err("a stale revision conflicts");
    assert_eq!(conflict, AppError::Conflict("conflict".to_owned()));
    assert_eq!(fixture.body_on_disk(&meta).as_deref(), Some("NEW"));
    assert!(
        fixture.transient_entries().is_empty(),
        "a conflicting update removes its staged body: {:?}",
        fixture.entries()
    );
    // Expected revisions must be at least 1; zero is rejected.
    let invalid = fixture
        .store
        .update_for(&meta, html_update(0, "NEWER"), mutation_audit())
        .await
        .expect_err("revision 0 conflicts");
    assert_eq!(invalid, AppError::Conflict("conflict".to_owned()));
}

#[tokio::test]
async fn a_metadata_only_update_copies_the_body_and_keeps_it_live() {
    let fixture = Fixture::new("update-metadata");
    let meta = fixture.publish_single("BODY").await;

    let result = fixture
        .store
        .update_for(
            &meta,
            ArtifactUpdate {
                expected_revision: 1,
                title: Some("Renamed".to_owned()),
                ..ArtifactUpdate::default()
            },
            mutation_audit(),
        )
        .await
        .expect("metadata update succeeds");

    assert!(result.changed);
    assert_eq!(result.meta.revision, 2);
    assert_eq!(result.meta.title, "Renamed");
    assert_eq!(result.meta.body_sha256, meta.body_sha256);
    assert_eq!(
        fixture.body_on_disk(&meta).as_deref(),
        Some("BODY"),
        "the live body stays in place"
    );
    assert_eq!(
        fixture.history_body(&meta, 1).as_deref(),
        Some("BODY"),
        "and is copied, not moved, into history"
    );
}

#[tokio::test]
async fn an_entry_only_bundle_update_revisions_without_replacing_files() {
    let fixture = Fixture::new("update-entry-only");
    let published = fixture
        .publish_bundle(&[("index.html", "I"), ("other.html", "O")], None)
        .await;
    assert_eq!(published.meta.entry, "index.html");

    let result = fixture
        .store
        .update_for(
            &published.meta,
            ArtifactUpdate {
                expected_revision: 1,
                content: Some(bundle_content(&[], Some("other.html"))),
                ..ArtifactUpdate::default()
            },
            mutation_audit(),
        )
        .await
        .expect("entry-only update succeeds");

    assert!(result.changed);
    assert_eq!(result.meta.revision, 2);
    assert_eq!(result.meta.entry, "other.html");
    assert_eq!(result.meta.body_sha256, published.meta.body_sha256);
    assert_eq!(
        fixture
            .bundle_file_on_disk(&published.meta, "index.html")
            .as_deref(),
        Some("I"),
        "the live directory is untouched"
    );

    let missing = fixture
        .store
        .update_for(
            &result.meta,
            ArtifactUpdate {
                expected_revision: 2,
                content: Some(bundle_content(&[], Some("nope.html"))),
                ..ArtifactUpdate::default()
            },
            mutation_audit(),
        )
        .await
        .expect_err("an entry that is not a file is rejected");
    assert_eq!(
        missing,
        AppError::Validation("entry \"nope.html\" is not one of the files".to_owned())
    );
}

#[tokio::test]
async fn update_refuses_to_change_the_artifact_shape() {
    let fixture = Fixture::new("update-shape");
    let single = fixture.publish_single("S").await;
    let bundle = fixture
        .publish_bundle(&[("index.html", "I")], None)
        .await
        .meta;

    assert_eq!(
        fixture
            .store
            .update_for(
                &single,
                bundle_update(1, &[("index.html", "I")], None),
                mutation_audit()
            )
            .await
            .expect_err("a bundle payload on a single-file artifact is rejected"),
        AppError::Validation("artifact is single-file; pass html, not files".to_owned())
    );
    assert_eq!(
        fixture
            .store
            .update_for(&bundle, html_update(1, "S"), mutation_audit())
            .await
            .expect_err("an html payload on a bundle is rejected"),
        AppError::Validation("artifact is a bundle; pass files, not html".to_owned())
    );
    assert_eq!(
        fixture
            .store
            .update_for(
                &single,
                ArtifactUpdate {
                    expected_revision: 1,
                    content: Some(bundle_content(&[], Some("index.html"))),
                    ..ArtifactUpdate::default()
                },
                mutation_audit()
            )
            .await
            .expect_err("an entry on a single-file artifact is rejected"),
        AppError::Validation("artifact is single-file; entry only applies to bundles".to_owned())
    );
}

// ---------------------------------------------------------------------------
// history retention and restore
// ---------------------------------------------------------------------------

#[tokio::test]
async fn history_retention_keeps_only_the_newest_snapshots() {
    let limits = StorageLimits {
        max_history: 2,
        ..StorageLimits::default()
    };
    let fixture = Fixture::with_limits("history-prune", limits);
    let meta = fixture.publish_single("v1").await;

    let mut current = meta.clone();
    for version in 2..=5 {
        current = fixture
            .store
            .update_for(
                &current,
                html_update(current.revision, &format!("v{version}")),
                mutation_audit(),
            )
            .await
            .expect("update succeeds")
            .meta;
    }
    assert_eq!(current.revision, 5);

    let retained: Vec<i64> = {
        let conn = artifact_mcp::persistence::db::checkout(&fixture.pool).expect("checkout");
        let mut statement = conn
            .prepare("SELECT revision FROM artifact_revisions ORDER BY revision DESC")
            .expect("prepare");
        let rows = statement
            .query_map([], |row| row.get::<_, i64>(0))
            .expect("query");
        rows.collect::<rusqlite::Result<Vec<_>>>().expect("collect")
    };
    assert_eq!(
        retained,
        vec![5, 4, 3],
        "the live attribution marker plus MAX_HISTORY snapshots survive"
    );
    assert_eq!(fixture.history_entries(&meta), vec!["3.html", "4.html"]);
}

fn retained_revisions(fixture: &Fixture, meta: &artifact_mcp::model::ArtifactMeta) -> Vec<i64> {
    let conn = artifact_mcp::persistence::db::checkout(&fixture.pool).expect("checkout");
    let mut statement = conn
        .prepare(
            "SELECT revision FROM artifact_revisions WHERE artifact_id = ?1 ORDER BY revision DESC",
        )
        .expect("prepare");
    let rows = statement
        .query_map([meta.id.0.as_str()], |row| row.get::<_, i64>(0))
        .expect("query");
    rows.collect::<rusqlite::Result<Vec<_>>>().expect("collect")
}

async fn update_with_contents(
    fixture: &Fixture,
    mut current: artifact_mcp::model::ArtifactMeta,
    contents: &[&str],
) -> artifact_mcp::model::ArtifactMeta {
    for content in contents {
        current = fixture
            .store
            .update_for(
                &current,
                html_update(current.revision, content),
                mutation_audit(),
            )
            .await
            .expect("update succeeds")
            .meta;
    }
    current
}

fn byte_limit_fixture(label: &str, max_history_bytes: u64) -> Fixture {
    Fixture::with_limits(
        label,
        StorageLimits {
            max_history_bytes,
            ..StorageLimits::default()
        },
    )
}

#[tokio::test]
async fn history_byte_limit_keeps_the_newest_revisions_that_fit() {
    let fixture = byte_limit_fixture("history-byte-limit-fit", 10);
    let meta = fixture.publish_single("aaaa").await; // 4 bytes, revision 1
    let current = update_with_contents(&fixture, meta.clone(), &["bb", "ccc", "dddd", "ee"]).await;
    // Old revisions, newest first: 4 (rev 4), 3 (rev 3), 2 (rev 2) sum to 9 and fit;
    // adding rev 1 (4) would exceed 10, so rev 1 alone is pruned.
    assert_eq!(current.revision, 5);
    assert_eq!(retained_revisions(&fixture, &meta), vec![5, 4, 3, 2]);
    assert_eq!(
        fixture.history_entries(&meta),
        vec!["2.html", "3.html", "4.html"]
    );
    assert_eq!(fixture.history_body(&meta, 1), None);
    assert_eq!(fixture.history_body(&meta, 4).as_deref(), Some("dddd"));
    assert_eq!(fixture.body_on_disk(&meta).as_deref(), Some("ee"));
}

#[tokio::test]
async fn history_byte_limit_keeps_revisions_summing_to_exactly_the_limit() {
    let fixture = byte_limit_fixture("history-byte-limit-exact", 8);
    let meta = fixture.publish_single("aaaa").await; // 4 bytes
    let at_five = update_with_contents(&fixture, meta.clone(), &["b", "ccc", "dd", "ee"]).await;
    // After revision 5, the kept old revisions sum to 6, just below 8, and rev 1 is pruned.
    assert_eq!(retained_revisions(&fixture, &meta), vec![5, 4, 3, 2]);
    let current = fixture
        .store
        .update_for(
            &at_five,
            html_update(at_five.revision, "f"),
            mutation_audit(),
        )
        .await
        .expect("update succeeds")
        .meta;
    // Old revisions, newest first: 2 + 2 + 3 + 1 = 8 exactly, so all four stay.
    assert_eq!(current.revision, 6);
    assert_eq!(retained_revisions(&fixture, &meta), vec![6, 5, 4, 3, 2]);
    assert_eq!(
        fixture.history_entries(&meta),
        vec!["2.html", "3.html", "4.html", "5.html"]
    );
}

#[tokio::test]
async fn history_byte_limit_prunes_when_the_next_revision_is_one_byte_over() {
    let fixture = byte_limit_fixture("history-byte-limit-over", 8);
    let meta = fixture.publish_single("s").await; // 1 byte
    let current =
        update_with_contents(&fixture, meta.clone(), &["bb", "ccc", "dd", "ee", "f"]).await;
    // Old revisions, newest first: 2 + 2 + 3 = 7, then rev 2 (2 bytes) makes 9, one over
    // the limit, so rev 2 and the older rev 1 are pruned.
    assert_eq!(current.revision, 6);
    assert_eq!(retained_revisions(&fixture, &meta), vec![6, 5, 4, 3]);
    assert_eq!(
        fixture.history_entries(&meta),
        vec!["3.html", "4.html", "5.html"]
    );
}

#[tokio::test]
async fn history_byte_limit_removes_a_small_revision_older_than_a_removed_large_one() {
    let fixture = byte_limit_fixture("history-byte-limit-gap", 10);
    let meta = fixture.publish_single("s").await; // 1 byte, revision 1
    let current =
        update_with_contents(&fixture, meta.clone(), &["LLLLLLLLLL", "c", "d", "e", "f"]).await;
    // The newest three (1 byte each) stay. Revision 2 (10 bytes) would exceed 10, so it
    // goes, and revision 1 (1 byte) goes with it instead of being kept as a gap.
    assert_eq!(current.revision, 6);
    assert_eq!(retained_revisions(&fixture, &meta), vec![6, 5, 4, 3]);
    assert_eq!(
        fixture.history_entries(&meta),
        vec!["3.html", "4.html", "5.html"]
    );
    assert_eq!(fixture.history_body(&meta, 1), None);
    assert_eq!(fixture.history_body(&meta, 2), None);
}

#[tokio::test]
async fn history_byte_limit_always_keeps_the_newest_three_old_revisions() {
    let fixture = byte_limit_fixture("history-byte-limit-floor", 5);
    let meta = fixture.publish_single("aaaa").await;
    let current =
        update_with_contents(&fixture, meta.clone(), &["bbbb", "cccc", "dddd", "eeee"]).await;
    // Four old revisions of 4 bytes each sum to 16, well over 5, but the newest three stay.
    assert_eq!(current.revision, 5);
    assert_eq!(retained_revisions(&fixture, &meta), vec![5, 4, 3, 2]);
    assert_eq!(
        fixture.history_entries(&meta),
        vec!["2.html", "3.html", "4.html"]
    );
}

#[tokio::test]
async fn history_count_limit_below_three_wins_over_the_byte_floor() {
    let fixture = Fixture::with_limits(
        "history-count-below-three",
        StorageLimits {
            max_history: 2,
            max_history_bytes: 1,
            ..StorageLimits::default()
        },
    );
    let meta = fixture.publish_single("aaaa").await;
    let current =
        update_with_contents(&fixture, meta.clone(), &["bbbb", "cccc", "dddd", "eeee"]).await;
    assert_eq!(current.revision, 5);
    assert_eq!(retained_revisions(&fixture, &meta), vec![5, 4, 3]);
    assert_eq!(fixture.history_entries(&meta), vec!["3.html", "4.html"]);
}

#[tokio::test]
async fn history_byte_limit_never_counts_or_removes_the_live_revision() {
    let fixture = byte_limit_fixture("history-byte-limit-live", 1);
    let meta = fixture.publish_single("aaaaaaaaaa").await; // 10 bytes, over the limit
    let current = update_with_contents(&fixture, meta.clone(), &["bbbbbbbbbb", "cccccccccc"]).await;
    assert_eq!(current.revision, 3);
    assert_eq!(retained_revisions(&fixture, &meta), vec![3, 2, 1]);
    assert_eq!(fixture.body_on_disk(&meta).as_deref(), Some("cccccccccc"));
}

#[tokio::test]
async fn history_byte_limit_applies_to_bundles() {
    let fixture = byte_limit_fixture("history-byte-limit-bundle", 10);
    let published = fixture
        .publish_bundle(&[("index.html", "aaaa")], None)
        .await;
    let meta = published.meta.clone();
    let mut current = meta.clone();
    for content in ["bb", "ccc", "dddd", "ee"] {
        current = fixture
            .store
            .update_for(
                &current,
                bundle_update(current.revision, &[("index.html", content)], None),
                mutation_audit(),
            )
            .await
            .expect("bundle update succeeds")
            .meta;
    }
    assert_eq!(current.revision, 5);
    assert_eq!(retained_revisions(&fixture, &meta), vec![5, 4, 3, 2]);
    assert_eq!(fixture.history_entries(&meta), vec!["2", "3", "4"]);
    let history_file = |revision: u64| {
        std::fs::read_to_string(
            fixture
                .artifact_dir
                .join(".history")
                .join(&meta.id.0)
                .join(revision.to_string())
                .join("index.html"),
        )
        .ok()
    };
    assert_eq!(history_file(1), None);
    assert_eq!(history_file(4).as_deref(), Some("dddd"));
    assert_eq!(
        fixture.bundle_file_on_disk(&meta, "index.html").as_deref(),
        Some("ee")
    );
}

#[tokio::test]
async fn restoring_the_oldest_revision_works_when_the_restore_prunes_it() {
    let fixture = byte_limit_fixture("history-byte-limit-restore", 10);
    let meta = fixture.publish_single("a").await; // 1 byte, revision 1
    let current = update_with_contents(&fixture, meta.clone(), &["LLLLLLLLLL", "c", "d"]).await;
    // Revision 1 is still retained: with only three old revisions, the floor keeps all.
    // The restore's own pruning makes revision 1 the fourth old revision, behind
    // revision 2 (10 bytes), so revision 1 is pruned by the restore that reads it.
    // The restore has already read revision 1 before pruning runs.
    let restored = fixture
        .store
        .restore_for(&current, 1, None, mutation_audit())
        .await
        .expect("restore succeeds");
    assert_eq!(restored.restored_from, 1);
    assert_eq!(restored.meta.revision, 5);
    assert_eq!(fixture.body_on_disk(&meta).as_deref(), Some("a"));
    assert_eq!(retained_revisions(&fixture, &meta), vec![5, 4, 3, 2]);
    assert_eq!(
        fixture.history_entries(&meta),
        vec!["2.html", "3.html", "4.html"]
    );
    assert_eq!(fixture.history_body(&meta, 1), None);
    assert_eq!(
        fixture.history_body(&meta, 2).as_deref(),
        Some("LLLLLLLLLL")
    );
}

#[tokio::test]
async fn a_failed_revision_delete_keeps_its_body_and_the_update_succeeds() {
    let fixture = byte_limit_fixture("history-prune-delete-fails", 10);
    let meta = fixture.publish_single("a").await;
    let current =
        update_with_contents(&fixture, meta.clone(), &["b", "c", "d", "LLLLLLLLLL"]).await;
    // Revision 5 is live; the next update makes old revisions 1..=5, of which revisions
    // 2 and 1 are prunable (oldest first). Block the delete of revision 2 only.
    fixture.execute(
        "CREATE TRIGGER fail_prune_revision_2 BEFORE DELETE ON artifact_revisions \
         WHEN OLD.revision = 2 BEGIN SELECT RAISE(ABORT, 'prune test failure'); END",
    );
    let updated = fixture
        .store
        .update_for(
            &current,
            html_update(current.revision, "f"),
            mutation_audit(),
        )
        .await
        .expect("pruning is best-effort: the update still succeeds");
    assert_eq!(updated.meta.revision, 6);
    // Revision 1 was deleted before revision 2 failed; revision 2's row and body survive.
    assert_eq!(retained_revisions(&fixture, &meta), vec![6, 5, 4, 3, 2]);
    assert_eq!(
        fixture.history_entries(&meta),
        vec!["2.html", "3.html", "4.html", "5.html"]
    );
    assert_eq!(fixture.history_body(&meta, 1), None);
    assert_eq!(fixture.history_body(&meta, 2).as_deref(), Some("b"));
    assert_eq!(fixture.body_on_disk(&meta).as_deref(), Some("f"));
    // The revision that the server still lists can still be read and restored.
    fixture
        .store
        .restore_for(&updated.meta, 2, None, mutation_audit())
        .await
        .expect("the retained revision restores");
    assert_eq!(fixture.body_on_disk(&meta).as_deref(), Some("b"));
}

#[tokio::test]
async fn history_byte_limit_counts_a_recorded_zero_byte_revision_as_zero() {
    let fixture = byte_limit_fixture("history-byte-limit-zero", 10);
    let meta = fixture.publish_single("aaaaaaaaaa").await; // 10 bytes on disk
    // A legacy row whose recorded size is 0 counts as 0 under the recorded-bytes rule,
    // so it stays even though its body is 10 bytes. Zero it before any pruning runs.
    fixture.execute(&format!(
        "UPDATE artifact_revisions SET bytes = 0 WHERE artifact_id = '{}' AND revision = 1",
        meta.id.0
    ));
    let current = update_with_contents(&fixture, meta.clone(), &["b", "c", "d", "e", "f"]).await;
    let updated = fixture
        .store
        .update_for(
            &current,
            html_update(current.revision, "g"),
            mutation_audit(),
        )
        .await
        .expect("update succeeds");
    assert_eq!(updated.meta.revision, 7);
    assert_eq!(
        retained_revisions(&fixture, &meta),
        vec![7, 6, 5, 4, 3, 2, 1]
    );
    assert_eq!(
        fixture.history_body(&meta, 1).as_deref(),
        Some("aaaaaaaaaa")
    );
}

#[tokio::test]
async fn history_byte_limit_does_not_overflow_on_huge_recorded_sizes() {
    let fixture = byte_limit_fixture("history-byte-limit-huge", 10);
    let meta = fixture.publish_single("a").await;
    let current = update_with_contents(&fixture, meta.clone(), &["b", "c", "d", "e"]).await;
    fixture.execute(&format!(
        "UPDATE artifact_revisions SET bytes = {} WHERE artifact_id = '{}' AND revision <= 4",
        i64::MAX,
        meta.id.0
    ));
    let updated = fixture
        .store
        .update_for(
            &current,
            html_update(current.revision, "f"),
            mutation_audit(),
        )
        .await
        .expect("update succeeds");
    // The newest three old revisions stay by the floor; the sum of the recorded sizes
    // overflows i64, yet revisions 2 and 1 are still pruned.
    assert_eq!(updated.meta.revision, 6);
    assert_eq!(retained_revisions(&fixture, &meta), vec![6, 5, 4, 3]);
    assert_eq!(
        fixture.history_entries(&meta),
        vec!["3.html", "4.html", "5.html"]
    );
}

/// Crashes once, at the fifth `UpdatePrune` visit, so history can be built first.
#[derive(Debug, Default)]
struct CrashOnFifthPrune {
    prunes: AtomicUsize,
}

impl FaultInjector for CrashOnFifthPrune {
    fn check(&self, point: FaultPoint) -> Result<(), InjectedFault> {
        if point == FaultPoint::UpdatePrune && self.prunes.fetch_add(1, Ordering::AcqRel) == 4 {
            return Err(InjectedFault::Crash(AppError::Unavailable(
                "injected fault at UpdatePrune".to_owned(),
            )));
        }
        Ok(())
    }
}

#[tokio::test]
async fn a_crash_before_pruning_is_recovered_without_pruning_until_the_next_update() {
    let fixture = Fixture::with_custom_injector_and_limits(
        "history-prune-crash",
        Arc::new(CrashOnFifthPrune::default()),
        StorageLimits {
            max_history_bytes: 10,
            ..StorageLimits::default()
        },
    );
    let meta = fixture.publish_single("a").await;
    let current =
        update_with_contents(&fixture, meta.clone(), &["b", "c", "d", "LLLLLLLLLL"]).await;
    // The fifth update crashes at UpdatePrune, before any pruning of revisions 1 and 2.
    let crashed = fixture
        .store
        .update_for(
            &current,
            html_update(current.revision, "f"),
            mutation_audit(),
        )
        .await;
    assert!(crashed.is_err(), "the armed crash aborts the update");
    let row = fixture.reload(&meta).expect("committed row survives");
    assert_eq!(row.revision, 6);
    assert_eq!(fixture.body_on_disk(&meta).as_deref(), Some("f"));
    assert_eq!(
        fixture.history_entries(&meta),
        vec!["1.html", "2.html", "3.html", "4.html", "5.html"]
    );
    fixture
        .store
        .audit_storage(true)
        .await
        .expect("startup recovery completes the intent");
    // Startup recovery does not prune: the over-limit history survives until the next update.
    assert_eq!(
        fixture.history_entries(&meta),
        vec!["1.html", "2.html", "3.html", "4.html", "5.html"]
    );
    let updated = fixture
        .store
        .update_for(&row, html_update(6, "g"), mutation_audit())
        .await
        .expect("the next update succeeds");
    assert_eq!(updated.meta.revision, 7);
    assert_eq!(retained_revisions(&fixture, &meta), vec![7, 6, 5, 4]);
    assert_eq!(
        fixture.history_entries(&meta),
        vec!["4.html", "5.html", "6.html"]
    );
}

#[tokio::test]
async fn restore_replays_a_past_revision_as_a_new_revision() {
    let fixture = Fixture::new("restore");
    let meta = fixture.publish_single("v1").await;
    let v2 = fixture
        .store
        .update_for(&meta, html_update(1, "v2"), mutation_audit())
        .await
        .expect("update succeeds")
        .meta;
    assert_eq!(v2.revision, 2);

    let restored = fixture
        .store
        .restore_for(&v2, 1, None, mutation_audit())
        .await
        .expect("restore succeeds");

    assert_eq!(restored.restored_from, 1);
    assert_eq!(restored.meta.revision, 3, "restore is append-only");
    assert_eq!(fixture.body_on_disk(&meta).as_deref(), Some("v1"));
    // The restore is itself undoable: revision 2's body was snapshotted on the way out.
    assert_eq!(fixture.history_body(&meta, 2).as_deref(), Some("v2"));

    let history = fixture
        .store
        .list_revisions_for(&restored.meta)
        .await
        .expect("history reads");
    assert_eq!(history.current, 3);
    assert_eq!(
        history
            .revisions
            .iter()
            .map(|row| row.revision)
            .collect::<Vec<_>>(),
        vec![2, 1],
        "newest first"
    );
}

#[tokio::test]
async fn restore_reports_nodes_failure_reasons() {
    let fixture = Fixture::new("restore-reasons");
    let meta = fixture.publish_single("v1").await;

    assert_eq!(
        fixture
            .store
            .restore_for(&meta, 9, None, mutation_audit())
            .await
            .expect_err("an unknown revision"),
        AppError::NotFound("revision_not_found".to_owned())
    );

    let v2 = fixture
        .store
        .update_for(&meta, html_update(1, "v2"), mutation_audit())
        .await
        .expect("update")
        .meta;
    // Drop the retained body without dropping the row — the `410 Gone` case.
    std::fs::remove_file(
        fixture
            .artifact_dir
            .join(".history")
            .join(&meta.id.0)
            .join("1.html"),
    )
    .expect("remove history body");
    assert_eq!(
        fixture
            .store
            .restore_for(&v2, 1, None, mutation_audit())
            .await
            .expect_err("a dropped body"),
        AppError::Gone("body_missing".to_owned())
    );

    // A bundle revision on a single-file artifact is a type mismatch.
    fixture.execute(&format!(
        "UPDATE artifact_revisions SET is_bundle = 1 WHERE artifact_id = '{}'",
        meta.id.0
    ));
    std::fs::create_dir_all(
        fixture
            .artifact_dir
            .join(".history")
            .join(&meta.id.0)
            .join("1"),
    )
    .expect("create bundle snapshot");
    assert_eq!(
        fixture
            .store
            .restore_for(&v2, 1, None, mutation_audit())
            .await
            .expect_err("a type mismatch"),
        AppError::Conflict("type_mismatch".to_owned())
    );
}

#[tokio::test]
async fn restore_round_trips_a_bundle_snapshot() {
    let fixture = Fixture::new("restore-bundle");
    let published = fixture
        .publish_bundle(&[("index.html", "one"), ("app.js", "1")], None)
        .await;
    let v2 = fixture
        .store
        .update_for(
            &published.meta,
            bundle_update(1, &[("index.html", "two"), ("app.js", "2")], None),
            mutation_audit(),
        )
        .await
        .expect("update")
        .meta;

    let restored = fixture
        .store
        .restore_for(&v2, 1, None, mutation_audit())
        .await
        .expect("restore succeeds");
    assert_eq!(restored.restored_from, 1);
    assert_eq!(restored.meta.revision, 3);
    assert_eq!(restored.meta.body_sha256, published.meta.body_sha256);
    assert_eq!(
        fixture
            .bundle_file_on_disk(&published.meta, "index.html")
            .as_deref(),
        Some("one")
    );
    assert_eq!(
        fixture
            .bundle_file_on_disk(&published.meta, "app.js")
            .as_deref(),
        Some("1")
    );
}

// ---------------------------------------------------------------------------
// delete
// ---------------------------------------------------------------------------

#[tokio::test]
async fn delete_cascades_every_subordinate_table_and_removes_the_bodies() {
    let fixture = Fixture::new("delete-cascade");
    let meta = fixture.publish_single("v1").await;
    let v2 = fixture
        .store
        .update_for(&meta, html_update(1, "v2"), mutation_audit())
        .await
        .expect("update")
        .meta;
    seed_engagement(&fixture, &meta.id);
    assert_eq!(fixture.count("SELECT COUNT(*) FROM reactions"), 1);
    assert_eq!(fixture.count("SELECT COUNT(*) FROM feedback"), 1);
    assert_eq!(fixture.count("SELECT COUNT(*) FROM artifact_views"), 1);
    assert_eq!(fixture.count("SELECT COUNT(*) FROM artifact_shares"), 1);
    assert_eq!(fixture.count("SELECT COUNT(*) FROM artifact_revisions"), 2);

    assert!(
        fixture
            .store
            .delete_for(&v2, mutation_audit())
            .await
            .expect("delete succeeds")
    );

    assert_eq!(fixture.count("SELECT COUNT(*) FROM artifacts"), 0);
    assert_eq!(fixture.count("SELECT COUNT(*) FROM reactions"), 0);
    assert_eq!(fixture.count("SELECT COUNT(*) FROM feedback"), 0);
    assert_eq!(fixture.count("SELECT COUNT(*) FROM artifact_views"), 0);
    assert_eq!(fixture.count("SELECT COUNT(*) FROM artifact_shares"), 0);
    assert_eq!(fixture.count("SELECT COUNT(*) FROM artifact_revisions"), 0);
    assert!(fixture.body_on_disk(&meta).is_none());
    assert_eq!(
        fixture.scalar::<String>(
            "SELECT operation || ':' || result FROM security_audit_events ORDER BY sequence DESC LIMIT 1",
        ),
        "artifact.delete:success",
        "a durable delete has exactly one terminal audited outcome"
    );
    assert_eq!(
        fixture.count("SELECT COUNT(*) FROM security_audit_receipts WHERE state = 'pending'"),
        0,
        "the finalized delete cannot leave an orphan pending receipt"
    );
    assert!(
        fixture.history_entries(&meta).is_empty(),
        "history bodies are removed with the record"
    );
    assert!(
        fixture.entries().iter().all(|name| name == ".history"),
        "no trash survives a successful delete: {:?}",
        fixture.entries()
    );
}

#[tokio::test]
async fn deleting_an_unknown_artifact_reports_false() {
    let fixture = Fixture::new("delete-missing");
    let meta = fixture.publish_single("v1").await;
    assert!(
        fixture
            .store
            .delete_for(&meta, mutation_audit())
            .await
            .expect("first delete")
    );
    assert!(
        !fixture
            .store
            .delete_for(&meta, mutation_audit())
            .await
            .expect("second delete is a no-op")
    );
}

// ---------------------------------------------------------------------------
// re-tenant and metadata-only mutations
// ---------------------------------------------------------------------------

#[tokio::test]
async fn move_to_org_carries_composite_fk_rows_and_revokes_shares() {
    let fixture = Fixture::new("move-org");
    fixture.create_org("other");
    let meta = fixture.publish_single("v1").await;
    let v2 = fixture
        .store
        .update_for(&meta, html_update(1, "v2"), mutation_audit())
        .await
        .expect("update")
        .meta;
    seed_engagement(&fixture, &meta.id);
    fixture.execute(&format!(
        "INSERT INTO org_discord_discussion_connections (id, org, url, label) \
           VALUES ('move-connection', '{TEST_ORG}', 'https://discord.invalid/api/webhooks/1/token', 'Move fixture');
         INSERT INTO artifact_discussions \
           (artifact_id, org, provider, mode, connection_org, connection_id, state, generation) \
           VALUES ('{id}', '{TEST_ORG}', 'discord', 'discord_mirror', '{TEST_ORG}', \
                   'move-connection', 'connected', 1);
         INSERT INTO provider_delivery_outbox \
           (id, provider, event_id, tenant, event_type, target_key, bucket_id, secret_ref, payload, \
            payload_sha256, state, next_attempt_at, created_at, updated_at, delivery_kind, ordering_key) \
           VALUES ('move-outbox', 'discord', 'move-event', '{TEST_ORG}', 'feedback', \
                   'move-connection', 'move-connection', 'webhook:move-connection', x'7b7d', \
                   '44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a', \
                   'accepted', 0, 0, 0, 'discussion_message', 'artifact:{id}');
         INSERT INTO discussion_message_links \
           (provider, artifact_id, org, connection_id, feedback_id, delivery_event_id, outbox_id, \
            external_thread_id, external_message_id, generation, state) \
           VALUES ('discord', '{id}', '{TEST_ORG}', 'move-connection', 'fb0000000000000a', \
                   'move-event', 'move-outbox', 'move-thread', 'move-message', 1, 'posted');",
        id = meta.id.0,
    ));

    let moved = fixture
        .store
        .move_to_org_for(&v2, "other", Some("moved"), mutation_audit())
        .await
        .expect("move succeeds");

    assert_eq!(moved.org.0, "other");
    assert_eq!(moved.category, "moved");
    assert_eq!(
        moved.client_id.0, TEST_CLIENT,
        "client_id stays so the old org-locked key cannot update it"
    );
    assert_eq!(
        fixture.scalar::<String>("SELECT org FROM feedback"),
        "other"
    );
    assert_eq!(
        fixture.scalar::<String>("SELECT org FROM artifact_revisions"),
        "other"
    );
    assert_eq!(
        fixture.scalar::<String>("SELECT org FROM artifact_views"),
        "other"
    );
    assert_eq!(
        fixture.count("SELECT COUNT(*) FROM artifact_shares"),
        0,
        "public shares are revoked, never carried into the new tenant"
    );
    assert_eq!(
        fixture.count("SELECT COUNT(*) FROM artifact_discussions"),
        0,
        "the source organization's discussion binding is revoked"
    );
    assert_eq!(
        fixture.count("SELECT COUNT(*) FROM discussion_message_links"),
        0,
        "source-org Discord message mappings are revoked"
    );
    assert_eq!(
        fixture.count("SELECT COUNT(*) FROM provider_delivery_outbox WHERE id='move-outbox'"),
        1,
        "immutable delivery history remains available"
    );
    assert_eq!(
        fixture.scalar::<String>(
            "SELECT tenant || ':' || operation || ':' || classification \
             FROM security_audit_events ORDER BY sequence DESC LIMIT 1",
        ),
        "acme:artifact.org.move:shares_revoked_1",
        "an admin-initiated cross-org move is filed under the affected source tenant without a share token"
    );
    fixture.execute(&format!(
        "INSERT INTO artifact_discussions \
           (artifact_id, org, provider, mode, state, generation) \
         VALUES ('{id}', 'other', 'discord', 'artifact_only', 'local', 0);",
        id = moved.id.0,
    ));
    let same_org = fixture
        .store
        .move_to_org_for(&moved, "other", Some("same org"), mutation_audit())
        .await
        .expect("same-org category update succeeds");
    assert_eq!(same_org.category, "same org");
    assert_eq!(
        fixture.count("SELECT COUNT(*) FROM artifact_discussions"),
        1,
        "same-org category update retains discussion state"
    );
    assert_eq!(
        fixture.foreign_key_violations(),
        0,
        "the deferred composite FKs hold at commit"
    );
}

#[tokio::test]
async fn move_to_org_rejects_an_unknown_organization() {
    let fixture = Fixture::new("move-unknown-org");
    let meta = fixture.publish_single("v1").await;
    assert_eq!(
        fixture
            .store
            .move_to_org_for(&meta, " nope ", None, mutation_audit())
            .await
            .expect_err("unknown org"),
        AppError::Validation("Unknown organization \"nope\".".to_owned())
    );
    assert_eq!(
        fixture.reload(&meta).map(|row| row.org.0),
        Some(TEST_ORG.to_owned())
    );
}

#[tokio::test]
async fn category_and_visibility_are_normalized_and_bump_updated_at() {
    let fixture = Fixture::new("metadata-writes");
    let meta = fixture.publish_single("v1").await;

    let categorized = fixture
        .store
        .set_category_for(&meta, "  Design   Docs  ", mutation_audit())
        .await
        .expect("set category");
    assert_eq!(categorized.category, "Design Docs");
    assert_eq!(categorized.revision, 1, "category is not a content change");

    let hidden = fixture
        .store
        .set_hidden_for(&categorized, true, mutation_audit())
        .await
        .expect("set hidden");
    assert!(hidden.hidden);
    assert_eq!(hidden.revision, 1);

    let listed = fixture
        .store
        .list_org_artifacts(&meta.org, false)
        .await
        .expect("list");
    assert!(listed.is_empty(), "hidden means unlisted");
    let listed_all = fixture
        .store
        .list_org_artifacts(&meta.org, true)
        .await
        .expect("list including hidden");
    assert_eq!(listed_all.len(), 1);
    let conn = fixture.pool.get().expect("checkout audit assertions");
    let mut statement = conn
        .prepare("SELECT operation,classification FROM security_audit_events ORDER BY sequence DESC LIMIT 2")
        .expect("prepare audit assertions");
    let rows = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .expect("query audit assertions")
        .collect::<Result<Vec<_>, _>>()
        .expect("read audit assertions");
    assert_eq!(
        rows,
        vec![
            ("artifact.visibility.set".to_owned(), "hidden".to_owned()),
            ("artifact.category.set".to_owned(), String::new()),
        ]
    );
}

// ---------------------------------------------------------------------------
// reads and listings
// ---------------------------------------------------------------------------

#[tokio::test]
async fn find_meta_conceals_reserved_ids() {
    let fixture = Fixture::new("find-meta");
    let meta = fixture.publish_single("v1").await;

    assert_eq!(
        fixture
            .store
            .find_meta(&meta.id)
            .await
            .expect("lookup")
            .map(|row| row.id),
        Some(meta.id.clone())
    );
    for reserved in ["mcp", "health", "settings", "raw", "s", "robots.txt"] {
        assert!(
            fixture
                .store
                .find_meta(&ArtifactId(reserved.to_owned()))
                .await
                .expect("lookup")
                .is_none(),
            "{reserved} can never address an artifact"
        );
    }
}

#[tokio::test]
async fn publisher_listings_are_org_scoped_unless_the_key_is_admin() {
    let fixture = Fixture::new("list-scoping");
    fixture.create_org("other");
    let meta = fixture.publish_single("v1").await;
    fixture
        .store
        .move_to_org_for(&meta, "other", None, mutation_audit())
        .await
        .expect("move");

    let scoped = fixture
        .store
        .list_for_publisher(&crate::u08_support::publisher())
        .await
        .expect("scoped list");
    assert!(
        scoped.is_empty(),
        "an org-locked key stops seeing an artifact moved to another tenant"
    );

    // Admin status is derived from `org == "admin"` (see `PublisherIdentity::is_admin`), so an
    // admin key is expressed by its org. This test previously set `is_admin: true` while leaving a
    // non-admin org — exactly the two-sources-of-truth case that motivated removing the field.
    let admin = artifact_mcp::model::PublisherIdentity {
        org: artifact_mcp::model::OrgId("admin".to_owned()),
        ..crate::u08_support::publisher()
    };
    let all = fixture
        .store
        .list_for_publisher(&admin)
        .await
        .expect("admin list");
    assert_eq!(all.len(), 1);
}

#[tokio::test]
async fn revision_bodies_are_readable_for_both_shapes() {
    let fixture = Fixture::new("revision-reads");
    let single = fixture.publish_single("v1").await;
    let single_v2 = fixture
        .store
        .update_for(&single, html_update(1, "v2"), mutation_audit())
        .await
        .expect("update")
        .meta;
    let body = fixture
        .store
        .read_revision_body_for(&single_v2, 1, None)
        .await
        .expect("read")
        .expect("revision 1 body");
    assert_eq!(body.content, b"v1");
    assert_eq!(body.content_type, "text/html; charset=utf-8");
    assert!(
        fixture
            .store
            .read_revision_body_for(&single_v2, 1, Some("index.html"))
            .await
            .expect("read")
            .is_none(),
        "a single-file revision has no bundle files"
    );

    let bundle = fixture
        .publish_bundle(&[("index.html", "one"), ("app.js", "1")], None)
        .await
        .meta;
    let bundle_v2 = fixture
        .store
        .update_for(
            &bundle,
            bundle_update(1, &[("index.html", "two")], None),
            mutation_audit(),
        )
        .await
        .expect("update")
        .meta;
    let entry = fixture
        .store
        .read_revision_body_for(&bundle_v2, 1, Some(""))
        .await
        .expect("read")
        .expect("revision 1 entry");
    assert_eq!(entry.content, b"one");
    let asset = fixture
        .store
        .read_revision_body_for(&bundle_v2, 1, Some("app.js"))
        .await
        .expect("read")
        .expect("revision 1 asset");
    assert_eq!(asset.content, b"1");
    assert_eq!(asset.content_type, "text/javascript; charset=utf-8");
}

// ---------------------------------------------------------------------------
// digest backfill
// ---------------------------------------------------------------------------

#[tokio::test]
async fn digest_backfill_is_idempotent_and_never_bumps_revision_or_timestamp() {
    let fixture = Fixture::new("backfill");
    let single = fixture.publish_single("legacy").await;
    let bundle = fixture
        .publish_bundle(&[("index.html", "legacy bundle")], None)
        .await
        .meta;

    // Rows created before the v17 migration carry the empty default.
    fixture.execute("UPDATE artifacts SET body_sha256 = ''");
    let before_updated_at = fixture.scalar::<String>(&format!(
        "SELECT updated_at FROM artifacts WHERE id = '{}'",
        single.id.0
    ));

    let report = fixture
        .store
        .backfill_body_digests()
        .await
        .expect("backfill runs");
    assert_eq!(report.scanned, 2);
    assert_eq!(report.updated, 2);
    assert_eq!(fixture.recorded_digest(&single), sha256_hex("legacy"));
    assert_eq!(
        fixture.recorded_digest(&bundle),
        bundle_manifest_digest(&[("index.html".to_owned(), "legacy bundle".to_owned())])
    );
    assert_eq!(
        fixture.reload(&single).map(|row| row.revision),
        Some(1),
        "backfill is metadata repair, not a content mutation"
    );
    assert_eq!(
        fixture.scalar::<String>(&format!(
            "SELECT updated_at FROM artifacts WHERE id = '{}'",
            single.id.0
        )),
        before_updated_at
    );

    let again = fixture
        .store
        .backfill_body_digests()
        .await
        .expect("second backfill");
    assert_eq!(again.scanned, 0);
    assert_eq!(again.updated, 0);
}

#[tokio::test]
async fn digest_backfill_skips_rows_whose_body_is_gone() {
    let fixture = Fixture::new("backfill-missing");
    let meta = fixture.publish_single("gone").await;
    fixture.execute("UPDATE artifacts SET body_sha256 = ''");
    std::fs::remove_file(fixture.artifact_dir.join(format!("{}.html", meta.id.0)))
        .expect("remove body");

    let report = fixture
        .store
        .backfill_body_digests()
        .await
        .expect("backfill runs");
    assert_eq!(report.scanned, 1);
    assert_eq!(report.updated, 0);
    assert_eq!(fixture.recorded_digest(&meta), "");
}

// ---------------------------------------------------------------------------
// frozen storage vectors
// ---------------------------------------------------------------------------

/// The committed digest is what reads, preview file names, and the crash audit compare against,
/// so it is pinned to literal values both at publish time and when backfilled from disk.
#[tokio::test]
async fn persisted_body_digests_match_frozen_vectors() {
    /// `(files in publisher order, selected entry, total bytes, committed digest)`.
    type BundleVector = (
        &'static [(&'static str, &'static str)],
        &'static str,
        u64,
        &'static str,
    );
    let bundles: [BundleVector; 4] = [
        (
            &[("z.html", "Z"), ("a.html", "A")],
            "z.html",
            2,
            "0b51844f2341d1d9e470036f17806f5adb490e3e45766fc516e8d5426de8cd79",
        ),
        (
            &[("z.html", "Z"), ("index.html", "I"), ("a.html", "A")],
            "index.html",
            3,
            "ec200b5d7068a363a800c701936a37a391eeed33738093aa21fcb42a598fa306",
        ),
        (
            &[("b.htm", "B"), ("c.html", "C")],
            "c.html",
            2,
            "556254e2b01fbc70bfa9c76f8c8341445952f9d4baa6c7899735251228034792",
        ),
        (
            &[("nested/deep/page.html", "P"), ("style.css", "S")],
            "nested/deep/page.html",
            2,
            "b05b039f012cfcf39034a7374f453a1731e84f7d59743a0362054eadff720d70",
        ),
    ];

    let fixture = Fixture::new("frozen-digests");
    let mut published = Vec::new();
    for (files, entry, bytes, digest) in bundles {
        let meta = fixture.publish_bundle(files, None).await.meta;
        assert_eq!(meta.entry, entry, "{files:?}");
        assert_eq!(meta.bytes, bytes, "{files:?}");
        assert_eq!(meta.body_sha256, digest, "{files:?}");
        published.push((meta, digest));
    }
    let single = fixture.publish_single("<p>OLD</p>").await;
    let single_digest = "4beb208b7cdbe7ab23e34ac2ad4a896d25e0581704ca02929c3e55fa07bb9ee2";
    assert_eq!(single.body_sha256, single_digest);
    published.push((single, single_digest));
    let index_only = fixture
        .publish_bundle(&[("index.html", "<p>NEW body, different length</p>")], None)
        .await
        .meta;
    published.push((
        index_only,
        "9457bafd3e55baaddcc6b67e11c0e86c9c78fa17295c83307bc93c9d5f5755e1",
    ));

    // Recomputing every digest from the installed files lands on the same values.
    fixture.execute("UPDATE artifacts SET body_sha256 = ''");
    let report = fixture
        .store
        .backfill_body_digests()
        .await
        .expect("backfill runs");
    assert_eq!(report.updated, published.len());
    for (meta, digest) in &published {
        assert_eq!(fixture.recorded_digest(meta), *digest, "{}", meta.id.0);
    }
}

#[tokio::test]
async fn publish_normalizes_metadata_like_the_frozen_vectors() {
    // `(title, description, category, uploader label, target org)` in, the stored row out.
    type Fields<'a> = (
        Option<&'a str>,
        Option<&'a str>,
        Option<&'a str>,
        &'a str,
        &'a str,
    );
    let long_title = "t".repeat(250);
    let long_description = "d".repeat(600);
    let long_category = "c".repeat(100);
    let long_label = "l".repeat(80);
    let cases: [(Fields<'_>, [&str; 5]); 5] = [
        (
            (
                Some("Plain title"),
                Some("A description"),
                Some("docs"),
                "Fixture publisher",
                "acme",
            ),
            [
                "Plain title",
                "A description",
                "docs",
                "Fixture publisher",
                "acme",
            ],
        ),
        (
            (None, None, None, "", ""),
            ["Untitled artifact", "", "", "", "default"],
        ),
        (
            (Some(""), Some(""), Some("   spaced    out   "), "l", "acme"),
            ["Untitled artifact", "", "spaced out", "l", "acme"],
        ),
        (
            (
                Some("Ünïcødé — 🎉 title"),
                Some("déscriptïon 🎉"),
                Some("caté gory"),
                "Ünïcødé label",
                "acme",
            ),
            [
                "Ünïcødé — 🎉 title",
                "déscriptïon 🎉",
                "caté gory",
                "Ünïcødé label",
                "acme",
            ],
        ),
        (
            (
                Some(long_title.as_str()),
                Some(long_description.as_str()),
                Some(long_category.as_str()),
                long_label.as_str(),
                "acme",
            ),
            [
                &long_title[..200],
                &long_description[..500],
                &long_category[..60],
                &long_label[..60],
                "acme",
            ],
        ),
    ];

    let fixture = Fixture::new("frozen-metadata");
    for ((title, description, category, label, org), expected) in cases {
        let meta = fixture
            .try_publish_request(PublishArtifact {
                publisher: PublisherIdentity {
                    label: label.to_owned(),
                    ..publisher()
                },
                target_org: OrgId(org.to_owned()),
                title: title.map(ToOwned::to_owned),
                description: description.map(ToOwned::to_owned),
                category: category.map(ToOwned::to_owned),
                content: ArtifactContent::SingleHtml("<p>metadata</p>".to_owned()),
                artifact_key: None,
                starter_slug: None,
            })
            .await
            .expect("publish succeeds")
            .meta;
        assert_eq!(
            [
                meta.title.as_str(),
                meta.description.as_str(),
                meta.category.as_str(),
                meta.uploader_label.as_str(),
                meta.org.0.as_str(),
            ],
            expected
        );
        assert_eq!(meta.revision, 1);
        assert!(!meta.hidden);
        assert!(!meta.is_bundle);
        assert_eq!(meta.entry, "");
    }
}

// ---------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------

/// One row in every table that cascades off an artifact.
fn seed_engagement(fixture: &Fixture, id: &ArtifactId) {
    fixture.execute(&format!(
        "INSERT INTO reactions (email, artifact_id, favorite, vote) \
           VALUES ('viewer@example.com', '{id}', 1, 1);
         INSERT INTO feedback (id, artifact_id, org, viewer_email, body, artifact_revision) \
           VALUES ('fb0000000000000a', '{id}', '{TEST_ORG}', 'viewer@example.com', 'note', 1);
         INSERT INTO artifact_views (artifact_id, org, email) \
           VALUES ('{id}', '{TEST_ORG}', 'viewer@example.com');
         INSERT INTO artifact_shares (token, artifact_id, org, created_by) \
           VALUES ('share-token-0000000001', '{id}', '{TEST_ORG}', 'owner@example.com');",
        id = id.0,
    ));
}
