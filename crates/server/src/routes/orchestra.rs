//! The hub's routes: a bot's tree, a line to its sessions, a sync, and answers on their way back.

use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::routing::{get, post};
use serde::Deserialize;
use serde_json::{Value, json};

use super::Routes;
use crate::App;
use crate::herdr::panes::is_pane;
use crate::http::{B, Fail, P, Q, Who};
use crate::hub::{self, Ack, Hub, ReplyTo, Sync, Tree};

pub fn routes() -> Routes {
    Routes::new()
        .route("/api/orchestra/tree", get(tree))
        .route("/api/orchestra/send", post(send))
        .route("/api/orchestra/reply", post(reply))
        .route("/api/orchestra/sync", post(start_sync))
        .route("/api/orchestra/sync/{id}", get(read_sync))
        .route("/api/orchestra/sync/{id}/report", post(report))
}

#[derive(Deserialize)]
struct OfBot {
    ws: String,
    bot: String,
}

#[derive(serde::Serialize)]
struct TreeView {
    #[serde(flatten)]
    tree: Tree,
    /// what a sync would tell main
    report: String,
}
async fn tree(State(app): State<Arc<App>>, who: Who, Q(q): Q<OfBot>) -> Result<Json<TreeView>, Fail> {
    let (w, bot) = hub::bot_of(&app, &q.ws, &q.bot)?;
    let hub = Hub::of_person(&app, &who);
    let tree = hub.tree(&w, &bot).await;
    Ok(Json(TreeView { report: hub.report_of(&tree), tree }))
}

#[derive(Deserialize)]
struct SyncOrder {
    ws: String,
    bot: String,
    ask: Option<String>,
    /// null: the CLI was given something that is no number
    minutes: Option<f64>,
}
async fn start_sync(State(app): State<Arc<App>>, who: Who, B(b): B<SyncOrder>) -> Result<Json<Sync>, Fail> {
    let (w, bot) = hub::bot_of(&app, &b.ws, &b.bot)?;
    Ok(Json(Hub::of_person(&app, &who).start_sync(&w, &bot, b.ask.as_deref(), b.minutes).await))
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ReplyAddress {
    session: Option<String>,
    turn: Option<String>,
    pane: Option<String>,
    hsession: Option<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SendOrder {
    ws: String,
    bot: String,
    to: Option<String>,
    text: String,
    reply_to: Option<ReplyAddress>,
    from: Option<String>,
}
async fn send(State(app): State<Arc<App>>, who: Who, B(b): B<SendOrder>) -> Result<Json<Value>, Fail> {
    let reply_to = b.reply_to.map(|r| address(&app, r)).transpose()?.flatten();
    let (w, bot) = hub::bot_of(&app, &b.ws, &b.bot)?;
    let text = b.text.trim();
    if text.is_empty() {
        return Err(Fail::bad("empty"));
    }
    let hub = Hub::of_person(&app, &who);
    let sent = hub.send(&w, &bot, b.to.as_deref().unwrap_or("main"), text, reply_to, b.from.as_deref()).await?;
    Ok(Json(json!({ "sent": sent })))
}

// where answers go; an address that is none counts as not given
fn address(app: &App, r: ReplyAddress) -> Result<Option<ReplyTo>, Fail> {
    if let Some(s) = r.session.filter(|s| purr_engine::is_session_id(s)) {
        return Ok(Some(ReplyTo::Session(s)));
    }
    if let Some(turn) = r.turn.filter(|t| !t.is_empty()) {
        let s = app.chat.session_of_turn(&turn);
        return s.map(|s| Some(ReplyTo::Session(s))).ok_or_else(|| Fail::bad("replyTo turn is not known (has that turn started?)"));
    }
    let named = |h: &String| !h.is_empty() && h.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c));
    Ok(r.pane.filter(|p| is_pane(p)).map(|pane| ReplyTo::Pane { hsession: r.hsession.filter(named), pane }))
}

#[derive(Deserialize)]
struct Reply {
    session: String,
    text: String,
}
async fn reply(State(app): State<Arc<App>>, B(b): B<Reply>) -> Result<Json<Value>, Fail> {
    if !purr_engine::is_session_id(&b.session) || b.text.trim().is_empty() {
        return Err(Fail::bad("reply needs {session, text}"));
    }
    tokio::spawn(async move { Hub::of(&app).reply(&ReplyTo::Session(b.session), hub::cut(&b.text, 12_000)).await });
    Ok(Json(json!({ "ok": true, "queued": true })))
}

#[derive(Deserialize)]
struct SyncId {
    id: String,
}
impl SyncId {
    // any other shape was never this route
    fn checked(self) -> Result<String, Fail> {
        let ok = self.id.len() == 6 && self.id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
        if ok { Ok(self.id) } else { Err(Fail::not_found("not found")) }
    }
}
async fn read_sync(State(app): State<Arc<App>>, P(p): P<SyncId>) -> Result<Json<Sync>, Fail> {
    let id = p.checked()?;
    Hub::of(&app).sync(&id).map(Json).ok_or_else(|| Fail::not_found("no such sync"))
}

#[derive(Deserialize)]
struct ReportOrder {
    session: String,
    text: String,
}
async fn report(State(app): State<Arc<App>>, P(p): P<SyncId>, B(b): B<ReportOrder>) -> Result<Json<Ack>, Fail> {
    let id = p.checked()?;
    Hub::of(&app).report(&id, &b.session, &b.text).await.map(Json).ok_or_else(|| Fail::not_found("no such sync or session"))
}
