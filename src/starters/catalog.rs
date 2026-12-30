use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::artifacts::read::{SINGLE_BODY_CONTENT_TYPE, mime_for};

use super::{StarterCapability, StarterKind, StarterManifest, StarterPresentation, StarterPreview};

pub type EmbeddedManifest<'a> = (&'static str, &'a str);

#[derive(Clone, Copy, Debug)]
pub struct EmbeddedFile {
    pub path: &'static str,
    pub content: &'static str,
}

#[derive(Clone, Copy, Debug)]
pub enum StarterBody {
    Single(EmbeddedFile),
    Bundle {
        entry: &'static str,
        files: &'static [EmbeddedFile],
    },
}

#[derive(Clone, Copy, Debug)]
pub struct BodyRegistration {
    pub slug: &'static str,
    pub body: StarterBody,
}

#[derive(Debug, thiserror::Error)]
pub enum CatalogError {
    #[error("invalid JSON in starter {slug}: {source}")]
    ManifestJson {
        slug: &'static str,
        #[source]
        source: serde_json::Error,
    },
    #[error("invalid starter {slug}: {reason}")]
    Invalid {
        slug: &'static str,
        reason: &'static str,
    },
}

#[derive(Debug, Deserialize)]
struct Metadata {
    #[serde(flatten)]
    manifest: StarterManifest,
    presentation: Option<StarterPresentation>,
    #[serde(default)]
    preview: StarterPreview,
}

#[derive(Debug)]
pub struct StarterCatalog {
    entries: Vec<StarterEntry>,
}

#[derive(Debug)]
pub struct StarterEntry {
    metadata: Metadata,
    entry_file: StarterFile,
    files: BTreeMap<&'static str, StarterFile>,
    is_bundle: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StarterFile {
    pub path: &'static str,
    pub content: &'static str,
    pub content_type: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct StarterFileInfo {
    pub path: &'static str,
    pub bytes: usize,
    pub entry: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum StarterRead {
    Body(StarterFile),
    Bundle {
        entry: &'static str,
        files: Vec<StarterFileInfo>,
        bytes_total: usize,
    },
    File(StarterFile),
}

impl StarterCatalog {
    /// Validate every indexed manifest, then make only the registered entries available.
    pub fn from_embedded(
        manifests: &[EmbeddedManifest<'_>],
        registrations: &[BodyRegistration],
    ) -> Result<Self, CatalogError> {
        let mut bodies = BTreeMap::new();
        for registration in registrations {
            if bodies
                .insert(registration.slug, registration.body)
                .is_some()
            {
                return Err(invalid(registration.slug, "duplicate body registration"));
            }
        }
        let mut seen = BTreeSet::new();
        let mut entries = Vec::new();
        for &(slug, json) in manifests {
            let metadata: Metadata = serde_json::from_str(json)
                .map_err(|source| CatalogError::ManifestJson { slug, source })?;
            if metadata.manifest.slug != slug {
                return Err(invalid(slug, "manifest slug does not match its index"));
            }
            if !seen.insert(slug) {
                return Err(invalid(slug, "duplicate manifest slug"));
            }
            metadata
                .manifest
                .validate()
                .and_then(|()| metadata.preview.validate(&metadata.manifest))
                .map_err(|reason| invalid(slug, reason))?;
            if let Some(body) = bodies.remove(slug) {
                entries.push(StarterEntry::new(slug, metadata, body)?);
            }
        }
        if let Some((&slug, _)) = bodies.first_key_value() {
            return Err(invalid(slug, "registered body has no indexed manifest"));
        }
        Ok(Self { entries })
    }

    /// Manifest index order is stable even if separate body registration lists are combined.
    pub fn entries(
        &self,
        kind: Option<StarterKind>,
        uses: Option<StarterCapability>,
    ) -> impl Iterator<Item = &StarterEntry> {
        self.entries.iter().filter(move |entry| {
            let manifest = entry.manifest();
            kind.is_none_or(|kind| manifest.kind == kind)
                && uses.is_none_or(|capability| manifest.uses.contains(&capability))
        })
    }

    pub fn list(
        &self,
        kind: Option<StarterKind>,
        uses: Option<StarterCapability>,
    ) -> impl Iterator<Item = &StarterManifest> {
        self.entries(kind, uses).map(StarterEntry::manifest)
    }

    pub fn get(&self, slug: &str) -> Option<&StarterEntry> {
        self.entries
            .iter()
            .find(|entry| entry.manifest().slug == slug)
    }

    pub fn read(&self, slug: &str, path: Option<&str>) -> Option<StarterRead> {
        self.get(slug)?.read(path)
    }
}

impl StarterEntry {
    fn new(
        slug: &'static str,
        metadata: Metadata,
        body: StarterBody,
    ) -> Result<Self, CatalogError> {
        let (entry, sources, is_bundle) = match &body {
            StarterBody::Single(file) => (file.path, std::slice::from_ref(file), false),
            StarterBody::Bundle { entry, files } => (*entry, *files, true),
        };
        let mut files = BTreeMap::new();
        for source in sources {
            let path = source.path;
            if !canonical_file_path(path) || path == "manifest.json" {
                return Err(invalid(slug, "invalid publishable file path"));
            }
            let file = StarterFile {
                path,
                content: source.content,
                content_type: mime_for(path),
            };
            if files.insert(path, file).is_some() {
                return Err(invalid(slug, "duplicate publishable file path"));
            }
        }
        for path in files.keys() {
            if path
                .match_indices('/')
                .any(|(index, _)| files.contains_key(&path[..index]))
            {
                return Err(invalid(slug, "publishable file has a file as parent"));
            }
        }
        let entry_file = files
            .get(entry)
            .copied()
            .filter(|file| file.content_type == SINGLE_BODY_CONTENT_TYPE)
            .ok_or_else(|| invalid(slug, "entry must name a registered HTML file"))?;
        if metadata.manifest.uses.contains(&StarterCapability::Bundle) != is_bundle {
            return Err(invalid(
                slug,
                "bundle capability must match the registered body",
            ));
        }
        Ok(Self {
            metadata,
            entry_file,
            files,
            is_bundle,
        })
    }

    pub fn manifest(&self) -> &StarterManifest {
        &self.metadata.manifest
    }

    pub fn presentation(&self) -> Option<&StarterPresentation> {
        self.metadata.presentation.as_ref()
    }

    pub fn preview(&self) -> &StarterPreview {
        &self.metadata.preview
    }

    pub fn is_bundle(&self) -> bool {
        self.is_bundle
    }

    pub fn entry_file(&self) -> StarterFile {
        self.entry_file
    }

    /// Exact allowlist lookup for preview delivery, including a single-file entry.
    pub fn file(&self, path: &str) -> Option<StarterFile> {
        self.files.get(path).copied()
    }

    /// Read a single-file starter at its root, or a bundle inventory or file.
    pub fn read(&self, path: Option<&str>) -> Option<StarterRead> {
        match (self.is_bundle, path) {
            (false, None) => Some(StarterRead::Body(self.entry_file)),
            (false, Some(_)) => None,
            (true, Some(path)) => self.file(path).map(StarterRead::File),
            (true, None) => {
                let entry = self.entry_file.path;
                let files: Vec<_> = self
                    .files
                    .values()
                    .map(|file| StarterFileInfo {
                        path: file.path,
                        bytes: file.content.len(),
                        entry: file.path == entry,
                    })
                    .collect();
                let bytes_total = files.iter().map(|file| file.bytes).sum();
                Some(StarterRead::Bundle {
                    entry,
                    files,
                    bytes_total,
                })
            }
        }
    }
}

/// Embedded package paths use URL-unreserved ASCII segments, with no normalization.
pub fn canonical_file_path(path: &str) -> bool {
    path.split('/').all(|segment| {
        !matches!(segment, "" | "." | "..")
            && segment
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"-._~".contains(&byte))
    })
}

fn invalid(slug: &'static str, reason: &'static str) -> CatalogError {
    CatalogError::Invalid { slug, reason }
}
