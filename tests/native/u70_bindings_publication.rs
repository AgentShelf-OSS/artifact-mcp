//! ADR-0029 part 1: a publication or update carrying a binding manifest installs the
//! content and the manifest in one transaction — or neither. Every production
//! failpoint is exercised in both flavours (in-process compensation and crash
//! followed by startup reconciliation), and the binding/manifest assertions use the
//! same loop as the content-only crash matrix.

use artifact_mcp::artifacts::lifecycle::testing::RawLifecycleTestExt;
use artifact_mcp::artifacts::lifecycle::{
    FaultInjector, FaultPoint, InjectedFault, ScriptedFaults,
};
use artifact_mcp::data::{Binding, BindingManifest, DataBroker};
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

use crate::u08_support::{
    Fixture, TEST_AUDIT_KEY, TEST_ORG, html_update, mutation_audit, publish_request, sha256_hex,
};

const OLD: &str = "<p>OLD</p>";
const NEW: &str = "<p>NEW-and-longer</p>";
const GLOBEX: &str = "globex";

const PUBLISH_POINTS: [FaultPoint; 6] = [
    FaultPoint::PublishStageWrite,
    FaultPoint::PublishStageFileSync,
    FaultPoint::PublishStageDirectorySync,
    FaultPoint::PublishInsert,
    FaultPoint::PublishRename,
    FaultPoint::PublishComplete,
];

const UPDATE_POINTS: [FaultPoint; 8] = [
    FaultPoint::UpdateStageWrite,
    FaultPoint::UpdateStageFileSync,
    FaultPoint::UpdateStageDirectorySync,
    FaultPoint::UpdateCommit,
    FaultPoint::UpdateCommitTransaction,
    FaultPoint::UpdateSnapshot,
    FaultPoint::UpdateSwap,
    FaultPoint::UpdatePrune,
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
    broker_for_pool(fixture.pool.clone())
}

fn broker_for_pool(pool: artifact_mcp::persistence::db::DbPool) -> DataBroker {
    DataBroker::from_json(&config())
        .expect("broker config")
        .with_pool(pool)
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

fn audit_count(fixture: &Fixture, artifact_id: &str) -> i64 {
    let conn = db::checkout(&fixture.pool).expect("checkout");
    conn.query_row(
        "SELECT COUNT(*) FROM security_audit_events WHERE operation = 'data_bindings.update' AND target_id = ?1",
        params![artifact_id],
        |row| row.get(0),
    )
    .expect("count bindings audit events")
}

fn seed_snapshot(fixture: &Fixture, artifact_id: &str, binding: &str, key: &str) {
    let conn = db::checkout(&fixture.pool).expect("checkout");
    conn.execute(
        "INSERT INTO artifact_data_snapshots (artifact_id, binding, key, value, revision, updated_at) VALUES (?1, ?2, ?3, 'v', 1, '2026-01-01')",
        params![artifact_id, binding, key],
        )
        .expect("seed snapshot");
}

fn seed_event(fixture: &Fixture, artifact_id: &str, binding: &str, key: &str) {
    let conn = db::checkout(&fixture.pool).expect("checkout");
    conn.execute(
        "INSERT INTO artifact_data_events (artifact_id, binding, subscription, event_id, event_name, data, created_at) VALUES (?1, ?2, 'events', ?3, 'status', '{}', '2026-01-01')",
        params![artifact_id, binding, key],
        )
        .expect("seed event");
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
    let broker = broker(fixture);
    let prepared = broker
        .prepare_bindings(TEST_ORG, manifest)
        .await
        .expect("prepare bindings");
    let audit = mutation_audit();
    fixture
        .store
        .publish_for_with_bindings(
            publish_request(ArtifactContent::SingleHtml(html.to_owned())),
            audit,
            Some(prepared),
        )
        .await
}

/// Update with bindings through the production port, preparing the manifest first.
async fn update_with(
    fixture: &Fixture,
    meta: &artifact_mcp::model::ArtifactMeta,
    update: ArtifactUpdate,
    manifest: BindingManifest,
) -> Result<artifact_mcp::model::UpdateArtifactResult, AppError> {
    let broker = broker(fixture);
    let prepared = broker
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
    let (stored, min_revision) = bindings_row(&fixture, &published.meta.id.0)
        .expect("manifest row present with the content");
    assert_eq!(
        serde_json::from_str::<BindingManifest>(&stored).unwrap(),
        manifest(&[("live", "push")])
    );
    assert_eq!(min_revision, 1);
    assert_eq!(audit_count(&fixture, &published.meta.id.0), 1);
    assert_eq!(fixture.body_on_disk(&published.meta).as_deref(), Some(OLD));
}

#[tokio::test]
async fn publish_with_bindings_undone_at_every_failpoint_leaves_no_manifest() {
    for point in PUBLISH_POINTS {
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
            let id = fixture.scalar::<String>("SELECT id FROM artifacts");
            let meta = reload_by_id(&fixture, &id).expect("artifact survives");
            assert_eq!(fixture.body_on_disk(&meta).as_deref(), Some(OLD));
            let (_, min_revision) = bindings_row(&fixture, &meta.id.0)
                .unwrap_or_else(|| panic!("{context}: committed content without its manifest"));
            assert_eq!(min_revision, 1, "{context}");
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

fn reload_by_id(fixture: &Fixture, id: &str) -> Option<artifact_mcp::model::ArtifactMeta> {
    let conn = db::checkout(&fixture.pool).expect("checkout");
    conn.query_row(
        "SELECT id, client_id, org, title, description, bytes, created_at, updated_at, uploader_label, owner_email, is_bundle, entry, revision, category, hidden, body_sha256, artifact_key, starter_slug, archived_at FROM artifacts WHERE id = ?1",
        params![id],
        |row| {
            Ok(artifact_mcp::model::ArtifactMeta {
                id: artifact_mcp::model::ArtifactId(row.get(0)?),
                client_id: artifact_mcp::model::ClientId(row.get(1)?),
                org: artifact_mcp::model::OrgId(row.get(2)?),
                title: row.get(3)?,
                description: row.get(4)?,
                bytes: row.get::<_, i64>(5)?.unsigned_abs(),
                created_at: artifact_mcp::model::Timestamp(row.get(6)?),
                updated_at: artifact_mcp::model::Timestamp(row.get(7)?),
                uploader_label: row.get(8)?,
                owner_email: row.get(9)?,
                is_bundle: row.get::<_, i64>(10)? != 0,
                entry: row.get(11)?,
                revision: row.get::<_, i64>(12)?.unsigned_abs(),
                category: row.get(13)?,
                hidden: row.get::<_, i64>(14)? != 0,
                body_sha256: row.get(15)?,
                artifact_key: row.get(16)?,
                starter_slug: row.get(17)?,
                archived_at: row.get::<_, Option<String>>(18)?.map(artifact_mcp::model::Timestamp),
            })
        },
    )
    .ok()
}

#[tokio::test]
async fn update_with_bindings_changes_one_binding_and_preserves_unchanged_producer_data() {
    let fixture = Fixture::new("update-bindings-happy");
    let meta = fixture.publish_single(OLD).await;
    let broker = broker(&fixture);
    broker
        .set_bindings(
            &meta.id.0,
            manifest(&[("alpha", "push"), ("beta", "push")]),
            TEST_ORG,
        )
        .await
        .expect("initial manifest");
    seed_snapshot(&fixture, &meta.id.0, "alpha", "status");
    seed_event(&fixture, &meta.id.0, "alpha", "status");
    seed_snapshot(&fixture, &meta.id.0, "beta", "status");
    seed_event(&fixture, &meta.id.0, "beta", "status");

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
    let (stored, min_revision) = bindings_row(&fixture, &meta.id.0).expect("manifest updated");
    assert_eq!(
        serde_json::from_str::<BindingManifest>(&stored).unwrap(),
        manifest(&[("alpha", "other"), ("beta", "push")])
    );
    assert_eq!(min_revision, 2);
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
    for point in UPDATE_POINTS {
        let context = format!("update-bindings-error-{point:?}");
        let faults = Arc::new(ScriptedFaults::new().fail_once(point));
        let fixture = Fixture::with_faults(&context, faults.clone());
        let meta = fixture.publish_single(OLD).await;
        broker(&fixture)
            .set_bindings(&meta.id.0, manifest(&[("live", "push")]), TEST_ORG)
            .await
            .expect("initial manifest");
        seed_snapshot(&fixture, &meta.id.0, "live", "status");

        let result = update_with(
            &fixture,
            &meta,
            html_update(1, NEW),
            manifest(&[("live", "other")]),
        )
        .await;
        assert!(faults.all_fired(), "{point:?} was never reached");
        // Pruning history is best effort: a fault there leaves a fully committed
        // update (see `a_fault_after_the_swap_leaves_a_fully_committed_update`).
        // Every earlier failpoint undoes the update and its manifest together.
        if point == FaultPoint::UpdatePrune {
            // The prune fault fires before the final transaction, so the call
            // reports it with the revision committed but the manifest still in
            // the intent; startup recovery applies the manifest with the
            // committed revision.
            assert!(
                result.is_err(),
                "{point:?}: prune fault is reported before the final transaction"
            );
            fixture
                .store
                .audit_storage(true)
                .await
                .expect("startup recovery completes the intent");
            let row = fixture.reload(&meta).expect("committed row survives");
            assert_eq!(row.revision, 2, "{point:?}");
            assert_eq!(
                fixture.body_on_disk(&meta).as_deref(),
                Some(NEW),
                "{point:?}"
            );
            let (stored, min_revision) =
                bindings_row(&fixture, &meta.id.0).expect("committed manifest");
            assert_eq!(
                serde_json::from_str::<BindingManifest>(&stored).unwrap(),
                manifest(&[("live", "other")]),
                "{point:?}"
            );
            assert_eq!(min_revision, 2, "{point:?}");
            assert_eq!(
                snapshot_count(&fixture, &meta.id.0, "live"),
                0,
                "{point:?}: changed binding data dropped"
            );
            assert_audit_converges(&fixture, &context).await;
            continue;
        }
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
        let (stored, min_revision) =
            bindings_row(&fixture, &meta.id.0).expect("prior manifest survives");
        assert_eq!(
            serde_json::from_str::<BindingManifest>(&stored).unwrap(),
            manifest(&[("live", "push")]),
            "{point:?}: an undone update must not touch the manifest"
        );
        assert_eq!(
            min_revision, 0,
            "{point:?}: set_bindings never sets min_revision"
        );
        assert_eq!(
            snapshot_count(&fixture, &meta.id.0, "live"),
            1,
            "{point:?}: producer data survives"
        );
        assert_audit_converges(&fixture, &context).await;
    }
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
            .set_bindings(&meta.id.0, manifest(&[("live", "push")]), TEST_ORG)
            .await
            .expect("initial manifest");
        seed_snapshot(&fixture, &meta.id.0, "live", "status");

        update_with(
            &fixture,
            &meta,
            html_update(1, NEW),
            manifest(&[("live", "other")]),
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
        let (stored, min_revision) = bindings_row(&fixture, &meta.id.0).expect("manifest present");
        let stored_manifest = serde_json::from_str::<BindingManifest>(&stored).unwrap();
        if committed {
            assert_eq!(row.revision, 2, "{context}");
            assert_eq!(
                fixture.body_on_disk(&meta).as_deref(),
                Some(NEW),
                "{context}"
            );
            assert_eq!(
                stored_manifest,
                manifest(&[("live", "other")]),
                "{context}: committed content carries its manifest"
            );
            assert_eq!(min_revision, 2, "{context}");
            assert_eq!(
                snapshot_count(&fixture, &meta.id.0, "live"),
                0,
                "{context}: changed binding data dropped"
            );
        } else {
            assert_eq!(row.revision, 1, "{context}");
            assert_eq!(
                fixture.body_on_disk(&meta).as_deref(),
                Some(OLD),
                "{context}"
            );
            assert_eq!(
                stored_manifest,
                manifest(&[("live", "push")]),
                "{context}: uncommitted content keeps the prior manifest"
            );
            assert_eq!(
                snapshot_count(&fixture, &meta.id.0, "live"),
                1,
                "{context}: producer data survives"
            );
        }
        assert_audit_converges(&fixture, &context).await;
    }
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
    let (_, min_revision) = bindings_row(&fixture, &meta.id.0).expect("manifest applied");
    assert_eq!(min_revision, 1);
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
    let before = audit_count(&fixture, &meta.id.0);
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
        audit_count(&fixture, &meta.id.0),
        before,
        "nothing changed, so nothing is audited"
    );
    let (_, min_revision) = bindings_row(&fixture, &meta.id.0).unwrap();
    assert_eq!(min_revision, 0);
}

#[tokio::test]
async fn publish_with_bindings_for_another_org_conflicts_and_writes_nothing() {
    let fixture = Fixture::new("publish-bindings-wrong-org");
    fixture.create_org(GLOBEX);
    let broker = broker(&fixture);
    let prepared = broker
        .prepare_bindings(GLOBEX, manifest(&[("live", "globex-push")]))
        .await
        .expect("prepare bindings for globex");
    let error = fixture
        .store
        .publish_for_with_bindings(
            publish_request(ArtifactContent::SingleHtml(OLD.to_owned())),
            mutation_audit(),
            Some(prepared),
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
    // The prepared manifest is for globex (its source lives there), but the caller's
    // prepared org must match the artifact's *current* org — it does. Use a manifest
    // prepared against the old org's sources instead: that is the mismatch.
    let broker = broker(&fixture);
    let prepared = broker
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
    let broker = broker(&fixture);
    let prepared = broker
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
        audit_count(&fixture, &meta.id.0),
        1,
        "manifest applied exactly once"
    );
}

#[derive(Debug)]
struct BlockingUpdateFault {
    armed: AtomicBool,
    entered: Arc<Barrier>,
    release: Arc<Barrier>,
}

impl BlockingUpdateFault {
    fn new() -> Self {
        Self {
            armed: AtomicBool::new(false),
            entered: Arc::new(Barrier::new(2)),
            release: Arc::new(Barrier::new(2)),
        }
    }

    fn arm(&self) {
        self.armed.store(true, Ordering::Release);
    }
}

impl FaultInjector for BlockingUpdateFault {
    fn check(&self, point: FaultPoint) -> Result<(), InjectedFault> {
        if point == FaultPoint::UpdateStageWrite && self.armed.swap(false, Ordering::AcqRel) {
            self.entered.wait();
            self.release.wait();
        }
        Ok(())
    }
}

#[tokio::test]
async fn set_data_bindings_waits_for_a_running_publication_with_bindings() {
    // The publication holds the broker write lock from preparation until its final
    // transaction commits, so a manifest-only write cannot interleave between the
    // content commit and the manifest application.
    let blocker = Arc::new(BlockingUpdateFault::new());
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
    let entered = blocker.entered.clone();
    tokio::task::spawn_blocking(move || entered.wait())
        .await
        .expect("the update holds the write gate");

    let writing_broker = shared_broker;
    let artifact_id = meta.id.0.clone();
    let writer = tokio::spawn(async move {
        writing_broker
            .set_bindings(&artifact_id, manifest(&[("live", "other")]), TEST_ORG)
            .await
    });
    // The writer cannot finish while the publication is parked, and the waiting
    // writer holds no pooled connection.
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let writer_waited = !writer.is_finished();
    let unrelated = db::interact(&fixture.pool, |conn| {
        conn.query_row("SELECT COUNT(*) FROM artifacts", [], |row| {
            row.get::<_, i64>(0)
        })
        .map_err(|_| AppError::Internal)
    })
    .await;

    let release = blocker.release.clone();
    tokio::task::spawn_blocking(move || release.wait())
        .await
        .expect("release the update");
    update
        .await
        .expect("update task")
        .expect("update completes");
    writer
        .await
        .expect("writer task")
        .expect("set_data_bindings completes after the publication");

    assert!(writer_waited, "set_data_bindings waits for the publication");
    assert_eq!(
        unrelated,
        Ok(1),
        "a waiting manifest writer holds no pooled connection"
    );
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
