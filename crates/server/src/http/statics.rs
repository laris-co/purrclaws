//! The built web page (`dist/`): files as they are, the app itself for any other path (one page, its routes are in the
//! browser), and a JSON 404 for an API path nothing answered.

use std::path::{Component, Path};
use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{Method, StatusCode, header};
use axum::response::{IntoResponse, Response};

use super::{Fail, schema};
use crate::App;

/// Whatever no route took.
pub async fn fallback(State(app): State<Arc<App>>, req: Request) -> Response {
    let path = req.uri().path().to_string();
    if path.starts_with("/api/") || path == "/api" {
        // a route the Bun server has and this one does not yet: said plainly, so nobody takes it for a wrong address
        if schema::is_known(req.method().as_str(), &path) {
            return Fail::new(501, "not ported to the Rust server yet").into_response();
        }
        return Fail::not_found("not found").into_response();
    }
    let head = req.method() == Method::HEAD;
    let rel = if path == "/" { "index.html" } else { path.trim_start_matches('/') };
    let rel = percent(rel);
    let safe = Path::new(&rel).components().all(|c| matches!(c, Component::Normal(_)));
    if safe && let Some(r) = file(&app.settings.dist, &rel, head).await {
        return r;
    }
    // a missing chunk is a 404, not the app (HTML as a module script is a confusing error)
    if path.starts_with("/assets/") {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    }
    match file(&app.settings.dist, "index.html", head).await {
        Some(r) => r,
        None => (StatusCode::SERVICE_UNAVAILABLE, "purrclaws: the web page is not built (bun --bun vite build)").into_response(),
    }
}

fn percent(s: &str) -> String {
    url::form_urlencoded::parse(format!("v={}", s.replace('+', "%2B").replace('&', "%26")).as_bytes())
        .next()
        .map(|(_, v)| v.into_owned())
        .unwrap_or_default()
}

async fn file(dist: &Path, rel: &str, head: bool) -> Option<Response> {
    let path = dist.join(rel);
    let f = tokio::fs::File::open(&path).await.ok()?;
    let meta = f.metadata().await.ok().filter(|m| m.is_file())?;
    // only hashed chunks (assets/) never change; the rest is asked for again, or a changed file under the same name
    // never reaches the browser
    let cache = if rel.starts_with("assets/") { "public, max-age=31536000, immutable" } else { "no-cache" };
    let mime = mime_guess::from_path(&path).first_or_octet_stream();
    let mime = if mime.type_() == "text" || mime.subtype() == "javascript" { format!("{mime};charset=utf-8") } else { mime.to_string() };
    let body = if head { Body::empty() } else { Body::from_stream(tokio_util::io::ReaderStream::new(f)) };
    Response::builder()
        .header(header::CONTENT_TYPE, mime)
        .header(header::CONTENT_LENGTH, meta.len())
        .header(header::CACHE_CONTROL, cache)
        .body(body)
        .ok()
}
