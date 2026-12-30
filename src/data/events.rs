//! Push-source snapshot and event store.
use super::DataError;
use super::error::interact;
use super::{DataBroker, Event, MAX_BYTES, MAX_EVENTS, validate::valid_event_text};
use rusqlite::{Connection, OptionalExtension};
use serde_json::Value;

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
        let (b, s) = self.binding_source(id, binding).await?;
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
        let (b, s) = self.binding_source(id, binding).await?;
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
    /// Events after `cursor`, in `rowid` order, with whether the cursor is a
    /// gap: a cursor was given but no retained event has that id. A gap
    /// returns every retained event, as does no cursor.
    pub(super) async fn stored_events_after(
        &self,
        id: &str,
        binding: &str,
        sub: &str,
        cursor: Option<&str>,
    ) -> Result<(Vec<Event>, bool), DataError> {
        if let Some(pool) = &self.pool {
            let a = id.to_owned();
            let b = binding.to_owned();
            let s = sub.to_owned();
            let cursor = cursor.map(str::to_owned);
            return interact(pool, move |c| {
                // A deferred read transaction pins one WAL snapshot, so the
                // cursor lookup and the following read cannot straddle an
                // append or a retention prune by another writer.
                let tx = c
                    .transaction()
                    .map_err(|error| DataError::internal("stored events", error))?;
                // Rowids start at 1, so 0 means "from the start": used for
                // no cursor and for a gap, which both return every retained
                // event.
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
                Ok((read_events(&tx, &a, &b, &s, after_rowid)?, gap))
            })
            .await;
        }
        // Hold the read lock across the position search and the slice, so an
        // append cannot change the list between the two.
        let memory = self.memory.read().await;
        let Some(list) = memory.events.get(&(id.into(), binding.into(), sub.into())) else {
            return Ok((Vec::new(), cursor.is_some()));
        };
        Ok(match cursor {
            Some(previous) => match list.iter().position(|e| e.id.as_str() == previous) {
                Some(pos) => (list[pos + 1..].to_vec(), false),
                None => (list.clone(), true),
            },
            None => (list.clone(), false),
        })
    }
}

fn read_events(
    conn: &Connection,
    artifact_id: &str,
    binding: &str,
    subscription: &str,
    after_rowid: i64,
) -> Result<Vec<Event>, DataError> {
    let mut stmt = conn
        .prepare("SELECT event_id,event_name,data FROM artifact_data_events WHERE artifact_id=?1 AND binding=?2 AND subscription=?3 AND rowid>?4 ORDER BY rowid")
        .map_err(|error| DataError::internal("stored events", error))?;
    let rows = stmt
        .query_map((artifact_id, binding, subscription, after_rowid), |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })
        .map_err(|error| DataError::internal("stored events", error))?;
    let mut out = Vec::new();
    for row in rows {
        let (id, event, raw) = row.map_err(|error| DataError::internal("stored events", error))?;
        out.push(Event {
            id,
            event,
            data: serde_json::from_str(&raw)
                .map_err(|error| DataError::internal("stored events", error))?,
        });
    }
    Ok(out)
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

    async fn assert_cursor_cases(broker: &DataBroker) {
        // An unbound topic is empty either way: no cursor is not a gap, a
        // cursor on an empty topic is.
        let (events, gap) = broker
            .stored_events_after("artifact", "never", "events", None)
            .await
            .unwrap();
        assert!(events.is_empty());
        assert!(!gap);
        let (events, gap) = broker
            .stored_events_after("artifact", "never", "events", Some("missing"))
            .await
            .unwrap();
        assert!(events.is_empty());
        assert!(gap);
        seed_three(broker).await;
        let (events, gap) = broker
            .stored_events_after("artifact", "reviews", "events", None)
            .await
            .unwrap();
        assert_eq!(ids(&events), ["e1", "e2", "e3"]);
        assert!(!gap);
        let (events, gap) = broker
            .stored_events_after("artifact", "reviews", "events", Some("e1"))
            .await
            .unwrap();
        assert_eq!(ids(&events), ["e2", "e3"]);
        assert!(!gap);
        let (events, gap) = broker
            .stored_events_after("artifact", "reviews", "events", Some("missing"))
            .await
            .unwrap();
        assert_eq!(ids(&events), ["e1", "e2", "e3"]);
        assert!(gap);
        // A later append shows up after the cursor; a duplicate append of an
        // earlier id changes neither order nor data.
        broker
            .append_events("artifact", "reviews", "events", vec![test_event("e4", 4)])
            .await
            .unwrap();
        assert_eq!(
            broker
                .append_events("artifact", "reviews", "events", vec![test_event("e2", 99)])
                .await
                .unwrap(),
            (0, 1)
        );
        let (events, gap) = broker
            .stored_events_after("artifact", "reviews", "events", Some("e3"))
            .await
            .unwrap();
        assert_eq!(ids(&events), ["e4"]);
        assert!(!gap);
        let (events, gap) = broker
            .stored_events_after("artifact", "reviews", "events", Some("e1"))
            .await
            .unwrap();
        assert_eq!(ids(&events), ["e2", "e3", "e4"]);
        assert_eq!(events[0].data, json!(2));
        assert!(!gap);
    }

    async fn assert_idle_pass(broker: &DataBroker) {
        seed_three(broker).await;
        // A cursor at the newest event is an idle pass: no rows, no gap.
        let (events, gap) = broker
            .stored_events_after("artifact", "reviews", "events", Some("e3"))
            .await
            .unwrap();
        assert!(events.is_empty());
        assert!(!gap);
    }

    async fn assert_pruned_cursor(broker: &DataBroker) {
        seed_three(broker).await;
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
        // 1,003 events were appended in total and retention keeps the
        // newest 1,000, so e1 to e3 are gone.
        let (events, gap) = broker
            .stored_events_after("artifact", "reviews", "events", Some("e1"))
            .await
            .unwrap();
        assert!(gap);
        assert_eq!(events.len(), 1000);
        assert_eq!(events.first().unwrap().id, "r0000");
        assert_eq!(events.last().unwrap().id, "r0999");
        let (events, gap) = broker
            .stored_events_after("artifact", "reviews", "events", Some("r0000"))
            .await
            .unwrap();
        assert!(!gap);
        assert_eq!(events.len(), 999);
        assert_eq!(events.first().unwrap().id, "r0001");
    }

    #[tokio::test]
    async fn memory_stored_events_after_follows_cursor() {
        assert_cursor_cases(&memory_broker()).await;
    }

    #[tokio::test]
    async fn sqlite_stored_events_after_follows_cursor() {
        let (_dir, broker) = sqlite_broker().await;
        assert_cursor_cases(&broker).await;
    }

    #[tokio::test]
    async fn memory_stored_events_after_idle_pass_returns_no_events() {
        assert_idle_pass(&memory_broker()).await;
    }

    #[tokio::test]
    async fn sqlite_stored_events_after_idle_pass_returns_no_events() {
        let (_dir, broker) = sqlite_broker().await;
        assert_idle_pass(&broker).await;
    }

    #[tokio::test]
    async fn memory_stored_events_after_pruned_cursor_is_a_gap() {
        assert_pruned_cursor(&memory_broker()).await;
    }

    #[tokio::test]
    async fn sqlite_stored_events_after_pruned_cursor_is_a_gap() {
        let (_dir, broker) = sqlite_broker().await;
        assert_pruned_cursor(&broker).await;
    }
}
