//! Artifact read, list, delete, visibility, revision, stats, and restore tools.

use serde_json::{Value, json};

use crate::{
    AppDeps,
    error::{AppError, JsonRpcError, McpError},
    mcp::{
        args::{
            nonempty_protocol_string, positive_integer, publisher_delete, publisher_read,
            publisher_write, required_string, safe_positive_integer,
        },
        collections::array_ids,
        protocol::OrderedJson,
        shape::{
            artifact_url, object, optional_timestamp, revision_json, tool_result, viewer_json,
            with_artifact_key,
        },
    },
    model::{ArchiveAction, ArtifactMeta, ArtifactPublicView, PublisherIdentity},
    ports::{ArtifactListScope, ArtifactPageCursor},
    security::{
        access::{AccessPolicy, ListScope},
        audit::MutationAudit,
    },
};

use super::read_page::ReadPage;

struct ReadArtifactInput<'a> {
    id: &'a str,
    requested_revision: Option<u64>,
    page: ReadPage,
}

struct ReadSingleArtifactInput<'a> {
    arguments: &'a OrderedJson,
    id: &'a str,
    org: &'a str,
    artifact: &'a crate::security::access::AuthorizedArtifact,
    artifact_key: Option<&'a str>,
    historical: Option<u64>,
    revision: u64,
    page: ReadPage,
}

struct ReadBundleArtifactInput<'a> {
    arguments: &'a OrderedJson,
    id: &'a str,
    org: &'a str,
    artifact: &'a crate::security::access::AuthorizedArtifact,
    artifact_key: Option<&'a str>,
    historical: Option<u64>,
    revision: u64,
    entry: String,
    aggregate_bytes: u64,
    page: ReadPage,
}

fn parse_read_artifact_input(arguments: &OrderedJson) -> Result<ReadArtifactInput<'_>, McpError> {
    Ok(ReadArtifactInput {
        id: nonempty_protocol_string(arguments, "id")?,
        requested_revision: arguments
            .get("revision")
            .map(|value| safe_positive_integer(value, "revision"))
            .transpose()?,
        page: ReadPage::parse(arguments)?,
    })
}

const PAGING_DEFAULT_LIMIT: usize = 25;
const PAGING_MAX_LIMIT: usize = 100;
const PAGING_MAX_CURSOR_LEN: usize = 1024;

/// The single place that decides which rows a caller may see. Paged answers
/// re-derive the scope from the credentials on every page; a cursor never
/// carries it.
fn resolve_list_scope(auth: &PublisherIdentity, deps: &AppDeps) -> ArtifactListScope {
    match AccessPolicy::publisher_list_scope(auth) {
        ListScope::Org => ArtifactListScope::Org(auth.org.clone()),
        // ADR-0027: an OAuth token for the `admin` organization acts for an administrator, who
        // sees every organization in the gallery. Admin API keys keep listing their own rows.
        // External-issuer admin tokens keep the API-key behaviour; only a built-in
        // all-organizations grant, re-checked on every request, lists every organization.
        ListScope::All if auth.is_oauth() && deps.config.oauth.built_in_admin_grants => {
            ArtifactListScope::All
        }
        ListScope::All | ListScope::Own => ArtifactListScope::Publisher {
            client_id: auth.client_id.clone(),
            org: (!auth.is_admin()).then(|| auth.org.clone()),
        },
    }
}

struct ListArtifactsPaging {
    page_size: usize,
    after: Option<ArtifactPageCursor>,
}

fn parse_list_artifacts_paging(
    arguments: &OrderedJson,
    include_archived: bool,
) -> Result<Option<ListArtifactsPaging>, McpError> {
    let limit = match arguments.get("limit") {
        None => None,
        Some(value) => {
            let limit = safe_positive_integer(value, "limit")?;
            if limit > PAGING_MAX_LIMIT as u64 {
                return Err(JsonRpcError::InvalidParams(
                    "limit must be an integer between 1 and 100".to_owned(),
                )
                .into());
            }
            Some(limit as usize)
        }
    };
    let after = match arguments.get("cursor") {
        None => None,
        Some(value) => parse_list_artifacts_cursor(value, include_archived)?,
    };
    Ok(match (limit, after) {
        (None, None) => None,
        (limit, after) => Some(ListArtifactsPaging {
            page_size: limit.unwrap_or(PAGING_DEFAULT_LIMIT),
            after,
        }),
    })
}

fn parse_list_artifacts_cursor(
    value: &OrderedJson,
    include_archived: bool,
) -> Result<Option<ArtifactPageCursor>, McpError> {
    let Some(text) = value.as_str() else {
        return Err(JsonRpcError::InvalidParams("cursor must be a string".to_owned()).into());
    };
    if text.is_empty() {
        return Ok(None);
    }
    if text.len() > PAGING_MAX_CURSOR_LEN {
        return Err(JsonRpcError::InvalidParams("Invalid cursor".to_owned()).into());
    }
    let invalid = || JsonRpcError::InvalidParams("Invalid cursor".to_owned());
    use base64::Engine;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(text)
        .map_err(|_| invalid())?;
    let parsed: Value = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
    let Some(fields) = parsed.as_object() else {
        return Err(invalid().into());
    };
    if fields.len() != 6
        || fields.get("v") != Some(&json!(1))
        || fields.get("tool") != Some(&json!("list_artifacts"))
    {
        return Err(invalid().into());
    }
    let Some(archived) = fields.get("archived").and_then(Value::as_bool) else {
        return Err(invalid().into());
    };
    let Some(created_at) = fields.get("ts").and_then(Value::as_str) else {
        return Err(invalid().into());
    };
    if created_at.is_empty() {
        return Err(invalid().into());
    }
    let Some(id) = fields.get("id").and_then(Value::as_str) else {
        return Err(invalid().into());
    };
    if id.is_empty() {
        return Err(invalid().into());
    }
    let Some(cursor_include_archived) = fields.get("include_archived").and_then(Value::as_bool)
    else {
        return Err(invalid().into());
    };
    if cursor_include_archived != include_archived {
        return Err(JsonRpcError::InvalidParams(
            "cursor was created with a different include_archived value".to_owned(),
        )
        .into());
    }
    Ok(Some(ArtifactPageCursor {
        archived,
        created_at: crate::model::Timestamp(created_at.to_owned()),
        id: id.to_owned(),
    }))
}

fn encode_list_artifacts_cursor(row: &ArtifactMeta, include_archived: bool) -> String {
    let payload = json!({
        "v": 1,
        "tool": "list_artifacts",
        "archived": row.archived_at.is_some(),
        "ts": row.created_at.0,
        "id": row.id.0,
        "include_archived": include_archived,
    });
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(payload.to_string())
}

pub(crate) async fn list_artifacts(
    arguments: &OrderedJson,
    auth: &PublisherIdentity,
    deps: &AppDeps,
) -> Result<Value, McpError> {
    let include_archived = arguments
        .get("include_archived")
        .and_then(OrderedJson::as_bool)
        .unwrap_or(false);
    if let Some(paging) = parse_list_artifacts_paging(arguments, include_archived)? {
        return list_artifacts_paged(auth, deps, include_archived, paging).await;
    }
    let rows = match resolve_list_scope(auth, deps) {
        ArtifactListScope::Org(org) => deps.artifacts.list_org_artifacts(&org, true).await?,
        ArtifactListScope::All => deps
            .artifacts
            .list_all_grouped_by_org(true)
            .await?
            .into_iter()
            .flat_map(|group| group.items)
            .collect(),
        ArtifactListScope::Publisher { client_id, org } => {
            let mut identity = auth.clone();
            identity.client_id = client_id;
            identity.org = org.unwrap_or_else(|| auth.org.clone());
            deps.artifacts.list_for_publisher(&identity).await?
        }
    };
    let (archived, mut rows): (Vec<_>, Vec<_>) =
        rows.into_iter().partition(|row| row.archived_at.is_some());
    let archived_count = u64::try_from(archived.len()).unwrap_or(u64::MAX);
    if include_archived {
        rows.extend(archived);
    }
    let count = u64::try_from(rows.len()).unwrap_or(u64::MAX);
    let mut result = object! {
        "count" => OrderedJson::number_u64(count),
        "artifacts" => OrderedJson::Array(artifact_entries(rows, deps)),
    };
    if archived_count > 0
        && let OrderedJson::Object(fields) = &mut result
    {
        // An agent that looks for its earlier work can see that this list leaves some out.
        fields.push((
            "archived_count".to_owned(),
            OrderedJson::number_u64(archived_count),
        ));
    }
    tool_result(result)
}

async fn list_artifacts_paged(
    auth: &PublisherIdentity,
    deps: &AppDeps,
    include_archived: bool,
    paging: ListArtifactsPaging,
) -> Result<Value, McpError> {
    let scope = resolve_list_scope(auth, deps);
    let mut rows = deps
        .artifacts
        .list_artifacts_page(
            &scope,
            include_archived,
            paging.after.as_ref(),
            paging.page_size + 1,
        )
        .await?;
    let has_more = rows.len() > paging.page_size;
    let next_cursor = if has_more {
        rows.truncate(paging.page_size);
        let last = rows.last().expect("a page with more rows is non-empty");
        encode_list_artifacts_cursor(last, include_archived)
    } else {
        String::new()
    };
    let archived_count = deps.artifacts.count_archived_artifacts(&scope).await?;
    let count = u64::try_from(rows.len()).unwrap_or(u64::MAX);
    let mut result = object! {
        "count" => OrderedJson::number_u64(count),
        "artifacts" => OrderedJson::Array(artifact_entries(rows, deps)),
        "next_cursor" => OrderedJson::string(next_cursor),
    };
    if archived_count > 0
        && let OrderedJson::Object(fields) = &mut result
    {
        fields.push((
            "archived_count".to_owned(),
            OrderedJson::number_u64(archived_count),
        ));
    }
    tool_result(result)
}

fn artifact_entries(rows: Vec<ArtifactMeta>, deps: &AppDeps) -> Vec<OrderedJson> {
    rows.into_iter()
        .map(|row| {
            let row = ArtifactPublicView::from(row);
            let artifact_key = row.details.artifact_key.clone();
            let archived_at = row.details.archived_at.clone();
            let mut entry = object! {
                "id" => OrderedJson::string(row.id.0.clone()),
                "url" => OrderedJson::string(artifact_url(deps, &row.id)),
                "title" => OrderedJson::string(row.title),
                "description" => OrderedJson::string(row.description),
                "created_at" => OrderedJson::string(row.created_at.0),
                "org" => OrderedJson::string(row.org.0),
                "category" => OrderedJson::string(row.category),
                "revision" => OrderedJson::number_u64(row.revision),
                "updated_at" => OrderedJson::string(row.details.updated_at.0),
                "bytes" => OrderedJson::number_u64(row.bytes),
                "is_bundle" => OrderedJson::number_i64(i64::from(row.is_bundle)),
                "entry" => OrderedJson::string(row.entry),
                "hidden" => OrderedJson::number_i64(i64::from(row.details.hidden)),
                "uploader_label" => OrderedJson::string(row.details.uploader_label),
            };
            if let (Some(at), OrderedJson::Object(fields)) = (archived_at, &mut entry) {
                fields.push(("archived_at".to_owned(), OrderedJson::string(at.0)));
            }
            with_artifact_key(entry, artifact_key.as_deref())
        })
        .collect()
}

pub(crate) async fn read_artifact(
    arguments: &OrderedJson,
    auth: &PublisherIdentity,
    deps: &AppDeps,
) -> Result<Value, McpError> {
    let input = parse_read_artifact_input(arguments)?;
    let id = input.id;

    // Invariant 3: authorize the metadata before any body, history, or bundle-directory read.
    let owned = publisher_read(id, auth, deps).await?;
    let current = ArtifactPublicView::from_meta(owned.meta());
    let artifact_key = current.details.artifact_key.clone();
    let artifact = owned.into_authorized();

    let (historical, revision, is_bundle, entry, aggregate_bytes) =
        resolve_read_artifact_version(input.requested_revision, &artifact, &current, deps).await?;

    if is_bundle {
        return read_bundle_artifact(
            ReadBundleArtifactInput {
                arguments,
                id,
                org: &current.org.0,
                artifact: &artifact,
                artifact_key: artifact_key.as_deref(),
                historical,
                revision,
                entry,
                aggregate_bytes,
                page: input.page,
            },
            deps,
        )
        .await;
    }

    read_single_artifact_body(
        ReadSingleArtifactInput {
            arguments,
            id,
            org: &current.org.0,
            artifact: &artifact,
            artifact_key: artifact_key.as_deref(),
            historical,
            revision,
            page: input.page,
        },
        deps,
    )
    .await
}

async fn read_bundle_artifact(
    input: ReadBundleArtifactInput<'_>,
    deps: &AppDeps,
) -> Result<Value, McpError> {
    let ReadBundleArtifactInput {
        arguments,
        id,
        org,
        artifact,
        artifact_key,
        historical,
        revision,
        entry,
        aggregate_bytes,
        page,
    } = input;
    if arguments.get("path").is_none() {
        let files = deps
            .artifacts
            .list_bundle_files(artifact, historical)
            .await?
            .ok_or_else(|| {
                if historical.is_some() {
                    AppError::Gone(format!("Revision {revision} is no longer retained"))
                } else {
                    AppError::Gone(format!("Artifact body is unavailable: {id}"))
                }
            })?;
        let files = files
            .into_iter()
            .map(|(path, bytes)| {
                let is_entry = path == entry;
                object! {
                    "path" => OrderedJson::string(path),
                    "bytes" => OrderedJson::number_u64(bytes),
                    "entry" => OrderedJson::Bool(is_entry),
                }
            })
            .collect();
        return tool_result(with_artifact_key(
            object! {
                "id" => OrderedJson::string(id),
                "org" => OrderedJson::string(org),
                "is_bundle" => OrderedJson::Bool(true),
                "entry" => OrderedJson::string(entry),
                "revision" => OrderedJson::number_u64(revision),
                "content_type" => OrderedJson::string("application/json"),
                "bytes_total" => OrderedJson::number_u64(aggregate_bytes),
                "offset" => OrderedJson::number_u64(0),
                "bytes_returned" => OrderedJson::number_u64(0),
                "truncated" => OrderedJson::Bool(false),
                "files" => OrderedJson::Array(files),
            },
            artifact_key,
        ));
    }

    let path = required_string(arguments, "path")?;
    let file = deps
        .artifacts
        .read_artifact_page(
            artifact,
            historical,
            Some(path),
            page.offset(),
            page.limit(),
        )
        .await?
        .ok_or_else(|| AppError::NotFound(format!("Unknown bundle file: {path}")))?;
    tool_result(with_artifact_key(
        object! {
            "id" => OrderedJson::string(id),
            "org" => OrderedJson::string(org),
            "is_bundle" => OrderedJson::Bool(true),
            "entry" => OrderedJson::string(entry),
            "revision" => OrderedJson::number_u64(revision),
            "content_type" => OrderedJson::string(file.content_type),
            "bytes_total" => OrderedJson::number_u64(file.bytes_total),
            "offset" => OrderedJson::number_u64(file.offset),
            "bytes_returned" => OrderedJson::number_u64(file.bytes_returned),
            "truncated" => OrderedJson::Bool(file.offset.saturating_add(file.bytes_returned) < file.bytes_total),
            "content" => OrderedJson::string(file.content),
        },
        artifact_key,
    ))
}

async fn read_single_artifact_body(
    input: ReadSingleArtifactInput<'_>,
    deps: &AppDeps,
) -> Result<Value, McpError> {
    let ReadSingleArtifactInput {
        arguments,
        id,
        org,
        artifact,
        artifact_key,
        historical,
        revision,
        page,
    } = input;
    if arguments.get("path").is_some() {
        return Err(
            AppError::Validation("path only applies to bundle artifacts".to_owned()).into(),
        );
    }
    let file = deps
        .artifacts
        .read_artifact_page(artifact, historical, None, page.offset(), page.limit())
        .await?
        .ok_or_else(|| {
            if historical.is_some() {
                AppError::Gone(format!("Revision {revision} is no longer retained"))
            } else {
                AppError::Gone(format!("Artifact body is unavailable: {id}"))
            }
        })?;
    tool_result(with_artifact_key(
        object! {
            "id" => OrderedJson::string(id),
            "org" => OrderedJson::string(org),
            "is_bundle" => OrderedJson::Bool(false),
            "revision" => OrderedJson::number_u64(revision),
            "content_type" => OrderedJson::string(file.content_type),
            "bytes_total" => OrderedJson::number_u64(file.bytes_total),
            "offset" => OrderedJson::number_u64(file.offset),
            "bytes_returned" => OrderedJson::number_u64(file.bytes_returned),
            "truncated" => OrderedJson::Bool(file.offset.saturating_add(file.bytes_returned) < file.bytes_total),
            "content" => OrderedJson::string(file.content),
        },
        artifact_key,
    ))
}

async fn resolve_read_artifact_version(
    requested_revision: Option<u64>,
    artifact: &crate::security::access::AuthorizedArtifact,
    current: &ArtifactPublicView,
    deps: &AppDeps,
) -> Result<(Option<u64>, u64, bool, String, u64), McpError> {
    let historical = requested_revision.filter(|revision| *revision != current.revision);
    let (revision, is_bundle, entry, bytes) = if let Some(wanted) = historical {
        let history = deps.artifacts.list_revisions(artifact).await?;
        let selected = history
            .revisions
            .into_iter()
            .find(|row| row.revision == wanted)
            .ok_or_else(|| AppError::NotFound(format!("No such revision: {wanted}")))?;
        let selected = ArtifactPublicView::from_revision(&selected);
        (
            selected.revision,
            selected.is_bundle,
            selected.entry,
            selected.bytes,
        )
    } else {
        (
            current.revision,
            current.is_bundle,
            current.entry.clone(),
            current.bytes,
        )
    };
    Ok((historical, revision, is_bundle, entry, bytes))
}

pub(crate) async fn delete_artifact(
    arguments: &OrderedJson,
    auth: &PublisherIdentity,
    deps: &AppDeps,
) -> Result<Value, McpError> {
    let id = nonempty_protocol_string(arguments, "id")?;
    let owned = publisher_delete(id, auth, deps).await?;
    let deleted = deps
        .artifacts
        .delete(owned.into_authorized(), MutationAudit::publisher(auth)?)
        .await?;
    if deleted {
        deps.delivery_wake.wake();
    }
    tool_result(object! {
        "id" => OrderedJson::string(id),
        "deleted" => OrderedJson::Bool(deleted),
    })
}

pub(crate) async fn set_visibility(
    arguments: &OrderedJson,
    auth: &PublisherIdentity,
    deps: &AppDeps,
) -> Result<Value, McpError> {
    let id = required_string(arguments, "id")?;
    let owned = publisher_delete(id, auth, deps).await?;
    let hidden = arguments
        .get("hidden")
        .and_then(OrderedJson::as_bool)
        .ok_or_else(|| JsonRpcError::InvalidParams("hidden is required".to_owned()))?;
    let result = deps
        .artifacts
        .set_hidden(
            owned.into_authorized(),
            hidden,
            MutationAudit::publisher(auth)?,
        )
        .await?;
    let result = ArtifactPublicView::from_meta(&result);
    tool_result(object! {
        "id" => OrderedJson::string(result.id.0),
        "hidden" => OrderedJson::Bool(result.details.hidden),
    })
}

/// Archive or restore artifacts together (ADR-0028), under the delete and visibility policy.
pub(crate) async fn archive_artifacts(
    arguments: &OrderedJson,
    auth: &PublisherIdentity,
    deps: &AppDeps,
) -> Result<Value, McpError> {
    let ids = array_ids(arguments.get("artifact_ids"))?;
    let archived = arguments
        .get("archived")
        .and_then(OrderedJson::as_bool)
        .unwrap_or(true);
    let action = if archived {
        ArchiveAction::Archive
    } else {
        ArchiveAction::Keep
    };
    let mut owned = Vec::new();
    let mut refused = Vec::new();
    let mut refusal = AppError::Validation("artifact_ids must not be empty".to_owned()).into();
    for id in ids {
        match publisher_delete(&id, auth, deps).await {
            Ok(artifact) => owned.push(artifact.into_authorized()),
            Err(error @ McpError::Tool(AppError::NotFound(_) | AppError::Forbidden(_))) => {
                refusal = error;
                refused.push(id);
            }
            Err(error) => return Err(error),
        }
    }
    if owned.is_empty() {
        return Err(refusal);
    }
    let mut unchanged: Vec<_> = owned.iter().map(|item| item.meta().id.clone()).collect();
    let changed = deps
        .artifacts
        .set_archived(owned, action, MutationAudit::publisher(auth)?)
        .await?;
    unchanged.retain(|id| !changed.contains(id));
    let list =
        |ids: Vec<String>| OrderedJson::Array(ids.into_iter().map(OrderedJson::string).collect());
    tool_result(object! {
        "archived" => OrderedJson::Bool(archived),
        "changed" => list(changed.into_iter().map(|id| id.0).collect()),
        "unchanged" => list(unchanged.into_iter().map(|id| id.0).collect()),
        "refused" => list(refused),
    })
}

pub(crate) async fn list_revisions(
    arguments: &OrderedJson,
    auth: &PublisherIdentity,
    deps: &AppDeps,
) -> Result<Value, McpError> {
    let id = nonempty_protocol_string(arguments, "id")?;
    let owned = publisher_read(id, auth, deps).await?;
    let history = deps
        .artifacts
        .list_revisions(&owned.into_authorized())
        .await?;
    tool_result(object! {
        "id" => OrderedJson::string(id),
        "current" => OrderedJson::number_u64(history.current),
        "revisions" => OrderedJson::Array(history.revisions.iter().map(revision_json).collect()),
    })
}

pub(crate) async fn artifact_stats(
    arguments: &OrderedJson,
    auth: &PublisherIdentity,
    deps: &AppDeps,
) -> Result<Value, McpError> {
    let id = required_string(arguments, "id")?;
    let owned = publisher_read(id, auth, deps).await?;
    let authorized = owned.into_authorized();
    let counts = deps.engagement.view_counts(&authorized).await?;
    let viewers = deps.engagement.viewers(&authorized).await?;
    tool_result(object! {
        "id" => OrderedJson::string(id),
        "views" => OrderedJson::number_u64(counts.views),
        "unique_viewers" => OrderedJson::number_u64(counts.unique_viewers),
        "last_viewed_at" => optional_timestamp(counts.last_viewed_at),
        "viewers" => OrderedJson::Array(viewers.iter().map(viewer_json).collect()),
    })
}

pub(crate) async fn restore_artifact(
    arguments: &OrderedJson,
    auth: &PublisherIdentity,
    deps: &AppDeps,
) -> Result<Value, McpError> {
    let id = nonempty_protocol_string(arguments, "id")?;
    let revision = positive_integer(
        arguments
            .get("revision")
            .ok_or_else(|| JsonRpcError::InvalidParams("revision is required".to_owned()))?,
        "revision",
    )?;
    let owned = publisher_write(id, auth, deps).await?;
    let result = match deps
        .artifacts
        .restore(
            owned.into_authorized(),
            revision,
            Some(auth.client_id.clone()),
            MutationAudit::publisher(auth)?,
        )
        .await
    {
        Ok(result) => result,
        Err(AppError::NotFound(reason)) if reason == "not_found" => {
            return Err(AppError::NotFound(format!("Unknown artifact: {id}")).into());
        }
        Err(AppError::Forbidden(_)) => {
            return Err(AppError::NotFound(format!("Unknown artifact: {id}")).into());
        }
        Err(AppError::NotFound(reason)) if reason == "revision_not_found" => {
            return Err(AppError::NotFound(format!("No such revision: {revision}")).into());
        }
        Err(AppError::Gone(reason)) if reason == "body_missing" => {
            return Err(
                AppError::Gone(format!("Revision {revision} is no longer retained")).into(),
            );
        }
        Err(AppError::Conflict(reason)) if reason == "type_mismatch" => {
            return Err(AppError::Conflict(
                "Revision type does not match the current artifact".to_owned(),
            )
            .into());
        }
        Err(error) => return Err(error.into()),
    };
    deps.delivery_wake.wake();
    let view = ArtifactPublicView::from_meta(&result.meta);
    tool_result(object! {
        "id" => OrderedJson::string(view.id.0.clone()),
        "url" => OrderedJson::string(artifact_url(deps, &view.id)),
        "revision" => OrderedJson::number_u64(view.revision),
        "restoredFrom" => OrderedJson::number_u64(result.restored_from),
        "bytes" => OrderedJson::number_u64(view.bytes),
    })
}
