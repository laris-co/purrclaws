//! This server: what it is, what works now, its audit log and its role table. Ported: info, working, audit, roles. The rest
//! is issue #6.

use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::routing::get;
use serde::Deserialize;
use serde_json::{Value, json};

use super::Routes;
use crate::http::{Q, audit, roles, schema};
use crate::workspaces::teams;
use crate::{App, VERSION, engines};

pub fn routes() -> Routes {
    Routes::new()
        .route("/api/info", get(info))
        .route("/api/working", get(working))
        .route("/api/audit", get(read_audit))
        .route("/api/roles", get(role_table))
}

/// `claude` and `claudeVersion` are the page's old names for what runs a turn: here the default engine.
async fn info(State(app): State<Arc<App>>) -> Json<Value> {
    let s = &app.settings;
    let engine = engines::default_id(&app);
    let version = match app.engines.get(&engine) {
        Some(e) => json!(e.status().await.text),
        None => Value::Null,
    };
    Json(json!({
        "host": s.host, "port": app.port(), "machine": s.machine, "version": VERSION, "sites": s.sites, "claude": engine, "claudeVersion": version,
        "configFile": s.data("config.json"), "charter": teams::in_use(&app), "uploads": s.uploads, "gateway": null, "terminals": app.terminals.view(),
    }))
}

async fn working(State(app): State<Arc<App>>) -> Json<Vec<String>> {
    Json(app.chat.busy())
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
