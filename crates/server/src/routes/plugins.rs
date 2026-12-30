//! The plugin library (a folder with a plugin.json, each running as a process of its own while it is on) and maw plugins
//! as an API, two different things. `/api/machines` was in the Bun server's file too; here it belongs to the machines
//! (`herdr::machines`).

use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use serde::Deserialize;
use serde_json::{Value, json};

use super::Routes;
use crate::App;
use crate::host::manager::{self, Said, View};
use crate::host::manifest::SigninKind;
use crate::host::maw;
use crate::http::{B, Fail, P, Who, signin_proxy};

pub fn routes() -> Routes {
    Routes::new()
        .route("/api/plugin-library", get(library))
        .route("/api/plugin-library/{id}", put(switch))
        .route("/api/plugin-library/{id}/action/{action}", post(act))
        .route("/api/plugins", get(maw_plugins))
        .route("/api/plugins/{name}", post(maw_call))
}

#[derive(Deserialize)]
struct Name {
    #[serde(alias = "name")]
    id: String,
    action: Option<String>,
}

/// A path that does not look like an id was never this route.
fn named(s: &str) -> Result<&str, Fail> {
    let ok = !s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if ok { Ok(s) } else { Err(Fail::not_found("not found")) }
}

async fn library(State(app): State<Arc<App>>) -> Json<Value> {
    Json(json!({ "plugins": manager::views(&app).await, "dirs": app.settings.plugin_dirs, "machine": app.settings.machine }))
}

async fn switch(State(app): State<Arc<App>>, who: Who, P(p): P<Name>, B(body): B<Value>) -> Result<Json<View>, Fail> {
    let id = named(&p.id)?;
    if body["on"] == Value::Bool(false) {
        still_a_way_in(&app, id, &who).await?;
    }
    manager::set(&app, id, &body).await.map(Json)
}

/// Nobody switches off the way they came in by (`signin_proxy::off_refusal`).
async fn still_a_way_in(app: &Arc<App>, id: &str, who: &Who) -> Result<(), Fail> {
    let Some(p) = manager::plugin(app, id).await else { return Ok(()) };
    let proxy = p.manifest.signin.as_ref().filter(|s| s.kind == SigninKind::Proxy);
    match proxy.and_then(|s| signin_proxy::off_refusal(&s.provider, &p.manifest.name, who)) {
        Some(why) => Err(Fail::conflict(why)),
        None => Ok(()),
    }
}

async fn act(State(app): State<Arc<App>>, P(p): P<Name>) -> Result<Json<Said>, Fail> {
    let (id, action) = (named(&p.id)?, p.action.as_deref().unwrap_or_default());
    manager::action(&app, id, named(action)?).await.map(Json)
}

async fn maw_plugins(State(app): State<Arc<App>>) -> Json<Vec<maw::Info>> {
    Json(maw::list(&app).await)
}

async fn maw_call(State(app): State<Arc<App>>, P(p): P<Name>, B(body): B<Value>) -> Result<Response, Fail> {
    let name = p.id;
    if !name.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b)) {
        return Err(Fail::not_found("not found"));
    }
    let args: Vec<String> = body["args"].as_array().map(|a| a.iter().map(maw::argument).collect()).unwrap_or_default();
    let r = maw::call(&app, &name, &args).await;
    app.log.add("plugin.call", None, json!({ "name": name, "args": args, "code": r.code }));
    let status = if r.code == 403 || r.code == 404 { StatusCode::from_u16(r.code as u16).unwrap_or_default() } else { StatusCode::OK };
    Ok((status, Json(r)).into_response())
}
