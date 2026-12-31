//! ADR-0029 part 1: a publication or update carrying a binding manifest installs the
//! content and the manifest in one transaction — or neither. Every production
//! failpoint is exercised in both flavours (in-process compensation and crash
//! followed by startup reconciliation), and the binding/manifest assertions use the
//! same loop as the content-only crash matrix.
//!
//! The rule asserted at every failpoint is the same: after startup recovery, new
//! content has the new manifest and old content has the old one. Undo never
//! touches bindings, snapshots, or events.

use artifact_mcp::artifacts::lifecycle::testing::RawLifecycleTestExt;
use artifact_mcp::artifacts::lifecycle::{
    FaultInjector, FaultPoint, InjectedFault, ScriptedFaults,
};
use artifact_mcp::data::{Binding, BindingManifest, DataBroker, Event};
use artifact_mcp::error::AppError;
use artifact_mcp::model::{ArtifactContent, ArtifactUpdate};
use artifact_mcp::persistence::db;
use artifact_mcp::ports::ArtifactService as _;
use rusqlite::params;
use std::collections::BTreeMap;
use std::sync::{
    Arc, Barrier,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

use crate::u08_support::{
    Fixture, TEST_AUDIT_KEY, TEST_ORG, html_update, mutation_audit, publish_request, sha256_hex,
};

const OLD: &str = "<p>OLD</p>";
const NEW: &str = "<p>NEW-and-longer</p>";
const GLOBEX: &str = "globex";

/// Failpoints whose fault undoes the publish in-process (compensation).
const PUBLISH_UNDO_POINTS: [FaultPoint; 6] = [
    FaultPoint::PublishStageWrite,
    FaultPoint::PublishStageFileSync,
    FaultPoint::PublishStageDirectorySync,
    FaultPoint::PublishInsert,
    FaultPoint::PublishRename,
    FaultPoint::PublishComplete,
];

/// Failpoints whose fault undoes the update in-process (compensation).
const UPDATE_UNDO_POINTS: [FaultPoint; 6] = [
    FaultPoint::UpdateStageWrite,
    FaultPoint::UpdateStageFileSync,
    FaultPoint::UpdateStageDirectorySync,
    FaultPoint::UpdateCommit,
    FaultPoint::UpdateCommitTransaction,
    FaultPoint::UpdateHistoryDirectorySync,
];

fn config() -> String {
    serde_json::to_string(&serde_json::json!({"sources":[
        {"id":"push","org":TEST_ORG,"kind":"push","operations":{"status":{"key":"status"}},"subscriptions":{"events":{"transport":"push"}}},
        {"id":"other","org":TEST_ORG,"kind":"push","operations":{"status":{"key":"status"}},"subscriptions":{"events":{"transport":"push"}}},
        {"id":"globex-push","org":GLOBEX,"kind":"push","operations":{"status":{"key":"status"}},"subscriptions":{"events":{"transport":"push"}}}
    ]}))
    .unwrap()
}

fn broker(fixture: &Fixture) -> DataBroker {
    DataBroker::from_json(&config())
        .expect("broker config")
        .with_pool(fixture.pool.clone())
        .with_audit_key(TEST_AUDIT_KEY)
}

fn manifest(entries: &[(&str, &str)]) -> BindingManifest {
    BindingManifest {
        bindings: entries
            .iter()
            .map(|(binding, source)| {
                (
                    binding.to_string(),
                    Binding {
                        source: source.to_string(),
                        operations: vec!["status".to_owned()],
                        subscriptions: vec!["events".to_owned()],
                    },
                )
            })
            .collect::<BTreeMap<_, _>>(),
    }
}

fn bindings_row(fixture: &Fixture, artifact_id: &str) -> Option<(String, i64)> {
    let conn = db::checkout(&fixture.pool).expect("checkout");
    conn.query_row(
        "SELECT bindings, min_revision FROM artifact_data_bindings WHERE artifact_id = ?1",
        params![artifact_id],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)),
    )
    .ok()
}

fn stored_manifest(fixture: &Fixture, artifact_id: &str) -> BindingManifest {
    serde_json::from_str(
        &bindings_row(fixture, artifact_id)
            .expect("manifest row present")
            .0,
    )
    .unwrap()
}

/// `(actor_id, result)` of every `data_bindings.update` event for the artifact.
fn bindings_audit(fixture: &Fixture, artifact_id: &str) -> Vec<(String, String)> {
    let conn = db::checkout(&fixture.pool).expect("checkout");
    let mut statement = conn
        .prepare(
            "SELECT actor_id, result FROM security_audit_events \
             WHERE operation = 'data_bindings.update' AND target_id = ?1 ORDER BY sequence",
        )
        .expect("prepare audit query");
    statement
        .query_map(params![artifact_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .expect("query audit events")
        .collect::<Result<_, _>>()
        .expect("read audit events")
}

/// Reload the stored row for an artifact id, using only the id.
fn reload_by_id(fixture: &Fixture, id: &str) -> artifact_mcp::model::ArtifactMeta {
    let dummy = artifact_mcp::model::ArtifactMeta {
        id: artifact_mcp::model::ArtifactId(id.to_owned()),
        client_id: artifact_mcp::model::ClientId("client-1".to_owned()),
        org: artifact_mcp::model::OrgId(TEST_ORG.to_owned()),
        title: String::new(),
        description: String::new(),
        bytes: 0,
        created_at: artifact_mcp::model::Timestamp(String::new()),
        updated_at: artifact_mcp::model::Timestamp(String::new()),
        uploader_label: String::new(),
        owner_email: None,
        is_bundle: false,
        entry: String::new(),
        revision: 1,
        category: String::new(),
        hidden: false,
        body_sha256: String::new(),
        artifact_key: None,
        starter_slug: None,
        archived_at: None,
    };
    fixture.reload(&dummy).expect("row present")
}

fn seed_snapshot(fixture: &Fixture, artifact_id: &str, binding: &str) {
    let conn = db::checkout(&fixture.pool).expect("checkout");
    conn.execute(
        "INSERT INTO artifact_data_snapshots (artifact_id, binding, key, value, revision, updated_at) VALUES (?1, ?2, 'status', 'v', 1, '2026-01-01')",
        params![artifact_id, binding],
    )
    .expect("seed snapshot");
}

fn seed_event(fixture: &Fixture, artifact_id: &str, binding: &str) {
    let conn = db::checkout(&fixture.pool).expect("checkout");
    conn.execute(
        "INSERT INTO artifact_data_events (artifact_id, binding, subscription, event_id, event_name, data, created_at) VALUES (?1, ?2, 'events', 'seed-1', 'status', '{}', '2026-01-01')",
        params![artifact_id, binding],
    )
    .expect("seed event");
}

/// Seed one snapshot and one event per binding, as a producer would have left.
fn seed_producer_data(fixture: &Fixture, artifact_id: &str, bindings: &[&str]) {
    for binding in bindings {
        seed_snapshot(fixture, artifact_id, binding);
        seed_event(fixture, artifact_id, binding);
    }
}

fn snapshot_count(fixture: &Fixture, artifact_id: &str, binding: &str) -> i64 {
    let conn = db::checkout(&fixture.pool).expect("checkout");
    conn.query_row(
        "SELECT COUNT(*) FROM artifact_data_snapshots WHERE artifact_id = ?1 AND binding = ?2",
        params![artifact_id, binding],
        |row| row.get(0),
    )
    .expect("count snapshots")
}

fn event_count(fixture: &Fixture, artifact_id: &str, binding: &str) -> i64 {
    let conn = db::checkout(&fixture.pool).expect("checkout");
    conn.query_row(
        "SELECT COUNT(*) FROM artifact_data_events WHERE artifact_id = ?1 AND binding = ?2",
        params![artifact_id, binding],
        |row| row.get(0),
    )
    .expect("count events")
}

async fn assert_audit_converges(fixture: &Fixture, context: &str) {
    let report = fixture
        .store
        .audit_storage(true)
        .await
        .unwrap_or_else(|error| panic!("{context}: second audit failed: {error}"));
    assert!(
        report.recovered_paths.is_empty() && report.transient_paths.is_empty(),
        "{context}: startup recovery is not idempotent: {report:?}"
    );
}

/// Publish with bindings through the production port, preparing the manifest first.
async fn publish_with(
    fixture: &Fixture,
    html: &str,
    manifest: BindingManifest,
) -> Result<artifact_mcp::model::PublishedArtifact, AppError> {
    let prepared = broker(fixture)
        .prepare_bindings(TEST_ORG, manifest)
        .await
        .expect("prepare bindings");
    fixture
        .store
        .publish_with_bindings(
            publish_request(ArtifactContent::SingleHtml(html.to_owned())),
            mutation_audit(),
            prepared,
        )
        .await
}

/// Update with bindings through the test seam, preparing the manifest first.
async fn update_with(
    fixture: &Fixture,
    meta: &artifact_mcp::model::ArtifactMeta,
    update: ArtifactUpdate,
    manifest: BindingManifest,
) -> Result<artifact_mcp::model::UpdateArtifactResult, AppError> {
    let prepared = broker(fixture)
        .prepare_bindings(TEST_ORG, manifest)
        .await
        .expect("prepare bindings");
    fixture
        .store
        .update_for_with_bindings(meta, update, mutation_audit(), Some(prepared))
        .await
}

#[tokio::test]
async fn publish_with_bindings_installs_content_and_manifest_together() {
    let fixture = Fixture::new("publish-bindings-happy");
    let published = publish_with(&fixture, OLD, manifest(&[("live", "push")]))
        .await
        .expect("publish with bindings");
    assert_eq!(published.meta.revision, 1);
    assert_eq!(
        stored_manifest(&fixture, &published.meta.id.0),
        manifest(&[("live", "push")])
    );
    assert_eq!(
        bindings_row(&fixture, &published.meta.id.0).unwrap().1,
        1,
        "a combined publish raises min_revision to the new revision"
    );
    assert_eq!(
        bindings_audit(&fixture, &published.meta.id.0),
        vec![("client-1".to_owned(), "success".to_owned())]
    );
    assert_eq!(fixture.body_on_disk(&published.meta).as_deref(), Some(OLD));
}

#[tokio::test]
async fn publish_with_bindings_undone_at_every_failpoint_leaves_no_manifest() {
    for point in PUBLISH_UNDO_POINTS {
        let faults = Arc::new(ScriptedFaults::new().fail_once(point));
        let fixture =
            Fixture::with_faults(&format!("publish-bindings-error-{point:?}"), faults.clone());
        let error = publish_with(&fixture, OLD, manifest(&[("live", "push")]))
            .await
            .expect_err("the armed fault aborts the publish");
        assert!(matches!(error, AppError::Unavailable(_)), "{point:?}");
        assert!(faults.all_fired(), "{point:?} was never reached");
        assert_eq!(
            fixture.count("SELECT COUNT(*) FROM artifacts"),
            0,
            "{point:?}: content is compensated away"
        );
        assert_eq!(
            fixture.count("SELECT COUNT(*) FROM artifact_data_bindings"),
            0,
            "{point:?}: the manifest must not outlive the undone publication"
        );
        assert_audit_converges(&fixture, &format!("publish-bindings-error-{point:?}")).await;
    }
}

#[tokio::test]
async fn publish_with_bindings_crashes_are_repaired_by_startup_reconciliation() {
    // (failpoint, does the artifact survive the crash?)
    let cases = [
        (FaultPoint::PublishStageWrite, false),
        (FaultPoint::PublishStageFileSync, false),
        (FaultPoint::PublishStageDirectorySync, false),
        (FaultPoint::PublishInsert, false),
        (FaultPoint::PublishRename, true),
        (FaultPoint::PublishComplete, true),
    ];
    for (point, survives) in cases {
        let context = format!("publish-bindings-crash-{point:?}");
        let faults = Arc::new(ScriptedFaults::new().crash_once(point));
        let fixture = Fixture::with_faults(&context, faults.clone());
        publish_with(&fixture, OLD, manifest(&[("live", "push")]))
            .await
            .expect_err("the armed crash aborts the publish");
        assert!(
            faults.all_fired(),
            "{context}: the failpoint was never reached"
        );

        fixture
            .store
            .audit_storage(true)
            .await
            .expect("startup audit runs");
        if survives {
            assert_eq!(
                fixture.count("SELECT COUNT(*) FROM artifacts"),
                1,
                "{context}"
            );
            let meta = reload_by_id(
                &fixture,
                &fixture.scalar::<String>("SELECT id FROM artifacts"),
            );
            assert_eq!(fixture.body_on_disk(&meta).as_deref(), Some(OLD));
            assert_eq!(
                stored_manifest(&fixture, &meta.id.0),
                manifest(&[("live", "push")]),
                "{context}: committed content carries its manifest"
            );
            assert_eq!(
                bindings_row(&fixture, &meta.id.0).unwrap().1,
                1,
                "{context}"
            );
            assert_eq!(
                bindings_audit(&fixture, &meta.id.0),
                vec![("client-1".to_owned(), "recovered".to_owned())],
                "{context}: recovery audits the manifest under the original actor"
            );
        } else {
            assert_eq!(
                fixture.count("SELECT COUNT(*) FROM artifacts"),
                0,
                "{context}"
            );
            assert_eq!(
                fixture.count("SELECT COUNT(*) FROM artifact_data_bindings"),
                0,
                "{context}: an uncommitted publication leaves no manifest"
            );
        }
        assert_audit_converges(&fixture, &context).await;
    }
}

#[tokio::test]
async fn publish_with_bindings_barrier_recovery_applies_manifest() {
    // The rename is durable but the caller has no acknowledgement; recovery proves
    // and completes the publish, manifest included.
    let faults = Arc::new(ScriptedFaults::new().fail_once(FaultPoint::PublishRenameBarrier));
    let fixture = Fixture::with_faults("publish-bindings-rename-barrier", faults.clone());
    publish_with(&fixture, OLD, manifest(&[("live", "push")]))
        .await
        .expect_err("the post-rename directory barrier fails");
    assert!(faults.all_fired());
    assert!(
        fixture
            .store
            .list_org_artifacts(&artifact_mcp::model::OrgId(TEST_ORG.to_owned()), true)
            .await
            .expect("list artifacts")
            .is_empty(),
        "prepared publish is concealed"
    );
    fixture
        .store
        .audit_storage(true)
        .await
        .expect("startup proves and completes the publish");
    assert_eq!(fixture.count("SELECT COUNT(*) FROM artifacts"), 1);
    let meta = reload_by_id(
        &fixture,
        &fixture.scalar::<String>("SELECT id FROM artifacts"),
    );
    assert_eq!(fixture.body_on_disk(&meta).as_deref(), Some(OLD));
    assert_eq!(
        stored_manifest(&fixture, &meta.id.0),
        manifest(&[("live", "push")])
    );
    assert_audit_converges(&fixture, "publish-bindings-rename-barrier").await;
}

#[tokio::test]
async fn publish_compensation_delete_failure_recovers_with_manifest() {
    // The rename fails AND deleting the inserted row fails, leaving the staging
    // body as the only recoverable copy. Recovery completes the publish.
    let faults = Arc::new(
        ScriptedFaults::new()
            .fail_once(FaultPoint::PublishRename)
            .fail_once(FaultPoint::PublishDeleteRow),
    );
    let fixture = Fixture::with_faults("publish-bindings-delete-row", faults.clone());
    let error = publish_with(&fixture, OLD, manifest(&[("live", "push")]))
        .await
        .expect_err("the rename and compensation delete both fail");
    assert!(faults.all_fired(), "both faults must be reached");
    assert_eq!(
        error,
        AppError::Unavailable("injected fault at PublishDeleteRow".to_owned())
    );
    assert_eq!(
        fixture.count("SELECT COUNT(*) FROM artifacts"),
        1,
        "the row deletion failed"
    );
    assert_eq!(
        fixture.count("SELECT COUNT(*) FROM artifact_data_bindings"),
        0,
        "the manifest is still in the intent"
    );
    fixture
        .store
        .audit_storage(true)
        .await
        .expect("startup recovers the publish from staging");
    let meta = reload_by_id(
        &fixture,
        &fixture.scalar::<String>("SELECT id FROM artifacts"),
    );
    assert_eq!(fixture.body_on_disk(&meta).as_deref(), Some(OLD));
    assert_eq!(
        stored_manifest(&fixture, &meta.id.0),
        manifest(&[("live", "push")])
    );
    assert_eq!(bindings_row(&fixture, &meta.id.0).unwrap().1, 1);
    assert_audit_converges(&fixture, "publish-bindings-delete-row").await;
}

#[tokio::test]
async fn update_with_bindings_changes_one_binding_and_preserves_unchanged_producer_data() {
    let fixture = Fixture::new("update-bindings-happy");
    let meta = fixture.publish_single(OLD).await;
    broker(&fixture)
        .set_bindings(
            &meta.id.0,
            manifest(&[("alpha", "push"), ("beta", "push")]),
            TEST_ORG,
        )
        .await
        .expect("initial manifest");
    seed_producer_data(&fixture, &meta.id.0, &["alpha", "beta"]);

    let result = update_with(
        &fixture,
        &meta,
        html_update(1, NEW),
        manifest(&[("alpha", "other"), ("beta", "push")]),
    )
    .await
    .expect("update with bindings");
    assert_eq!(result.meta.revision, 2);
    assert_eq!(result.meta.body_sha256, sha256_hex(NEW));
    assert!(result.bindings_changed);
    assert_eq!(
        stored_manifest(&fixture, &meta.id.0),
        manifest(&[("alpha", "other"), ("beta", "push")])
    );
    assert_eq!(bindings_row(&fixture, &meta.id.0).unwrap().1, 2);
    assert_eq!(
        snapshot_count(&fixture, &meta.id.0, "alpha"),
        0,
        "changed binding data is dropped"
    );
    assert_eq!(event_count(&fixture, &meta.id.0, "alpha"), 0);
    assert_eq!(
        snapshot_count(&fixture, &meta.id.0, "beta"),
        1,
        "unchanged binding data survives"
    );
    assert_eq!(event_count(&fixture, &meta.id.0, "beta"), 1);
}

#[tokio::test]
async fn update_with_bindings_undone_at_every_failpoint_preserves_prior_body_and_manifest() {
    for point in UPDATE_UNDO_POINTS {
        let context = format!("update-bindings-error-{point:?}");
        let faults = Arc::new(ScriptedFaults::new().fail_once(point));
        let fixture = Fixture::with_faults(&context, faults.clone());
        let meta = fixture.publish_single(OLD).await;
        broker(&fixture)
            .set_bindings(
                &meta.id.0,
                manifest(&[("alpha", "push"), ("beta", "push")]),
                TEST_ORG,
            )
            .await
            .expect("initial manifest");
        seed_producer_data(&fixture, &meta.id.0, &["alpha", "beta"]);

        let result = update_with(
            &fixture,
            &meta,
            html_update(1, NEW),
            manifest(&[("alpha", "other"), ("beta", "push")]),
        )
        .await;
        assert!(faults.all_fired(), "{point:?} was never reached");
        assert!(
            result.is_err(),
            "{point:?}: the armed fault aborts the update"
        );
        let row = fixture.reload(&meta).expect("prior row survives");
        assert_eq!(row.revision, 1, "{point:?}");
        assert_eq!(
            fixture.body_on_disk(&meta).as_deref(),
            Some(OLD),
            "{point:?}"
        );
        assert_eq!(
            stored_manifest(&fixture, &meta.id.0),
            manifest(&[("alpha", "push"), ("beta", "push")]),
            "{point:?}: an undone update must not touch the manifest"
        );
        assert_eq!(
            bindings_row(&fixture, &meta.id.0).unwrap().1,
            0,
            "{point:?}: set_bindings never sets min_revision"
        );
        assert_eq!(
            snapshot_count(&fixture, &meta.id.0, "alpha"),
            1,
            "{point:?}: producer data survives"
        );
        assert_eq!(event_count(&fixture, &meta.id.0, "alpha"), 1);
        assert_eq!(snapshot_count(&fixture, &meta.id.0, "beta"), 1);
        assert_eq!(event_count(&fixture, &meta.id.0, "beta"), 1);
        assert_audit_converges(&fixture, &context).await;
    }
}

#[tokio::test]
async fn update_with_bindings_prune_fault_is_completed_by_recovery() {
    // The prune fault fires before the final transaction: the revision is
    // committed but the manifest is still in the intent, and startup recovery
    // applies it with the committed revision.
    let faults = Arc::new(ScriptedFaults::new().fail_once(FaultPoint::UpdatePrune));
    let fixture = Fixture::with_faults("update-bindings-prune", faults.clone());
    let meta = fixture.publish_single(OLD).await;
    broker(&fixture)
        .set_bindings(
            &meta.id.0,
            manifest(&[("alpha", "push"), ("beta", "push")]),
            TEST_ORG,
        )
        .await
        .expect("initial manifest");
    seed_producer_data(&fixture, &meta.id.0, &["alpha", "beta"]);

    let result = update_with(
        &fixture,
        &meta,
        html_update(1, NEW),
        manifest(&[("alpha", "other"), ("beta", "push")]),
    )
    .await;
    assert!(faults.all_fired());
    assert!(
        result.is_err(),
        "prune fault is reported before the final transaction"
    );
    fixture
        .store
        .audit_storage(true)
        .await
        .expect("startup recovery completes the intent");
    let row = fixture.reload(&meta).expect("committed row survives");
    assert_eq!(row.revision, 2);
    assert_eq!(fixture.body_on_disk(&meta).as_deref(), Some(NEW));
    assert_eq!(
        stored_manifest(&fixture, &meta.id.0),
        manifest(&[("alpha", "other"), ("beta", "push")])
    );
    assert_eq!(bindings_row(&fixture, &meta.id.0).unwrap().1, 2);
    assert_eq!(snapshot_count(&fixture, &meta.id.0, "alpha"), 0);
    assert_eq!(event_count(&fixture, &meta.id.0, "alpha"), 0);
    assert_eq!(snapshot_count(&fixture, &meta.id.0, "beta"), 1);
    assert_eq!(event_count(&fixture, &meta.id.0, "beta"), 1);
    assert_audit_converges(&fixture, "update-bindings-prune").await;
}

#[tokio::test]
async fn update_with_bindings_crashes_repair_to_prior_or_committed_body_and_manifest() {
    // (failpoint, is the new revision committed at the moment of the crash?)
    let cases = [
        (FaultPoint::UpdateStageWrite, false),
        (FaultPoint::UpdateStageFileSync, false),
        (FaultPoint::UpdateStageDirectorySync, false),
        (FaultPoint::UpdateCommit, false),
        (FaultPoint::UpdateCommitTransaction, false),
        (FaultPoint::UpdateSnapshot, true),
        (FaultPoint::UpdateSwap, true),
        (FaultPoint::UpdatePrune, true),
    ];
    for (point, committed) in cases {
        let context = format!("update-bindings-crash-{point:?}");
        let faults = Arc::new(ScriptedFaults::new().crash_once(point));
        let fixture = Fixture::with_faults(&context, faults.clone());
        let meta = fixture.publish_single(OLD).await;
        broker(&fixture)
            .set_bindings(
                &meta.id.0,
                manifest(&[("alpha", "push"), ("beta", "push")]),
                TEST_ORG,
            )
            .await
            .expect("initial manifest");
        seed_producer_data(&fixture, &meta.id.0, &["alpha", "beta"]);

        update_with(
            &fixture,
            &meta,
            html_update(1, NEW),
            manifest(&[("alpha", "other"), ("beta", "push")]),
        )
        .await
        .expect_err("the armed crash aborts the update");
        assert!(
            faults.all_fired(),
            "{context}: the failpoint was never reached"
        );

        fixture
            .store
            .audit_storage(true)
            .await
            .expect("startup audit runs");
        let row = fixture.reload(&meta).unwrap_or_else(|| panic!("{context}"));
        if committed {
            assert_eq!(row.revision, 2, "{context}");
            assert_eq!(
                fixture.body_on_disk(&meta).as_deref(),
                Some(NEW),
                "{context}"
            );
            assert_eq!(
                stored_manifest(&fixture, &meta.id.0),
                manifest(&[("alpha", "other"), ("beta", "push")]),
                "{context}: committed content carries its manifest"
            );
            assert_eq!(
                bindings_row(&fixture, &meta.id.0).unwrap().1,
                2,
                "{context}"
            );
            assert_eq!(
                snapshot_count(&fixture, &meta.id.0, "alpha"),
                0,
                "{context}"
            );
            assert_eq!(event_count(&fixture, &meta.id.0, "alpha"), 0, "{context}");
            assert_eq!(snapshot_count(&fixture, &meta.id.0, "beta"), 1, "{context}");
            assert_eq!(event_count(&fixture, &meta.id.0, "beta"), 1, "{context}");
            assert_eq!(
                bindings_audit(&fixture, &meta.id.0),
                vec![("client-1".to_owned(), "recovered".to_owned())],
                "{context}: recovery audits the manifest under the original actor"
            );
        } else {
            assert_eq!(row.revision, 1, "{context}");
            assert_eq!(
                fixture.body_on_disk(&meta).as_deref(),
                Some(OLD),
                "{context}"
            );
            assert_eq!(
                stored_manifest(&fixture, &meta.id.0),
                manifest(&[("alpha", "push"), ("beta", "push")]),
                "{context}: uncommitted content keeps the prior manifest"
            );
            assert_eq!(
                snapshot_count(&fixture, &meta.id.0, "alpha"),
                1,
                "{context}"
            );
            assert_eq!(event_count(&fixture, &meta.id.0, "alpha"), 1, "{context}");
            assert_eq!(snapshot_count(&fixture, &meta.id.0, "beta"), 1, "{context}");
            assert_eq!(event_count(&fixture, &meta.id.0, "beta"), 1, "{context}");
            assert!(
                bindings_audit(&fixture, &meta.id.0).is_empty(),
                "{context}: an undone crash writes no bindings audit event"
            );
        }
        assert_audit_converges(&fixture, &context).await;
    }
}

#[tokio::test]
async fn update_with_bindings_barriers_recover_to_new_content_and_manifest() {
    for point in [
        FaultPoint::UpdateSwapBarrier,
        FaultPoint::UpdateSnapshotBarrier,
    ] {
        let context = format!("update-bindings-barrier-{point:?}");
        let faults = Arc::new(ScriptedFaults::new().fail_once(point));
        let fixture = Fixture::with_faults(&context, faults.clone());
        let meta = fixture.publish_single(OLD).await;
        broker(&fixture)
            .set_bindings(
                &meta.id.0,
                manifest(&[("alpha", "push"), ("beta", "push")]),
                TEST_ORG,
            )
            .await
            .expect("initial manifest");
        seed_producer_data(&fixture, &meta.id.0, &["alpha", "beta"]);

        update_with(
            &fixture,
            &meta,
            html_update(1, NEW),
            manifest(&[("alpha", "other"), ("beta", "push")]),
        )
        .await
        .expect_err("the post-rename directory barrier fails");
        assert!(faults.all_fired(), "{context}");

        fixture
            .store
            .audit_storage(true)
            .await
            .expect("startup installs the committed staged replacement");
        let row = fixture.reload(&meta).expect("row recovered");
        assert_eq!(row.revision, 2, "{context}");
        assert_eq!(
            fixture.body_on_disk(&meta).as_deref(),
            Some(NEW),
            "{context}"
        );
        assert_eq!(
            stored_manifest(&fixture, &meta.id.0),
            manifest(&[("alpha", "other"), ("beta", "push")]),
            "{context}"
        );
        assert_eq!(
            snapshot_count(&fixture, &meta.id.0, "alpha"),
            0,
            "{context}"
        );
        assert_eq!(event_count(&fixture, &meta.id.0, "alpha"), 0, "{context}");
        assert_eq!(snapshot_count(&fixture, &meta.id.0, "beta"), 1, "{context}");
        assert_eq!(event_count(&fixture, &meta.id.0, "beta"), 1, "{context}");
        assert_audit_converges(&fixture, &context).await;
    }
}

#[tokio::test]
async fn update_compensation_restore_snapshot_failure_recovers_with_manifest() {
    // The swap fails AND moving the snapshot back fails; the committed metadata
    // stays and recovery installs the committed body and manifest.
    let faults = Arc::new(
        ScriptedFaults::new()
            .fail_once(FaultPoint::UpdateSwap)
            .fail_once(FaultPoint::UpdateRestoreSnapshot),
    );
    let fixture = Fixture::with_faults("update-bindings-restore-snapshot", faults.clone());
    let meta = fixture.publish_single(OLD).await;
    broker(&fixture)
        .set_bindings(
            &meta.id.0,
            manifest(&[("alpha", "push"), ("beta", "push")]),
            TEST_ORG,
        )
        .await
        .expect("initial manifest");
    seed_producer_data(&fixture, &meta.id.0, &["alpha", "beta"]);

    update_with(
        &fixture,
        &meta,
        html_update(1, NEW),
        manifest(&[("alpha", "other"), ("beta", "push")]),
    )
    .await
    .expect_err("both the swap and its compensation fail");
    assert!(faults.all_fired());

    fixture
        .store
        .audit_storage(true)
        .await
        .expect("startup audit repairs");
    let row = fixture.reload(&meta).expect("row");
    assert_eq!(row.revision, 2);
    assert_eq!(fixture.body_on_disk(&meta).as_deref(), Some(NEW));
    assert_eq!(
        stored_manifest(&fixture, &meta.id.0),
        manifest(&[("alpha", "other"), ("beta", "push")])
    );
    assert_eq!(snapshot_count(&fixture, &meta.id.0, "alpha"), 0);
    assert_eq!(event_count(&fixture, &meta.id.0, "alpha"), 0);
    assert_eq!(snapshot_count(&fixture, &meta.id.0, "beta"), 1);
    assert_eq!(event_count(&fixture, &meta.id.0, "beta"), 1);
    assert_audit_converges(&fixture, "update-bindings-restore-snapshot").await;
}

#[tokio::test]
async fn update_compensation_metadata_revert_failure_keeps_prior_manifest() {
    // The swap fails, the body is restored, but reverting the metadata fails. The
    // divergence is reported and the manifest is left alone.
    let faults = Arc::new(
        ScriptedFaults::new()
            .fail_once(FaultPoint::UpdateSwap)
            .fail_once(FaultPoint::UpdateRevertMetadata),
    );
    let fixture = Fixture::with_faults("update-bindings-revert-metadata", faults.clone());
    let meta = fixture.publish_single(OLD).await;
    broker(&fixture)
        .set_bindings(
            &meta.id.0,
            manifest(&[("alpha", "push"), ("beta", "push")]),
            TEST_ORG,
        )
        .await
        .expect("initial manifest");
    seed_producer_data(&fixture, &meta.id.0, &["alpha", "beta"]);

    update_with(
        &fixture,
        &meta,
        html_update(1, NEW),
        manifest(&[("alpha", "other"), ("beta", "push")]),
    )
    .await
    .expect_err("the metadata revert fails");
    assert!(faults.all_fired());

    assert_eq!(
        fixture.body_on_disk(&meta).as_deref(),
        Some(OLD),
        "the prior body is restored and served"
    );
    let report = fixture
        .store
        .audit_storage(true)
        .await
        .expect("startup audit runs");
    assert_eq!(
        report.divergent_bodies,
        vec![meta.id.0.clone()],
        "the mismatch is reported, never silently fixed"
    );
    assert_eq!(
        stored_manifest(&fixture, &meta.id.0),
        manifest(&[("alpha", "push"), ("beta", "push")]),
        "a divergent row keeps the prior manifest"
    );
    assert_eq!(snapshot_count(&fixture, &meta.id.0, "alpha"), 1);
    assert_eq!(event_count(&fixture, &meta.id.0, "alpha"), 1);
    assert!(
        bindings_audit(&fixture, &meta.id.0).is_empty(),
        "no bindings audit event for a manifest that never landed"
    );
}

#[tokio::test]
async fn update_with_bindings_title_and_manifest_crash_after_metadata_commit() {
    // A title-only update with a new manifest crashes after the metadata commit.
    // Recovery treats it as a metadata-only intent, its own path.
    let faults = Arc::new(ScriptedFaults::new().crash_once(FaultPoint::UpdateSnapshot));
    let fixture = Fixture::with_faults("update-bindings-title-crash", faults.clone());
    let meta = fixture.publish_single(OLD).await;
    broker(&fixture)
        .set_bindings(
            &meta.id.0,
            manifest(&[("alpha", "push"), ("beta", "push")]),
            TEST_ORG,
        )
        .await
        .expect("initial manifest");
    seed_producer_data(&fixture, &meta.id.0, &["alpha", "beta"]);

    update_with(
        &fixture,
        &meta,
        ArtifactUpdate {
            expected_revision: 1,
            title: Some("Retitled".to_owned()),
            ..ArtifactUpdate::default()
        },
        manifest(&[("alpha", "other"), ("beta", "push")]),
    )
    .await
    .expect_err("the armed crash aborts the update");
    assert!(faults.all_fired());

    fixture
        .store
        .audit_storage(true)
        .await
        .expect("startup completes the metadata-only intent");
    let row = fixture.reload(&meta).expect("row recovered");
    assert_eq!(row.revision, 2);
    assert_eq!(row.title, "Retitled");
    assert_eq!(
        fixture.body_on_disk(&meta).as_deref(),
        Some(OLD),
        "the body never changed"
    );
    assert_eq!(
        stored_manifest(&fixture, &meta.id.0),
        manifest(&[("alpha", "other"), ("beta", "push")])
    );
    assert_eq!(bindings_row(&fixture, &meta.id.0).unwrap().1, 2);
    assert_eq!(snapshot_count(&fixture, &meta.id.0, "alpha"), 0);
    assert_eq!(event_count(&fixture, &meta.id.0, "alpha"), 0);
    assert_eq!(snapshot_count(&fixture, &meta.id.0, "beta"), 1);
    assert_eq!(event_count(&fixture, &meta.id.0, "beta"), 1);
    assert_eq!(
        bindings_audit(&fixture, &meta.id.0),
        vec![("client-1".to_owned(), "recovered".to_owned())]
    );
    assert_audit_converges(&fixture, "update-bindings-title-crash").await;
}

#[tokio::test]
async fn update_with_bindings_without_content_change_applies_manifest_without_new_revision() {
    let fixture = Fixture::new("update-bindings-noop-content");
    let meta = fixture.publish_single(OLD).await;
    let result = update_with(
        &fixture,
        &meta,
        ArtifactUpdate {
            expected_revision: 1,
            ..ArtifactUpdate::default()
        },
        manifest(&[("live", "push")]),
    )
    .await
    .expect("manifest-only update");
    assert_eq!(
        result.meta.revision, 1,
        "no new revision for a manifest-only change"
    );
    assert!(!result.changed);
    assert!(result.bindings_changed);
    assert_eq!(
        stored_manifest(&fixture, &meta.id.0),
        manifest(&[("live", "push")])
    );
    assert_eq!(bindings_row(&fixture, &meta.id.0).unwrap().1, 1);
    assert_eq!(fixture.body_on_disk(&meta).as_deref(), Some(OLD));
}

#[tokio::test]
async fn update_with_bindings_with_no_change_writes_nothing() {
    let fixture = Fixture::new("update-bindings-noop-all");
    let meta = fixture.publish_single(OLD).await;
    broker(&fixture)
        .set_bindings(&meta.id.0, manifest(&[("live", "push")]), TEST_ORG)
        .await
        .expect("initial manifest");
    let before = bindings_audit(&fixture, &meta.id.0);
    let result = update_with(
        &fixture,
        &meta,
        ArtifactUpdate {
            expected_revision: 1,
            ..ArtifactUpdate::default()
        },
        manifest(&[("live", "push")]),
    )
    .await
    .expect("identical update");
    assert!(!result.changed && !result.bindings_changed);
    assert_eq!(
        bindings_audit(&fixture, &meta.id.0),
        before,
        "nothing changed, so nothing is audited"
    );
    assert_eq!(bindings_row(&fixture, &meta.id.0).unwrap().1, 0);
}

#[tokio::test]
async fn update_with_bindings_unchanged_manifest_keeps_producer_data_and_min_revision() {
    let fixture = Fixture::new("update-bindings-unchanged-manifest");
    let meta = fixture.publish_single(OLD).await;
    broker(&fixture)
        .set_bindings_audited(
            &meta.id.0,
            manifest(&[("live", "push")]),
            TEST_ORG,
            mutation_audit(),
        )
        .await
        .expect("initial manifest");
    seed_producer_data(&fixture, &meta.id.0, &["live"]);
    let result = update_with(
        &fixture,
        &meta,
        html_update(1, NEW),
        manifest(&[("live", "push")]),
    )
    .await
    .expect("content-only update");
    assert_eq!(result.meta.revision, 2);
    assert!(!result.bindings_changed);
    assert_eq!(snapshot_count(&fixture, &meta.id.0, "live"), 1);
    assert_eq!(event_count(&fixture, &meta.id.0, "live"), 1);
    assert_eq!(
        bindings_row(&fixture, &meta.id.0).unwrap().1,
        0,
        "an unchanged manifest leaves min_revision alone"
    );
    assert_eq!(
        bindings_audit(&fixture, &meta.id.0).len(),
        1,
        "no second bindings event"
    );
}

#[tokio::test]
async fn set_data_bindings_with_unchanged_manifest_still_audits() {
    // Manifest-only writes keep their historical behaviour: the row is written
    // and audited even when the manifest is unchanged.
    let fixture = Fixture::new("set-bindings-unchanged");
    let meta = fixture.publish_single(OLD).await;
    let broker = broker(&fixture);
    broker
        .set_bindings_audited(
            &meta.id.0,
            manifest(&[("live", "push")]),
            TEST_ORG,
            mutation_audit(),
        )
        .await
        .expect("first write");
    broker
        .set_bindings_audited(
            &meta.id.0,
            manifest(&[("live", "push")]),
            TEST_ORG,
            mutation_audit(),
        )
        .await
        .expect("identical second write");
    assert_eq!(
        bindings_audit(&fixture, &meta.id.0).len(),
        2,
        "each manifest-only write audits, changed or not"
    );
    assert_eq!(bindings_row(&fixture, &meta.id.0).unwrap().1, 0);
}

#[tokio::test]
async fn publish_with_bindings_for_another_org_conflicts_and_writes_nothing() {
    let fixture = Fixture::new("publish-bindings-wrong-org");
    fixture.create_org(GLOBEX);
    let prepared = broker(&fixture)
        .prepare_bindings(GLOBEX, manifest(&[("live", "globex-push")]))
        .await
        .expect("prepare bindings for globex");
    let error = fixture
        .store
        .publish_with_bindings(
            publish_request(ArtifactContent::SingleHtml(OLD.to_owned())),
            mutation_audit(),
            prepared,
        )
        .await
        .expect_err("manifest org differs from the target org");
    assert_eq!(error, AppError::Conflict("conflict".to_owned()));
    assert_eq!(fixture.count("SELECT COUNT(*) FROM artifacts"), 0);
    assert_eq!(
        fixture.count("SELECT COUNT(*) FROM artifact_data_bindings"),
        0
    );
}

#[tokio::test]
async fn update_with_bindings_after_org_move_conflicts_and_changes_nothing() {
    let fixture = Fixture::new("update-bindings-org-moved");
    fixture.create_org(GLOBEX);
    let meta = fixture.publish_single(OLD).await;
    fixture
        .store
        .move_to_org_for(&meta, GLOBEX, None, mutation_audit())
        .await
        .expect("move the artifact to globex");
    // The manifest was prepared against the old org's sources; the artifact has
    // moved, so the prepared org no longer matches its current org.
    let prepared = broker(&fixture)
        .prepare_bindings(TEST_ORG, manifest(&[("live", "push")]))
        .await
        .expect("prepare bindings for the old org");
    let error = fixture
        .store
        .update_for_with_bindings(&meta, html_update(1, NEW), mutation_audit(), Some(prepared))
        .await
        .expect_err("manifest org no longer matches the artifact");
    assert_eq!(error, AppError::Conflict("conflict".to_owned()));
    assert_eq!(fixture.reload(&meta).unwrap().revision, 1);
    assert_eq!(fixture.body_on_disk(&meta).as_deref(), Some(OLD));
    assert_eq!(
        fixture.count("SELECT COUNT(*) FROM artifact_data_bindings"),
        0
    );
}

#[tokio::test]
async fn update_with_bindings_for_deleted_artifact_is_not_found() {
    let fixture = Fixture::new("update-bindings-deleted");
    let meta = fixture.publish_single(OLD).await;
    let prepared = broker(&fixture)
        .prepare_bindings(TEST_ORG, manifest(&[("live", "push")]))
        .await
        .expect("prepare bindings");
    fixture
        .store
        .delete_for(&meta, mutation_audit())
        .await
        .expect("delete the artifact");
    let error = fixture
        .store
        .update_for_with_bindings(&meta, html_update(1, NEW), mutation_audit(), Some(prepared))
        .await
        .expect_err("deleted artifact");
    assert!(matches!(error, AppError::NotFound(_)), "{error:?}");
    assert_eq!(
        fixture.count("SELECT COUNT(*) FROM artifact_data_bindings"),
        0
    );
}

#[tokio::test]
async fn duplicate_update_call_applies_the_manifest_once() {
    let fixture = Fixture::new("update-bindings-duplicate");
    let meta = fixture.publish_single(OLD).await;
    update_with(
        &fixture,
        &meta,
        html_update(1, NEW),
        manifest(&[("live", "push")]),
    )
    .await
    .expect("first call");
    let error = update_with(
        &fixture,
        &meta,
        html_update(1, NEW),
        manifest(&[("live", "push")]),
    )
    .await
    .expect_err("same call sent twice conflicts on the stale revision");
    assert_eq!(error, AppError::Conflict("conflict".to_owned()));
    assert_eq!(
        bindings_audit(&fixture, &meta.id.0).len(),
        1,
        "manifest applied exactly once"
    );
}

/// Parks once at a failpoint inside the lifecycle gate, then lets the call run.
#[derive(Debug)]
struct ParkFault {
    point: FaultPoint,
    armed: AtomicBool,
    entered: Arc<Barrier>,
    release: Arc<Barrier>,
}

impl ParkFault {
    fn new(point: FaultPoint) -> Self {
        Self {
            point,
            armed: AtomicBool::new(false),
            entered: Arc::new(Barrier::new(2)),
            release: Arc::new(Barrier::new(2)),
        }
    }

    fn arm(&self) {
        self.armed.store(true, Ordering::Release);
    }
}

impl FaultInjector for ParkFault {
    fn check(&self, point: FaultPoint) -> Result<(), InjectedFault> {
        if point == self.point && self.armed.swap(false, Ordering::AcqRel) {
            self.entered.wait();
            self.release.wait();
        }
        Ok(())
    }
}

async fn wait_for_parked(barrier: Arc<Barrier>) {
    tokio::task::spawn_blocking(move || barrier.wait())
        .await
        .expect("the parked call reached its failpoint");
}

async fn release_park(barrier: Arc<Barrier>) {
    tokio::task::spawn_blocking(move || barrier.wait())
        .await
        .expect("released the parked call");
}

#[tokio::test]
async fn aborted_update_with_bindings_keeps_the_write_lock_until_it_finishes() {
    // The guard is owned and moved into the blocking closure, so dropping the
    // caller's future does not release the broker write lock while the update
    // is still running. A producer write for a binding the update changes must
    // wait until the new manifest is installed.
    let blocker = Arc::new(ParkFault::new(FaultPoint::UpdateCommit));
    let fixture = Fixture::with_custom_injector("bindings-abort-update", blocker.clone());
    let meta = fixture.publish_single(OLD).await;
    let shared_broker = broker(&fixture);
    shared_broker
        .set_bindings(
            &meta.id.0,
            manifest(&[("alpha", "push"), ("beta", "push")]),
            TEST_ORG,
        )
        .await
        .expect("initial manifest");
    seed_producer_data(&fixture, &meta.id.0, &["alpha", "beta"]);

    blocker.arm();
    let updating_store = fixture.store.clone();
    let updating_meta = meta.clone();
    let updating_broker = shared_broker.clone();
    let update = tokio::spawn(async move {
        let prepared = updating_broker
            .prepare_bindings(TEST_ORG, manifest(&[("alpha", "other"), ("beta", "push")]))
            .await
            .expect("prepare bindings");
        updating_store
            .update_for_with_bindings(
                &updating_meta,
                html_update(1, NEW),
                mutation_audit(),
                Some(prepared),
            )
            .await
    });
    wait_for_parked(blocker.entered.clone()).await;

    update.abort();
    let outcome = update.await.expect_err("the update task was cancelled");
    assert!(outcome.is_cancelled(), "the task reports cancellation");

    // Release before any assertion that could hang: the update is still parked.
    let appending_broker = shared_broker.clone();
    let artifact_id = meta.id.0.clone();
    let appending = tokio::spawn(async move {
        appending_broker
            .append_events(
                &artifact_id,
                "alpha",
                "events",
                vec![Event {
                    id: "after-abort".to_owned(),
                    event: "status".to_owned(),
                    data: serde_json::json!({}),
                }],
            )
            .await
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    let waited = !appending.is_finished();
    release_park(blocker.release.clone()).await;
    appending
        .await
        .expect("append task")
        .expect("append completes");

    assert!(
        waited,
        "producer write waited for the aborted update's lock"
    );
    // The blocking closure finished after the release, installing the new
    // manifest; the event landed under the new definition, never the old one.
    assert_eq!(snapshot_count(&fixture, &meta.id.0, "alpha"), 0);
    assert_eq!(event_count(&fixture, &meta.id.0, "alpha"), 1);
    assert_eq!(snapshot_count(&fixture, &meta.id.0, "beta"), 1);
    assert_eq!(event_count(&fixture, &meta.id.0, "beta"), 1);
    assert_eq!(
        stored_manifest(&fixture, &meta.id.0),
        manifest(&[("alpha", "other"), ("beta", "push")])
    );
    assert_eq!(fixture.reload(&meta).unwrap().revision, 2);
}

#[tokio::test]
async fn publication_with_bindings_waiting_on_gate_holds_no_pooled_connection() {
    // An update without bindings is parked inside the write gate holding one
    // pooled connection. A publication with bindings is prepared first, then
    // waits for the gate while the test holds the other POOL_MAX_SIZE - 1
    // connections for longer than the checkout timeout. If the publication took
    // a connection before the gate, its checkout would time out and it would
    // fail — it must not.
    let blocker = Arc::new(ParkFault::new(FaultPoint::UpdateCommit));
    let fixture = Fixture::with_custom_injector("bindings-gate-no-connection", blocker.clone());
    let meta = fixture.publish_single(OLD).await;

    blocker.arm();
    let updating_store = fixture.store.clone();
    let updating_meta = meta.clone();
    let update = tokio::spawn(async move {
        updating_store
            .update_for(&updating_meta, html_update(1, NEW), mutation_audit())
            .await
    });
    wait_for_parked(blocker.entered.clone()).await;

    // Prepare before exhausting the pool: preparation itself reads source
    // configs through a transient connection.
    let prepared = broker(&fixture)
        .prepare_bindings(TEST_ORG, manifest(&[("live", "push")]))
        .await
        .expect("prepare bindings");

    // Hold every spare connection from a blocking task, so the async runtime
    // stays free to run the publication.
    let held = Arc::new(Barrier::new(2));
    let release_held = Arc::new(Barrier::new(2));
    let holder_pool = fixture.pool.clone();
    let holder_held = held.clone();
    let holder_release = release_held.clone();
    let holder = tokio::task::spawn_blocking(move || {
        let mut connections = Vec::new();
        for _ in 0..db::POOL_MAX_SIZE - 1 {
            connections.push(db::checkout(&holder_pool).expect("hold a pooled connection"));
        }
        holder_held.wait();
        holder_release.wait();
        drop(connections);
    });
    tokio::task::spawn_blocking(move || held.wait())
        .await
        .expect("all spare connections are held");

    let publishing_store = fixture.store.clone();
    let publish = tokio::spawn(async move {
        publishing_store
            .publish_with_bindings(
                publish_request(ArtifactContent::SingleHtml(OLD.to_owned())),
                mutation_audit(),
                prepared,
            )
            .await
    });

    // Record, do not assert, inside the window: a failed assertion with the
    // update still parked would hang the runtime instead of failing.
    let mut finished_during_window = false;
    let started = Instant::now();
    while started.elapsed() < db::POOL_CHECKOUT_TIMEOUT + Duration::from_secs(1) {
        if publish.is_finished() {
            finished_during_window = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    // Release everything before any assertion.
    tokio::task::spawn_blocking(move || release_held.wait())
        .await
        .expect("release the held connections");
    holder.await.expect("holder task");
    release_park(blocker.release.clone()).await;
    update
        .await
        .expect("update task")
        .expect("update completes");
    let published = publish
        .await
        .expect("publish task")
        .expect("publish completes");

    assert!(
        !finished_during_window,
        "publication must not fail on checkout while every spare connection is held"
    );
    assert_eq!(
        stored_manifest(&fixture, &published.meta.id.0),
        manifest(&[("live", "push")])
    );
}

#[tokio::test]
async fn set_data_bindings_waits_for_a_running_publication_with_bindings() {
    // The publication holds the broker write lock from preparation until its final
    // transaction commits, so a manifest-only write cannot interleave between the
    // content commit and the manifest application.
    let blocker = Arc::new(ParkFault::new(FaultPoint::UpdateStageWrite));
    let fixture = Fixture::with_custom_injector("bindings-wait-publication", blocker.clone());
    let meta = fixture.publish_single(OLD).await;
    // One broker instance: the write lock is shared only through clones.
    let shared_broker = broker(&fixture);

    blocker.arm();
    let updating_store = fixture.store.clone();
    let updating_meta = meta.clone();
    let updating_broker = shared_broker.clone();
    let update = tokio::spawn(async move {
        let prepared = updating_broker
            .prepare_bindings(TEST_ORG, manifest(&[("live", "push")]))
            .await
            .expect("prepare bindings");
        updating_store
            .update_for_with_bindings(
                &updating_meta,
                html_update(1, NEW),
                mutation_audit(),
                Some(prepared),
            )
            .await
    });
    wait_for_parked(blocker.entered.clone()).await;

    let writing_broker = shared_broker;
    let artifact_id = meta.id.0.clone();
    let writer = tokio::spawn(async move {
        writing_broker
            .set_bindings(&artifact_id, manifest(&[("live", "other")]), TEST_ORG)
            .await
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    let writer_waited = !writer.is_finished();

    release_park(blocker.release.clone()).await;
    update
        .await
        .expect("update task")
        .expect("update completes");
    writer
        .await
        .expect("writer task")
        .expect("set_data_bindings completes after the publication");

    assert!(writer_waited, "set_data_bindings waits for the publication");
    let (stored, min_revision) = bindings_row(&fixture, &meta.id.0).expect("final manifest");
    assert_eq!(
        serde_json::from_str::<BindingManifest>(&stored).unwrap(),
        manifest(&[("live", "other")]),
        "the waiting manifest-only write lands after the publication"
    );
    assert_eq!(
        min_revision, 2,
        "the publication set min_revision; set_bindings never changes it"
    );
}
