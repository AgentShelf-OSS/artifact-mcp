use artifact_mcp::data::{
    Binding, BindingManifest, DataBroker, Event, RequestedSubscription, StreamAdmission,
};
use axum::{
    Router,
    body::Body,
    extract::State,
    http::{Request, StatusCode, header::CONTENT_TYPE},
    response::Response,
    routing::any,
};
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use tokio::time::{Duration, timeout};
use tokio::{net::TcpListener, sync::mpsc};

#[allow(dead_code)] // Shared fixture support also serves unrelated native integration tests.
#[path = "native/u12_support.rs"]
mod support;

fn config() -> String {
    serde_json::to_string(&json!({"sources":[
        {"id":"push","org":"acme","kind":"push","operations":{"status":{"key":"status"}},"subscriptions":{"events":{"transport":"push"}}},
        {"id":"other","org":"acme","kind":"push","operations":{"status":{"key":"status"}},"subscriptions":{"events":{"transport":"push"}}}
    ]})).unwrap()
}

fn manifest(source: &str, binding: &str) -> BindingManifest {
    BindingManifest {
        bindings: BTreeMap::from([(
            binding.into(),
            Binding {
                source: source.into(),
                operations: vec!["status".into()],
                subscriptions: vec!["events".into()],
            },
        )]),
    }
}

async fn broker() -> DataBroker {
    DataBroker::from_json(&config()).unwrap()
}

#[derive(Clone, Copy, Debug)]
enum StoreKind {
    Memory,
    Sqlite,
}

struct StoreFixture {
    // Kept alive so a SQLite fixture's database directory outlives the broker.
    _dir: Option<support::TempDir>,
    broker: DataBroker,
}

async fn store_fixture(kind: StoreKind) -> StoreFixture {
    match kind {
        StoreKind::Memory => StoreFixture {
            _dir: None,
            broker: broker().await,
        },
        StoreKind::Sqlite => {
            let dir = support::TempDir::new("live-data-cursor");
            let pool = support::open_pool(dir.path());
            support::seed_org(&pool, "acme").await;
            artifact_mcp::persistence::db::interact(&pool, |conn| {
                conn.execute("INSERT INTO artifacts (id, client_id, org, title) VALUES ('artifact', 'publisher', 'acme', 'Data')", []).map_err(|_| artifact_mcp::error::AppError::Internal)?;
                Ok(())
            }).await.unwrap();
            StoreFixture {
                _dir: Some(dir),
                broker: DataBroker::from_json(&config()).unwrap().with_pool(pool),
            }
        }
    }
}

fn cursor_event(id: &str, n: u64) -> Event {
    Event {
        id: id.into(),
        event: "dashboard-event".into(),
        data: json!(n),
    }
}

fn cursor_for(binding: &str, id: &str) -> BTreeMap<String, String> {
    BTreeMap::from([(format!("{binding}:events"), id.into())])
}

async fn recv_envelope(
    stream: &mut artifact_mcp::data::DataStream,
) -> artifact_mcp::data::DataEnvelope {
    timeout(Duration::from_secs(5), stream.receiver.recv())
        .await
        .unwrap()
        .unwrap()
        .envelope
}

// Collect `count` dashboard events (plus, when `expect_resync`, a `data:resync`).
// Returns the dashboard envelopes in arrival order and whether a resync arrived
// before the first dashboard event.
async fn collect_dashboard(
    stream: &mut artifact_mcp::data::DataStream,
    count: usize,
    expect_resync: bool,
) -> (Vec<artifact_mcp::data::DataEnvelope>, bool) {
    let mut dashboard = Vec::new();
    let mut resync = false;
    let mut resync_before_first = false;
    // An overall deadline, not just per-receive: a stream that keeps
    // redelivering already-seen events would otherwise feed this loop
    // forever instead of failing.
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while dashboard.len() < count || (expect_resync && !resync) {
        assert!(
            std::time::Instant::now() < deadline,
            "timed out collecting {count} dashboard events (resync seen: {resync})"
        );
        let item = recv_envelope(stream).await;
        if item.event == "dashboard-event" {
            dashboard.push(item);
        } else if item.event == "data:resync" && item.data["reason"] == "gap" {
            resync_before_first |= dashboard.is_empty();
            resync = true;
        }
    }
    (dashboard, resync_before_first)
}

#[derive(Clone)]
struct HttpSourceState {
    requests: mpsc::UnboundedSender<String>,
}

async fn http_source(
    State(state): State<HttpSourceState>,
    request: Request<Body>,
) -> Response<Body> {
    let uri = request.uri().to_string();
    let _ = state.requests.send(uri.clone());
    if uri.starts_with("/events") {
        return Response::builder()
            .header(CONTENT_TYPE, "text/event-stream")
            .body(Body::from(
                "id: upstream-1\nevent: dashboard-event\ndata: {\"ok\":true}\n\n",
            ))
            .unwrap();
    }
    if uri.starts_with("/redirect") {
        return Response::builder()
            .status(StatusCode::FOUND)
            .header("location", "/api/items/redirected")
            .body(Body::empty())
            .unwrap();
    }
    if uri.starts_with("/too-large") {
        return Response::new(Body::from("01234567890123456789"));
    }
    if uri.starts_with("/api/items/") {
        return Response::new(Body::from(r#"{"ok":true}"#));
    }
    Response::builder()
        .status(StatusCode::NOT_FOUND)
        .body(Body::empty())
        .unwrap()
}

async fn start_http_source() -> (
    String,
    mpsc::UnboundedReceiver<String>,
    tokio::task::JoinHandle<()>,
) {
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let address = listener.local_addr().unwrap();
    let (requests, receiver) = mpsc::unbounded_channel();
    let app = Router::new()
        .fallback(any(http_source))
        .with_state(HttpSourceState { requests });
    let task = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (format!("http://{address}"), receiver, task)
}

#[test]
fn production_pr_watch_examples_and_strict_config_are_accepted() {
    let sources = include_str!("../ops/data-sources.pr-watch.example.json");
    let bindings = include_str!("../ops/data-bindings.pr-watch.example.json");
    let broker = DataBroker::from_json(sources).unwrap();
    assert!(broker.sources.contains_key("pr-watch"));
    let manifest: BindingManifest = serde_json::from_str(bindings).unwrap();
    assert_eq!(manifest.bindings["reviews"].source, "pr-watch");
    assert!(DataBroker::from_json(r#"{"sources":[{"id":"x","org":"a","kind":"push","operations":{"x":{}},"subscriptions":{}},{"id":"x","org":"a","kind":"push","operations":{},"subscriptions":{}}]}"#).is_err());
    assert!(DataBroker::from_json(r#"{"sources":[{"id":"x","org":"a","kind":"http","base_url":"https://x.test/?bad=1","operations":{},"subscriptions":{}}]}"#).is_err());
    assert!(DataBroker::from_json(r#"{"sources":[{"id":"x","org":"a","kind":"push","operations":{"x":{"params":{"n":{"type":"integer","enum":[1,"bad"]}}}},"subscriptions":{}}]}"#).is_err());
}

#[tokio::test]
async fn persisted_snapshot_survives_broker_restart() {
    let dir = support::TempDir::new("live-data");
    let pool = support::open_pool(dir.path());
    support::seed_org(&pool, "acme").await;
    artifact_mcp::persistence::db::interact(&pool, |conn| {
        conn.execute("INSERT INTO artifacts (id, client_id, org, title) VALUES ('persisted', 'publisher', 'acme', 'Data')", []).map_err(|_| artifact_mcp::error::AppError::Internal)?;
        Ok(())
    }).await.unwrap();
    let first = DataBroker::from_json(&config())
        .unwrap()
        .with_pool(pool.clone());
    first
        .set_bindings("persisted", manifest("push", "reviews"), "acme")
        .await
        .unwrap();
    first
        .set_snapshot("persisted", "reviews", "status", json!({"ready":true}))
        .await
        .unwrap();
    drop(first);
    let second = DataBroker::from_json(&config()).unwrap().with_pool(pool);
    assert_eq!(
        second
            .query("persisted", "reviews", "status", json!({}), None)
            .await
            .unwrap(),
        json!({"ready":true})
    );
}

// Sets the background writer's stop flag on any exit from the test,
// including a panic in the foreground loop.
struct StopBackground(Arc<AtomicBool>);

impl Drop for StopBackground {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

// Wait until the background writer has completed at least one more write
// than `previous`. Polling the counter, rather than relying on a fixed
// delay, returns as soon as the writer advances and only fails if it
// never does, so a slow machine delays the test instead of flaking it.
async fn wait_for_background_write(completed: &Arc<AtomicUsize>, previous: usize) -> bool {
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while completed.load(Ordering::SeqCst) <= previous {
        if std::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    true
}

#[tokio::test]
async fn persisted_binding_and_event_writes_tolerate_other_database_writers() {
    let dir = support::TempDir::new("live-data-contention");
    let pool = support::open_pool(dir.path());
    support::seed_org(&pool, "acme").await;
    artifact_mcp::persistence::db::interact(&pool, |conn| {
        conn.execute(
            "INSERT INTO artifacts (id, client_id, org, title) VALUES ('contended', 'publisher', 'acme', 'Data')",
            [],
        )
        .map_err(|_| artifact_mcp::error::AppError::Internal)?;
        Ok(())
    })
    .await
    .unwrap();
    let broker = DataBroker::from_json(&config())
        .unwrap()
        .with_pool(pool.clone());
    // The background writer runs until told to stop, one short update at a
    // time. It counts each completed write so the foreground loop can
    // prove the two sides overlapped instead of passing vacuously if the
    // writer never ran.
    let completed = Arc::new(AtomicUsize::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    let _stop_background = StopBackground(Arc::clone(&stop));
    let background_pool = pool.clone();
    let background_completed = Arc::clone(&completed);
    let background_stop = Arc::clone(&stop);
    let mut background = tokio::spawn(async move {
        let mut index = 0;
        while !background_stop.load(Ordering::SeqCst) {
            artifact_mcp::persistence::db::interact(&background_pool, move |conn| {
                conn.execute(
                    "UPDATE artifacts SET title=?1 WHERE id='contended'",
                    [format!("Other writer {index}")],
                )
                .map_err(|_| artifact_mcp::error::AppError::Internal)?;
                Ok(())
            })
            .await
            .unwrap();
            background_completed.fetch_add(1, Ordering::SeqCst);
            index += 1;
            if !background_stop.load(Ordering::SeqCst) {
                // One transaction, then a gap before the next checkout:
                // a writer that reacquires the database without a pause
                // can starve a waiting foreground writer for its whole
                // busy_timeout. This gap only paces the writer; overlap
                // is proven by the counter checks below.
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }
    });
    let mut errors = Vec::new();
    // Require a background write before the first foreground write, then
    // one after every block of 32 foreground writes and before the next
    // block. The writer must therefore have written between foreground
    // writes, whatever the machine's speed, or the test fails.
    let mut overlap = wait_for_background_write(&completed, 0).await;
    let mut seen = completed.load(Ordering::SeqCst);
    if overlap {
        for index in 0..256 {
            if let Err(error) = broker
                .set_bindings("contended", manifest("push", "reviews"), "acme")
                .await
            {
                errors.push(format!("binding {index}: {error}"));
                continue;
            }
            if let Err(error) = broker
                .append_events(
                    "contended",
                    "reviews",
                    "events",
                    vec![Event {
                        id: format!("event-{index}"),
                        event: "deployment".into(),
                        data: json!({ "index": index }),
                    }],
                )
                .await
            {
                errors.push(format!("event {index}: {error}"));
            }
            if index % 32 == 31 {
                if !wait_for_background_write(&completed, seen).await {
                    overlap = false;
                    break;
                }
                seen = completed.load(Ordering::SeqCst);
            }
        }
    }
    // Stop and join the background writer on every path, including when
    // the foreground loop recorded errors or lost overlap. A single
    // in-flight update is bounded by the pool and busy timeouts, so the
    // join timeout is a backstop, not the mechanism that stops it.
    stop.store(true, Ordering::SeqCst);
    match timeout(Duration::from_secs(20), &mut background).await {
        Ok(Ok(())) => {}
        Ok(Err(_)) => errors.push("background writer failed".to_owned()),
        Err(_) => {
            background.abort();
            errors.push("background writer did not stop".to_owned());
        }
    }
    assert!(errors.is_empty(), "Concurrent writes failed: {errors:?}");
    assert!(
        overlap,
        "background writer did not write during the foreground loop"
    );
    let count = artifact_mcp::persistence::db::interact(&pool, |conn| {
        conn.query_row(
            "SELECT count(*) FROM artifact_data_events WHERE artifact_id='contended'",
            [],
            |row| row.get::<_, i64>(0),
        )
        .map_err(|_| artifact_mcp::error::AppError::Internal)
    })
    .await
    .unwrap();
    assert_eq!(count, 256, "Every successful batch must persist its event");
}

#[tokio::test]
async fn push_snapshots_revision_and_key_validation() {
    let broker = broker().await;
    broker
        .set_bindings("artifact", manifest("push", "reviews"), "acme")
        .await
        .unwrap();
    assert_eq!(
        broker
            .set_snapshot("artifact", "reviews", "status", json!({"state":"ok"}))
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        broker
            .set_snapshot("artifact", "reviews", "status", json!({"state":"busy"}))
            .await
            .unwrap(),
        2
    );
    assert_eq!(
        broker
            .query("artifact", "reviews", "status", json!({}), None)
            .await
            .unwrap(),
        json!({"state":"busy"})
    );
    assert_eq!(
        broker
            .query("artifact", "reviews", "status", json!({"extra":true}), None)
            .await
            .unwrap_err()
            .reason(),
        "bad_params"
    );
    assert_eq!(
        broker
            .set_snapshot("artifact", "reviews", "unknown", json!(1))
            .await
            .unwrap_err()
            .reason(),
        "not_found"
    );
}

#[tokio::test]
async fn event_batches_are_atomic_and_ids_are_idempotent() {
    let broker = broker().await;
    broker
        .set_bindings("artifact", manifest("push", "reviews"), "acme")
        .await
        .unwrap();
    let invalid = vec![
        Event {
            id: "ok".into(),
            event: "message".into(),
            data: json!(1),
        },
        Event {
            id: "bad\n".into(),
            event: "message".into(),
            data: json!(2),
        },
    ];
    assert_eq!(
        broker
            .append_events("artifact", "reviews", "events", invalid)
            .await
            .unwrap_err()
            .reason(),
        "bad_params"
    );
    let valid = vec![Event {
        id: "one".into(),
        event: "dashboard-event".into(),
        data: json!({"n":1}),
    }];
    assert_eq!(
        broker
            .append_events("artifact", "reviews", "events", valid.clone())
            .await
            .unwrap(),
        (1, 0)
    );
    assert_eq!(
        broker
            .append_events("artifact", "reviews", "events", valid)
            .await
            .unwrap(),
        (0, 1)
    );
}

#[tokio::test]
async fn replacing_bindings_clears_changed_data_and_retains_unchanged() {
    let broker = broker().await;
    broker
        .set_bindings("artifact", manifest("push", "reviews"), "acme")
        .await
        .unwrap();
    broker
        .set_snapshot("artifact", "reviews", "status", json!("kept"))
        .await
        .unwrap();
    broker
        .set_bindings("artifact", manifest("other", "reviews"), "acme")
        .await
        .unwrap();
    assert_eq!(
        broker
            .query("artifact", "reviews", "status", json!({}), None)
            .await
            .unwrap_err()
            .reason(),
        "not_found"
    );
    broker
        .set_bindings("artifact", manifest("other", "reviews"), "acme")
        .await
        .unwrap();
    assert_eq!(
        broker
            .try_bindings("artifact", None)
            .await
            .unwrap()
            .bindings["reviews"]
            .source,
        "other"
    );
}

#[tokio::test]
async fn push_stream_delivers_two_topics_and_replays_gap() {
    let broker = broker().await;
    let mut bindings = manifest("push", "reviews");
    bindings.bindings.insert(
        "audit".into(),
        Binding {
            source: "push".into(),
            operations: vec!["status".into()],
            subscriptions: vec!["events".into()],
        },
    );
    broker
        .set_bindings("artifact", bindings, "acme")
        .await
        .unwrap();
    broker
        .append_events(
            "artifact",
            "reviews",
            "events",
            vec![Event {
                id: "r1".into(),
                event: "dashboard-event".into(),
                data: json!(1),
            }],
        )
        .await
        .unwrap();
    broker
        .append_events(
            "artifact",
            "audit",
            "events",
            vec![Event {
                id: "a1".into(),
                event: "dashboard-event".into(),
                data: json!(2),
            }],
        )
        .await
        .unwrap();
    let mut stream = broker
        .stream(
            "artifact",
            vec![
                RequestedSubscription {
                    binding: "reviews".into(),
                    subscription: "events".into(),
                },
                RequestedSubscription {
                    binding: "audit".into(),
                    subscription: "events".into(),
                },
            ],
            BTreeMap::new(),
            StreamAdmission::new("acme", None),
            None,
        )
        .await
        .unwrap();
    let mut saw = Vec::new();
    while saw.len() < 2 {
        let item = timeout(Duration::from_secs(2), stream.receiver.recv())
            .await
            .unwrap()
            .unwrap()
            .envelope;
        if item.event == "dashboard-event" {
            saw.push((item.binding, item.id));
        }
    }
    assert!(saw.contains(&("reviews".into(), "r1".into())));
    assert!(saw.contains(&("audit".into(), "a1".into())));
    drop(stream);
    let mut cursor = BTreeMap::new();
    cursor.insert("reviews:events".into(), "missing".into());
    let mut replay = broker
        .stream(
            "artifact",
            vec![RequestedSubscription {
                binding: "reviews".into(),
                subscription: "events".into(),
            }],
            cursor,
            StreamAdmission::new("acme", None),
            None,
        )
        .await
        .unwrap();
    let mut resync = false;
    let mut replayed = false;
    while !resync || !replayed {
        let item = timeout(Duration::from_secs(2), replay.receiver.recv())
            .await
            .unwrap()
            .unwrap()
            .envelope;
        resync |= item.event == "data:resync";
        replayed |= item.event == "dashboard-event" && item.id == "r1";
    }
    assert!(resync && replayed);
}

#[tokio::test]
async fn push_stream_no_cursor_replays_all_events() {
    for kind in [StoreKind::Memory, StoreKind::Sqlite] {
        let fixture = store_fixture(kind).await;
        let broker = &fixture.broker;
        broker
            .set_bindings("artifact", manifest("push", "reviews"), "acme")
            .await
            .unwrap();
        broker
            .append_events(
                "artifact",
                "reviews",
                "events",
                vec![
                    cursor_event("e1", 1),
                    cursor_event("e2", 2),
                    cursor_event("e3", 3),
                ],
            )
            .await
            .unwrap();
        let mut stream = broker
            .stream(
                "artifact",
                vec![RequestedSubscription {
                    binding: "reviews".into(),
                    subscription: "events".into(),
                }],
                BTreeMap::new(),
                StreamAdmission::new("acme", None),
                None,
            )
            .await
            .unwrap();
        let (dashboard, _) = collect_dashboard(&mut stream, 3, false).await;
        let ids: Vec<_> = dashboard.iter().map(|e| e.id.clone()).collect();
        assert_eq!(ids, ["e1", "e2", "e3"], "{kind:?} without a cursor");
    }
}

#[tokio::test]
async fn push_stream_cursor_in_middle_delivers_only_later_events() {
    for kind in [StoreKind::Memory, StoreKind::Sqlite] {
        let fixture = store_fixture(kind).await;
        let broker = &fixture.broker;
        broker
            .set_bindings("artifact", manifest("push", "reviews"), "acme")
            .await
            .unwrap();
        broker
            .append_events(
                "artifact",
                "reviews",
                "events",
                vec![
                    cursor_event("e1", 1),
                    cursor_event("e2", 2),
                    cursor_event("e3", 3),
                ],
            )
            .await
            .unwrap();
        let mut stream = broker
            .stream(
                "artifact",
                vec![RequestedSubscription {
                    binding: "reviews".into(),
                    subscription: "events".into(),
                }],
                cursor_for("reviews", "e1"),
                StreamAdmission::new("acme", None),
                None,
            )
            .await
            .unwrap();
        // Appended after the stream opened: delivery must pick it up on a later
        // pass, in order, without replaying e1.
        broker
            .append_events("artifact", "reviews", "events", vec![cursor_event("e4", 4)])
            .await
            .unwrap();
        let (dashboard, _) = collect_dashboard(&mut stream, 3, false).await;
        let ids: Vec<_> = dashboard.iter().map(|e| e.id.clone()).collect();
        assert_eq!(ids, ["e2", "e3", "e4"], "{kind:?} cursor in the middle");
    }
}

#[tokio::test]
async fn push_stream_cursor_at_newest_delivers_only_new_events() {
    for kind in [StoreKind::Memory, StoreKind::Sqlite] {
        let fixture = store_fixture(kind).await;
        let broker = &fixture.broker;
        broker
            .set_bindings("artifact", manifest("push", "reviews"), "acme")
            .await
            .unwrap();
        broker
            .append_events(
                "artifact",
                "reviews",
                "events",
                vec![
                    cursor_event("e1", 1),
                    cursor_event("e2", 2),
                    cursor_event("e3", 3),
                ],
            )
            .await
            .unwrap();
        let mut stream = broker
            .stream(
                "artifact",
                vec![RequestedSubscription {
                    binding: "reviews".into(),
                    subscription: "events".into(),
                }],
                cursor_for("reviews", "e3"),
                StreamAdmission::new("acme", None),
                None,
            )
            .await
            .unwrap();
        broker
            .append_events("artifact", "reviews", "events", vec![cursor_event("e4", 4)])
            .await
            .unwrap();
        let (dashboard, _) = collect_dashboard(&mut stream, 1, false).await;
        assert_eq!(
            dashboard.iter().map(|e| e.id.clone()).collect::<Vec<_>>(),
            ["e4"],
            "{kind:?} cursor at the newest event"
        );
    }
}

#[tokio::test]
async fn push_stream_cursor_removed_by_retention_resyncs_and_replays_retained() {
    for kind in [StoreKind::Memory, StoreKind::Sqlite] {
        let fixture = store_fixture(kind).await;
        let broker = &fixture.broker;
        broker
            .set_bindings("artifact", manifest("push", "reviews"), "acme")
            .await
            .unwrap();
        // 1,100 events: retention keeps the newest 1,000, so r0000..r0099 go.
        for start in (0..1100_u64).step_by(100) {
            let batch: Vec<Event> = (start..start + 100)
                .map(|n| cursor_event(&format!("r{n:04}"), n))
                .collect();
            broker
                .append_events("artifact", "reviews", "events", batch)
                .await
                .unwrap();
        }
        let mut stream = broker
            .stream(
                "artifact",
                vec![RequestedSubscription {
                    binding: "reviews".into(),
                    subscription: "events".into(),
                }],
                cursor_for("reviews", "r0000"),
                StreamAdmission::new("acme", None),
                None,
            )
            .await
            .unwrap();
        let (dashboard, resync_before_first) = collect_dashboard(&mut stream, 1000, true).await;
        assert!(resync_before_first, "{kind:?} must resync before replaying");
        let expected: Vec<String> = (100..1100_u64).map(|n| format!("r{n:04}")).collect();
        assert_eq!(
            dashboard.iter().map(|e| e.id.clone()).collect::<Vec<_>>(),
            expected,
            "{kind:?} replay after retention"
        );
    }
}

#[tokio::test]
async fn push_stream_cursor_from_other_topic_resyncs() {
    for kind in [StoreKind::Memory, StoreKind::Sqlite] {
        let fixture = store_fixture(kind).await;
        let broker = &fixture.broker;
        let mut bindings = manifest("push", "reviews");
        bindings.bindings.insert(
            "audit".into(),
            Binding {
                source: "push".into(),
                operations: vec!["status".into()],
                subscriptions: vec!["events".into()],
            },
        );
        broker
            .set_bindings("artifact", bindings, "acme")
            .await
            .unwrap();
        broker
            .append_events("artifact", "reviews", "events", vec![cursor_event("e1", 1)])
            .await
            .unwrap();
        broker
            .append_events("artifact", "audit", "events", vec![cursor_event("a1", 2)])
            .await
            .unwrap();
        // a1 is retained, but under a different binding: it is not this
        // topic's cursor, so the stream must resync and replay e1.
        let mut stream = broker
            .stream(
                "artifact",
                vec![RequestedSubscription {
                    binding: "reviews".into(),
                    subscription: "events".into(),
                }],
                cursor_for("reviews", "a1"),
                StreamAdmission::new("acme", None),
                None,
            )
            .await
            .unwrap();
        let (dashboard, resync_before_first) = collect_dashboard(&mut stream, 1, true).await;
        assert!(resync_before_first, "{kind:?} other-topic cursor");
        assert_eq!(
            dashboard.iter().map(|e| e.id.clone()).collect::<Vec<_>>(),
            ["e1"],
            "{kind:?} other-topic cursor"
        );
    }
}

#[tokio::test]
async fn push_stream_cursor_after_binding_replacement_resyncs() {
    for kind in [StoreKind::Memory, StoreKind::Sqlite] {
        let fixture = store_fixture(kind).await;
        let broker = &fixture.broker;
        broker
            .set_bindings("artifact", manifest("push", "reviews"), "acme")
            .await
            .unwrap();
        broker
            .append_events("artifact", "reviews", "events", vec![cursor_event("e1", 1)])
            .await
            .unwrap();
        // Rebinding clears the binding's stored events, so e1 is gone.
        broker
            .set_bindings("artifact", manifest("other", "reviews"), "acme")
            .await
            .unwrap();
        broker
            .append_events("artifact", "reviews", "events", vec![cursor_event("e2", 2)])
            .await
            .unwrap();
        let mut stream = broker
            .stream(
                "artifact",
                vec![RequestedSubscription {
                    binding: "reviews".into(),
                    subscription: "events".into(),
                }],
                cursor_for("reviews", "e1"),
                StreamAdmission::new("acme", None),
                None,
            )
            .await
            .unwrap();
        let (dashboard, resync_before_first) = collect_dashboard(&mut stream, 1, true).await;
        assert!(resync_before_first, "{kind:?} cursor cleared by rebinding");
        assert_eq!(
            dashboard.iter().map(|e| e.id.clone()).collect::<Vec<_>>(),
            ["e2"],
            "{kind:?} cursor cleared by rebinding"
        );
    }
}

// Seed `count` small events named `prefix`+NNNN, in append batches of 100.
async fn seed_many(broker: &DataBroker, binding: &str, prefix: &str, count: u64) {
    let mut start = 0;
    while start < count {
        let end = (start + 100).min(count);
        broker
            .append_events(
                "artifact",
                binding,
                "events",
                (start..end)
                    .map(|n| cursor_event(&format!("{prefix}{n:04}"), n))
                    .collect(),
            )
            .await
            .unwrap();
        start = end;
    }
}

async fn open_two_topic_stream(broker: &DataBroker) -> artifact_mcp::data::DataStream {
    broker
        .stream(
            "artifact",
            vec![
                RequestedSubscription {
                    binding: "reviews".into(),
                    subscription: "events".into(),
                },
                RequestedSubscription {
                    binding: "audit".into(),
                    subscription: "events".into(),
                },
            ],
            BTreeMap::new(),
            StreamAdmission::new("acme", None),
            None,
        )
        .await
        .unwrap()
}

// Issue #68: a busy topic replays 1,000 events while a quiet topic has one. How many arrive before
// the quiet one depends on how long the quiet topic takes to start (95 in one run), so there is no
// number to assert here. The order of topics that already wait for a place in the queue is tested in
// src/data/stream.rs.
#[tokio::test]
async fn quiet_topic_eventually_arrives_behind_noisy_replay() {
    let broker = broker().await;
    let mut bindings = manifest("push", "reviews");
    bindings.bindings.insert(
        "audit".into(),
        Binding {
            source: "push".into(),
            operations: vec!["status".into()],
            subscriptions: vec!["events".into()],
        },
    );
    broker
        .set_bindings("artifact", bindings, "acme")
        .await
        .unwrap();
    seed_many(&broker, "reviews", "n", 1000).await;
    broker
        .append_events("artifact", "audit", "events", vec![cursor_event("q1", 1)])
        .await
        .unwrap();
    let mut stream = open_two_topic_stream(&broker).await;
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    let mut noisy = 0_usize;
    let mut quiet_seen = false;
    while !quiet_seen {
        assert!(
            std::time::Instant::now() < deadline,
            "quiet event never arrived"
        );
        let item = recv_envelope(&mut stream).await;
        if item.binding == "audit" && item.id == "q1" {
            quiet_seen = true;
        } else if item.binding == "reviews" && item.event == "dashboard-event" {
            noisy += 1;
        }
    }
    // The quiet event is not starved, and nothing is lost behind it:
    // the remaining noisy events still arrive, in order.
    let mut expected = noisy;
    while expected < 1000 {
        assert!(
            std::time::Instant::now() < deadline,
            "noisy replay did not finish"
        );
        let item = recv_envelope(&mut stream).await;
        if item.binding == "reviews" && item.event == "dashboard-event" {
            assert_eq!(item.id, format!("n{expected:04}"), "noisy order");
            expected += 1;
        }
    }
}

// A receiver that takes nothing must not let one stream hold more than
// 4 MiB of queued JSON. Each envelope here is about 250 KiB of JSON, so
// at most 16 large envelopes fit in 4 MiB (plus one small status
// envelope per topic); the 32-envelope count bound alone would hold
// 32 of them, about 8 MiB. The queue length is the measurement: it is
// the number of envelopes the sender has accepted into the channel
// while the receiver is not draining.
#[tokio::test]
async fn byte_bound_holds_for_large_events_from_several_topics() {
    let broker = broker().await;
    let mut bindings = manifest("push", "reviews");
    for (binding, source) in [("audit", "push"), ("other", "other")] {
        bindings.bindings.insert(
            binding.into(),
            Binding {
                source: source.into(),
                operations: vec!["status".into()],
                subscriptions: vec!["events".into()],
            },
        );
    }
    broker
        .set_bindings("artifact", bindings, "acme")
        .await
        .unwrap();
    let large = json!("x".repeat(250_000));
    for binding in ["reviews", "audit", "other"] {
        for start in (0..32_u64).step_by(4) {
            broker
                .append_events(
                    "artifact",
                    binding,
                    "events",
                    (start..start + 4)
                        .map(|n| Event {
                            id: format!("{binding}{n}"),
                            event: "dashboard-event".into(),
                            data: large.clone(),
                        })
                        .collect(),
                )
                .await
                .unwrap();
        }
    }
    let mut stream = broker
        .stream(
            "artifact",
            vec![
                RequestedSubscription {
                    binding: "reviews".into(),
                    subscription: "events".into(),
                },
                RequestedSubscription {
                    binding: "audit".into(),
                    subscription: "events".into(),
                },
                RequestedSubscription {
                    binding: "other".into(),
                    subscription: "events".into(),
                },
            ],
            BTreeMap::new(),
            StreamAdmission::new("acme", None),
            None,
        )
        .await
        .unwrap();
    // Wait, by condition and not by a fixed delay, until the queue has
    // filled and stopped growing: at least 10 envelopes held and the
    // length unchanged for a second.
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    let mut last_len = 0_usize;
    let mut stable_since: Option<std::time::Instant> = None;
    loop {
        assert!(std::time::Instant::now() < deadline, "queue never filled");
        let len = stream.receiver.len();
        if len >= 10 {
            if len != last_len {
                last_len = len;
                stable_since = Some(std::time::Instant::now());
            } else if stable_since.is_some_and(|since| since.elapsed() >= Duration::from_secs(1)) {
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(
        last_len <= 19,
        "receiver taking nothing held {last_len} envelopes; 4 MiB allows at most 16 large plus 3 status envelopes"
    );
    // Draining must still deliver every event, in per-topic order.
    let mut seen: BTreeMap<String, Vec<String>> = BTreeMap::new();
    while seen.values().map(Vec::len).sum::<usize>() < 96 {
        assert!(std::time::Instant::now() < deadline, "drain did not finish");
        let item = recv_envelope(&mut stream).await;
        if item.event == "dashboard-event" {
            seen.entry(item.binding.clone()).or_default().push(item.id);
        }
    }
    for (binding, ids) in &seen {
        assert_eq!(
            ids,
            &(0..32).map(|n| format!("{binding}{n}")).collect::<Vec<_>>(),
            "{binding} order"
        );
    }
}

#[tokio::test]
async fn push_stream_replays_a_thousand_small_events_in_order() {
    for kind in [StoreKind::Memory, StoreKind::Sqlite] {
        let fixture = store_fixture(kind).await;
        let broker = &fixture.broker;
        broker
            .set_bindings("artifact", manifest("push", "reviews"), "acme")
            .await
            .unwrap();
        seed_many(broker, "reviews", "n", 1000).await;
        let mut stream = broker
            .stream(
                "artifact",
                vec![RequestedSubscription {
                    binding: "reviews".into(),
                    subscription: "events".into(),
                }],
                BTreeMap::new(),
                StreamAdmission::new("acme", None),
                None,
            )
            .await
            .unwrap();
        let (dashboard, _) = collect_dashboard(&mut stream, 1000, false).await;
        assert_eq!(
            dashboard.iter().map(|e| e.id.clone()).collect::<Vec<_>>(),
            (0..1000).map(|n| format!("n{n:04}")).collect::<Vec<_>>(),
            "{kind:?} thousand-event replay"
        );
    }
}

#[tokio::test]
async fn push_stream_replays_large_events_in_order() {
    for kind in [StoreKind::Memory, StoreKind::Sqlite] {
        let fixture = store_fixture(kind).await;
        let broker = &fixture.broker;
        broker
            .set_bindings("artifact", manifest("push", "reviews"), "acme")
            .await
            .unwrap();
        let large = json!("y".repeat(20_000));
        broker
            .append_events(
                "artifact",
                "reviews",
                "events",
                (0..50_u64)
                    .map(|n| Event {
                        id: format!("L{n:02}"),
                        event: "dashboard-event".into(),
                        data: large.clone(),
                    })
                    .collect(),
            )
            .await
            .unwrap();
        let mut stream = broker
            .stream(
                "artifact",
                vec![RequestedSubscription {
                    binding: "reviews".into(),
                    subscription: "events".into(),
                }],
                BTreeMap::new(),
                StreamAdmission::new("acme", None),
                None,
            )
            .await
            .unwrap();
        let (dashboard, _) = collect_dashboard(&mut stream, 50, false).await;
        assert_eq!(
            dashboard.iter().map(|e| e.id.clone()).collect::<Vec<_>>(),
            (0..50).map(|n| format!("L{n:02}")).collect::<Vec<_>>(),
            "{kind:?} large-event replay"
        );
    }
}

// An event appended while a batch is being sent is picked up by the
// next batch, after the cursor, without replaying the batch.
#[tokio::test]
async fn push_stream_picks_up_event_appended_during_replay() {
    for kind in [StoreKind::Memory, StoreKind::Sqlite] {
        let fixture = store_fixture(kind).await;
        let broker = &fixture.broker;
        broker
            .set_bindings("artifact", manifest("push", "reviews"), "acme")
            .await
            .unwrap();
        seed_many(broker, "reviews", "n", 150).await;
        let mut stream = broker
            .stream(
                "artifact",
                vec![RequestedSubscription {
                    binding: "reviews".into(),
                    subscription: "events".into(),
                }],
                BTreeMap::new(),
                StreamAdmission::new("acme", None),
                None,
            )
            .await
            .unwrap();
        broker
            .append_events(
                "artifact",
                "reviews",
                "events",
                vec![cursor_event("n0150", 150)],
            )
            .await
            .unwrap();
        let (dashboard, _) = collect_dashboard(&mut stream, 151, false).await;
        assert_eq!(
            dashboard.iter().map(|e| e.id.clone()).collect::<Vec<_>>(),
            (0..151).map(|n| format!("n{n:04}")).collect::<Vec<_>>(),
            "{kind:?} append during replay"
        );
    }
}

// Pruning between two batches: the stream is blocked with a full queue
// holding the first batch, then 1,000 events prune the cursor. The next
// batch must resync once, for that topic only, and replay the retained
// events; the quiet topic is unaffected.
#[tokio::test]
async fn push_stream_resyncs_once_when_pruned_between_batches() {
    let broker = broker().await;
    let mut bindings = manifest("push", "reviews");
    bindings.bindings.insert(
        "audit".into(),
        Binding {
            source: "push".into(),
            operations: vec!["status".into()],
            subscriptions: vec!["events".into()],
        },
    );
    broker
        .set_bindings("artifact", bindings, "acme")
        .await
        .unwrap();
    seed_many(&broker, "reviews", "n", 100).await;
    broker
        .append_events("artifact", "audit", "events", vec![cursor_event("q1", 1)])
        .await
        .unwrap();
    let mut stream = open_two_topic_stream(&broker).await;
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    // Wait until the first batch is blocked in a full queue, so the
    // append below lands between batches rather than before the first.
    while stream.receiver.len() < 32 {
        assert!(std::time::Instant::now() < deadline, "queue never filled");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    seed_many(&broker, "reviews", "r", 1000).await;
    let mut resyncs = 0_usize;
    let mut audit_resyncs = 0_usize;
    let mut reviews = Vec::new();
    let mut audit = Vec::new();
    while reviews.len() < 1100 || audit.is_empty() {
        assert!(
            std::time::Instant::now() < deadline,
            "pruned replay did not finish"
        );
        let item = recv_envelope(&mut stream).await;
        if item.event == "data:resync" {
            if item.binding == "audit" {
                audit_resyncs += 1;
            } else {
                resyncs += 1;
            }
        } else if item.event == "dashboard-event" {
            if item.binding == "reviews" {
                reviews.push(item.id);
            } else if item.binding == "audit" {
                audit.push(item.id);
            }
        }
    }
    assert_eq!(resyncs, 1, "exactly one resync for the pruned topic");
    assert_eq!(audit_resyncs, 0, "other topic must not resync");
    assert_eq!(audit, ["q1"]);
    let mut expected: Vec<String> = (0..100).map(|n| format!("n{n:04}")).collect();
    expected.extend((0..1000).map(|n| format!("r{n:04}")));
    assert_eq!(reviews, expected);
}

#[tokio::test]
async fn http_queries_bound_responses_and_encode_paths_and_queries() {
    let (base_url, mut requests, server) = start_http_source().await;
    let raw = serde_json::to_string(&json!({"sources":[{
        "id":"http","org":"acme","kind":"http","base_url":base_url,
        "operations":{
            "item":{"path":"/api/items/{item}","params":{"item":{"type":"string","required":true},"q":{"type":"string"}}},
            "redirect":{"path":"/redirect"},
            "large":{"path":"/too-large","max_bytes":8}
        },"subscriptions":{}
    }]})).unwrap();
    let broker = DataBroker::from_json(&raw).unwrap();
    broker
        .set_bindings(
            "artifact",
            BindingManifest {
                bindings: BTreeMap::from([(
                    "reviews".into(),
                    Binding {
                        source: "http".into(),
                        operations: vec!["item".into(), "redirect".into(), "large".into()],
                        subscriptions: vec![],
                    },
                )]),
            },
            "acme",
        )
        .await
        .unwrap();
    assert_eq!(
        broker
            .query(
                "artifact",
                "reviews",
                "item",
                json!({"item":"run-1","q":"a&b"}),
                None
            )
            .await
            .unwrap(),
        json!({"ok":true})
    );
    let request = timeout(Duration::from_secs(2), requests.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(request.starts_with("/api/items/run-1?"));
    assert!(request.contains("q=a%26b"));
    assert_eq!(
        broker
            .query("artifact", "reviews", "item", json!({"item":"a/b"}), None)
            .await
            .unwrap_err()
            .reason(),
        "bad_params"
    );
    assert_eq!(
        broker
            .query(
                "artifact",
                "reviews",
                "item",
                json!({"item":"run-1","extra":1}),
                None
            )
            .await
            .unwrap_err()
            .reason(),
        "bad_params"
    );
    assert_eq!(
        broker
            .query("artifact", "reviews", "redirect", json!({}), None)
            .await
            .unwrap_err()
            .reason(),
        "data_unavailable"
    );
    assert_eq!(
        broker
            .query("artifact", "reviews", "large", json!({}), None)
            .await
            .unwrap_err()
            .reason(),
        "too_large"
    );
    drop(server);
}

#[tokio::test]
async fn sse_named_events_report_independent_source_failure_and_drop_cleanup() {
    let (base_url, mut requests, server) = start_http_source().await;
    let raw = serde_json::to_string(&json!({"sources":[
        {"id":"good","org":"acme","kind":"http","base_url":base_url,"operations":{},"subscriptions":{"events":{"transport":"sse","path":"/events","events":["dashboard-event"]}}},
        {"id":"bad","org":"acme","kind":"http","base_url":base_url,"operations":{},"subscriptions":{"events":{"transport":"sse","path":"/missing","events":["dashboard-event"]}}}
    ]})).unwrap();
    let broker = DataBroker::from_json(&raw).unwrap();
    broker
        .set_bindings(
            "artifact",
            BindingManifest {
                bindings: BTreeMap::from([
                    (
                        "good".into(),
                        Binding {
                            source: "good".into(),
                            operations: vec![],
                            subscriptions: vec!["events".into()],
                        },
                    ),
                    (
                        "bad".into(),
                        Binding {
                            source: "bad".into(),
                            operations: vec![],
                            subscriptions: vec!["events".into()],
                        },
                    ),
                ]),
            },
            "acme",
        )
        .await
        .unwrap();
    let mut stream = broker
        .stream(
            "artifact",
            vec![
                RequestedSubscription {
                    binding: "good".into(),
                    subscription: "events".into(),
                },
                RequestedSubscription {
                    binding: "bad".into(),
                    subscription: "events".into(),
                },
            ],
            BTreeMap::new(),
            StreamAdmission::new("acme", None),
            None,
        )
        .await
        .unwrap();
    let mut good_connected = false;
    let mut good_event = false;
    let mut bad_unavailable = false;
    while !(good_connected && good_event && bad_unavailable) {
        let item = timeout(Duration::from_secs(4), stream.receiver.recv())
            .await
            .unwrap()
            .unwrap()
            .envelope;
        if item.binding == "good"
            && item.event == "data:status"
            && item.data["state"] == "connected"
        {
            good_connected = true;
        }
        if item.binding == "good" && item.event == "dashboard-event" && item.id == "upstream-1" {
            good_event = true;
        }
        if item.binding == "bad"
            && item.event == "data:status"
            && item.data["state"] == "unavailable"
        {
            bad_unavailable = true;
        }
    }
    let mut saw_good_request = false;
    let mut saw_bad_request = false;
    while let Ok(Some(uri)) = timeout(Duration::from_millis(100), requests.recv()).await {
        saw_good_request |= uri == "/events";
        saw_bad_request |= uri == "/missing";
        if saw_good_request && saw_bad_request {
            break;
        }
    }
    assert!(saw_good_request && saw_bad_request);
    drop(stream);
    drop(server);
}

#[tokio::test]
async fn persisted_events_and_mapped_snapshot_keys_are_tenant_scoped() {
    let dir = support::TempDir::new("live-data-org");
    let pool = support::open_pool(dir.path());
    support::seed_org(&pool, "acme").await;
    support::seed_org(&pool, "beta").await;
    artifact_mcp::persistence::db::interact(&pool, |conn| {
        conn.execute("INSERT INTO artifacts(id,client_id,org,title) VALUES('mapped','publisher','acme','Data')",[]).map_err(|_|artifact_mcp::error::AppError::Internal)?;
        Ok(())
    }).await.unwrap();
    let raw=json!({"sources":[
        {"id":"a","org":"acme","kind":"push","operations":{"latest":{"key":"summary"}},"subscriptions":{"events":{"transport":"push"}}},
        {"id":"b","org":"beta","kind":"push","operations":{"latest":{"key":"summary"}},"subscriptions":{"events":{"transport":"push"}}}
    ]}).to_string();
    let bindings = |source: &str| BindingManifest {
        bindings: BTreeMap::from([(
            "reviews".into(),
            Binding {
                source: source.into(),
                operations: vec!["latest".into()],
                subscriptions: vec!["events".into()],
            },
        )]),
    };
    let first = DataBroker::from_json(&raw).unwrap().with_pool(pool.clone());
    first
        .set_bindings("mapped", bindings("a"), "acme")
        .await
        .unwrap();
    first
        .set_snapshot("mapped", "reviews", "summary", json!({"version":1}))
        .await
        .unwrap();
    first
        .append_events(
            "mapped",
            "reviews",
            "events",
            vec![Event {
                id: "one".into(),
                event: "deployment".into(),
                data: json!({"version":1}),
            }],
        )
        .await
        .unwrap();
    first
        .set_bindings("mapped", bindings("a"), "acme")
        .await
        .unwrap();
    drop(first);
    let second = DataBroker::from_json(&raw).unwrap().with_pool(pool.clone());
    assert_eq!(
        second
            .query("mapped", "reviews", "latest", json!({}), None)
            .await
            .unwrap(),
        json!({"version":1})
    );
    assert_eq!(
        second
            .append_events(
                "mapped",
                "reviews",
                "events",
                vec![Event {
                    id: "one".into(),
                    event: "deployment".into(),
                    data: json!(2)
                }]
            )
            .await
            .unwrap(),
        (0, 1)
    );
    let mut stream = second
        .stream(
            "mapped",
            vec![RequestedSubscription {
                binding: "reviews".into(),
                subscription: "events".into(),
            }],
            BTreeMap::new(),
            StreamAdmission::new("acme", None),
            None,
        )
        .await
        .unwrap();
    loop {
        let event = timeout(Duration::from_secs(2), stream.receiver.recv())
            .await
            .unwrap()
            .unwrap()
            .envelope;
        if event.event == "deployment" {
            assert_eq!(event.id, "one");
            assert_eq!(event.data, json!({"version":1}));
            break;
        }
    }
    drop(stream);
    artifact_mcp::persistence::db::interact(&pool, |conn| {
        conn.execute("UPDATE artifacts SET org='beta' WHERE id='mapped'", [])
            .map_err(|_| artifact_mcp::error::AppError::Internal)?;
        Ok(())
    })
    .await
    .unwrap();
    assert_eq!(
        second
            .query("mapped", "reviews", "latest", json!({}), None)
            .await
            .unwrap_err()
            .reason(),
        "not_found"
    );
    second
        .set_bindings("mapped", bindings("b"), "beta")
        .await
        .unwrap();
    assert_eq!(
        second
            .query("mapped", "reviews", "latest", json!({}), None)
            .await
            .unwrap_err()
            .reason(),
        "not_found"
    );
    let remaining=artifact_mcp::persistence::db::interact(&pool,|conn|{
        conn.query_row("SELECT (SELECT count(*) FROM artifact_data_snapshots)+(SELECT count(*) FROM artifact_data_events)",[],|row|row.get::<_,i64>(0)).map_err(|_|artifact_mcp::error::AppError::Internal)
    }).await.unwrap();
    assert_eq!(
        remaining, 0,
        "Rebinding after a tenant move discards prior tenant data"
    );
}

// Capacity bounds for live viewer streams (issue #67).

fn two_org_config() -> String {
    serde_json::to_string(&json!({"sources":[
        {"id":"push","org":"acme","kind":"push","operations":{"status":{"key":"status"}},"subscriptions":{"events":{"transport":"push"}}},
        {"id":"push2","org":"other-org","kind":"push","operations":{"status":{"key":"status"}},"subscriptions":{"events":{"transport":"push"}}}
    ]})).unwrap()
}

fn limited_broker(raw: &str, total: usize, per_org: usize, per_viewer: usize) -> DataBroker {
    DataBroker::from_json(raw).unwrap().with_live_data_limits(
        artifact_mcp::config::LiveDataLimits {
            max_streams: total,
            max_streams_per_org: per_org,
            max_streams_per_viewer: per_viewer,
        },
    )
}

async fn bind_reviews(broker: &DataBroker, id: &str, source: &str, org: &str) {
    broker
        .set_bindings(id, manifest(source, "reviews"), org)
        .await
        .unwrap();
}

async fn open_capacity_stream(
    broker: &DataBroker,
    id: &str,
    org: &str,
    viewer: Option<&str>,
) -> Result<artifact_mcp::data::DataStream, artifact_mcp::data::DataError> {
    broker
        .stream(
            id,
            vec![RequestedSubscription {
                binding: "reviews".into(),
                subscription: "events".into(),
            }],
            BTreeMap::new(),
            artifact_mcp::data::StreamAdmission::new(org, viewer.map(str::to_owned)),
            None,
        )
        .await
}

fn capacity_rejected(
    result: &Result<artifact_mcp::data::DataStream, artifact_mcp::data::DataError>,
) -> bool {
    matches!(result, Err(error) if error.reason() == "capacity_exceeded")
}

#[tokio::test]
async fn viewer_limit_reached_and_other_viewer_unaffected() {
    let broker = limited_broker(&config(), 10, 10, 1);
    bind_reviews(&broker, "artifact", "push", "acme").await;
    let ada = open_capacity_stream(&broker, "artifact", "acme", Some("ada@example.com"))
        .await
        .unwrap();
    assert!(capacity_rejected(
        &open_capacity_stream(&broker, "artifact", "acme", Some("ada@example.com")).await
    ));
    let ben = open_capacity_stream(&broker, "artifact", "acme", Some("ben@example.com"))
        .await
        .unwrap();
    drop(ben);
    assert!(
        capacity_rejected(
            &open_capacity_stream(&broker, "artifact", "acme", Some("ada@example.com")).await
        ),
        "ada still holds the only viewer slot"
    );
    drop(ada);
    assert!(
        open_capacity_stream(&broker, "artifact", "acme", Some("ada@example.com"))
            .await
            .is_ok(),
        "dropping releases the viewer slot"
    );
    let metrics = broker.render_prometheus();
    assert!(
        metrics.contains("artifact_mcp_live_data_streams_rejected_total{limit=\"viewer\"} 2"),
        "{metrics}"
    );
    assert!(
        metrics.contains("artifact_mcp_live_data_streams_admitted_total 3"),
        "{metrics}"
    );
}

#[tokio::test]
async fn org_limit_reached_and_other_org_unaffected() {
    let broker = limited_broker(&two_org_config(), 10, 1, 10);
    bind_reviews(&broker, "a1", "push", "acme").await;
    bind_reviews(&broker, "a2", "push2", "other-org").await;
    let first = open_capacity_stream(&broker, "a1", "acme", Some("ada@example.com"))
        .await
        .unwrap();
    assert!(
        capacity_rejected(
            &open_capacity_stream(&broker, "a1", "acme", Some("ben@example.com")).await
        ),
        "same organization, different viewer"
    );
    let other = open_capacity_stream(&broker, "a2", "other-org", Some("ben@example.com"))
        .await
        .unwrap();
    drop(first);
    drop(other);
}

#[tokio::test]
async fn total_limit_reached() {
    let broker = limited_broker(&two_org_config(), 1, 10, 10);
    bind_reviews(&broker, "a1", "push", "acme").await;
    bind_reviews(&broker, "a2", "push2", "other-org").await;
    let first = open_capacity_stream(&broker, "a1", "acme", Some("ada@example.com"))
        .await
        .unwrap();
    assert!(
        capacity_rejected(
            &open_capacity_stream(&broker, "a2", "other-org", Some("ben@example.com")).await
        ),
        "neither per-org nor per-viewer limit is reached"
    );
    drop(first);
}

#[tokio::test]
async fn concurrent_attempts_for_last_slot_admit_exactly_the_limit() {
    let broker = limited_broker(&config(), 4, 10, 10);
    bind_reviews(&broker, "artifact", "push", "acme").await;
    let mut set = tokio::task::JoinSet::new();
    for index in 0..16 {
        let broker = broker.clone();
        set.spawn(async move {
            open_capacity_stream(
                &broker,
                "artifact",
                "acme",
                Some(&format!("user{index}@example.com")),
            )
            .await
        });
    }
    let mut admitted = Vec::new();
    let mut rejected = 0;
    while let Some(result) = set.join_next().await {
        let stream = result.unwrap();
        if capacity_rejected(&stream) {
            rejected += 1;
        } else {
            admitted.push(stream.unwrap());
        }
    }
    assert_eq!(admitted.len(), 4, "exactly the total limit is admitted");
    assert_eq!(rejected, 12);
    drop(admitted);
    assert!(
        open_capacity_stream(&broker, "artifact", "acme", Some("later@example.com"))
            .await
            .is_ok(),
        "all slots are released after the concurrent burst"
    );
}

#[tokio::test]
async fn rejected_attempt_takes_no_slots() {
    let broker = limited_broker(&config(), 10, 2, 1);
    bind_reviews(&broker, "artifact", "push", "acme").await;
    let ada = open_capacity_stream(&broker, "artifact", "acme", Some("ada@example.com"))
        .await
        .unwrap();
    assert!(
        capacity_rejected(
            &open_capacity_stream(&broker, "artifact", "acme", Some("ada@example.com")).await
        ),
        "ada is at the per-viewer limit"
    );
    // ben would fit in org and total, so admission proves the rejection above
    // did not consume either.
    let ben = open_capacity_stream(&broker, "artifact", "acme", Some("ben@example.com"))
        .await
        .unwrap();
    assert!(
        capacity_rejected(
            &open_capacity_stream(&broker, "artifact", "acme", Some("carol@example.com")).await
        ),
        "organization is now at its limit"
    );
    drop(ada);
    assert!(
        open_capacity_stream(&broker, "artifact", "acme", Some("carol@example.com"))
            .await
            .is_ok(),
        "dropping releases the organization slot"
    );
    drop(ben);
}

#[tokio::test]
async fn org_move_while_stream_open_releases_where_taken() {
    let broker = limited_broker(&two_org_config(), 10, 1, 10);
    bind_reviews(&broker, "artifact", "push", "acme").await;
    let stream = open_capacity_stream(&broker, "artifact", "acme", Some("ada@example.com"))
        .await
        .unwrap();
    assert!(
        capacity_rejected(
            &open_capacity_stream(&broker, "artifact", "acme", Some("ben@example.com")).await
        ),
        "acme is full while the stream is open"
    );
    bind_reviews(&broker, "artifact", "push2", "other-org").await;
    drop(stream);
    // The slot was taken under acme, so dropping frees acme (not other-org).
    let acme = open_capacity_stream(&broker, "artifact", "acme", Some("ben@example.com"))
        .await
        .unwrap();
    drop(acme);
    let other = open_capacity_stream(&broker, "artifact", "other-org", Some("ben@example.com"))
        .await
        .unwrap();
    drop(other);
}

#[tokio::test]
async fn dropped_before_first_event_releases_slot() {
    let broker = limited_broker(&config(), 1, 10, 10);
    bind_reviews(&broker, "artifact", "push", "acme").await;
    let stream = open_capacity_stream(&broker, "artifact", "acme", Some("ada@example.com"))
        .await
        .unwrap();
    drop(stream);
    assert!(
        open_capacity_stream(&broker, "artifact", "acme", Some("ada@example.com"))
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn viewer_email_matching_is_case_insensitive() {
    let broker = limited_broker(&config(), 10, 10, 1);
    bind_reviews(&broker, "artifact", "push", "acme").await;
    let first = open_capacity_stream(&broker, "artifact", "acme", Some("Ada@Example.com"))
        .await
        .unwrap();
    assert!(capacity_rejected(
        &open_capacity_stream(&broker, "artifact", "acme", Some("ada@example.COM")).await
    ));
    drop(first);
}

#[tokio::test]
async fn viewer_limit_spans_organizations() {
    let broker = limited_broker(&two_org_config(), 10, 10, 2);
    bind_reviews(&broker, "a1", "push", "acme").await;
    bind_reviews(&broker, "a2", "push2", "other-org").await;
    let first = open_capacity_stream(&broker, "a1", "acme", Some("ada@example.com"))
        .await
        .unwrap();
    let second = open_capacity_stream(&broker, "a2", "other-org", Some("ada@example.com"))
        .await
        .unwrap();
    assert!(
        capacity_rejected(
            &open_capacity_stream(&broker, "a1", "acme", Some("ada@example.com")).await
        ),
        "the viewer limit counts across organizations"
    );
    let ben = open_capacity_stream(&broker, "a1", "acme", Some("ben@example.com"))
        .await
        .unwrap();
    drop(first);
    drop(second);
    drop(ben);
}

#[tokio::test]
async fn viewer_without_email_counts_only_against_org_and_total() {
    let broker = limited_broker(&config(), 10, 2, 1);
    bind_reviews(&broker, "artifact", "push", "acme").await;
    let first = open_capacity_stream(&broker, "artifact", "acme", None)
        .await
        .unwrap();
    let second = open_capacity_stream(&broker, "artifact", "acme", None)
        .await
        .unwrap();
    assert!(
        capacity_rejected(&open_capacity_stream(&broker, "artifact", "acme", None).await),
        "the organization limit applies without an email"
    );
    drop(first);
    drop(second);
}

#[tokio::test]
async fn no_valid_binding_takes_no_slot() {
    let broker = limited_broker(&config(), 1, 10, 10);
    bind_reviews(&broker, "artifact", "push", "acme").await;
    let error = broker
        .stream(
            "artifact",
            vec![RequestedSubscription {
                binding: "missing".into(),
                subscription: "events".into(),
            }],
            BTreeMap::new(),
            artifact_mcp::data::StreamAdmission::new("acme", None),
            None,
        )
        .await
        .unwrap_err();
    assert_eq!(error.reason(), "not_found");
    assert!(
        open_capacity_stream(&broker, "artifact", "acme", Some("ada@example.com"))
            .await
            .is_ok(),
        "the rejected request used no slot"
    );
}

#[tokio::test]
async fn capacity_metrics_report_admitted_rejected_released_and_active() {
    let broker = limited_broker(&config(), 10, 1, 10);
    bind_reviews(&broker, "artifact", "push", "acme").await;
    let first = open_capacity_stream(&broker, "artifact", "acme", Some("ada@example.com"))
        .await
        .unwrap();
    assert!(capacity_rejected(
        &open_capacity_stream(&broker, "artifact", "acme", Some("ben@example.com")).await
    ));
    let metrics = broker.render_prometheus();
    assert!(
        metrics.contains("artifact_mcp_live_data_streams_active 1"),
        "{metrics}"
    );
    assert!(
        metrics.contains("artifact_mcp_live_data_streams_admitted_total 1"),
        "{metrics}"
    );
    assert!(
        metrics.contains("artifact_mcp_live_data_streams_rejected_total{limit=\"org\"} 1"),
        "{metrics}"
    );
    assert!(
        metrics.contains("artifact_mcp_live_data_streams_rejected_total{limit=\"total\"} 0"),
        "{metrics}"
    );
    drop(first);
    let metrics = broker.render_prometheus();
    assert!(
        metrics.contains("artifact_mcp_live_data_streams_active 0"),
        "{metrics}"
    );
    assert!(
        metrics.contains("artifact_mcp_live_data_streams_released_total 1"),
        "{metrics}"
    );
    assert!(
        !metrics.contains("ada@example.com"),
        "metrics must not carry emails"
    );
}

#[tokio::test]
async fn ten_thousand_streams_under_contention_release_every_slot() {
    let started = std::time::Instant::now();
    let broker = limited_broker(&config(), 1024, 1024, 1024);
    bind_reviews(&broker, "artifact", "push", "acme").await;
    for index in 0..10_000 {
        let stream = open_capacity_stream(
            &broker,
            "artifact",
            "acme",
            Some(&format!("user{index}@example.com")),
        )
        .await
        .unwrap_or_else(|error| panic!("sequential stream {index}: {error}"));
        drop(stream);
    }
    let mut set = tokio::task::JoinSet::new();
    for worker in 0..8 {
        let broker = broker.clone();
        set.spawn(async move {
            for index in 0..250 {
                let stream = open_capacity_stream(
                    &broker,
                    "artifact",
                    "acme",
                    Some(&format!("worker{worker}-{index}@example.com")),
                )
                .await
                .unwrap_or_else(|error| panic!("contended stream {worker}/{index}: {error}"));
                drop(stream);
            }
        });
    }
    while let Some(result) = set.join_next().await {
        result.unwrap();
    }
    assert!(
        started.elapsed() < Duration::from_secs(60),
        "churn took {:?}",
        started.elapsed()
    );
    let metrics = broker.render_prometheus();
    assert!(
        metrics.contains("artifact_mcp_live_data_streams_active 0"),
        "{metrics}"
    );
    assert!(
        metrics.contains("artifact_mcp_live_data_streams_admitted_total 12000"),
        "{metrics}"
    );
    assert!(
        metrics.contains("artifact_mcp_live_data_streams_released_total 12000"),
        "{metrics}"
    );
    assert!(
        open_capacity_stream(&broker, "artifact", "acme", Some("after@example.com"))
            .await
            .is_ok(),
        "no slot remains in use after the churn"
    );
}

// Issue #70 part 2: a viewer whose revision is below the manifest's
// min_revision is stale. Cases: below / equal / above min_revision, no
// revision, no bindings row, a stale query sending nothing upstream,
// and a manifest re-apply (the only store-level effect a content-only
// update could have) leaving min_revision alone.

async fn set_min_revision(
    pool: &artifact_mcp::persistence::db::DbPool,
    id: &str,
    min_revision: i64,
) {
    let id = id.to_owned();
    artifact_mcp::persistence::db::interact(pool, move |conn| {
        conn.execute(
            "UPDATE artifact_data_bindings SET min_revision = ?1 WHERE artifact_id = ?2",
            rusqlite::params![min_revision, id],
        )
        .map(|_| ())
        .map_err(|_| artifact_mcp::error::AppError::Internal)
    })
    .await
    .expect("set min_revision");
}

/// A SQLite-backed store whose `artifact` row exists, bound to the push
/// manifest, with `min_revision` set directly (as part 1's combined
/// publication would have left it).
async fn stale_store() -> (
    support::TempDir,
    artifact_mcp::persistence::db::DbPool,
    DataBroker,
) {
    let dir = support::TempDir::new("live-data-stale");
    let pool = support::open_pool(dir.path());
    support::seed_org(&pool, "acme").await;
    artifact_mcp::persistence::db::interact(&pool, |conn| {
        conn.execute("INSERT INTO artifacts (id, client_id, org, title) VALUES ('artifact', 'publisher', 'acme', 'Data')", []).map_err(|_| artifact_mcp::error::AppError::Internal)?;
        Ok(())
    }).await.unwrap();
    let broker = DataBroker::from_json(&config())
        .unwrap()
        .with_pool(pool.clone());
    broker
        .set_bindings("artifact", manifest("push", "status"), "acme")
        .await
        .expect("bind");
    set_min_revision(&pool, "artifact", 5).await;
    (dir, pool, broker)
}

#[tokio::test]
async fn try_bindings_rejects_a_revision_below_min_revision() {
    let (_dir, _pool, broker) = stale_store().await;
    let stale = broker
        .try_bindings("artifact", Some(4))
        .await
        .expect_err("revision below min_revision is stale");
    assert_eq!(stale.reason(), "stale_revision");
    assert!(
        broker.try_bindings("artifact", Some(5)).await.is_ok(),
        "equal"
    );
    assert!(
        broker.try_bindings("artifact", Some(6)).await.is_ok(),
        "above"
    );
    assert!(
        broker.try_bindings("artifact", None).await.is_ok(),
        "no revision"
    );
    // An artifact without a bindings row has min_revision 0, so any
    // revision is current and the manifest is the default one.
    let unbound = broker
        .try_bindings("unbound", Some(1))
        .await
        .expect("no bindings row");
    assert!(unbound.bindings.is_empty());
}

#[tokio::test]
async fn query_rejects_a_revision_below_min_revision_before_reading_the_snapshot() {
    let (_dir, _pool, broker) = stale_store().await;
    broker
        .set_snapshot(
            "artifact",
            "status",
            "status",
            serde_json::json!({"ok": true}),
        )
        .await
        .expect("seed snapshot");
    let stale = broker
        .query("artifact", "status", "status", json!({}), Some(4))
        .await
        .expect_err("stale query");
    assert_eq!(stale.reason(), "stale_revision");
    assert_eq!(
        broker
            .query("artifact", "status", "status", json!({}), Some(5))
            .await
            .expect("equal revision reads"),
        serde_json::json!({"ok": true})
    );
}

#[tokio::test]
async fn stream_rejects_a_revision_below_min_revision() {
    let (_dir, _pool, broker) = stale_store().await;
    let topic = || artifact_mcp::data::RequestedSubscription {
        binding: "status".into(),
        subscription: "events".into(),
    };
    let stale = broker
        .stream(
            "artifact",
            vec![topic()],
            BTreeMap::new(),
            artifact_mcp::data::StreamAdmission::new("acme", None),
            Some(4),
        )
        .await
        .expect_err("stale stream");
    assert_eq!(stale.reason(), "stale_revision");
    let stream = broker
        .stream(
            "artifact",
            vec![topic()],
            BTreeMap::new(),
            artifact_mcp::data::StreamAdmission::new("acme", None),
            Some(5),
        )
        .await
        .expect("equal revision opens");
    drop(stream);
}

#[tokio::test]
async fn query_stream_rejects_stale_before_sending_anything_upstream() {
    let (base, mut requests_rx, _task) = start_http_source().await;
    let dir = support::TempDir::new("live-data-stale-upstream");
    let pool = support::open_pool(dir.path());
    support::seed_org(&pool, "acme").await;
    artifact_mcp::persistence::db::interact(&pool, |conn| {
        conn.execute("INSERT INTO artifacts (id, client_id, org, title) VALUES ('artifact', 'publisher', 'acme', 'Data')", []).map_err(|_| artifact_mcp::error::AppError::Internal)?;
        Ok(())
    }).await.unwrap();
    let _dir = dir;
    let cfg = serde_json::to_string(&json!({"sources":[{
        "id": "http", "org": "acme", "kind": "http",
        "base_url": base,
        "operations": {"status": {"path": "/events", "method": "GET", "stream": true}},
        "subscriptions": {}
    }]}))
    .unwrap();
    let broker = DataBroker::from_json(&cfg).unwrap().with_pool(pool.clone());
    broker
        .set_bindings(
            "artifact",
            BindingManifest {
                bindings: BTreeMap::from([(
                    "items".into(),
                    Binding {
                        source: "http".into(),
                        operations: vec!["status".into()],
                        subscriptions: vec![],
                    },
                )]),
            },
            "acme",
        )
        .await
        .expect("bind");
    set_min_revision(&pool, "artifact", 2).await;

    let stale = broker
        .query_stream("artifact", "items", "status", json!({}), Some(1))
        .await
        .expect_err("stale query_stream");
    assert_eq!(stale.reason(), "stale_revision");
    assert!(
        requests_rx.try_recv().is_err(),
        "stale request sent upstream"
    );

    // Current: the check passes through, so the upstream request is
    // made (the test source answers with JSON, which the NDJSON reader
    // rejects as unavailable, not as stale).
    let current = broker
        .query_stream("artifact", "items", "status", json!({}), Some(2))
        .await;
    assert_ne!(
        current.as_ref().err().map(|error| error.reason()),
        Some("stale_revision"),
        "equal revision passes the stale check"
    );
    assert!(
        timeout(Duration::from_secs(2), requests_rx.recv())
            .await
            .is_ok_and(|request| request.is_some()),
        "current request reached upstream"
    );
}

#[tokio::test]
async fn reapplying_a_manifest_keeps_min_revision() {
    let (_dir, _pool, broker) = stale_store().await;
    broker
        .set_bindings("artifact", manifest("push", "status"), "acme")
        .await
        .expect("re-apply same manifest");
    assert_eq!(
        broker
            .try_bindings("artifact", Some(4))
            .await
            .expect_err("still stale after re-apply")
            .reason(),
        "stale_revision"
    );
    assert!(broker.try_bindings("artifact", Some(5)).await.is_ok());
}
