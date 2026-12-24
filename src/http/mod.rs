//! Route aggregation; route files are independently defined.

use axum::{Router, middleware as axum_middleware};

use crate::AppDeps;

pub mod artifact_response;
pub mod ingress;
pub mod middleware;
pub mod routes;

pub(crate) fn router() -> Router<AppDeps> {
    Router::new()
        .merge(routes::health::router())
        .merge(routes::mcp::router())
        .merge(routes::oauth::router())
        .merge(routes::admin::router())
        .merge(routes::appearance::router())
        .merge(routes::discussions::router())
        .merge(routes::public_share::router())
        .merge(routes::thumbnails::router())
        .merge(routes::raw::router())
        .merge(routes::feedback::router())
        .merge(routes::state::router())
        .merge(routes::push::router())
        .merge(routes::data::router())
        .merge(routes::actions::router())
        .merge(routes::speech::router())
        .merge(routes::artifact::router())
        .merge(routes::gallery::router())
        .merge(routes::workspace::router())
        .merge(routes::starters::router())
        .merge(routes::collections::router())
        .layer(axum_middleware::from_fn(middleware::express_etag))
}
