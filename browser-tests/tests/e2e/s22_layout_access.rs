//! Personal access and entry screens: OAuth consent, connection messages, Connected apps, sign-in
//! and the Access session handoff, in both workspace layouts and both color themes.
//!
//! The run's shared server has no authorization server, so the OAuth journeys start their own
//! loopback server with the fixed public test signing key. The shared server's origin acts as the
//! registered loopback client, so each redirect is a real cross-origin return.

use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use browser_tests::{
    Error, Page, Response, Role,
    e2e::{Case, Ctx, IDENTITY_HEADER, Identity, encode_component, unique_suffix},
    e2e_case, expect,
    http::{Body, Client, HttpResponse},
    server::{ADMIN_EMAIL, Server, ServerOptions, binary_from_env},
};
use serde_json::{Value, json};

const SPEC: &str = "layout-access";
/// RFC 7636 appendix B: a PKCE verifier and its S256 challenge.
const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
const CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
const WIDTHS: [u32; 5] = [320, 390, 768, 1024, 1440];

pub fn cases() -> Vec<Case> {
    vec![
        e2e_case!(
            SPEC,
            "member consent follows the account layout and returns to the loopback client",
            member_consent
        ),
        e2e_case!(
            SPEC,
            "administrator consent requires an organization before allowing",
            administrator_consent
        ),
        e2e_case!(
            SPEC,
            "connected apps lists and revokes only the viewer's own grant",
            connected_apps
        ),
        e2e_case!(
            SPEC,
            "signed-out and handoff gateways keep their access contracts",
            entry_gateways
        ),
        e2e_case!(
            SPEC,
            "connected apps stays unavailable when the authorization server is disabled",
            disabled_server
        ),
    ]
}

/// A loopback server with the authorization server enabled, plus its administrator client.
struct AccessServer {
    server: Server,
    admin: Client,
    org: String,
}

impl AccessServer {
    async fn start(t: &Ctx) -> Result<Self, Error> {
        let binary = binary_from_env()
            .map_err(Error::Launch)?
            .ok_or_else(|| Error::Launch("ARTIFACT_MCP_BIN is not set".into()))?;
        let mut options = ServerOptions::new(binary).with_loopback_oauth();
        options.env.extend([
            ("MCP_OAUTH_AS_ALLOW_ADMIN_GRANTS".into(), "1".into()),
            (
                "MCP_OAUTH_AS_ADMIN_GRANT_SCOPES".into(),
                "artifacts:read,artifacts:publish".into(),
            ),
        ]);
        let server = Server::start(&options).await?;
        let admin = Client::new(
            server.base_url(),
            &[
                (IDENTITY_HEADER, ADMIN_EMAIL),
                ("X-Artifact-Mutation", "1"),
                ("Sec-Fetch-Site", "same-origin"),
            ],
        );
        let access = Self {
            server,
            admin,
            org: format!("access-{}", t.run_id),
        };
        let created = access
            .admin
            .post_json(
                "/settings/orgs",
                &json!({"name": access.org, "label": "Access journeys"}),
            )
            .await?;
        assert!(created.ok(), "{}", created.text());
        Ok(access)
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.server.base_url())
    }

    async fn member(&self, name: &str) -> Result<Identity, Error> {
        let email = format!("{name}-{}@access.test", unique_suffix());
        let reply = self
            .admin
            .post_json(
                &format!("/settings/orgs/{}/emails", encode_component(&self.org)),
                &json!({"email": email}),
            )
            .await?;
        assert_eq!(reply.status, 200, "{}", reply.text());
        Ok(Identity::email(email))
    }

    fn client_for(&self, identity: &Identity) -> Client {
        let Identity::Email(email) = identity else {
            return Client::new(self.server.base_url(), &[]);
        };
        Client::new(self.server.base_url(), &[(IDENTITY_HEADER, email.as_str())])
    }

    async fn appearance(&self, identity: &Identity, value: Value) -> Result<(), Error> {
        let reply = self
            .client_for(identity)
            .send(
                "PATCH",
                "/api/me/appearance",
                Some(Body::Json(value)),
                &[
                    ("X-Artifact-Mutation", "1"),
                    ("Sec-Fetch-Site", "same-origin"),
                ],
            )
            .await?;
        assert_eq!(reply.status, 200, "{}", reply.text());
        Ok(())
    }

    /// Register a confidential client whose only redirect is on the shared server's origin.
    async fn register(&self, name: &str, redirect: &str) -> Result<Value, Error> {
        let reply = Client::new(self.server.base_url(), &[])
            .post_json(
                "/oauth/register",
                &json!({
                    "client_name": name,
                    "redirect_uris": [redirect],
                    "grant_types": ["authorization_code", "refresh_token"],
                    "response_types": ["code"],
                    "token_endpoint_auth_method": "client_secret_post",
                }),
            )
            .await?;
        assert_eq!(reply.status, 201, "{}", reply.text());
        Ok(reply.json())
    }

    fn authorize_path(&self, client: &Value, redirect: &str, scope: &str, state: &str) -> String {
        let pairs = [
            ("response_type", "code"),
            (
                "client_id",
                client["client_id"].as_str().unwrap_or_default(),
            ),
            ("redirect_uri", redirect),
            ("scope", scope),
            ("state", state),
            ("code_challenge", CHALLENGE),
            ("code_challenge_method", "S256"),
        ];
        let query: Vec<String> = pairs
            .iter()
            .map(|(name, value)| format!("{name}={}", encode_component(value)))
            .collect();
        format!("/oauth/authorize?{}", query.join("&"))
    }

    /// Approve a request over HTTP as `identity`, exchange the code and return the token reply.
    async fn grant_over_http(
        &self,
        identity: &Identity,
        client: &Value,
        redirect: &str,
    ) -> Result<Value, Error> {
        let viewer = self.client_for(identity);
        let page = viewer
            .get(&self.authorize_path(client, redirect, "artifacts:read", "http"))
            .await?;
        assert_eq!(page.status, 200, "{}", page.text());
        let html = page.text();
        let marker = "name=\"ticket\" value=\"";
        let start = html.find(marker).expect("consent ticket") + marker.len();
        let ticket = &html[start..start + html[start..].find('"').expect("ticket end")];
        let decided = viewer
            .send(
                "POST",
                "/oauth/authorize",
                Some(form(&[("ticket", ticket), ("decision", "approve")])),
                &[("Sec-Fetch-Site", "same-origin")],
            )
            .await?;
        assert_eq!(decided.status, 303, "{}", decided.text());
        let location = decided.header("location").expect("redirect").to_owned();
        self.exchange(client, redirect, &query_value(&location, "code"))
            .await
    }

    async fn exchange(&self, client: &Value, redirect: &str, code: &str) -> Result<Value, Error> {
        let reply = Client::new(self.server.base_url(), &[])
            .send(
                "POST",
                "/oauth/token",
                Some(form(&[
                    ("grant_type", "authorization_code"),
                    ("code", code),
                    ("redirect_uri", redirect),
                    ("code_verifier", VERIFIER),
                    (
                        "client_id",
                        client["client_id"].as_str().unwrap_or_default(),
                    ),
                    (
                        "client_secret",
                        client["client_secret"].as_str().unwrap_or_default(),
                    ),
                ])),
                &[("Accept", "application/json")],
            )
            .await?;
        assert_eq!(reply.status, 200, "{}", reply.text());
        Ok(reply.json())
    }

    async fn grants_html(&self, identity: &Identity) -> Result<HttpResponse, Error> {
        self.client_for(identity).get("/settings/oauth").await
    }
}

fn form(pairs: &[(&str, &str)]) -> Body {
    let encoded: Vec<String> = pairs
        .iter()
        .map(|(name, value)| format!("{name}={}", encode_component(value)))
        .collect();
    Body::Raw {
        content_type: "application/x-www-form-urlencoded".into(),
        bytes: encoded.join("&").into_bytes(),
    }
}

/// The decoded value of `name` in the query of `url`.
fn query_value(url: &str, name: &str) -> String {
    let query = url.split_once('?').map_or("", |(_, query)| query);
    query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .find(|(key, _)| *key == name)
        .map(|(_, value)| decode_component(value))
        .unwrap_or_default()
}

fn decode_component(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'%' if index + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).unwrap_or("");
                out.push(u8::from_str_radix(hex, 16).unwrap_or(b'?'));
                index += 3;
            }
            b'+' => {
                out.push(b' ');
                index += 1;
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

async fn capture(page: &Page, name: &str) -> Result<(), Error> {
    page.evaluate("document.fonts.ready.then(() => true)")
        .await?;
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("ui-evidence");
    let png = page.screenshot().await?;
    std::fs::create_dir_all(&dir)
        .and_then(|()| std::fs::write(dir.join(name), png))
        .map_err(|error| Error::Protocol(format!("{}: {error}", dir.display())))
}

/// No horizontal page scroll at every supported width; captures at 320 and 1440.
async fn responsive(page: &Page, name: &str) -> Result<(), Error> {
    for width in WIDTHS {
        page.set_viewport(width, 900, 1.0).await?;
        let widths = page
            .evaluate(
                "({ page: document.documentElement.clientWidth, content: document.documentElement.scrollWidth })",
            )
            .await?;
        let page_width = widths["page"].as_u64().unwrap_or(0);
        let content = widths["content"].as_u64().unwrap_or(u64::MAX);
        assert!(content <= page_width + 1, "{name} at {width}: {widths}");
        if width == 320 || width == 1440 {
            capture(page, &format!("layout-access-{name}-{width}.png")).await?;
        }
    }
    page.set_viewport(1440, 900, 1.0).await
}

async fn look(page: &Page, layout: &str, theme: &str) -> Result<(), Error> {
    let root = page.locator("html");
    expect(&root)
        .to_have_attribute("data-workspace-layout", layout)
        .await?;
    expect(&root).to_have_attribute("data-theme", theme).await
}

async fn wait_for_return(page: &Page, origin: &str, key: &str) -> Result<String, Error> {
    page.wait_for_function(
        "([origin, key]) => location.href.startsWith(origin) && new URL(location.href).searchParams.has(key)",
        &[json!([origin, key])],
    )
    .await?;
    Ok(page.url())
}

async fn member_consent(t: Ctx) -> Result<(), Error> {
    let access = AccessServer::start(&t).await?;
    let member = access.member("consent").await?;
    access
        .appearance(
            &member,
            json!({"workspaceLayout": "studio", "studioTheme": "dark"}),
        )
        .await?;
    let redirect = format!("{}/layout-access-callback", t.base_url());
    let client = access.register("Field Desk", &redirect).await?;
    let page = t.page_as(member.clone()).await?;
    page.set_viewport(1440, 900, 1.0).await?;

    let response = page
        .goto(&access.url(&access.authorize_path(&client, &redirect, "artifacts:read", "s1")))
        .await?
        .expect("consent response");
    assert_eq!(response.status, 200);
    let policy = response
        .header("content-security-policy")
        .unwrap_or_default();
    assert!(policy.contains("default-src 'none'"), "{policy}");
    assert!(
        policy.contains(&format!("form-action 'self' {}", t.base_url())),
        "{policy}"
    );
    look(&page, "studio", "dark").await?;
    expect(
        &page.get_by_role(
            Role::new("heading").exact_name("Allow Field Desk to use your artifacts?"),
        ),
    )
    .to_be_visible()
    .await?;
    expect(&page.locator(".oauth-origin"))
        .to_have_text(t.base_url())
        .await?;
    expect(&page.locator(".oauth-fixed"))
        .to_have_text(access.org.as_str())
        .await?;
    expect(&page.locator(".oauth-scopes code"))
        .to_have_text("artifacts:read")
        .await?;
    responsive(&page, "consent-member-studio-dark").await?;
    assert!(page.page_errors().is_empty(), "{:?}", page.page_errors());

    // Keyboard: the first stop is Allow access.
    page.keyboard().press("Tab").await?;
    let allow = page.get_by_role(Role::new("button").exact_name("Allow access"));
    expect(&allow).to_be_focused().await?;
    page.keyboard().press("Enter").await?;
    let returned = wait_for_return(&page, t.base_url(), "code").await?;
    assert_eq!(query_value(&returned, "state"), "s1");
    assert_eq!(query_value(&returned, "iss"), access.server.base_url());
    let issued = access
        .exchange(&client, &redirect, &query_value(&returned, "code"))
        .await?;
    assert_eq!(issued["scope"], "artifacts:read");

    // Deny is the second stop and returns the standard error to the client.
    page.goto(&access.url(&access.authorize_path(&client, &redirect, "artifacts:read", "s2")))
        .await?;
    page.keyboard().press("Tab").await?;
    page.keyboard().press("Tab").await?;
    expect(&page.get_by_role(Role::new("button").exact_name("Deny")))
        .to_be_focused()
        .await?;
    page.keyboard().press("Enter").await?;
    let denied = wait_for_return(&page, t.base_url(), "error").await?;
    assert_eq!(query_value(&denied, "error"), "access_denied");
    assert_eq!(query_value(&denied, "state"), "s2");

    // The same member in Library light sees the gateway card.
    access
        .appearance(
            &member,
            json!({"workspaceLayout": "library", "libraryTheme": "light"}),
        )
        .await?;
    page.goto(&access.url(&access.authorize_path(&client, &redirect, "artifacts:read", "s3")))
        .await?;
    look(&page, "library", "light").await?;
    responsive(&page, "consent-member-library-light").await?;

    // A redirect that is not registered never leaves the server, and the error is a page.
    let response = page
        .goto(&access.url(&access.authorize_path(
            &client,
            "http://127.0.0.1:9/elsewhere",
            "artifacts:read",
            "s4",
        )))
        .await?
        .expect("message response");
    assert_eq!(response.status, 400);
    assert!(page.url().starts_with(access.server.base_url()));
    expect(&page.get_by_role(Role::new("heading").exact_name("This request cannot continue")))
        .to_be_visible()
        .await?;
    expect(&page.locator("#gateway-message"))
        .to_contain_text("redirect")
        .await?;
    expect(&page.get_by_role(Role::new("link").exact_name("Review connected apps")))
        .to_have_attribute("href", "/settings/oauth")
        .await?;
    responsive(&page, "message-error-library-light").await?;
    access.server.stop().await;
    Ok(())
}

async fn administrator_consent(t: Ctx) -> Result<(), Error> {
    let access = AccessServer::start(&t).await?;
    let admin = Identity::email(ADMIN_EMAIL);
    access
        .appearance(
            &admin,
            json!({"workspaceLayout": "library", "libraryTheme": "dark"}),
        )
        .await?;
    let redirect = format!("{}/layout-access-admin", t.base_url());
    let client = access.register("Ops Console", &redirect).await?;
    let page = t.page_as(admin.clone()).await?;
    page.set_viewport(1440, 900, 1.0).await?;
    page.goto(&access.url(&access.authorize_path(
        &client,
        &redirect,
        "artifacts:read artifacts:publish",
        "a1",
    )))
    .await?;
    look(&page, "library", "dark").await?;
    let select = page.get_by_label("Organization");
    expect(&select).to_have_value("").await?;
    expect(&select)
        .to_have_attribute("aria-describedby", "oauth-org-note")
        .await?;
    expect(&page.locator(".oauth-warning"))
        .to_contain_text("other people published")
        .await?;
    responsive(&page, "consent-admin-library-dark").await?;

    // Allow without an organization is blocked by the browser and the request stays open.
    page.keyboard().press("Tab").await?;
    expect(&select).to_be_focused().await?;
    page.keyboard().press("Tab").await?;
    expect(&page.get_by_role(Role::new("button").exact_name("Allow access")))
        .to_be_focused()
        .await?;
    let before = page.url();
    page.keyboard().press("Enter").await?;
    expect(&select).to_be_focused().await?;
    assert_eq!(page.url(), before);
    let validity = select
        .evaluate(
            "select => ({ missing: select.validity.valueMissing, message: select.validationMessage })",
            Value::Null,
        )
        .await?;
    assert_eq!(validity["missing"], json!(true), "{validity}");
    assert!(
        !validity["message"].as_str().unwrap_or_default().is_empty(),
        "{validity}"
    );
    capture(&page, "layout-access-consent-admin-invalid-1440.png").await?;

    // Deny needs no organization.
    page.get_by_role(Role::new("button").exact_name("Deny"))
        .click()
        .await?;
    let denied = wait_for_return(&page, t.base_url(), "error").await?;
    assert_eq!(query_value(&denied, "error"), "access_denied");

    // Choosing one organization approves the request for that organization only.
    page.goto(&access.url(&access.authorize_path(&client, &redirect, "artifacts:read", "a2")))
        .await?;
    page.get_by_label("Organization")
        .select_option(&[access.org.as_str()])
        .await?;
    page.get_by_role(Role::new("button").exact_name("Allow access"))
        .click()
        .await?;
    let returned = wait_for_return(&page, t.base_url(), "code").await?;
    assert_eq!(query_value(&returned, "state"), "a2");
    access
        .exchange(&client, &redirect, &query_value(&returned, "code"))
        .await?;
    page.goto(&access.url("/settings/oauth")).await?;
    expect(&page.locator(".access-identity small"))
        .to_have_text("Admin")
        .await?;
    expect(&page.locator(".access-grant dd").first())
        .to_have_text(access.org.as_str())
        .await?;
    responsive(&page, "connected-apps-admin-library-dark").await?;
    access.server.stop().await;
    Ok(())
}

async fn connected_apps(t: Ctx) -> Result<(), Error> {
    let access = AccessServer::start(&t).await?;
    let member = access.member("apps").await?;
    let peer = access.member("peer").await?;
    let redirect = format!("{}/layout-access-apps", t.base_url());
    let client = access.register("Trail Reader", &redirect).await?;
    let issued = access.grant_over_http(&member, &client, &redirect).await?;
    access.grant_over_http(&peer, &client, &redirect).await?;
    assert!(issued["access_token"].is_string());

    // Personal settings → Connected apps is the account route into this page.
    let page = t.page_as(member.clone()).await?;
    page.set_viewport(1440, 900, 1.0).await?;
    page.goto(&access.url("/?browse=1")).await?;
    page.locator("[data-open-personal]").first().click().await?;
    expect(&page.locator("[data-ui=personal-settings]"))
        .to_be_visible()
        .await?;
    page.locator(r#"#account-appearance [data-ui="connected-apps"]"#)
        .click()
        .await?;
    page.wait_for_function(
        "() => location.pathname === '/settings/oauth' && document.readyState === 'complete'",
        &[],
    )
    .await?;
    expect(&page.get_by_role(Role::new("heading").exact_name("Connected apps")))
        .to_be_visible()
        .await?;
    // Only this member's grant is listed.
    let grants = page.locator(".access-grant");
    expect(&grants).to_have_count(1).await?;
    expect(&grants.locator(".access-grant-head > h2"))
        .to_have_text("Trail Reader")
        .await?;
    expect(&page.locator(".access-identity"))
        .to_have_attribute(
            "title",
            match &member {
                Identity::Email(email) => email.as_str(),
                _ => "",
            },
        )
        .await?;
    let peer_html = access.grants_html(&peer).await?.text();
    assert_eq!(peer_html.matches("data-grant-id=").count(), 1);
    let own_id = grants
        .get_attribute("data-grant-id")
        .await?
        .unwrap_or_default();
    assert!(!own_id.is_empty());
    assert!(
        !peer_html.contains(&own_id),
        "another subject's page must not list this grant"
    );

    for (layout, theme) in [
        ("library", "light"),
        ("library", "dark"),
        ("studio", "light"),
        ("studio", "dark"),
    ] {
        let theme_key = if layout == "library" {
            "libraryTheme"
        } else {
            "studioTheme"
        };
        access
            .appearance(
                &member,
                json!({"workspaceLayout": layout, theme_key: theme}),
            )
            .await?;
        page.reload().await?;
        look(&page, layout, theme).await?;
        expect(&page.locator(".access-account .go"))
            .to_have_attribute("href", "/?browse=1")
            .await?;
        expect(&page.locator(".personal-tabs [aria-current=page]"))
            .to_have_text("Connected apps")
            .await?;
        responsive(&page, &format!("connected-apps-{layout}-{theme}")).await?;
    }

    // Keep a stale copy of the revoke form to prove the safe error after revocation.
    let stale = t.page_as(member.clone()).await?;
    stale.goto(&access.url("/settings/oauth")).await?;

    // Keyboard revoke: open the confirmation, then Disconnect.
    let summary = page.locator("[data-open-revoke]");
    summary.focus().await?;
    page.keyboard().press("Enter").await?;
    expect(&page.locator("dialog.artifact-confirm-dialog"))
        .to_have_attribute_present("open")
        .await?;
    capture(&page, "layout-access-connected-apps-confirm-1440.png").await?;
    page.keyboard().press("Tab").await?;
    expect(&page.get_by_role(Role::new("button").exact_name("Cancel")))
        .to_be_focused()
        .await?;
    page.keyboard().press("Tab").await?;
    let disconnect = page.get_by_role(Role::new("button").exact_name("Disconnect"));
    expect(&disconnect).to_be_focused().await?;
    page.keyboard().press("Enter").await?;
    let flash = page.locator(r#"[data-ui="oauth-revoked"]"#);
    expect(&flash).to_have_attribute("role", "status").await?;
    expect(&flash).to_contain_text("disconnected").await?;
    expect(&page.locator(r#"[data-ui="oauth-empty"]"#))
        .to_be_visible()
        .await?;
    assert_eq!(query_value(&page.url(), "revoked"), "1");
    assert_eq!(query_value(&page.url(), "return_to"), "/?browse=1");
    responsive(&page, "connected-apps-revoked-studio-dark").await?;

    // The revoked token stops working; the other subject's grant is untouched.
    let refused = Client::new(access.server.base_url(), &[])
        .send(
            "POST",
            "/mcp",
            Some(Body::Json(json!({
                "jsonrpc": "2.0", "id": 1, "method": "tools/list"
            }))),
            &[(
                "authorization",
                &format!("Bearer {}", issued["access_token"].as_str().unwrap_or("")),
            )],
        )
        .await?;
    assert_eq!(refused.status, 401, "{}", refused.text());
    let peer_html = access.grants_html(&peer).await?.text();
    assert_eq!(peer_html.matches("data-grant-id=").count(), 1);

    // A stale revoke answers with an accessible error page instead of a redirect.
    stale.locator("[data-open-revoke]").click().await?;
    stale
        .get_by_role(Role::new("button").exact_name("Disconnect"))
        .click()
        .await?;
    expect(&stale.get_by_role(Role::new("heading").exact_name("The app was not revoked")))
        .to_be_visible()
        .await?;
    expect(&stale.locator(".kicker"))
        .to_have_text("Connected apps")
        .await?;
    look(&stale, "studio", "dark").await?;
    responsive(&stale, "connected-apps-revoke-error-studio-dark").await?;
    access.server.stop().await;
    Ok(())
}

async fn entry_gateways(t: Ctx) -> Result<(), Error> {
    for theme in ["light", "dark"] {
        let page = t.page_as(Identity::Anonymous).await?;
        page.add_init_script(&format!(
            "try {{ localStorage.setItem('artifact-theme', '{theme}'); }} catch (_error) {{}}"
        ))
        .await?;
        page.set_viewport(1440, 900, 1.0).await?;
        let response = page.goto("/").await?.expect("sign-in response");
        assert_eq!(response.status, 403);
        expect(&page.locator("html"))
            .to_have_attribute("data-theme", theme)
            .await?;
        expect(&page.locator(r#"main[data-ui="sign-in"]"#))
            .to_be_visible()
            .await?;
        expect(&page.get_by_role(Role::new("heading").level(1)))
            .to_have_text("Sign in to view your organization’s artifacts.")
            .await?;
        page.keyboard().press("Tab").await?;
        expect(&page.get_by_role(Role::new("link").exact_name("Sign in")))
            .to_be_focused()
            .await?;
        responsive(&page, &format!("sign-in-{theme}")).await?;
    }

    // The Access handoff needs Cloudflare Access JWT mode. It never contacts the team domain:
    // the retry happens before any assertion is checked.
    let binary = binary_from_env()
        .map_err(Error::Launch)?
        .ok_or_else(|| Error::Launch("ARTIFACT_MCP_BIN is not set".into()))?;
    let mut options = ServerOptions::new(binary);
    options.env.extend([
        (
            "CF_ACCESS_TEAM_DOMAIN".into(),
            "layout-access.invalid".into(),
        ),
        ("CF_ACCESS_AUD".into(), "layout-access-aud".into()),
    ]);
    let jwt = Server::start(&options).await?;
    for theme in ["light", "dark"] {
        let page = t.page_as(Identity::Anonymous).await?;
        page.add_init_script(&format!(
            "try {{ localStorage.setItem('artifact-theme', '{theme}'); }} catch (_error) {{}}"
        ))
        .await?;
        page.command(
            "Network.setCookie",
            json!({"name": "CF_Authorization", "value": "layout-access", "url": jwt.base_url()}),
        )
        .await?;
        // Hold the one follow-up navigation so the handoff stays on screen.
        let retries = Arc::new(AtomicUsize::new(0));
        let seen = Arc::clone(&retries);
        page.route_glob("**/*cf_access_retry=1*", move |route| {
            seen.fetch_add(1, Ordering::SeqCst);
            async move {
                route
                    .fulfill(Response::new(204, "text/plain", Vec::new()))
                    .await
            }
        })
        .await?;
        page.set_viewport(1440, 900, 1.0).await?;
        let response = page
            .goto(&format!("{}/", jwt.base_url()))
            .await?
            .expect("handoff response");
        assert_eq!(response.status, 200);
        assert_eq!(
            response.header("cache-control"),
            Some("no-store, no-transform")
        );
        assert!(response.header("etag").is_none());
        expect(&page.locator(r#"main[data-ui="access-handoff"]"#))
            .to_be_visible()
            .await?;
        expect(&page.locator("html"))
            .to_have_attribute("data-theme", theme)
            .await?;
        expect(&page.locator(r#"meta[http-equiv="refresh"]"#))
            .to_have_attribute("content", "0;url=/?cf_access_retry=1")
            .await?;
        let link =
            page.get_by_role(Role::new("link").exact_name("Continue if the page does not reload"));
        expect(&link)
            .to_have_attribute("href", "/?cf_access_retry=1")
            .await?;
        expect(&page.locator("#gateway-status"))
            .to_have_attribute("role", "status")
            .await?;
        // The page continues once, to the marked target, without leaving the handoff early.
        for _ in 0..50 {
            if retries.load(Ordering::SeqCst) > 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(retries.load(Ordering::SeqCst), 1);
        responsive(&page, &format!("handoff-{theme}")).await?;
        expect(&page.locator(r#"main[data-ui="access-handoff"]"#))
            .to_be_visible()
            .await?;
    }
    jwt.stop().await;
    Ok(())
}

async fn disabled_server(t: Ctx) -> Result<(), Error> {
    let identity = Identity::email(format!("access-off-{}@example.test", unique_suffix()));
    let enrolled = t
        .api(
            "POST",
            &format!("/settings/orgs/{}/emails", encode_component(&t.org)),
            Some(json!({"email": match &identity { Identity::Email(email) => email.clone(), _ => String::new() }})),
        )
        .await?;
    assert_eq!(enrolled.status, 200, "{}", enrolled.text());
    let grants = t.request_as(&identity).get("/settings/oauth").await?;
    assert_eq!(grants.status, 404);
    let consent = t
        .request_as(&identity)
        .get("/oauth/authorize?client_id=absent")
        .await?;
    assert_eq!(consent.status, 404);
    let page = t.page_as(identity).await?;
    page.goto("/?browse=1").await?;
    page.locator("[data-open-personal]").first().click().await?;
    expect(&page.locator("#account-appearance"))
        .to_be_visible()
        .await?;
    expect(&page.locator(r#"[data-ui="connected-apps"]"#))
        .to_have_count(0)
        .await?;
    Ok(())
}
