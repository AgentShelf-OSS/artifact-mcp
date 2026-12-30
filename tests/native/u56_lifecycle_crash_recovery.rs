//! PBI-056 Stage C: lifecycle/outbox crash and rollback proofs.
//!
//! These tests deliberately use U08's production failpoint harness.  The filesystem mutation
//! and its SQLite intent/outbox rows therefore follow the exact production ordering; we only
//! inspect durable state between the interrupted request and startup reconciliation.

use artifact_mcp::artifacts::lifecycle::testing::RawLifecycleTestExt;
use std::sync::Arc;

use artifact_mcp::{
    artifacts::lifecycle::{ArtifactStore, FaultPoint, ScriptedFaults},
    config::{SequentialIdSource, StorageLimits},
    error::AppError,
    model::{ArtifactContent, ArtifactUpdate},
    persistence::outbox::{self, EnqueueDelivery},
    ports::ArtifactService as _,
};
use rusqlite::params;

use crate::u08_support::{Fixture, TEST_AUDIT_KEY, html_update, mutation_audit, publish_request};

const OLD: &str = "<h1>old</h1>";
const NEW: &str = "<h1>new</h1>";
const THIRD: &str = "<h1>third</h1>";

fn subscribe(fixture: &Fixture, id: &str) {
    let conn = artifact_mcp::persistence::db::checkout(&fixture.pool).expect("checkout");
    conn.execute(
        "INSERT INTO org_webhooks (id, org, url, events, created_at) \
         VALUES (?1, 'acme', 'https://discord.com/api/webhooks/123/token', \
                 'published,updated,restored,deleted', '2026-07-30 00:00:00')",
        params![id],
    )
    .expect("subscriber");
}

fn faulted_store(fixture: &Fixture, faults: Arc<ScriptedFaults>) -> ArtifactStore {
    ArtifactStore::with_faults_for_test(
        fixture.pool.clone(),
        fixture.artifact_dir.clone(),
        StorageLimits::default(),
        Arc::new(SequentialIdSource::default()),
        faults,
        TEST_AUDIT_KEY,
    )
}

fn delivery_state(fixture: &Fixture, event_type: &str) -> (String, Option<String>) {
    let conn = artifact_mcp::persistence::db::checkout(&fixture.pool).expect("checkout");
    conn.query_row(
        "SELECT state, durability_intent_id FROM provider_delivery_outbox \
         WHERE event_type = ?1",
        [event_type],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
    .expect("delivery row")
}

fn assert_blocked_and_unclaimable(fixture: &Fixture, event_type: &str) {
    let (state, intent) = delivery_state(fixture, event_type);
    assert_eq!(
        state, "blocked",
        "{event_type} delivery stays durability-gated"
    );
    assert!(
        intent.is_some(),
        "{event_type} row keeps its intent binding"
    );

    let mut conn = artifact_mcp::persistence::db::checkout(&fixture.pool).expect("checkout");
    assert!(
        outbox::claim_next(&mut conn, "crash-proof", "lease", 1_800_000_000_000)
            .expect("claim scan")
            .is_none(),
        "a blocked {event_type} row is never sent before reconciliation"
    );
}

async fn assert_released_once(fixture: &Fixture, event_type: &str) {
    fixture
        .store
        .audit_storage(true)
        .await
        .expect("startup reconciliation");
    assert_eq!(
        delivery_state(fixture, event_type),
        ("ready".to_owned(), None)
    );
    assert_eq!(
        fixture.count(&format!(
            "SELECT COUNT(*) FROM provider_delivery_outbox WHERE event_type = '{event_type}'"
        )),
        1,
        "reconciliation releases the one event that the mutation committed"
    );
    assert_eq!(
        fixture.count("SELECT COUNT(*) FROM artifact_durability_intents"),
        0
    );

    fixture
        .store
        .audit_storage(true)
        .await
        .expect("idempotent restart reconciliation");
    assert_eq!(
        fixture.count(&format!(
            "SELECT COUNT(*) FROM provider_delivery_outbox WHERE event_type = '{event_type}'"
        )),
        1,
        "a second startup never creates a duplicate {event_type} event"
    );
}

#[tokio::test]
async fn publish_crash_holds_delivery_until_startup_proves_the_body_durable() {
    let faults = Arc::new(ScriptedFaults::new().crash_once(FaultPoint::PublishComplete));
    let fixture = Fixture::with_faults("u56-publish-outbox-crash", faults.clone());
    subscribe(&fixture, "publish-subscriber");

    fixture
        .try_publish(artifact_mcp::model::ArtifactContent::SingleHtml(
            OLD.to_owned(),
        ))
        .await
        .expect_err("simulated process death");
    assert!(faults.all_fired());
    assert_blocked_and_unclaimable(&fixture, "published");

    assert_released_once(&fixture, "published").await;
}

#[tokio::test]
async fn update_crash_holds_delivery_until_startup_installs_the_committed_body() {
    let fixture = Fixture::new("u56-update-outbox-crash");
    let mut request = publish_request(ArtifactContent::SingleHtml(OLD.to_owned()));
    request.artifact_key = Some("crash-proof".to_owned());
    request.starter_slug = Some("original-starter".to_owned());
    let published = fixture
        .try_publish_request(request)
        .await
        .expect("publish fixture")
        .meta;
    subscribe(&fixture, "update-subscriber");
    let faults = Arc::new(ScriptedFaults::new().crash_once(FaultPoint::UpdateSnapshot));
    let store = faulted_store(&fixture, faults.clone());

    let update = ArtifactUpdate {
        starter_slug: Some("replacement-starter".to_owned()),
        ..html_update(1, NEW)
    };
    store
        .update_for(&published, update, mutation_audit())
        .await
        .expect_err("simulated process death");
    assert!(faults.all_fired());
    assert_blocked_and_unclaimable(&fixture, "updated");

    assert_released_once(&fixture, "updated").await;
    let recovered = fixture.reload(&published).expect("committed update");
    assert_eq!(recovered.revision, 2);
    assert_eq!(
        recovered.starter_slug.as_deref(),
        Some("replacement-starter")
    );
    assert_eq!(fixture.body_on_disk(&recovered).as_deref(), Some(NEW));
    let conn = artifact_mcp::persistence::db::checkout(&fixture.pool).expect("checkout");
    let payload: Vec<u8> = conn
        .query_row(
            "SELECT payload FROM provider_delivery_outbox WHERE event_type = 'updated'",
            [],
            |row| row.get(0),
        )
        .expect("webhook payload");
    let payload = String::from_utf8(payload).expect("webhook JSON");
    assert!(!payload.contains("starter_slug"));
    assert!(!payload.contains("replacement-starter"));
}

#[tokio::test]
async fn attribution_only_republish_keeps_body_history_timestamp_and_delivery() {
    let fixture = Fixture::new("u56-attribution-only");
    subscribe(&fixture, "attribution-subscriber");
    let mut request = publish_request(ArtifactContent::SingleHtml(OLD.to_owned()));
    request.artifact_key = Some("republish-proof".to_owned());
    request.starter_slug = Some("original-starter".to_owned());
    let published = fixture
        .try_publish_request(request)
        .await
        .expect("publish fixture")
        .meta;
    fixture.execute("UPDATE artifacts SET updated_at = '2026-01-01 00:00:00'");
    let mut expected = fixture.reload(&published).expect("published row");
    let update = ArtifactUpdate {
        starter_slug: Some("org:new-starter".to_owned()),
        ..html_update(1, OLD)
    };
    expected.starter_slug.clone_from(&update.starter_slug);
    let result = fixture
        .store
        .update_for(&published, update.clone(), mutation_audit())
        .await
        .expect("attribution-only republish");
    assert!(!result.changed);
    assert_eq!(result.meta, expected);
    assert_eq!(fixture.reload(&published), Some(expected.clone()));
    assert!(fixture.history_entries(&published).is_empty());
    assert_eq!(fixture.body_on_disk(&published).as_deref(), Some(OLD));
    assert_eq!(fixture.count("SELECT COUNT(*) FROM artifact_revisions"), 1);
    assert_eq!(
        fixture.count("SELECT COUNT(*) FROM provider_delivery_outbox"),
        1
    );
    assert_eq!(
        fixture.count("SELECT COUNT(*) FROM artifact_durability_intents"),
        0
    );

    let stale = ArtifactUpdate {
        expected_revision: 2,
        starter_slug: Some("stale-starter".to_owned()),
        ..update
    };
    assert!(matches!(
        fixture
            .store
            .update_for(&published, stale.clone(), mutation_audit())
            .await,
        Err(AppError::Conflict(_))
    ));
    fixture.create_org("other");
    let moved = fixture
        .store
        .move_to_org_for(&published, "other", None, mutation_audit())
        .await
        .expect("move artifact to another organization");
    assert_eq!(moved.revision, published.revision);
    let stale_tenant = ArtifactUpdate {
        expected_revision: moved.revision,
        ..stale
    };
    assert!(matches!(
        fixture
            .store
            .update_for(&published, stale_tenant, mutation_audit())
            .await,
        Err(AppError::Conflict(_))
    ));
    assert_eq!(
        fixture.reload(&published).expect("moved row").starter_slug,
        expected.starter_slug
    );
}

#[tokio::test]
async fn restore_crash_holds_delivery_until_startup_installs_the_restored_body() {
    let fixture = Fixture::new("u56-restore-outbox-crash");
    let published = fixture.publish_single(OLD).await;
    let updated = fixture
        .store
        .update_for(&published, html_update(1, NEW), mutation_audit())
        .await
        .expect("create restorable revision")
        .meta;
    subscribe(&fixture, "restore-subscriber");
    let faults = Arc::new(ScriptedFaults::new().crash_once(FaultPoint::UpdateSnapshot));
    let store = faulted_store(&fixture, faults.clone());

    store
        .restore_for(&updated, 1, None, mutation_audit())
        .await
        .expect_err("simulated process death");
    assert!(faults.all_fired());
    assert_blocked_and_unclaimable(&fixture, "restored");

    assert_released_once(&fixture, "restored").await;
    let recovered = fixture.reload(&published).expect("committed restore");
    assert_eq!(recovered.revision, 3);
    assert_eq!(fixture.body_on_disk(&recovered).as_deref(), Some(OLD));
}

#[tokio::test]
async fn delete_crash_holds_delivery_until_startup_proves_cleanup_complete() {
    let fixture = Fixture::new("u56-delete-outbox-crash");
    let published = fixture.publish_single(OLD).await;
    subscribe(&fixture, "delete-subscriber");
    let faults = Arc::new(ScriptedFaults::new().crash_once(FaultPoint::DeleteHistoryRemove));
    let store = faulted_store(&fixture, faults.clone());

    store
        .delete_for(&published, mutation_audit())
        .await
        .expect_err("simulated process death");
    assert!(faults.all_fired());
    assert_blocked_and_unclaimable(&fixture, "deleted");

    assert_released_once(&fixture, "deleted").await;
    assert!(fixture.reload(&published).is_none());
}

#[tokio::test]
async fn reconciliation_compensates_reverted_metadata_and_retains_ambiguous_evidence() {
    let fixture = Fixture::new("u56-outbox-reverted-and-ambiguous");
    let published = fixture.publish_single(OLD).await;
    subscribe(&fixture, "reconcile-subscriber");
    let faults = Arc::new(ScriptedFaults::new().crash_once(FaultPoint::UpdateSnapshot));
    let store = faulted_store(&fixture, faults.clone());

    store
        .update_for(&published, html_update(1, NEW), mutation_audit())
        .await
        .expect_err("simulated process death");
    assert_blocked_and_unclaimable(&fixture, "updated");

    // Model a completed, authoritative metadata rollback while preserving the real staged-body
    // crash evidence. This is a database state transition, not a hand-built filesystem state.
    fixture.execute(&format!(
        "UPDATE artifacts SET body_sha256 = '{}', revision = 1 WHERE id = '{}'",
        artifact_mcp::artifacts::digest::sha256_hex(OLD.as_bytes()),
        published.id.0
    ));
    fixture
        .store
        .audit_storage(true)
        .await
        .expect("reconcile proven rollback");
    assert_eq!(
        fixture.count("SELECT COUNT(*) FROM provider_delivery_outbox WHERE event_type = 'updated'"),
        0,
        "a proven rollback compensates its blocked delivery"
    );
    assert_eq!(
        fixture.count("SELECT COUNT(*) FROM artifact_durability_intents"),
        0
    );

    let ambiguous = Fixture::new("u56-outbox-ambiguous");
    let published = ambiguous.publish_single(OLD).await;
    subscribe(&ambiguous, "ambiguous-subscriber");
    let faults = Arc::new(ScriptedFaults::new().crash_once(FaultPoint::UpdateSnapshot));
    faulted_store(&ambiguous, faults)
        .update_for(&published, html_update(1, NEW), mutation_audit())
        .await
        .expect_err("simulated process death");
    ambiguous.execute(&format!(
        "UPDATE artifacts SET body_sha256 = '{}', revision = 3 WHERE id = '{}'",
        artifact_mcp::artifacts::digest::sha256_hex(THIRD.as_bytes()),
        published.id.0
    ));
    ambiguous
        .store
        .audit_storage(true)
        .await
        .expect("ambiguous evidence is inspected");
    assert_blocked_and_unclaimable(&ambiguous, "updated");
    assert_eq!(
        ambiguous.count("SELECT COUNT(*) FROM artifact_durability_intents"),
        1,
        "ambiguous evidence remains concealed for an operator rather than being sent"
    );
}

fn fill_tenant_capacity(fixture: &Fixture) {
    let mut conn = artifact_mcp::persistence::db::checkout(&fixture.pool).expect("checkout");
    let tx = conn.transaction().expect("fill transaction");
    let rows = (0..1_000)
        .map(|number| {
            (
                EnqueueDelivery {
                    event_id: format!("fill-{number}"),
                    tenant: "acme".to_owned(),
                    event_type: "published".to_owned(),
                    target_key: format!("fill-target-{number}"),
                    secret_ref: format!("webhook:fill-target-{number}"),
                    payload: b"{}".to_vec(),
                    payload_sha256: None,
                    durability_intent_id: None,
                    delivery_kind: outbox::DELIVERY_KIND_EVENT.to_owned(),
                    ordering_key: format!("fill-target-{number}"),
                    depends_on_outbox_id: None,
                },
                format!("fill-row-{number}"),
            )
        })
        .collect::<Vec<_>>();
    outbox::enqueue_many_in_transaction(&tx, &rows, 1_800_000_000_000).expect("fill capacity");
    tx.commit().expect("commit capacity fill");
}

#[tokio::test]
async fn a_full_delivery_queue_drops_the_notification_and_keeps_the_artifact_operation() {
    // The queue caps bound the notification backlog. They used to fail the artifact operation
    // too, so one unreachable webhook could stop its organization from publishing, updating,
    // restoring or deleting. The notification is now dropped and the operation completes.
    let fixture = Fixture::new("u56-capacity-keeps-lifecycle");
    subscribe(&fixture, "capacity-subscriber");
    fill_tenant_capacity(&fixture);
    let assert_queue_untouched = |fixture: &Fixture, step: &str| {
        assert_eq!(
            fixture.count("SELECT COUNT(*) FROM provider_delivery_outbox"),
            1_000,
            "{step}: nothing is enqueued while the queue is full"
        );
        assert_eq!(
            fixture.count("SELECT COUNT(*) FROM artifact_durability_intents"),
            0,
            "{step}: the operation finishes its durability intent"
        );
        assert!(fixture.staging_entries().is_empty(), "{step}");
    };

    let published = fixture
        .try_publish(artifact_mcp::model::ArtifactContent::SingleHtml(
            OLD.to_owned(),
        ))
        .await
        .expect("publish succeeds while the delivery queue is full")
        .meta;
    assert_eq!(fixture.body_on_disk(&published).as_deref(), Some(OLD));
    assert_queue_untouched(&fixture, "publish");

    let updated = fixture
        .store
        .update_for(&published, html_update(1, NEW), mutation_audit())
        .await
        .expect("update succeeds while the delivery queue is full");
    assert_eq!(updated.meta.revision, 2);
    assert_eq!(fixture.body_on_disk(&published).as_deref(), Some(NEW));
    assert_queue_untouched(&fixture, "update");

    assert!(
        fixture
            .store
            .delete_for(&updated.meta, mutation_audit())
            .await
            .expect("delete succeeds while the delivery queue is full")
    );
    assert_eq!(fixture.count("SELECT COUNT(*) FROM artifacts"), 0);
    assert_queue_untouched(&fixture, "delete");
}
