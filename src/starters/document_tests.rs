use crate::starters::{StarterCapability, StarterKind, StarterRead, StarterSpdx, builtin_catalog};

#[test]
fn all_six_documents_load_as_exact_standalone_html() {
    let catalog = builtin_catalog();
    let expected = [
        (
            "decision-brief",
            include_str!("../../starters/decision-brief/index.html"),
        ),
        (
            "report-audit",
            include_str!("../../starters/report-audit/index.html"),
        ),
        (
            "dashboard-snapshot",
            include_str!("../../starters/dashboard-snapshot/index.html"),
        ),
        (
            "quote-proposal",
            include_str!("../../starters/quote-proposal/index.html"),
        ),
        (
            "guide-runbook",
            include_str!("../../starters/guide-runbook/index.html"),
        ),
        (
            "story-themed-ereader",
            include_str!("../../starters/story-themed-ereader/index.html"),
        ),
    ];
    let entries = catalog.entries(Some(StarterKind::Document), None);
    assert_eq!(
        entries
            .map(|entry| entry.manifest().slug.as_str())
            .collect::<Vec<_>>(),
        expected.map(|(slug, _)| slug)
    );
    for (slug, html) in expected {
        let manifest = catalog.get(slug).expect(slug).manifest();
        assert_eq!(manifest.schema, 1);
        assert_eq!(manifest.license.spdx, StarterSpdx::Apache20);
        assert!(manifest.license.notice.is_some(), "{slug}");
        assert!(
            !manifest.uses.contains(&StarterCapability::CsvExport),
            "{slug}"
        );
        assert!(
            !manifest.uses.contains(&StarterCapability::DownloadBridge),
            "{slug}"
        );
        let Some(StarterRead::Body(file)) = catalog.read(slug, None) else {
            panic!("{slug} must resolve to a standalone body");
        };
        assert_eq!(file.path, "index.html", "{slug}");
        assert_eq!(file.content, html, "{slug}");
    }
}
