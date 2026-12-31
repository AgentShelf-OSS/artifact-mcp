//! Push-source snapshot and event store.
use super::DataError;
use super::error::interact;
use super::{DataBroker, Event, MAX_BYTES, MAX_EVENTS, validate::valid_event_text};
use rusqlite::{Connection, OptionalExtension};
use serde_json::Value;

/// Largest number of events one push replay batch returns.
const BATCH_MAX_EVENTS: usize = 100;
/// Largest amount of serialized JSON one push replay batch returns.
/// A batch always holds at least one event, however large.
const BATCH_MAX_BYTES: usize = 1024 * 1024;

impl DataBroker {
    pub async fn set_snapshot(
        &self,
        id: &str,
        binding: &str,
        key: &str,
        value: Value,
    ) -> Result<u64, DataError> {
        let raw = serde_json::to_string(&value).map_err(|_| DataError::BadParams)?;
        if raw.len() > 256 * 1024 {
            return Err(DataError::TooLarge);
        }
        let _guard = self.writes.lock().await;
        let (b, s) = self.binding_source(id, binding, None).await?;
        if s.kind != "push"
            || !b.operations.iter().any(|n| {
                s.operations
                    .get(n)
                    .is_some_and(|o| o.key.as_deref().unwrap_or(n) == key)
            })
        {
            return Err(DataError::NotFound);
        }
        if let Some(pool) = &self.pool {
            let a = id.to_owned();
            let b = binding.to_owned();
            let k = key.to_owned();
            return interact(pool,move|c|{
                c.query_row("INSERT INTO artifact_data_snapshots(artifact_id,binding,key,value,revision,updated_at) VALUES(?1,?2,?3,?4,1,datetime('now')) ON CONFLICT(artifact_id,binding,key) DO UPDATE SET value=excluded.value,revision=revision+1,updated_at=excluded.updated_at RETURNING revision",(&a,&b,&k,&raw),|r|r.get::<_,i64>(0).map(|v|v as u64)).map_err(|error| DataError::internal("set snapshot", error))
            }).await;
        }
        let mut memory = self.memory.write().await;
        let k = (id.into(), binding.into(), key.into());
        let revision = memory.snapshots.get(&k).map_or(1, |(r, _)| r + 1);
        memory.snapshots.insert(k, (revision, value));
        Ok(revision)
    }
    pub async fn append_events(
        &self,
        id: &str,
        binding: &str,
        sub: &str,
        items: Vec<Event>,
    ) -> Result<(usize, usize), DataError> {
        if items.len() > 100
            || items
                .iter()
                .any(|e| !valid_event_text(&e.id) || !valid_event_text(&e.event))
        {
            return Err(DataError::BadParams);
        }
        if serde_json::to_vec(&items)
            .map_err(|_| DataError::BadParams)?
            .len()
            > MAX_BYTES
        {
            return Err(DataError::TooLarge);
        }
        let _guard = self.writes.lock().await;
        let (b, s) = self.binding_source(id, binding, None).await?;
        if s.kind != "push" || !b.subscriptions.iter().any(|n| n == sub) {
            return Err(DataError::NotFound);
        }
        if let Some(pool) = &self.pool {
            let a = id.to_owned();
            let b = binding.to_owned();
            let sub = sub.to_owned();
            return interact(pool,move|c|{
                let t=c.transaction().map_err(|error| DataError::internal("append events", error))?;let mut accepted=0;
                for e in &items {
                    let raw=serde_json::to_string(&e.data).map_err(|error| DataError::internal("append events", error))?;
                    accepted+=t.execute("INSERT OR IGNORE INTO artifact_data_events(artifact_id,binding,subscription,event_id,event_name,data,created_at) VALUES(?1,?2,?3,?4,?5,?6,datetime('now'))",(&a,&b,&sub,&e.id,&e.event,&raw)).map_err(|error| DataError::internal("append events", error))?;
                }
                t.execute("DELETE FROM artifact_data_events WHERE artifact_id=?1 AND binding=?2 AND subscription=?3 AND rowid NOT IN(SELECT rowid FROM artifact_data_events WHERE artifact_id=?1 AND binding=?2 AND subscription=?3 ORDER BY rowid DESC LIMIT 1000)",(&a,&b,&sub)).map_err(|error| DataError::internal("append events", error))?;
                t.commit().map_err(|error| DataError::internal("append events", error))?;Ok((accepted,items.len()-accepted))
            }).await;
        }
        let mut memory = self.memory.write().await;
        let list = memory
            .events
            .entry((id.into(), binding.into(), sub.into()))
            .or_default();
        let mut accepted = 0;
        for e in &items {
            if !list.iter().any(|x| x.id == e.id) {
                list.push(e.clone());
                accepted += 1;
            }
        }
        if list.len() > MAX_EVENTS {
            list.drain(..list.len() - MAX_EVENTS);
        }
        Ok((accepted, items.len() - accepted))
    }
    /// One bounded batch after `cursor`: at most `BATCH_MAX_EVENTS`
    /// events and about `BATCH_MAX_BYTES` of JSON, always at least one
    /// event. `more` says another batch may follow at once, because
    /// the batch stopped on a limit rather than at the last retained
    /// event; when `more` is false the caller waits its usual poll
    /// interval. A gap (a cursor with no retained event) returns the
    /// first batch of retained events.
    pub(super) async fn stored_events_batch(
        &self,
        id: &str,
        binding: &str,
        sub: &str,
        cursor: Option<&str>,
    ) -> Result<(Vec<Event>, bool, bool), DataError> {
        if let Some(pool) = &self.pool {
            let a = id.to_owned();
            let b = binding.to_owned();
            let s = sub.to_owned();
            let cursor = cursor.map(str::to_owned);
            return interact(pool, move |c| {
                let tx = c
                    .transaction()
                    .map_err(|error| DataError::internal("stored events", error))?;
                let (after_rowid, gap) = match &cursor {
                    Some(cursor_id) => {
                        let rowid = tx
                            .query_row(
                                "SELECT rowid FROM artifact_data_events WHERE artifact_id=?1 AND binding=?2 AND subscription=?3 AND event_id=?4",
                                (&a, &b, &s, cursor_id),
                                |r| r.get::<_, i64>(0),
                            )
                            .optional()
                            .map_err(|error| DataError::internal("stored events", error))?;
                        match rowid {
                            Some(rowid) => (rowid, false),
                            None => (0, true),
                        }
                    }
                    None => (0, false),
                };
                let (events, more) = read_batch(&tx, &a, &b, &s, after_rowid)?;
                Ok((events, gap, more))
            })
            .await;
        }
        // Hold the read lock across the position search and the slice,
        // so an append cannot change the list between the two.
        let memory = self.memory.read().await;
        let Some(list) = memory.events.get(&(id.into(), binding.into(), sub.into())) else {
            return Ok((Vec::new(), cursor.is_some(), false));
        };
        let (start, gap) = match cursor {
            Some(previous) => match list.iter().position(|e| e.id.as_str() == previous) {
                Some(pos) => (pos + 1, false),
                None => (0, true),
            },
            None => (0, false),
        };
        let rows = list[start..].iter().map(|event| {
            let size = serde_json::to_string(&event.data)
                .map_err(|error| DataError::internal("stored events", error))?
                .len();
            Ok((size, event))
        });
        let (events, more) = take_batch(rows, |event| Ok(event.clone()))?;
        Ok((events, gap, more))
    }
}

/// Takes rows of (size, row) until a batch is full, and tells whether another row follows. The
/// caller passes a lazy iterator: rows behind the batch are neither read nor parsed.
fn take_batch<T>(
    rows: impl Iterator<Item = Result<(usize, T), DataError>>,
    event: impl Fn(T) -> Result<Event, DataError>,
) -> Result<(Vec<Event>, bool), DataError> {
    let mut out = Vec::new();
    let mut bytes = 0;
    for row in rows {
        let (size, row) = row?;
        if !out.is_empty() && (out.len() >= BATCH_MAX_EVENTS || bytes + size > BATCH_MAX_BYTES) {
            return Ok((out, true));
        }
        bytes += size;
        out.push(event(row)?);
    }
    Ok((out, false))
}

fn read_batch(
    conn: &Connection,
    artifact_id: &str,
    binding: &str,
    subscription: &str,
    after_rowid: i64,
) -> Result<(Vec<Event>, bool), DataError> {
    let mut stmt = conn
        .prepare("SELECT event_id,event_name,data FROM artifact_data_events WHERE artifact_id=?1 AND binding=?2 AND subscription=?3 AND rowid>?4 ORDER BY rowid LIMIT ?5")
        .map_err(|error| DataError::internal("stored events", error))?;
    // One row more than a batch holds shows whether another batch follows.
    let limit = BATCH_MAX_EVENTS as i64 + 1;
    let rows = stmt
        .query_map(
            (artifact_id, binding, subscription, after_rowid, limit),
            |row| {
                let raw = row.get::<_, String>(2)?;
                Ok((
                    raw.len(),
                    (row.get::<_, String>(0)?, row.get::<_, String>(1)?, raw),
                ))
            },
        )
        .map_err(|error| DataError::internal("stored events", error))?
        .map(|row| row.map_err(|error| DataError::internal("stored events", error)));
    take_batch(rows, |(id, event, raw)| {
        Ok(Event {
            id,
            event,
            data: serde_json::from_str(&raw)
                .map_err(|error| DataError::internal("stored events", error))?,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{Binding, BindingManifest};
    use crate::persistence::db::{Database, interact};
    use serde_json::json;
    use std::collections::BTreeMap;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    const SOURCES: &str = r#"{"sources":[{"id":"push","org":"acme","kind":"push","operations":{"status":{"key":"status"}},"subscriptions":{"events":{"transport":"push"}}}]}"#;

    struct TempDatabase(PathBuf);

    impl Drop for TempDatabase {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn memory_broker() -> DataBroker {
        DataBroker::from_json(SOURCES).unwrap()
    }

    async fn sqlite_broker() -> (TempDatabase, DataBroker) {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "artifact-mcp-data-events-{}-{nanos}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let pool = Database::open_at(&dir).unwrap();
        interact(&pool, |conn| {
            conn.execute(
                "INSERT OR IGNORE INTO orgs (name, label) VALUES ('acme', 'Test Org')",
                [],
            )
            .map_err(|_| crate::error::AppError::Internal)?;
            conn.execute(
                "INSERT INTO artifacts (id, client_id, org, title) VALUES ('artifact', 'publisher', 'acme', 'Data')",
                [],
            )
            .map_err(|_| crate::error::AppError::Internal)?;
            Ok(())
        })
        .await
        .unwrap();
        (
            TempDatabase(dir),
            DataBroker::from_json(SOURCES).unwrap().with_pool(pool),
        )
    }

    fn manifest() -> BindingManifest {
        BindingManifest {
            bindings: BTreeMap::from([(
                "reviews".into(),
                Binding {
                    source: "push".into(),
                    operations: vec!["status".into()],
                    subscriptions: vec!["events".into()],
                },
            )]),
        }
    }

    fn test_event(id: &str, n: u64) -> Event {
        Event {
            id: id.into(),
            event: "dashboard-event".into(),
            data: json!(n),
        }
    }

    fn ids(events: &[Event]) -> Vec<String> {
        events.iter().map(|e| e.id.clone()).collect()
    }

    async fn seed_three(broker: &DataBroker) {
        broker
            .set_bindings("artifact", manifest(), "acme")
            .await
            .unwrap();
        broker
            .append_events(
                "artifact",
                "reviews",
                "events",
                vec![
                    test_event("e1", 1),
                    test_event("e2", 2),
                    test_event("e3", 3),
                ],
            )
            .await
            .unwrap();
    }

    async fn assert_batch_limits(broker: &DataBroker) {
        seed_three(broker).await;
        // Retention keeps only the last 1,000 events, so the three
        // seed events are pruned. A batch takes at most 100 events;
        // the first nine batches are full and report more, the last
        // is not.
        for start in (0..1000_u64).step_by(100) {
            broker
                .append_events(
                    "artifact",
                    "reviews",
                    "events",
                    (start..start + 100)
                        .map(|n| test_event(&format!("r{n:04}"), n))
                        .collect(),
                )
                .await
                .unwrap();
        }
        let mut cursor: Option<String> = None;
        let mut seen = Vec::new();
        let mut batches = 0;
        loop {
            let (events, gap, more) = broker
                .stored_events_batch("artifact", "reviews", "events", cursor.as_deref())
                .await
                .unwrap();
            assert!(!gap);
            assert!(!events.is_empty());
            assert!(events.len() <= 100, "batch of {} events", events.len());
            batches += 1;
            if let Some(last) = events.last() {
                cursor = Some(last.id.clone());
            }
            seen.extend(events.into_iter().map(|e| e.id));
            if !more {
                break;
            }
            assert!(batches < 20, "batch loop did not terminate");
        }
        assert_eq!(seen.len(), 1000);
        assert_eq!(seen.first().unwrap(), "r0000");
        assert_eq!(seen.last().unwrap(), "r0999");
    }

    #[tokio::test]
    async fn memory_stored_events_batch_limits_to_100_and_reports_more() {
        assert_batch_limits(&memory_broker()).await;
    }

    #[tokio::test]
    async fn sqlite_stored_events_batch_limits_to_100_and_reports_more() {
        let (_dir, broker) = sqlite_broker().await;
        assert_batch_limits(&broker).await;
    }

    async fn assert_batch_exact_end_is_not_more(broker: &DataBroker) {
        broker
            .set_bindings("artifact", manifest(), "acme")
            .await
            .unwrap();
        // Exactly 100 events: the batch is full by count but nothing
        // follows, so the caller must wait instead of reading again.
        broker
            .append_events(
                "artifact",
                "reviews",
                "events",
                (0..100_u64)
                    .map(|n| test_event(&format!("x{n:03}"), n))
                    .collect(),
            )
            .await
            .unwrap();
        let (events, gap, more) = broker
            .stored_events_batch("artifact", "reviews", "events", None)
            .await
            .unwrap();
        assert_eq!(events.len(), 100);
        assert!(!gap);
        assert!(!more, "batch ending exactly at the last event");
        let (events, gap, more) = broker
            .stored_events_batch("artifact", "reviews", "events", Some("x099"))
            .await
            .unwrap();
        assert!(events.is_empty());
        assert!(!gap);
        assert!(!more);
    }

    #[tokio::test]
    async fn memory_stored_events_batch_exact_end_is_not_more() {
        assert_batch_exact_end_is_not_more(&memory_broker()).await;
    }

    #[tokio::test]
    async fn sqlite_stored_events_batch_exact_end_is_not_more() {
        let (_dir, broker) = sqlite_broker().await;
        assert_batch_exact_end_is_not_more(&broker).await;
    }

    async fn assert_batch_byte_cap_keeps_at_least_one(broker: &DataBroker) {
        broker
            .set_bindings("artifact", manifest(), "acme")
            .await
            .unwrap();
        // Each event is about 600 KiB, so a 1 MiB batch holds one.
        let big = json!("z".repeat(600_000));
        for n in 0..3_u64 {
            broker
                .append_events(
                    "artifact",
                    "reviews",
                    "events",
                    vec![Event {
                        id: format!("big{n}"),
                        event: "dashboard-event".into(),
                        data: big.clone(),
                    }],
                )
                .await
                .unwrap();
        }
        let mut cursor: Option<String> = None;
        let mut ids = Vec::new();
        for _ in 0..3 {
            let (events, gap, more) = broker
                .stored_events_batch("artifact", "reviews", "events", cursor.as_deref())
                .await
                .unwrap();
            assert!(!gap);
            assert_eq!(events.len(), 1, "byte cap must keep at least one event");
            assert_eq!(more, ids.len() + 1 < 3);
            cursor = Some(events[0].id.clone());
            ids.push(events[0].id.clone());
        }
        assert_eq!(ids, ["big0", "big1", "big2"]);
    }

    #[tokio::test]
    async fn memory_stored_events_batch_byte_cap_keeps_at_least_one() {
        assert_batch_byte_cap_keeps_at_least_one(&memory_broker()).await;
    }

    #[tokio::test]
    async fn sqlite_stored_events_batch_byte_cap_keeps_at_least_one() {
        let (_dir, broker) = sqlite_broker().await;
        assert_batch_byte_cap_keeps_at_least_one(&broker).await;
    }

    #[tokio::test]
    async fn a_batch_does_not_read_past_its_byte_cap() {
        let (_dir, broker) = sqlite_broker().await;
        assert_batch_byte_cap_keeps_at_least_one(&broker).await;
        // The third event cannot be parsed. A batch that stops after the first one does not notice.
        interact(broker.pool.as_ref().unwrap(), |conn| {
            conn.execute(
                "UPDATE artifact_data_events SET data='not json' WHERE event_id='big2'",
                [],
            )
            .map_err(|error| crate::error::AppError::Validation(error.to_string()))
        })
        .await
        .unwrap();
        let (events, _, more) = broker
            .stored_events_batch("artifact", "reviews", "events", None)
            .await
            .unwrap();
        assert_eq!(ids(&events), ["big0"]);
        assert!(more);
    }

    async fn assert_batch_gap_returns_first_batch(broker: &DataBroker) {
        seed_three(broker).await;
        let (events, gap, more) = broker
            .stored_events_batch("artifact", "reviews", "events", Some("missing"))
            .await
            .unwrap();
        assert!(gap);
        assert_eq!(ids(&events), ["e1", "e2", "e3"]);
        assert!(!more);
    }

    #[tokio::test]
    async fn memory_stored_events_batch_gap_returns_first_batch() {
        assert_batch_gap_returns_first_batch(&memory_broker()).await;
    }

    #[tokio::test]
    async fn sqlite_stored_events_batch_gap_returns_first_batch() {
        let (_dir, broker) = sqlite_broker().await;
        assert_batch_gap_returns_first_batch(&broker).await;
    }
}
