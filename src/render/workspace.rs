//! Shared chrome for authenticated workspace pages.
//!
//! An Askama page extending `workspace-shell.html` supplies a `workspace: WorkspaceShell<'_>`
//! field. Override the layout's blocks with page-owned content and authorized navigation rows.

use crate::model::Viewer;

use super::portal::{FAVICON, PORTAL_CSS, THEME_BOOT, TrustedStatic, org_color};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceSection {
    Artifacts,
    Starters,
    Settings,
}

pub struct WorkspaceShell<'a> {
    pub(super) site_host: &'a str,
    pub(super) app_name: &'a str,
    pub(super) app_brand: &'a str,
    pub(super) viewer_email: &'a str,
    pub(super) viewer_is_admin: bool,
    pub(super) identity_color: String,
    organization: &'a str,
    section: WorkspaceSection,
}

impl<'a> WorkspaceShell<'a> {
    /// Build chrome from the page's verified viewer and optional configured organization color.
    pub fn new(
        site_host: &'a str,
        app_name: &'a str,
        app_brand: &'a str,
        viewer: &'a Viewer,
        section: WorkspaceSection,
        organization_color: Option<&str>,
    ) -> Self {
        let organization = viewer.org.as_ref().map_or("", |org| org.0.as_str());
        let identity_org = if viewer.is_admin {
            "admin"
        } else {
            organization
        };
        Self {
            site_host,
            app_name,
            app_brand,
            viewer_email: viewer.email.as_ref().map_or("", |email| email.0.as_str()),
            viewer_is_admin: viewer.is_admin,
            identity_color: org_color(identity_org, organization_color),
            organization,
            section,
        }
    }

    pub(super) fn organization_label(&self) -> &str {
        if self.viewer_is_admin {
            "All organizations"
        } else if self.organization.is_empty() {
            "Your organization"
        } else {
            self.organization
        }
    }

    pub(super) fn role_label(&self) -> &'static str {
        if self.viewer_is_admin {
            "Admin"
        } else {
            "Member"
        }
    }

    pub(super) fn artifacts_current(&self) -> bool {
        self.section == WorkspaceSection::Artifacts
    }

    pub(super) fn starters_current(&self) -> bool {
        self.section == WorkspaceSection::Starters
    }

    pub(super) fn settings_current(&self) -> bool {
        self.section == WorkspaceSection::Settings
    }

    pub(super) fn main_id(&self) -> &'static str {
        match self.section {
            WorkspaceSection::Artifacts => "stage",
            WorkspaceSection::Starters => "starters-content",
            WorkspaceSection::Settings => "settings-content",
        }
    }

    pub(super) fn skip_label(&self) -> &'static str {
        match self.section {
            WorkspaceSection::Artifacts => "Skip to artifacts",
            WorkspaceSection::Starters => "Skip to starters",
            WorkspaceSection::Settings => "Skip to administration",
        }
    }
}

pub(super) const WORKSPACE_FAVICON: TrustedStatic = FAVICON;
pub(super) const WORKSPACE_THEME_BOOT: TrustedStatic = THEME_BOOT;
pub(super) const WORKSPACE_PORTAL_CSS: TrustedStatic = PORTAL_CSS;
pub(super) const WORKSPACE_CSS: TrustedStatic =
    TrustedStatic::new(include_str!("../../assets/workspace-shell.css"));
pub(super) const WORKSPACE_SCRIPT: TrustedStatic =
    TrustedStatic::new(include_str!("../../assets/workspace-shell.js"));
