//! Migrations 41 onward: the built-in OAuth authorization server.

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
