//! Consent, connected-apps and message pages for the built-in OAuth server (ADR-0027).
//!
//! Every runtime value is an ordinary Askama field and is autoescaped. Only checked-in assets use
//! [`TrustedStatic`]. Each page inlines its CSS and theme script, so the restrictive OAuth page
//! policy (no external styles, scripts or images) still holds. A signed-in page carries the
//! viewer's saved workspace layout and theme; an anonymous page uses the saved or system theme.

use askama::Template;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

use crate::{
    config::AppConfig,
    error::AppError,
    ports::collections::{ViewerAppearance, WorkspaceLayout, WorkspaceTheme},
    security::{
        auth::ADMIN_ORG,
        oauth_server::{
            ALL_ORGANIZATIONS, ConsentView, GrantView, OrgChoice, consent_scope_description,
        },
    },
};

use super::{
    portal::{FAVICON, TrustedStatic},
    workspace::WORKSPACE_THEME_BOOT,
};

const CARD_CSS: TrustedStatic = TrustedStatic::new(include_str!("../../assets/not-signed-in.css"));
const OAUTH_CSS: TrustedStatic = TrustedStatic::new(include_str!("../../assets/oauth.css"));
const DIALOG_CSS: TrustedStatic = TrustedStatic::new(include_str!("../../assets/dialogs.css"));
const GRANTS_SCRIPT: TrustedStatic =
    TrustedStatic::new(include_str!("../../assets/oauth-grants.js"));

/// The `<html>` appearance attributes read by the shared workspace theme script.
struct PageLook {
    /// A verified account supplied the values; otherwise the page omits them.
    account: bool,
    layout: &'static str,
    theme: &'static str,
    library_theme: &'static str,
    studio_theme: &'static str,
}

impl PageLook {
    fn new(appearance: Option<&ViewerAppearance>) -> Self {
        let Some(appearance) = appearance else {
            return Self {
                account: false,
                layout: "",
                theme: "",
                library_theme: "",
                studio_theme: "",
            };
        };
        let library_theme = appearance.library_theme.map_or("", WorkspaceTheme::as_str);
        let studio_theme = appearance.studio_theme.map_or("", WorkspaceTheme::as_str);
        Self {
            account: true,
            layout: appearance.workspace_layout.as_str(),
            // Matches the workspace shell: Studio defaults to dark, and an unset Library theme
            // follows the saved or system preference in the theme script.
            theme: match appearance.workspace_layout {
                WorkspaceLayout::Library => library_theme,
                WorkspaceLayout::Studio => appearance
                    .studio_theme
                    .map_or("dark", WorkspaceTheme::as_str),
            },
            library_theme,
            studio_theme,
        }
    }
}

struct ScopeRow<'a> {
    name: &'a str,
    description: &'static str,
}

fn scope_row(name: &str) -> ScopeRow<'_> {
    ScopeRow {
        name,
        description: consent_scope_description(name),
    }
}

#[derive(Template)]
#[template(path = "oauth-consent.html")]
struct ConsentTemplate<'a> {
    favicon: TrustedStatic,
    theme_boot: TrustedStatic,
    css: TrustedStatic,
    oauth_css: TrustedStatic,
    look: PageLook,
    app_name: &'a str,
    app_brand: &'a str,
    site_host: String,
    client_name: &'a str,
    email: &'a str,
    redirect_origin: &'a str,
    ticket: &'a str,
    choose_org: bool,
    orgs: Vec<&'a str>,
    fixed_org: &'a str,
    /// Comma-joined scopes of the all-organizations choice; empty hides it.
    all_scopes: String,
    all_value: &'static str,
    /// The all-organizations choice includes a write scope.
    all_writes: bool,
    scopes: Vec<ScopeRow<'a>>,
    grant_days: i64,
}

struct GrantRow<'a> {
    grant_id: &'a str,
    client_name: &'a str,
    org: &'a str,
    origins: &'a [String],
    scopes: Vec<ScopeRow<'a>>,
    created: String,
    last_used: String,
    expires: String,
    revoke_token: &'a str,
}

#[derive(Template)]
#[template(path = "oauth-grants.html")]
struct GrantsTemplate<'a> {
    favicon: TrustedStatic,
    theme_boot: TrustedStatic,
    css: TrustedStatic,
    oauth_css: TrustedStatic,
    dialog_css: TrustedStatic,
    grants_script: TrustedStatic,
    look: PageLook,
    app_name: &'a str,
    app_brand: &'a str,
    site_host: String,
    email: &'a str,
    role: &'static str,
    revoked: bool,
    return_to: &'a str,
    appearance_to: &'a str,
    connected_to: &'a str,
    grants: Vec<GrantRow<'a>>,
}

#[derive(Template)]
#[template(path = "oauth-message.html")]
struct MessageTemplate<'a> {
    favicon: TrustedStatic,
    theme_boot: TrustedStatic,
    css: TrustedStatic,
    oauth_css: TrustedStatic,
    look: PageLook,
    app_name: &'a str,
    app_brand: &'a str,
    site_host: String,
    kicker: &'a str,
    title: &'a str,
    message: &'a str,
}

/// Who a Connected apps page belongs to.
pub struct GrantsViewer<'a> {
    pub email: &'a str,
    pub is_admin: bool,
    pub appearance: &'a ViewerAppearance,
    pub return_to: &'a str,
    pub appearance_to: &'a str,
    pub connected_to: &'a str,
}

/// The heading context and text of a message page.
pub struct PageMessage<'a> {
    pub kicker: &'a str,
    pub title: &'a str,
    pub text: &'a str,
}

fn site_host(config: &AppConfig) -> String {
    url::Url::parse(&config.public_base_url)
        .ok()
        .and_then(|url| {
            let host = url.host_str()?.to_owned();
            Some(
                url.port()
                    .map_or(host.clone(), |port| format!("{host}:{port}")),
            )
        })
        .unwrap_or_default()
}

fn render<T: Template>(template: &T) -> Result<String, AppError> {
    template
        .render()
        .map_err(|_| crate::error::internal("render OAuth page", "rendering failed"))
}

fn date(seconds: i64) -> String {
    OffsetDateTime::from_unix_timestamp(seconds)
        .ok()
        .and_then(|value| value.format(&Rfc3339).ok())
        .and_then(|value| value.get(..10).map(str::to_owned))
        .unwrap_or_default()
}

/// The consent page for the signed-in viewer in `view`.
///
/// # Errors
/// [`AppError`] when rendering fails.
pub fn consent_page(
    config: &AppConfig,
    view: &ConsentView,
    appearance: &ViewerAppearance,
) -> Result<String, AppError> {
    let (choose_org, orgs, fixed_org, all_scopes) = match &view.org {
        OrgChoice::Fixed(org) => (false, Vec::new(), org.0.as_str(), None),
        OrgChoice::Choose {
            orgs,
            all_organizations,
        } => (
            true,
            orgs.iter().map(|org| org.0.as_str()).collect(),
            "",
            all_organizations.as_ref().map(|scopes| scopes.join(", ")),
        ),
    };
    let all_writes = matches!(
        &view.org,
        OrgChoice::Choose { all_organizations: Some(scopes), .. }
            if scopes.iter().any(|scope| *scope != "artifacts:read")
    );
    let grant_days = i64::try_from(config.oauth_server.grant_ttl_seconds / 86_400).unwrap_or(0);
    render(&ConsentTemplate {
        favicon: FAVICON,
        theme_boot: WORKSPACE_THEME_BOOT,
        css: CARD_CSS,
        oauth_css: OAUTH_CSS,
        look: PageLook::new(Some(appearance)),
        app_name: &config.app_name,
        app_brand: &config.app_brand,
        site_host: site_host(config),
        client_name: &view.client_name,
        email: &view.email,
        redirect_origin: &view.redirect_origin,
        ticket: &view.ticket,
        choose_org,
        orgs,
        fixed_org,
        all_scopes: all_scopes.unwrap_or_default(),
        all_value: ALL_ORGANIZATIONS,
        all_writes,
        scopes: view.scopes.iter().map(|scope| scope_row(scope)).collect(),
        grant_days,
    })
}

/// The connected-apps page. It lists only `grants`, which the caller reads for `viewer`.
///
/// # Errors
/// [`AppError`] when rendering fails.
pub fn grants_page(
    config: &AppConfig,
    viewer: &GrantsViewer<'_>,
    grants: &[GrantView],
    revoked: bool,
) -> Result<String, AppError> {
    render(&GrantsTemplate {
        favicon: FAVICON,
        theme_boot: WORKSPACE_THEME_BOOT,
        css: CARD_CSS,
        oauth_css: OAUTH_CSS,
        dialog_css: DIALOG_CSS,
        grants_script: GRANTS_SCRIPT,
        look: PageLook::new(Some(viewer.appearance)),
        app_name: &config.app_name,
        app_brand: &config.app_brand,
        site_host: site_host(config),
        email: viewer.email,
        role: if viewer.is_admin { "Admin" } else { "Member" },
        revoked,
        return_to: viewer.return_to,
        appearance_to: viewer.appearance_to,
        connected_to: viewer.connected_to,
        grants: grants
            .iter()
            .map(|grant| GrantRow {
                grant_id: &grant.grant_id,
                client_name: &grant.client_name,
                org: if grant.org == ADMIN_ORG {
                    "All organizations"
                } else {
                    &grant.org
                },
                origins: &grant.redirect_origins,
                scopes: grant.scopes.iter().map(|scope| scope_row(scope)).collect(),
                created: date(grant.created_at),
                last_used: grant
                    .last_used_at
                    .map_or_else(|| "Not yet".to_owned(), date),
                expires: date(grant.expires_at),
                revoke_token: &grant.revoke_token,
            })
            .collect(),
    })
}

/// A short message page, used for errors that must not redirect. `appearance` is the signed-in
/// viewer's, or `None` when the request has no verified account.
///
/// # Errors
/// [`AppError`] when rendering fails.
pub fn message_page(
    config: &AppConfig,
    appearance: Option<&ViewerAppearance>,
    message: &PageMessage<'_>,
) -> Result<String, AppError> {
    render(&MessageTemplate {
        favicon: FAVICON,
        theme_boot: WORKSPACE_THEME_BOOT,
        css: CARD_CSS,
        oauth_css: OAUTH_CSS,
        look: PageLook::new(appearance),
        app_name: &config.app_name,
        app_brand: &config.app_brand,
        site_host: site_host(config),
        kicker: message.kicker,
        title: message.title,
        message: message.text,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::OrgId;

    #[test]
    fn the_all_organizations_choice_warns_about_write_scopes() {
        let view = |scopes: Vec<&'static str>| ConsentView {
            ticket: "oat_ticket".to_owned(),
            client_name: "AgentShelf".to_owned(),
            redirect_origin: "https://app.example".to_owned(),
            scopes: vec!["artifacts:read", "artifacts:publish", "artifacts:delete"],
            org: OrgChoice::Choose {
                orgs: vec![OrgId("acme".to_owned())],
                all_organizations: Some(scopes),
            },
            email: "root@ops.test".to_owned(),
        };
        let config = AppConfig::default();
        let read_only = consent_page(
            &config,
            &view(vec!["artifacts:read"]),
            &ViewerAppearance::default(),
        )
        .expect("page");
        assert!(read_only.contains("All organizations (limited to artifacts:read)"));
        assert!(!read_only.contains("including artifacts other people published"));
        let writes = consent_page(
            &config,
            &view(vec![
                "artifacts:read",
                "artifacts:publish",
                "artifacts:delete",
            ]),
            &ViewerAppearance::default(),
        )
        .expect("page");
        assert!(writes.contains("including artifacts other people published"));
        assert!(writes.contains("change and delete any of them"));
    }

    #[test]
    fn signed_in_pages_carry_the_account_appearance_and_anonymous_pages_do_not() {
        let config = AppConfig::default();
        let studio = ViewerAppearance {
            workspace_layout: WorkspaceLayout::Studio,
            library_theme: Some(WorkspaceTheme::Light),
            studio_theme: None,
            studio_discovery_dismissed: false,
        };
        let message = PageMessage {
            kicker: "Connection request",
            title: "This request cannot continue",
            text: "<b>bad</b>",
        };
        let signed_in = message_page(&config, Some(&studio), &message).expect("page");
        assert!(signed_in.contains(
            r#"data-workspace-layout="studio" data-theme="dark" data-library-theme="light" data-studio-theme="""#
        ));
        assert!(signed_in.contains("href=\"/settings/oauth\""));
        assert!(!signed_in.contains("<b>bad</b>"));
        let anonymous = message_page(&config, None, &message).expect("page");
        assert!(anonymous.starts_with("<!doctype html><html lang=\"en\"><head>"));
        assert!(!anonymous.contains("/settings/oauth"));
        for page in [&signed_in, &anonymous] {
            assert!(page.contains("artifact-theme"));
            assert!(!page.contains("<link rel=\"stylesheet\""));
            assert!(!page.contains("<script src"));
        }
    }

    #[test]
    fn grants_page_lists_permissions_and_a_confirmed_revoke_form() {
        let grant = GrantView {
            grant_id: "grant1".to_owned(),
            client_name: "<i>Desk</i>".to_owned(),
            redirect_origins: vec!["http://127.0.0.1:47123".to_owned()],
            org: ADMIN_ORG.to_owned(),
            scopes: vec!["artifacts:read".to_owned()],
            created_at: 0,
            last_used_at: None,
            expires_at: 86_400,
            revoke_token: "form-token".to_owned(),
        };
        let appearance = ViewerAppearance::default();
        let viewer = GrantsViewer {
            return_to: "/work",
            appearance_to: "/work?personal=1",
            connected_to: "/settings/oauth?return_to=%2Fwork",
            email: "a@acme.test",
            is_admin: true,
            appearance: &appearance,
        };
        let html = grants_page(&AppConfig::default(), &viewer, &[grant], true).expect("page");
        assert!(html.contains("Read artifacts, collections, revisions and data bindings"));
        assert!(html.contains("All organizations"));
        assert!(html.contains("href=\"/work\""));
        assert!(html.contains("href=\"/work?personal=1\""));
        assert!(html.contains("data-open-revoke=\"revoke-grant1\""));
        assert!(html.contains("action=\"/settings/oauth/grants/grant1/revoke\""));
        assert!(html.contains("name=\"token\" value=\"form-token\""));
        assert!(html.contains("role=\"status\""));
        assert!(html.contains("<small>Admin</small>"));
        assert!(!html.contains("<i>Desk</i>"));
        let empty = grants_page(&AppConfig::default(), &viewer, &[], false).expect("page");
        assert!(empty.contains("No apps are connected"));
        assert!(!empty.contains("role=\"status\""));
    }

    #[test]
    fn consent_page_escapes_the_untrusted_client_name() {
        let view = ConsentView {
            ticket: "oat_ticket".to_owned(),
            client_name: "<script>alert(1)</script>".to_owned(),
            redirect_origin: "https://app.example".to_owned(),
            scopes: vec!["artifacts:read"],
            org: OrgChoice::Fixed(OrgId("acme".to_owned())),
            email: "a@acme.test".to_owned(),
        };
        let html =
            consent_page(&AppConfig::default(), &view, &ViewerAppearance::default()).expect("page");
        assert!(!html.contains("<script>alert(1)</script>"));
        assert!(html.contains("&#60;script&#62;") || html.contains("&lt;script&gt;"));
        assert!(html.contains("https://app.example"));
        assert!(html.contains("name=\"ticket\" value=\"oat_ticket\""));
    }
}
