use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::model::state::valid_key;

use super::{StarterCapability, valid_slug};

pub const MANIFEST_SCHEMA: u32 = 1;
pub const MAX_STARTER_STATE_KEYS: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StarterKind {
    Document,
    Tool,
}

impl StarterKind {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "document" => Some(Self::Document),
            "tool" => Some(Self::Tool),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Document => "document",
            Self::Tool => "tool",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Document => "Document",
            Self::Tool => "Internal tool",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StarterSource {
    Builtin,
}

/// SPDX identifiers accepted for Phase A redistributable samples.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StarterSpdx {
    #[serde(rename = "Apache-2.0")]
    Apache20,
    #[serde(rename = "MIT")]
    Mit,
    #[serde(rename = "BSD-2-Clause")]
    Bsd2Clause,
    #[serde(rename = "BSD-3-Clause")]
    Bsd3Clause,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StarterLicense {
    pub spdx: StarterSpdx,
    pub notice: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StarterToolData {
    pub schema_version: u32,
    pub keys: Vec<String>,
    pub migrate: String,
}

/// The manifest returned to discovery callers. Browser presentation and preview fixtures
/// are stored alongside it and are omitted from this projection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StarterManifest {
    pub schema: u32,
    pub slug: String,
    pub name: String,
    pub kind: StarterKind,
    pub summary: String,
    #[serde(default)]
    pub replaces: Vec<String>,
    pub uses: Vec<StarterCapability>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<StarterToolData>,
    pub guidance: String,
    pub source: StarterSource,
    pub license: StarterLicense,
}

impl StarterManifest {
    pub(super) fn validate(&self) -> Result<(), &'static str> {
        if self.schema != MANIFEST_SCHEMA {
            return Err("unsupported manifest schema");
        }
        if !valid_slug(&self.slug) {
            return Err("invalid built-in slug");
        }
        if [&self.name, &self.summary, &self.guidance]
            .into_iter()
            .chain(&self.replaces)
            .any(|text| text.trim().is_empty())
        {
            return Err("name, summary, guidance and replacement labels must be nonblank");
        }
        if self.uses.iter().collect::<BTreeSet<_>>().len() != self.uses.len() {
            return Err("duplicate capability");
        }
        if self.kind == StarterKind::Tool && self.data.is_none() {
            return Err("tool requires data");
        }
        if let Some(data) = &self.data {
            data.validate()?;
        }
        match self.license.notice.as_deref() {
            Some(notice) if notice.trim().is_empty() => Err("license notice must be nonblank"),
            None if self.license.spdx != StarterSpdx::Apache20 => {
                Err("license requires an attribution notice")
            }
            _ => Ok(()),
        }
    }
}

impl StarterToolData {
    fn validate(&self) -> Result<(), &'static str> {
        if self.schema_version == 0 || self.migrate.trim().is_empty() {
            return Err("tool data requires a positive schema version and migration guidance");
        }
        if !(1..=MAX_STARTER_STATE_KEYS).contains(&self.keys.len()) {
            return Err("tool data must declare 1 to 16 state keys");
        }
        if self.keys.iter().any(|key| !valid_key(key)) {
            return Err("invalid viewer-state key");
        }
        if self.keys.iter().collect::<BTreeSet<_>>().len() != self.keys.len() {
            return Err("duplicate viewer-state key");
        }
        Ok(())
    }
}
