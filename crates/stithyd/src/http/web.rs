use std::borrow::Cow;

use axum::body::Body;
use axum::http::{StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use rust_embed::RustEmbed;

#[derive(RustEmbed)]
#[folder = "$STITHY_WEB_DIST"]
struct WebAssets;

/// A file of the built web UI.
pub(crate) fn asset(path: &str) -> Option<Cow<'static, [u8]>> {
    WebAssets::get(path).map(|f| f.data)
}

/// Serves the SPA: real files by path, `index.html` for client-side routes.
pub async fn static_handler(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    if path.starts_with("api/") || path == "api" {
        return super::ApiError::NotFound.into_response();
    }
    if let Some(file) = (!path.is_empty()).then(|| asset(path)).flatten() {
        let mime = mime_guess::from_path(path).first_or_octet_stream();
        // Vite fingerprints everything under assets/, so it can be cached forever.
        let cache = if path.starts_with("assets/") {
            "public, max-age=31536000, immutable"
        } else {
            "no-cache"
        };
        return (
            [(header::CONTENT_TYPE, mime.as_ref()), (header::CACHE_CONTROL, cache)],
            Body::from(file.into_owned()),
        )
            .into_response();
    }
    match asset("index.html") {
        Some(index) => (
            [
                (header::CONTENT_TYPE, "text/html; charset=utf-8"),
                (header::CACHE_CONTROL, "no-cache"),
            ],
            Body::from(index.into_owned()),
        )
            .into_response(),
        None => (StatusCode::NOT_FOUND, "web UI not built").into_response(),
    }
}
