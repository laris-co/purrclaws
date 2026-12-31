//! Settings, and what a turn can run with: the engines, their models, the keys a folder can use. Also: starting over.

use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::routing::{get, post, put};
use purr_engine::Model;
use serde::Deserialize;
use serde_json::{Value, json};

use super::Routes;
use crate::chat::choice::{self, Choice};
use crate::core::env::{self, Auth, AuthOptions};
use crate::engines::{self, EngineView, services};
use crate::http::{B, Fail, P, Q};
use crate::workspaces::config::{self, Config};
use crate::workspaces::prefs::{self, Prefs};
use crate::workspaces::reset::{self, Moved, What};
use crate::{App, chat};

pub fn routes() -> Routes {
    Routes::new()
        .route("/api/config", get(read_config).put(write_config))
        .route("/api/prefs", get(read_prefs).put(write_prefs))
        .route("/api/reset", post(start_over))
        .route("/api/auth", get(credentials))
        .route("/api/engines", get(list_engines))
        .route("/api/engines/{id}", put(switch_engine))
        .route("/api/engines/{id}/models", get(engine_models))
        .route("/api/model-services", get(list_services))
        .route("/api/model-services/{id}", put(put_service).delete(remove_service))
        .route("/api/models", get(default_models))
        .route("/api/model-choice", get(read_choice).put(write_choice))
        .route("/api/omp/models", get(omp_models))
}

/// Who may sign in is not on this page: it has a way in of its own (/api/users/signin).
fn page_of(c: Config) -> Json<Config> {
    Json(Config { signin: None, ..c })
}
async fn read_config(State(app): State<Arc<App>>) -> Json<Config> {
    page_of(config::read(&app))
}
async fn write_config(State(app): State<Arc<App>>, B(body): B<Value>) -> Result<Json<Config>, Fail> {
    let c = config::write(&app, &body)?;
    let c = page_of(c);
    app.log.add("app.config", None, json!(c.0));
    chat::approvals::settle_skipped(&app);
    Ok(c)
}
async fn read_prefs(State(app): State<Arc<App>>) -> Json<Prefs> {
    Json(prefs::read(&app))
}
async fn write_prefs(State(app): State<Arc<App>>, B(body): B<Value>) -> Result<Json<Prefs>, Fail> {
    let p = prefs::write(&app, &body)?;
    chat::approvals::settle_skipped(&app);
    Ok(Json(p))
}

async fn start_over(State(app): State<Arc<App>>, B(what): B<What>) -> Result<Json<Moved>, Fail> {
    // uploads on another disk are copied: not on an async thread
    let a = app.clone();
    let r = tokio::task::spawn_blocking(move || reset::reset(&a, what)).await.map_err(|e| Fail::new(500, e.to_string()))??;
    app.log.add("app.reset", None, json!(r));
    Ok(Json(r))
}

#[derive(Deserialize)]
struct Folder {
    cwd: Option<String>,
    auth: Option<String>,
}
async fn credentials(State(app): State<Arc<App>>, Q(q): Q<Folder>) -> Json<AuthOptions> {
    let cwd = q.cwd.filter(|c| !c.is_empty()).map(|c| app.settings.expand(&c));
    Json(env::options(&app, cwd).await)
}

async fn list_engines(State(app): State<Arc<App>>) -> Json<Vec<EngineView>> {
    Json(engines::views(&app).await)
}
#[derive(Deserialize)]
struct Named {
    id: String,
}
async fn switch_engine(State(app): State<Arc<App>>, P(p): P<Named>, B(body): B<Value>) -> Result<Json<EngineView>, Fail> {
    let on = body["on"].as_bool().ok_or_else(|| Fail::bad("on is true or false"))?;
    engines::switch(&app, &p.id, on).await.map(Json)
}
async fn engine_models(State(app): State<Arc<App>>, P(p): P<Named>) -> Result<Json<Vec<Model>>, Fail> {
    engines::models(&app, &p.id).await.map(Json)
}
#[derive(Deserialize)]
struct Anew {
    again: Option<String>,
}
async fn list_services(State(app): State<Arc<App>>, Q(q): Q<Anew>) -> Json<Vec<services::View>> {
    Json(services::views(&app, q.again.is_some()).await)
}
async fn put_service(State(app): State<Arc<App>>, P(p): P<Named>, B(body): B<Value>) -> Result<Json<services::View>, Fail> {
    services::put(&app, &p.id, &body).await.map(Json)
}
async fn remove_service(State(app): State<Arc<App>>, P(p): P<Named>) -> Result<Json<Value>, Fail> {
    services::remove(&app, &p.id)?;
    Ok(Json(json!({ "ok": true })))
}
async fn default_models(State(app): State<Arc<App>>, Q(q): Q<Folder>) -> Result<Json<Vec<Model>>, Fail> {
    if let Auth::Provider(id) = Auth::parse(q.auth.as_deref())
        && config::provider(&app, &id).is_none()
    {
        return Err(Fail::new(502, format!("no provider \"{id}\" in Settings → Engines")));
    }
    engines::models(&app, &engines::default_id(&app)).await.map(Json)
}
#[derive(Deserialize)]
struct Chat {
    cwd: String,
    session: Option<String>,
}
async fn read_choice(State(app): State<Arc<App>>, Q(q): Q<Chat>) -> Result<Json<Choice>, Fail> {
    choice::of(&app, &q.cwd, q.session.as_deref()).await.map(Json)
}
#[derive(Deserialize)]
struct Chosen {
    cwd: String,
    session: Option<String>,
    model: Option<String>,
}
async fn write_choice(State(app): State<Arc<App>>, B(b): B<Chosen>) -> Result<Json<Choice>, Fail> {
    choice::choose(&app, &b.cwd, b.session.as_deref(), b.model.as_deref().filter(|m| !m.is_empty())).await.map(Json)
}
async fn omp_models(State(app): State<Arc<App>>) -> Result<Json<Vec<Model>>, Fail> {
    match app.engines.get("omp") {
        Some(_) => engines::models(&app, "omp").await.map(Json),
        None => Ok(Json(Vec::new())),
    }
}
