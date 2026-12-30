//! A chat turn and what hangs off it: start and stop a turn (a stream of JSON lines), the permission cards, a picture a
//! reply names, an upload, the proof log.

use std::sync::Arc;

use axum::Json;
use axum::body::{Body, to_bytes};
use axum::extract::{Request, State};
use axum::http::{HeaderValue, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use bytes::Bytes;
use futures::StreamExt;
use purr_engine::{Answer, Approver, Ask};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio_util::io::ReaderStream;

use super::Routes;
use crate::App;
use crate::chat::turn::TurnRequest;
use crate::chat::{approvals, approver, turn};
use crate::http::{B, Fail, Q, SessionId, Who, users};
use crate::sessions::{proof, uploads};

pub fn routes() -> Routes {
    Routes::new()
        .route("/api/turn", post(start))
        .route("/api/turn/stop", post(stop))
        .route("/api/approvals", get(cards))
        .route("/api/approvals/ask", post(ask))
        .route("/api/approvals/{id}", post(answer))
        .route("/api/file", get(picture))
        .route("/api/upload", post(upload))
        .route("/api/proof", get(read_proof))
        .route("/api/proof/started", get(started))
        .route("/api/proof/run", post(run_proof))
}

/// One turn, one event per line. Leaving only detaches: the turn runs to its end. So does signing out, and there the server
/// ends the answer: what is said from then on is read by who signs in again.
async fn start(State(app): State<Arc<App>>, who: Who, B(order): B<TurnRequest>) -> Result<Response, Fail> {
    let events = turn::start(&app, order, &who).await?;
    let events = events.take_until(async move { users::no_longer(&app, &who, users::still_in).await });
    let lines = events.map(|e| {
        let mut l = serde_json::to_vec(&e)?;
        l.push(b'\n');
        Ok::<_, serde_json::Error>(Bytes::from(l))
    });
    let head = [(header::CONTENT_TYPE, "application/x-ndjson"), (header::CACHE_CONTROL, "no-store")];
    Ok((head, Body::from_stream(lines)).into_response())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Which {
    turn_id: Option<String>,
    session_id: Option<String>,
}
async fn stop(State(app): State<Arc<App>>, B(w): B<Which>) -> Json<Value> {
    let stopped = app.chat.stop(w.turn_id.as_deref(), w.session_id.as_deref());
    app.log.add("turn.stop", w.session_id.as_deref(), json!({ "turnId": w.turn_id, "found": stopped }));
    Json(json!({ "stopped": stopped }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Question {
    turn: Option<String>,
    tool: Option<String>,
    input: Option<Value>,
    tool_use_id: Option<String>,
}
/// A program that a turn started (it knows the turn by `PURRBOT_TURN`) asks the person before it does something: the same
/// card, the same rules.
async fn ask(State(app): State<Arc<App>>, B(q): B<Question>) -> Json<Value> {
    let turn = q.turn.as_deref().and_then(|t| app.chat.approver_of(t));
    let (Some(a), Some(tool)) = (turn, q.tool.filter(|t| !t.is_empty())) else {
        return Json(json!({ "behavior": "deny", "message": "that turn is not running in purrbot" }));
    };
    let input = q.input.unwrap_or_else(|| json!({}));
    let call = Ask { kind: approver::kind_of(&tool), tool, input: input.clone(), tool_use_id: q.tool_use_id };
    Json(approver::as_behavior(a.ask(call).await, input))
}

#[derive(Deserialize)]
struct Of {
    session: Option<String>,
}
async fn cards(State(app): State<Arc<App>>, Q(q): Q<Of>) -> Json<Vec<approvals::Card>> {
    Json(app.chat.approvals.waiting(q.session.as_deref().filter(|s| !s.is_empty())))
}

#[derive(Deserialize)]
struct Said {
    allow: Option<bool>,
    always: Option<bool>,
    reason: Option<String>,
}
async fn answer(State(app): State<Arc<App>>, SessionId(id): SessionId, B(a): B<Said>) -> Result<Json<Value>, Fail> {
    let a = match (a.allow, a.always) {
        (Some(true), Some(true)) => Answer::AllowAlways,
        (Some(true), _) => Answer::Allow,
        _ => Answer::Deny(a.reason.unwrap_or_else(|| "The human said no.".into())),
    };
    if approvals::answer(&app, &id, a) {
        Ok(Json(json!({ "ok": true })))
    } else {
        Err(Fail::not_found("that approval is no longer waiting"))
    }
}

#[derive(Deserialize)]
struct Path {
    path: Option<String>,
}
/// A picture on this computer that a reply names. Pictures only, by their ending, at most 40 MB.
async fn picture(State(app): State<Arc<App>>, Q(q): Q<Path>) -> Result<Response, Fail> {
    let path = app.settings.expand(q.path.as_deref().unwrap_or_default());
    let ending = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let kind = match ending.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "svg" => "image/svg+xml",
        _ => return Err(Fail::bad("images only")),
    };
    // looked at before it is opened: opening a pipe with such a name would wait for ever
    let there = tokio::fs::metadata(&path).await.ok().filter(|m| m.is_file()).ok_or_else(|| Fail::not_found("not found"))?;
    if there.len() > 40 * 1024 * 1024 {
        return Err(Fail::new(413, "too large"));
    }
    let f = tokio::fs::File::open(&path).await.map_err(|_| Fail::not_found("not found"))?;
    let mut r = Body::from_stream(ReaderStream::new(f)).into_response();
    let h = r.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(kind));
    h.insert(header::CONTENT_LENGTH, there.len().into());
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    // an SVG opened by itself is a page: it may draw, never run a script as this app
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; style-src 'unsafe-inline'; img-src data:; sandbox"),
    );
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    Ok(r)
}

#[derive(Deserialize)]
struct File {
    name: Option<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
}
/// Stage a file for a turn: the raw file is the body.
async fn upload(State(app): State<Arc<App>>, who: Who, Q(q): Q<File>, req: Request) -> Result<Json<uploads::Staged>, Fail> {
    let person = (!who.is_admin()).then_some(who.id.as_str());
    let place = app.crowd.place(person).await;
    // read to the limit and no further, whatever its length says
    let bytes = to_bytes(req.into_body(), uploads::MAX).await.map_err(|_| Fail::new(500, "file over 20 MB"))?;
    if let Some(id) = person {
        let most = app.chat.limits.read().unwrap_or_else(|p| p.into_inner()).disk_mb;
        app.crowd.stage(id, bytes.len(), most)?;
    }
    let save = move || {
        let _place = place; // the file is in memory until it is written
        uploads::save(&app, q.name.as_deref(), q.kind.as_deref(), &bytes)
    };
    Ok(Json(tokio::task::spawn_blocking(save).await.map_err(anyhow::Error::from)??))
}

#[derive(Deserialize)]
struct Limit {
    limit: Option<f64>,
}
/// `limit` as the Bun server took it: 0 is all.
pub(super) fn limit_of(n: Option<f64>, or: usize) -> usize {
    match n {
        None => or,
        Some(n) if n >= 1.0 => n as usize,
        Some(_) => usize::MAX,
    }
}
async fn read_proof(State(app): State<Arc<App>>, Q(q): Q<Limit>) -> Result<Json<Vec<Value>>, Fail> {
    let read = move || proof::read(&app, limit_of(q.limit, 200));
    Ok(Json(tokio::task::spawn_blocking(read).await.map_err(anyhow::Error::from)?))
}

#[derive(Deserialize)]
struct Dir {
    dir: Option<String>,
}
async fn started(State(app): State<Arc<App>>, Q(q): Q<Dir>) -> Result<Json<Value>, Fail> {
    let read = move || proof::started_for(&app, q.dir.as_deref().unwrap_or_default());
    let sessions = tokio::task::spawn_blocking(read).await.map_err(anyhow::Error::from)?;
    Ok(Json(json!({ "sessions": sessions })))
}

/// The Bun server ran a script that compared engines and logins; here each engine gets one tiny turn. A `token` in the body
/// is ignored: the engines have one key.
async fn run_proof(State(app): State<Arc<App>>) -> Json<Value> {
    let (ok, output) = proof::run(&app).await;
    Json(json!({ "ok": ok, "output": output }))
}
