//! `server/routes/brain.ts` in Rust: a folder's memory index (`crate::brain`). Status, on and off, search, overview, a node,
//! the graph, and a build: plain, or as NDJSON with every line as it happens. New here: a build can be stopped.

use std::path::PathBuf;
use std::sync::Arc;

use axum::Json;
use axum::body::Body;
use axum::extract::State;
use axum::http::header::CONTENT_TYPE;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use futures::StreamExt;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio_stream::wrappers::UnboundedReceiverStream;

use super::Routes;
use crate::App;
use crate::brain::{self, build};
use crate::http::{B, Fail, Q};
use crate::workspaces::store;

pub fn routes() -> Routes {
    Routes::new()
        .route("/api/brain", get(read).put(switch))
        .route("/api/brain/search", post(search))
        .route("/api/brain/overview", get(overview))
        .route("/api/brain/node", get(node))
        .route("/api/brain/graph", get(graph))
        .route("/api/brain/build", post(start))
        .route("/api/brain/build/stop", post(stop))
}

#[derive(Deserialize)]
struct In {
    cwd: Option<String>,
}
fn folder(app: &App, cwd: Option<&str>) -> PathBuf {
    app.settings.expand(cwd.unwrap_or_default())
}

/// Work on files, off the async threads. What goes wrong is a 400 with its words, as the Bun server answered.
async fn on_files<T: Send + 'static>(
    app: &Arc<App>,
    cwd: Option<&str>,
    f: impl FnOnce(&App, PathBuf) -> anyhow::Result<T> + Send + 'static,
) -> Result<T, Fail> {
    let (app, dir) = (app.clone(), folder(app, cwd));
    let done = tokio::task::spawn_blocking(move || f(&app, dir)).await.map_err(|e| Fail::new(500, e.to_string()))?;
    done.map_err(|e| Fail::bad(format!("{e:#}")))
}

fn joined(a: impl serde::Serialize, b: impl serde::Serialize) -> anyhow::Result<Value> {
    let mut v = serde_json::to_value(a)?;
    if let (Some(v), Value::Object(b)) = (v.as_object_mut(), serde_json::to_value(b)?) {
        v.extend(b);
    }
    Ok(v)
}

async fn read(State(app): State<Arc<App>>, Q(q): Q<In>) -> Result<Json<Value>, Fail> {
    on_files(&app, q.cwd.as_deref(), |app, dir| joined(brain::status(&dir), brain::pending(app, &dir))).await.map(Json)
}

#[derive(Deserialize)]
struct Switch {
    cwd: Option<String>,
    on: Option<bool>,
}
async fn switch(State(app): State<Arc<App>>, B(b): B<Switch>) -> Result<Json<brain::Status>, Fail> {
    on_files(&app, b.cwd.as_deref(), move |_, dir| brain::set_on(&dir, b.on == Some(true))).await.map(Json)
}

#[derive(Deserialize)]
struct Ask {
    cwd: Option<String>,
    q: Option<String>,
    k: Option<f64>,
}
async fn search(State(app): State<Arc<App>>, B(b): B<Ask>) -> Result<Json<Value>, Fail> {
    let k = b.k.unwrap_or(5.0).clamp(1.0, 20.0) as usize;
    let f = brain::find(&app, &folder(&app, b.cwd.as_deref()), b.q.as_deref().unwrap_or_default(), k).await;
    let f = f.map_err(|e| Fail::bad(format!("{e:#}")))?;
    let hits: Vec<Value> = f.hits.iter().map(|h| json!({ "brain": f.brain, "where": h.place, "score": h.score, "text": h.text })).collect();
    Ok(Json(json!({ "hits": hits, "ms": f.ms })))
}

async fn overview(State(app): State<Arc<App>>, Q(q): Q<In>) -> Result<Json<Value>, Fail> {
    on_files(&app, q.cwd.as_deref(), |app, dir| joined(brain::overview(app, &dir), brain::pending(app, &dir))).await.map(Json)
}

#[derive(Deserialize)]
struct One {
    cwd: Option<String>,
    i: Option<f64>,
}
async fn node(State(app): State<Arc<App>>, Q(q): Q<One>) -> Result<Json<Option<brain::Node>>, Fail> {
    on_files(&app, q.cwd.as_deref(), move |app, dir| brain::node(app, &dir, q.i.unwrap_or(-1.0))).await.map(Json)
}

async fn graph(State(app): State<Arc<App>>, Q(q): Q<In>) -> Result<Json<brain::Graph>, Fail> {
    on_files(&app, q.cwd.as_deref(), |app, dir| brain::graph(app, &dir)).await.map(Json)
}

#[derive(Deserialize)]
struct Order {
    cwd: Option<String>,
    name: Option<String>,
    title: Option<String>,
    model: Option<String>,
    workspace: Option<String>,
}
#[derive(Deserialize)]
struct How {
    stream: Option<String>,
}

/// What a build is told about the bot and its team.
fn seed(app: &App, b: Order) -> build::Seed {
    let folder = folder(app, b.cwd.as_deref());
    let some = |s: Option<String>| s.filter(|s| !s.is_empty());
    let ws = some(b.workspace).and_then(|w| store::get(app, &w));
    let mates = ws.iter().flat_map(|w| &w.bots).filter(|x| folder != std::path::Path::new(&x.cwd)).take(12);
    build::Seed {
        name: some(b.name).or_else(|| Some(folder.file_name()?.to_string_lossy().into_owned())).unwrap_or_else(|| "bot".into()),
        title: some(b.title),
        model: some(b.model),
        mates: mates.map(|x| (x.name.clone(), x.title.clone().filter(|t| !t.is_empty()))).collect(),
        team: ws.as_ref().map(|w| w.name.clone()),
        folder,
    }
}

async fn start(State(app): State<Arc<App>>, Q(how): Q<How>, B(b): B<Order>) -> Result<Response, Fail> {
    let seed = seed(&app, b);
    if how.stream.is_none_or(|s| s.is_empty()) {
        if !seed.folder.exists() {
            return Err(Fail::bad(format!("no such folder: {}", seed.folder.display())));
        }
        let done = build::build(&app, seed, |_| {}).await.map_err(|e| Fail::bad(e.to_string()))?;
        return Ok(Json(done).into_response());
    }
    // the build goes on when the reader leaves (the page says so); Stop ends it
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<Value>();
    let lines = tx.clone();
    tokio::spawn(async move {
        let say = move |l: &str| drop(lines.send(json!({ "type": "log", "line": l.chars().take(300).collect::<String>() })));
        let _ = tx.send(match build::build(&app, seed, say).await {
            Ok(done) => json!({ "type": "done", "status": done }),
            Err(e) => json!({ "type": "error", "message": e.to_string() }),
        });
    });
    let body = UnboundedReceiverStream::new(rx).map(|v| Ok::<_, std::convert::Infallible>(format!("{v}\n")));
    Ok(([(CONTENT_TYPE, "application/x-ndjson")], Body::from_stream(body)).into_response())
}

async fn stop(State(app): State<Arc<App>>, B(b): B<In>) -> Json<Value> {
    Json(json!({ "stopped": build::stop(&app, &folder(&app, b.cwd.as_deref())) }))
}
