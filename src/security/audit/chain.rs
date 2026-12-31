//! The HMAC key, the event hash chain, and the authenticated chain head and checkpoints.

use hmac::{KeyInit as _, Mac};
use rusqlite::{Connection, params};
use sha2::{Digest as _, Sha256};

use crate::error::AppError;

use super::encoding::{ReceiptMacInput, receipt_message};
use super::receipts::verify_pending_receipts;
use super::schema::{AuditContext, AuditEvent};
use super::{DOMAIN, HmacSha256, KEY_ID, VERSION};

#[derive(Debug)]
pub(super) struct PersistedHead {
    pub(super) sequence: i64,
    pub(super) key_id: String,
    pub(super) head_hash: String,
    pub(super) head_mac: String,
    pub(super) canonical_version: i64,
    pub(super) pending_receipts_root: String,
}

/// Strict canonical base64 audit key parser; it is deliberately separate from optional config
/// parsing so deterministic tests can inject a fixture key without process environment state.
pub fn parse_hmac_key(value: &str) -> Result<[u8; 32], AppError> {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let decoded = STANDARD.decode(value.trim()).map_err(|_| {
        AppError::Validation(
            "AUDIT_LEDGER_HMAC_KEY must be canonical base64 encoding of exactly 32 bytes."
                .to_owned(),
        )
    })?;
    if decoded.len() != 32 || STANDARD.encode(&decoded) != value.trim() {
        return Err(AppError::Validation(
            "AUDIT_LEDGER_HMAC_KEY must be canonical base64 encoding of exactly 32 bytes."
                .to_owned(),
        ));
    }
    decoded
        .try_into()
        .map_err(|_| crate::error::internal("convert audit key", "invalid key length"))
}

pub(super) fn receipt_mac(
    key: &[u8; 32],
    correlation_id: &str,
    durability_intent_id: &str,
    state: &str,
    event_id: &str,
    context: &AuditContext,
    event: &AuditEvent,
) -> Result<String, AppError> {
    let message = receipt_message(ReceiptMacInput {
        correlation_id,
        durability_intent_id,
        state,
        event_id,
        context,
        event,
        key_id: KEY_ID,
        canonical_version: i64::from(VERSION),
    })?;
    let mut mac = HmacSha256::new_from_slice(key).expect("HMAC accepts 32-byte key");
    mac.update(&message);
    Ok(hex::encode(mac.finalize().into_bytes()))
}

fn part(out: &mut Vec<u8>, value: &[u8]) {
    out.extend_from_slice(&(u32::try_from(value.len()).unwrap_or(u32::MAX)).to_be_bytes());
    out.extend_from_slice(value);
}
pub(super) fn hash(key: &[u8; 32], sequence: u64, previous: &str, canonical: &[u8]) -> String {
    let mut message = Vec::new();
    message.extend_from_slice(DOMAIN);
    message.extend_from_slice(&sequence.to_be_bytes());
    part(&mut message, previous.as_bytes());
    part(&mut message, canonical);
    let mut mac = HmacSha256::new_from_slice(key).expect("HMAC accepts 32-byte key");
    mac.update(&message);
    hex::encode(mac.finalize().into_bytes())
}

pub(super) fn pending_receipts_root(conn: &Connection) -> Result<String, AppError> {
    let mut statement = conn
        .prepare(
            "SELECT receipt_mac FROM security_audit_receipts \
             WHERE state='pending' ORDER BY receipt_mac ASC",
        )
        .map_err(|error| crate::error::internal("prepare pending receipt query", error))?;
    let receipts = statement
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(|error| crate::error::internal("query pending receipt hashes", error))?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|error| crate::error::internal("read pending receipt hashes", error))?;
    let mut message = Vec::new();
    message.extend_from_slice(DOMAIN);
    message.extend_from_slice(b"pending-receipts\0");
    message.extend_from_slice(
        &u64::try_from(receipts.len())
            .map_err(|error| crate::error::internal("convert pending receipt count", error))?
            .to_be_bytes(),
    );
    for receipt_mac in receipts {
        part(&mut message, receipt_mac.as_bytes());
    }
    Ok(hex::encode(Sha256::digest(&message)))
}

pub(super) fn head_mac(key: &[u8; 32], sequence: u64, head: &str, pending_root: &str) -> String {
    let mut message = Vec::new();
    message.extend_from_slice(DOMAIN);
    message.extend_from_slice(b"head\0");
    part(&mut message, KEY_ID.as_bytes());
    message.push(VERSION);
    message.extend_from_slice(&sequence.to_be_bytes());
    part(&mut message, head.as_bytes());
    part(&mut message, pending_root.as_bytes());
    let mut mac = HmacSha256::new_from_slice(key).expect("HMAC accepts 32-byte key");
    mac.update(&message);
    hex::encode(mac.finalize().into_bytes())
}

pub(super) fn load_head(conn: &Connection) -> Result<PersistedHead, AppError> {
    conn.query_row(
        "SELECT sequence,key_id,head_hash,head_mac,canonical_version,pending_receipts_root \
         FROM security_audit_chain_head WHERE singleton=1",
        [],
        |row| {
            Ok(PersistedHead {
                sequence: row.get(0)?,
                key_id: row.get(1)?,
                head_hash: row.get(2)?,
                head_mac: row.get(3)?,
                canonical_version: row.get(4)?,
                pending_receipts_root: row.get(5)?,
            })
        },
    )
    .map_err(|error| crate::error::internal("read audit chain head", error))
}

pub(super) fn verify_head_mac(key: &[u8; 32], head: &PersistedHead) -> Result<u64, AppError> {
    let sequence = u64::try_from(head.sequence)
        .map_err(|error| crate::error::internal("convert audit head sequence", error))?;
    if head.key_id != KEY_ID
        || head.canonical_version != i64::from(VERSION)
        || head.head_mac != head_mac(key, sequence, &head.head_hash, &head.pending_receipts_root)
    {
        return Err(AppError::Internal);
    }
    Ok(sequence)
}

/// Startup check that a sealed ledger head verifies under the configured key, with a message for
/// the operator. It reads only. The checks that follow still decide about a head that is not sealed
/// yet or has another key id or version, so this one passes it.
///
/// It runs before the migrations. A database from before migration 26 has no column for the MAC,
/// so its head cannot be sealed.
///
/// A changed key and a changed head look the same to the MAC, so the message names both.
///
/// # Errors
///
/// Returns `AppError::Validation` when the head does not verify, and `AppError::Internal` when it
/// cannot be read.
pub fn verify_head_key(conn: &Connection, key: &[u8; 32]) -> Result<(), AppError> {
    let can_be_sealed: bool = conn
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM pragma_table_info('security_audit_chain_head') \
             WHERE name='pending_receipts_root')",
            [],
            |row| row.get(0),
        )
        .map_err(|error| crate::error::internal("read audit chain head columns", error))?;
    if !can_be_sealed {
        return Ok(());
    }
    let head = load_head(conn)?;
    let unsealed = head.sequence == 0
        && head.head_hash.is_empty()
        && head.head_mac.is_empty()
        && head.pending_receipts_root.is_empty();
    if unsealed || head.key_id != KEY_ID || head.canonical_version != i64::from(VERSION) {
        return Ok(());
    }
    verify_head_mac(key, &head).map(|_| ()).map_err(|_| {
        AppError::Validation(
            "audit ledger chain head cannot be verified with the configured AUDIT_LEDGER_HMAC_KEY; check that AUDIT_LEDGER_HMAC_KEY matches the key used to seal the audit ledger and that the audit ledger has not been altered".to_owned(),
        )
    })
}

pub(super) fn checkpoint_mac(
    key: &[u8; 32],
    first: u64,
    last: u64,
    bridge: &str,
    previous: &str,
) -> String {
    let mut message = Vec::new();
    message.extend_from_slice(DOMAIN);
    message.extend_from_slice(b"checkpoint\0");
    message.extend_from_slice(&first.to_be_bytes());
    message.extend_from_slice(&last.to_be_bytes());
    part(&mut message, KEY_ID.as_bytes());
    message.push(VERSION);
    part(&mut message, bridge.as_bytes());
    part(&mut message, previous.as_bytes());
    let mut mac = HmacSha256::new_from_slice(key).expect("HMAC accepts 32-byte key");
    mac.update(&message);
    hex::encode(mac.finalize().into_bytes())
}

/// Seal the initial empty head once, before accepting mutations. An empty unsealed head is only
/// valid at migration time; a non-empty or mismatched head fails closed.
pub fn initialize_head(conn: &Connection, key: &[u8; 32]) -> Result<(), AppError> {
    let pending_root = pending_receipts_root(conn)?;
    let initial_mac = head_mac(key, 0, "", &pending_root);
    let changed = conn
        .execute(
            "UPDATE security_audit_chain_head \
         SET pending_receipts_root=?1,head_mac=?2,updated_at=datetime('now') \
         WHERE singleton=1 AND sequence=0 AND key_id='v1' AND head_hash='' AND head_mac='' \
           AND pending_receipts_root='' AND canonical_version=1",
            params![pending_root, initial_mac],
        )
        .map_err(|error| crate::error::internal("initialize audit chain head", error))?;
    if changed > 1 {
        return Err(AppError::Internal);
    }
    verify_pending_receipts(conn, key)
}
