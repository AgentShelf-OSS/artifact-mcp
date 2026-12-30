use serde_json::{Value, json};

use super::*;

use crate::render::starter_card;

#[path = "tool_tests.rs"]
mod tool_tests;

const DOCUMENT: &str = r#"{
  "schema":1,"slug":"z-document","name":"Fixture document","kind":"document",
  "summary":"Synthetic single-file body","uses":["client-side-only"],
  "guidance":"Replace the example text.","source":"builtin",
  "license":{"spdx":"Apache-2.0","notice":null}
}"#;
const TOOL: &str = r#"{
  "schema":1,"slug":"a-tool","name":"Fixture tool","kind":"tool",
  "summary":"Synthetic tool bundle","replaces":["A spreadsheet"],
  "uses":["bundle","viewer-state-org"],
  "data":{"schema_version":1,"keys":["board.v1"],"migrate":"Wrap v0 items."},
  "guidance":"Keep a single board key.","source":"builtin",
  "license":{"spdx":"MIT","notice":"Fixture author"}
}"#;

const SINGLE: EmbeddedFile = EmbeddedFile {
    path: "index.html",
    content: "<p>Ä sample</p>",
};
const BUNDLE: &[EmbeddedFile] = &[
    EmbeddedFile {
        path: "index.html",
        content: "<p>Secondary page</p>",
    },
    EmbeddedFile {
        path: "styles/theme.css",
        content: ":root { color: teal }",
    },
    EmbeddedFile {
        path: "a/start.html",
        content: "<p>Entry π</p>",
    },
];
const DOCUMENT_BODY: BodyRegistration = BodyRegistration {
    slug: "z-document",
    body: StarterBody::Single(SINGLE),
};
const TOOL_BODY: BodyRegistration = BodyRegistration {
    slug: "a-tool",
    body: StarterBody::Bundle {
        entry: "a/start.html",
        files: BUNDLE,
    },
};

#[test]
fn validates_all_builtin_metadata_even_before_bodies_arrive() {
    // The production body owners check which published examples are present.
    assert!(StarterCatalog::from_embedded(index::MANIFESTS, &[]).is_ok());
    for &(slug, json) in index::MANIFESTS {
        let raw: Value = serde_json::from_str(json).expect(slug);
        let manifest: StarterManifest = serde_json::from_str(json).expect(slug);
        let presentation: StarterPresentation =
            serde_json::from_value(raw["presentation"].clone()).expect(slug);
        assert!(!presentation.caption.is_empty());
        assert!(!presentation.example.topic.is_empty());
        assert_eq!(
            manifest.kind == StarterKind::Tool,
            manifest.uses.contains(&StarterCapability::DownloadBridge),
            "{slug}"
        );
        assert_eq!(
            manifest.kind == StarterKind::Tool,
            manifest.uses.contains(&StarterCapability::CsvExport),
            "{slug}"
        );
    }
    // This also validates any body registrations supplied by separate sample legs.
    let _catalog = builtin_catalog();
}

#[test]
fn filters_list_only_registered_manifests_in_index_order() {
    let manifests = [("z-document", DOCUMENT), ("a-tool", TOOL)];
    let empty = StarterCatalog::from_embedded(&manifests, &[]).expect("valid metadata");
    assert_eq!(empty.list(None, None).count(), 0);
    assert!(empty.get("z-document").is_none());
    assert!(empty.read("a-tool", None).is_none());

    let catalog = StarterCatalog::from_embedded(&manifests, &[TOOL_BODY, DOCUMENT_BODY])
        .expect("valid source");
    let slugs = |kind, uses| {
        catalog
            .list(kind, uses)
            .map(|manifest| manifest.slug.as_str())
            .collect::<Vec<_>>()
    };
    assert_eq!(slugs(None, None), ["z-document", "a-tool"]);
    assert_eq!(
        slugs(
            Some(StarterKind::Tool),
            Some(StarterCapability::ViewerStateOrg)
        ),
        ["a-tool"]
    );
    assert!(slugs(Some(StarterKind::Document), Some(StarterCapability::Bundle)).is_empty());
    assert!(catalog.get("org:a-tool").is_none());
    assert!(catalog.get("A-tool").is_none());
    let public_manifest =
        serde_json::to_value(catalog.get("a-tool").expect("tool").manifest()).expect("JSON");
    assert_eq!(public_manifest["source"], "builtin");
    assert_eq!(public_manifest["data"]["keys"], json!(["board.v1"]));
    assert_eq!(
        public_manifest["uses"],
        json!(["bundle", "viewer-state-org"])
    );
    assert!(public_manifest.get("preview").is_none());
    assert!(public_manifest.get("presentation").is_none());
}

#[test]
fn renders_card_input_from_manifest_and_local_presentation() {
    let mut raw: Value = serde_json::from_str(TOOL).expect("fixture JSON");
    raw["presentation"] = json!({
        "caption": "Track fixture items",
        "cover": "kanban",
        "example": { "topic": "Track items", "audience": "The team", "sources": "A synthetic list" }
    });
    let source = raw.to_string();
    let catalog =
        StarterCatalog::from_embedded(&[("a-tool", &source)], &[TOOL_BODY]).expect("valid source");
    let card = starter_card::StarterCard::from(catalog.get("a-tool").expect("registered tool"));
    assert_eq!(card.slug, "a-tool");
    assert_eq!(card.name, "Fixture tool");
    assert_eq!(card.kind.label(), "Internal tool");
    assert_eq!(card.summary, "Synthetic tool bundle");
    assert_eq!(card.caption, "Track fixture items");
    assert_eq!(card.replaces, ["A spreadsheet"]);
    assert_eq!(
        card.uses,
        [StarterCapability::Bundle, StarterCapability::ViewerStateOrg]
    );
    assert_eq!(card.cover.map(StarterCover::as_str), Some("kanban"));
    assert_eq!(card.example.expect("prompt example").topic, "Track items");
    assert_eq!(card.preview_href, "/starters/a-tool");
}

#[test]
fn reads_single_body_and_exact_bundle_inventory_and_files() {
    let catalog = StarterCatalog::from_embedded(
        &[("z-document", DOCUMENT), ("a-tool", TOOL)],
        &[DOCUMENT_BODY, TOOL_BODY],
    )
    .expect("valid source");
    let doc = catalog.get("z-document").expect("document");
    let expected_html = StarterFile {
        path: "index.html",
        content: SINGLE.content,
        content_type: "text/html; charset=utf-8",
    };
    assert_eq!(doc.entry_file(), expected_html);
    assert_eq!(doc.file("index.html"), Some(expected_html));
    assert_eq!(doc.read(None), Some(StarterRead::Body(expected_html)));
    assert_eq!(doc.read(Some("index.html")), None);

    assert_eq!(
        catalog.read("a-tool", None),
        Some(StarterRead::Bundle {
            entry: "a/start.html",
            files: [BUNDLE[2], BUNDLE[0], BUNDLE[1]]
                .map(|file| StarterFileInfo {
                    path: file.path,
                    bytes: file.content.len(),
                    entry: file.path == "a/start.html",
                })
                .to_vec(),
            bytes_total: BUNDLE.iter().map(|file| file.content.len()).sum(),
        }),
    );
    assert_eq!(
        catalog.get("a-tool").expect("tool").entry_file().path,
        "a/start.html"
    );
    assert_eq!(
        catalog.read("a-tool", Some("styles/theme.css")),
        Some(StarterRead::File(StarterFile {
            path: "styles/theme.css",
            content: BUNDLE[1].content,
            content_type: "text/css; charset=utf-8",
        })),
    );
    for rejected in [
        "manifest.json",
        "missing.html",
        "/index.html",
        "./index.html",
        "styles//theme.css",
        "styles/../index.html",
        "styles/%2e%2e/index.html",
        "styles\\theme.css",
    ] {
        assert_eq!(catalog.read("a-tool", Some(rejected)), None, "{rejected}");
    }
}

#[test]
fn rejects_invalid_manifests_even_without_a_registered_body() {
    let cases = [
        ("schema", json!(2), "unsupported manifest schema"),
        ("slug", json!("z-document"), "manifest slug does not match"),
        ("data", Value::Null, "tool requires data"),
        (
            "data",
            json!({"schema_version":0,"keys":["one"],"migrate":"v0"}),
            "positive schema version",
        ),
        (
            "data",
            json!({"schema_version":1,"keys":["one","one"],"migrate":"v0"}),
            "duplicate viewer-state key",
        ),
        (
            "data",
            json!({"schema_version":1,"keys":["a/b"],"migrate":"v0"}),
            "invalid viewer-state key",
        ),
        (
            "data",
            json!({"schema_version":1,"keys":[],"migrate":"v0"}),
            "1 to 16 state keys",
        ),
        (
            "data",
            json!({"schema_version":1,"keys":(0..17).map(|i| format!("key-{i}")).collect::<Vec<_>>(),"migrate":"v0"}),
            "1 to 16 state keys",
        ),
        ("uses", json!(["bundle", "bundle"]), "duplicate capability"),
        ("uses", json!(["invented-capability"]), "unknown variant"),
        ("kind", json!("widget"), "unknown variant"),
        ("source", json!("community"), "unknown variant"),
        (
            "license",
            json!({"spdx":"Unlicense","notice":"Example"}),
            "unknown variant",
        ),
        (
            "license",
            json!({"spdx":"MIT","notice":null}),
            "requires an attribution notice",
        ),
        (
            "license",
            json!({"spdx":"Apache-2.0","notice":" "}),
            "notice must be nonblank",
        ),
        (
            "preview",
            json!({"state":[{"scope":"viewer","key":"board.v1"}]}),
            "invalid or duplicate preview state key",
        ),
        (
            "preview",
            json!({"queries":[{"binding":"fixture","operation":"read","data":[]}]}),
            "invalid or duplicate preview query",
        ),
    ];
    for (field, value, expected) in cases {
        let mut manifest: Value = serde_json::from_str(TOOL).expect("fixture JSON");
        manifest[field] = value;
        let body = manifest.to_string();
        let error =
            StarterCatalog::from_embedded(&[("a-tool", &body)], &[]).expect_err("invalid metadata");
        assert!(error.to_string().contains(expected), "{field}: {error}");
    }
    let duplicate = StarterCatalog::from_embedded(&[("a-tool", TOOL), ("a-tool", TOOL)], &[])
        .expect_err("duplicate metadata");
    assert!(duplicate.to_string().contains("duplicate manifest slug"));
    let invalid_slug = TOOL.replace("a-tool", "a--tool");
    let error = StarterCatalog::from_embedded(&[("a--tool", &invalid_slug)], &[])
        .expect_err("invalid slug");
    assert!(error.to_string().contains("invalid built-in slug"));
}

#[test]
fn rejects_invalid_body_registrations() {
    const BAD_PATH: &[EmbeddedFile] = &[
        SINGLE,
        EmbeddedFile {
            path: "./extra.html",
            content: "",
        },
    ];
    const DUPLICATE: &[EmbeddedFile] = &[SINGLE, SINGLE];
    const PATH_CONFLICT: &[EmbeddedFile] = &[
        SINGLE,
        EmbeddedFile {
            path: "index.html/child.html",
            content: "",
        },
    ];
    for (entry, files, expected) in [
        ("index.html", BAD_PATH, "invalid publishable file path"),
        ("index.html", DUPLICATE, "duplicate publishable file path"),
        (
            "index.html",
            PATH_CONFLICT,
            "publishable file has a file as parent",
        ),
        (
            "./a/start.html",
            BUNDLE,
            "entry must name a registered HTML file",
        ),
        (
            "styles/theme.css",
            BUNDLE,
            "entry must name a registered HTML file",
        ),
        (
            "missing.html",
            BUNDLE,
            "entry must name a registered HTML file",
        ),
    ] {
        let registration = BodyRegistration {
            slug: "a-tool",
            body: StarterBody::Bundle { entry, files },
        };
        let error = StarterCatalog::from_embedded(&[("a-tool", TOOL)], &[registration])
            .expect_err("invalid registration");
        assert!(error.to_string().contains(expected), "{error}");
    }
    assert!(
        StarterCatalog::from_embedded(&[], &[DOCUMENT_BODY])
            .expect_err("unindexed body")
            .to_string()
            .contains("no indexed manifest")
    );
    assert!(
        StarterCatalog::from_embedded(&[("z-document", DOCUMENT)], &[DOCUMENT_BODY, DOCUMENT_BODY])
            .expect_err("duplicate body")
            .to_string()
            .contains("duplicate body registration")
    );
    assert!(
        StarterCatalog::from_embedded(
            &[("a-tool", TOOL)],
            &[BodyRegistration {
                slug: "a-tool",
                body: StarterBody::Single(SINGLE)
            }],
        )
        .expect_err("bundle metadata and body mismatch")
        .to_string()
        .contains("bundle capability")
    );
}

#[test]
fn vocabulary_round_trips_and_keeps_labels_with_descriptions() {
    for &capability in StarterCapability::ALL {
        let wire = capability.as_str();
        assert_eq!(StarterCapability::parse(wire), Some(capability));
        assert_eq!(serde_json::to_value(capability).expect("wire value"), wire);
        assert_eq!(
            serde_json::from_value::<StarterCapability>(json!(wire)).expect("capability"),
            capability
        );
        assert!(!capability.label().is_empty());
        assert!(!capability.description().is_empty());
    }
    assert_eq!(StarterCapability::parse("viewer-state"), None);
}

#[test]
fn attribution_validates_only_format_and_counts_prefix_bytes() {
    for value in ["unknown-9", "org:unknown-9", "community:123", "0", "a0-1b"] {
        assert_eq!(parse_attribution(value), Ok(value));
    }
    for value in [
        "",
        "a-",
        "-a",
        "a--b",
        "a_b",
        "a/b",
        "a.b",
        "A-b",
        "é",
        " a",
        "org:",
        "builtin:a",
        "Org:a",
        "a:b",
        "org:community:a",
    ] {
        assert_eq!(parse_attribution(value), Err(InvalidStarterAttribution));
    }
    for prefix in ["", "org:", "community:"] {
        let at_limit = format!("{prefix}{}", "a".repeat(64 - prefix.len()));
        assert!(parse_attribution(&at_limit).is_ok());
        assert!(parse_attribution(&(at_limit + "a")).is_err());
    }
    assert!(!valid_slug("org:unknown-9"));
}

#[test]
fn starters_prompt_snapshots_cover_all_ten_manifests() {
    let sample = |slug| BodyRegistration {
        slug,
        body: StarterBody::Single(SINGLE),
    };
    let bodies: Vec<_> = index::MANIFESTS
        .iter()
        .map(|(slug, _)| sample(slug))
        .collect();
    let catalog =
        StarterCatalog::from_embedded(index::MANIFESTS, &bodies).expect("prompt fixtures");
    macro_rules! snapshot {
        ($slug:literal) => {
            (
                $slug,
                include_str!(concat!(
                    "../../browser-tests/tests/fixtures/starters/prompts/",
                    $slug,
                    ".txt"
                )),
            )
        };
    }
    let expected = [
        snapshot!("decision-brief"),
        snapshot!("report-audit"),
        snapshot!("dashboard-snapshot"),
        snapshot!("quote-proposal"),
        snapshot!("guide-runbook"),
        snapshot!("story-themed-ereader"),
        snapshot!("kanban-tracker"),
        snapshot!("request-queue"),
        snapshot!("retro-board"),
        snapshot!("ops-dashboard"),
    ];
    assert_eq!(catalog.entries(None, None).count(), expected.len());
    for (slug, expected) in expected {
        let entry = catalog.get(slug).expect("indexed metadata");
        let example = &entry.presentation().expect("prompt example").example;
        let prompt = crate::render::portal::starters::prompt_template(entry.manifest())
            .replace("{{topic}}", &example.topic)
            .replace("{{audience}}", &example.audience)
            .replace("{{sources}}", &example.sources);
        assert_eq!(prompt, expected.trim_end(), "{slug}");
    }
}
