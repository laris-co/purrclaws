//! herdr's pages: the live agents, the map, the layout and where a chat can be opened; the spaces with their memory; every
//! agent of this machine; the other machines; bringing herdr to the front and taking talks out of it.

use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::routing::{get, post};
use serde::Deserialize;
use serde_json::{Value, json};

use super::Routes;
use crate::App;
use crate::herdr::agents::{self, Ask};
use crate::herdr::machines::{self, Machine};
use crate::herdr::map;
use crate::herdr::panes::{self, LiveAgent};
use crate::herdr::spaces::{self, Spaces};
use crate::herdr::wezterm::{self, Shown};
use crate::http::{B, Fail, P, Q};
use crate::sessions::{catch_up, index, names};
use crate::workspaces::store;

type Ctx = State<Arc<App>>;

pub fn routes() -> Routes {
    Routes::new()
        .route("/api/herdr", get(live))
        .route("/api/herdr/map", get(whole_map))
        .route("/api/herdr/layout", get(layout))
        .route("/api/herdr/targets", get(targets))
        .route("/api/herdr/show", post(show))
        .route("/api/herdr/move", post(take_out))
        .route("/api/spaces", get(all_spaces))
        .route("/api/agents", get(all_agents))
        .route("/api/machines", get(all_machines))
        .route("/api/machines/{machine}/pane/{pane}", get(pane_text))
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Look {
    session: Option<String>,
    cwd: Option<String>,
    fresh: Option<String>,
}
impl Look {
    fn fresh(&self) -> bool {
        self.fresh.as_deref() == Some("1")
    }
    fn session(&self) -> Option<String> {
        self.session.clone().filter(|s| !s.is_empty())
    }
}

/// The talks live in panes. Up to 3 s old; `fresh=1` looks now: what decides to type into a pane asks that way.
async fn live(State(app): Ctx, Q(q): Q<Look>) -> Json<Vec<LiveAgent>> {
    Json(panes::agents(&app, q.fresh()).await)
}

async fn whole_map(State(app): Ctx, Q(q): Q<Look>) -> Result<Json<Value>, Fail> {
    let at = app.clone();
    map::cached(&app, "map".into(), q.fresh(), async move { map::map(&at).await }).await.map(Json)
}
async fn layout(State(app): Ctx, Q(q): Q<Look>) -> Result<Json<Value>, Fail> {
    let session = q.session();
    let cwd = match q.cwd.clone().filter(|c| !c.is_empty()) {
        Some(c) => Some(c),
        None => folder_of(&app, session.as_deref()).await,
    };
    let (at, repo) = (app.clone(), cwd.as_deref().and_then(map::repo_of));
    let key = format!("layout:{repo:?}:{session:?}");
    map::cached(&app, key, q.fresh(), async move { map::layout(&at, repo.as_deref(), session.as_deref()).await }).await.map(Json)
}
async fn targets(State(app): Ctx, Q(q): Q<Look>) -> Result<Json<Value>, Fail> {
    let session = q.session();
    let (at, repo) = (app.clone(), folder_of(&app, session.as_deref()).await.as_deref().and_then(map::repo_of));
    // the bot's last answer at once, whichever of its talks asked; the page asks again for the live one
    let key = format!("targets:{repo:?}");
    map::cached(&app, key, q.fresh(), async move { map::targets(&at, repo.as_deref(), session.as_deref()).await }).await.map(Json)
}

#[derive(Deserialize)]
struct Show {
    hsession: Option<String>,
    workspace: Option<String>,
    pane: Option<String>,
}
async fn show(State(app): Ctx, B(b): B<Show>) -> Result<Json<Shown>, Fail> {
    let word = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    let (workspace, pane) = (b.workspace.filter(|w| !w.is_empty()), b.pane.filter(|p| !p.is_empty()));
    let fits =
        workspace.as_deref().is_none_or(word) && pane.as_deref().is_none_or(|p| p.split_once(':').is_some_and(|(w, p)| word(w) && word(p)));
    // a name that starts with a dash would be a flag to the programs it is given to
    let hsession = b.hsession.filter(|h| herdr_sdk::valid_name(h) && !h.starts_with('-') && fits);
    let hsession = hsession.ok_or_else(|| Fail::bad("bad herdr session, workspace or pane"))?;
    Ok(Json(wezterm::show(&app, hsession, workspace, pane).await))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TakeOut {
    session_ids: Option<Vec<String>>,
    workspace: Option<String>,
}
/// Close the panes of these talks (never one that works), so this server is their only writer, and file each under the bot
/// whose folder it was in. The talks keep their ids and go on in the chat.
async fn take_out(State(app): Ctx, B(b): B<TakeOut>) -> Result<Json<Value>, Fail> {
    let ids: Vec<String> = b.session_ids.unwrap_or_default().into_iter().filter(|s| purr_engine::is_session_id(s)).take(50).collect();
    let prefer = b.workspace.filter(|w| w != "local");
    // to its end, also when the page leaves: a closed pane must be filed
    let work = tokio::spawn(async move {
        let live = panes::agents(&app, true).await;
        let done = panes::move_from_herdr(&app, &ids).await;
        let mut filed = vec![];
        for m in &done.moved {
            // the chat goes on with what was said in the pane
            catch_up::session(&app, &m.session_id).await;
            let Some(cwd) = live.iter().find(|a| a.session_id == m.session_id).and_then(|a| a.cwd.as_deref()) else { continue };
            let Some(to) = store::for_path(&app, cwd, prefer.as_deref()) else { continue };
            match names::set_tag(&app, &m.session_id, &store::session_tag(&to.workspace, &to.bot.id)).await {
                Ok(()) => {
                    filed.push(json!({ "sessionId": m.session_id, "workspace": to.workspace, "bot": to.bot.id, "name": to.bot.name }))
                }
                Err(e) => app.log.add("herdr.move.tag-failed", Some(&m.session_id), json!(e.message)),
            }
        }
        app.log.add("herdr.move.filed", None, json!(filed));
        json!({ "moved": done.moved, "skipped": done.skipped, "filed": filed })
    });
    work.await.map(Json).map_err(|e| Fail::new(500, e.to_string()))
}

async fn all_spaces(State(app): Ctx) -> Json<Spaces> {
    Json(spaces::list(&app).await)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Which {
    minutes: Option<f64>,
    stalled_min: Option<f64>,
    stale_hours: Option<f64>,
    /// "0": no titles
    sdk: Option<String>,
}
async fn all_agents(State(app): Ctx, Q(q): Q<Which>) -> Json<Value> {
    let all = Ask::default();
    let ask = Ask {
        minutes: q.minutes.unwrap_or(all.minutes),
        stalled_min: q.stalled_min.unwrap_or(all.stalled_min),
        stale_hours: q.stale_hours.unwrap_or(all.stale_hours),
        titles: q.sdk.as_deref() != Some("0"),
    };
    Json(agents::list(&app, ask).await)
}

/// This machine and the ones saved in herdr, then those of the servers in `PURRBOT_PEERS`.
async fn all_machines(State(app): Ctx) -> Json<Vec<Machine>> {
    let (own, theirs) = tokio::join!(machines::machines(&app), machines::of_peers(&app));
    Json([own, theirs].concat())
}

#[derive(Deserialize)]
struct At {
    machine: String,
    pane: String,
}
#[derive(Deserialize)]
struct Lines {
    lines: Option<f64>,
}
/// The last lines of a pane as plain text; empty when there is no such pane.
async fn pane_text(State(app): Ctx, P(at): P<At>, Q(q): Q<Lines>) -> Result<String, Fail> {
    let name = at.machine.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b));
    if !name || !panes::is_pane(&at.pane) {
        return Err(Fail::not_found("not found"));
    }
    Ok(machines::pane_text(&app, &at.machine, &at.pane, q.lines.unwrap_or(60.0) as u32).await)
}

/// The folder of a talk: the pane it is live in, else its transcript.
async fn folder_of(app: &Arc<App>, session: Option<&str>) -> Option<String> {
    let session = session?;
    let live = panes::agents(app, false).await;
    match live.into_iter().find(|a| a.session_id == session).and_then(|a| a.cwd) {
        Some(cwd) => Some(cwd),
        None => index::get(app, session).await.map(|r| r.cwd.clone()),
    }
}
