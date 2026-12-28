use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::model::state::{StateScope, valid_key};

use super::{StarterCapability, StarterManifest};

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StarterPresentation {
    pub caption: String,
    pub cover: StarterCover,
    pub example: StarterExample,
}

/// Local cover variant. Renderers choose their own markup for these identifiers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StarterCover {
    Brief,
    Report,
    Snapshot,
    Proposal,
    Runbook,
    Reader,
    Kanban,
    Queue,
    Retro,
    Ops,
}

impl StarterCover {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Brief => "brief",
            Self::Report => "report",
            Self::Snapshot => "snapshot",
            Self::Proposal => "proposal",
            Self::Runbook => "runbook",
            Self::Reader => "reader",
            Self::Kanban => "kanban",
            Self::Queue => "queue",
            Self::Retro => "retro",
            Self::Ops => "ops",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StarterExample {
    pub topic: String,
    pub audience: String,
    pub sources: String,
}

/// Synthetic fixtures for one isolated preview session.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StarterPreview {
    #[serde(default)]
    pub state: Vec<StarterStateFixture>,
    #[serde(default)]
    pub queries: Vec<StarterQueryFixture>,
    #[serde(default)]
    pub teammate: Option<StarterTeammateFixture>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StarterStateFixture {
    pub scope: StateScope,
    pub key: String,
    pub initial: Option<Value>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StarterQueryFixture {
    pub binding: String,
    pub operation: String,
    pub data: Value,
}

/// Patch one existing org-scope item in preview memory by stable ID.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StarterTeammateFixture {
    pub key: String,
    pub item_id: String,
    pub patch: Map<String, Value>,
}

impl StarterPreview {
    pub(super) fn validate(&self, manifest: &StarterManifest) -> Result<(), &'static str> {
        let mut state_keys = BTreeSet::new();
        for state in &self.state {
            let capability = match state.scope {
                StateScope::Org => StarterCapability::ViewerStateOrg,
                StateScope::Viewer => StarterCapability::ViewerStateViewer,
            };
            if !valid_key(&state.key)
                || !manifest.uses.contains(&capability)
                || manifest
                    .data
                    .as_ref()
                    .is_some_and(|data| !data.keys.contains(&state.key))
                || !state_keys.insert((state.scope.as_str(), state.key.as_str()))
            {
                return Err("invalid or duplicate preview state key");
            }
        }
        let mut queries = BTreeSet::new();
        for query in &self.queries {
            if !manifest.uses.contains(&StarterCapability::DataBindings)
                || !valid_key(&query.binding)
                || !valid_key(&query.operation)
                || !queries.insert((&query.binding, &query.operation))
            {
                return Err("invalid or duplicate preview query");
            }
        }
        if let Some(teammate) = &self.teammate
            && (!state_keys.contains(&("org", teammate.key.as_str()))
                || teammate.item_id.trim().is_empty()
                || teammate.patch.is_empty()
                || teammate.patch.contains_key("id"))
        {
            return Err("invalid preview teammate change");
        }
        Ok(())
    }
}
