//! Explicit allowlist compiled into the server. Index order is presentation order.

#[path = "documents.rs"]
mod documents;
#[path = "tools.rs"]
mod tools;

use super::{CatalogError, EmbeddedManifest, StarterCatalog};

pub(super) const MANIFESTS: &[EmbeddedManifest<'static>] = &[
    (
        "decision-brief",
        include_str!("decision-brief/manifest.json"),
    ),
    ("report-audit", include_str!("report-audit/manifest.json")),
    (
        "dashboard-snapshot",
        include_str!("dashboard-snapshot/manifest.json"),
    ),
    (
        "quote-proposal",
        include_str!("quote-proposal/manifest.json"),
    ),
    ("guide-runbook", include_str!("guide-runbook/manifest.json")),
    (
        "story-themed-ereader",
        include_str!("story-themed-ereader/manifest.json"),
    ),
    (
        "kanban-tracker",
        include_str!("kanban-tracker/manifest.json"),
    ),
    ("request-queue", include_str!("request-queue/manifest.json")),
    ("retro-board", include_str!("retro-board/manifest.json")),
    ("ops-dashboard", include_str!("ops-dashboard/manifest.json")),
];

pub(super) fn load() -> Result<StarterCatalog, CatalogError> {
    let bodies = [documents::BODIES, tools::BODIES].concat();
    StarterCatalog::from_embedded(MANIFESTS, &bodies)
}
