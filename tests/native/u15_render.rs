use std::collections::BTreeMap;

use artifact_mcp::{
    config::AppConfig,
    model::{
        ArtifactId, ArtifactMeta, ClientId, EmailAddress, Feedback, FeedbackAuthor, FeedbackId,
        OrgArtifacts, OrgId, Organization, PublisherKeySummary, Reaction, Timestamp, ViewCounts,
        Viewer, ViewerNotification, WebhookEvent, WebhookId, WebhookSummary,
    },
    ports::PageRenderer,
    render::{
        portal::{
            AskamaPageRenderer, artifact_install_name, artifact_install_short_name, js_literal,
        },
        view_models::{
            ArtifactNavigation, GalleryCards, GalleryView, SettingsOrganization, SettingsView,
            ShellView,
        },
    },
    security::access::AccessPolicy,
};

#[test]
fn standalone_pages_autoescape_request_derived_values() {
    let renderer = AskamaPageRenderer::from_config(&AppConfig::default());
    let attack = r#"</script><img src=x onerror='alert(1)'>&\"\u{2028}🎉"#;

    let not_found = renderer.not_found(Some(attack)).expect("render not found");
    assert!(!not_found.contains(attack));
    assert!(not_found.contains("&#60;/script&#62;&#60;img"));
    assert!(not_found.contains("&#39;alert(1)&#39;"));

    let retry = renderer.access_retry(attack).expect("render access retry");
    assert!(!retry.contains(&format!(r#"href="{attack}""#)));
    assert!(retry.contains("&#60;/script&#62;&#60;img"));
    assert!(retry.contains("&#38;\\&#34;"));

    let signed_out = renderer.not_signed_in().expect("render signed-out page");
    assert!(signed_out.contains("Sign in to view your organization’s artifacts."));
}

#[test]
fn standalone_pages_keep_the_saved_theme_and_access_contracts() {
    let renderer = AskamaPageRenderer::from_config(&AppConfig::default());
    let pages = [
        renderer.not_found(None).expect("render not found"),
        renderer.not_signed_in().expect("render signed-out page"),
        renderer
            .access_retry("/artifact?cf_access_retry=1")
            .expect("render retry page"),
    ];

    for page in &pages {
        assert!(page.contains("artifact-theme"));
        assert!(page.contains(":root[data-theme=\"dark\"]"));
        assert!(page.contains("min-height:100dvh"));
        assert!(page.contains("@media(forced-colors:active)"));
        assert!(page.contains("class=\"brand\""));
        assert!(page.contains("class=\"mark\""));
    }
    assert!(pages[2].contains("content=\"0;url=/artifact?cf_access_retry=1\""));
    assert!(pages[2].contains("href=\"/artifact?cf_access_retry=1\""));
}

#[test]
fn gallery_renders_fixed_clock_state_and_escapes_hostile_metadata() {
    let renderer = AskamaPageRenderer::with_fixed_clock(&AppConfig::default(), 0);
    let attack = "</script>\"&\u{2028}🎉";
    let artifact = ArtifactMeta {
        title: attack.to_owned(),
        description: format!("description {attack}"),
        bytes: 1_310_720,
        created_at: Timestamp("1970-01-01 00:00:00".to_owned()),
        updated_at: Timestamp("1970-01-01 00:00:00".to_owned()),
        uploader_label: "Publisher \"One\"".to_owned(),
        revision: 3,
        category: "Reports".to_owned(),
        body_sha256: "deadbeefcafebabe".to_owned(),
        ..ArtifactMeta::fixture("artifact1234", "acme🎉")
    };
    let notification = ViewerNotification {
        id: FeedbackId::from("feedback-1"),
        artifact_id: artifact.id.clone(),
        artifact_title: attack.to_owned(),
        org: artifact.org.clone(),
        body: format!("note {attack}"),
        author: FeedbackAuthor::Artifact {
            viewer_email: EmailAddress::from("author@example.test"),
        },
        created_at: Timestamp("1970-01-01 00:00:00".to_owned()),
        parent_id: None,
        resolved: false,
        has_anchor: false,
        artifact_revision: 2,
        has_replies: true,
        unread: true,
    };
    let view = GalleryView {
        cards: GalleryCards::All,
        account: Default::default(),
        viewer: Viewer {
            email: Some(EmailAddress::from("viewer@example.test")),
            org: Some(artifact.org.clone()),
            is_admin: false,
        },
        sections: vec![OrgArtifacts {
            org: artifact.org.clone(),
            items: vec![artifact],
        }],
        reactions: BTreeMap::new(),
        sentiment: BTreeMap::new(),
        tidy: BTreeMap::new(),
        view_counts: BTreeMap::new(),
        org_colors: BTreeMap::new(),
        org_categories: BTreeMap::from([(
            OrgId::from("acme🎉"),
            vec!["Reports".to_owned(), "Runbooks".to_owned()],
        )]),
        notifications: vec![notification],
        unread_notifications: 1,
    };

    let html = renderer.gallery(&view).expect("render gallery");
    assert!(!html.contains("</script>\"&"));
    assert!(html.contains("&#60;/script&#62;"));
    assert!(html.contains("1.3 MB"));
    assert!(html.contains("Just now"));
    assert!(html.contains("/thumbnails/artifact1234?v=deadbeefcafebabe"));
    assert!(html.contains("Replied · v2"));
    assert!(html.contains("notif-preview"));
    assert!(html.contains("/gallery.js\"></script>"));
    assert!(!html.contains("markNotificationsSeen"));
    assert!(html.contains("<option value=\"Runbooks\">Runbooks (0)</option>"));
    assert!(html.contains("data-category=\"Reports\""));
    assert_eq!(
        html.matches("<template id=\"card-menu-template\"").count(),
        1
    );
    assert!(!html.contains("<option value=\"Reports\" selected>Reports</option>"));
    // The library installs as the general app.
    assert!(html.contains(
        "<link rel=\"manifest\" href=\"/manifest.webmanifest\" crossorigin=\"use-credentials\">"
    ));
    assert!(html.contains("<meta name=\"apple-mobile-web-app-title\" content=\"Artifacts\">"));
}

#[test]
fn artifact_install_names_are_trimmed_sanitized_and_bounded() {
    assert_eq!(artifact_install_name("  Plain title  "), "Plain title");
    assert_eq!(
        artifact_install_name("\u{0}Tab\tand\u{9f}C1\u{7f}"),
        "TabandC1"
    );
    assert_eq!(artifact_install_name(&"x".repeat(80)), "x".repeat(60));
    assert_eq!(artifact_install_name(" \u{1}\n\u{3000} "), "Artifact");
    assert_eq!(
        artifact_install_short_name("Quarterly planning board"),
        "Quarterly pl"
    );
    assert_eq!(
        artifact_install_short_name("Daily  standup"),
        "Daily  stand"
    );
    assert_eq!(artifact_install_short_name("Weekly notes"), "Weekly notes");
    assert_eq!(artifact_install_short_name("Ten chars   tail"), "Ten chars");
    assert_eq!(
        artifact_install_short_name(&"\u{1F600}".repeat(20)),
        "\u{1F600}".repeat(12)
    );
    assert_eq!(artifact_install_short_name(""), "Artifact");
}

#[test]
fn settings_renders_management_surfaces_without_trusting_runtime_values() {
    let renderer = AskamaPageRenderer::default();
    let attack = "</script>\"&\u{2029}🎉";
    let org = Organization {
        name: OrgId::from("legacy.example"),
        label: attack.to_owned(),
        color: Some("#123456".to_owned()),
        created_at: None,
        domains: vec![format!("domain-{attack}")],
        emails: vec![format!("person+{attack}@example.test")],
        categories: vec![format!("category-{attack}")],
        key_count: 1,
    };
    let view = SettingsView {
        account: Default::default(),
        viewer: Viewer {
            email: Some(EmailAddress::from(format!("admin+{attack}@example.test"))),
            org: Some(OrgId::from("admin")),
            is_admin: true,
        },
        keys: vec![PublisherKeySummary {
            client_id: ClientId::from("publisher"),
            org: org.name.clone(),
            label: attack.to_owned(),
            role: "author".to_owned(),
            owner_email: None,
            created_at: Timestamp("2026-07-21 12:00:00".to_owned()),
            revoked_at: None,
        }],
        organizations: vec![SettingsOrganization {
            organization: org,
            webhooks: vec![WebhookSummary {
                id: WebhookId::from("webhook-1"),
                paused: false,
                label: attack.to_owned(),
                events: vec![WebhookEvent::Published, WebhookEvent::Feedback],
                url: format!("https://masked.invalid/{attack}"),
                last_ok_at: None,
                last_error: None,
            }],
        }],
    };

    let html = renderer.settings(&view).expect("render settings");
    assert!(!html.contains("</script>\"&"));
    assert!(html.contains("&#60;/script&#62;"));
    assert!(html.contains("Specific emails"));
    assert!(html.contains("class=\"chip-value\""));
    assert!(html.contains("Cloudflare Access Allow policy"));
    assert!(html.contains("Legacy domain-shaped organization"));
    assert!(html.contains("data-event=\"published\""));
    assert!(html.contains("function saveColor"));
    assert!(html.contains("data-ui=\"app-frame\""));
    assert!(html.contains("data-ui=\"nav-artifacts\""));
    assert!(html.contains("data-ui=\"nav-administration\" aria-current=\"page\""));
    assert!(html.contains("href=\"/starters?catalog=1\""));
    assert!(html.contains("href=\"#settings-content\""));
    assert!(html.contains(
        "id=\"settings-content\" class=\"workspace-content settings-main\" tabindex=\"-1\""
    ));
    assert_eq!(html.matches("id=\"theme\"").count(), 1);
    assert!(html.contains("class=\"key-edit\""));
    assert!(html.contains("data-owner=\"\""));
    assert!(html.contains("<span>webhooks</span>"));
    assert!(html.contains("id=\"webhook-total\">1</strong>"));
    assert!(html.contains("function adjustWebhookTotal"));
    assert!(html.contains("data-label=\"Owner\" class=\"key-owner\""));
    assert!(html.contains("Not assigned"));
    assert!(html.contains("#notification-panels{display:grid;grid-template-columns:"));
    assert!(html.contains("Save changes"));
    assert!(!html.contains("<span>Gallery</span>"));
}

#[test]
fn viewer_shell_uses_the_single_js_encoder_and_exact_opaque_origin_sandbox() {
    let renderer = AskamaPageRenderer::default();
    let attack = "</script>\"'&<>\u{2028}\u{2029}🎉";
    let viewer = Viewer {
        email: Some(EmailAddress::from(attack)),
        org: Some(OrgId::from("acme")),
        is_admin: false,
    };
    let meta = ArtifactMeta {
        title: attack.to_owned(),
        description: attack.to_owned(),
        bytes: 42,
        created_at: Timestamp("2026-07-21 12:00:00".to_owned()),
        updated_at: Timestamp("2026-07-21 12:00:00".to_owned()),
        uploader_label: attack.to_owned(),
        owner_email: Some(attack.to_owned()),
        revision: 3,
        category: attack.to_owned(),
        body_sha256: "deadbeefcafebabe000000000000000000000000000000000000000000000000".to_owned(),
        ..ArtifactMeta::fixture("artifact1234", "acme")
    };
    let authorized =
        AccessPolicy::authorize_viewer(&viewer, Some(meta)).expect("same-org authorization");
    let feedback = Feedback {
        id: FeedbackId::from("feedback-1"),
        artifact_id: ArtifactId::from("artifact1234"),
        org: OrgId::from("acme"),
        parent_id: None,
        viewer_email: Some(EmailAddress::from(attack)),
        author: FeedbackAuthor::Artifact {
            viewer_email: EmailAddress::from(attack),
        },
        body: attack.to_owned(),
        artifact_revision: 3,
        anchor_path: Some(attack.to_owned()),
        anchor_x: Some(0.1),
        anchor_y: Some(0.2),
        anchor_w: Some(0.3),
        anchor_h: Some(0.4),
        anchor_approx: false,
        anchor_page: Some(attack.to_owned()),
        anchor_kind: None,
        anchor_node_id: None,
        anchor_quote: None,
        anchor_version: 1,
        created_at: Timestamp("2026-07-21 12:00:00".to_owned()),
        resolved_at: None,
        resolved_by: None,
        external_created_at: None,
        external_edited_at: None,
        external_deleted_at: None,
    };
    let view = ShellView {
        inspector_only: false,
        account: Default::default(),
        categories: vec!["Field & Travel".into()],
        artifact: authorized,
        navigation: ArtifactNavigation {
            previous_id: Some(ArtifactId::from("newer123456")),
            next_id: Some(ArtifactId::from("older123456")),
            index: 2,
            total: 4,
        },
        reaction: Reaction {
            favorite: 1,
            vote: -1,
        },
        feedback: vec![feedback],
        view_counts: ViewCounts {
            views: 5,
            unique_viewers: 2,
            last_viewed_at: None,
        },
        viewers: None,
        viewer,
        viewer_display_name: None,
        org_accent: Some("#123456".to_owned()),
        cast_enabled: true,
    };

    assert_eq!(
        js_literal("<>&\u{2028}\u{2029}\"🎉"),
        "\"\\u003c\\u003e\\u0026\\u2028\\u2029\\\"🎉\""
    );
    let html = renderer.shell(&view).expect("render viewer shell");
    assert!(!html.contains("vdetails-owner"));
    let mut admin = view.clone();
    admin.viewer.is_admin = true;
    admin.inspector_only = true;
    let details = renderer.shell(&admin).expect("admin inspector");
    assert!(details.contains("vdetails-owner"));
    assert!(details.contains("Owner · &#60;/script&#62;"));
    assert!(html.contains("data-cast-enabled=\"1\""));
    assert!(html.contains("<option>Field &#38; Travel</option>"));
    // Installing from the viewer page installs this artifact, named after its escaped title.
    assert!(html.contains(
        "<link rel=\"manifest\" href=\"/artifact1234/manifest.webmanifest\" crossorigin=\"use-credentials\">"
    ));
    assert!(!html.contains("href=\"/manifest.webmanifest\""));
    assert!(html.contains(
        "<meta name=\"apple-mobile-web-app-title\" content=\"&#60;/script&#62;&#34;&#39;&#38;&#60;&#62;\u{2028}\u{2029}🎉\">"
    ));
    assert!(html.contains(
        "/raw/artifact1234?anchor=1&#38;reader=1&#38;cast-pin=3.deadbeefcafebabe000000000000000000000000000000000000000000000000"
    ));
    assert!(
        html.find("type: 'cast:host-init'").unwrap()
            < html.find("nativeFetch=window.fetch").unwrap()
    );
    assert!(html.contains("sandbox=\"allow-scripts allow-popups allow-forms allow-modals\""));
    // The frame may enter full screen (video players); the sandbox is unchanged.
    assert!(html.contains(
        "sandbox=\"allow-scripts allow-popups allow-forms allow-modals\" allow=\"fullscreen\""
    ));
    assert!(!html.contains("allow-same-origin"));
    assert!(!html.contains("</script>\"'&<>"));
    assert!(html.contains("\\u003c/script\\u003e"));
    assert!(html.contains("anchor:repaint"));
    assert!(html.contains("type!=='anchor:ready'&&data.type!=='anchor:picked'&&data.type!=='anchor:positions'&&data.type!=='anchor:navigate'"));
    assert!(html.contains("url.protocol==='http:'||url.protocol==='https:'"));
    assert!(html.contains("outboundHost.textContent=url.host"));
    assert!(html.contains("window.open(url.href,'_blank','noopener')"));
    let broker_start = html
        .find("function parseOutboundHref")
        .expect("shell contains outbound-link broker");
    let broker_tail = &html[broker_start..];
    let outbound_broker = &broker_tail[..broker_tail
        .find("window.addEventListener('message'")
        .expect("broker runs before its iframe message handler")];
    assert!(!outbound_broker.contains("innerHTML"));
    assert!(html.contains("data-thread-id=\"feedback-1\""));
    assert!(html.contains("id=\"vdelete-trigger\""));
    assert!(html.contains("id=\"delete-dialog\""));
    assert!(html.contains("id=\"vheading\""));
    assert!(!html.contains("id=\"vtitle-toggle\""));
    assert!(html.contains("id=\"vcomment-toggle\""));
    assert!(html.contains("id=\"vcomment-toggle\" type=\"button\" title=\"Pin a note to a place in the artifact\" aria-pressed=\"false\"><svg"));
    assert!(html.contains("<span>Pin a note</span></button>"));
    assert!(html.contains("id=\"vexpand\" type=\"button\" aria-pressed=\"false\""));
    assert!(html.contains("id=\"vpresent\" type=\"button\""));
    assert!(html.contains("id=\"vcompare-frame\" title=\""));
    assert!(html.contains(
        "sandbox=\"allow-scripts\" referrerpolicy=\"no-referrer\" tabindex=\"-1\"></iframe>"
    ));
    // The comparison frame stays empty until a viewer opens Compare.
    let compare = &html[html.find("id=\"vcompare-frame\"").expect("compare frame")..];
    assert!(!compare[..compare.find("</iframe>").expect("compare frame end")].contains(" src="));
    assert!(html.contains("id=\"vshare-toggle\""));
    assert!(html.contains("id=\"vmore-menu\" role=\"menu\""));
    assert!(html.contains("title=\"Back to Library\""));
    assert!(html.contains(r#"data-act="down" type="button" aria-pressed="true""#));
}

#[test]
fn fixed_clock_rendering_snapshot_matches_frozen_vectors() {
    let attack = "</script>\"&\u{2028}\u{2029}🎉";
    let sandbox = "allow-scripts allow-popups allow-forms allow-modals";
    let shell_src = "/raw/artifact1234?anchor=1&reader=1&v=deadbeefcafe";
    let viewer_literal = r#""\u003c/script\u003e\"\u0026\u2028\u2029🎉""#;
    let feedback_literal = concat!(
        r#""[{\"id\":\"feedback-1\",\"parent_id\":null,"#,
        r#"\"viewer_email\":\"\u003c/script\u003e\\\"\u0026\u2028\u2029🎉\","#,
        r#"\"author_source\":null,\"external_author_display\":null,"#,
        r#"\"body\":\"\u003c/script\u003e\\\"\u0026\u2028\u2029🎉\","#,
        r#"\"created_at\":\"1970-01-01 00:00:00\",\"resolved_at\":null,"#,
        r#"\"anchor_path\":\"\u003c/script\u003e\\\"\u0026\u2028\u2029🎉\","#,
        r#"\"anchor_x\":0.1,\"anchor_y\":0.2,\"anchor_w\":0.3,\"anchor_h\":0.4,"#,
        r#"\"anchor_approx\":false,"#,
        r#"\"anchor_page\":\"\u003c/script\u003e\\\"\u0026\u2028\u2029🎉\","#,
        r#"\"anchor_page_stale\":false,\"anchor_kind\":null,\"anchor_node_id\":null,"#,
        r#"\"anchor_quote\":null,\"anchor_version\":1,\"artifact_revision\":3}]""#,
    );
    let thumbnail_src = "/thumbnails/artifact1234?v=deadbeefcafebabe&view=gallery720";
    let org_color = "hsl(321 68% 52%)";
    let notification_href = "/artifact1234?feedback=feedback-1";
    assert_eq!(js_literal(attack), viewer_literal);

    let renderer = AskamaPageRenderer::with_fixed_clock(&AppConfig::default(), 0);
    let viewer = Viewer {
        email: Some(EmailAddress::from(attack)),
        org: Some(OrgId::from("acme🎉")),
        is_admin: false,
    };
    let meta = parity_meta(attack);
    let authorized = AccessPolicy::authorize_viewer(&viewer, Some(meta.clone()))
        .expect("same-org parity fixture");
    let feedback = parity_feedback(attack);
    let shell = renderer
        .shell(&ShellView {
            inspector_only: false,
            account: Default::default(),
            categories: vec!["Field & Travel".into()],
            artifact: authorized,
            navigation: ArtifactNavigation {
                previous_id: Some(ArtifactId::from("newer123456")),
                next_id: Some(ArtifactId::from("older123456")),
                index: 2,
                total: 4,
            },
            reaction: Reaction {
                favorite: 1,
                vote: -1,
            },
            feedback: vec![feedback],
            view_counts: ViewCounts {
                views: 5,
                unique_viewers: 2,
                last_viewed_at: None,
            },
            viewers: None,
            viewer: viewer.clone(),
            viewer_display_name: None,
            org_accent: None,
            cast_enabled: false,
        })
        .expect("Rust shell parity fixture");
    assert!(shell.contains("data-cast-enabled=\"0\""));
    assert!(!shell.contains("type: 'cast:host-init'"));
    assert_eq!(html_attribute(&shell, "sandbox"), sandbox);
    assert_eq!(
        html_attribute_after(&shell, "id=\"vframe\"", "allow"),
        "fullscreen"
    );
    assert_eq!(
        decode_html_attribute(&html_attribute_after(&shell, "id=\"vframe\"", "src")),
        shell_src
    );
    assert_eq!(
        decode_html_attribute(&html_attribute_after(
            &shell,
            "id=\"viewer-devices-art\"",
            "data-src"
        )),
        thumbnail_src
    );
    assert_eq!(
        decode_html_attribute(&html_attribute(&shell, "data-viewer-email")),
        viewer_literal
    );
    assert_eq!(
        decode_html_attribute(&html_attribute(&shell, "data-feedback")),
        feedback_literal
    );

    let mut uncategorized = parity_meta("Uncategorized");
    uncategorized.id = ArtifactId::from("artifact5678");
    uncategorized.title = "Uncategorized".to_owned();
    uncategorized.description = String::new();
    uncategorized.bytes = 1;
    uncategorized.revision = 1;
    uncategorized.category = String::new();
    uncategorized.body_sha256 = String::new();
    let gallery_view = GalleryView {
        cards: GalleryCards::All,
        account: Default::default(),
        viewer,
        sections: vec![
            OrgArtifacts {
                org: OrgId::from("empty"),
                items: Vec::new(),
            },
            OrgArtifacts {
                org: OrgId::from("acme🎉"),
                items: vec![meta, uncategorized],
            },
        ],
        reactions: BTreeMap::new(),
        sentiment: BTreeMap::new(),
        tidy: BTreeMap::new(),
        view_counts: BTreeMap::new(),
        org_colors: BTreeMap::new(),
        org_categories: BTreeMap::new(),
        notifications: vec![ViewerNotification {
            id: FeedbackId::from("feedback-1"),
            artifact_id: ArtifactId::from("artifact1234"),
            artifact_title: attack.to_owned(),
            org: OrgId::from("acme🎉"),
            body: attack.to_owned(),
            author: FeedbackAuthor::Artifact {
                viewer_email: EmailAddress::from(attack),
            },
            created_at: Timestamp("1970-01-01 00:00:00".to_owned()),
            parent_id: None,
            resolved: false,
            has_anchor: false,
            artifact_revision: 2,
            has_replies: true,
            unread: true,
        }],
        unread_notifications: 1,
    };
    let gallery = renderer
        .gallery(&gallery_view)
        .expect("Rust gallery parity fixture");
    let admin_gallery = renderer
        .gallery(&GalleryView {
            cards: GalleryCards::All,
            account: Default::default(),
            viewer: Viewer {
                is_admin: true,
                ..gallery_view.viewer.clone()
            },
            ..gallery_view
        })
        .expect("Rust admin gallery parity fixture");
    assert_eq!(
        decode_html_attribute(&html_attribute(&gallery, "src")),
        thumbnail_src
    );
    assert!(!gallery.contains("id=\"org-filter\""));
    assert!(admin_gallery.contains("id=\"org-filter\""));
    assert!(gallery.contains("id=\"category-filter\""));
    assert!(gallery.contains("<option value=\"Reports\">Reports (1)</option>"));
    assert!(gallery.contains("<option value=\"\">Uncategorized (1)</option>"));
    assert!(gallery.contains("<h1 id=\"page-title\" tabindex=\"-1\">All artifacts</h1>"));
    assert_eq!(
        html_attributes_after(
            gallery.split("</main>").next().expect("gallery markup"),
            "<article class=\"card",
            "data-id"
        ),
        vec!["artifact1234", "artifact5678"]
    );
    assert!(gallery.contains(&format!("--org-k:{org_color};")));
    assert_eq!(
        html_attribute_after(&gallery, "<a class=\"notif-row", "href"),
        notification_href
    );
}

#[test]
fn shared_gallery_css_preserves_brand_and_organization_accents() {
    let css = include_str!("../../assets/portal.css");

    assert!(css.contains(".brand-mark{width:2.15rem;height:2.15rem;display:grid;place-items:center;border:1px solid var(--ink);font:600 1.25rem/1 var(--font-display);position:relative;background:var(--card)}"));
    assert!(css.contains(".brand-mark::after{content:\"\";position:absolute;inset:4px -5px -5px 4px;z-index:-1;border-radius:7px;background:var(--brass);pointer-events:none}"));
    assert!(css.contains(".card::before{content:\"\";position:absolute;left:0;top:0;bottom:0;width:4px;background:var(--org-k,var(--brass));z-index:3}"));
    assert!(!css.contains(".card::before{width:2px;background:var(--brass)}"));
    assert!(!css.contains(".nav-link.active{border-bottom-color:var(--brass)"));
    assert!(css.contains(".nav-link.active::after{background:var(--brass)}"));
    assert!(css.contains(
        "@media(forced-colors:active){.card::before,.nav-link.active::after{background:CanvasText}"
    ));
}

fn parity_meta(attack: &str) -> ArtifactMeta {
    ArtifactMeta {
        title: attack.to_owned(),
        description: attack.to_owned(),
        bytes: 1_310_720,
        created_at: Timestamp("1970-01-01 00:00:00".to_owned()),
        updated_at: Timestamp("1970-01-01 00:00:00".to_owned()),
        revision: 3,
        category: "Reports".to_owned(),
        body_sha256: "deadbeefcafebabe".to_owned(),
        ..ArtifactMeta::fixture("artifact1234", "acme🎉")
    }
}

fn parity_feedback(attack: &str) -> Feedback {
    Feedback {
        id: FeedbackId::from("feedback-1"),
        artifact_id: ArtifactId::from("artifact1234"),
        org: OrgId::from("acme🎉"),
        parent_id: None,
        viewer_email: Some(EmailAddress::from(attack)),
        author: FeedbackAuthor::Artifact {
            viewer_email: EmailAddress::from(attack),
        },
        body: attack.to_owned(),
        artifact_revision: 3,
        anchor_path: Some(attack.to_owned()),
        anchor_x: Some(0.1),
        anchor_y: Some(0.2),
        anchor_w: Some(0.3),
        anchor_h: Some(0.4),
        anchor_approx: false,
        anchor_page: Some(attack.to_owned()),
        anchor_kind: None,
        anchor_node_id: None,
        anchor_quote: None,
        anchor_version: 1,
        created_at: Timestamp("1970-01-01 00:00:00".to_owned()),
        resolved_at: None,
        resolved_by: None,
        external_created_at: None,
        external_edited_at: None,
        external_deleted_at: None,
    }
}

fn html_attribute(html: &str, name: &str) -> String {
    let marker = format!("{name}=\"");
    let start = html.find(&marker).expect("attribute exists") + marker.len();
    let tail = &html[start..];
    tail[..tail.find('"').expect("attribute closes")].to_owned()
}

fn decode_html_attribute(value: &str) -> String {
    value
        .replace("&#34;", "\"")
        .replace("&#39;", "'")
        .replace("&#60;", "<")
        .replace("&#62;", ">")
        .replace("&#38;", "&")
}

fn html_attribute_after(html: &str, after: &str, name: &str) -> String {
    let start = html.find(after).expect("anchor exists");
    html_attribute(&html[start..], name)
}

fn html_attributes_after(html: &str, after: &str, name: &str) -> Vec<String> {
    let mut values = Vec::new();
    let mut remaining = html;
    while let Some(start) = remaining.find(after) {
        remaining = &remaining[start + after.len()..];
        values.push(html_attribute(remaining, name));
    }
    values
}
