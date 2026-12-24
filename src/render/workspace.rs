//! Shared chrome for authenticated workspace pages.
//!
//! An Askama page extending `workspace-shell.html` supplies a `workspace: WorkspaceShell<'_>`
//! field. Override the layout's blocks with page-owned content and authorized navigation rows.

use crate::{
    model::Viewer,
    ports::collections::{WorkspaceLayout, WorkspaceTheme},
    render::view_models::WorkspaceAccountView,
};

use super::portal::{FAVICON, TrustedStatic, org_color};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceSection {
    Artifacts,
    Review,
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
    account: WorkspaceAccountView,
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
        account: WorkspaceAccountView,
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
            account,
        }
    }

    pub(super) fn layout(&self) -> &'static str {
        self.account.appearance.workspace_layout.as_str()
    }

    pub(super) fn library_theme(&self) -> &'static str {
        self.account
            .appearance
            .library_theme
            .map_or("", WorkspaceTheme::as_str)
    }

    pub(super) fn studio_theme(&self) -> &'static str {
        self.account
            .appearance
            .studio_theme
            .map_or("", WorkspaceTheme::as_str)
    }

    pub(super) fn theme(&self) -> &'static str {
        match self.account.appearance.workspace_layout {
            WorkspaceLayout::Library => self.library_theme(),
            WorkspaceLayout::Studio => self
                .account
                .appearance
                .studio_theme
                .map_or("dark", WorkspaceTheme::as_str),
        }
    }

    pub(super) fn unread_notifications(&self) -> u64 {
        self.account.unread_notifications.unwrap_or(0)
    }

    pub(super) fn connected_apps(&self) -> bool {
        self.account.connected_apps
    }

    pub(super) fn discovery_dismissed(&self) -> bool {
        self.account.appearance.studio_discovery_dismissed
    }

    pub(super) fn discovery_eligible(&self) -> bool {
        self.section == WorkspaceSection::Review
            && !self.account.appearance.studio_discovery_dismissed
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
            WorkspaceSection::Review => "vstage",
            WorkspaceSection::Starters => "starters-content",
            WorkspaceSection::Settings => "settings-content",
        }
    }

    pub(super) fn skip_label(&self) -> &'static str {
        match self.section {
            WorkspaceSection::Artifacts => "Skip to artifacts",
            WorkspaceSection::Review => "Skip to artifact",
            WorkspaceSection::Starters => "Skip to starters",
            WorkspaceSection::Settings => "Skip to administration",
        }
    }
}

pub(super) const WORKSPACE_FAVICON: TrustedStatic = FAVICON;
pub(super) const WORKSPACE_THEME_BOOT: TrustedStatic =
    TrustedStatic::new(include_str!("../../assets/theme-boot.js"));
