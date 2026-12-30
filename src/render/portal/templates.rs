use super::*;
use crate::render::workspace::WorkspaceShell;

#[derive(Clone, Copy)]
pub(super) struct Icons {
    pub(super) search: TrustedStatic,
    pub(super) bell: TrustedStatic,
    pub(super) download: TrustedStatic,
    pub(super) heart: TrustedStatic,
    pub(super) up: TrustedStatic,
    pub(super) down: TrustedStatic,
    pub(super) back: TrustedStatic,
    pub(super) forward: TrustedStatic,
    pub(super) close: TrustedStatic,
    pub(super) info: TrustedStatic,
    pub(super) history: TrustedStatic,
    pub(super) folder: TrustedStatic,
    pub(super) listen: TrustedStatic,
    pub(super) settings: TrustedStatic,
    pub(super) devices: TrustedStatic,
    pub(super) code: TrustedStatic,
    pub(super) move_org: TrustedStatic,
    pub(super) trash: TrustedStatic,
    pub(super) eye_off: TrustedStatic,
    pub(super) archive: TrustedStatic,
    pub(super) tidy: TrustedStatic,
    pub(super) comment: TrustedStatic,
    pub(super) share: TrustedStatic,
    pub(super) more: TrustedStatic,
}

pub(super) const ICONS: Icons = Icons {
    search: TrustedStatic::new(
        r#"<svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="11" cy="11" r="7"></circle><path d="m20 20-3.8-3.8"></path></svg>"#,
    ),
    bell: TrustedStatic::new(
        r#"<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M18 8a6 6 0 0 0-12 0c0 7-3 7-3 9h18c0-2-3-2-3-9"></path><path d="M10 21h4"></path></svg>"#,
    ),
    download: TrustedStatic::new(
        r#"<svg viewBox="0 0 24 24" aria-hidden="true"><path d="m6 9 6 6 6-6"/></svg>"#,
    ),
    heart: TrustedStatic::new(
        r#"<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M20.8 4.6a5.5 5.5 0 0 0-7.8 0L12 5.7l-1.1-1.1a5.5 5.5 0 0 0-7.8 7.8l1.1 1.1L12 21l7.8-7.5 1.1-1.1a5.5 5.5 0 0 0-.1-7.8Z"></path></svg>"#,
    ),
    up: TrustedStatic::new(
        r#"<svg viewBox="0 0 24 24" aria-hidden="true"><path d="m7 11 5-6 5 6"></path><path d="M12 5v14"></path></svg>"#,
    ),
    down: TrustedStatic::new(
        r#"<svg viewBox="0 0 24 24" aria-hidden="true"><path d="m7 13 5 6 5-6"></path><path d="M12 5v14"></path></svg>"#,
    ),
    back: TrustedStatic::new(
        r#"<svg viewBox="0 0 24 24" aria-hidden="true"><path d="m15 18-6-6 6-6"></path></svg>"#,
    ),
    forward: TrustedStatic::new(
        r#"<svg viewBox="0 0 24 24" aria-hidden="true"><path d="m9 18 6-6-6-6"></path></svg>"#,
    ),
    close: TrustedStatic::new(
        r#"<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M6 6l12 12M6 18 18 6"/></svg>"#,
    ),
    info: TrustedStatic::new(
        r#"<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0ZM12 11v5m0-9v.5"/></svg>"#,
    ),
    history: TrustedStatic::new(
        r#"<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M3 4v6h6M3 10a9 9 0 1 1 1 7m8-10v5l3 2"/></svg>"#,
    ),
    folder: TrustedStatic::new(
        r#"<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M3 6q0-2 2-2h5l2 3h7q2 0 2 2v9q0 2-2 2H5q-2 0-2-2Z"/></svg>"#,
    ),
    listen: TrustedStatic::new(
        r#"<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M3 16v-4a9 9 0 0 1 18 0v4M3 13h5v8H5q-2 0-2-2Zm18 0h-5v8h3q2 0 2-2Z"/></svg>"#,
    ),
    settings: TrustedStatic::new(
        r#"<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4 6h6m4 0h6M4 18h9m4 0h3M4 12h2m4 0h10M10 4h4v4h-4zM6 10h4v4H6zM13 16h4v4h-4z"/></svg>"#,
    ),
    devices: TrustedStatic::new(
        r#"<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M7 2h10q2 0 2 2v16q0 2-2 2H7q-2 0-2-2V4q0-2 2-2ZM10 19h4"/></svg>"#,
    ),
    code: TrustedStatic::new(
        r#"<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M7 6l-5 6 5 6m10-12 5 6-5 6M14 3l-4 18"/></svg>"#,
    ),
    move_org: TrustedStatic::new(
        r#"<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M3 12h18l-6-6m6 6-6 6"/></svg>"#,
    ),
    trash: TrustedStatic::new(
        r#"<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M3 6h18M9 6V3h6v3M5 6l1 15h12l1-15M10 10v7m4-7v7"/></svg>"#,
    ),
    eye_off: TrustedStatic::new(
        r#"<svg viewBox="0 0 24 24" aria-hidden="true"><path d="m3 3 18 18M9 5Q17 3 22 12l-3 4M6 7l-4 5q6 10 14 6M10 10q-2 4 4 4"/></svg>"#,
    ),
    archive: TrustedStatic::new(
        r#"<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M3 4h18v5H3ZM5 9v11h14V9M10 13h4"/></svg>"#,
    ),
    tidy: TrustedStatic::new(
        r#"<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M20 4l-8 8M9 10l5 5-3 6-8-8ZM7 13l-1 2m4 1-1 2"/></svg>"#,
    ),
    comment: TrustedStatic::new(
        r#"<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M21 13a5 5 0 0 1-5 5H9l-6 4V8a5 5 0 0 1 5-5h8a5 5 0 0 1 5 5ZM8 9h8M8 13h5"/></svg>"#,
    ),
    share: TrustedStatic::new(
        r#"<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 14V2m-5 5 5-5 5 5M5 10H3v11h18V10h-2"/></svg>"#,
    ),
    more: TrustedStatic::new(
        r#"<svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="5" cy="12" r="1"></circle><circle cx="12" cy="12" r="1"></circle><circle cx="19" cy="12" r="1"></circle></svg>"#,
    ),
};

#[derive(Template)]
#[template(path = "gallery-cards.html")]
pub(super) struct GalleryCardsTemplate {
    pub(super) icons: Icons,
    pub(super) cards: Vec<CardTemplate>,
}

#[derive(Template)]
#[template(path = "gallery.html")]
pub(super) struct GalleryTemplate<'a> {
    pub(super) public_base_url: &'a str,
    pub(super) workspace: WorkspaceShell<'a>,
    pub(super) icons: Icons,
    pub(super) viewer_is_admin: bool,
    pub(super) viewer_org: &'a str,
    pub(super) total: usize,
    pub(super) favorite_total: usize,
    pub(super) needs_review_total: usize,
    pub(super) hidden_total: usize,
    pub(super) archived_total: usize,
    pub(super) tidy_total: usize,
    pub(super) has_delete_actions: bool,
    pub(super) more_cards: bool,
    pub(super) cards: Vec<CardTemplate>,
    pub(super) chips: Vec<GalleryChipTemplate>,
    pub(super) categories: Vec<CategoryFilterTemplate>,
    pub(super) org_category_json: String,
    pub(super) notifications: Vec<NotificationTemplate>,
    pub(super) unread_notifications: u64,
}

pub(super) struct GalleryChipTemplate {
    pub(super) org: String,
}

pub(super) struct NotificationTemplate {
    pub(super) href: String,
    pub(super) unread: bool,
    pub(super) viewer_email: String,
    pub(super) relative_time: String,
    pub(super) artifact_title: String,
    pub(super) snippet: String,
    pub(super) revision: u64,
    pub(super) status: &'static str,
    pub(super) thumbnail: Option<String>,
}

pub(super) struct CategoryFilterTemplate {
    pub(super) key: String,
    pub(super) label: String,
    pub(super) count: usize,
}

#[derive(Clone, Serialize)]
pub(super) struct OrgCategoryTemplate {
    pub(super) name: String,
    pub(super) count: usize,
}

pub(super) struct CardTemplate {
    pub(super) id: String,
    pub(super) org: String,
    pub(super) title: String,
    pub(super) description: String,
    pub(super) has_description: bool,
    pub(super) who: String,
    pub(super) is_bundle: bool,
    pub(super) hidden: bool,
    pub(super) archived: bool,
    pub(super) tidy: Option<String>,
    pub(super) favorite: bool,
    pub(super) vote: i8,
    pub(super) needs_review: bool,
    pub(super) is_owned_by_viewer: bool,
    pub(super) can_manage: bool,
    pub(super) category: String,
    pub(super) category_label: String,
    pub(super) color: String,
    pub(super) thumbnail_src: String,
    pub(super) search_text: String,
    pub(super) updated_datetime: String,
    pub(super) updated_label: String,
    pub(super) bytes_label: String,
    pub(super) show_admin: bool,
    pub(super) sentiment_favorites: u64,
    pub(super) sentiment_up: u64,
    pub(super) sentiment_down: u64,
    pub(super) revision: u64,
    pub(super) has_views: bool,
    pub(super) views: u64,
    pub(super) unique_viewers: u64,
    pub(super) unique_viewers_plural: bool,
}

pub(super) const SHELL_CSS: TrustedStatic = TrustedStatic::new(concat!(
    include_str!("../../../assets/dialogs.css"),
    "\n",
    include_str!("../../../assets/shell.css"),
    "\n",
    include_str!("../../../assets/artifact-inspector.css"),
    "\n",
    include_str!("../../../assets/viewer-review.css"),
    "\n",
    include_str!("../../../assets/viewer-reader.css")
));
pub(super) const SHARE_PANEL_CSS: TrustedStatic =
    TrustedStatic::new(include_str!("../../../assets/artifact-share-panel.css"));
pub(super) const SHARE_PANEL_SCRIPT: TrustedStatic =
    TrustedStatic::new(include_str!("../../../assets/artifact-share-panel.js"));

/// The viewer shell script: `assets/dialogs.js`, a newline, then the `assets/shell/` parts in the
/// order `assets/shell/parts.txt` lists. The parts are one closure split across files, so each
/// part alone is not valid JavaScript. A test keeps this list and `parts.txt` in step.
pub(super) const SHELL_SCRIPT: TrustedStatic = TrustedStatic::new(concat!(
    include_str!("../../../assets/dialogs.js"),
    "\n",
    include_str!("../../../assets/shell/00-prelude.js"),
    include_str!("../../../assets/shell/00-viewer-set.js"),
    include_str!("../../../assets/shell/01-state-broker.js"),
    include_str!("../../../assets/shell/02-geo-broker.js"),
    include_str!("../../../assets/shell/03-native-broker.js"),
    include_str!("../../../assets/shell/04-data-broker.js"),
    include_str!("../../../assets/shell/05-reminder-broker.js"),
    include_str!("../../../assets/shell/06-reactions-inspector.js"),
    include_str!("../../../assets/shell/07-comment-bridge-wiring.js"),
    include_str!("../../../assets/shell/08-speech-broker.js"),
    include_str!("../../../assets/shell/14-reader-start.js"),
    include_str!("../../../assets/shell/15-anchors-comments.js"),
    include_str!("../../../assets/shell/16-csv-download.js"),
    include_str!("../../../assets/shell/19-viewer-review.js"),
    include_str!("../../../assets/shell/19-viewer-library.js"),
    include_str!("../../../assets/shell/16-frame-wiring.js"),
    include_str!("../../../assets/shell/16-inspector-content.js"),
    include_str!("../../../assets/shell/17-discussion-category.js"),
    include_str!("../../../assets/shell/18-history-audience.js"),
    include_str!("../../../assets/shell/20-end.js"),
));
/// The Listen player: the parts `assets/shell/reader-parts.txt` lists. The viewer loads it from
/// the shared asset cache; see `14-reader-start.js`.
pub(super) const READER_SCRIPT: TrustedStatic = TrustedStatic::new(concat!(
    include_str!("../../../assets/shell/09-reader-ui.js"),
    include_str!("../../../assets/shell/10-reader-place.js"),
    include_str!("../../../assets/shell/11-reader-host.js"),
    include_str!("../../../assets/shell/11-reader-script.js"),
    include_str!("../../../assets/shell/11-recording.js"),
    include_str!("../../../assets/shell/12-reader-ahead.js"),
    include_str!("../../../assets/shell/13-reader-controls.js"),
    include_str!("../../../assets/shell/14-reader-voices.js"),
));
pub(super) const ACTION_SCRIPT: TrustedStatic =
    TrustedStatic::new(include_str!("../../../assets/actions.js"));
pub(super) const CAST_SCRIPT: TrustedStatic =
    TrustedStatic::new(include_str!("../../../assets/cast.js"));

#[derive(Template)]
#[template(path = "artifact-shell.html")]
pub(super) struct ShellTemplate<'a> {
    pub inspector_only: bool,
    pub(super) owner: Option<&'a str>,
    pub(super) workspace: WorkspaceShell<'a>,
    pub(super) viewer_boot: TrustedStatic,
    pub(super) favicon: TrustedStatic,
    pub(super) theme_boot: TrustedStatic,
    pub(super) script: TrustedStatic,
    pub(super) cast_script: TrustedStatic,
    pub(super) action_script: TrustedStatic,
    pub(super) share_panel_script: TrustedStatic,
    pub(super) public_base_url: &'a str,
    pub(super) cast_enabled: bool,
    pub(super) icons: Icons,
    pub(super) app_name: &'a str,
    pub(super) title: String,
    pub(super) description: String,
    pub(super) has_description: bool,
    pub(super) hidden: bool,
    pub(super) archived: bool,
    pub(super) org: String,
    pub(super) color: String,
    pub(super) who: String,
    pub(super) is_bundle: bool,
    pub(super) category: String,
    pub(super) has_category: bool,
    pub(super) categories: Vec<String>,
    pub(super) favorite: bool,
    pub(super) vote: i8,
    pub(super) previous_id: String,
    pub(super) has_previous: bool,
    pub(super) next_id: String,
    pub(super) has_next: bool,
    pub(super) navigation_index: usize,
    pub(super) navigation_total: usize,
    pub(super) views: u64,
    pub(super) has_viewers: bool,
    pub(super) unresolved: usize,
    pub(super) revision: u64,
    pub(super) raw_src: String,
    pub(super) anchor_raw_src: String,
    pub(super) threads: Vec<FeedbackThreadTemplate>,
    pub(super) viewers: Vec<ViewerTemplate>,
    pub(super) artifact_id: String,
    /// Home Screen title; see [`artifact_install_name`].
    pub(super) install_name: String,
    pub(super) artifact_id_literal: String,
    pub(super) previous_id_literal: String,
    pub(super) next_id_literal: String,
    pub(super) bundle_raw_prefix_literal: String,
    pub(super) version_query_literal: String,
    pub(super) thumbnail_src: String,
    pub(super) viewer_email_literal: String,
    pub(super) viewer_email: String,
    pub(super) viewer_id_literal: String,
    pub(super) viewer_name_literal: String,
    pub(super) viewer_is_admin: bool,
    pub(super) state_enabled: bool,
    pub(super) can_delete: bool,
    pub(super) feedback_literal: String,
    pub(super) title_literal: String,
    pub(super) bytes: u64,
}

pub(super) struct FeedbackThreadTemplate {
    pub(super) parent: FeedbackTemplate,
    pub(super) replies: Vec<FeedbackTemplate>,
}

pub(super) struct FeedbackTemplate {
    pub(super) id: String,
    pub(super) viewer_email: String,
    pub(super) body: String,
    pub(super) created_at: String,
    pub(super) resolved: bool,
    pub(super) manageable: bool,
    pub(super) anchor_state: String,
    pub(super) has_anchor_state: bool,
}

pub(super) struct ViewerTemplate {
    pub(super) email: String,
    pub(super) count: u64,
    pub(super) count_plural: bool,
    pub(super) last_seen: String,
}

#[derive(Serialize)]
pub(super) struct FeedbackScriptRow<'a> {
    pub(super) id: &'a str,
    pub(super) parent_id: Option<&'a str>,
    pub(super) viewer_email: &'a str,
    pub(super) author_source: Option<&'a str>,
    pub(super) external_author_display: Option<&'a str>,
    pub(super) body: &'a str,
    pub(super) created_at: &'a str,
    pub(super) resolved_at: Option<&'a str>,
    pub(super) anchor_path: Option<&'a str>,
    pub(super) anchor_x: Option<f64>,
    pub(super) anchor_y: Option<f64>,
    pub(super) anchor_w: Option<f64>,
    pub(super) anchor_h: Option<f64>,
    pub(super) anchor_approx: bool,
    pub(super) anchor_page: Option<&'a str>,
    pub(super) anchor_page_stale: bool,
    pub(super) anchor_kind: Option<&'a str>,
    pub(super) anchor_node_id: Option<&'a str>,
    pub(super) anchor_quote: Option<&'a str>,
    pub(super) anchor_version: u8,
    pub(super) artifact_revision: u64,
}

/// Fallback install name when an artifact title has no printable text.
pub(super) const INSTALL_NAME_FALLBACK: &str = "Artifact";

/// Remove control characters, trim, keep at most `limit` code points, and trim the end again.
///
/// `char::is_control` is the Unicode `Cc`
/// category (U+0000-U+001F and U+007F-U+009F) and `char::is_whitespace` is `White_Space`,
/// matching `\p{White_Space}`. Counting `char`s never splits a code point.
#[derive(Template)]
#[template(path = "not-found.html")]
pub(super) struct NotFoundTemplate<'a> {
    pub(super) favicon: TrustedStatic,
    pub(super) theme_boot: TrustedStatic,
    pub(super) app_name: &'a str,
    pub(super) app_brand: &'a str,
    pub(super) site_host: &'a str,
    pub(super) message: &'a str,
    pub(super) css: TrustedStatic,
}

#[derive(Template)]
#[template(path = "not-signed-in.html")]
pub(super) struct NotSignedInTemplate<'a> {
    pub(super) favicon: TrustedStatic,
    pub(super) theme_boot: TrustedStatic,
    pub(super) app_name: &'a str,
    pub(super) app_brand: &'a str,
    pub(super) site_host: &'a str,
    pub(super) css: TrustedStatic,
}

#[derive(Template)]
#[template(path = "access-retry.html")]
pub(super) struct AccessRetryTemplate<'a> {
    pub(super) favicon: TrustedStatic,
    pub(super) theme_boot: TrustedStatic,
    pub(super) app_name: &'a str,
    pub(super) app_brand: &'a str,
    pub(super) site_host: &'a str,
    pub(super) target: &'a str,
    pub(super) css: TrustedStatic,
}
