//! Authenticated live-data queries and one multiplexed viewer event stream.
use crate::ports::data::DataError;
use crate::{
    AppDeps,
    data::{RequestedSubscription, StreamAdmission},
    http::routes::artifact::authorize,
};
use axum::{
    Json, Router,
    extract::{Path, Request, State},
    http::{StatusCode, header},
    response::{
        IntoResponse, Response, Sse,
        sse::{Event, KeepAlive},
    },
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    convert::Infallible,
    time::Duration,
};

pub(crate) fn router() -> Router<AppDeps> {
    Router::new()
        .route("/{id}/data", get(manifest))
        .route("/{id}/data/query", post(query))
        .route("/{id}/data/stream", post(stream))
        .route("/{id}/data/events", get(events))
}
fn failure(reason: &DataError) -> Response {
    let (status, reason) = match reason {
        DataError::BadParams => (StatusCode::BAD_REQUEST, "bad_params"),
        DataError::NotFound => (StatusCode::NOT_FOUND, "not_found"),
        DataError::TooLarge => (StatusCode::PAYLOAD_TOO_LARGE, "too_large"),
        DataError::StaleRevision => (StatusCode::CONFLICT, "stale_revision"),
        DataError::StaleVersion
        | DataError::SourceConflict
        | DataError::SourceInUse
        | DataError::BindingInUse
        | DataError::OrgInUse
        | DataError::OperatorReadOnly
        | DataError::Unavailable
        | DataError::TestUnavailable
        | DataError::InvalidSource
        | DataError::InvalidDataSources
        | DataError::MissingReference
        | DataError::CredentialReferenceNotAllowed
        | DataError::UnknownOrg
        | DataError::ConfigError
        | DataError::Internal
        | DataError::CapacityExceeded => (StatusCode::BAD_GATEWAY, "data_unavailable"),
    };
    (
        status,
        [(header::CACHE_CONTROL, "no-store")],
        Json(json!({"error":reason})),
    )
        .into_response()
}
async fn manifest(
    State(deps): State<AppDeps>,
    Path(id): Path<String>,
    request: Request,
) -> Response {
    if let Err(e) = authorize(&deps, request.headers(), &id).await {
        return e.into_response();
    }
    let mut seen = HashSet::new();
    let mut revision = None;
    for (k, v) in url::form_urlencoded::parse(request.uri().query().unwrap_or_default().as_bytes())
    {
        if !seen.insert(k.to_string()) {
            return failure(&DataError::BadParams);
        }
        match k.as_ref() {
            "revision" => match parse_revision_query(&v) {
                Ok(parsed) => revision = Some(parsed),
                Err(e) => return failure(&e),
            },
            _ => return failure(&DataError::BadParams),
        }
    }
    match deps.data.try_bindings(&id, revision).await {
        Ok(value) => ([(header::CACHE_CONTROL, "no-store")], Json(value)).into_response(),
        Err(e) => failure(&e),
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct QueryBody {
    binding: String,
    operation: String,
    #[serde(default = "empty_params")]
    params: Value,
    /// The viewer's content revision, when it sends one. Kept as a
    /// raw value so a non-integer is `bad_params`, not a parse error
    /// that would hide which field was wrong.
    #[serde(default)]
    revision: Option<Value>,
}

/// The largest revision a shell can name exactly: 2^53 - 1.
const MAX_REVISION: u64 = (1 << 53) - 1;

/// A query-string revision: an integer from 1 to 2^53 - 1.
fn parse_revision_query(raw: &str) -> Result<u64, DataError> {
    if raw.is_empty() || !raw.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(DataError::BadParams);
    }
    raw.parse::<u64>()
        .ok()
        .filter(|revision| (1..=MAX_REVISION).contains(revision))
        .ok_or(DataError::BadParams)
}

/// A JSON body revision: an integer from 1 to 2^53 - 1.
fn body_revision(raw: Option<&Value>) -> Result<Option<u64>, DataError> {
    let Some(raw) = raw else { return Ok(None) };
    raw.as_u64()
        .filter(|revision| (1..=MAX_REVISION).contains(revision))
        .map(Some)
        .ok_or(DataError::BadParams)
}
fn empty_params() -> Value {
    json!({})
}
async fn query(State(deps): State<AppDeps>, Path(id): Path<String>, request: Request) -> Response {
    if let Err(e) = authorize(&deps, request.headers(), &id).await {
        return e.into_response();
    }
    let Ok(body) = axum::body::to_bytes(request.into_body(), 64 * 1024).await else {
        return failure(&DataError::TooLarge);
    };
    let Ok(input) = serde_json::from_slice::<QueryBody>(&body) else {
        return failure(&DataError::BadParams);
    };
    let revision = match body_revision(input.revision.as_ref()) {
        Ok(revision) => revision,
        Err(e) => return failure(&e),
    };
    match deps
        .data
        .query(
            &id,
            &input.binding,
            &input.operation,
            input.params,
            revision,
        )
        .await
    {
        Ok(data) => (
            [(header::CACHE_CONTROL, "no-store")],
            Json(json!({"data":data})),
        )
            .into_response(),
        Err(e) => failure(&e),
    }
}
/// ADR-0017: relays a streaming operation as `{"chunk":…}` lines, then `{"done":true}` or one
/// `{"error":…}` line.
async fn stream(State(deps): State<AppDeps>, Path(id): Path<String>, request: Request) -> Response {
    if let Err(e) = authorize(&deps, request.headers(), &id).await {
        return e.into_response();
    }
    let Ok(body) = axum::body::to_bytes(request.into_body(), 64 * 1024).await else {
        return failure(&DataError::TooLarge);
    };
    let Ok(input) = serde_json::from_slice::<QueryBody>(&body) else {
        return failure(&DataError::BadParams);
    };
    let revision = match body_revision(input.revision.as_ref()) {
        Ok(revision) => revision,
        Err(e) => return failure(&e),
    };
    let receiver = match deps
        .data
        .query_stream(
            &id,
            &input.binding,
            &input.operation,
            input.params,
            revision,
        )
        .await
    {
        Ok(receiver) => receiver,
        Err(e) => return failure(&e),
    };
    let lines = futures_util::stream::unfold(Some(receiver), |state| async move {
        let mut receiver = state?;
        let (line, next) = match receiver.recv().await {
            Some(Ok(value)) => (json!({"chunk":value}), Some(receiver)),
            Some(Err(reason)) => {
                let reason = reason.stream_reason();
                (json!({"error":reason}), None)
            }
            None => (json!({"done":true}), None),
        };
        let mut bytes = serde_json::to_vec(&line).unwrap_or_default();
        bytes.push(b'\n');
        Some((Ok::<_, Infallible>(axum::body::Bytes::from(bytes)), next))
    });
    (
        [
            (header::CONTENT_TYPE, "application/x-ndjson; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
            (header::HeaderName::from_static("x-accel-buffering"), "no"),
        ],
        axum::body::Body::from_stream(lines),
    )
        .into_response()
}
fn parse_cursor(raw: &str) -> Result<BTreeMap<String, String>, DataError> {
    if raw.len() > 8192 {
        return Err(DataError::BadParams);
    }
    let bytes = URL_SAFE_NO_PAD
        .decode(raw)
        .map_err(|_| DataError::BadParams)?;
    let cursor: BTreeMap<String, String> =
        serde_json::from_slice(&bytes).map_err(|_| DataError::BadParams)?;
    if cursor.len() > 16
        || cursor.iter().any(|(k, v)| {
            k.len() > 129
                || k.chars().any(char::is_control)
                || v.len() > 128
                || v.chars().any(char::is_control)
        })
    {
        return Err(DataError::BadParams);
    }
    Ok(cursor)
}
/// Capacity rejection as a single `data:status` event on a 200 stream.
/// EventSource cannot read a failed response's body, so a non-200 here
/// would look like a network drop and hide the reason. The `retry` field
/// still tells shells loaded before the shell took over retrying to try
/// again after 30 seconds on their own.
fn capacity_rejection_response() -> Response {
    status_rejection_response("capacity_exceeded", Some(Duration::from_secs(30)))
}

/// A single `data:status` event on a 200 stream, for rejections
/// EventSource cannot otherwise see. The capacity rejection carries
/// a `retry` hint; the stale one must not, since reloading is the
/// only way back.
fn status_rejection_response(reason: &'static str, retry: Option<Duration>) -> Response {
    let mut event = Event::default();
    if let Some(retry) = retry {
        event = event.retry(retry);
    }
    let event = event.event("data:status");
    let event = event
        .json_data(json!({"state": "unavailable", "reason": reason}))
        .expect("status event JSON");
    (
        [
            (header::CACHE_CONTROL, "no-store"),
            (header::HeaderName::from_static("x-accel-buffering"), "no"),
        ],
        Sse::new(futures_util::stream::once(std::future::ready(Ok::<
            _,
            Infallible,
        >(
            event
        )))),
    )
        .into_response()
}

async fn events(State(deps): State<AppDeps>, Path(id): Path<String>, request: Request) -> Response {
    // Admission identity comes only from authorization: the artifact's
    // current owner organization and the verified viewer's email.
    let (artifact, viewer) = match authorize(&deps, request.headers(), &id).await {
        Ok(pair) => pair,
        Err(e) => return e.into_response(),
    };
    let mut subscriptions = None;
    let mut raw_cursor = None;
    let mut revision = None;
    let mut seen = HashSet::new();
    for (k, v) in url::form_urlencoded::parse(request.uri().query().unwrap_or_default().as_bytes())
    {
        if !seen.insert(k.to_string()) {
            return failure(&DataError::BadParams);
        }
        match k.as_ref() {
            "subscriptions" => subscriptions = Some(v.to_string()),
            "cursor" => raw_cursor = Some(v.to_string()),
            "revision" => match parse_revision_query(&v) {
                Ok(parsed) => revision = Some(parsed),
                Err(e) => return failure(&e),
            },
            _ => return failure(&DataError::BadParams),
        }
    }
    let Some(raw) = subscriptions else {
        return failure(&DataError::BadParams);
    };
    let Ok(topics) = serde_json::from_str::<Vec<RequestedSubscription>>(&raw) else {
        return failure(&DataError::BadParams);
    };
    let raw_cursor = request
        .headers()
        .get("last-event-id")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned)
        .or(raw_cursor);
    let mut cursor = match raw_cursor {
        Some(c) if !c.is_empty() => match parse_cursor(&c) {
            Ok(c) => c,
            Err(e) => return failure(&e),
        },
        _ => BTreeMap::new(),
    };
    let selected: HashSet<String> = topics
        .iter()
        .map(|t| format!("{}:{}", t.binding, t.subscription))
        .collect();
    cursor.retain(|k, _| selected.contains(k));
    let admission = StreamAdmission::new(
        artifact.meta().org.to_string(),
        viewer.email.map(|email| email.to_string()),
    );
    let stream = match deps
        .data
        .stream(&id, topics, cursor.clone(), admission, revision)
        .await
    {
        Ok(s) => s,
        Err(DataError::CapacityExceeded) => return capacity_rejection_response(),
        Err(DataError::StaleRevision) => {
            return status_rejection_response("stale_revision", None);
        }
        Err(e) => return failure(&e),
    };
    let events =
        futures_util::stream::unfold((stream, cursor), |(mut stream, mut cursor)| async move {
            let queued = stream.receiver.recv().await?;
            let crate::data::QueuedEnvelope {
                envelope,
                json,
                permits,
            } = queued;
            let key = format!("{}:{}", envelope.binding, envelope.subscription);
            if envelope.event == "data:resync" {
                cursor.remove(&key);
            } else if !envelope.id.is_empty() {
                cursor.insert(key, envelope.id.clone());
            }
            let encoded = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&cursor).unwrap_or_default());
            let event = Event::default()
                .event("artifact-data")
                .id(encoded)
                .data(json);
            // The event is built from the envelope's JSON, so its
            // bytes are free again here, before the next envelope
            // is taken from the queue.
            drop(permits);
            Some((Ok::<_, Infallible>(event), (stream, cursor)))
        });
    (
        [
            (header::CACHE_CONTROL, "no-store"),
            (header::HeaderName::from_static("x-accel-buffering"), "no"),
        ],
        Sse::new(events).keep_alive(KeepAlive::new().interval(Duration::from_secs(15))),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn typed_errors_preserve_status_and_body() {
        let statuses = [
            404, 502, 502, 502, 502, 502, 502, 502, 502, 400, 413, 502, 502, 502, 502, 502, 502,
            502, 502, 409,
        ];
        for ((error, token), status) in crate::data::error_cases().into_iter().zip(statuses) {
            let response = failure(&error);
            assert_eq!(response.status().as_u16(), status, "{token}");
            assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
            let bytes = axum::body::to_bytes(response.into_body(), 4096)
                .await
                .unwrap();
            let value: Value = serde_json::from_slice(&bytes).unwrap();
            let expected_reason = if matches!(
                token,
                "bad_params" | "not_found" | "too_large" | "stale_revision"
            ) {
                token
            } else {
                "data_unavailable"
            };
            assert_eq!(value, json!({"error":expected_reason}));
        }
    }

    #[tokio::test]
    async fn capacity_rejection_is_a_single_status_event_with_thirty_second_retry() {
        let response = capacity_rejection_response();
        assert_eq!(response.status(), StatusCode::OK);
        assert!(
            response
                .headers()
                .get(header::CONTENT_TYPE)
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("text/event-stream"),
            "EventSource cannot read a failed response body"
        );
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(
            response.headers()["x-accel-buffering"],
            "no",
            "same buffering headers as the normal stream"
        );
        let bytes = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        let body = String::from_utf8(bytes.to_vec()).unwrap();
        assert_eq!(
            body,
            "retry: 30000\nevent: data:status\ndata: {\"reason\":\"capacity_exceeded\",\"state\":\"unavailable\"}\n\n",
            "exactly one event, no counts and no organization or viewer names"
        );
        assert_eq!(
            body.lines()
                .filter(|line| line.starts_with("data: "))
                .count(),
            1,
            "exactly one payload line"
        );
    }
}
