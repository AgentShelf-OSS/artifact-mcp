use std::collections::BTreeSet;

use super::*;

const TOOLS: [(&str, &str, u32); 4] = [
    ("kanban-tracker", "board", 2),
    ("request-queue", "requests", 1),
    ("retro-board", "retro", 1),
    ("ops-dashboard", "notes", 1),
];

#[test]
fn embedded_tool_bodies_use_the_canonical_state_client_and_declare_csv() {
    let catalog = builtin_catalog();
    let expected: BTreeSet<_> = TOOLS.iter().map(|(slug, _, _)| *slug).collect();
    for capability in [
        StarterCapability::DownloadBridge,
        StarterCapability::CsvExport,
    ] {
        assert_eq!(
            catalog
                .list(None, Some(capability))
                .map(|manifest| manifest.slug.as_str())
                .collect::<BTreeSet<_>>(),
            expected
        );
    }
    for (slug, key, version) in TOOLS {
        let entry = catalog.get(slug).expect(slug);
        let data = entry.manifest().data.as_ref().expect("tool data");
        assert_eq!(data.keys, [key], "{slug}");
        assert_eq!(data.schema_version, version, "{slug}");
        let file = entry.entry_file();
        assert_eq!(file.content_type, "text/html; charset=utf-8");
        let source = file
            .content
            .split_once("<script data-starter-state-client>\n")
            .expect("inline state client")
            .1;
        let (script, rest) = source.split_once("</script>").expect("closed script");
        assert_eq!(
            script,
            include_str!("../../starters/state-client.js"),
            "{slug}"
        );
        assert!(!rest.contains("data-starter-state-client"), "{slug}");
        assert!(rest.contains("download:csv"), "{slug}");
        assert!(rest.contains(&format!("KEY = \"{key}\", VERSION = {version}")));
    }
}
