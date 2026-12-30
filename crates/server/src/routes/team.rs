//! Workspaces and teams: the list, new, import, check, a workspace's bots and its charter, new bots and their pictures, the
//! charter's teams. Waking and sleeping members is `team_control`'s; the keeper's list is issue #9.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use axum::Json;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::routing::{MethodRouter, get, post, put};
use indexmap::IndexMap;
use serde::Deserialize;
use serde_json::{Value, json};

use super::Routes;
use crate::App;
use crate::core::files::read_small;
use crate::herdr::team_control;
use crate::http::{B, Fail, P, Q};
use crate::sessions::bot_memory;
use crate::workspaces::charter_write::{self, NewMember};
use crate::workspaces::icons::{self, Identity};
use crate::workspaces::member::engine_problem;
use crate::workspaces::store::{self, AddFolder, Import, NewBot, Patch, Workspace, WsBot};
use crate::workspaces::teams;
use crate::workspaces::{git, team_check};

type Ctx = State<Arc<App>>;
type Answer<T> = Result<Json<T>, Fail>;

pub fn routes() -> Routes {
    // three words a workspace may be called by too: a team named "New" has the id `new`
    let named = |r: MethodRouter<Arc<App>>, ws: &'static str| {
        r.get(move |s: Ctx| one(s, P(Ws { ws: ws.into() }))).delete(move |s: Ctx| remove(s, P(Ws { ws: ws.into() })))
    };
    Routes::new()
        .route("/api/workspaces", get(list))
        .route("/api/workspaces/new", named(post(make), "new"))
        .route("/api/workspaces/import", named(post(import), "import"))
        .route("/api/workspaces/check", named(post(check), "check"))
        .route("/api/workspaces/{ws}", get(one).delete(remove))
        .route("/api/workspaces/{ws}/add", post(add).fallback(nothing))
        .route("/api/workspaces/{ws}/bots/{bot}", put(change_bot))
        .route("/api/workspaces/{ws}/bots/{bot}/trust", post(trust).fallback(nothing))
        .route("/api/workspaces/{ws}/charter", get(charter).fallback(nothing))
        .route("/api/workspaces/{ws}/charter/file", get(charter_file))
        .route("/api/workspaces/{ws}/charter/members", post(add_member))
        .route("/api/bots", post(new_bot))
        .route("/api/bots/identities", post(identities))
        .route("/api/bots/icon", get(icon).put(set_icon).delete(clear_icon))
        .route("/api/teams", get(charter_teams))
        .route("/api/bot-memory", get(memory).delete(forget))
}

async fn nothing() -> Fail {
    Fail::not_found("not found")
}

// all of this reads and writes files: off the async threads
async fn work<T: Send + 'static>(app: Arc<App>, f: impl FnOnce(&App) -> Result<T, Fail> + Send + 'static) -> Result<T, Fail> {
    tokio::task::spawn_blocking(move || f(&app)).await.map_err(|e| Fail::new(500, e.to_string()))?
}
// ... for a route whose every failure is the asker's to put right: a 400, as the old one answered
async fn asked<T: Send + 'static>(app: Arc<App>, f: impl FnOnce(&App) -> Result<T, Fail> + Send + 'static) -> Result<T, Fail> {
    work(app, f).await.map_err(|e| if e.status.as_u16() == 500 { Fail::bad(e.message) } else { e })
}

#[derive(Deserialize)]
struct Ws {
    ws: String,
}
#[derive(Deserialize)]
struct WsAndBot {
    ws: String,
    bot: String,
}

// an id as the old routes took it: `strict` ones without a dot. Anything else was never that route
fn id(s: &str, strict: bool) -> Result<(), Fail> {
    let ok = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || (!strict && b == b'.');
    if !s.is_empty() && s.bytes().all(ok) { Ok(()) } else { Err(Fail::not_found("not found")) }
}
fn wanted(app: &App, ws: &str) -> Result<Workspace, Fail> {
    store::get(app, ws).ok_or_else(|| Fail::not_found("no such workspace"))
}

async fn list(State(app): Ctx) -> Answer<Vec<Value>> {
    let mut rows = vec![json!({ "id": "local", "name": "This computer", "kind": "local" })];
    rows.extend(work(app, |app| Ok(store::list(app))).await?);
    Ok(Json(rows))
}

#[derive(Deserialize)]
struct Name {
    #[serde(default)]
    name: String,
}
async fn make(State(app): Ctx, B(b): B<Name>) -> Answer<Workspace> {
    asked(app, move |app| store::create(app, &b.name)).await.map(Json)
}

#[derive(Deserialize)]
struct ImportBody {
    #[serde(rename = "type")]
    kind: Option<String>,
    path: String,
    name: Option<String>,
    #[serde(default)]
    save: bool,
    team: Option<String>,
}
async fn import(State(app): Ctx, B(b): B<ImportBody>) -> Answer<Value> {
    let req = Import { kind: b.kind.unwrap_or_else(|| "fleet".into()), path: b.path, name: b.name, save: b.save, team: b.team };
    let done = asked(app, move |app| store::import(app, &req)).await?;
    let mut v = store::view(&done.ws);
    if let Some(c) = done.changes {
        v["changes"] = json!(c);
    }
    Ok(Json(v))
}

#[derive(Deserialize)]
struct FilePath {
    path: Option<String>,
}
async fn check(State(app): Ctx, B(b): B<FilePath>) -> Answer<team_check::Check> {
    let path = b.path.filter(|p| !p.is_empty()).ok_or_else(|| Fail::bad("path?"))?;
    work(app, move |app| Ok(team_check::check(app, &path, None))).await.map(Json)
}

async fn one(State(app): Ctx, P(p): P<Ws>) -> Answer<Value> {
    id(&p.ws, true)?;
    work(app, move |app| Ok(store::view(&wanted(app, &p.ws)?))).await.map(Json)
}
async fn remove(State(app): Ctx, P(p): P<Ws>) -> Answer<Value> {
    id(&p.ws, true)?;
    work(app, move |app| store::delete(app, &p.ws)).await?;
    Ok(Json(json!({ "ok": true })))
}
async fn add(State(app): Ctx, P(p): P<Ws>, B(b): B<AddFolder>) -> Answer<WsBot> {
    id(&p.ws, true)?;
    asked(app, move |app| store::add_folder(app, &p.ws, &b)).await.map(Json)
}
async fn change_bot(State(app): Ctx, P(p): P<WsAndBot>, B(b): B<Patch>) -> Answer<Value> {
    id(&p.ws, true)?;
    id(&p.bot, true)?;
    let bot = asked(app, move |app| store::update_bot(app, &p.ws, &p.bot, &b)).await?;
    let one = Workspace { bots: vec![bot], ..Default::default() };
    Ok(Json(store::view(&one)["bots"][0].take()))
}

/// The old route pressed Yes at Claude Code's first question in a new folder, "trust this folder?". No engine here asks it:
/// omp asks nothing, and thClaws leaves out what a folder's own settings may not decide (hooks, a wider sandbox) without
/// stopping at a question. So there is never a pane to answer in, and nothing is typed into one that waits for something
/// else. It also does not write into thClaws' list of trusted folders: that would let a folder's hooks run inside this
/// server at the press of a button that says something smaller.
async fn trust(State(app): Ctx, P(p): P<WsAndBot>) -> Answer<Value> {
    id(&p.ws, false)?;
    id(&p.bot, false)?;
    work(app, move |app| store::bot(app, &p.ws, &p.bot).ok_or_else(|| Fail::not_found("no such member"))).await?;
    Err(Fail::conflict("no pane of this member is waiting at a prompt"))
}

// ── the charter ──────────────────────────────────────────────────────────────────────────────────────────────────────

const PACKED: [&str; 5] = ["zip", "gz", "tgz", "7z", "rar"];

// the file a workspace was imported from; none for a charter, one made by hand, or a file that is gone
fn team_file(app: &App, w: &Workspace) -> Result<String, Fail> {
    let f = teams::tilde(app, &w.source.path);
    let is_file = w.source.kind != "charter" && !f.is_empty() && Path::new(&f).is_file();
    if is_file { Ok(f) } else { Err(Fail::not_found("this workspace has no team file")) }
}
/// A team file with its pictures in a zip, at most.
const SHOWN_MAX: u64 = 64 << 20;
fn text_of(f: &Path) -> std::io::Result<String> {
    Ok(String::from_utf8_lossy(&read_small(f, SHOWN_MAX)?).into_owned())
}

/// The charter as it is: the team file and each member's config.yaml, with the commit they are from; of a team file, that
/// one file (one that is not text: its kind and where to download it).
async fn charter(State(app): Ctx, P(p): P<Ws>) -> Answer<Value> {
    id(&p.ws, false)?;
    work(app, move |app| {
        let ws = wanted(app, &p.ws)?;
        if ws.source.kind != "charter" {
            let f = team_file(app, &ws)?;
            let name = f.rsplit('/').next().unwrap_or(&f);
            let data = read_small(Path::new(&f), SHOWN_MAX)?;
            let ext = Path::new(&f).extension().unwrap_or_default().to_string_lossy().to_lowercase();
            let packed = PACKED.contains(&ext.as_str());
            let file = if packed || data[..data.len().min(8000)].contains(&0) {
                let kind = if packed { ext.as_str() } else { "binary" };
                json!({ "path": name, "kind": kind, "size": data.len(), "download": format!("/api/workspaces/{}/charter/file", p.ws) })
            } else {
                json!({ "path": name, "text": String::from_utf8_lossy(&data) })
            };
            return Ok(json!({ "repo": f, "head": "team file", "files": [file] }));
        }
        let dir = ws.source.path.as_str();
        let name = ws.teams.first().map(|t| t.name.as_str());
        let Some(team) = teams::read(app, dir).teams.into_iter().find(|t| Some(t.name.as_str()) == name) else {
            // the team's file is gone, or its YAML is broken: what the checker says about it is the answer
            let lines = team_check::check(app, dir, name).lines;
            let said: Vec<String> = lines.iter().map(|l| format!("{}: {}", l.at, l.text)).collect();
            return Err(Fail::not_found(if said.is_empty() { "team not found in the charter".into() } else { said.join("; ") }));
        };
        let mut rel = vec![format!("teams/{}", team.file)];
        rel.extend(team.members.iter().map(|m| format!("oracles/{}/config.yaml", m.name)));
        let root = Path::new(dir);
        let small = |r: &&String| root.join(r).metadata().is_ok_and(|m| m.is_file() && m.len() < 200_000);
        let files: Vec<Value> =
            rel.iter().filter(small).filter_map(|r| Some(json!({ "path": r, "text": text_of(&root.join(r)).ok()? }))).collect();
        let check = team_check::check(app, dir, Some(&team.name)).lines;
        Ok(json!({ "repo": dir, "head": git::head_line(root).unwrap_or_default(), "files": files, "check": check }))
    })
    .await
    .map(Json)
}

/// A workspace's own team file as a download: only that one file, never a path from the request.
async fn charter_file(State(app): Ctx, P(p): P<Ws>) -> Result<Response, Fail> {
    id(&p.ws, false)?;
    let (name, data) = work(app, move |app| {
        let f =
            store::get(app, &p.ws).ok_or_else(|| Fail::not_found("this workspace has no team file")).and_then(|w| team_file(app, &w))?;
        let name = f.rsplit('/').next().unwrap_or("team-file");
        let safe: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || "_.-".contains(c) { c } else { '_' }).collect();
        Ok((safe, read_small(Path::new(&f), SHOWN_MAX)?))
    })
    .await?;
    let kind = match name.rsplit('.').next().unwrap_or_default().to_lowercase().as_str() {
        "yaml" | "yml" => "text/yaml".into(),
        "json" => "application/json;charset=utf-8".into(),
        _ => mime_guess::from_path(&name).first_or_octet_stream().to_string(),
    };
    let headers = [
        (header::CONTENT_TYPE, kind),
        (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}\"")),
        (header::CACHE_CONTROL, "no-store".into()),
    ];
    Ok((headers, data).into_response())
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct MemberBody {
    name: String,
    role: Option<String>,
    body: Option<String>,
    machine: Option<String>,
    engine: Option<String>,
    model: Option<String>,
    soul: Option<String>,
    token: Option<String>,
}
/// Charter build: a new member goes into the charter as a commit on a branch of its own, and into this workspace right away.
async fn add_member(State(app): Ctx, P(p): P<Ws>, B(b): B<MemberBody>) -> Answer<Value> {
    id(&p.ws, false)?;
    let m = NewMember {
        name: b.name,
        role: b.role,
        body: b.body,
        machine: b.machine,
        engine: b.engine,
        model: b.model,
        soul: b.soul,
        token: b.token,
    };
    asked(app, move |app| {
        let ws = wanted(app, &p.ws)?;
        if ws.source.kind != "charter" {
            return Err(Fail::bad("not a charter workspace"));
        }
        let name = ws.teams.first().map(|t| t.name.clone()).unwrap_or_default();
        let team = teams::read(app, &ws.source.path).teams.into_iter().find(|t| t.name == name);
        let team = team.ok_or_else(|| Fail::bad(format!("team {name} not in {}", ws.source.path)))?;
        if let Some(why) = engine_problem(app, &json!(m.engine)) {
            return Err(Fail::bad(why));
        }
        // what would keep it out of the team is said before anything is written: a commit beside a "no" is a surprise. (A name
        // the charter has already is the charter's to refuse)
        if !team.members.iter().any(|x| x.name == m.name) {
            store::can_join(app, &ws.id, &team, &m)?;
        }
        let done =
            charter_write::add_member(Path::new(&ws.source.path), &team.file, &m, &format!("purrclaws on {}", app.settings.machine))?;
        let joined = store::join_member(app, &ws.id, &team, &m)?;
        app.log.add("charter.add", None, json!({ "ws": ws.id, "name": m.name, "branch": done.branch, "commit": done.commit }));
        let mut v = json!(done);
        v["inWorkspace"] = json!(joined.is_some());
        Ok(v)
    })
    .await
    .map(Json)
}

#[derive(Deserialize)]
struct Teams {
    path: Option<String>,
    /// any value: with each member's agent that runs now
    live: Option<String>,
}
/// The teams and members of a charter.
async fn charter_teams(State(app): Ctx, Q(q): Q<Teams>) -> Answer<Value> {
    let read = work(app.clone(), move |app| {
        Ok(match q.path.filter(|p| !p.is_empty()) {
            Some(p) => teams::read(app, &teams::tilde(app, &p)),
            None => teams::read_in_use(app),
        })
    });
    let charter = read.await?;
    let live = q.live.is_some_and(|l| !l.is_empty());
    Ok(Json(if live { team_control::with_live(&app, &charter).await } else { json!(charter) }))
}

// ── bots ─────────────────────────────────────────────────────────────────────────────────────────────────────────────

/// Make a bot: its folder, its place in the workspace, and in a charter's workspace a commit in the charter too.
async fn new_bot(State(app): Ctx, B(b): B<NewBot>) -> Answer<Value> {
    asked(app, move |app| {
        let r = store::create_bot(app, &b)?;
        app.log.add("app.bot.created", None, json!({ "id": r.bot.id, "workspace": r.workspace, "folder": r.folder }));
        let mut v = json!(r);
        if let Some(ws) = store::get(app, &r.workspace).filter(|w| w.source.kind == "charter")
            && let Some(name) = ws.teams.first().map(|t| &t.name)
            && let Some(team) = teams::read(app, &ws.source.path).teams.iter().find(|t| t.name == *name)
        {
            let m = NewMember {
                name: r.folder.rsplit('/').next().unwrap_or(&r.bot.id).into(),
                role: r.bot.title,
                body: Some(r.folder.clone()),
                machine: Some(app.settings.machine.clone()),
                engine: r.bot.engine,
                model: r.bot.model,
                soul: r.bot.soul,
                token: r.bot.token,
            };
            let by = format!("purrclaws New bot on {}", app.settings.machine);
            v["charter"] = match charter_write::add_member(Path::new(&ws.source.path), &team.file, &m, &by) {
                Ok(done) => json!(done),
                Err(e) => json!({ "error": e.message }),
            };
        }
        Ok(v)
    })
    .await
    .map(Json)
}

#[derive(Deserialize)]
struct BotRef {
    key: String,
    folder: Option<String>,
}
// no folder: only this computer's prefs
fn folder(app: &App, f: &Option<String>) -> String {
    f.as_deref().filter(|f| !f.is_empty()).map(|f| app.settings.expand(f).to_string_lossy().into_owned()).unwrap_or_default()
}
async fn identities(State(app): Ctx, B(b): B<Vec<BotRef>>) -> Answer<IndexMap<String, Identity>> {
    work(app, move |app| {
        Ok(b.iter().take(500).map(|b| (b.key.clone(), icons::identity(app, &b.key, &folder(app, &b.folder)))).collect::<IndexMap<_, _>>())
    })
    .await
    .map(Json)
}

#[derive(Deserialize)]
struct IconQuery {
    #[serde(default)]
    key: String,
    folder: Option<String>,
    /// `local`: this computer only; anything else: the bot's repository
    scope: Option<String>,
}
impl IconQuery {
    fn local(&self) -> bool {
        self.scope.as_deref() == Some("local")
    }
}
async fn icon(State(app): Ctx, Q(q): Q<IconQuery>) -> Result<Response, Fail> {
    let found = work(app, move |app| {
        let Some(p) = icons::path(app, &q.key, &folder(app, &q.folder)) else { return Ok(None) };
        Ok(Some((icons::content_type(&p), read_small(&p, icons::SHOWN_MAX)?)))
    })
    .await?;
    let Some((kind, data)) = found else {
        return Ok((axum::http::StatusCode::NOT_FOUND, "no icon").into_response());
    };
    // the address carries the picture's version, so a year is right. A drawing (svg) can hold a script: opened on its own
    // it runs nothing
    let headers = [
        (header::CONTENT_TYPE, kind),
        (header::CACHE_CONTROL, "max-age=31536000"),
        (header::CONTENT_SECURITY_POLICY, "default-src 'none'; style-src 'unsafe-inline'; img-src data:; sandbox"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
    ];
    Ok((headers, Body::from(data)).into_response())
}
/// The request's body is the picture itself, its type in content-type.
async fn set_icon(State(app): Ctx, Q(q): Q<IconQuery>, req: Request) -> Answer<Identity> {
    let kind = req.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
    let data = axum::body::to_bytes(req.into_body(), icons::MAX).await.map_err(|_| Fail::bad("icon must be under 4 MB"))?;
    work(app, move |app| icons::set(app, &q.key, &folder(app, &q.folder), q.local(), &kind, &data)).await.map(Json)
}
async fn clear_icon(State(app): Ctx, Q(q): Q<IconQuery>) -> Answer<Identity> {
    work(app, move |app| icons::clear(app, &q.key, &folder(app, &q.folder), q.local())).await.map(Json)
}

// ── what a bot remembers ─────────────────────────────────────────────────────────────────────────────────────────────

#[derive(Deserialize)]
struct MemoryQuery {
    ws: String,
    bot: String,
    limit: Option<f64>,
}
async fn memory(State(app): Ctx, Q(q): Q<MemoryQuery>) -> Answer<Vec<bot_memory::Line>> {
    let limit = q.limit.unwrap_or(500.0).clamp(0.0, 2000.0) as usize;
    work(app, move |app| Ok(bot_memory::read(app, &q.ws, &q.bot, limit))).await.map(Json)
}
async fn forget(State(app): Ctx, Q(q): Q<MemoryQuery>) -> Answer<BTreeMap<&'static str, bool>> {
    work(app, move |app| Ok(bot_memory::clear(app, &q.ws, &q.bot)?)).await?;
    Ok(Json(BTreeMap::from([("ok", true)])))
}
