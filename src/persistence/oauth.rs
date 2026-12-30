//! SQLite adapter for the built-in OAuth authorization server (ADR-0027).
//!
//! Every multi-step change runs in one `IMMEDIATE` transaction, so two concurrent redemptions
//! of one code or one refresh token cannot both succeed.

use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};

use crate::{
    error::AppError,
    model::{OrgId, Role},
    persistence::db::{DbPool, interact},
    ports::{
        BoxFuture,
        oauth::{
            AuthorizationCodeRecord, ClientAuthMethod, CodeRedemption, ConsentRequestRecord,
            GrantListing, GrantParty, GrantRecord, OAuthClientRecord, OAuthStore, RefreshRotation,
            RefreshTokenRecord, RevocationReason,
        },
    },
};

const GRANT_COLUMNS: &str = "g.grant_id, g.client_id, g.subject, g.email, g.org, g.admin_chosen, \
     g.role, g.scope, g.resource, g.refresh_allowed, g.created_at, g.expires_at, g.last_used_at, \
     g.revoked_at";

/// The production [`OAuthStore`].
#[derive(Clone, Debug)]
pub struct SqliteOAuthStore {
    pool: DbPool,
}

impl SqliteOAuthStore {
    /// Wrap a migrated pool.
    #[must_use]
    pub const fn new(pool: DbPool) -> Self {
        Self { pool }
    }
}

fn db_error(operation: &'static str) -> impl Fn(rusqlite::Error) -> AppError {
    move |error| {
        tracing::error!(operation, error = %error, "OAuth store query failed");
        AppError::Internal
    }
}

fn begin(conn: &mut Connection) -> Result<Transaction<'_>, AppError> {
    conn.transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(db_error("begin"))
}

fn json_list(values: &[String]) -> Result<String, AppError> {
    serde_json::to_string(values).map_err(|error| {
        tracing::error!(error = %error, "OAuth list encoding failed");
        AppError::Internal
    })
}

fn parse_list(raw: &str) -> rusqlite::Result<Vec<String>> {
    serde_json::from_str(raw).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(error))
    })
}

fn parse_role(raw: &str) -> rusqlite::Result<Role> {
    raw.parse::<Role>().map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(error))
    })
}

fn client_from_row(row: &Row<'_>) -> rusqlite::Result<OAuthClientRecord> {
    let method: String = row.get(2)?;
    let grant_types = parse_list(&row.get::<_, String>(5)?)?;
    Ok(OAuthClientRecord {
        client_id: row.get(0)?,
        secret_hash: row.get(1)?,
        auth_method: ClientAuthMethod::parse(&method).ok_or_else(|| {
            rusqlite::Error::FromSqlConversionFailure(
                2,
                rusqlite::types::Type::Text,
                "unknown auth method".into(),
            )
        })?,
        client_name: row.get(3)?,
        redirect_uris: parse_list(&row.get::<_, String>(4)?)?,
        refresh_allowed: grant_types.iter().any(|grant| grant == "refresh_token"),
        created_at: row.get(6)?,
    })
}

fn grant_from_row(row: &Row<'_>) -> rusqlite::Result<GrantRecord> {
    Ok(GrantRecord {
        grant_id: row.get(0)?,
        client_id: row.get(1)?,
        party: GrantParty {
            subject: row.get(2)?,
            email: row.get(3)?,
            org: OrgId(row.get(4)?),
            admin_chosen: row.get(5)?,
            role: parse_role(&row.get::<_, String>(6)?)?,
            scope: row.get(7)?,
        },
        resource: row.get(8)?,
        refresh_allowed: row.get(9)?,
        created_at: row.get(10)?,
        expires_at: row.get(11)?,
        last_used_at: row.get(12)?,
        revoked_at: row.get(13)?,
    })
}

fn load_grant(conn: &Connection, grant_id: &str) -> Result<Option<GrantRecord>, AppError> {
    conn.query_row(
        &format!("SELECT {GRANT_COLUMNS} FROM oauth_grants g WHERE g.grant_id = ?1"),
        params![grant_id],
        grant_from_row,
    )
    .optional()
    .map_err(db_error("load grant"))
}

/// Revoke one grant and delete its refresh tokens inside an open transaction.
fn revoke_in(
    tx: &Transaction<'_>,
    grant_id: &str,
    reason: RevocationReason,
    now: i64,
) -> Result<bool, AppError> {
    let changed = tx
        .execute(
            "UPDATE oauth_grants SET revoked_at = ?2, revoked_reason = ?3 \
             WHERE grant_id = ?1 AND revoked_at IS NULL",
            params![grant_id, now, reason.as_str()],
        )
        .map_err(db_error("revoke grant"))?;
    tx.execute(
        "DELETE FROM oauth_refresh_tokens WHERE grant_id = ?1",
        params![grant_id],
    )
    .map_err(db_error("delete refresh tokens"))?;
    Ok(changed == 1)
}

/// Days a finished grant (revoked or expired) is kept for the record before deletion.
const FINISHED_GRANT_RETENTION_SECONDS: i64 = 30 * 86_400;

/// Delete state that can no longer authorize anything. Consumed codes stay while the grant they
/// issued is live, so a late replay still revokes it.
fn purge_in(tx: &Transaction<'_>, now: i64) -> Result<(), AppError> {
    tx.execute(
        "DELETE FROM oauth_consent_requests WHERE expires_at <= ?1",
        params![now],
    )
    .map_err(db_error("purge consents"))?;
    tx.execute(
        "DELETE FROM oauth_refresh_tokens WHERE expires_at <= ?1",
        params![now],
    )
    .map_err(db_error("purge refresh tokens"))?;
    tx.execute(
        "DELETE FROM oauth_grants WHERE COALESCE(revoked_at, expires_at) <= ?1 - ?2 \
         AND (revoked_at IS NOT NULL OR expires_at <= ?1)",
        params![now, FINISHED_GRANT_RETENTION_SECONDS],
    )
    .map_err(db_error("purge grants"))?;
    tx.execute(
        "DELETE FROM oauth_authorization_codes WHERE expires_at <= ?1 - 86400 \
         AND (grant_id IS NULL OR NOT EXISTS (SELECT 1 FROM oauth_grants g \
              WHERE g.grant_id = oauth_authorization_codes.grant_id \
                AND g.revoked_at IS NULL AND g.expires_at > ?1))",
        params![now],
    )
    .map_err(db_error("purge codes"))?;
    Ok(())
}

fn consume_code_in(
    conn: &mut Connection,
    code_hash: &str,
    client_id: &str,
    now: i64,
) -> Result<CodeRedemption, AppError> {
    let tx = begin(conn)?;
    let row = tx
        .query_row(
            "SELECT client_id, redirect_uri, code_challenge, resource, scope, subject, email, org, \
             admin_chosen, role, expires_at, consumed_at, grant_id \
             FROM oauth_authorization_codes WHERE code_hash = ?1",
            params![code_hash],
            |row| {
                Ok((
                    AuthorizationCodeRecord {
                        code_hash: code_hash.to_owned(),
                        client_id: row.get(0)?,
                        redirect_uri: row.get(1)?,
                        code_challenge: row.get(2)?,
                        resource: row.get(3)?,
                        party: GrantParty {
                            scope: row.get(4)?,
                            subject: row.get(5)?,
                            email: row.get(6)?,
                            org: OrgId(row.get(7)?),
                            admin_chosen: row.get(8)?,
                            role: parse_role(&row.get::<_, String>(9)?)?,
                        },
                        expires_at: row.get(10)?,
                    },
                    row.get::<_, Option<i64>>(11)?,
                    row.get::<_, Option<String>>(12)?,
                ))
            },
        )
        .optional()
        .map_err(db_error("load code"))?;
    let Some((record, consumed_at, grant_id)) = row else {
        return Ok(CodeRedemption::Missing);
    };
    // Another client's code: no state change (the transaction rolls back on drop).
    if record.client_id != client_id {
        return Ok(CodeRedemption::Missing);
    }
    let outcome = if consumed_at.is_some() {
        tx.execute(
            "UPDATE oauth_authorization_codes SET replayed_at = COALESCE(replayed_at, ?2) \
             WHERE code_hash = ?1",
            params![code_hash, now],
        )
        .map_err(db_error("mark code replay"))?;
        if let Some(grant_id) = grant_id {
            revoke_in(&tx, &grant_id, RevocationReason::CodeReplay, now)?;
        }
        CodeRedemption::Replayed
    } else {
        tx.execute(
            "UPDATE oauth_authorization_codes SET consumed_at = ?2 WHERE code_hash = ?1",
            params![code_hash, now],
        )
        .map_err(db_error("consume code"))?;
        CodeRedemption::Fresh(Box::new(record))
    };
    tx.commit().map_err(db_error("commit code"))?;
    Ok(outcome)
}

fn create_grant_in(
    conn: &mut Connection,
    code_hash: &str,
    grant: &GrantRecord,
    refresh: Option<&RefreshTokenRecord>,
    now: i64,
) -> Result<bool, AppError> {
    let tx = begin(conn)?;
    let replayed: Option<i64> = tx
        .query_row(
            "SELECT replayed_at FROM oauth_authorization_codes WHERE code_hash = ?1",
            params![code_hash],
            |row| row.get(0),
        )
        .optional()
        .map_err(db_error("check code replay"))?
        .flatten();
    let party = &grant.party;
    tx.execute(
        "INSERT INTO oauth_grants (grant_id, client_id, subject, email, org, admin_chosen, role, \
         scope, resource, refresh_allowed, created_at, expires_at, revoked_at, revoked_reason) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        params![
            grant.grant_id,
            grant.client_id,
            party.subject,
            party.email,
            party.org.0,
            party.admin_chosen,
            party.role.as_str(),
            party.scope,
            grant.resource,
            grant.refresh_allowed,
            grant.created_at,
            grant.expires_at,
            replayed.map(|_| now),
            replayed.map(|_| RevocationReason::CodeReplay.as_str()),
        ],
    )
    .map_err(db_error("insert grant"))?;
    tx.execute(
        "UPDATE oauth_authorization_codes SET grant_id = ?2 WHERE code_hash = ?1",
        params![code_hash, grant.grant_id],
    )
    .map_err(db_error("link code"))?;
    let live = replayed.is_none();
    if live && let Some(refresh) = refresh {
        tx.execute(
            "INSERT INTO oauth_refresh_tokens (token_hash, grant_id, expires_at) VALUES (?1, ?2, ?3)",
            params![refresh.token_hash, refresh.grant_id, refresh.expires_at],
        )
        .map_err(db_error("insert refresh token"))?;
    }
    tx.commit().map_err(db_error("commit grant"))?;
    Ok(live)
}

fn rotate_in(
    conn: &mut Connection,
    old_hash: &str,
    client_id: &str,
    requested_scope: Option<&str>,
    new_hash: &str,
    new_expires_at: i64,
    now: i64,
) -> Result<RefreshRotation, AppError> {
    let tx = begin(conn)?;
    let token: Option<(String, i64, Option<i64>)> = tx
        .query_row(
            "SELECT grant_id, expires_at, used_at FROM oauth_refresh_tokens WHERE token_hash = ?1",
            params![old_hash],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()
        .map_err(db_error("load refresh token"))?;
    let Some((grant_id, token_expires_at, used_at)) = token else {
        return Ok(RefreshRotation::Invalid);
    };
    let Some(grant) = load_grant(&tx, &grant_id)? else {
        return Ok(RefreshRotation::Invalid);
    };
    if grant.client_id != client_id {
        return Ok(RefreshRotation::Invalid);
    }
    if used_at.is_some() {
        revoke_in(&tx, &grant_id, RevocationReason::RefreshReuse, now)?;
        tx.commit().map_err(db_error("commit reuse"))?;
        return Ok(RefreshRotation::Reused);
    }
    if !grant.is_live(now) || token_expires_at <= now {
        return Ok(RefreshRotation::Invalid);
    }
    if let Some(requested) = requested_scope {
        let granted: std::collections::BTreeSet<&str> =
            grant.party.scope.split_ascii_whitespace().collect();
        if !requested
            .split_ascii_whitespace()
            .all(|scope| granted.contains(scope))
        {
            return Ok(RefreshRotation::InvalidScope);
        }
    }
    tx.execute(
        "UPDATE oauth_refresh_tokens SET used_at = ?2 WHERE token_hash = ?1",
        params![old_hash, now],
    )
    .map_err(db_error("spend refresh token"))?;
    tx.execute(
        "INSERT INTO oauth_refresh_tokens (token_hash, grant_id, expires_at) VALUES (?1, ?2, ?3)",
        params![new_hash, grant_id, new_expires_at.min(grant.expires_at)],
    )
    .map_err(db_error("insert rotated refresh token"))?;
    tx.execute(
        "UPDATE oauth_grants SET last_used_at = ?2 WHERE grant_id = ?1",
        params![grant_id, now],
    )
    .map_err(db_error("touch grant"))?;
    tx.commit().map_err(db_error("commit rotation"))?;
    Ok(RefreshRotation::Rotated(Box::new(GrantRecord {
        last_used_at: Some(now),
        ..grant
    })))
}

impl OAuthStore for SqliteOAuthStore {
    fn register_client(
        &self,
        client: OAuthClientRecord,
        stale_before: i64,
        max_clients: u64,
        now: i64,
    ) -> BoxFuture<'_, Result<bool, AppError>> {
        Box::pin(async move {
            let redirect_uris = json_list(&client.redirect_uris)?;
            let mut grant_types = vec!["authorization_code".to_owned()];
            if client.refresh_allowed {
                grant_types.push("refresh_token".to_owned());
            }
            let grant_types = json_list(&grant_types)?;
            interact(&self.pool, move |conn| {
                let tx = begin(conn)?;
                purge_in(&tx, now)?;
                tx.execute(
                    "DELETE FROM oauth_clients WHERE created_at < ?1 \
                     AND NOT EXISTS (SELECT 1 FROM oauth_grants g WHERE g.client_id = oauth_clients.client_id) \
                     AND NOT EXISTS (SELECT 1 FROM oauth_authorization_codes c WHERE c.client_id = oauth_clients.client_id)",
                    params![stale_before],
                )
                .map_err(db_error("prune clients"))?;
                let count: i64 = tx
                    .query_row("SELECT COUNT(*) FROM oauth_clients", [], |row| row.get(0))
                    .map_err(db_error("count clients"))?;
                if u64::try_from(count).unwrap_or(u64::MAX) >= max_clients {
                    tx.commit().map_err(db_error("commit prune"))?;
                    return Ok(false);
                }
                tx.execute(
                    "INSERT INTO oauth_clients (client_id, secret_hash, auth_method, client_name, \
                     redirect_uris, grant_types, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![
                        client.client_id,
                        client.secret_hash,
                        client.auth_method.as_str(),
                        client.client_name,
                        redirect_uris,
                        grant_types,
                        client.created_at,
                    ],
                )
                .map_err(db_error("insert client"))?;
                tx.commit().map_err(db_error("commit client"))?;
                Ok(true)
            })
            .await
        })
    }

    fn client<'a>(
        &'a self,
        client_id: &'a str,
    ) -> BoxFuture<'a, Result<Option<OAuthClientRecord>, AppError>> {
        let client_id = client_id.to_owned();
        Box::pin(interact(&self.pool, move |conn| {
            conn.query_row(
                "SELECT client_id, secret_hash, auth_method, client_name, redirect_uris, \
                 grant_types, created_at FROM oauth_clients WHERE client_id = ?1",
                params![client_id],
                client_from_row,
            )
            .optional()
            .map_err(db_error("load client"))
        }))
    }

    fn subject_for_email<'a>(
        &'a self,
        email: &'a str,
        candidate: &'a str,
        now: i64,
    ) -> BoxFuture<'a, Result<String, AppError>> {
        let (email, candidate) = (email.to_owned(), candidate.to_owned());
        Box::pin(interact(&self.pool, move |conn| {
            conn.execute(
                "INSERT OR IGNORE INTO oauth_subjects (email, subject, created_at) VALUES (?1, ?2, ?3)",
                params![email, candidate, now],
            )
            .map_err(db_error("insert subject"))?;
            conn.query_row(
                "SELECT subject FROM oauth_subjects WHERE email = ?1",
                params![email],
                |row| row.get(0),
            )
            .map_err(db_error("load subject"))
        }))
    }

    fn put_consent(
        &self,
        consent: ConsentRequestRecord,
        now: i64,
    ) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(interact(&self.pool, move |conn| {
            let tx = begin(conn)?;
            purge_in(&tx, now)?;
            tx.execute(
                "INSERT INTO oauth_consent_requests (ticket_hash, email, client_id, redirect_uri, \
                 scope, state, code_challenge, resource, org, admin_mode, all_orgs_scope, \
                 expires_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![
                    consent.ticket_hash,
                    consent.email,
                    consent.client_id,
                    consent.redirect_uri,
                    consent.scope,
                    consent.state,
                    consent.code_challenge,
                    consent.resource,
                    consent.fixed_org.as_ref().map(|org| org.0.clone()),
                    consent.fixed_org.is_none(),
                    consent.all_orgs_scope,
                    consent.expires_at,
                ],
            )
            .map_err(db_error("insert consent"))?;
            tx.commit().map_err(db_error("commit consent"))
        }))
    }

    fn take_consent<'a>(
        &'a self,
        ticket_hash: &'a str,
        email: &'a str,
        now: i64,
    ) -> BoxFuture<'a, Result<Option<ConsentRequestRecord>, AppError>> {
        let (ticket_hash, email) = (ticket_hash.to_owned(), email.to_owned());
        Box::pin(interact(&self.pool, move |conn| {
            conn.query_row(
                "DELETE FROM oauth_consent_requests \
                 WHERE ticket_hash = ?1 AND email = ?2 AND expires_at > ?3 \
                 RETURNING ticket_hash, email, client_id, redirect_uri, scope, state, \
                 code_challenge, resource, org, all_orgs_scope, expires_at",
                params![ticket_hash, email, now],
                |row| {
                    Ok(ConsentRequestRecord {
                        ticket_hash: row.get(0)?,
                        email: row.get(1)?,
                        client_id: row.get(2)?,
                        redirect_uri: row.get(3)?,
                        scope: row.get(4)?,
                        state: row.get(5)?,
                        code_challenge: row.get(6)?,
                        resource: row.get(7)?,
                        fixed_org: row.get::<_, Option<String>>(8)?.map(OrgId),
                        all_orgs_scope: row.get(9)?,
                        expires_at: row.get(10)?,
                    })
                },
            )
            .optional()
            .map_err(db_error("take consent"))
        }))
    }

    fn put_code(&self, code: AuthorizationCodeRecord) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(interact(&self.pool, move |conn| {
            let party = &code.party;
            conn.execute(
                "INSERT INTO oauth_authorization_codes (code_hash, client_id, redirect_uri, \
                 code_challenge, resource, scope, subject, email, org, admin_chosen, role, expires_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![
                    code.code_hash,
                    code.client_id,
                    code.redirect_uri,
                    code.code_challenge,
                    code.resource,
                    party.scope,
                    party.subject,
                    party.email,
                    party.org.0,
                    party.admin_chosen,
                    party.role.as_str(),
                    code.expires_at,
                ],
            )
            .map_err(db_error("insert code"))?;
            Ok(())
        }))
    }

    fn consume_code<'a>(
        &'a self,
        code_hash: &'a str,
        client_id: &'a str,
        now: i64,
    ) -> BoxFuture<'a, Result<CodeRedemption, AppError>> {
        let (code_hash, client_id) = (code_hash.to_owned(), client_id.to_owned());
        Box::pin(interact(&self.pool, move |conn| {
            consume_code_in(conn, &code_hash, &client_id, now)
        }))
    }

    fn create_grant<'a>(
        &'a self,
        code_hash: &'a str,
        grant: GrantRecord,
        refresh: Option<RefreshTokenRecord>,
        now: i64,
    ) -> BoxFuture<'a, Result<bool, AppError>> {
        let code_hash = code_hash.to_owned();
        Box::pin(interact(&self.pool, move |conn| {
            create_grant_in(conn, &code_hash, &grant, refresh.as_ref(), now)
        }))
    }

    fn rotate_refresh<'a>(
        &'a self,
        old_hash: &'a str,
        client_id: &'a str,
        requested_scope: Option<&'a str>,
        new_hash: &'a str,
        new_expires_at: i64,
        now: i64,
    ) -> BoxFuture<'a, Result<RefreshRotation, AppError>> {
        let (old_hash, client_id, new_hash) = (
            old_hash.to_owned(),
            client_id.to_owned(),
            new_hash.to_owned(),
        );
        let requested_scope = requested_scope.map(str::to_owned);
        Box::pin(interact(&self.pool, move |conn| {
            rotate_in(
                conn,
                &old_hash,
                &client_id,
                requested_scope.as_deref(),
                &new_hash,
                new_expires_at,
                now,
            )
        }))
    }

    fn grant<'a>(
        &'a self,
        grant_id: &'a str,
    ) -> BoxFuture<'a, Result<Option<GrantRecord>, AppError>> {
        let grant_id = grant_id.to_owned();
        Box::pin(interact(&self.pool, move |conn| {
            load_grant(conn, &grant_id)
        }))
    }

    fn grant_for_refresh<'a>(
        &'a self,
        token_hash: &'a str,
        client_id: &'a str,
    ) -> BoxFuture<'a, Result<Option<String>, AppError>> {
        let (token_hash, client_id) = (token_hash.to_owned(), client_id.to_owned());
        Box::pin(interact(&self.pool, move |conn| {
            conn.query_row(
                "SELECT t.grant_id FROM oauth_refresh_tokens t \
                 JOIN oauth_grants g ON g.grant_id = t.grant_id \
                 WHERE t.token_hash = ?1 AND g.client_id = ?2",
                params![token_hash, client_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(db_error("load refresh grant"))
        }))
    }

    fn revoke_grant<'a>(
        &'a self,
        grant_id: &'a str,
        email: Option<&'a str>,
        client_id: Option<&'a str>,
        reason: RevocationReason,
        now: i64,
    ) -> BoxFuture<'a, Result<bool, AppError>> {
        let grant_id = grant_id.to_owned();
        let email = email.map(str::to_owned);
        let client_id = client_id.map(str::to_owned);
        Box::pin(interact(&self.pool, move |conn| {
            let tx = begin(conn)?;
            let Some(grant) = load_grant(&tx, &grant_id)? else {
                return Ok(false);
            };
            let email_matches = email
                .as_deref()
                .is_none_or(|email| grant.party.email.eq_ignore_ascii_case(email));
            let client_matches = client_id
                .as_deref()
                .is_none_or(|client_id| grant.client_id == client_id);
            if !email_matches || !client_matches {
                return Ok(false);
            }
            let changed = revoke_in(&tx, &grant_id, reason, now)?;
            tx.commit().map_err(db_error("commit revoke"))?;
            Ok(changed)
        }))
    }

    fn revoke_grants_for_member<'a>(
        &'a self,
        email: &'a str,
        org: &'a str,
        reason: RevocationReason,
        now: i64,
    ) -> BoxFuture<'a, Result<u64, AppError>> {
        let (email, org) = (email.to_owned(), org.to_owned());
        Box::pin(interact(&self.pool, move |conn| {
            let tx = begin(conn)?;
            let grant_ids = {
                let mut statement = tx
                    .prepare(
                        "SELECT grant_id FROM oauth_grants \
                         WHERE email = ?1 AND org = ?2 AND revoked_at IS NULL",
                    )
                    .map_err(db_error("prepare member grants"))?;
                let rows = statement
                    .query_map(params![email, org], |row| row.get::<_, String>(0))
                    .map_err(db_error("list member grants"))?;
                rows.collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(db_error("read member grants"))?
            };
            let mut revoked = 0_u64;
            for grant_id in grant_ids {
                if revoke_in(&tx, &grant_id, reason, now)? {
                    revoked += 1;
                }
            }
            tx.commit().map_err(db_error("commit member revoke"))?;
            Ok(revoked)
        }))
    }

    fn live_grants_in_org<'a>(
        &'a self,
        org: &'a str,
        now: i64,
    ) -> BoxFuture<'a, Result<Vec<GrantRecord>, AppError>> {
        let org = org.to_owned();
        Box::pin(interact(&self.pool, move |conn| {
            let mut statement = conn
                .prepare(&format!(
                    "SELECT {GRANT_COLUMNS} FROM oauth_grants g \
                     WHERE g.org = ?1 AND g.revoked_at IS NULL AND g.expires_at > ?2 \
                     ORDER BY g.created_at, g.grant_id"
                ))
                .map_err(db_error("prepare org grants"))?;
            let rows = statement
                .query_map(params![org, now], grant_from_row)
                .map_err(db_error("list org grants"))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()
                .map_err(db_error("read org grants"))
        }))
    }

    fn grants_for_email<'a>(
        &'a self,
        email: &'a str,
        now: i64,
    ) -> BoxFuture<'a, Result<Vec<GrantListing>, AppError>> {
        let email = email.to_owned();
        Box::pin(interact(&self.pool, move |conn| {
            let mut statement = conn
                .prepare(&format!(
                    "SELECT {GRANT_COLUMNS}, c.client_name, c.redirect_uris FROM oauth_grants g \
                     JOIN oauth_clients c ON c.client_id = g.client_id \
                     WHERE g.email = ?1 AND g.revoked_at IS NULL AND g.expires_at > ?2 \
                     ORDER BY g.created_at DESC, g.grant_id"
                ))
                .map_err(db_error("prepare grants"))?;
            let rows = statement
                .query_map(params![email, now], |row| {
                    Ok(GrantListing {
                        grant: grant_from_row(row)?,
                        client_name: row.get(14)?,
                        redirect_uris: parse_list(&row.get::<_, String>(15)?)?,
                    })
                })
                .map_err(db_error("list grants"))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()
                .map_err(db_error("read grants"))
        }))
    }

    fn registered_orgs(&self) -> BoxFuture<'_, Result<Vec<OrgId>, AppError>> {
        Box::pin(interact(&self.pool, |conn| {
            let mut statement = conn
                .prepare("SELECT name FROM orgs WHERE name <> 'admin' ORDER BY name")
                .map_err(db_error("prepare orgs"))?;
            let rows = statement
                .query_map([], |row| row.get::<_, String>(0).map(OrgId))
                .map_err(db_error("list orgs"))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()
                .map_err(db_error("read orgs"))
        }))
    }
}
