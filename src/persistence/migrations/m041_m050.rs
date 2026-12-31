//! Migrations 41 onward.

use rusqlite::Transaction;

use super::MigrationContext;

/// Migration 41 (`oauth-authorization-server`) adds the ADR-0027 client, subject, consent,
/// grant, authorization-code and refresh-token tables. Purely additive.
pub(super) fn m041_oauth_authorization_server(
    tx: &Transaction<'_>,
    _ctx: &MigrationContext,
) -> rusqlite::Result<()> {
    tx.execute_batch(include_str!(
        "../../../migrations/041-oauth-authorization-server.sql"
    ))
}

/// Migration 42 adds nullable, private starter attribution to current artifact metadata.
pub(super) fn m042_artifact_starter_attribution(
    tx: &Transaction<'_>,
    _ctx: &MigrationContext,
) -> rusqlite::Result<()> {
    tx.execute_batch(include_str!(
        "../../../migrations/042-artifact-starter-attribution.sql"
    ))
}

/// Migration 43 stores account appearance separately from legacy gallery preferences.
pub(super) fn m043_viewer_appearance(
    tx: &Transaction<'_>,
    _ctx: &MigrationContext,
) -> rusqlite::Result<()> {
    tx.execute_batch(include_str!(
        "../../../migrations/043-viewer-appearance.sql"
    ))
}

pub(super) fn m044_notification_read_boundary(
    tx: &Transaction<'_>,
    _ctx: &MigrationContext,
) -> rusqlite::Result<()> {
    tx.execute_batch(include_str!(
        "../../../migrations/044-notification-read-boundary.sql"
    ))
}

pub(super) fn m045_webhook_pause(
    tx: &Transaction<'_>,
    _ctx: &MigrationContext,
) -> rusqlite::Result<()> {
    tx.execute_batch(include_str!("../../../migrations/045-webhook-pause.sql"))
}

/// Migration 46 (ADR-0028) records when an artifact was archived. Purely additive.
pub(super) fn m046_artifact_archive(
    tx: &Transaction<'_>,
    _ctx: &MigrationContext,
) -> rusqlite::Result<()> {
    tx.execute_batch(include_str!("../../../migrations/046-artifact-archive.sql"))
}

/// Migration 47 (ADR-0029) lets a publication carry a binding manifest. Purely additive.
pub(super) fn m047_bindings_with_publication(
    tx: &Transaction<'_>,
    _ctx: &MigrationContext,
) -> rusqlite::Result<()> {
    tx.execute_batch(include_str!(
        "../../../migrations/047-bindings-with-publication.sql"
    ))
}
