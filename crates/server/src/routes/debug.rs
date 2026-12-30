//! What happens behind the page: the debug log as a stream, the page's own telemetry, the time of each route, and
//! OpenTelemetry sent to this server (it goes into the same log, never anywhere else).

use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde::Deserialize;
use serde_json::{Value, json};

use super::Routes;
use crate::App;
use crate::core::debug::otel_ingest;
use crate::http::{B, Q, Who, users};

/// A comment on a quiet stream, so nothing in between closes it.
const PING: Duration = Duration::from_secs(15);
/// The largest body of OpenTelemetry.
const MAX_OTEL: usize = 16 * 1024 * 1024;

pub fn routes() -> Routes {
    Routes::new()
        .route("/api/debug", get(stream))
        .route("/api/debug/client", post(client))
        .route("/api/debug/routes", get(route_times))
        .route("/api/debug/handlers", get(handler_times))
        .route("/otel/v1/{*signal}", post(otel).layer(DefaultBodyLimit::max(MAX_OTEL)))
}

#[derive(Deserialize)]
struct Of {
    session: Option<String>,
}

/// Every kept event that matches, then the live ones: `data: <JSON>` each.
async fn stream(State(app): State<Arc<App>>, who: Who, Q(of): Q<Of>) -> Response {
    let session = of.session.filter(|s| !s.is_empty());
    let body = async_stream::stream! {
        let mut newest = app.log.newest();
        let mut seen = 0;
        let mut ping = tokio::time::interval_at(tokio::time::Instant::now() + PING, PING);
        // signed out, blocked, or no admin any more: nothing further is for them
        let over = users::no_longer(&app, &who, users::still_in);
        tokio::pin!(over);
        loop {
            // the number first, then the events: what comes in between is read now and not told again
            let upto = *newest.borrow_and_update();
            if !users::still_in(&app, &who) {
                break;
            }
            let events = app.log.since(seen, session.as_deref());
            seen = events.last().map_or(upto, |e| e.seq.max(upto));
            if !events.is_empty() {
                let text: String = events.iter().filter_map(|e| serde_json::to_string(e).ok()).map(|j| format!("data: {j}\n\n")).collect();
                yield Ok::<_, Infallible>(Bytes::from(text));
            }
            tokio::select! {
                more = newest.changed() => if more.is_err() { break },
                _ = app.closing.cancelled() => break,
                _ = &mut over => break,
                _ = ping.tick() => yield Ok(Bytes::from_static(b": ping\n\n")),
            }
        }
    };
    ([(header::CONTENT_TYPE, "text/event-stream"), (header::CACHE_CONTROL, "no-store")], Body::from_stream(body)).into_response()
}

#[derive(Deserialize)]
struct Told {
    kind: Option<String>,
    session: Option<String>,
    data: Option<Value>,
}

/// The page's errors, its sockets' states, its slow and failed fetches: `app.<kind>`.
async fn client(State(app): State<Arc<App>>, B(told): B<Told>) -> Json<Value> {
    let kind = told.kind.unwrap_or_else(|| "client".into());
    let kind: String = kind.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-')).take(40).collect();
    app.log.add(&format!("app.{kind}"), told.session.as_deref(), told.data.unwrap_or_else(|| json!({})));
    Json(json!({ "ok": true }))
}

async fn route_times(State(app): State<Arc<App>>) -> Json<Vec<Value>> {
    Json(app.stats.view())
}
async fn handler_times(State(app): State<Arc<App>>) -> Json<Vec<Value>> {
    Json(app.stats.handlers())
}

/// OTLP as JSON. A body that is not JSON is no records, as the exporter wants to hear nothing about it.
async fn otel(State(app): State<Arc<App>>, uri: Uri, body: Bytes) -> Json<Value> {
    let metrics = !uri.path().ends_with("/logs");
    let read = move || otel_ingest(&app.log, metrics, &serde_json::from_slice(&body).unwrap_or_default());
    // 16 MB of records are read and masked for a while
    let n = tokio::task::spawn_blocking(read).await.unwrap_or_default();
    Json(json!({ "partialSuccess": {}, "accepted": n }))
}
