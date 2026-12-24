use super::*;

#[cfg(test)]
mod portal_characterization_tests {
    use std::collections::BTreeMap;

    use sha2::{Digest, Sha256};

    use super::*;
    use crate::{
        config::AppConfig,
        model::{
            ArtifactId, EmailAddress, Feedback, FeedbackAuthor, FeedbackId, OrgArtifacts,
            Timestamp, Viewer,
        },
        security::access::AccessPolicy,
    };

    fn meta(id: &str, org: &str, category: &str) -> ArtifactMeta {
        ArtifactMeta {
            title: format!("Title {id}"),
            description: "Description".to_owned(),
            bytes: 1_310_720,
            created_at: Timestamp("2026-01-01 00:00:00".to_owned()),
            updated_at: Timestamp("2026-01-02 00:00:00".to_owned()),
            uploader_label: "Uploader".to_owned(),
            owner_email: Some("viewer@example.test".to_owned()),
            revision: 3,
            category: category.to_owned(),
            body_sha256: "deadbeefcafebabe".to_owned(),
            ..ArtifactMeta::fixture(id, org)
        }
    }

    fn digest(bytes: &[u8]) -> String {
        hex::encode(Sha256::digest(bytes))
    }

    #[test]
    fn gallery_html_bytes_match_workspace_member_and_admin_variants() {
        let renderer = AskamaPageRenderer::with_fixed_clock(&AppConfig::default(), 1_767_232_800);
        let artifact = meta("artifact1234", "acme", "Reports");
        let member = GalleryView {
            cards: GalleryCards::All,
            account: Default::default(),
            viewer: Viewer {
                email: Some(EmailAddress::from("viewer@example.test")),
                org: Some(OrgId::from("acme")),
                is_admin: false,
            },
            sections: vec![OrgArtifacts {
                org: OrgId::from("acme"),
                items: vec![artifact.clone()],
            }],
            reactions: BTreeMap::from([(
                artifact.id.clone(),
                crate::model::Reaction {
                    favorite: 1,
                    vote: -1,
                },
            )]),
            sentiment: BTreeMap::new(),
            tidy: BTreeMap::new(),
            view_counts: BTreeMap::from([(
                artifact.id.clone(),
                crate::model::ViewCounts {
                    views: 12,
                    unique_viewers: 4,
                    last_viewed_at: None,
                },
            )]),
            org_colors: BTreeMap::from([(OrgId::from("acme"), Some("#123456".to_owned()))]),
            org_categories: BTreeMap::from([(
                OrgId::from("acme"),
                vec!["Reports".to_owned(), "Runbooks".to_owned()],
            )]),
            notifications: Vec::new(),
            unread_notifications: 0,
        };
        let mut admin = member.clone();
        admin.viewer = Viewer {
            email: Some(EmailAddress::from("admin@example.test")),
            org: Some(OrgId::from("admin")),
            is_admin: true,
        };
        admin.sentiment.insert(
            artifact.id.clone(),
            crate::model::Sentiment {
                up: 2,
                down: 1,
                favorites: 1,
            },
        );

        let member_html = renderer.gallery(&member).expect("member gallery");
        let admin_html = renderer.gallery(&admin).expect("admin gallery");
        for html in [&member_html, &admin_html] {
            for hook in [
                "data-ui=\"app-frame\"",
                "data-ui=\"nav-artifacts\" aria-current=\"page\"",
                "href=\"/starters?catalog=1\" data-ui=\"nav-starters\"",
                "id=\"stage\"",
                "id=\"workspace-status\"",
                "id=\"workspace-folders\"",
                "id=\"collection-rail-create\"",
                "id=\"collection-title-edit\"",
                "data-filter-view=\"uncollected\"",
                "id=\"notif-toggle\"",
                "id=\"feedback-inbox\"",
                "id=\"notif-seen\"",
                "id=\"theme\"",
                "data-views=\"12\"",
                "href=\"/artifact1234?panel=feedback\"",
                "v3 version history for Title artifact1234",
                "href=\"/starters?catalog=1\" data-ui=\"use-starter\"",
                "class=\"card-footer\"",
                "class=\"card-byline\"",
            ] {
                assert_eq!(html.matches(hook).count(), 1, "{hook}");
            }
        }
        assert!(!member_html.contains("data-ui=\"nav-administration\""));
        assert!(!member_html.contains("data-filter-view=\"hidden\""));
        assert!(member_html.contains("My needs-work votes"));
        assert!(!member_html.contains("<select id=\"org-filter\""));
        assert!(admin_html.contains("data-ui=\"nav-administration\""));
        assert!(admin_html.contains("data-filter-view=\"hidden\""));
        assert_eq!(
            [
                digest(member_html.as_bytes()),
                digest(admin_html.as_bytes())
            ],
            [
                "3abad1a87ed351490544d9eb487d67beb769f1a3bed06a356a0e35b0aa79ffd0",
                "df11ec2a87a3d3c99cde761985f36a1adac53466c679ee70be52a48b42b3c04b",
            ]
        );
    }

    #[test]
    fn shell_html_bytes_match_original_authenticated_bundle_variant() {
        let renderer = AskamaPageRenderer::with_fixed_clock(&AppConfig::default(), 1_767_232_800);
        let viewer = Viewer {
            email: Some(EmailAddress::from("viewer@example.test")),
            org: Some(OrgId::from("acme")),
            is_admin: false,
        };
        let mut artifact = meta("artifact1234", "acme", "Reports");
        artifact.is_bundle = true;
        let authorized = AccessPolicy::authorize_viewer(&viewer, Some(artifact.clone()))
            .expect("authorized fixture");
        let feedback = Feedback {
            id: FeedbackId::from("feedback-1"),
            artifact_id: artifact.id,
            org: OrgId::from("acme"),
            parent_id: None,
            viewer_email: viewer.email.clone(),
            author: FeedbackAuthor::Artifact {
                viewer_email: EmailAddress::from("viewer@example.test"),
            },
            body: "A comment".to_owned(),
            artifact_revision: 3,
            anchor_path: Some("main".to_owned()),
            anchor_x: Some(0.1),
            anchor_y: Some(0.2),
            anchor_w: Some(0.3),
            anchor_h: Some(0.4),
            anchor_approx: false,
            anchor_page: Some("1".to_owned()),
            anchor_kind: Some("section".to_owned()),
            anchor_node_id: Some("node".to_owned()),
            anchor_quote: Some("quote".to_owned()),
            anchor_version: 2,
            created_at: Timestamp("2026-01-01 00:00:00".to_owned()),
            resolved_at: None,
            resolved_by: None,
            external_created_at: None,
            external_edited_at: None,
            external_deleted_at: None,
        };
        let view = ShellView {
            inspector_only: false,
            categories: vec!["Guides".into()],
            account: Default::default(),
            artifact: authorized,
            navigation: crate::render::view_models::ArtifactNavigation {
                previous_id: Some(ArtifactId::from("previous")),
                next_id: Some(ArtifactId::from("next")),
                index: 2,
                total: 3,
            },
            reaction: crate::model::Reaction {
                favorite: 1,
                vote: -1,
            },
            feedback: vec![feedback],
            view_counts: crate::model::ViewCounts {
                views: 5,
                unique_viewers: 2,
                last_viewed_at: None,
            },
            viewers: None,
            viewer,
            viewer_display_name: Some("Viewer".to_owned()),
            org_accent: Some("#123456".to_owned()),
            cast_enabled: true,
        };
        assert_eq!(
            digest(renderer.shell(&view).expect("bundle shell").as_bytes()),
            include_str!("shell.sha256").trim()
        );
    }
}

#[cfg(test)]
mod shell_script_parts_tests {
    use std::{collections::BTreeSet, fs, path::Path};

    use super::templates::{READER_SCRIPT, SHELL_SCRIPT};

    /// `SHELL_SCRIPT` must be `dialogs.js`, a newline, and the `assets/shell/` parts in the order
    /// `parts.txt` lists. `READER_SCRIPT` must be the parts in `reader-parts.txt`. The browser tests
    /// rebuild both scripts from those lists, so a part missing from a `concat!` list, or listed in
    /// another order, would make them test another script.
    #[test]
    fn shell_and_reader_scripts_are_the_listed_parts_in_order() {
        let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
        let listing = fs::read_to_string(assets.join("shell/parts.txt")).unwrap();
        let reader_listing = fs::read_to_string(assets.join("shell/reader-parts.txt")).unwrap();
        let join = |names: &str| -> String {
            names
                .lines()
                .map(|name| fs::read_to_string(assets.join("shell").join(name)).unwrap())
                .collect()
        };
        assert_eq!(READER_SCRIPT.to_string(), join(&reader_listing));
        let listed: Vec<&str> = listing.lines().chain(reader_listing.lines()).collect();
        let mut expected = fs::read_to_string(assets.join("dialogs.js")).unwrap();
        expected.push('\n');
        expected.push_str(&join(&listing));
        assert_eq!(SHELL_SCRIPT.to_string(), expected);

        let on_disk: BTreeSet<String> = fs::read_dir(assets.join("shell"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.ends_with(".js"))
            .collect();
        let listed_set: BTreeSet<String> = listed.iter().map(|name| (*name).to_owned()).collect();
        assert_eq!(
            on_disk, listed_set,
            "every assets/shell/*.js part is listed exactly once"
        );
        assert_eq!(
            listed.len(),
            listed_set.len(),
            "the two lists name no part twice"
        );
    }
}

#[cfg(test)]
mod portal_script_parts_tests {
    use std::{collections::BTreeSet, fs, path::Path};

    use super::PORTAL_SCRIPT;

    #[test]
    fn portal_script_is_the_listed_parts_in_order() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/portal");
        let listing = fs::read_to_string(dir.join("parts.txt")).unwrap();
        let listed: Vec<&str> = listing.lines().collect();
        let mut expected = String::new();
        for name in &listed {
            expected.push_str(&fs::read_to_string(dir.join(name)).unwrap());
        }
        assert_eq!(PORTAL_SCRIPT.to_string(), expected);
        let on_disk: BTreeSet<String> = fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.ends_with(".js"))
            .collect();
        let listed_set: BTreeSet<String> = listed.iter().map(|name| (*name).to_owned()).collect();
        assert_eq!(on_disk, listed_set, "every portal part is listed");
        assert_eq!(listed.len(), listed_set.len(), "no part is listed twice");
    }
}
