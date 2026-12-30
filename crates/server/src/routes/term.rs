//! The terminal's WebSocket (`server/routes/term.ts`): thClaws or omp in a folder or on a session, or a herdr pane
//! attached. For admins only (`http::roles`) and for pages of ours only (`http::shell`: a WebSocket has no CORS).
//!
//! No schema for the query, as before: `cols=abc` is a default size and not a refusal.
//!
//! A refusal (404, 409, 403) comes before the upgrade, and a browser shows a page nothing of it: the page asks the same
//! address once more without a WebSocket, and reads why.

use std::sync::Arc;

use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::{OriginalUri, State, WebSocketUpgrade};
use axum::response::Response;
use axum::routing::get;

use super::Routes;
use crate::App;
use crate::herdr::{terminal_order, terminals};
use crate::http::{Fail, Who};

/// The largest message from a page: a long paste.
const MAX_MESSAGE: usize = 4 * 1024 * 1024;

pub fn routes() -> Routes {
    Routes::new().route("/api/term", get(open))
}

async fn open(
    State(app): State<Arc<App>>,
    who: Who,
    OriginalUri(uri): OriginalUri,
    ws: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Result<Response, Fail> {
    let asked = terminal_order::Asked::read(uri.query().unwrap_or_default());
    let order = terminal_order::make(&app, &asked, ws.is_ok()).await?;
    let ws = ws.map_err(|_| Fail::bad("upgrade failed"))?;
    Ok(ws.max_message_size(MAX_MESSAGE).max_frame_size(MAX_MESSAGE).on_upgrade(move |socket| terminals::watch(app, who, order, socket)))
}
