//! Sessions: the list, one session's messages, and what can be done to one. Who writes it, its status, health, sleep and
//! what herdr does with it are issue #9's other half.

use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::Routes;
use crate::App;
use crate::http::{B, Fail, Q, SessionId};
use crate::sessions::{cut, fork, history, index, names, origin, table, tail, writer};
use crate::workspaces::{github, store};

pub fn routes() -> Routes {
    Routes::new()
        .route("/api/sessions", get(list))
        .route("/api/sessions/table", get(whole_table))
        .route("/api/sessions/{id}", get(messages))
        .route("/api/sessions/{id}/meta", get(meta))
        .route("/api/sessions/{id}/tail", get(end))
        .route("/api/sessions/{id}/rename", post(rename))
        .route("/api/sessions/{id}/fork", post(copy))
        .route("/api/sessions/{id}/file", post(file))
        .route("/api/github", post(on_github))
}

#[derive(Deserialize)]
struct ListQuery {
    limit: Option<f64>,
    dir: Option<String>,
}

// slow file work of a handler, off the async threads
async fn off<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, Fail> {
    tokio::task::spawn_blocking(f).await.map_err(|e| Fail::new(500, e.to_string()))
}

async fn list(State(app): State<Arc<App>>, Q(q): Q<ListQuery>) -> Result<Response, Fail> {
    let limit = q.limit.unwrap_or(50.0).max(0.0) as usize;
    let rows = match q.dir.filter(|d| !d.is_empty()) {
        Some(d) => Arc::new(index::list_dir(&app, &app.settings.expand(&d), limit).await),
        None => index::list(&app, false).await.rows,
    };
    off(move || Json(table::list_rows(&app, rows.iter().take(limit))).into_response()).await
}

#[derive(Deserialize)]
struct TableQuery {
    limit: Option<f64>,
    refresh: Option<String>,
}

// written as it is: a `json!` of 1,000 rows makes a tree of 10,000 texts first, which took most of the time
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Table {
    built_at: u64,
    build_ms: u64,
    refreshing: bool,
    rows: Vec<table::TableRow>,
}

async fn whole_table(State(app): State<Arc<App>>, Q(q): Q<TableQuery>) -> Result<Response, Fail> {
    let l = index::list(&app, q.refresh.is_some()).await;
    let limit = q.limit.unwrap_or(1000.0).max(1.0) as usize;
    off(move || {
        let rows = table::rows(&app, l.rows.iter().take(limit));
        Json(Table { built_at: l.built_at, build_ms: l.build_ms, refreshing: l.refreshing, rows }).into_response()
    })
    .await
}

#[derive(Deserialize)]
struct Times {
    /// `1`: every message says when it was written (`at`, ms). The app shows it; the page never asked
    times: Option<String>,
}
async fn messages(
    State(app): State<Arc<App>>, SessionId(id): SessionId, Q(q): Q<Times>, h: HeaderMap,
) -> Result<Response, Fail> {
    let seen = h.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok());
    let a = history::of(&app, &id, seen).await?;
    let mut r = match a.body {
        Some(mut talk) => {
            talk.times = q.times.is_some_and(|t| t == "1");
            ([(header::CONTENT_TYPE, "application/json")], talk.into_body()).into_response()
        }
        None => StatusCode::NOT_MODIFIED.into_response(),
    };
    if let Some(e) = a.etag.and_then(|e| HeaderValue::from_str(&e).ok()) {
        r.headers_mut().insert(header::ETAG, e);
    }
    Ok(r)
}

async fn meta(State(app): State<Arc<App>>, SessionId(id): SessionId) -> Result<Json<Value>, Fail> {
    let r = index::get(&app, &id).await.ok_or_else(|| Fail::not_found("no such session"))?;
    Ok(Json(json!({ "cwd": r.cwd, "title": r.title() })))
}

#[derive(Deserialize)]
struct Last {
    last: Option<f64>,
}
async fn end(State(app): State<Arc<App>>, SessionId(id): SessionId, Q(q): Q<Last>) -> Result<Json<Value>, Fail> {
    let last = q.last.map_or(tail::LAST, |n| n.max(0.0) as usize);
    tail::of(&app, &id, last).await.map(Json).ok_or_else(|| Fail::not_found("no such session"))
}

#[derive(Deserialize)]
struct Rename {
    title: Option<String>,
}

async fn rename(State(app): State<Arc<App>>, SessionId(id): SessionId, B(b): B<Rename>) -> Result<Json<Value>, Fail> {
    let title = cut(b.title.as_deref().unwrap_or_default().trim(), 200);
    if title.is_empty() {
        return Err(Fail::bad("empty title"));
    }
    if let Some(w) = writer::of(&app, &id).await {
        return Err(Fail::conflict(format!("this session is being written by {}; rename it when that ends", w.by)));
    }
    names::set_title(&app, &id, title).await?;
    Ok(Json(json!({ "ok": true, "title": title })))
}

#[derive(Deserialize, Default)]
struct Fork {
    title: Option<String>,
    origin: Option<String>,
    via: Option<String>,
}

// works while somebody else writes the original: the copy has no writer, so it goes on here at once
async fn copy(State(app): State<Arc<App>>, SessionId(id): SessionId, B(b): B<Fork>) -> Result<Json<Value>, Fail> {
    // on its own: an asker who goes away does not leave half a copy, without its name or whose it is
    tokio::spawn(copied(app, id, b)).await.map_err(|e| Fail::new(500, e.to_string()))?
}
async fn copied(app: Arc<App>, id: String, b: Fork) -> Result<Json<Value>, Fail> {
    let r = index::get(&app, &id).await.ok_or_else(|| Fail::not_found("no such session"))?;
    let new = fork::copy(&app, &r, b.title.as_deref()).await?;
    let by = writer::of(&app, &id).await;
    app.log.add("session.fork", Some(&id), json!({ "to": new, "writer": by, "tag": r.tag }));
    let (at, to) = (app.clone(), new.clone());
    off(move || origin::copy(&at, &id, &to, b.origin.as_deref() == Some("human"), b.via.as_deref())).await?;
    let cwd = Some(&r.cwd).filter(|c| !c.is_empty());
    Ok(Json(json!({ "sessionId": new, "cwd": cwd })))
}

#[derive(Deserialize)]
struct Into {
    workspace: Option<String>,
}

// file a session under its team's bot (by the folder it ran in), so the team's page lists it
async fn file(State(app): State<Arc<App>>, SessionId(id): SessionId, B(b): B<Into>) -> Result<Json<Value>, Fail> {
    if writer::of(&app, &id).await.is_some() {
        return Err(Fail::conflict("this session is running somewhere; file it when it is idle"));
    }
    let cwd = index::get(&app, &id).await.map(|r| r.cwd.clone()).filter(|c| !c.is_empty());
    let at = app.clone();
    let hit = off(move || store::for_path(&at, &cwd?, b.workspace.as_deref().filter(|w| !w.is_empty() && *w != "local"))).await?;
    let hit = hit.ok_or_else(|| Fail::not_found("no team workspace has this oracle as a bot"))?;
    names::set_tag(&app, &id, &store::session_tag(&hit.workspace, &hit.bot.id)).await?;
    app.log.add("session.filed", Some(&id), json!({ "workspace": hit.workspace, "bot": hit.bot.id }));
    Ok(Json(json!({ "workspace": hit.workspace, "bot": hit.bot.id, "name": hit.bot.name })))
}

#[derive(Deserialize)]
struct Paths {
    #[serde(default)]
    paths: Vec<String>,
}

async fn on_github(B(b): B<Paths>) -> Result<Json<IndexMap<String, Option<String>>>, Fail> {
    off(move || Json(github::urls(&b.paths))).await
}
