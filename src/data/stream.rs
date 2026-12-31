//! Viewer subscription streams over push, poll, and SSE transports.
use super::DataError;
use super::{
    Binding, DataBroker, DataEnvelope, DataStream, MAX_BYTES, MAX_STREAM_BYTES, QueuedEnvelope,
    RequestedSubscription, SourceConfig, StreamAdmission, SubscriptionConfig,
    validate::{valid_event_text, valid_name},
};
use reqwest::Url;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    sync::Arc,
    time::Duration,
};
use tokio::sync::{Semaphore, mpsc};

/// A sender for one viewer stream: the 32-envelope queue, plus a
/// semaphore holding [`MAX_STREAM_BYTES`] of queued JSON. Envelopes
/// carry their owned permits into the queue, so the bytes are freed
/// when the envelope is dropped after the route writes it.
#[derive(Clone)]
pub(super) struct StreamSender {
    tx: mpsc::Sender<QueuedEnvelope>,
    bytes: Arc<Semaphore>,
}

/// One resolved subscription and its cancellation channel for the reconnect loop.
pub(super) struct SubscriptionRun {
    id: String,
    topic: RequestedSubscription,
    binding: Binding,
    source: SourceConfig,
    sub: SubscriptionConfig,
    cursor: Option<String>,
    tx: StreamSender,
}

impl DataBroker {
    /// Open a stream, admitting it under `admission`: the artifact's current
    /// owner organization and the verified viewer's email, when known.
    /// Every caller must supply it; there is no fallback identity.
    pub async fn stream(
        &self,
        id: &str,
        topics: Vec<RequestedSubscription>,
        cursor: BTreeMap<String, String>,
        admission: StreamAdmission,
        revision: Option<u64>,
    ) -> Result<DataStream, DataError> {
        if topics.is_empty() || topics.len() > 16 {
            return Err(DataError::BadParams);
        }
        let mut unique = HashSet::new();
        let mut selected = Vec::new();
        for topic in topics {
            if !valid_name(&topic.binding)
                || !valid_name(&topic.subscription)
                || !unique.insert(format!("{}:{}", topic.binding, topic.subscription))
            {
                return Err(DataError::BadParams);
            }
            let (binding, source) = self.binding_source(id, &topic.binding, revision).await?;
            if !binding.subscriptions.contains(&topic.subscription) {
                return Err(DataError::NotFound);
            }
            let sub = source
                .subscriptions
                .get(&topic.subscription)
                .ok_or(DataError::NotFound)?
                .clone();
            selected.push((topic, binding, source, sub));
        }
        // Validation above has passed, so a capacity rejection here takes
        // no slot. The guard is held by the returned stream and releases the
        // slots captured at admission when the stream ends, whatever the
        // reason. A limit rejection is not an error and is not logged at
        // error level; only which limit was reached is recorded.
        let capacity_guard = self.capacity.acquire(&admission).map_err(|limit| {
            tracing::debug!(
                limit = limit.label(),
                "live-data stream rejected by capacity"
            );
            DataError::CapacityExceeded
        })?;
        let (tx, receiver) = mpsc::channel(32);
        let tx = StreamSender {
            tx,
            bytes: Arc::new(Semaphore::new(MAX_STREAM_BYTES)),
        };
        let mut tasks = Vec::new();
        for (topic, binding, source, sub) in selected {
            let broker = self.clone();
            let tx = tx.clone();
            let id = id.to_owned();
            let previous = cursor
                .get(&format!("{}:{}", topic.binding, topic.subscription))
                .cloned();
            tasks.push(tokio::spawn(async move {
                broker
                    .run_subscription(SubscriptionRun {
                        id,
                        topic,
                        binding,
                        source,
                        sub,
                        cursor: previous,
                        tx,
                    })
                    .await;
            }));
        }
        Ok(DataStream {
            receiver,
            tasks,
            _capacity_guard: capacity_guard,
        })
    }
    pub(super) async fn current_binding(
        &self,
        id: &str,
        topic: &RequestedSubscription,
        expected: &Binding,
    ) -> bool {
        let Ok((org, manifest, _min_revision)) = self.load_bindings(id).await else {
            return false;
        };
        let Some(current) = manifest.bindings.get(&topic.binding) else {
            return false;
        };
        self.source_record(&current.source)
            .await
            .is_ok_and(|(source, _, _, _)| {
                source.org == org
                    && current == expected
                    && current.subscriptions.contains(&topic.subscription)
            })
    }
    pub(super) async fn current_source(
        &self,
        id: &str,
        binding: &Binding,
        subscription: &str,
        source: &SourceConfig,
    ) -> Option<(SourceConfig, SubscriptionConfig)> {
        let current = self.source_record(&binding.source).await.ok()?;
        if current.0.org != self.load_bindings(id).await.ok()?.0 {
            return None;
        }
        if serde_json::to_vec(&current.0).ok() == serde_json::to_vec(source).ok() {
            return None;
        }
        Some((
            current.0.clone(),
            current.0.subscriptions.get(subscription).cloned()?,
        ))
    }
    pub(super) async fn run_subscription(&self, run: SubscriptionRun) {
        let SubscriptionRun {
            id,
            topic,
            binding,
            mut source,
            mut sub,
            mut cursor,
            tx,
        } = run;
        let mut backoff = 1;
        loop {
            if tx.tx.is_closed() || !self.current_binding(&id, &topic, &binding).await {
                break;
            }
            if let Ok((_, enabled, _, _)) = self.source_record(&binding.source).await
                && !enabled
            {
                if emit(&tx, &topic, "data:status", "", json!({"state":"disabled"}))
                    .await
                    .is_err()
                {
                    break;
                }
                tokio::select! { _=tx.tx.closed()=>break, _=tokio::time::sleep(Duration::from_secs(2))=>{} }
                continue;
            }
            if let Some((changed_source, changed_sub)) = self
                .current_source(&id, &binding, &topic.subscription, &source)
                .await
            {
                source = changed_source;
                sub = changed_sub;
                cursor = None;
                if emit(
                    &tx,
                    &topic,
                    "data:resync",
                    "",
                    json!({"reason":"source_changed"}),
                )
                .await
                .is_err()
                {
                    break;
                }
            }
            let result = match sub.transport.as_str() {
                "push" => {
                    self.push_stream(&id, &topic, &binding, &mut cursor, &tx)
                        .await
                }
                "poll" => {
                    self.poll_stream(&id, &topic, &binding, &source, &sub, &tx)
                        .await
                }
                _ => {
                    self.sse_stream(&id, &topic, &binding, &source, &sub, &mut cursor, &tx)
                        .await
                }
            };
            if sub.transport == "sse"
                && let Err(error) = &result
            {
                self.record_event_health(&binding.source, Err(error)).await;
            }
            if tx.tx.is_closed() || !self.current_binding(&id, &topic, &binding).await {
                break;
            }
            let state = if result.is_err() {
                "unavailable"
            } else {
                "reconnecting"
            };
            if emit(&tx, &topic, "data:status", "", json!({"state":state}))
                .await
                .is_err()
            {
                break;
            }
            tokio::select! { _=tx.tx.closed()=>break, _=tokio::time::sleep(Duration::from_secs(backoff))=>{} }
            backoff = (backoff * 2).min(30);
        }
    }
    pub(super) async fn push_stream(
        &self,
        id: &str,
        topic: &RequestedSubscription,
        binding: &Binding,
        cursor: &mut Option<String>,
        tx: &StreamSender,
    ) -> Result<(), DataError> {
        emit(tx, topic, "data:status", "", json!({"state":"connected"})).await?;
        loop {
            if !self.current_binding(id, topic, binding).await {
                return Ok(());
            }
            if !self
                .source_record(&binding.source)
                .await
                .is_ok_and(|(_, enabled, _, _)| enabled)
            {
                return Ok(());
            }
            let (events, gap, more) = self
                .stored_events_batch(id, &topic.binding, &topic.subscription, cursor.as_deref())
                .await?;
            if gap {
                emit(tx, topic, "data:resync", "", json!({"reason":"gap"})).await?;
                *cursor = None;
            }
            for e in events {
                self.record_event_health(&binding.source, Ok(())).await;
                emit(tx, topic, &e.event, &e.id, e.data).await?;
                *cursor = Some(e.id);
            }
            // A full batch goes on to the next batch at once; only a
            // batch that reached the last retained event waits.
            if !more {
                tokio::select! { _=tx.tx.closed()=>return Ok(()), _=tokio::time::sleep(Duration::from_millis(250))=>{} }
            }
        }
    }
    pub(super) async fn poll_stream(
        &self,
        id: &str,
        topic: &RequestedSubscription,
        binding: &Binding,
        source: &SourceConfig,
        sub: &SubscriptionConfig,
        tx: &StreamSender,
    ) -> Result<(), DataError> {
        let operation = source
            .operations
            .get(sub.operation.as_deref().ok_or(DataError::Unavailable)?)
            .ok_or(DataError::Unavailable)?;
        loop {
            if !self.current_binding(id, topic, binding).await {
                return Ok(());
            }
            if !self
                .source_record(&binding.source)
                .await
                .is_ok_and(|(_, enabled, _, _)| enabled)
            {
                return Ok(());
            }
            let result = self.http_query(source, operation, &json!({})).await;
            self.record_query_health(&binding.source, result.as_ref().map(|_| ()))
                .await;
            let value = result?;
            emit(tx, topic, "data:status", "", json!({"state":"connected"})).await?;
            self.record_event_health(&binding.source, Ok(())).await;
            emit(tx, topic, "message", "", value).await?;
            tokio::select! { _=tx.tx.closed()=>return Ok(()), _=tokio::time::sleep(Duration::from_millis(sub.interval_ms))=>{} }
        }
    }
    #[expect(
        clippy::too_many_arguments,
        reason = "The SSE connector needs its binding for revocation checks; its sole caller forwards the resolved subscription and channels."
    )]
    pub(super) async fn sse_stream(
        &self,
        id: &str,
        topic: &RequestedSubscription,
        binding: &Binding,
        source: &SourceConfig,
        sub: &SubscriptionConfig,
        cursor: &mut Option<String>,
        tx: &StreamSender,
    ) -> Result<(), DataError> {
        let mut url = Url::parse(source.base_url.as_deref().ok_or(DataError::Unavailable)?)
            .map_err(|error| DataError::internal("sse stream", error))?;
        url.set_path(&format!(
            "{}{}",
            url.path().trim_end_matches('/'),
            sub.path.as_deref().ok_or(DataError::Unavailable)?
        ));
        let mut request = self
            .client
            .get(url)
            .headers(self.resolved_headers(source)?)
            .header("accept", "text/event-stream");
        if let Some(previous) = cursor.as_ref() {
            request = request.header("last-event-id", previous);
        }
        let mut response = tokio::time::timeout(Duration::from_secs(10), request.send())
            .await
            .map_err(|error| DataError::internal("sse stream", error))?
            .map_err(|error| DataError::internal("sse stream", error))?;
        if !response.status().is_success()
            || !response
                .headers()
                .get("content-type")
                .and_then(|v| v.to_str().ok())
                .is_some_and(|s| s.starts_with("text/event-stream"))
        {
            return Err(DataError::Unavailable);
        }
        emit(tx, topic, "data:status", "", json!({"state":"connected"})).await?;
        let mut activity = tokio::time::Instant::now();
        let mut pending = Vec::new();
        let mut event = String::new();
        let mut data = String::new();
        let mut event_id = String::new();
        let mut frame_bytes = 0;
        let mut check = tokio::time::interval(Duration::from_secs(2));
        loop {
            let chunk = tokio::select! {
                _=tx.tx.closed()=>return Ok(()),
                _=check.tick()=>{if !self.current_binding(id,topic,binding).await || !self.source_record(&binding.source).await.is_ok_and(|(_, enabled, _, _)| enabled) {return Ok(())}
                    if self.current_source(id,binding,&topic.subscription,source).await.is_some() {return Ok(())}
                    if activity.elapsed()>Duration::from_secs(45){return Err(DataError::Unavailable)}continue;},
                chunk=response.chunk()=>chunk.map_err(|error| DataError::internal("sse stream", error))?,
            };
            let Some(chunk) = chunk else { return Ok(()) };
            activity = tokio::time::Instant::now();
            if pending.len() + chunk.len() > MAX_BYTES {
                return Err(DataError::TooLarge);
            }
            pending.extend_from_slice(&chunk);
            while let Some(pos) = pending.iter().position(|b| *b == b'\n') {
                let bytes: Vec<u8> = pending.drain(..=pos).collect();
                frame_bytes += bytes.len();
                if frame_bytes > MAX_BYTES {
                    return Err(DataError::TooLarge);
                }
                let line = std::str::from_utf8(&bytes[..pos])
                    .map_err(|error| DataError::internal("sse stream", error))?
                    .trim_end_matches('\r');
                if line.is_empty() {
                    let kind = if event.is_empty() { "message" } else { &event };
                    if !data.is_empty()
                        && (sub.events.is_empty() && kind == "message"
                            || sub.events.iter().any(|s| s == kind))
                    {
                        let text = data.strip_suffix('\n').unwrap_or(&data);
                        let value = serde_json::from_str(text)
                            .unwrap_or_else(|_| Value::String(text.to_owned()));
                        self.record_event_health(&binding.source, Ok(())).await;
                        emit(tx, topic, kind, &event_id, value).await?;
                        if !event_id.is_empty() {
                            *cursor = Some(event_id.clone());
                        }
                    }
                    event.clear();
                    data.clear();
                    event_id.clear();
                    frame_bytes = 0;
                } else if !line.starts_with(':') {
                    let (field, value) = line.split_once(':').unwrap_or((line, ""));
                    let value = value.strip_prefix(' ').unwrap_or(value);
                    match field {
                        "event" => event = value.into(),
                        "data" => {
                            data.push_str(value);
                            data.push('\n');
                        }
                        "id" if valid_event_text(value) => event_id = value.into(),
                        _ => {}
                    }
                }
            }
        }
    }
}
pub(super) async fn emit(
    tx: &StreamSender,
    topic: &RequestedSubscription,
    event: &str,
    id: &str,
    data: Value,
) -> Result<(), DataError> {
    let envelope = DataEnvelope {
        binding: topic.binding.clone(),
        subscription: topic.subscription.clone(),
        event: event.into(),
        id: id.into(),
        data,
    };
    // One serialization here measures the envelope and is reused by
    // the route; the semaphore is fair, so topics that wait for
    // bytes are served in the order they arrived.
    let json =
        serde_json::to_string(&envelope).map_err(|error| DataError::internal("emit", error))?;
    // An envelope larger than the bound counts as the whole bound, so
    // it can still be sent alone and the request never exceeds the
    // semaphore's total.
    let cost = json.len().min(MAX_STREAM_BYTES) as u32;
    let bytes = Arc::clone(&tx.bytes);
    let acquired = tokio::select! {
        acquired = bytes.acquire_many_owned(cost) => acquired,
        _ = tx.tx.closed() => return Err(DataError::Unavailable),
    };
    let permits = acquired.map_err(|error| DataError::internal("emit", error))?;
    tx.tx
        .send(QueuedEnvelope {
            envelope,
            json,
            permits,
        })
        .await
        .map_err(|error| DataError::internal("emit", error))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Arc;

    fn topic(binding: &str) -> RequestedSubscription {
        RequestedSubscription {
            binding: binding.into(),
            subscription: "events".into(),
        }
    }

    fn sender(capacity: usize) -> (StreamSender, mpsc::Receiver<QueuedEnvelope>) {
        let (tx, receiver) = mpsc::channel(capacity);
        (
            StreamSender {
                tx,
                bytes: Arc::new(Semaphore::new(MAX_STREAM_BYTES)),
            },
            receiver,
        )
    }

    fn large(text_len: usize) -> Value {
        json!("x".repeat(text_len))
    }

    #[tokio::test]
    async fn emit_holds_bytes_until_envelope_is_dropped() {
        let (tx, mut receiver) = sender(32);
        let before = tx.bytes.available_permits();
        emit(
            &tx,
            &topic("reviews"),
            "dashboard-event",
            "e1",
            large(250_000),
        )
        .await
        .unwrap();
        let held = tx.bytes.available_permits();
        assert!(held < before, "envelope must hold its JSON bytes");
        let queued = tokio::time::timeout(Duration::from_secs(10), receiver.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            tx.bytes.available_permits(),
            held,
            "recv alone frees nothing"
        );
        drop(queued);
        assert_eq!(
            tx.bytes.available_permits(),
            before,
            "dropping the envelope frees its bytes"
        );
    }

    #[tokio::test]
    async fn emit_of_event_larger_than_bound_sends_alone() {
        let (tx, mut receiver) = sender(32);
        // Larger than the 4 MiB bound: the cost is capped at the whole
        // bound, so the envelope can still go when the bound is free
        // and the semaphore does not panic on an over-total request.
        emit(
            &tx,
            &topic("reviews"),
            "dashboard-event",
            "big",
            large(5_000_000),
        )
        .await
        .unwrap();
        assert_eq!(tx.bytes.available_permits(), 0);
        let queued = tokio::time::timeout(Duration::from_secs(10), receiver.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(queued.envelope.id, "big");
        drop(queued);
        assert_eq!(tx.bytes.available_permits(), MAX_STREAM_BYTES);
    }

    #[tokio::test]
    async fn emit_waits_for_bytes_and_ends_when_receiver_drops() {
        let (tx, receiver) = sender(32);
        // Fill the byte bound with one oversized envelope.
        emit(
            &tx,
            &topic("reviews"),
            "dashboard-event",
            "big",
            large(5_000_000),
        )
        .await
        .unwrap();
        let waiting = tokio::spawn({
            let tx = tx.clone();
            async move { emit(&tx, &topic("audit"), "dashboard-event", "q1", large(10)).await }
        });
        // Let the spawned task register as a byte waiter before the
        // disconnect; on the current-thread runtime a yield runs it
        // until it blocks on the semaphore.
        for _ in 0..10 {
            tokio::task::yield_now().await;
        }
        drop(receiver);
        let result = tokio::time::timeout(Duration::from_secs(10), waiting)
            .await
            .unwrap()
            .unwrap();
        assert!(result.is_err(), "byte wait must end on disconnect");
        assert_eq!(
            tx.bytes.available_permits(),
            MAX_STREAM_BYTES,
            "dropping the receiver drops queued envelopes and frees their bytes"
        );
    }

    #[tokio::test]
    async fn emit_waits_for_queue_place_and_ends_when_receiver_drops() {
        let (tx, receiver) = sender(1);
        emit(&tx, &topic("reviews"), "dashboard-event", "e1", json!(1))
            .await
            .unwrap();
        let waiting = tokio::spawn({
            let tx = tx.clone();
            async move { emit(&tx, &topic("audit"), "dashboard-event", "q1", json!(2)).await }
        });
        for _ in 0..10 {
            tokio::task::yield_now().await;
        }
        drop(receiver);
        let result = tokio::time::timeout(Duration::from_secs(10), waiting)
            .await
            .unwrap()
            .unwrap();
        assert!(result.is_err(), "queue wait must end on disconnect");
        assert_eq!(
            tx.bytes.available_permits(),
            MAX_STREAM_BYTES,
            "dropping the receiver drops the queued envelope and frees the failed send's permits"
        );
    }

    /// Fill the queue from `BUSY` topics that never stop, let a quiet topic wait for a place, and
    /// count the envelopes the viewer reads before the quiet one. `slow` lets the topics run
    /// after every read; otherwise the viewer empties the queue before any of them runs.
    async fn envelopes_before_a_quiet_topic(slow: bool) -> usize {
        // These tests have one thread, so a yield lets every other task run until it waits.
        async fn let_topics_run() {
            for _ in 0..10 {
                tokio::task::yield_now().await;
            }
        }
        let (tx, mut receiver) = sender(32);
        for index in 0..BUSY {
            let tx = tx.clone();
            tokio::spawn(async move {
                let topic = topic(&format!("busy{index}"));
                while emit(&tx, &topic, "dashboard-event", "b", json!(1))
                    .await
                    .is_ok()
                {}
            });
        }
        while receiver.len() < 32 {
            tokio::task::yield_now().await;
        }
        let_topics_run().await;
        tokio::spawn({
            let tx = tx.clone();
            async move { emit(&tx, &topic("quiet"), "dashboard-event", "q", json!(1)).await }
        });
        let_topics_run().await;
        let mut before = 0;
        loop {
            let queued = tokio::time::timeout(Duration::from_secs(60), receiver.recv())
                .await
                .unwrap()
                .unwrap();
            if queued.envelope.binding == "quiet" {
                return before;
            }
            before += 1;
            assert!(before < 1_000, "the quiet topic is starved");
            if slow {
                let_topics_run().await;
            }
        }
    }

    const BUSY: usize = 15;

    #[tokio::test]
    async fn a_slow_viewer_gets_a_waiting_topic_after_the_queue_and_the_other_topics() {
        // Each read frees one place, and the topic that waited longest takes it.
        assert_eq!(envelopes_before_a_quiet_topic(true).await, 32 + BUSY);
    }

    #[tokio::test]
    async fn a_fast_viewer_gets_a_waiting_topic_within_two_queue_lengths() {
        // Emptying the queue at once frees more places than there are waiting topics. The first
        // topic to run can take the spare ones, but the quiet topic already holds its place.
        let before = envelopes_before_a_quiet_topic(false).await;
        assert!(before <= 2 * 32, "{before} envelopes came first");
    }

    #[tokio::test]
    async fn byte_waiters_are_served_in_wait_order() {
        let (tx, mut receiver) = sender(32);
        // Hold the whole bound, then queue two waiters, first and
        // second. The semaphore serves waiting tasks in the order
        // they arrived, so `first` must be delivered before `second`
        // once the bound is released.
        let held = tx
            .bytes
            .clone()
            .acquire_many_owned(MAX_STREAM_BYTES as u32)
            .await;
        let first = tokio::spawn({
            let tx = tx.clone();
            async move { emit(&tx, &topic("first"), "dashboard-event", "f1", json!(1)).await }
        });
        for _ in 0..10 {
            tokio::task::yield_now().await;
        }
        let second = tokio::spawn({
            let tx = tx.clone();
            async move { emit(&tx, &topic("second"), "dashboard-event", "s1", json!(2)).await }
        });
        for _ in 0..10 {
            tokio::task::yield_now().await;
        }
        drop(held);
        let first_queued = tokio::time::timeout(Duration::from_secs(10), receiver.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(first_queued.envelope.binding, "first");
        let second_queued = tokio::time::timeout(Duration::from_secs(10), receiver.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(second_queued.envelope.binding, "second");
        first.await.unwrap().unwrap();
        second.await.unwrap().unwrap();
    }
}
