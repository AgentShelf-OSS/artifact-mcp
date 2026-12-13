//! Read-only discovery and source access for the embedded starter catalog.

use serde::Serialize;
use serde_json::Value;

use crate::{
    error::{AppError, JsonRpcError, McpError},
    mcp::{args::required_string, protocol::OrderedJson, shape::tool_result},
    starters::{
        StarterCapability, StarterCatalog, StarterFileInfo, StarterKind, StarterManifest,
        StarterRead, builtin_catalog, canonical_file_path, valid_slug,
    },
};

use super::read_page::{BytePage, ReadPage};

#[derive(Serialize)]
struct StarterList<'a> {
    count: usize,
    starters: Vec<&'a StarterManifest>,
}

#[derive(Serialize)]
struct StarterSourcePage<'a> {
    slug: &'a str,
    is_bundle: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    entry: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<&'static str>,
    content_type: &'static str,
    #[serde(flatten)]
    page: BytePage,
}

#[derive(Serialize)]
struct StarterBundle<'a> {
    slug: &'a str,
    is_bundle: bool,
    entry: &'static str,
    content_type: &'static str,
    bytes_total: usize,
    offset: u64,
    bytes_returned: u64,
    truncated: bool,
    files: Vec<StarterFileInfo>,
}

pub(crate) fn list_starters(arguments: &OrderedJson) -> Result<Value, McpError> {
    list_from_catalog(builtin_catalog(), arguments)
}

pub(crate) fn read_starter(arguments: &OrderedJson) -> Result<Value, McpError> {
    read_from_catalog(builtin_catalog(), arguments)
}

fn list_from_catalog(catalog: &StarterCatalog, arguments: &OrderedJson) -> Result<Value, McpError> {
    let kind = arguments
        .get("kind")
        .and_then(OrderedJson::as_str)
        .map(|kind| {
            StarterKind::parse(kind).ok_or_else(|| {
                JsonRpcError::InvalidParams("kind must be document or tool".to_owned())
            })
        })
        .transpose()?;
    let uses = arguments
        .get("uses")
        .and_then(OrderedJson::as_str)
        .map(|uses| {
            StarterCapability::parse(uses).ok_or_else(|| {
                JsonRpcError::InvalidParams("uses must be a known starter capability".to_owned())
            })
        })
        .transpose()?;
    let starters = catalog.list(kind, uses).collect::<Vec<_>>();
    typed_tool_result(&StarterList {
        count: starters.len(),
        starters,
    })
}

fn read_from_catalog(catalog: &StarterCatalog, arguments: &OrderedJson) -> Result<Value, McpError> {
    let slug = required_string(arguments, "slug")?;
    if !valid_slug(slug) {
        return Err(JsonRpcError::InvalidParams("Invalid built-in starter slug".to_owned()).into());
    }
    let path = arguments.get("path").and_then(OrderedJson::as_str);
    if path.is_some_and(|path| !canonical_file_path(path)) {
        return Err(JsonRpcError::InvalidParams("Invalid starter bundle path".to_owned()).into());
    }
    let page = ReadPage::parse(arguments)?;
    let entry = catalog
        .get(slug)
        .ok_or_else(|| AppError::NotFound(format!("Unknown starter: {slug}")))?;
    if path.is_some() && !entry.is_bundle() {
        return Err(AppError::Validation("path only applies to bundle starters".to_owned()).into());
    }
    let read = entry.read(path).ok_or_else(|| {
        AppError::NotFound(format!(
            "Unknown starter bundle file: {}",
            path.unwrap_or_default()
        ))
    })?;
    match read {
        StarterRead::Body(file) | StarterRead::File(file) => {
            typed_tool_result(&StarterSourcePage {
                slug,
                is_bundle: entry.is_bundle(),
                entry: entry.is_bundle().then(|| entry.entry_file().path),
                path: path.map(|_| file.path),
                content_type: file.content_type,
                page: page.slice(file.content.as_bytes()),
            })
        }
        StarterRead::Bundle {
            entry,
            files,
            bytes_total,
        } => typed_tool_result(&StarterBundle {
            slug,
            is_bundle: true,
            entry,
            content_type: "application/json",
            bytes_total,
            offset: 0,
            bytes_returned: 0,
            truncated: false,
            files,
        }),
    }
}

fn typed_tool_result(payload: &impl Serialize) -> Result<Value, McpError> {
    let ordered = serde_json::to_value(payload)
        .and_then(serde_json::from_value)
        .map_err(|error| {
            JsonRpcError::Internal(format!("failed to serialize starter result: {error}"))
        })?;
    tool_result(ordered)
}

#[cfg(test)]
pub(in crate::mcp) fn fixture_catalog() -> StarterCatalog {
    use crate::starters::{BodyRegistration, EmbeddedFile, StarterBody};
    use serde_json::json;

    let document = json!({
        "schema": 1, "slug": "fixture-document", "name": "Fixture document", "kind": "document",
        "summary": "Test document.", "replaces": [], "uses": ["listen"],
        "guidance": "Fixture guidance.", "source": "builtin", "license": {"spdx": "Apache-2.0"},
        "presentation": null
    });
    let mut tool = document.clone();
    tool["slug"] = json!("fixture-tool");
    tool["name"] = json!("Fixture tool");
    tool["kind"] = json!("tool");
    tool["uses"] = json!(["bundle", "viewer-state-org"]);
    tool["data"] = json!({"schema_version": 1, "keys": ["board"], "migrate": "Keep the records."});
    let document = document.to_string();
    let tool = tool.to_string();
    const BUNDLE_FILES: &[EmbeddedFile] = &[
        EmbeddedFile {
            path: "index.html",
            content: "A🎉B",
        },
        EmbeddedFile {
            path: "assets/demo.css",
            content: "C🎉D",
        },
    ];
    StarterCatalog::from_embedded(
        &[("fixture-document", &document), ("fixture-tool", &tool)],
        &[
            BodyRegistration {
                slug: "fixture-document",
                body: StarterBody::Single(EmbeddedFile {
                    path: "index.html",
                    content: "A🎉B",
                }),
            },
            BodyRegistration {
                slug: "fixture-tool",
                body: StarterBody::Bundle {
                    entry: "index.html",
                    files: BUNDLE_FILES,
                },
            },
        ],
    )
    .expect("valid synthetic catalog")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::{tool_defs::tool_output_schema, validation::validate_schema_input};
    use serde_json::json;

    fn ordered(value: Value) -> OrderedJson {
        serde_json::from_value(value).expect("ordered JSON")
    }

    fn checked_result(tool: &str, response: &Value) -> Value {
        let payload = &response["structuredContent"];
        let schema = tool_output_schema(tool)
            .expect("load schema")
            .expect("typed tool");
        assert_eq!(
            validate_schema_input(&schema, &ordered(payload.clone()), &[]),
            Vec::<String>::new()
        );
        let text = response["content"][0]["text"]
            .as_str()
            .expect("text fallback");
        assert_eq!(
            &serde_json::from_str::<Value>(text).expect("JSON text"),
            payload
        );
        payload.clone()
    }

    #[test]
    fn starter_filters_return_only_matching_manifests() {
        let catalog = fixture_catalog();
        for (arguments, slugs) in [
            (json!({}), vec!["fixture-document", "fixture-tool"]),
            (json!({"kind": "document"}), vec!["fixture-document"]),
            (json!({"uses": "bundle"}), vec!["fixture-tool"]),
            (
                json!({"kind": "tool", "uses": "bundle"}),
                vec!["fixture-tool"],
            ),
            (json!({"kind": "document", "uses": "bundle"}), vec![]),
            (json!({"uses": "csv-export"}), vec![]),
        ] {
            let result = list_from_catalog(&catalog, &ordered(arguments)).expect("starter list");
            let result = checked_result("list_starters", &result);
            assert_eq!(result["count"], slugs.len());
            let manifests = result["starters"].as_array().expect("manifest array");
            for (manifest, slug) in manifests.iter().zip(&slugs) {
                assert_eq!(manifest["slug"], *slug);
                assert_eq!(manifest["source"], "builtin");
                assert!(manifest.get("presentation").is_none());
                assert!(manifest.get("preview").is_none());
                assert!(manifest.get("content").is_none());
            }
            assert_eq!(manifests.len(), slugs.len());
        }
    }

    #[test]
    fn starter_body_and_bundle_files_use_the_same_utf8_page_contract() {
        let catalog = fixture_catalog();
        for (target, first, last) in [
            (json!({"slug": "fixture-document"}), "A", "B"),
            (
                json!({"slug": "fixture-tool", "path": "assets/demo.css"}),
                "C",
                "D",
            ),
        ] {
            let cases = [
                (json!(0), json!(4), 0, 1, true, first.to_owned()),
                (json!(1), json!(3), 1, 0, true, String::new()),
                (json!(1.0), json!(4.0), 1, 4, true, "🎉".to_owned()),
                (json!(2), json!(9), 5, 1, false, last.to_owned()),
                (json!(100), json!(25), 6, 0, false, String::new()),
            ];
            for (requested_offset, limit, offset, bytes, truncated, content) in cases {
                let mut arguments = target.clone();
                arguments["offset"] = requested_offset;
                arguments["limit"] = limit;
                let result =
                    read_from_catalog(&catalog, &ordered(arguments)).expect("read starter");
                let payload = checked_result("read_starter", &result);
                assert_eq!(payload["bytes_total"], 6);
                assert_eq!(payload["offset"], offset);
                assert_eq!(payload["bytes_returned"], bytes);
                assert_eq!(payload["truncated"], truncated);
                assert_eq!(payload["content"], content);
                assert_eq!(payload["is_bundle"], target.get("path").is_some());
            }
        }

        let result = read_from_catalog(&catalog, &ordered(json!({"slug": "fixture-tool"})))
            .expect("read inventory");
        let payload = checked_result("read_starter", &result);
        assert_eq!(
            payload,
            json!({
                "slug": "fixture-tool", "is_bundle": true, "entry": "index.html",
                "content_type": "application/json", "bytes_total": 12, "offset": 0,
                "bytes_returned": 0, "truncated": false, "files": [
                    {"path": "assets/demo.css", "bytes": 6, "entry": false},
                    {"path": "index.html", "bytes": 6, "entry": true}
                ]
            })
        );
        let schema = tool_output_schema("read_starter").unwrap().unwrap();
        let mut mixed = payload;
        mixed["content"] = json!("wrong for inventory");
        assert!(!validate_schema_input(&schema, &ordered(mixed), &[]).is_empty());
    }

    #[test]
    fn starter_read_rejects_paths_that_are_missing_or_not_applicable() {
        let catalog = fixture_catalog();
        for (slug, path, error) in [
            (
                "fixture-tool",
                "../index.html",
                "Invalid starter bundle path",
            ),
            (
                "fixture-tool",
                "assets/%64emo.css",
                "Invalid starter bundle path",
            ),
            (
                "fixture-tool",
                "manifest.json",
                "Unknown starter bundle file",
            ),
            (
                "fixture-document",
                "index.html",
                "path only applies to bundle starters",
            ),
        ] {
            let result = read_from_catalog(&catalog, &ordered(json!({"slug": slug, "path": path})));
            assert!(result.expect_err(path).to_string().contains(error));
        }
    }
}
