use serde::{Deserialize, Serialize};

// Define each wire name, UI label and prompt description together.
macro_rules! capabilities {
    ($( $variant:ident => ($name:literal, $label:literal, $description:literal) ),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
        pub enum StarterCapability {
            $(#[serde(rename = $name)] $variant),+
        }

        impl StarterCapability {
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            pub fn parse(name: &str) -> Option<Self> {
                match name {
                    $($name => Some(Self::$variant),)+
                    _ => None,
                }
            }

            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $name),+
                }
            }

            pub const fn label(self) -> &'static str {
                match self {
                    $(Self::$variant => $label),+
                }
            }

            pub const fn description(self) -> &'static str {
                match self {
                    $(Self::$variant => $description),+
                }
            }
        }
    };
}

capabilities! {
    Bundle => ("bundle", "Bundle", "Publish explicitly listed files with an HTML entry."),
    ViewerStateOrg => ("viewer-state-org", "Shared viewer state", "Store shared records through the viewer shell for signed-in viewers who can open the artifact."),
    ViewerStateViewer => ("viewer-state-viewer", "Personal viewer state", "Keep private progress or preferences in viewer-scope state through the viewer shell."),
    DownloadBridge => ("download-bridge", "Download bridge", "Request a local CSV download through the viewer. The viewer asks for confirmation before saving."),
    FeedbackAnchors => ("feedback-anchors", "Anchored feedback", "Keep stable section IDs for comments anchored in the signed-in viewer."),
    Listen => ("listen", "Listen", "Use semantic headings and text blocks that the viewer can read aloud."),
    Shares => ("shares", "Share links", "Use share links for read-only access to the published content."),
    RevisionsInPlace => ("revisions-in-place", "Revisions in place", "Republish with the same artifact_key to retain the URL and create a revision when the body changes."),
    SameDocumentLinks => ("same-document-links", "Section links", "Use fragment links to navigate stable sections of the same HTML document."),
    Audio => ("audio", "Audio", "Include artifact-owned audio and accessible playback controls."),
    Canvas => ("canvas", "Canvas", "Draw with the browser canvas and provide text alternatives for the drawing."),
    ClientSideOnly => ("client-side-only", "Client-side only", "Keep data and computation in the artifact with no external requests."),
    ArtifactData => ("artifact-data", "Producer snapshots", "Publish snapshots using set_artifact_data and read them through a viewer binding."),
    DataBindings => ("data-bindings", "Data bindings", "Query named operations on a configured source through the signed-in viewer shell."),
    Reminders => ("reminders", "Web Push reminders", "Schedule Web Push for opted-in viewers through the viewer shell. An artifact can have up to 16 armed reminders."),
    Events => ("events", "Data events", "Subscribe to named event streams in the viewer. Appending events requires a publisher."),
    ViewerIdentity => ("viewer-identity", "Viewer identity", "Use the opaque viewer handle for attribution. The handle grants no extra access."),
    CsvExport => ("csv-export", "CSV export", "Export user-facing columns as CSV and omit private viewer handles and credentials."),
}
