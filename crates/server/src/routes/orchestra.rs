//! The hub's routes: a bot's tree, a line to its sessions, a sync, and answers on their way back.
//!
//! These are the routes a command inside a chat may call with its pass (`http::pass`), so they say what of the hub is its
//! own: its team and no other, its own name under what it sends, answers to its own session, its own report, and a reply
//! only to a session that asked it something.

use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::routing::{get, post};
use serde::Deserialize;
use serde_json::{Value, json};

use super::Routes;
use crate::App;
use crate::herdr::panes::is_pane;
use crate::http::pass::Bearer;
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

/// Who asks, when that is a command inside: it speaks in its own team only. `None`: a person, who may speak in all.
fn member(who: &Who, ws: &str) -> Result<Option<Bearer>, Fail> {
    let Some(pass) = &who.pass else { return Ok(None) };
    let b = pass.bearer();
    match &b.workspace {
        Some(own) if own == ws => Ok(Some(b)),
        Some(own) => Err(Fail::new(403, format!("your team is {own}: add --ws {own}. Another team is the owner's to talk to"))),
        None => Err(Fail::new(
            403,
            "this chat is in no team's folder, so there is no hub for it: the owner starts it with one of a team's bots",
        )),
    }
}
const NO_ADDRESS: &str = "this talk is so new that no answer finds it: send it with --no-reply";
/// Where the answers to a command inside go: to its own session, whatever it asked for.
fn own_address(app: &App, b: &Bearer) -> Option<ReplyTo> {
    b.session.clone().or_else(|| app.chat.session_of_turn(b.turn.as_deref()?)).map(ReplyTo::Session)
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
    member(&who, &q.ws)?;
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
    member(&who, &b.ws)?;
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
    let (reply_to, from) = match member(&who, &b.ws)? {
        // without a name the line would say that it comes from the person
        Some(me) => {
            let name = if me.name.is_empty() { "an agent".into() } else { me.name.clone() };
            let back = b.reply_to.map(|_| own_address(&app, &me).ok_or_else(|| Fail::bad(NO_ADDRESS))).transpose()?;
            (back, Some(name))
        }
        None => (b.reply_to.map(|r| address(&app, r)).transpose()?.flatten(), b.from),
    };
    let (w, bot) = hub::bot_of(&app, &b.ws, &b.bot)?;
    let text = b.text.trim();
    if text.is_empty() {
        return Err(Fail::bad("empty"));
    }
    let hub = Hub::of_person(&app, &who);
    let sent = hub.send(&w, &bot, b.to.as_deref().unwrap_or("main"), text, reply_to, from.as_deref()).await?;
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
async fn reply(State(app): State<Arc<App>>, who: Who, B(b): B<Reply>) -> Result<Json<Value>, Fail> {
    if !purr_engine::is_session_id(&b.session) || b.text.trim().is_empty() {
        return Err(Fail::bad("reply needs {session, text}"));
    }
    if let Some(p) = &who.pass {
        let me = p.bearer().session;
        if !me.is_some_and(|me| Hub::of(&app).was_asked(&me, &b.session)) {
            return Err(Fail::new(403, "that session asked you nothing: purrbot send <bot> \"<text>\" talks to a teammate"));
        }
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
async fn read_sync(State(app): State<Arc<App>>, who: Who, P(p): P<SyncId>) -> Result<Json<Sync>, Fail> {
    let id = p.checked()?;
    let s = Hub::of(&app).sync(&id).ok_or_else(|| Fail::not_found("no such sync"))?;
    member(&who, &s.bot.ws)?;
    Ok(Json(s))
}

#[derive(Deserialize)]
struct ReportOrder {
    session: String,
    text: String,
}
async fn report(State(app): State<Arc<App>>, who: Who, P(p): P<SyncId>, B(b): B<ReportOrder>) -> Result<Json<Ack>, Fail> {
    let id = p.checked()?;
    if let Some(p) = &who.pass {
        let s = Hub::of(&app).sync(&id).ok_or_else(|| Fail::not_found("no such sync or session"))?;
        let me = member(&who, &s.bot.ws)?.and_then(|_| p.bearer().session);
        // the sync names a session by its first letters
        if !me.is_some_and(|me| b.session.len() >= 8 && me.starts_with(&b.session)) {
            return Err(Fail::new(403, "that is another session's report: yours is asked for with your own session id"));
        }
    }
    Hub::of(&app).report(&id, &b.session, &b.text).await.map(Json).ok_or_else(|| Fail::not_found("no such sync or session"))
}
