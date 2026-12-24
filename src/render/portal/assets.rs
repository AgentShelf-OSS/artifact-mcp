//! Only checked-in workspace assets may enter the shared HTTP cache.
//! Keep the theme bootstrap and the viewer's early frame brokers inline: a sandboxed page can call
//! a broker as soon as it runs, before a separate file would arrive.
use std::sync::LazyLock;

use super::*;
use crate::artifacts::digest::sha256_hex;

pub(crate) struct Asset {
    pub(crate) path: String,
    pub(crate) content: String,
    pub(crate) mime: &'static str,
}

impl Asset {
    fn bundle(name: &str, sources: &[TrustedStatic]) -> Self {
        let script = name.ends_with(".js");
        let separator = if script { "\n;\n" } else { "\n" };
        let content = sources
            .iter()
            .map(|source| source.0)
            .collect::<Vec<_>>()
            .join(separator);
        Self {
            path: format!("/assets/{}/{name}", sha256_hex(content.as_bytes())),
            content,
            mime: if script {
                "text/javascript; charset=utf-8"
            } else {
                "text/css; charset=utf-8"
            },
        }
    }
}

pub(super) const WORKSPACE_CSS_SOURCE: TrustedStatic =
    TrustedStatic::new(include_str!("../../../assets/workspace-shell.css"));
pub(super) const APPEARANCE_CSS_SOURCE: TrustedStatic =
    TrustedStatic::new(include_str!("../../../assets/workspace-appearance.css"));
pub(super) const WORKSPACE_JS_SOURCE: TrustedStatic =
    TrustedStatic::new(include_str!("../../../assets/workspace-shell.js"));
pub(super) const APPEARANCE_JS_SOURCE: TrustedStatic =
    TrustedStatic::new(include_str!("../../../assets/workspace-appearance.js"));

pub(crate) static PORTAL_STYLE: LazyLock<Asset> =
    LazyLock::new(|| Asset::bundle("portal.css", &[PORTAL_CSS]));
pub(crate) static WORKSPACE_STYLE: LazyLock<Asset> = LazyLock::new(|| {
    Asset::bundle(
        "workspace.css",
        &[WORKSPACE_CSS_SOURCE, APPEARANCE_CSS_SOURCE],
    )
});
pub(crate) static WORKSPACE_JS: LazyLock<Asset> =
    LazyLock::new(|| Asset::bundle("workspace.js", &[WORKSPACE_JS_SOURCE, APPEARANCE_JS_SOURCE]));
pub(crate) static GALLERY_STYLE: LazyLock<Asset> = LazyLock::new(|| {
    Asset::bundle(
        "gallery.css",
        &[
            COLLECTION_CSS,
            COLLECTION_TOOLBAR_CSS,
            TrustedStatic::new(include_str!("../../../assets/dialogs.css")),
            SHARE_PANEL_CSS,
            TrustedStatic::new(include_str!("../../../assets/gallery-workspace.css")),
            TrustedStatic::new(include_str!("../../../assets/artifact-inspector.css")),
        ],
    )
});
pub(crate) static GALLERY_JS: LazyLock<Asset> = LazyLock::new(|| {
    Asset::bundle(
        "gallery.js",
        &[
            TrustedStatic::new(include_str!("../../../assets/dialogs.js")),
            SHARE_PANEL_SCRIPT,
            TrustedStatic::new(concat!(
                "window.ArtifactInspector = ",
                include_str!("../../../assets/shell/16-inspector-content.js"),
                include_str!("../../../assets/shell/17-discussion-category.js"),
                include_str!("../../../assets/shell/18-history-audience.js"),
            )),
            PORTAL_SCRIPT,
            COLLECTION_TOOLBAR_SCRIPT,
            COLLECTION_SCRIPT,
        ],
    )
});

pub(crate) static VIEWER_STYLE: LazyLock<Asset> =
    LazyLock::new(|| Asset::bundle("viewer.css", &[SHELL_CSS, SHARE_PANEL_CSS]));
pub(crate) static READER_JS: LazyLock<Asset> =
    LazyLock::new(|| Asset::bundle("reader.js", &[READER_SCRIPT]));

pub(crate) fn all() -> [&'static Asset; 7] {
    [
        &PORTAL_STYLE,
        &WORKSPACE_STYLE,
        &WORKSPACE_JS,
        &GALLERY_STYLE,
        &GALLERY_JS,
        &VIEWER_STYLE,
        &READER_JS,
    ]
}
