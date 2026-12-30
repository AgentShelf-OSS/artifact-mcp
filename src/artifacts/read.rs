//! Authorization-gated body reads.
//!
//! Staging, swapping, trash, history pruning, and reconciliation belong to the lifecycle module.
//!
//! Read operations:
//!
//! - MIME lookup
//! - single-file body reads
//! - bundle file reads
//! - retained single-file revision reads
//! - retained bundle file reads
//! - bundle snapshot reads
//!
//! Authorization is *not* performed here. The frozen ports take an `AuthorizedArtifact` (contract §"Frozen domain and access types"), so the caller has already proven access; these functions receive only the validated id and the metadata fields the read depends on.

use std::collections::BTreeMap;
use std::{
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    path::Path,
};

use crate::error::AppError;
use crate::model::{ArtifactFile, ArtifactFilePage};

use super::paths::{self, SafeArtifactId};
use super::validation::{contained_path, sanitize_relative_path};

/// `MIME`. Frozen: this exact table is what raw delivery emits.
pub const MIME_TABLE: [(&str, &str); 19] = [
    ("html", "text/html; charset=utf-8"),
    ("htm", "text/html; charset=utf-8"),
    ("css", "text/css; charset=utf-8"),
    ("js", "text/javascript; charset=utf-8"),
    ("mjs", "text/javascript; charset=utf-8"),
    ("json", "application/json"),
    ("svg", "image/svg+xml"),
    ("png", "image/png"),
    ("jpg", "image/jpeg"),
    ("jpeg", "image/jpeg"),
    ("gif", "image/gif"),
    ("webp", "image/webp"),
    ("ico", "image/x-icon"),
    ("woff2", "font/woff2"),
    ("woff", "font/woff"),
    ("ttf", "font/ttf"),
    ("txt", "text/plain; charset=utf-8"),
    ("map", "application/json"),
    ("xml", "application/xml"),
];

/// `|| "application/octet-stream"`
pub const DEFAULT_CONTENT_TYPE: &str = "application/octet-stream";

/// The content type every single-file body is served with. A single-file artifact is always
/// HTML by construction (`<id>.html`), and the routes hard-code this string rather than
/// deriving it.
pub const SINGLE_BODY_CONTENT_TYPE: &str = "text/html; charset=utf-8";

/// ``mimeFor(filePath) = MIME[filePath.split(".").pop().toLowerCase()] || "application/octet-stream"``
///
/// `split(".").pop()` is not "the file extension": a name with no dot yields the whole name,
/// `"a.tar.gz"` yields `gz`, and `"file."` yields the empty string. All three fall through to
/// the default. Reproduced exactly.
///
/// Names such as `x.constructor` and `x.toString` have no MIME table entry and return
/// [`DEFAULT_CONTENT_TYPE`]. Only explicit table entries can become response headers.
#[must_use]
pub fn mime_for(rel: &str) -> &'static str {
    let extension = rel.rsplit('.').next().unwrap_or("").to_lowercase();
    MIME_TABLE
        .iter()
        .find(|(candidate, _)| *candidate == extension)
        .map_or(DEFAULT_CONTENT_TYPE, |(_, mime)| *mime)
}

// ---------------------------------------------------------------------------
// Single-file bodies
// ---------------------------------------------------------------------------

/// The body half of `readArtifact(id)`
///
/// The reserved-id gate is already enforced by [`SafeArtifactId::addressable`], and the
/// metadata lookup belongs to the persistence layer, so what remains is: read the file, or
/// report a missing body.
///
/// The body is returned as stored bytes, without replacing invalid UTF-8 sequences.
/// Publishing writes UTF-8, so bodies produced by this service need no conversion.
#[must_use]
pub fn read_body(artifact_dir: &Path, id: &SafeArtifactId) -> Option<ArtifactFile> {
    read_file_at(
        &paths::single_body_path(artifact_dir, id),
        SINGLE_BODY_CONTENT_TYPE,
    )
}

/// The body half of `readHistoryArtifact(id, revision)`
///
/// The caller supplies the revision row's `is_bundle`; bundle revisions return `None`
/// through the `is_bundle` guard at the call site.
#[must_use]
pub fn read_revision_body(
    artifact_dir: &Path,
    id: &SafeArtifactId,
    revision: u64,
) -> Option<ArtifactFile> {
    read_file_at(
        &paths::history_body_path(artifact_dir, id, revision, false),
        SINGLE_BODY_CONTENT_TYPE,
    )
}

// ---------------------------------------------------------------------------
// Bundle bodies
// ---------------------------------------------------------------------------

/// The body half of `readBundleFile(id, relPath)`
#[must_use]
pub fn read_bundle_file(
    artifact_dir: &Path,
    id: &SafeArtifactId,
    entry: &str,
    requested: Option<&str>,
) -> Option<ArtifactFile> {
    read_bundle_file_at(&paths::bundle_dir(artifact_dir, id), entry, requested)
}

/// The body half of `readHistoryBundleFile(id, revision, relPath)`
///
/// `entry` is the *revision row's* entry, not the current metadata's.
#[must_use]
pub fn read_revision_bundle_file(
    artifact_dir: &Path,
    id: &SafeArtifactId,
    revision: u64,
    entry: &str,
    requested: Option<&str>,
) -> Option<ArtifactFile> {
    read_bundle_file_at(
        &paths::history_body_path(artifact_dir, id, revision, true),
        entry,
        requested,
    )
}

/// List every regular file beneath a bundle root in JavaScript's default string-sort order.
/// Sizes are filesystem byte lengths, as required by the frozen listing format.
pub fn list_bundle_files(root: &Path) -> Result<Option<Vec<(String, u64)>>, AppError> {
    if !root.is_dir() {
        return Ok(None);
    }
    let mut listed = Vec::new();
    collect_bundle_files(root, root, &mut listed)
        .map_err(|error| crate::error::internal("list bundle files", error))?;
    listed.sort_by(|left, right| left.0.encode_utf16().cmp(right.0.encode_utf16()));
    Ok(Some(listed))
}

fn collect_bundle_files(
    root: &Path,
    dir: &Path,
    listed: &mut Vec<(String, u64)>,
) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let full = entry.path();
        let metadata = std::fs::metadata(&full)?;
        if metadata.is_dir() {
            collect_bundle_files(root, &full, listed)?;
        } else if metadata.is_file() {
            let relative = full
                .strip_prefix(root)
                .unwrap_or(&full)
                .to_string_lossy()
                .replace(std::path::MAIN_SEPARATOR, "/");
            listed.push((relative, metadata.len()));
        }
    }
    Ok(())
}

/// Shared body of both bundle readers; `base` is the bundle directory (live or history).
///
/// ```text
/// const rel = relPath ? sanitizeRel(relPath) : meta.entry;
/// if (!rel) return null;
/// const base = path.resolve(bundleDir(id));
/// const full = path.resolve(path.join(base, rel));
/// if (full !== base && !full.startsWith(base + path.sep)) return null;
/// if (!files.existsSync(full) || !files.statSync(full).isFile()) return null;
/// return { content: files.readFileSync(full), contentType: mimeFor(rel) };
/// ```
///
/// Note that the stored `entry` is used *unsanitized* when no path is requested: it was
/// sanitized when the bundle was written, and re-sanitizing would not change it.
#[must_use]
pub fn read_bundle_file_at(
    base: &Path,
    entry: &str,
    requested: Option<&str>,
) -> Option<ArtifactFile> {
    let (full, content_type) = bundle_file_path_at(base, entry, requested)?;
    read_file_at(&full, content_type)
}

/// Resolve and validate a current or historical bundle member for both full and paged reads.
fn bundle_file_path_at(
    base: &Path,
    entry: &str,
    requested: Option<&str>,
) -> Option<(std::path::PathBuf, &'static str)> {
    let rel = match requested.filter(|value| !value.is_empty()) {
        Some(value) => sanitize_relative_path(value)?,
        None => entry.to_owned(),
    };
    if rel.is_empty() {
        return None;
    }
    let full = contained_path(base, &rel)?;
    Some((full, mime_for(&rel)))
}

pub(crate) fn read_bundle_page_at(
    base: &Path,
    entry: &str,
    requested: Option<&str>,
    offset: u64,
    limit: u64,
) -> Option<ArtifactFilePage> {
    let (full, content_type) = bundle_file_path_at(base, entry, requested)?;
    read_file_page_at(&full, content_type, offset, limit)
}

/// `readTree(dir)`
///
/// Reads a bundle snapshot back into `{ 'rel/path': content }`. Decode as UTF-8 with
/// `from_utf8_lossy`, replacing invalid sequences with U+FFFD as the frozen contract requires.
///
/// The returned map is ordered lexicographically rather than by directory enumeration. The
/// restore caller passes an explicit `entry` alongside it,
/// so entry auto-selection never observes the difference.
///
/// # Errors
/// [`AppError::Internal`] if the snapshot cannot be walked.
pub fn read_tree(root: &Path) -> Result<BTreeMap<String, String>, AppError> {
    let mut out = BTreeMap::new();
    collect_tree(root, root, &mut out)
        .map_err(|error| crate::error::internal("read artifact tree", error))?;
    Ok(out)
}

fn collect_tree(
    root: &Path,
    dir: &Path,
    out: &mut BTreeMap<String, String>,
) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let full = entry.path();
        if std::fs::metadata(&full)?.is_dir() {
            collect_tree(root, &full, out)?;
        } else {
            let rel = full
                .strip_prefix(root)
                .map_err(|_| std::io::Error::other("tree entry escaped its root"))?;
            let key = rel
                .components()
                .map(|component| component.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            let bytes = std::fs::read(&full)?;
            out.insert(key, String::from_utf8_lossy(&bytes).into_owned());
        }
    }
    Ok(())
}

/// `if (!files.existsSync(full) || !files.statSync(full).isFile()) return null;`
///
/// A directory, a broken symlink, or an unreadable file all become `None`, preserving
/// the frozen missing-body behavior.
fn read_file_at(path: &Path, content_type: &str) -> Option<ArtifactFile> {
    if !std::fs::metadata(path).is_ok_and(|metadata| metadata.is_file()) {
        return None;
    }
    std::fs::read(path).ok().map(|content| ArtifactFile {
        content,
        content_type: content_type.to_owned(),
    })
}

/// Read a bounded file range while retaining `page_utf8`'s boundary behavior. A buffered scan
/// skips any leading continuation run, then reads the requested bytes plus one byte of lookahead.
pub(crate) fn read_file_page_at(
    path: &Path,
    content_type: &str,
    requested_offset: u64,
    limit: u64,
) -> Option<ArtifactFilePage> {
    let file = std::fs::File::open(path).ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() {
        return None;
    }
    let total = metadata.len();
    let requested_start = requested_offset.min(total);
    let mut reader = BufReader::new(file);
    reader.seek(SeekFrom::Start(requested_start)).ok()?;

    // Match page_utf8's leading continuation-byte scan. Valid UTF-8 limits this to three
    // bytes, but bundle files may contain arbitrary data, so continue in bounded buffer-sized
    // reads until the next non-continuation byte or EOF.
    let mut skipped = 0_u64;
    while requested_start + skipped < total {
        let buffer = reader.fill_buf().ok()?;
        if buffer.is_empty() {
            break;
        }
        let leading = buffer
            .iter()
            .take_while(|byte| **byte & 0xc0 == 0x80)
            .count();
        skipped += u64::try_from(leading).ok()?;
        let exhausted_buffer = leading == buffer.len();
        reader.consume(leading);
        if !exhausted_buffer {
            break;
        }
    }

    let effective_offset = requested_start + skipped;
    let read_len = usize::try_from(limit.saturating_add(1).min(total - effective_offset)).ok()?;
    let mut bytes = vec![0; read_len];
    reader.read_exact(&mut bytes).ok()?;
    let page = ArtifactFilePage::from_file(
        ArtifactFile {
            content: bytes,
            content_type: content_type.to_owned(),
        },
        0,
        limit,
    );
    Some(ArtifactFilePage {
        content: page.content,
        content_type: page.content_type,
        bytes_total: total,
        offset: effective_offset + page.offset,
        bytes_returned: page.bytes_returned,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_every_frozen_extension() {
        for (extension, mime) in MIME_TABLE {
            assert_eq!(mime_for(&format!("file.{extension}")), mime);
            assert_eq!(
                mime_for(&format!("dir/FILE.{}", extension.to_uppercase())),
                mime
            );
        }
    }

    #[test]
    fn falls_back_for_everything_else() {
        for rel in ["noextension", "archive.tar.gz", "trailing.", "", ".hidden"] {
            assert_eq!(mime_for(rel), DEFAULT_CONTENT_TYPE, "{rel}");
        }
        assert_eq!(mime_for("x.constructor"), DEFAULT_CONTENT_TYPE);
        assert_eq!(mime_for("x.toString"), DEFAULT_CONTENT_TYPE);
    }

    #[test]
    fn bounded_pages_match_in_memory_utf8_paging() {
        let path = std::env::temp_dir().join(format!(
            "artifact-mcp-page-test-{}-{}",
            std::process::id(),
            std::thread::current().name().unwrap_or("test")
        ));
        let contents = [
            "A🎉B💡C".as_bytes().to_vec(),
            vec![0x80, 0x81, b'A', 0x82, 0x83, 0x84, b'B', 0x80],
        ];
        for content in contents {
            std::fs::write(&path, &content).expect("write paging fixture");
            let expected_file = ArtifactFile {
                content: content.clone(),
                content_type: "text/plain".to_owned(),
            };

            for offset in 0..=content.len() as u64 + 2 {
                for limit in 1..=6 {
                    let expected =
                        ArtifactFilePage::from_file(expected_file.clone(), offset, limit);
                    let actual = read_file_page_at(&path, "text/plain", offset, limit)
                        .expect("read bounded page");
                    assert_eq!(actual, expected, "offset={offset}, limit={limit}");
                }
            }
        }
        std::fs::remove_file(path).expect("remove paging fixture");
    }
}
