//! The Phase A starter catalog. Discovery and preview callers share one validated source.

mod capability;
mod catalog;
mod manifest;
mod presentation;
mod slug;

#[path = "../../starters/index.rs"]
mod index;

#[cfg(test)]
mod tests;

use std::sync::LazyLock;

pub use capability::StarterCapability;
pub use catalog::{
    BodyRegistration, CatalogError, EmbeddedFile, EmbeddedManifest, StarterBody, StarterCatalog,
    StarterEntry, StarterFile, StarterFileInfo, StarterRead, canonical_file_path,
};
pub use manifest::{
    MANIFEST_SCHEMA, MAX_STARTER_STATE_KEYS, StarterKind, StarterLicense, StarterManifest,
    StarterSource, StarterSpdx, StarterToolData,
};
pub use presentation::{
    StarterCover, StarterExample, StarterPresentation, StarterPreview, StarterQueryFixture,
    StarterStateFixture, StarterTeammateFixture,
};
pub use slug::{InvalidStarterAttribution, MAX_SLUG_BYTES, parse_attribution, valid_slug};

static BUILTIN: LazyLock<StarterCatalog> = LazyLock::new(|| {
    index::load().expect("checked-in starter catalog must pass its validation test")
});

pub fn builtin_catalog() -> &'static StarterCatalog {
    &BUILTIN
}
