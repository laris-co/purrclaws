//! Every timed turn of the proof log, newest first, with wait / wake / work / cost each. The role table cuts a person's
//! answer to the turns of their own sessions.

use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::routing::get;
use serde::Deserialize;
use serde_json::Value;

use super::Routes;
use super::chat::limit_of;
use crate::App;
use crate::http::{Fail, Q};
use crate::sessions::timings::{self, Query};

pub fn routes() -> Routes {
    Routes::new().route("/api/timings", get(read))
}

#[derive(Deserialize)]
struct Asked {
    since: Option<f64>,
    oracle: Option<String>,
    limit: Option<f64>,
}
async fn read(State(app): State<Arc<App>>, Q(q): Q<Asked>) -> Result<Json<Vec<Value>>, Fail> {
    let q = Query { since: q.since, oracle: q.oracle, limit: limit_of(q.limit, 500) };
    Ok(Json(tokio::task::spawn_blocking(move || timings::read(&app, &q)).await.map_err(anyhow::Error::from)?))
}
