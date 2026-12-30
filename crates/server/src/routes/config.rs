//! Settings and what a turn can run with. Ported: config, prefs, engines. The rest is issue #6.

use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::routing::get;
use serde_json::Value;

use super::Routes;
use crate::engines::{self, EngineView};
use crate::http::{B, Fail};
use crate::workspaces::config::{self, Config};
use crate::workspaces::prefs::{self, Prefs};
use crate::{App, chat};

pub fn routes() -> Routes {
    Routes::new()
        .route("/api/config", get(read_config).put(write_config))
        .route("/api/prefs", get(read_prefs).put(write_prefs))
        .route("/api/engines", get(list_engines))
}

async fn read_config(State(app): State<Arc<App>>) -> Json<Config> {
    Json(config::read(&app))
}
async fn write_config(State(app): State<Arc<App>>, B(body): B<Value>) -> Result<Json<Config>, Fail> {
    let c = config::write(&app, &body)?;
    chat::approvals::settle_skipped(&app);
    Ok(Json(c))
}
async fn read_prefs(State(app): State<Arc<App>>) -> Json<Prefs> {
    Json(prefs::read(&app))
}
async fn write_prefs(State(app): State<Arc<App>>, B(body): B<Value>) -> Result<Json<Prefs>, Fail> {
    let p = prefs::write(&app, &body)?;
    chat::approvals::settle_skipped(&app);
    Ok(Json(p))
}
async fn list_engines(State(app): State<Arc<App>>) -> Json<Vec<EngineView>> {
    Json(engines::views(&app).await)
}
