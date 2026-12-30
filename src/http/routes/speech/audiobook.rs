//! Authenticated delivery for operator-prepared audiobook files.

use axum::{
    body::Body,
    extract::{Path, Request, State},
    http::{HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use futures_util::stream;
use std::{io::SeekFrom, path::PathBuf};
use tokio::io::{AsyncReadExt, AsyncSeekExt};

use crate::{AppDeps, error::AppError, http::routes::artifact::authorize, model::ArtifactMeta};

const AUDIOBOOK_MANIFEST_MAX_BYTES: u64 = 16 * 1024 * 1024;
const AUDIOBOOK_CHUNK_BYTES: usize = 64 * 1024;

pub(super) async fn audiobook_revision(meta: &ArtifactMeta) -> Option<u64> {
    if meta.revision == 0 || std::env::var_os("AUDIOBOOK_DIR").is_none() {
        return None;
    }
    let meta = meta.clone();
    tokio::task::spawn_blocking(move || {
        resolve_audiobook_file(&meta, meta.revision, "manifest.json")
            .is_some_and(|(_, size)| size <= AUDIOBOOK_MANIFEST_MAX_BYTES)
            .then_some(meta.revision)
    })
    .await
    .ok()
    .flatten()
}

pub(super) async fn audiobook_file(
    State(deps): State<AppDeps>,
    Path((id, revision, file)): Path<(String, String, String)>,
    request: Request,
) -> Response {
    let (artifact, _) = match authorize(&deps, request.headers(), &id).await {
        Ok(value) => value,
        Err(error) => return error.into_response(),
    };
    let Ok(revision) = revision.parse::<u64>() else {
        return AppError::ConcealedNotFound.into_response();
    };
    if revision == 0 || artifact.meta().revision != revision {
        return AppError::ConcealedNotFound.into_response();
    }
    let is_manifest = file == "manifest.json";
    if !is_manifest && !is_audio_filename(&file) {
        return AppError::ConcealedNotFound.into_response();
    }
    let meta = artifact.meta().clone();
    let resolved =
        tokio::task::spawn_blocking(move || resolve_audiobook_file(&meta, revision, &file)).await;
    let resolved = resolved.ok().flatten();
    let Some((path, size)) = resolved else {
        return AppError::ConcealedNotFound.into_response();
    };
    if is_manifest && size > AUDIOBOOK_MANIFEST_MAX_BYTES {
        return AppError::ConcealedNotFound.into_response();
    }

    let requested_range = match request.headers().get(header::RANGE) {
        None => None,
        Some(value) => match value
            .to_str()
            .ok()
            .and_then(|value| parse_byte_range(value, size).ok())
        {
            Some(range) => Some(range),
            None => return range_not_satisfiable(size),
        },
    };
    let (start, length, partial) = match requested_range {
        Some((start, end)) => (start, end - start + 1, true),
        None => (0, size, false),
    };
    let method = request.method().clone();
    let mut response = Response::new(Body::empty());
    *response.status_mut() = if partial {
        StatusCode::PARTIAL_CONTENT
    } else {
        StatusCode::OK
    };
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(if is_manifest {
            "application/json"
        } else {
            "audio/mpeg"
        }),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    let Ok(content_length) = HeaderValue::from_str(&length.to_string()) else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    headers.insert(header::CONTENT_LENGTH, content_length);
    if partial {
        let content_range = format!("bytes {start}-{}/{size}", start + length - 1);
        let Ok(content_range) = HeaderValue::from_str(&content_range) else {
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        };
        headers.insert(header::CONTENT_RANGE, content_range);
    }
    if method != Method::HEAD && length > 0 {
        let file = match tokio::fs::File::open(path).await {
            Ok(file) => file,
            Err(_) => return AppError::ConcealedNotFound.into_response(),
        };
        let mut file = file;
        if file.seek(SeekFrom::Start(start)).await.is_err() {
            return AppError::ConcealedNotFound.into_response();
        }
        let body = stream::try_unfold((file, length), |(mut file, remaining)| async move {
            if remaining == 0 {
                return Ok(None);
            }
            let mut buffer = vec![0; remaining.min(AUDIOBOOK_CHUNK_BYTES as u64) as usize];
            let read = file.read(&mut buffer).await?;
            if read == 0 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    "audiobook file ended before its declared length",
                ));
            }
            buffer.truncate(read);
            Ok(Some((
                axum::body::Bytes::from(buffer),
                (file, remaining - read as u64),
            )))
        });
        *response.body_mut() = Body::from_stream(body);
    }
    response
}

fn is_audio_filename(file: &str) -> bool {
    let Some(index) = file.strip_suffix(".mp3") else {
        return false;
    };
    index
        .parse::<u16>()
        .is_ok_and(|number| number < 500 && index == number.to_string())
}

fn parse_byte_range(value: &str, size: u64) -> Result<(u64, u64), ()> {
    let value = value.strip_prefix("bytes=").ok_or(())?;
    if value.contains(',') || size == 0 {
        return Err(());
    }
    let (start, end) = value.split_once('-').ok_or(())?;
    if start.is_empty() {
        let suffix = end.parse::<u64>().map_err(|_| ())?;
        if suffix == 0 {
            return Err(());
        }
        let count = suffix.min(size);
        return Ok((size - count, size - 1));
    }
    let start = start.parse::<u64>().map_err(|_| ())?;
    let end = if end.is_empty() {
        size - 1
    } else {
        end.parse::<u64>().map_err(|_| ())?.min(size - 1)
    };
    (start < size && start <= end)
        .then_some((start, end))
        .ok_or(())
}

fn range_not_satisfiable(size: u64) -> Response {
    let mut response = StatusCode::RANGE_NOT_SATISFIABLE.into_response();
    if let Ok(value) = HeaderValue::from_str(&format!("bytes */{size}")) {
        response.headers_mut().insert(header::CONTENT_RANGE, value);
    }
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    response
}

fn resolve_audiobook_file(
    meta: &crate::model::ArtifactMeta,
    revision: u64,
    file: &str,
) -> Option<(PathBuf, u64)> {
    let root = std::env::var_os("AUDIOBOOK_DIR")?;
    let root = std::fs::canonicalize(root).ok()?;
    if !root.is_dir() {
        return None;
    }
    let org = meta.org.to_string();
    let artifact_id = meta.id.to_string();
    if !safe_path_component(&org) || !safe_path_component(&artifact_id) {
        return None;
    }
    let mut directory = root.clone();
    let revision = revision.to_string();
    for component in [org.as_str(), artifact_id.as_str(), revision.as_str()] {
        directory.push(component);
        let entry = std::fs::symlink_metadata(&directory).ok()?;
        if entry.file_type().is_symlink() || !entry.is_dir() {
            return None;
        }
    }
    let target = directory.join(file);
    let entry = std::fs::symlink_metadata(&target).ok()?;
    if entry.file_type().is_symlink() || !entry.is_file() {
        return None;
    }
    let canonical_target = std::fs::canonicalize(&target).ok()?;
    if !canonical_target.starts_with(&root) {
        return None;
    }
    Some((canonical_target, entry.len()))
}

fn safe_path_component(value: &str) -> bool {
    !value.is_empty()
        && value != "."
        && value != ".."
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
}
