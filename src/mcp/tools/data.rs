//! Live data tools (ADR-0012): data sources, bindings, values, events, and reminders.

use serde_json::Value;

use crate::{
    AppDeps,
    error::{AppError, JsonRpcError, McpError},
    mcp::{
        args::{publisher_read, publisher_write, required_string},
        protocol::OrderedJson,
        shape::{object, tool_result},
    },
    model::PublisherIdentity,
    ports::data::DataError,
    security::audit::MutationAudit,
};

pub(crate) async fn list_data_sources(
    arguments: &OrderedJson,
    auth: &PublisherIdentity,
    deps: &AppDeps,
) -> Result<Value, McpError> {
    let requested = arguments.get("org").and_then(OrderedJson::as_str);
    let org = if auth.is_admin() {
        requested
    } else {
        Some(auth.org.0.as_str())
    };
    let value = serde_json::to_value(deps.data.public_sources(org).await)
        .map_err(|_| JsonRpcError::Internal("data serialization failed".into()))?;
    tool_result(
        object! { "sources" => serde_json::from_value(value).unwrap_or_else(|_| OrderedJson::Array(vec![])) },
    )
}

pub(crate) async fn data_bindings(
    arguments: &OrderedJson,
    auth: &PublisherIdentity,
    deps: &AppDeps,
    write: bool,
) -> Result<Value, McpError> {
    let id = required_string(arguments, "id")?;
    let authorized = if write {
        publisher_write(id, auth, deps).await?.into_authorized()
    } else {
        publisher_read(id, auth, deps).await?.into_authorized()
    };
    if !write {
        let manifest = deps.data.try_bindings(id, None).await.map_err(data_error)?;
        let bindings = serde_json::to_value(manifest.bindings)
            .expect("bindings contain only string keys, strings, and string arrays");
        let bindings: OrderedJson =
            serde_json::from_value(bindings).expect("OrderedJson accepts every serde_json::Value");
        return tool_result(object! { "id" => OrderedJson::string(id), "bindings" => bindings });
    }
    let Some(manifest) = parse_bindings_argument(arguments)? else {
        return Err(JsonRpcError::InvalidParams("bindings is required".into()).into());
    };
    // A binding grants the artifact's code access to a server-credentialed source, so the change
    // is a security event. The browser route for the same change is audited; this one was not.
    // The tenant comes from the stored artifact, so an administrator key acting on another
    // organization's artifact is filed under that organization.
    let audit = MutationAudit::publisher(auth)?.for_affected_tenant(&authorized.meta().org);
    deps.data
        .set_bindings_audited(id, manifest.clone(), &authorized.meta().org.0, audit)
        .await
        .map_err(data_error)?;
    tool_result(object! {
        "id" => OrderedJson::string(id),
        "bindings" => bindings_value(&manifest),
    })
}

/// Parse the optional `bindings` argument exactly as `set_data_bindings` parses a required
/// one: `None` when absent, `bad_params` for anything that is not a bindings object.
/// Publishing tools call this before any permission or ownership check (ADR-0029 part 3).
pub(crate) fn parse_bindings_argument(
    arguments: &OrderedJson,
) -> Result<Option<crate::data::BindingManifest>, McpError> {
    let Some(raw) = arguments.get("bindings") else {
        return Ok(None);
    };
    let raw = serde_json::to_value(raw.clone())
        .expect("OrderedJson serializes through serde_json::Value");
    serde_json::from_value(serde_json::json!({"bindings": raw}))
        .map(Some)
        .map_err(|_| AppError::Validation("bad_params".into()).into())
}

/// The manifest in the form `set_data_bindings` returns: its `bindings` object, with the
/// defaults the parse filled in.
fn bindings_value(manifest: &crate::data::BindingManifest) -> OrderedJson {
    let bindings = serde_json::to_value(&manifest.bindings)
        .expect("bindings contain only string keys, strings, and string arrays");
    serde_json::from_value(bindings).expect("OrderedJson accepts every serde_json::Value")
}

/// Append a `bindings` field when the caller supplied a manifest, so replies without one
/// stay byte for byte the old ones.
pub(crate) fn with_bindings(
    payload: OrderedJson,
    manifest: Option<&crate::data::BindingManifest>,
) -> OrderedJson {
    let Some(manifest) = manifest else {
        return payload;
    };
    match payload {
        OrderedJson::Object(mut entries) => {
            entries.push(("bindings".to_owned(), bindings_value(manifest)));
            OrderedJson::Object(entries)
        }
        payload => payload,
    }
}

/// Validate a parsed manifest for `org` and take the live-data write lock, which the
/// caller must hold, via the returned value, until the lifecycle store call that installs
/// it. Nothing slow may happen between this and that call.
pub(crate) async fn prepare_bindings_for(
    deps: &AppDeps,
    org: &str,
    manifest: crate::data::BindingManifest,
) -> Result<crate::data::PreparedBindings, McpError> {
    deps.data
        .prepare_bindings(org, manifest)
        .await
        .map_err(data_error)
        .map_err(McpError::from)
}

pub(crate) async fn set_artifact_data(
    arguments: &OrderedJson,
    auth: &PublisherIdentity,
    deps: &AppDeps,
) -> Result<Value, McpError> {
    let id = required_string(arguments, "id")?;
    let owned = publisher_write(id, auth, deps).await?;
    let binding = required_string(arguments, "binding")?;
    let key = required_string(arguments, "key")?;
    let value = arguments
        .get("value")
        .cloned()
        .ok_or_else(|| JsonRpcError::InvalidParams("value is required".into()))?;
    let revision = deps
        .data
        .set_snapshot(
            id,
            binding,
            key,
            serde_json::to_value(value).expect("OrderedJson serializes through serde_json::Value"),
        )
        .await
        .map_err(data_error)?;
    let _ = owned;
    tool_result(
        object! {"id"=>OrderedJson::string(id),"revision"=>OrderedJson::number_u64(revision)},
    )
}

pub(crate) async fn append_artifact_events(
    arguments: &OrderedJson,
    auth: &PublisherIdentity,
    deps: &AppDeps,
) -> Result<Value, McpError> {
    let id = required_string(arguments, "id")?;
    let owned = publisher_write(id, auth, deps).await?;
    let binding = required_string(arguments, "binding")?;
    let sub = required_string(arguments, "subscription")?;
    let raw = arguments
        .get("events")
        .cloned()
        .ok_or_else(|| JsonRpcError::InvalidParams("events is required".into()))?;
    let events: Vec<crate::data::Event> = serde_json::from_value(
        serde_json::to_value(raw).expect("OrderedJson serializes through serde_json::Value"),
    )
    .map_err(|_| AppError::Validation("bad_params".into()))?;
    let (accepted, duplicates) = deps
        .data
        .append_events(id, binding, sub, events)
        .await
        .map_err(data_error)?;
    let _ = owned;
    tool_result(
        object! {"id"=>OrderedJson::string(id),"accepted"=>OrderedJson::number_u64(accepted as u64),"duplicates"=>OrderedJson::number_u64(duplicates as u64)},
    )
}

const REMINDER_KEY_ERROR: &str =
    "Invalid reminder key: use 1-64 characters from A-Z, a-z, 0-9, '.', '_', or '-'.";
const REMINDER_TIME_ERROR: &str = "Invalid reminder time: give exactly one of fire_at or delay_seconds, resolving to 60 seconds to 30 days from now.";
const REMINDER_TEXT_ERROR: &str = "Invalid reminder text: title must be 1-80 characters after trimming, body at most 240, with no control characters other than newline.";
const REMINDER_LIMIT_ERROR: &str =
    "Reminder limit reached: an artifact can have at most 16 armed reminders.";

/// ADR-0012 `set_artifact_reminder`: org scope only, writer permission, `clear` deletes the key.
pub(crate) async fn set_artifact_reminder(
    arguments: &OrderedJson,
    auth: &PublisherIdentity,
    deps: &AppDeps,
) -> Result<Value, McpError> {
    use crate::{
        integrations::push_runtime::{ReminderInput, ReminderRequest},
        model::push::{PUSH_DISABLED_MESSAGE, PushError, ReminderScope, valid_key},
    };
    let Some(push) = deps.push.clone() else {
        return Err(AppError::Validation(PUSH_DISABLED_MESSAGE.to_owned()).into());
    };
    let id = required_string(arguments, "id")?;
    let key = required_string(arguments, "key")?;
    let owned = publisher_write(id, auth, deps).await?;
    if !valid_key(key) {
        return Err(AppError::Validation(REMINDER_KEY_ERROR.to_owned()).into());
    }
    let meta = owned.into_authorized().into_meta();
    let clear = matches!(arguments.get("clear"), Some(OrderedJson::Bool(true)));
    if clear {
        push.clear_reminder(meta.id.0, ReminderScope::Org, String::new(), key.to_owned())
            .await
            .map_err(|error| crate::error::internal("clear organization reminder", error))?;
        return tool_result(object! {
            "id" => OrderedJson::string(id),
            "key" => OrderedJson::string(key),
            "cleared" => OrderedJson::Bool(true),
        });
    }
    let saved = push
        .set_reminder(ReminderRequest {
            artifact_id: meta.id.0,
            org: meta.org.0,
            scope: ReminderScope::Org,
            owner: String::new(),
            key: key.to_owned(),
            input: ReminderInput {
                fire_at: arguments.get("fire_at"),
                delay_seconds: arguments.get("delay_seconds"),
                title: arguments.get("title"),
                body: arguments.get("body"),
            },
            created_by: format!("publisher:{}", auth.client_id.0),
        })
        .await
        .map_err(|failure| match failure {
            PushError::BadKey => AppError::Validation(REMINDER_KEY_ERROR.to_owned()),
            PushError::BadTime => AppError::Validation(REMINDER_TIME_ERROR.to_owned()),
            PushError::BadText => AppError::Validation(REMINDER_TEXT_ERROR.to_owned()),
            PushError::ReminderLimit => AppError::Conflict(REMINDER_LIMIT_ERROR.to_owned()),
            error => crate::error::internal("set organization reminder", error),
        })?;
    tool_result(object! {
        "id" => OrderedJson::string(id),
        "key" => OrderedJson::string(key),
        "scope" => OrderedJson::string("org"),
        "fire_at" => OrderedJson::number_i64(saved.fire_at),
        "revision" => OrderedJson::number_i64(saved.revision),
    })
}

fn data_error(error: DataError) -> AppError {
    match error {
        DataError::Unavailable | DataError::Internal => {
            AppError::Unavailable(error.reason().into())
        }
        DataError::NotFound
        | DataError::StaleVersion
        | DataError::SourceConflict
        | DataError::SourceInUse
        | DataError::BindingInUse
        | DataError::OrgInUse
        | DataError::OperatorReadOnly
        | DataError::TestUnavailable
        | DataError::BadParams
        | DataError::TooLarge
        | DataError::InvalidSource
        | DataError::InvalidDataSources
        | DataError::MissingReference
        | DataError::CredentialReferenceNotAllowed
        | DataError::UnknownOrg
        | DataError::ConfigError
        | DataError::CapacityExceeded
        | DataError::StaleRevision => AppError::Validation(error.reason().into()),
    }
}

#[cfg(test)]
mod data_error_tests {
    use super::*;
    #[test]
    fn classifies_unavailability_without_changing_reason_text() {
        for (error, token) in crate::data::error_cases() {
            let mapped = data_error(error);
            if token == "data_unavailable" {
                assert_eq!(mapped, AppError::Unavailable(token.into()));
            } else {
                assert_eq!(mapped, AppError::Validation(token.into()));
            }
            assert_eq!(mapped.to_string(), token);
        }
    }
}
