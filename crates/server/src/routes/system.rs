//! This server: what it is, what works now, its neighbours, its audit log, its role table and its API document. Git facts
//! and the repositories of this machine, for the pickers and the cards.

use std::path::Path;
use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, header};
use axum::routing::{get, post};
use indexmap::IndexMap;
use purr_engine::{Warm, is_session_id};
use serde::Deserialize;
use serde_json::{Value, json};

use super::Routes;
use crate::core::env;
use crate::core::git::{self, Where};
use crate::http::{B, Q, audit, openapi, peers, roles, schema};
use crate::workspaces::repos::{self, List};
use crate::workspaces::teams;
use crate::{App, VERSION, engines};

pub fn routes() -> Routes {
    Routes::new()
        .route("/api/info", get(info))
        .route("/api/working", get(working))
        .route("/api/audit", get(read_audit))
        .route("/api/roles", get(role_table))
        .route("/api/peer", get(peer))
        .route("/api/peers", get(all_peers))
        .route("/api/pool", get(pool))
        .route("/api/pool/omp", get(omp_pool))
        .route("/api/pool/release", post(release))
        .route("/api/repos", get(all_repos))
        .route("/api/where", get(where_all))
        .route("/openapi", get(openapi::page))
        .route("/openapi/json", get(openapi::document))
}

/// `claude` and `claudeVersion` are the page's old names for what runs a turn: here the default engine.
async fn info(State(app): State<Arc<App>>) -> Json<Value> {
    let s = &app.settings;
    let engine = engines::default_id(&app);
    let version = match app.engines.get(&engine) {
        Some(e) => json!(e.status().await.text),
        None => Value::Null,
    };
    // is there a model key, and which file it is read from (Settings > Engines shows it): never the key
    // (the container's start hands the key to the server on its standard input: the file the person knows is the one outside)
    let file =
        if s.key_on_stdin() { s.glm_key_on_host.as_deref().unwrap_or("(standard input)").into() } else { s.glm_key_file.to_string_lossy() };
    let glm = json!({ "from": app.glm_key().map(|_| "file"), "file": file });
    let mut v = json!({
        "host": s.host, "port": app.port(), "machine": s.machine, "version": VERSION, "sites": s.sites, "claude": engine, "claudeVersion": version,
        "home": s.home, "configFile": s.data("config.json"), "charter": teams::in_use(&app), "uploads": app.env.var("PURRBOT_UPLOADS"),
        "gateway": env::gateway(&app), "glm": glm, "terminals": app.terminals.view(), "fenced": s.fenced,
    });
    if env::without_pass(&app) {
        v["noPass"] = json!(true);
    }
    // the page then promises no desktop: no window to open, no WezTerm
    if s.container {
        v["container"] = json!(true);
    }
    Json(v)
}

async fn working(State(app): State<Arc<App>>) -> Json<Vec<String>> {
    Json(app.chat.working())
}

#[derive(Deserialize)]
struct Limit {
    limit: Option<f64>,
}
async fn read_audit(State(app): State<Arc<App>>, Q(q): Q<Limit>) -> Json<Vec<Value>> {
    Json(audit::read(&app, q.limit.unwrap_or(200.0).max(1.0) as usize))
}

async fn role_table() -> Json<Value> {
    Json(roles::table(schema::known().map(String::from)))
}

/// Which server runs a machine's bots: this one, or one from `PURRBOT_PEERS` (the CLI asks there).
#[derive(Deserialize)]
struct Machine {
    machine: Option<String>,
}
async fn peer(State(app): State<Arc<App>>, Q(q): Q<Machine>) -> Json<Value> {
    let m = q.machine.unwrap_or_default().to_lowercase();
    Json(if m.is_empty() || m == app.settings.machine {
        json!({ "local": true, "host": app.settings.machine })
    } else {
        json!({ "local": false, "machine": m, "url": peers::url_of(&app, &m) })
    })
}
async fn all_peers(State(app): State<Arc<App>>, headers: HeaderMap) -> Json<Value> {
    let origin = headers.get(header::ORIGIN).and_then(|o| o.to_str().ok());
    Json(json!({ "tailnet": peers::tailnet(&app, origin).await }))
}

/// `warm` was the old server's process per session. There is none here: thClaws runs in this program, omp in one host.
async fn pool(State(app): State<Arc<App>>) -> Json<Value> {
    Json(json!({ "engine": engines::default_id(&app), "warm": [] }))
}
async fn omp_pool(State(app): State<Arc<App>>) -> Json<Vec<Warm>> {
    Json(match app.engines.get("omp") {
        Some(e) => e.warm().await,
        None => Vec::new(),
    })
}

#[derive(Deserialize)]
struct Sessions {
    sessions: Option<Vec<String>>,
}
/// A terminal outside the server is about to write these sessions: whatever an engine holds of them goes first.
async fn release(State(app): State<Arc<App>>, B(b): B<Sessions>) -> Json<Value> {
    let ids: Vec<String> = b.sessions.unwrap_or_default().into_iter().filter(|s| is_session_id(s) && !app.chat.is_busy(s)).collect();
    let mut released: Vec<String> = Vec::new();
    for e in app.engines.list() {
        let held: Vec<String> = e.warm().await.into_iter().flat_map(|w| w.sessions).collect();
        for id in &ids {
            e.release(id).await;
            if held.contains(id) && !released.contains(id) {
                released.push(id.clone());
            }
        }
    }
    app.log.add("pool.release", None, json!({ "asked": ids.len(), "released": released.len() }));
    Json(json!({ "released": released }))
}

async fn all_repos(State(app): State<Arc<App>>) -> Json<Arc<List>> {
    Json(repos::list(&app).await)
}

#[derive(Deserialize)]
struct Folders {
    #[serde(default)]
    cwd: Vec<String>,
}
async fn where_all(Q(q): Q<Folders>) -> Json<IndexMap<String, Where>> {
    let asked = q.cwd.into_iter().take(200).filter(|c| c.starts_with('/'));
    let all = tokio::task::spawn_blocking(move || asked.map(|c| (git::where_is(Path::new(&c)), c)).map(|(w, c)| (c, w)).collect()).await;
    Json(all.unwrap_or_default())
}
