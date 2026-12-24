//! Delivery for private portal pages and their public, content-addressed workspace assets.
//! The listener's `no-transform` stops the edge compressing these pages, so the origin does it.
//! This is deliberately opt-in. Never transform artifact bodies, downloads or streams.

use std::{io::Write, sync::LazyLock};

use axum::{
    Router,
    body::Bytes,
    http::{HeaderMap, HeaderValue, header},
    response::{IntoResponse, Response},
    routing::get,
};
use flate2::{Compression, write::GzEncoder};

use crate::render::portal::assets;

fn gzip(bytes: &[u8], level: Compression) -> Option<Bytes> {
    let mut encoder = GzEncoder::new(Vec::new(), level);
    encoder.write_all(bytes).ok()?;
    let compressed = encoder.finish().ok()?;
    (compressed.len() < bytes.len()).then(|| compressed.into())
}

// A named coding takes precedence over '*', including an explicit exclusion.
// Treat malformed quality values as refusals rather than sending unwanted gzip.
fn wants_gzip(headers: &HeaderMap) -> bool {
    let (mut gzip, mut wildcard, mut identity) = (None, None, None);
    for part in headers
        .get_all(header::ACCEPT_ENCODING)
        .iter()
        .filter_map(|line| line.to_str().ok())
        .flat_map(|line| line.split(','))
    {
        let mut fields = part.split(';');
        let name = fields.next().unwrap_or_default().trim();
        let slot = if name.eq_ignore_ascii_case("gzip") {
            &mut gzip
        } else if name == "*" {
            &mut wildcard
        } else if name.eq_ignore_ascii_case("identity") {
            &mut identity
        } else {
            continue;
        };
        let quality = match fields.next() {
            None => 1.0,
            Some(field) => field
                .split_once('=')
                .filter(|(key, _)| key.trim().eq_ignore_ascii_case("q") && fields.next().is_none())
                .and_then(|(_, value)| value.trim().parse::<f32>().ok())
                .filter(|q| (0.0..=1.0).contains(q))
                .unwrap_or(0.0),
        };
        *slot = Some(quality);
    }
    let quality = gzip.or(wildcard).unwrap_or(0.0);
    quality > 0.0 && quality >= identity.unwrap_or(0.0)
}

fn encoded(body: Bytes, compressed: Option<Bytes>) -> Response {
    let mut response = if let Some(bytes) = compressed {
        ([(header::CONTENT_ENCODING, "gzip")], bytes).into_response()
    } else {
        body.into_response()
    };
    response
        .headers_mut()
        .insert(header::VARY, HeaderValue::from_static("Accept-Encoding"));
    response
}

pub(super) async fn page_html(headers: &HeaderMap, html: String) -> Response {
    let body = Bytes::from(html);
    let compressed = if body.len() >= 1024 && wants_gzip(headers) {
        let input = body.clone();
        tokio::task::spawn_blocking(move || gzip(&input, Compression::default()))
            .await
            .unwrap_or_default()
    } else {
        None
    };
    let mut response = encoded(body, compressed);
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

// Exact paths only. No directory mount, request-derived filenames or tenant data.
static FILES: LazyLock<Vec<(&'static assets::Asset, Option<Bytes>)>> = LazyLock::new(|| {
    assets::all()
        .into_iter()
        .map(|asset| (asset, gzip(asset.content.as_bytes(), Compression::best())))
        .collect()
});

pub(crate) fn router<S: Clone + Send + Sync + 'static>() -> Router<S> {
    let mut router = Router::new();
    for &(asset, ref compressed) in FILES.iter() {
        let body = Bytes::from_static(asset.content.as_bytes());
        let etag = HeaderValue::from_str(&crate::http::middleware::weak_etag(&body))
            .expect("workspace ETag");
        router = router.route(
            &asset.path,
            get(move |headers: HeaderMap| async move {
                let mut response =
                    encoded(body, compressed.clone().filter(|_| wants_gzip(&headers)));
                let headers = response.headers_mut();
                headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(asset.mime));
                headers.insert(
                    header::CACHE_CONTROL,
                    HeaderValue::from_static("public, max-age=31536000, immutable"),
                );
                headers.insert(header::ETAG, etag);
                headers.insert(
                    header::X_CONTENT_TYPE_OPTIONS,
                    HeaderValue::from_static("nosniff"),
                );
                headers.insert(
                    "cross-origin-resource-policy",
                    HeaderValue::from_static("same-origin"),
                );
                response
            }),
        );
    }
    router
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::{Body, to_bytes},
        http::{Request, StatusCode},
        middleware::from_fn,
    };
    use flate2::read::GzDecoder;
    use std::io::Read;
    use tower::ServiceExt;

    fn accepts(value: &'static str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(header::ACCEPT_ENCODING, HeaderValue::from_static(value));
        headers
    }

    #[test]
    fn encoding_negotiation_honors_specific_exclusions_and_preferences() {
        assert!(!wants_gzip(&HeaderMap::new()));
        for value in [
            "",
            "br",
            "gzip;q=0, *",
            "gzip;q=bad",
            "gzip; q=0.2, identity;q=0.9",
        ] {
            assert!(!wants_gzip(&accepts(value)), "{value}");
        }
        for value in ["gzip", "br, GZip; Q=1.0", "*;q=0.8", "identity;q=0, gzip"] {
            assert!(wants_gzip(&accepts(value)), "{value}");
        }
        let mut headers = accepts("*");
        headers.append(
            header::ACCEPT_ENCODING,
            HeaderValue::from_static("gzip;q=0"),
        );
        assert!(!wants_gzip(&headers));
    }

    async fn decode(response: Response) -> String {
        assert_eq!(response.headers()[header::CONTENT_ENCODING], "gzip");
        assert_eq!(response.headers()[header::VARY], "Accept-Encoding");
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let mut text = String::new();
        GzDecoder::new(&bytes[..])
            .read_to_string(&mut text)
            .unwrap();
        assert!(bytes.len() < text.len());
        text
    }

    #[tokio::test]
    async fn private_pages_round_trip_with_or_without_gzip() {
        let html = "<p>private gallery</p>".repeat(1024);
        let compressed = page_html(&accepts("gzip"), html.clone()).await;
        assert_eq!(compressed.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(decode(compressed).await, html);
        let plain = page_html(&accepts("gzip;q=0"), html.clone()).await;
        assert_eq!(plain.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(plain.headers()[header::VARY], "Accept-Encoding");
        assert!(!plain.headers().contains_key(header::CONTENT_ENCODING));
        assert_eq!(to_bytes(plain.into_body(), usize::MAX).await.unwrap(), html);
    }

    #[tokio::test]
    async fn only_fingerprinted_workspace_assets_are_immutable() {
        let app = router::<()>().layer(from_fn(crate::http::middleware::express_etag));
        for asset in assets::all() {
            assert!(asset.path.contains(&crate::artifacts::digest::sha256_hex(
                asset.content.as_bytes()
            )));
            if asset.path.ends_with("/gallery.js") {
                assert!(asset.content.contains("markNotificationsSeen"));
            }
            let get = || Request::get(&asset.path);
            let response = app
                .clone()
                .oneshot(
                    get()
                        .header(header::ACCEPT_ENCODING, "gzip")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            let headers = response.headers();
            assert_eq!(headers[header::CONTENT_TYPE], asset.mime);
            assert_eq!(
                headers[header::CACHE_CONTROL],
                "public, max-age=31536000, immutable"
            );
            assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
            assert_eq!(headers["cross-origin-resource-policy"], "same-origin");
            let etag = headers[header::ETAG].clone();
            assert_eq!(decode(response).await, asset.content);
            let fresh = app
                .clone()
                .oneshot(
                    get()
                        .header(header::IF_NONE_MATCH, etag)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(fresh.status(), StatusCode::NOT_MODIFIED);
            assert_eq!(fresh.headers()[header::VARY], "Accept-Encoding");
        }
        let wrong = app
            .oneshot(
                Request::get("/assets/stale/gallery.js")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(wrong.status(), StatusCode::NOT_FOUND);
    }
}
