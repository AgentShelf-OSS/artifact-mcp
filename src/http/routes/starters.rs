//! Verified human discovery and isolated, embedded starter previews.

use axum::{
    Router,
    extract::{Path, Request, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use tower::ServiceExt;

use super::gallery::{authorized_shell, found_redirect, html_response, page_error_response};
use crate::{
    AppDeps,
    error::AppError,
    http::{artifact_response::starter_preview_response, ingress::ViewerCost},
    model::Viewer,
    ports::collections::{CollectionActor, CollectionPrincipal, MAX_COLLECTIONS_PER_ORG},
    render::{
        portal::starters::{render_catalog, render_sample},
        view_models::{StarterNavigation, StarterSampleView},
    },
    security::access::{AccessPolicy, resolve_for_viewer},
    starters::{StarterCapability, StarterEntry, builtin_catalog},
};

pub(crate) fn router() -> Router<AppDeps> {
    let samples = Router::new()
        .route("/starters/{slug}", get(sample))
        .route("/starters/{slug}/preview/", get(preview_entry))
        .route("/starters/{slug}/preview/{*file}", get(preview_file));

    // Existing artifact routes match first, including every method on their paths.
    Router::new().fallback(
        move |State(deps): State<AppDeps>, mut request: Request| async move {
            if !request.uri().path().starts_with("/starters/") {
                return StatusCode::NOT_FOUND.into_response();
            }
            // The outer router strips the HEAD body after generating the GET representation's ETag.
            if request.method() == Method::HEAD {
                *request.method_mut() = Method::GET;
            }
            match samples.with_state(deps).oneshot(request).await {
                Ok(response) => response,
                Err(never) => match never {},
            }
        },
    )
}

async fn verified(deps: &AppDeps, headers: &HeaderMap) -> Result<Viewer, AppError> {
    let viewer = deps.viewer_identity.resolve(headers).await?;
    if !deps
        .ingress
        .allow_verified_viewer(headers, &viewer, ViewerCost::Read)
    {
        return Err(AppError::RateLimited);
    }
    Ok(viewer)
}

fn page(deps: &AppDeps, result: Result<Response, AppError>) -> Response {
    let mut response = result.unwrap_or_else(|error| page_error_response(deps, error));
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

fn sign_in(deps: &AppDeps) -> Result<Response, AppError> {
    Ok(html_response(
        StatusCode::FORBIDDEN,
        deps.pages.not_signed_in()?,
        true,
    ))
}

pub(super) async fn catalog_or_legacy_shell(
    deps: &AppDeps,
    headers: &HeaderMap,
    query: Option<&str>,
) -> Response {
    let result = async {
        let viewer = verified(deps, headers).await?;
        if !AccessPolicy::is_signed_in(&viewer) {
            return sign_in(deps);
        }
        if let Some(artifact) = legacy_artifact(deps.artifacts.as_ref(), &viewer, query).await? {
            return authorized_shell(deps, headers, viewer, artifact, query).await;
        }
        let navigation = navigation(deps, viewer).await?;
        Ok(super::workspace::page_html(headers, render_catalog(&deps.config, &navigation)?).await)
    }
    .await;
    page(deps, result)
}

/// The explicit catalog URL bypasses legacy lookup. A concealed legacy record
/// is indistinguishable from an absent one when deciding which page to serve.
async fn legacy_artifact(
    artifacts: &dyn crate::ports::ArtifactService,
    viewer: &Viewer,
    query: Option<&str>,
) -> Result<Option<crate::security::access::AuthorizedArtifact>, AppError> {
    let catalog_only = url::form_urlencoded::parse(query.unwrap_or_default().as_bytes())
        .any(|(key, value)| key == "catalog" && value == "1");
    if catalog_only {
        return Ok(None);
    }
    match resolve_for_viewer(artifacts, viewer, "starters").await {
        Ok(artifact) => Ok(Some(artifact)),
        Err(AppError::ConcealedNotFound) => Ok(None),
        Err(error) => Err(error),
    }
}

async fn sample(
    State(deps): State<AppDeps>,
    Path(slug): Path<String>,
    headers: HeaderMap,
) -> Response {
    let result = async {
        let viewer = verified(&deps, &headers).await?;
        if !AccessPolicy::is_signed_in(&viewer) {
            return sign_in(&deps);
        }
        let entry = builtin_catalog()
            .get(&slug)
            .ok_or(AppError::ConcealedNotFound)?;
        let frame_src = format!("/starters/{slug}/preview/");
        let html = render_sample(
            &deps.config,
            &StarterSampleView {
                navigation: navigation(&deps, viewer).await?,
                entry,
                frame_src,
            },
        )?;
        let mut response = super::workspace::page_html(&headers, html).await;
        let policy = format!(
            "frame-src {}; object-src 'none'; base-uri 'none'",
            preview_source(&deps, entry)
        );
        response.headers_mut().insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_str(&policy)
                .map_err(|err| crate::error::internal("starter frame policy", err))?,
        );
        Ok(response)
    }
    .await;
    page(&deps, result)
}

async fn preview_entry(
    State(deps): State<AppDeps>,
    Path(slug): Path<String>,
    headers: HeaderMap,
) -> Response {
    page(&deps, delivery(&deps, &headers, &slug, None).await)
}

async fn preview_file(
    State(deps): State<AppDeps>,
    Path((slug, file)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    page(&deps, delivery(&deps, &headers, &slug, Some(&file)).await)
}

async fn delivery(
    deps: &AppDeps,
    headers: &HeaderMap,
    slug: &str,
    path: Option<&str>,
) -> Result<Response, AppError> {
    let viewer = verified(deps, headers).await?;
    if !AccessPolicy::is_signed_in(&viewer) {
        return sign_in(deps);
    }
    let entry = builtin_catalog()
        .get(slug)
        .ok_or(AppError::ConcealedNotFound)?;
    let file = match path {
        Some(path) => entry.file(path).ok_or(AppError::ConcealedNotFound)?,
        None => {
            let file = entry.entry_file();
            if file.path.contains('/') {
                return found_redirect(&format!("/starters/{slug}/preview/{}", file.path), true);
            }
            file
        }
    };
    starter_preview_response(
        file,
        &preview_source(deps, entry),
        entry
            .manifest()
            .uses
            .contains(&StarterCapability::DataBindings),
    )
}

fn preview_source(deps: &AppDeps, entry: &StarterEntry) -> String {
    url::Url::parse(&deps.config.public_base_url)
        .ok()
        .filter(|url| matches!(url.scheme(), "https" | "http") && url.host().is_some())
        .map_or_else(
            || "'none'".into(),
            |url| {
                format!(
                    "{}/starters/{}/preview/",
                    url.origin().ascii_serialization(),
                    entry.manifest().slug
                )
            },
        )
}

async fn navigation(deps: &AppDeps, viewer: Viewer) -> Result<StarterNavigation, AppError> {
    let email = viewer.email.as_ref().ok_or(AppError::ConcealedNotFound)?;
    let org = viewer.org.as_ref().map(|org| org.0.as_str());
    let actor = CollectionActor {
        email: email.0.clone(),
        org: org.unwrap_or_default().to_owned(),
        is_admin: viewer.is_admin,
        principal: CollectionPrincipal::HumanEmail(email.0.clone()),
        publisher: None,
    };
    let organizations = if viewer.is_admin {
        deps.admin.org_names().await?
    } else {
        viewer.org.clone().into_iter().collect()
    };
    let mut folders = Vec::new();
    for organization in organizations {
        folders.extend(
            deps.collections
                .list_for_org(&actor, organization.0, MAX_COLLECTIONS_PER_ORG)
                .await?,
        );
    }
    let organization_color = if let Some(org) = &viewer.org {
        deps.admin.color_map().await?.remove(org).flatten()
    } else {
        None
    };
    let account = super::appearance::workspace_with_inbox(deps, &viewer).await;
    Ok(StarterNavigation {
        account,
        viewer,
        organization_color,
        folders,
    })
}

#[cfg(test)]
mod tests {
    use std::{path::PathBuf, sync::Arc};

    use super::*;
    use axum::{
        body::{Body, to_bytes},
        http::Request,
    };
    use serde_json::{Value, json};

    use crate::{
        config::{AccessConfig, AppConfig, IdSource, Secret, SeedKeys, SequentialIdSource},
        http::middleware::PORTAL_MUTATION_HEADER,
        model::{ArtifactId, FeedbackId, ShareToken, WebhookId},
        render::portal::AskamaPageRenderer,
        startup::{self, IntegrationStores},
    };

    const MEMBER: &str = "member@owner.test";
    const OTHER_TENANT: &str = "member@other.test";
    const ADMIN: &str = "admin@owner.test";
    const LEGACY_TITLE: &str = "Legacy routing fixture";
    const TEST_PUBLISHER_KEY: &str = "starters-routing-test-publisher";

    #[derive(Debug, Default)]
    struct LegacyIds(SequentialIdSource);

    impl IdSource for LegacyIds {
        fn artifact_id(&self) -> Result<ArtifactId, AppError> {
            Ok(ArtifactId::from("starters"))
        }

        fn share_token(&self) -> Result<ShareToken, AppError> {
            self.0.share_token()
        }

        fn feedback_id(&self) -> Result<FeedbackId, AppError> {
            self.0.feedback_id()
        }

        fn webhook_id(&self) -> Result<WebhookId, AppError> {
            self.0.webhook_id()
        }
    }

    struct TestDir(PathBuf);

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    async fn legacy_router() -> (Router, TestDir) {
        let dir = TestDir(
            std::env::var_os("CARGO_TARGET_DIR")
                .map_or_else(std::env::temp_dir, PathBuf::from)
                .join(format!("starters-router-{}", nanoid::nanoid!(12))),
        );
        let config = Arc::new(AppConfig {
            data_dir: dir.0.clone(),
            access: AccessConfig {
                trust_headers: true,
                admin_emails: [ADMIN.to_owned()].into(),
                domain_orgs: [
                    ("owner.test".into(), "owner".into()),
                    ("other.test".into(), "other".into()),
                ]
                .into(),
                ..AccessConfig::default()
            },
            seed_keys: SeedKeys::parse(&format!("starter-fixture:owner:{TEST_PUBLISHER_KEY}")),
            audit_ledger_hmac_key: Some(Secret::new(
                "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".to_owned(),
            )),
            ..AppConfig::default()
        });
        let ids: Arc<dyn IdSource> = Arc::new(LegacyIds::default());
        let protection = startup::webhook_protection(&config).unwrap();
        let pool = startup::open_database(&config, &protection).await.unwrap();
        let audit_key = startup::audit_ledger_key(&config).unwrap();
        let keys = startup::seed_publisher_keys(&pool, &config, audit_key)
            .await
            .unwrap();
        let content = startup::open_content(&config, &pool, &ids).unwrap();
        let auth = startup::authentication(&config, &pool).unwrap();
        let stores = IntegrationStores::open(&config, &pool, &ids, &protection);
        let notifications = startup::notification_sink(&stores, &content).unwrap();
        let services =
            startup::port_services(&config, pool, keys, &stores, ids, audit_key).unwrap();
        let router = crate::build_router(AppDeps {
            data: Arc::new(crate::data::DataBroker::empty()),
            collections: services.collections,
            publisher_auth: auth.publisher_auth,
            viewer_identity: auth.viewer_identity,
            artifacts: content.artifacts,
            admin: services.admin,
            discussions: services.discussions,
            engagement: services.engagement,
            viewer_state: services.viewer_state,
            shares: services.shares,
            pages: Arc::new(AskamaPageRenderer::from_config(&config)),
            previews: content.previews,
            notifications,
            health: services.health,
            ingress: content.ingress,
            preview_tasks: crate::mcp::tasks::PreviewTaskStore::new(&config.data_dir),
            mcp_telemetry: Default::default(),
            delivery_telemetry: Default::default(),
            delivery_wake: Default::default(),
            audit_access: services.audit_access,
            push: None,
            oauth_server: None,
            action_client: crate::integrations::actions::action_client(
                crate::integrations::actions::ACTION_TIMEOUT,
            ),
            config,
        });
        let publish = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "publish_artifact",
                "arguments": { "title": LEGACY_TITLE, "html": "<p>Legacy artifact</p>" }
            }
        });
        let response = router
            .clone()
            .oneshot(
                Request::post("/mcp")
                    .header(
                        header::AUTHORIZATION,
                        format!("Bearer {TEST_PUBLISHER_KEY}"),
                    )
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(publish.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let published: Value = serde_json::from_str(&body(response).await).unwrap();
        assert_eq!(
            published["result"]["structuredContent"]["id"], "starters",
            "legacy fixture publish returned {published}"
        );
        (router, dir)
    }

    async fn request(
        router: &Router,
        method: Method,
        path: &str,
        email: &str,
        body: &str,
    ) -> Response {
        router
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(path)
                    .header("cf-access-authenticated-user-email", email)
                    .header("sec-fetch-site", "same-origin")
                    .header(PORTAL_MUTATION_HEADER, "1")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(body.to_owned()))
                    .unwrap(),
            )
            .await
            .unwrap()
    }

    async fn body(response: Response) -> String {
        let bytes = to_bytes(response.into_body(), 2 * 1024 * 1024)
            .await
            .unwrap();
        String::from_utf8(bytes.to_vec()).unwrap()
    }

    async fn assert_page(router: &Router, path: &str, email: &str, marker: &str) {
        let response = request(router, Method::GET, path, email, "").await;
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        let html = body(response).await;
        assert!(html.contains(marker), "{path} must contain {marker}");
        if marker != LEGACY_TITLE {
            assert!(
                !html.contains(LEGACY_TITLE),
                "{path} disclosed the legacy artifact"
            );
        }
    }

    async fn assert_starter_pages(router: &Router) {
        assert_page(router, "/starters", MEMBER, LEGACY_TITLE).await;
        assert_page(router, "/starters?v=1", MEMBER, LEGACY_TITLE).await;
        assert_page(router, "/starters?catalog=1", MEMBER, "id=\"starter-grid\"").await;
        assert_page(router, "/starters", OTHER_TENANT, "id=\"starter-grid\"").await;
        assert_page(
            router,
            "/starters/kanban-tracker",
            MEMBER,
            "id=\"starter-stage\"",
        )
        .await;
        for path in [
            "/starters/kanban-tracker/preview/",
            "/starters/kanban-tracker/preview/index.html",
        ] {
            let response = request(router, Method::GET, path, MEMBER, "").await;
            assert_eq!(response.status(), StatusCode::OK, "{path}");
            assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
            assert!(
                response.headers()[header::CONTENT_SECURITY_POLICY]
                    .to_str()
                    .unwrap()
                    .starts_with("sandbox allow-scripts;")
            );
            let head = request(router, Method::HEAD, path, MEMBER, "").await;
            assert_eq!(head.status(), StatusCode::OK, "{path}");
            for name in [header::ETAG, header::CONTENT_LENGTH, header::CACHE_CONTROL] {
                assert_eq!(head.headers()[&name], response.headers()[&name], "{path}");
            }
            assert!(body(head).await.is_empty());
            assert!(body(response).await.contains("data-starter-state-client"));
        }
        let unknown = request(router, Method::GET, "/starters/unknown", MEMBER, "").await;
        assert_eq!(unknown.status(), StatusCode::NOT_FOUND);
        assert_eq!(unknown.headers()[header::CACHE_CONTROL], "no-store");
        let unsigned = request(
            router,
            Method::GET,
            "/starters/kanban-tracker/preview/",
            "",
            "",
        )
        .await;
        assert_eq!(unsigned.status(), StatusCode::FORBIDDEN);
        assert_eq!(unsigned.headers()[header::CACHE_CONTROL], "no-store");
    }

    #[tokio::test]
    async fn starters_collision_preserves_published_routes_and_sample_pages() {
        let (router, _dir) = legacy_router().await;
        assert_starter_pages(&router).await;
        let put = request(
            &router,
            Method::PUT,
            "/starters/state/note",
            MEMBER,
            r#"{"value":"fixture value","if_revision":0}"#,
        )
        .await;
        assert_eq!(put.status(), StatusCode::OK);
        let nested = request(&router, Method::GET, "/starters/state/note", MEMBER, "").await;
        assert_eq!(nested.status(), StatusCode::OK);
        assert_eq!(
            serde_json::from_str::<Value>(&body(nested).await).unwrap()["value"],
            "fixture value"
        );
        let state_paths = ["/starters/state", "/starters/state/note"];
        let denied_list = request(&router, Method::GET, state_paths[0], OTHER_TENANT, "").await;
        let denied_key = request(&router, Method::GET, state_paths[1], OTHER_TENANT, "").await;

        let listed = request(&router, Method::GET, "/starters/state", MEMBER, "").await;
        let shares = request(&router, Method::GET, "/starters/shares", MEMBER, "").await;
        let feedback = request(&router, Method::GET, "/starters/feedback", MEMBER, "").await;
        let history = request(&router, Method::GET, "/starters/history", MEMBER, "").await;
        let reacted = request(
            &router,
            Method::POST,
            "/starters/react",
            MEMBER,
            r#"{"favorite":true}"#,
        )
        .await;
        let deleted = request(&router, Method::DELETE, "/starters", ADMIN, "").await;
        assert_eq!(
            [
                listed.status(),
                shares.status(),
                feedback.status(),
                history.status(),
                reacted.status(),
                deleted.status()
            ],
            [StatusCode::OK; 6],
            "state, shares, feedback, history, reaction and delete dispatch",
        );
        let listed: Value = serde_json::from_str(&body(listed).await).unwrap();
        assert_eq!(listed["keys"][0]["key"], "note");
        assert_eq!(
            serde_json::from_str::<Value>(&body(reacted).await).unwrap()["favorite"],
            1
        );
        assert_eq!(
            serde_json::from_str::<Value>(&body(deleted).await).unwrap(),
            json!({"id":"starters","deleted":true})
        );
        for (path, denied) in state_paths.into_iter().zip([denied_list, denied_key]) {
            let absent = request(&router, Method::GET, path, OTHER_TENANT, "").await;
            assert_eq!(denied.status(), StatusCode::NOT_FOUND, "{path}");
            assert_eq!(denied.status(), absent.status(), "{path}");
            assert_eq!(body(denied).await, body(absent).await, "{path}");
        }
        assert_page(
            &router,
            "/starters?after=delete",
            MEMBER,
            "id=\"starter-grid\"",
        )
        .await;
    }
}
