use std::sync::Arc;

use artifact_mcp::{
    adapters::ProductionCollections,
    build_router,
    model::{EmailAddress, OrgId, Viewer},
    persistence::{
        collections::CollectionStore,
        db::{self, Database},
        migrations::{self, MigrationContext},
    },
    ports::collections::{
        AppearancePatch, CollectionActor, CollectionPrincipal, GalleryPreferences,
        ViewerAppearance, WorkspaceLayout, WorkspaceTheme,
    },
};
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
};
use serde_json::{Value, json};
use tower::ServiceExt;

use crate::{u03_support::TempDataDir, u19_routes::viewer_route_deps};

const PATH: &str = "/api/me/appearance";

fn account(email: &str, org: &str, is_admin: bool) -> Viewer {
    Viewer {
        email: Some(EmailAddress::from(email)),
        org: Some(OrgId::from(org)),
        is_admin,
    }
}

async fn send(
    router: &Router,
    method: &str,
    path: &str,
    payload: Option<Value>,
    site: &str,
) -> (StatusCode, Value) {
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(path)
                .header("cf-access-authenticated-user-email", "viewer@example.test")
                .header("sec-fetch-site", site)
                .header("x-artifact-mutation", "1")
                .header(header::CONTENT_TYPE, "application/json")
                .body(payload.map_or_else(Body::empty, |value| Body::from(value.to_string())))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        response.headers()[header::CACHE_CONTROL],
        "private, no-store"
    );
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn viewer_appearance_routes_use_account_identity_and_existing_csrf_policy() {
    let dir = TempDataDir::new("appearance-routes");
    let pool = Database::open_at(dir.path()).unwrap();
    let router = |viewer| {
        let mut deps = viewer_route_deps(viewer);
        deps.collections = Arc::new(ProductionCollections::new(pool.clone(), None));
        build_router(deps)
    };
    let member = router(account(" ViewER@Example.Test ", "acme", false));
    let administrator = router(account("viewer@example.test", "another", true));
    let other = router(account("other@example.test", "acme", false));
    let stranger = router(Viewer::default());

    for method in ["GET", "PATCH"] {
        assert_eq!(
            send(
                &stranger,
                method,
                PATH,
                Some(json!({"workspaceLayout":"studio"})),
                "same-origin"
            )
            .await
            .0,
            StatusCode::UNAUTHORIZED,
        );
    }
    let denied = send(
        &member,
        "PATCH",
        PATH,
        Some(json!({"workspaceLayout":"studio"})),
        "cross-site",
    )
    .await;
    assert_eq!(denied.0, StatusCode::FORBIDDEN);
    assert_eq!(denied.1["code"], "same_origin_required");

    let defaults = json!({
        "workspaceLayout": "library", "libraryTheme": null, "studioTheme": null,
        "studioDiscoveryDismissed": false
    });
    assert_eq!(
        send(&member, "GET", PATH, None, "same-origin").await,
        (StatusCode::OK, defaults.clone())
    );
    for payload in [
        json!({}),
        json!({"email":"other@example.test", "workspaceLayout":"studio"}),
        json!({"org":"another"}),
        json!({"workspaceLayout":"grid"}),
        json!({"libraryTheme":"automatic"}),
        json!({"studioTheme":null}),
        json!({"studioDiscoveryDismissed":"true"}),
        json!([]),
    ] {
        assert!(
            send(&member, "PATCH", PATH, Some(payload), "same-origin")
                .await
                .0
                .is_client_error()
        );
    }
    assert_eq!(
        send(
            &member,
            "GET",
            "/api/me/appearance?org=another",
            None,
            "same-origin"
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let saved = json!({
        "workspaceLayout": "studio", "libraryTheme": "light", "studioTheme": "dark",
        "studioDiscoveryDismissed": true
    });
    assert_eq!(
        send(&member, "PATCH", PATH, Some(saved.clone()), "same-origin").await,
        (StatusCode::OK, saved.clone())
    );
    assert_eq!(
        send(&administrator, "GET", PATH, None, "same-origin").await,
        (StatusCode::OK, saved)
    );
    assert_eq!(
        send(&other, "GET", PATH, None, "same-origin").await,
        (StatusCode::OK, defaults)
    );
}

#[tokio::test]
async fn viewer_appearance_patches_merge_with_parallel_patches_and_legacy_saves() {
    let dir = TempDataDir::new("appearance-store");
    let pool = Database::open_at(dir.path()).unwrap();
    let store = CollectionStore::new(pool.clone());
    let email = EmailAddress::from("member@example.test");
    let actor = CollectionActor {
        email: "MEMBER@EXAMPLE.TEST".into(),
        org: "acme".into(),
        is_admin: false,
        principal: CollectionPrincipal::HumanEmail(email.0.clone()),
        publisher: None,
    };
    let (first, second, legacy) = tokio::join!(
        store.patch_appearance(
            &email,
            AppearancePatch {
                workspace_layout: Some(WorkspaceLayout::Studio),
                library_theme: Some(WorkspaceTheme::Light),
                ..AppearancePatch::default()
            }
        ),
        store.patch_appearance(
            &email,
            AppearancePatch {
                studio_theme: Some(WorkspaceTheme::Dark),
                studio_discovery_dismissed: Some(true),
                ..AppearancePatch::default()
            }
        ),
        store.save_preferences(
            &actor,
            GalleryPreferences {
                view: "ribbons".into(),
                preview_size: "large".into(),
                artifact_layout: "list".into(),
                ..GalleryPreferences::default()
            }
        )
    );
    first.unwrap();
    second.unwrap();
    let legacy = legacy.unwrap();
    assert_eq!(store.preferences(&actor).await.unwrap(), legacy);
    assert_eq!(
        store.appearance(&email).await.unwrap(),
        ViewerAppearance {
            workspace_layout: WorkspaceLayout::Studio,
            library_theme: Some(WorkspaceTheme::Light),
            studio_theme: Some(WorkspaceTheme::Dark),
            studio_discovery_dismissed: true,
        }
    );
    store
        .patch_appearance(
            &email,
            AppearancePatch {
                workspace_layout: Some(WorkspaceLayout::Library),
                studio_discovery_dismissed: Some(false),
                ..AppearancePatch::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(store.preferences(&actor).await.unwrap(), legacy);
    assert_eq!(db::checkout(&pool).unwrap().query_row(
        "SELECT workspace_layout || ':' || library_theme || ':' || studio_theme || ':' || studio_discovery_dismissed FROM gallery_preferences",
        [], |row| row.get::<_, String>(0),
    ).unwrap(), "library:light:dark:0");
}

#[test]
fn viewer_appearance_schema_43_preserves_legacy_bytes_and_checks_each_field() {
    let mut db = rusqlite::Connection::open_in_memory().unwrap();
    migrations::migrate_through(&mut db, &MigrationContext::empty(), 42).unwrap();
    let state = r#"{"collectionOrderByOrg":{"acme":["folder1"]},"collapsedCollectionIdsByOrg":{"all":["folder2"]}}"#;
    db.execute(
        "INSERT INTO gallery_preferences (viewer_email, view, preview_size, artifact_layout, state_json, updated_at)
         VALUES ('member@example.test', 'sheets', 'large', 'list', ?1, '2026-01-01')",
        [state],
    ).unwrap();
    let applied = migrations::migrate_through(&mut db, &MigrationContext::empty(), 43).unwrap();
    assert_eq!(applied.len(), 1);
    assert_eq!(migrations::current_version(&db).unwrap(), 43);
    let values = db
        .query_row(
            "SELECT view, preview_size, artifact_layout, state_json, updated_at,
                workspace_layout, library_theme, studio_theme, studio_discovery_dismissed
         FROM gallery_preferences WHERE viewer_email='member@example.test'",
            [],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, Option<String>>(6)?,
                    row.get::<_, Option<String>>(7)?,
                    row.get::<_, bool>(8)?,
                ))
            },
        )
        .unwrap();
    assert_eq!(
        values,
        (
            "sheets".into(),
            "large".into(),
            "list".into(),
            state.into(),
            "2026-01-01".into(),
            "library".into(),
            None,
            None,
            false
        )
    );
    for assignment in [
        "workspace_layout = 'grid'",
        "library_theme = 'auto'",
        "studio_theme = 'auto'",
        "studio_discovery_dismissed = 2",
    ] {
        assert!(
            db.execute(&format!("UPDATE gallery_preferences SET {assignment}"), [])
                .is_err()
        );
    }
}

#[test]
fn one_theme_covers_every_page_and_keeps_an_earlier_choice() {
    use WorkspaceTheme::{Dark, Light};
    for (layout, library, studio, expected) in [
        (WorkspaceLayout::Library, None, None, None),
        (
            WorkspaceLayout::Library,
            Some(Light),
            Some(Dark),
            Some(Light),
        ),
        (WorkspaceLayout::Studio, Some(Light), Some(Dark), Some(Dark)),
        (WorkspaceLayout::Library, None, Some(Dark), Some(Dark)),
        (WorkspaceLayout::Studio, Some(Light), None, Some(Light)),
    ] {
        let appearance = ViewerAppearance {
            workspace_layout: layout,
            library_theme: library,
            studio_theme: studio,
            ..ViewerAppearance::default()
        };
        assert_eq!(appearance.theme(), expected, "{layout:?}");
    }
}
