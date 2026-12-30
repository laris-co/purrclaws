//! A team's members, awake or asleep (`herdr::team_control`): the team page's, and the same for one member when the server
//! of another machine asks. In the Bun server these stood in `server/routes/team.ts`.

use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::http::Method;
use axum::routing::{any, post};
use serde::Deserialize;
use serde_json::{Value, json};

use super::Routes;
use crate::App;
use crate::herdr::team_control::{self, Act, Crew, Here, Hint, Named};
use crate::http::{B, Fail, P, Q};
use crate::workspaces::store::{self, Workspace};

type Ctx = State<Arc<App>>;

pub fn routes() -> Routes {
    Routes::new()
        .route("/api/workspaces/{ws}/{what}", any(team))
        .route("/api/workspaces/{ws}/bots/{bot}/{act}", any(member))
        .route("/api/local/status", post(status))
        .route("/api/local/{act}", post(local))
}

// a word these routes never had is a path that is not there
fn nothing() -> Fail {
    Fail::not_found("not found")
}
fn is_name(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
}
async fn wanted(app: &Arc<App>, ws: String) -> Result<Workspace, Fail> {
    let at = app.clone();
    let found = tokio::task::spawn_blocking(move || store::get(&at, &ws)).await.map_err(|e| Fail::new(500, e.to_string()))?;
    found.ok_or_else(|| Fail::not_found("no such workspace"))
}

/// Run it to its end, also when the one who asked hangs up: half a team woken is worse than a page that left.
async fn to_the_end<T: Send + 'static>(work: impl Future<Output = T> + Send + 'static) -> Result<T, Fail> {
    tokio::spawn(work).await.map_err(|e| Fail::new(500, e.to_string()))
}

#[derive(Deserialize)]
struct Team {
    ws: String,
    what: String,
}
/// GET live: each member awake or asleep, and where. POST the rest.
async fn team(State(app): Ctx, method: Method, P(p): P<Team>, Q(hint): Q<Hint>) -> Result<Json<Value>, Fail> {
    if !is_name(&p.ws) || !["live", "wake-all", "sleep-all", "start", "room-in", "room-out"].contains(&p.what.as_str()) {
        return Err(nothing());
    }
    let ws = wanted(&app, p.ws).await?;
    if p.what == "live" && (method == Method::GET || method == Method::HEAD) {
        return Ok(Json(json!(Crew::new(&app, ws, hint, false).await.live().await)));
    }
    if method != Method::POST {
        return Err(Fail::new(405, "POST"));
    }
    let rows = to_the_end(async move {
        let crew = Crew::new(&app, ws, hint, true).await;
        match p.what.as_str() {
            "wake-all" => crew.all(Act::Wake).await,
            "sleep-all" => crew.all(Act::Sleep).await,
            "start" => crew.start().await,
            "room-in" => crew.room(true).await,
            "room-out" => crew.room(false).await,
            _ => crew.live().await,
        }
    });
    Ok(Json(json!(rows.await?)))
}

#[derive(Deserialize)]
struct Member {
    ws: String,
    bot: String,
    act: String,
}
async fn member(State(app): Ctx, method: Method, P(p): P<Member>, Q(hint): Q<Hint>) -> Result<Json<Value>, Fail> {
    let act = Act::of(&p.act).filter(|_| is_name(&p.ws) && is_name(&p.bot)).ok_or_else(nothing)?;
    let ws = wanted(&app, p.ws).await?;
    if method != Method::POST {
        return Err(Fail::new(405, "POST"));
    }
    to_the_end(async move { Crew::new(&app, ws, hint, true).await.one(&p.bot, act).await }).await?.map(Json)
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Members {
    members: Vec<Named>,
}
/// Which of these members run here: asked by the server of another machine, for its team page.
async fn status(State(app): Ctx, B(b): B<Members>) -> Json<Vec<Here>> {
    Json(team_control::status_here(&app, b.members.into_iter().take(100).collect()).await)
}

#[derive(Deserialize)]
struct Word {
    act: String,
}
/// Wake or put to sleep one member that lives here: asked by the server of another machine, which never touches this one's
/// agents itself.
async fn local(State(app): Ctx, P(p): P<Word>, Q(hint): Q<Hint>, B(m): B<Named>) -> Result<Json<Value>, Fail> {
    let act = Act::of(&p.act).ok_or_else(nothing)?;
    if m.name.is_empty() || m.cwd.is_empty() {
        return Err(Fail::bad("name and cwd"));
    }
    let ws = team_control::crew_of_one(m);
    to_the_end(async move { Crew::new(&app, ws, hint, true).await.one("m", act).await }).await?.map(Json)
}
