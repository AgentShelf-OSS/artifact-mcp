//! Consent, connected-apps and message pages for the built-in OAuth server (ADR-0027).
//!
//! Every runtime value is an ordinary Askama field and is autoescaped. Only checked-in assets use
//! [`TrustedStatic`].

use askama::Template;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

use crate::{
    config::AppConfig,
    error::AppError,
    security::{
        auth::ADMIN_ORG,
        oauth_server::{
            ALL_ORGANIZATIONS, ConsentView, GrantView, OrgChoice, consent_scope_description,
        },
    },
};

use super::portal::{FAVICON, THEME_BOOT, TrustedStatic};

const CARD_CSS: TrustedStatic = TrustedStatic::new(include_str!("../../assets/not-signed-in.css"));
const OAUTH_CSS: TrustedStatic = TrustedStatic::new(include_str!("../../assets/oauth.css"));

struct ScopeRow {
    name: &'static str,
    description: &'static str,
}

#[derive(Template)]
#[template(path = "oauth-consent.html")]
struct ConsentTemplate<'a> {
    favicon: TrustedStatic,
    theme_boot: TrustedStatic,
    css: TrustedStatic,
    oauth_css: TrustedStatic,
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
    scopes: Vec<ScopeRow>,
    grant_days: i64,
}

struct GrantRow<'a> {
    grant_id: &'a str,
    client_name: &'a str,
    org: &'a str,
    origins: &'a [String],
    scopes: &'a [String],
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
    app_name: &'a str,
    app_brand: &'a str,
    site_host: String,
    email: &'a str,
    revoked: bool,
    grants: Vec<GrantRow<'a>>,
}

#[derive(Template)]
#[template(path = "oauth-message.html")]
struct MessageTemplate<'a> {
    favicon: TrustedStatic,
    theme_boot: TrustedStatic,
    css: TrustedStatic,
    oauth_css: TrustedStatic,
    app_name: &'a str,
    app_brand: &'a str,
    site_host: String,
    title: &'a str,
    message: &'a str,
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

/// The consent page.
///
/// # Errors
/// [`AppError`] when rendering fails.
pub fn consent_page(config: &AppConfig, view: &ConsentView) -> Result<String, AppError> {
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
        theme_boot: THEME_BOOT,
        css: CARD_CSS,
        oauth_css: OAUTH_CSS,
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
        scopes: view
            .scopes
            .iter()
            .map(|scope| ScopeRow {
                name: scope,
                description: consent_scope_description(scope),
            })
            .collect(),
        grant_days,
    })
}

/// The connected-apps page.
///
/// # Errors
/// [`AppError`] when rendering fails.
pub fn grants_page(
    config: &AppConfig,
    email: &str,
    grants: &[GrantView],
    revoked: bool,
) -> Result<String, AppError> {
    render(&GrantsTemplate {
        favicon: FAVICON,
        theme_boot: THEME_BOOT,
        css: CARD_CSS,
        oauth_css: OAUTH_CSS,
        app_name: &config.app_name,
        app_brand: &config.app_brand,
        site_host: site_host(config),
        email,
        revoked,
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
                scopes: &grant.scopes,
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

/// A short message page, used for errors that must not redirect.
///
/// # Errors
/// [`AppError`] when rendering fails.
pub fn message_page(config: &AppConfig, title: &str, message: &str) -> Result<String, AppError> {
    render(&MessageTemplate {
        favicon: FAVICON,
        theme_boot: THEME_BOOT,
        css: CARD_CSS,
        oauth_css: OAUTH_CSS,
        app_name: &config.app_name,
        app_brand: &config.app_brand,
        site_host: site_host(config),
        title,
        message,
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
        let read_only = consent_page(&config, &view(vec!["artifacts:read"])).expect("page");
        assert!(read_only.contains("All organizations (limited to artifacts:read)"));
        assert!(!read_only.contains("including artifacts other people published"));
        let writes = consent_page(
            &config,
            &view(vec![
                "artifacts:read",
                "artifacts:publish",
                "artifacts:delete",
            ]),
        )
        .expect("page");
        assert!(writes.contains("including artifacts other people published"));
        assert!(writes.contains("change and delete any of them"));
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
        let html = consent_page(&AppConfig::default(), &view).expect("page");
        assert!(!html.contains("<script>alert(1)</script>"));
        assert!(html.contains("&#60;script&#62;") || html.contains("&lt;script&gt;"));
        assert!(html.contains("https://app.example"));
        assert!(html.contains("name=\"ticket\" value=\"oat_ticket\""));
    }
}
