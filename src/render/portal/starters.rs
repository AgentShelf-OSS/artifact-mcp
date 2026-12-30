//! Trusted library chrome for the embedded starter catalog and its sample stage.

use std::collections::BTreeMap;
use std::fmt::Write;

use serde_json::Value;

use crate::{
    render::{
        starter_card::StarterCard,
        view_models::{StarterNavigation, StarterSampleView},
        workspace::{WorkspaceSection, WorkspaceShell},
    },
    starters::{StarterCapability, StarterCover, StarterEntry, StarterManifest, builtin_catalog},
};

use super::{AppConfig, AppError, Template, TrustedStatic, renderer};

const STYLE: TrustedStatic = TrustedStatic::new(include_str!("../../../assets/starters.css"));
const PROMPT_SCRIPT: TrustedStatic =
    TrustedStatic::new(include_str!("../../../assets/starters-prompt.js"));
const CATALOG_SCRIPT: TrustedStatic =
    TrustedStatic::new(include_str!("../../../assets/starters-catalog.js"));
const RUNTIME_SCRIPT: TrustedStatic =
    TrustedStatic::new(include_str!("../../../assets/starters-runtime.js"));
const SAMPLE_SCRIPT: TrustedStatic =
    TrustedStatic::new(include_str!("../../../assets/starters-preview.js"));

struct FolderLink<'a> {
    name: &'a str,
    org: &'a str,
    href: String,
}

fn workspace<'a>(
    config: &'a AppConfig,
    site_host: &'a str,
    nav: &'a StarterNavigation,
) -> WorkspaceShell<'a> {
    WorkspaceShell::new(
        site_host,
        &config.app_name,
        &config.app_brand,
        &nav.viewer,
        WorkspaceSection::Starters,
        nav.organization_color.as_deref(),
        nav.account,
    )
}

fn folder_links(nav: &StarterNavigation) -> Vec<FolderLink<'_>> {
    nav.folders
        .iter()
        .map(|folder| {
            let query = url::form_urlencoded::Serializer::new(String::new())
                .append_pair("org", &folder.org)
                .append_pair("collection", &folder.id)
                .finish();
            FolderLink {
                name: &folder.name,
                org: &folder.org,
                href: format!("/?{query}"),
            }
        })
        .collect()
}

struct Card<'a> {
    card: StarterCard<'a>,
    cover: Option<Cover<'a>>,
    prompt: String,
}

impl<'a> Card<'a> {
    fn new(entry: &'a StarterEntry) -> Self {
        let card = StarterCard::from(entry);
        Self {
            cover: card.cover.map(|variant| Cover::new(variant, entry)),
            prompt: prompt_template(entry.manifest()),
            card,
        }
    }
}

struct Cover<'a> {
    variant: StarterCover,
    lanes: Vec<CoverLane<'a>>,
    rows: Vec<CoverRow<'a>>,
}

struct CoverLane<'a> {
    label: &'static str,
    titles: Vec<&'a str>,
}

struct CoverRow<'a> {
    name: &'a str,
    status: &'a str,
    uptime: Option<f64>,
}

impl<'a> Cover<'a> {
    fn new(variant: StarterCover, entry: &'a StarterEntry) -> Self {
        let mut cover = Self {
            variant,
            lanes: Vec::new(),
            rows: Vec::new(),
        };
        match variant {
            StarterCover::Kanban => {
                cover.lanes = cover_lanes(entry, "stage", ["Backlog", "Doing", "Done"]);
            }
            StarterCover::Retro => {
                cover.lanes = cover_lanes(entry, "lane", ["Went well", "Improve", "Action"]);
            }
            StarterCover::Queue => {
                cover.rows = cover_state_items(entry)
                    .iter()
                    .filter_map(|item| {
                        Some(CoverRow {
                            name: item.get("title")?.as_str()?,
                            status: item.get("status")?.as_str()?,
                            uptime: None,
                        })
                    })
                    .take(3)
                    .collect();
            }
            StarterCover::Ops => {
                cover.rows = entry
                    .preview()
                    .queries
                    .iter()
                    .filter_map(|query| query.data.get("rows")?.as_array())
                    .flatten()
                    .filter_map(|row| {
                        Some(CoverRow {
                            name: row.get("name")?.as_str()?,
                            status: row.get("status")?.as_str()?,
                            uptime: row.get("uptime_percent").and_then(Value::as_f64),
                        })
                    })
                    .take(3)
                    .collect();
            }
            StarterCover::Brief
            | StarterCover::Report
            | StarterCover::Snapshot
            | StarterCover::Proposal
            | StarterCover::Runbook
            | StarterCover::Reader => {}
        }
        cover
    }
}

fn cover_state_items(entry: &StarterEntry) -> &[Value] {
    entry
        .preview()
        .state
        .iter()
        .find_map(|state| state.initial.as_ref()?.get("items")?.as_array())
        .map_or(&[], Vec::as_slice)
}

fn cover_lanes<'a>(
    entry: &'a StarterEntry,
    field: &str,
    labels: [&'static str; 3],
) -> Vec<CoverLane<'a>> {
    let items = cover_state_items(entry);
    labels
        .into_iter()
        .map(|label| CoverLane {
            label,
            titles: items
                .iter()
                .filter(|item| item.get(field).and_then(Value::as_str) == Some(label))
                .filter_map(|item| item.get("title")?.as_str())
                .take(2)
                .collect(),
        })
        .collect()
}

#[derive(Template)]
#[template(path = "starters-catalog.html")]
struct CatalogTemplate<'a> {
    workspace: WorkspaceShell<'a>,
    folders: Vec<FolderLink<'a>>,
    cards: Vec<Card<'static>>,
    features: BTreeMap<StarterCapability, usize>,
    documents: usize,
    tools: usize,
    total: usize,
}

#[derive(Template)]
#[template(path = "starters-sample.html")]
struct SampleTemplate<'a> {
    workspace: WorkspaceShell<'a>,
    folders: Vec<FolderLink<'a>>,
    card: StarterCard<'a>,
    prompt: String,
    frame_src: &'a str,
    fixture: String,
    teammate: bool,
    reminders: bool,
    csv: bool,
}

pub(crate) fn render_catalog(
    config: &AppConfig,
    nav: &StarterNavigation,
) -> Result<String, AppError> {
    let site_host = renderer::site_host(&config.public_base_url);
    let cards: Vec<_> = builtin_catalog()
        .entries(None, None)
        .map(Card::new)
        .collect();
    let mut features = BTreeMap::new();
    for feature in cards.iter().flat_map(|entry| entry.card.uses) {
        *features.entry(*feature).or_insert(0) += 1;
    }
    let tools = cards
        .iter()
        .filter(|entry| entry.card.kind == crate::starters::StarterKind::Tool)
        .count();
    let total = cards.len();
    renderer::render(&CatalogTemplate {
        workspace: workspace(config, &site_host, nav),
        folders: folder_links(nav),
        cards,
        features,
        documents: total - tools,
        tools,
        total,
    })
}

pub(crate) fn render_sample(
    config: &AppConfig,
    view: &StarterSampleView<'_>,
) -> Result<String, AppError> {
    let site_host = renderer::site_host(&config.public_base_url);
    let fixture = view.entry.preview();
    let uses = &view.entry.manifest().uses;
    renderer::render(&SampleTemplate {
        workspace: workspace(config, &site_host, &view.navigation),
        folders: folder_links(&view.navigation),
        card: StarterCard::from(view.entry),
        prompt: prompt_template(view.entry.manifest()),
        frame_src: &view.frame_src,
        fixture: serde_json::to_string(fixture)
            .map_err(|err| crate::error::internal("encode starter fixtures", err))?,
        teammate: fixture.teammate.is_some(),
        reminders: uses.contains(&StarterCapability::Reminders),
        csv: uses.contains(&StarterCapability::CsvExport)
            && uses.contains(&StarterCapability::DownloadBridge),
    })
}

/// Only the three named fields are substituted by the prompt editor.
pub(crate) fn prompt_template(manifest: &StarterManifest) -> String {
    let mut prompt = format!(
        "Build an Artifact MCP artifact using the {} starter for “{{{{topic}}}}”.\n\nAudience: {{{{audience}}}}\nSources: {{{{sources}}}}\n\n{}\n{}",
        manifest.slug, manifest.summary, manifest.guidance
    );
    if !manifest.uses.is_empty() {
        prompt.push_str("\n\nFeatures to preserve:");
        for feature in &manifest.uses {
            let _ = write!(prompt, "\n- {}: {}", feature.label(), feature.description());
        }
    }
    if let Some(data) = &manifest.data {
        let _ = write!(
            prompt,
            "\n\nStore records in org state using {} with {{v: {}, items: [...]}} and stable item IDs. Use if_revision on every write, including revision 0 for the first edit. On conflict, re-read, recheck workflow rules, merge only the intended edit and retry at most three times. Require a signed-in viewer for shared edits. Preserve older values until they can be migrated. {}",
            data.keys.join(", "),
            data.schema_version,
            data.migrate
        );
    }
    let _ = write!(
        prompt,
        "\n\nUse the modern publish tool with starter set to \"{}\" when publishing is approved. Check the result at phone widths and with a keyboard. Verify the supplied facts and identify missing inputs. Show me the result before publishing or creating any public link.",
        manifest.slug
    );
    prompt
}
