//! Review-report operator command: aggregate review metrics, read-only.
//!
//! The report is computed only from rows the server already stores. It opens
//! the database with `mode=ro`, never runs migrations, and reads a committed
//! snapshot, so it can run while the server is writing. Only aggregates are
//! returned: no emails, names, titles, comments, or artifact/thread IDs.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use rusqlite::{Connection, OpenFlags, params};
use serde::Serialize;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

use crate::persistence::{
    db::database_path,
    migrations::{self, LATEST_SCHEMA_VERSION},
};

pub const DEFAULT_DAYS: u32 = 30;
pub const MIN_DAYS: u32 = 1;
pub const MAX_DAYS: u32 = 3650;

const SECONDS_PER_HOUR: f64 = 3_600.0;
const SEVEN_DAYS_SECS: i64 = 7 * 86_400;

/// Errors from parsing or generating a review report.
#[derive(Debug, thiserror::Error)]
pub enum ReviewReportError {
    /// `--days` was not a whole number in 1..=3650.
    #[error("days must be between {MIN_DAYS} and {MAX_DAYS}, got {0}")]
    InvalidDays(u32),
    /// The data directory holds no `artifacts.db`. The report never creates one.
    #[error("database not found: {0}")]
    DatabaseNotFound(PathBuf),
    /// `artifacts.db` exists but is not a regular file.
    #[error("database path is not a regular file: {0}")]
    NotRegularFile(PathBuf),
    /// The recorded schema version differs from what this binary knows.
    #[error("unsupported database schema version {0} (expected {LATEST_SCHEMA_VERSION})")]
    UnsupportedSchema(i64),
    /// A filesystem operation failed.
    #[error("{action}: {source}")]
    Io {
        action: &'static str,
        #[source]
        source: std::io::Error,
    },
    /// A SQLite operation failed.
    #[error("{action}: {source}")]
    Database {
        action: &'static str,
        #[source]
        source: rusqlite::Error,
    },
}

fn database_error(action: &'static str) -> impl Fn(rusqlite::Error) -> ReviewReportError {
    move |source| ReviewReportError::Database { action, source }
}

/// Parses a `--days` value: a whole number from 1 to 3650, nothing else.
/// Only ASCII digits are accepted, so `+30` and ` 30` are rejected even
/// though `str::parse` would accept the former.
pub fn parse_days(raw: &str) -> Result<u32, ReviewReportError> {
    if raw.is_empty() || !raw.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(ReviewReportError::InvalidDays(0));
    }
    let parsed: u32 = raw.parse().map_err(|_| ReviewReportError::InvalidDays(0))?;
    if !(MIN_DAYS..=MAX_DAYS).contains(&parsed) {
        return Err(ReviewReportError::InvalidDays(parsed));
    }
    Ok(parsed)
}

/// Median and 90th percentile of a duration sample, in hours.
/// A percentile over no values is `null`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PercentileStats {
    pub median: Option<f64>,
    pub p90: Option<f64>,
}

/// Artifacts published in the window.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ArtifactMetrics {
    pub published: u64,
    pub with_at_least_one_thread: u64,
    pub time_to_first_thread_hours: PercentileStats,
}

/// Top-level feedback threads opened in the window.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ThreadMetrics {
    pub opened: u64,
    pub anchored: u64,
    pub resolved: u64,
    pub time_to_resolution_hours: PercentileStats,
    pub open_older_than_7_days: u64,
}

/// Discord deliveries created in the window.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DeliveryMetrics {
    pub created: u64,
    pub accepted: u64,
    pub dead_letter: u64,
    pub still_waiting: u64,
}

/// Aggregates for one organization, or for all organizations in `total`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct OrgMetrics {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub organization: Option<String>,
    pub artifacts: ArtifactMetrics,
    pub threads: ThreadMetrics,
    pub time_to_first_resolved_thread_hours: PercentileStats,
    pub discord_deliveries: DeliveryMetrics,
}

/// One review report. Durations are hours rounded to one decimal.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Report {
    pub generated_at: String,
    pub window_days: u32,
    pub window_start: String,
    pub percentile_method: &'static str,
    pub notes: Vec<&'static str>,
    pub not_measurable: Vec<NotMeasurable>,
    pub organizations: Vec<OrgMetrics>,
    pub total: OrgMetrics,
}

/// A metric the stored data cannot support, with why.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NotMeasurable {
    pub metric: &'static str,
    pub reason: &'static str,
}

/// Accumulates raw samples per organization; percentiles are computed once,
/// from the full sample, when the report is finalized.
#[derive(Default)]
struct Accumulator {
    published: u64,
    with_at_least_one_thread: u64,
    first_thread_hours: Vec<f64>,
    first_resolved_hours: Vec<f64>,
    threads_opened: u64,
    threads_anchored: u64,
    threads_resolved: u64,
    resolution_hours: Vec<f64>,
    threads_open_older_than_7_days: u64,
    deliveries_created: u64,
    deliveries_accepted: u64,
    deliveries_dead_letter: u64,
    deliveries_still_waiting: u64,
}

impl Accumulator {
    fn merge(&mut self, other: &Accumulator) {
        self.published += other.published;
        self.with_at_least_one_thread += other.with_at_least_one_thread;
        self.first_thread_hours
            .extend_from_slice(&other.first_thread_hours);
        self.first_resolved_hours
            .extend_from_slice(&other.first_resolved_hours);
        self.threads_opened += other.threads_opened;
        self.threads_anchored += other.threads_anchored;
        self.threads_resolved += other.threads_resolved;
        self.resolution_hours
            .extend_from_slice(&other.resolution_hours);
        self.threads_open_older_than_7_days += other.threads_open_older_than_7_days;
        self.deliveries_created += other.deliveries_created;
        self.deliveries_accepted += other.deliveries_accepted;
        self.deliveries_dead_letter += other.deliveries_dead_letter;
        self.deliveries_still_waiting += other.deliveries_still_waiting;
    }

    fn into_metrics(self, organization: Option<String>) -> OrgMetrics {
        OrgMetrics {
            organization,
            artifacts: ArtifactMetrics {
                published: self.published,
                with_at_least_one_thread: self.with_at_least_one_thread,
                time_to_first_thread_hours: percentile_stats(&self.first_thread_hours),
            },
            threads: ThreadMetrics {
                opened: self.threads_opened,
                anchored: self.threads_anchored,
                resolved: self.threads_resolved,
                time_to_resolution_hours: percentile_stats(&self.resolution_hours),
                open_older_than_7_days: self.threads_open_older_than_7_days,
            },
            time_to_first_resolved_thread_hours: percentile_stats(&self.first_resolved_hours),
            discord_deliveries: DeliveryMetrics {
                created: self.deliveries_created,
                accepted: self.deliveries_accepted,
                dead_letter: self.deliveries_dead_letter,
                still_waiting: self.deliveries_still_waiting,
            },
        }
    }
}

/// Hours between two epoch-second timestamps, clamped at 0 and rounded to
/// one decimal. A stored timestamp SQLite cannot parse yields no sample.
fn hours_between(from: Option<i64>, to: Option<i64>) -> Option<f64> {
    let (from, to) = (from?, to?);
    let hours = (to - from).max(0) as f64 / SECONDS_PER_HOUR;
    Some((hours * 10.0).round() / 10.0)
}

/// Nearest-rank percentile: rank `ceil(p * n)` into the sorted sample.
/// Returns `None` for an empty sample.
fn percentile(values: &[f64], p: f64) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let mut sorted: Vec<f64> = values.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let rank = ((p * sorted.len() as f64).ceil() as usize).clamp(1, sorted.len());
    Some(sorted[rank - 1])
}

fn percentile_stats(values: &[f64]) -> PercentileStats {
    PercentileStats {
        median: percentile(values, 0.5),
        p90: percentile(values, 0.9),
    }
}

fn format_rfc3339(unix_seconds: i64) -> String {
    OffsetDateTime::from_unix_timestamp(unix_seconds)
        .unwrap_or(OffsetDateTime::UNIX_EPOCH)
        .format(&Rfc3339)
        .unwrap_or_else(|_| {
            OffsetDateTime::UNIX_EPOCH
                .format(&Rfc3339)
                .unwrap_or_default()
        })
}

/// Opens `artifacts.db` read-only. Never creates a file, never migrates.
/// A brief wait lets a running server finish a commit before a snapshot is
/// taken; the connection still cannot write.
fn open_read_only(data_dir: &Path) -> Result<Connection, ReviewReportError> {
    let database_path = database_path(data_dir);
    match fs::symlink_metadata(&database_path) {
        Ok(metadata) if metadata.is_file() => {}
        Ok(_) => return Err(ReviewReportError::NotRegularFile(database_path)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(ReviewReportError::DatabaseNotFound(database_path));
        }
        Err(error) => {
            return Err(ReviewReportError::Io {
                action: "inspect the database path",
                source: error,
            });
        }
    }
    // Reuse the backup verifier's URI escaping: `mode=ro` keeps SQLite from
    // creating or migrating anything, and `immutable` is deliberately not set
    // so a live WAL database is read from a committed snapshot.
    let uri = crate::ops::backup::read_only_uri(&database_path);
    let conn = Connection::open_with_flags(
        uri,
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(database_error("open the database read-only"))?;
    conn.busy_timeout(Duration::from_secs(5))
        .map_err(database_error("set the busy timeout"))?;
    conn.execute_batch("PRAGMA query_only = ON")
        .map_err(database_error("enable query-only mode"))?;
    Ok(conn)
}

/// Generates the report for the last `days` days ending at
/// `now_unix_millis`. Both window bounds are inclusive.
pub fn generate_report(
    data_dir: &Path,
    days: u32,
    now_unix_millis: i64,
) -> Result<Report, ReviewReportError> {
    if !(MIN_DAYS..=MAX_DAYS).contains(&days) {
        return Err(ReviewReportError::InvalidDays(days));
    }
    let now_secs = now_unix_millis.div_euclid(1_000);
    let window_start_secs = now_secs - i64::from(days) * 86_400;
    let seven_days_ago_secs = now_secs - SEVEN_DAYS_SECS;

    let mut conn = open_read_only(data_dir)?;
    // One read transaction, so that every number comes from the same snapshot while the server
    // keeps writing.
    let conn = conn
        .transaction()
        .map_err(database_error("begin the read transaction"))?;
    let version =
        migrations::current_version(&conn).map_err(database_error("read the schema version"))?;
    if version != LATEST_SCHEMA_VERSION {
        return Err(ReviewReportError::UnsupportedSchema(version));
    }

    let mut by_org: BTreeMap<String, Accumulator> = BTreeMap::new();
    // Organizations are the union of artifact/feedback orgs and outbox
    // tenants, so an organization with only deliveries still appears.
    let mut org_stmt = conn
        .prepare(
            "SELECT org FROM artifacts \
             UNION SELECT org FROM feedback \
             UNION SELECT tenant FROM provider_delivery_outbox \
             ORDER BY 1",
        )
        .map_err(database_error("list organizations"))?;
    let org_rows = org_stmt
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(database_error("list organizations"))?;
    for row in org_rows {
        let org = row.map_err(database_error("list organizations"))?;
        by_org.entry(org).or_default();
    }
    drop(org_stmt);

    // (a) and (c): artifacts published in the window, with their earliest
    // top-level thread and earliest resolved top-level thread, whenever
    // those occurred. First publication is `created_at`; updates leave it
    // alone. Archived and hidden artifacts are included.
    let mut artifact_stmt = conn
        .prepare(
            "SELECT a.org, \
                    CAST(strftime('%s', a.created_at) AS INTEGER), \
                    (SELECT CAST(strftime('%s', MIN(f.created_at)) AS INTEGER) \
                     FROM feedback f \
                     WHERE f.artifact_id = a.id AND f.org = a.org AND f.parent_id IS NULL), \
                    (SELECT CAST(strftime('%s', MIN(f.resolved_at)) AS INTEGER) \
                     FROM feedback f \
                     WHERE f.artifact_id = a.id AND f.org = a.org \
                       AND f.parent_id IS NULL AND f.resolved_at IS NOT NULL) \
             FROM artifacts a \
             WHERE a.created_at >= ?1 AND a.created_at <= ?2 \
             ORDER BY a.org, a.created_at, a.id",
        )
        .map_err(database_error("query published artifacts"))?;
    let artifact_rows = artifact_stmt
        .query_map(
            params![
                crate::config::format_sqlite_datetime(window_start_secs),
                crate::config::format_sqlite_datetime(now_secs)
            ],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<i64>>(1)?,
                    row.get::<_, Option<i64>>(2)?,
                    row.get::<_, Option<i64>>(3)?,
                ))
            },
        )
        .map_err(database_error("query published artifacts"))?;
    for row in artifact_rows {
        let (org, published, first_thread, first_resolved) =
            row.map_err(database_error("query published artifacts"))?;
        let acc = by_org.entry(org).or_default();
        acc.published += 1;
        if first_thread.is_some() {
            acc.with_at_least_one_thread += 1;
        }
        if let Some(duration) = hours_between(published, first_thread) {
            acc.first_thread_hours.push(duration);
        }
        if let Some(duration) = hours_between(published, first_resolved) {
            acc.first_resolved_hours.push(duration);
        }
    }
    drop(artifact_stmt);

    // (b): top-level threads opened in the window. Replies (parent_id set)
    // are not threads. `resolved` means `resolved_at` is set at report time;
    // reopening clears it, so no earlier resolution is visible.
    let mut thread_stmt = conn
        .prepare(
            "SELECT org, \
                    CAST(strftime('%s', created_at) AS INTEGER), \
                    CAST(strftime('%s', resolved_at) AS INTEGER), \
                    (anchor_x IS NOT NULL AND anchor_y IS NOT NULL) \
             FROM feedback \
             WHERE parent_id IS NULL AND created_at >= ?1 AND created_at <= ?2 \
             ORDER BY org, created_at, id",
        )
        .map_err(database_error("query opened threads"))?;
    let thread_rows = thread_stmt
        .query_map(
            params![
                crate::config::format_sqlite_datetime(window_start_secs),
                crate::config::format_sqlite_datetime(now_secs)
            ],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<i64>>(1)?,
                    row.get::<_, Option<i64>>(2)?,
                    row.get::<_, bool>(3)?,
                ))
            },
        )
        .map_err(database_error("query opened threads"))?;
    for row in thread_rows {
        let (org, created, resolved, anchored) =
            row.map_err(database_error("query opened threads"))?;
        let acc = by_org.entry(org).or_default();
        acc.threads_opened += 1;
        if anchored {
            acc.threads_anchored += 1;
        }
        match resolved {
            Some(resolved_secs) => {
                acc.threads_resolved += 1;
                if let Some(duration) = hours_between(created, Some(resolved_secs)) {
                    acc.resolution_hours.push(duration);
                }
            }
            None if created.is_some_and(|created| created < seven_days_ago_secs) => {
                acc.threads_open_older_than_7_days += 1;
            }
            None => {}
        }
    }
    drop(thread_stmt);

    // (d): outbox rows created in the window. `created_at` is epoch
    // milliseconds; the window is converted to the same unit. This binary
    // prunes no outbox rows, so counts cover every retained row.
    let mut delivery_stmt = conn
        .prepare(
            "SELECT tenant, state FROM provider_delivery_outbox \
             WHERE created_at >= ?1 AND created_at <= ?2 \
             ORDER BY tenant, created_at, id",
        )
        .map_err(database_error("query Discord deliveries"))?;
    let delivery_rows = delivery_stmt
        .query_map(params![window_start_secs * 1_000, now_unix_millis], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(database_error("query Discord deliveries"))?;
    for row in delivery_rows {
        let (tenant, state) = row.map_err(database_error("query Discord deliveries"))?;
        let acc = by_org.entry(tenant).or_default();
        acc.deliveries_created += 1;
        match state.as_str() {
            "accepted" => acc.deliveries_accepted += 1,
            "dead_letter" => acc.deliveries_dead_letter += 1,
            _ => acc.deliveries_still_waiting += 1,
        }
    }
    drop(delivery_stmt);

    let mut total = Accumulator::default();
    let mut organizations = Vec::with_capacity(by_org.len());
    for (org, acc) in by_org {
        total.merge(&acc);
        organizations.push(acc.into_metrics(Some(org)));
    }

    Ok(Report {
        generated_at: format_rfc3339(now_secs),
        window_days: days,
        window_start: format_rfc3339(window_start_secs),
        percentile_method: "nearest-rank",
        notes: vec![
            "Durations are hours rounded to one decimal; negative durations are counted as 0.",
            "Percentiles use the nearest-rank method: rank ceil(p * n) into the sorted sample; a percentile over no values is null.",
            "Artifacts are attributed to their current organization. Feedback follows the artifact on an organization move; outbox rows keep the tenant stored at enqueue time.",
            "Deleted artifacts and their feedback are gone from the database, so they are not counted.",
            "Resolved means resolved_at is set at report time. Reopening clears resolved_at, so earlier resolutions are not stored and cannot be reported.",
            "First thread and first resolved thread are the earliest top-level feedback rows in the database, not only rows in the window.",
            "The outbox has no retention pruning in this binary, so delivery counts cover every retained row created in the window.",
            "Archived and hidden artifacts are included.",
        ],
        not_measurable: vec![
            NotMeasurable {
                metric: "stale anchors",
                reason: "Only the browser can work out whether an anchor still matches the current artifact body; the database stores anchor coordinates, not a staleness result.",
            },
            NotMeasurable {
                metric: "approvals",
                reason: "There is no approval concept or approval record stored.",
            },
        ],
        organizations,
        total: total.into_metrics(None),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::persistence::migrations::{self, MigrationContext};
    use rusqlite::{Connection, params};
    use std::path::PathBuf;

    /// 2026-12-29 12:00:00 UTC.
    const NOW_SECS: i64 = 1_798_545_600;
    const NOW_MS: i64 = NOW_SECS * 1_000;

    struct Fixture {
        data_dir: PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
            let data_dir = std::env::temp_dir().join(format!(
                "artifact-review-report-{}-{}",
                std::process::id(),
                nanoid::nanoid!(12)
            ));
            std::fs::create_dir_all(&data_dir).unwrap();
            let mut conn = Connection::open(data_dir.join("artifacts.db")).unwrap();
            conn.execute_batch("PRAGMA foreign_keys=ON").unwrap();
            migrations::apply(&mut conn, &MigrationContext::empty()).unwrap();
            Self { data_dir }
        }

        fn conn(&self) -> Connection {
            let conn = Connection::open(self.data_dir.join("artifacts.db")).unwrap();
            conn.execute_batch("PRAGMA foreign_keys=ON").unwrap();
            conn
        }

        fn artifact(&self, id: &str, org: &str, created_at: &str, hidden: bool, archived: bool) {
            self.conn()
                .execute(
                    "INSERT INTO artifacts (id, client_id, org, title, created_at, updated_at, hidden, archived_at) \
                     VALUES (?1, 'publisher', ?2, 'Title', ?3, ?3, ?4, ?5)",
                    params![
                        id,
                        org,
                        created_at,
                        i64::from(hidden),
                        archived.then(|| created_at.to_owned())
                    ],
                )
                .unwrap();
        }

        /// A top-level thread unless `parent_id` is given. Anchored means both
        /// `anchor_x` and `anchor_y` are set, as the notification projection defines it.
        #[allow(clippy::too_many_arguments)]
        fn feedback(
            &self,
            id: &str,
            artifact_id: &str,
            org: &str,
            created_at: &str,
            resolved_at: Option<&str>,
            anchored: bool,
            parent_id: Option<&str>,
            discord: bool,
        ) {
            self.conn()
                .execute(
                    "INSERT INTO feedback (id, artifact_id, org, viewer_email, body, artifact_revision, \
                     parent_id, anchor_x, anchor_y, created_at, resolved_at, resolved_by, \
                     author_source, external_author_id, external_author_display) \
                     VALUES (?1, ?2, ?3, ?4, 'comment', 1, ?5, ?6, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                    params![
                        id,
                        artifact_id,
                        org,
                        (!discord).then(|| "person@example.com".to_owned()),
                        parent_id,
                        anchored.then_some(0.5_f64),
                        created_at,
                        resolved_at,
                        resolved_at.map(|_| "resolver"),
                        if discord { "discord" } else { "artifact" },
                        discord.then(|| "discord-user-1".to_owned()),
                        discord.then(|| "Discord User".to_owned()),
                    ],
                )
                .unwrap();
        }

        fn outbox(&self, id: &str, tenant: &str, created_ms: i64, state: &str) {
            if state == "blocked" {
                self.conn()
                    .execute(
                        "INSERT INTO artifact_durability_intents (id, artifact_id, operation, state) \
                         VALUES (?1, 'a', 'publish', 'prepared')",
                        [format!("intent-{id}")],
                    )
                    .unwrap();
            }
            self.conn()
                .execute(
                    "INSERT INTO provider_delivery_outbox (id, provider, event_id, tenant, event_type, \
                     target_key, bucket_id, secret_ref, payload, payload_sha256, durability_intent_id, \
                     state, next_attempt_at, created_at, updated_at, lease_owner, lease_expires_at, lease_token) \
                     VALUES (?1, 'discord', ?2, ?3, 'published', 'target', 'target', 'webhook:ref', \
                     x'7b7d', ?4, ?5, ?6, ?7, ?7, ?7, ?8, ?9, ?10)",
                    params![
                        id,
                        format!("event-{id}"),
                        tenant,
                        "a".repeat(64),
                        (state == "blocked").then(|| format!("intent-{id}")),
                        state,
                        created_ms,
                        (state == "leased").then_some("worker"),
                        (state == "leased").then_some(created_ms + 60_000),
                        (state == "leased").then(|| format!("token-{id}")),
                    ],
                )
                .unwrap();
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.data_dir);
        }
    }

    fn ms_days_before(days: i64) -> i64 {
        NOW_MS - days * 86_400_000
    }

    fn org<'a>(report: &'a Report, name: &str) -> &'a OrgMetrics {
        report
            .organizations
            .iter()
            .find(|entry| entry.organization.as_deref() == Some(name))
            .unwrap_or_else(|| panic!("missing organization {name} in {report:?}"))
    }

    fn stats(median: Option<f64>, p90: Option<f64>) -> PercentileStats {
        PercentileStats { median, p90 }
    }

    #[test]
    fn percentile_is_nearest_rank_not_an_average() {
        assert_eq!(percentile(&[], 0.5), None);
        assert_eq!(percentile(&[10.0], 0.5), Some(10.0));
        assert_eq!(percentile(&[10.0], 0.9), Some(10.0));
        // Nearest-rank: rank = ceil(p * n). For two values the median is the
        // first (lower) value, not 15.0.
        assert_eq!(percentile(&[10.0, 20.0], 0.5), Some(10.0));
        assert_eq!(percentile(&[10.0, 20.0], 0.9), Some(20.0));
        assert_eq!(percentile(&[40.0, 10.0, 30.0, 20.0], 0.5), Some(20.0));
        assert_eq!(percentile(&[40.0, 10.0, 30.0, 20.0], 0.9), Some(40.0));
    }

    #[test]
    fn parse_days_accepts_1_to_3650_only() {
        assert_eq!(parse_days("1").unwrap(), 1);
        assert_eq!(parse_days("30").unwrap(), 30);
        assert_eq!(parse_days("3650").unwrap(), 3650);
        for invalid in [
            "",
            "0",
            "3651",
            "-1",
            "+30",
            "1.5",
            " 30",
            "thirty",
            "999999999999999999999",
        ] {
            assert!(parse_days(invalid).is_err(), "{invalid:?}");
        }
    }

    #[test]
    fn empty_database_reports_zeroes_and_null_percentiles() {
        let fixture = Fixture::new();
        let report = generate_report(&fixture.data_dir, 30, NOW_MS).unwrap();
        assert_eq!(report.window_days, 30);
        assert_eq!(report.generated_at, "2026-12-29T12:00:00Z");
        assert_eq!(report.window_start, "2026-11-29T12:00:00Z");
        assert!(report.organizations.is_empty());
        let total = &report.total;
        assert_eq!(total.artifacts.published, 0);
        assert_eq!(total.artifacts.with_at_least_one_thread, 0);
        assert_eq!(
            total.artifacts.time_to_first_thread_hours,
            stats(None, None)
        );
        assert_eq!(total.threads.opened, 0);
        assert_eq!(total.threads.anchored, 0);
        assert_eq!(total.threads.resolved, 0);
        assert_eq!(total.threads.time_to_resolution_hours, stats(None, None));
        assert_eq!(total.threads.open_older_than_7_days, 0);
        assert_eq!(total.time_to_first_resolved_thread_hours, stats(None, None));
        assert_eq!(total.discord_deliveries.created, 0);
        assert_eq!(total.discord_deliveries.accepted, 0);
        assert_eq!(total.discord_deliveries.dead_letter, 0);
        assert_eq!(total.discord_deliveries.still_waiting, 0);
    }

    #[test]
    fn hand_computed_two_organization_fixture() {
        let fixture = Fixture::new();
        // Alpha artifacts. A1 hidden, A2 archived, A4 exactly at now, A5 exactly
        // at the window start, A0 before the window.
        fixture.artifact("a1", "alpha", "2026-12-01 12:00:00", true, false);
        fixture.artifact("a2", "alpha", "2026-12-10 12:00:00", false, true);
        fixture.artifact("a3", "alpha", "2026-12-20 12:00:00", false, false);
        fixture.artifact("a4", "alpha", "2026-12-29 12:00:00", false, false);
        fixture.artifact("a5", "alpha", "2026-11-29 12:00:00", false, false);
        fixture.artifact("a0", "alpha", "2026-11-28 12:00:00", false, false);
        // Beta artifacts.
        fixture.artifact("b1", "beta", "2026-12-15 12:00:00", false, false);
        fixture.artifact("b2", "beta", "2026-12-29 11:00:00", false, false);
        fixture.artifact("b0", "beta", "2026-11-10 12:00:00", false, false);

        // Alpha threads. t1: 6h after a1, resolved 18h later (24h after a1).
        fixture.feedback(
            "t1",
            "a1",
            "alpha",
            "2026-12-01 18:00:00",
            Some("2026-12-02 12:00:00"),
            true,
            None,
            false,
        );
        // A reply to t1, resolved: replies are not threads and must not count.
        fixture.feedback(
            "r1",
            "a1",
            "alpha",
            "2026-12-01 19:00:00",
            Some("2026-12-01 20:00:00"),
            false,
            Some("t1"),
            false,
        );
        // t2: Discord thread, 2h after a2, still open and older than 7 days.
        fixture.feedback(
            "t2",
            "a2",
            "alpha",
            "2026-12-10 14:00:00",
            None,
            false,
            None,
            true,
        );
        // t5: 1h after a5, resolved 24h later (25h after a5).
        fixture.feedback(
            "t5",
            "a5",
            "alpha",
            "2026-11-29 13:00:00",
            Some("2026-11-30 13:00:00"),
            false,
            None,
            false,
        );
        // t0: on pre-window a0, opened in the window, resolved 24h later.
        fixture.feedback(
            "t0",
            "a0",
            "alpha",
            "2026-12-05 12:00:00",
            Some("2026-12-06 12:00:00"),
            true,
            None,
            false,
        );
        fixture.feedback(
            "t6",
            "a3",
            "alpha",
            "2026-12-28 12:00:00",
            None,
            false,
            None,
            false,
        );
        // Exactly 7 days old: not older than 7 days.
        fixture.feedback(
            "t7",
            "a3",
            "alpha",
            "2026-12-22 12:00:00",
            None,
            true,
            None,
            false,
        );
        // One hour older than 7 days.
        fixture.feedback(
            "t8",
            "a3",
            "alpha",
            "2026-12-22 11:00:00",
            None,
            false,
            None,
            false,
        );
        // Resolved then reopened: stored resolved_at is NULL, so it is open
        // and has no resolution sample.
        fixture.feedback(
            "t9",
            "a2",
            "alpha",
            "2026-12-15 12:00:00",
            None,
            true,
            None,
            false,
        );
        // Exactly at the window start, resolved at once.
        fixture.feedback(
            "t10",
            "a0",
            "alpha",
            "2026-11-29 12:00:00",
            Some("2026-11-29 12:00:00"),
            true,
            None,
            false,
        );

        // Beta thread: 10h after b1, resolved 24h later (34h after b1).
        fixture.feedback(
            "u1",
            "b1",
            "beta",
            "2026-12-15 22:00:00",
            Some("2026-12-16 22:00:00"),
            true,
            None,
            false,
        );
        // Pre-window beta thread: not opened in the window.
        fixture.feedback(
            "u0",
            "b0",
            "beta",
            "2026-11-01 12:00:00",
            None,
            true,
            None,
            false,
        );

        fixture.outbox("o1", "alpha", ms_days_before(30), "accepted");
        fixture.outbox("o2", "alpha", ms_days_before(28), "dead_letter");
        fixture.outbox("o3", "alpha", ms_days_before(27), "ready");
        fixture.outbox("o4", "alpha", ms_days_before(26), "leased");
        fixture.outbox("o5", "alpha", ms_days_before(25), "retry");
        fixture.outbox("o6", "alpha", ms_days_before(24), "blocked");
        fixture.outbox("o7", "alpha", ms_days_before(31), "accepted");
        fixture.outbox("o8", "alpha", NOW_MS + 1_000, "accepted");
        fixture.outbox("p1", "beta", ms_days_before(19), "accepted");
        fixture.outbox("p2", "beta", ms_days_before(18), "dead_letter");

        let report = generate_report(&fixture.data_dir, 30, NOW_MS).unwrap();

        let alpha = org(&report, "alpha");
        assert_eq!(alpha.artifacts.published, 5);
        assert_eq!(alpha.artifacts.with_at_least_one_thread, 4);
        // First-thread hours: a1 6.0, a2 2.0, a3 47.0 (t8), a5 1.0 -> [1, 2, 6, 47].
        assert_eq!(
            alpha.artifacts.time_to_first_thread_hours,
            stats(Some(2.0), Some(47.0))
        );
        // First-resolved hours: a1 24.0, a5 25.0 -> median is the lower value.
        assert_eq!(
            alpha.time_to_first_resolved_thread_hours,
            stats(Some(24.0), Some(25.0))
        );
        // Opened: t1, t2, t5, t0, t6, t7, t8, t9, t10.
        assert_eq!(alpha.threads.opened, 9);
        // Anchored: t1, t0, t7, t9, t10.
        assert_eq!(alpha.threads.anchored, 5);
        // Resolved now: t1, t5, t0, t10 (t9 was reopened).
        assert_eq!(alpha.threads.resolved, 4);
        // Resolution hours: t1 18, t5 24, t0 24, t10 0 -> [0, 18, 24, 24].
        assert_eq!(
            alpha.threads.time_to_resolution_hours,
            stats(Some(18.0), Some(24.0))
        );
        // Open and older than 7 days: t2, t8, t9 (not t6, not exactly-7-days t7).
        assert_eq!(alpha.threads.open_older_than_7_days, 3);
        assert_eq!(alpha.discord_deliveries.created, 6);
        assert_eq!(alpha.discord_deliveries.accepted, 1);
        assert_eq!(alpha.discord_deliveries.dead_letter, 1);
        assert_eq!(alpha.discord_deliveries.still_waiting, 4);

        let beta = org(&report, "beta");
        assert_eq!(beta.artifacts.published, 2);
        assert_eq!(beta.artifacts.with_at_least_one_thread, 1);
        assert_eq!(
            beta.artifacts.time_to_first_thread_hours,
            stats(Some(10.0), Some(10.0))
        );
        assert_eq!(
            beta.time_to_first_resolved_thread_hours,
            stats(Some(34.0), Some(34.0))
        );
        assert_eq!(beta.threads.opened, 1);
        assert_eq!(beta.threads.anchored, 1);
        assert_eq!(beta.threads.resolved, 1);
        assert_eq!(
            beta.threads.time_to_resolution_hours,
            stats(Some(24.0), Some(24.0))
        );
        assert_eq!(beta.threads.open_older_than_7_days, 0);
        assert_eq!(beta.discord_deliveries.created, 2);
        assert_eq!(beta.discord_deliveries.accepted, 1);
        assert_eq!(beta.discord_deliveries.dead_letter, 1);
        assert_eq!(beta.discord_deliveries.still_waiting, 0);

        let total = &report.total;
        assert_eq!(total.artifacts.published, 7);
        assert_eq!(total.artifacts.with_at_least_one_thread, 5);
        // [1, 2, 6, 10, 47]: median rank 3, p90 rank 5.
        assert_eq!(
            total.artifacts.time_to_first_thread_hours,
            stats(Some(6.0), Some(47.0))
        );
        // [24, 25, 34]: median rank 2, p90 rank 3.
        assert_eq!(
            total.time_to_first_resolved_thread_hours,
            stats(Some(25.0), Some(34.0))
        );
        assert_eq!(total.threads.opened, 10);
        assert_eq!(total.threads.anchored, 6);
        assert_eq!(total.threads.resolved, 5);
        // [0, 18, 24, 24, 24]: median rank 3, p90 rank 5.
        assert_eq!(
            total.threads.time_to_resolution_hours,
            stats(Some(24.0), Some(24.0))
        );
        assert_eq!(total.threads.open_older_than_7_days, 3);
        assert_eq!(total.discord_deliveries.created, 8);
        assert_eq!(total.discord_deliveries.accepted, 2);
        assert_eq!(total.discord_deliveries.dead_letter, 2);
        assert_eq!(total.discord_deliveries.still_waiting, 4);
    }

    #[test]
    fn moved_artifact_attributes_to_current_org_but_outbox_keeps_tenant() {
        let fixture = Fixture::new();
        // Post-move state: the artifact and its feedback carry the target org,
        // while the outbox row keeps the tenant it was enqueued under.
        fixture.artifact("moved", "beta", "2026-12-12 12:00:00", false, false);
        fixture.feedback(
            "mt",
            "moved",
            "beta",
            "2026-12-12 13:00:00",
            None,
            true,
            None,
            false,
        );
        fixture.outbox("mo", "alpha", ms_days_before(17), "accepted");

        let report = generate_report(&fixture.data_dir, 30, NOW_MS).unwrap();
        assert_eq!(org(&report, "beta").artifacts.published, 1);
        assert_eq!(org(&report, "beta").threads.opened, 1);
        assert_eq!(org(&report, "alpha").artifacts.published, 0);
        assert_eq!(org(&report, "alpha").threads.opened, 0);
        assert_eq!(org(&report, "alpha").discord_deliveries.created, 1);
        assert_eq!(org(&report, "alpha").discord_deliveries.accepted, 1);
    }

    #[test]
    fn negative_durations_clamp_to_zero() {
        let fixture = Fixture::new();
        fixture.artifact("neg", "alpha", "2026-12-10 12:00:00", false, false);
        // Thread and resolution both precede publication by an hour.
        fixture.feedback(
            "nt",
            "neg",
            "alpha",
            "2026-12-10 11:00:00",
            Some("2026-12-10 11:00:00"),
            false,
            None,
            false,
        );
        let report = generate_report(&fixture.data_dir, 30, NOW_MS).unwrap();
        let alpha = org(&report, "alpha");
        assert_eq!(
            alpha.artifacts.time_to_first_thread_hours,
            stats(Some(0.0), Some(0.0))
        );
        assert_eq!(
            alpha.time_to_first_resolved_thread_hours,
            stats(Some(0.0), Some(0.0))
        );
        assert_eq!(
            alpha.threads.time_to_resolution_hours,
            stats(Some(0.0), Some(0.0))
        );
    }

    #[test]
    fn missing_database_is_an_error_and_creates_nothing() {
        let data_dir = std::env::temp_dir().join(format!(
            "artifact-review-report-missing-{}-{}",
            std::process::id(),
            nanoid::nanoid!(12)
        ));
        std::fs::create_dir_all(&data_dir).unwrap();
        let result = generate_report(&data_dir, 30, NOW_MS);
        assert!(matches!(
            result,
            Err(ReviewReportError::DatabaseNotFound(_))
        ));
        assert!(!data_dir.join("artifacts.db").exists());
        let _ = std::fs::remove_dir_all(&data_dir);
    }

    #[test]
    fn older_schema_is_rejected_without_migrating() {
        let data_dir = std::env::temp_dir().join(format!(
            "artifact-review-report-old-{}-{}",
            std::process::id(),
            nanoid::nanoid!(12)
        ));
        std::fs::create_dir_all(&data_dir).unwrap();
        let mut conn = Connection::open(data_dir.join("artifacts.db")).unwrap();
        migrations::migrate_through(&mut conn, &MigrationContext::empty(), 1).unwrap();
        drop(conn);
        let result = generate_report(&data_dir, 30, NOW_MS);
        assert!(matches!(
            result,
            Err(ReviewReportError::UnsupportedSchema(1))
        ));
        let conn = Connection::open(data_dir.join("artifacts.db")).unwrap();
        assert_eq!(migrations::current_version(&conn).unwrap(), 1);
        let _ = std::fs::remove_dir_all(&data_dir);
    }

    #[test]
    fn report_works_while_a_writer_holds_an_open_transaction() {
        let fixture = Fixture::new();
        fixture.artifact("committed", "alpha", "2026-12-20 12:00:00", false, false);
        // The server keeps its database in WAL mode.
        let mut writer = fixture.conn();
        writer
            .execute_batch("PRAGMA journal_mode=WAL; PRAGMA busy_timeout=0")
            .unwrap();
        let open = writer
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .unwrap();
        open.execute(
            "INSERT INTO artifacts (id, client_id, org, title, created_at, updated_at) \
             VALUES ('pending', 'publisher', 'beta', 'Title', '2026-12-21 12:00:00', '2026-12-21 12:00:00')",
            [],
        )
        .unwrap();
        let during = generate_report(&fixture.data_dir, 30, NOW_MS).unwrap();
        assert_eq!(during.total.artifacts.published, 1);
        assert_eq!(during.organizations.len(), 1);
        open.commit().unwrap();
        let after = generate_report(&fixture.data_dir, 30, NOW_MS).unwrap();
        assert_eq!(after.total.artifacts.published, 2);
        assert_eq!(after.organizations.len(), 2);
    }

    #[test]
    fn report_opens_read_only_and_leaves_the_file_alone() {
        let fixture = Fixture::new();
        fixture.artifact("ro", "alpha", "2026-12-01 12:00:00", false, false);
        let before = std::fs::read(fixture.data_dir.join("artifacts.db")).unwrap();
        let report = generate_report(&fixture.data_dir, 30, NOW_MS).unwrap();
        assert_eq!(report.total.artifacts.published, 1);
        let after = std::fs::read(fixture.data_dir.join("artifacts.db")).unwrap();
        assert_eq!(before, after);
        assert!(!fixture.data_dir.join("artifacts.db-wal").exists());
        assert!(!fixture.data_dir.join("artifacts.db-shm").exists());
    }
}
