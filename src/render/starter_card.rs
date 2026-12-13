//! Starter cards for pages extending the shared workspace shell.

use crate::starters::{StarterCapability, StarterCover, StarterEntry, StarterExample, StarterKind};

pub struct StarterCard<'a> {
    pub slug: &'a str,
    pub name: &'a str,
    pub kind: StarterKind,
    pub summary: &'a str,
    pub caption: &'a str,
    pub replaces: &'a [String],
    pub uses: &'a [StarterCapability],
    pub cover: Option<StarterCover>,
    pub example: Option<&'a StarterExample>,
    pub preview_href: String,
}

impl<'a> From<&'a StarterEntry> for StarterCard<'a> {
    fn from(entry: &'a StarterEntry) -> Self {
        let manifest = entry.manifest();
        let presentation = entry.presentation();
        Self {
            slug: &manifest.slug,
            name: &manifest.name,
            kind: manifest.kind,
            summary: &manifest.summary,
            caption: presentation.map_or(&manifest.summary, |view| view.caption.as_str()),
            replaces: &manifest.replaces,
            uses: &manifest.uses,
            cover: presentation.map(|view| view.cover),
            example: presentation.map(|view| &view.example),
            preview_href: format!("/starters/{}", manifest.slug),
        }
    }
}
