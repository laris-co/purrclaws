//! The panes herdr runs our engines in, as the rest of the server reads them: which session is live in which pane and what
//! it does there, opening one, closing one. herdr runs several sessions at once and pane ids repeat between them, so a
//! live pane is always (herdr session, pane).
//!
//! All of it goes over herdr's sockets (`herdr-sdk`). For anything that is not here, take [`client`] and ask herdr itself.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use futures::StreamExt;
use herdr_sdk::{Agent, AgentSession, DEFAULT, Error, Herdr, Home, NewWorkspace, Pane, Program, Read, Status, Workspace};
use serde::Serialize;
use serde_json::json;

use super::{identity, screen};
use crate::http::Fail;
use crate::sessions::home;
use crate::{App, Settings};

/// How long one look at every pane is good for.
const GOOD_FOR: Duration = Duration::from_secs(3);
/// How long one herdr session may take to tell about its panes. It takes milliseconds; one that hangs must not hold up
/// every page that asks who is live.
const LOOK_FOR: Duration = Duration::from_secs(4);
/// How long one herdr session may take when somebody is about to write a talk ([`holding`]): a chat turn waits for it, more
/// than once.
pub const WRITER_LOOK: Duration = Duration::from_millis(500);
/// The same for one question of ours.
const ANSWER: Duration = Duration::from_secs(6);
/// herdr restores a session's panes when it starts, without the environment we gave them: for this long a pane found in a
/// session we started may be such a one.
const FRESH_FOR: Duration = Duration::from_secs(120);

/// An agent in a herdr pane that holds a session.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveAgent {
    /// empty for one that has none yet ([`waiting`])
    pub session_id: String,
    pub pane: String,
    /// the herdr session (`default` is the unnamed one)
    pub hsession: String,
    /// working | idle | done | blocked | unknown
    pub status: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// thclaws | omp. Not in the JSON: the old answers have no such field.
    #[serde(skip)]
    pub engine: String,
}

/// What this module keeps in memory (`App::panes`).
pub struct Panes {
    home: Home,
    program: OnceLock<PathBuf>,
    /// this person's own machine: a herdr that is installed while we run is found, too
    real: bool,
    seen: Mutex<Seen>,
    /// one look at a time; who waits for it takes its result
    looking: tokio::sync::Mutex<()>,
    starting: tokio::sync::Mutex<()>,
    started: Mutex<HashMap<String, Instant>>,
    /// the panes we typed a command into, by herdr session and pane
    opened: Mutex<HashMap<(String, String), Instant>>,
    /// the session each thClaws that was started without one was found on ([`identity`])
    pub(super) known: identity::Known,
}

#[derive(Default)]
struct Seen {
    /// when the look began, and when it was done
    at: Option<(Instant, Instant)>,
    /// counts what we changed: a look that began before a change must not be kept
    changes: u64,
    live: Vec<LiveAgent>,
    waiting: Vec<LiveAgent>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Panes {
    pub fn new(settings: &Settings) -> Self {
        // a test has a herdr of its own, or none; never the one of the person who runs it
        let (home, program) = if settings.real_engines {
            (Home::from_env(), Home::program())
        } else {
            (Home::at(settings.home.join(".config/herdr")), Some(settings.home.join(".local/bin/herdr")))
        };
        Self {
            home,
            program: program.map(OnceLock::from).unwrap_or_default(),
            real: settings.real_engines,
            seen: Default::default(),
            looking: Default::default(),
            starting: Default::default(),
            started: Default::default(),
            opened: Default::default(),
            known: Default::default(),
        }
    }
}

// ── herdr itself ─────────────────────────────────────────────────────────────────────────────────────────────────────

/// herdr as errors a route can answer with: not running and blocked are conflicts, a pane that is gone is a 404.
impl From<Error> for Fail {
    fn from(e: Error) -> Self {
        let status = match &e {
            Error::NotRunning { .. } | Error::Closed { .. } | Error::Blocked(_) => 409,
            Error::NotFound { .. } => 404,
            Error::Name(_) | Error::TooLong(_) => 400,
            _ => 500,
        };
        Self::new(status, e.to_string())
    }
}

/// herdr's folder on this machine: its sessions, running and stopped.
pub fn herdr_home(app: &App) -> &Home {
    &app.panes.home
}

/// The herdr program, for the few things its socket cannot do: starting a session, other machines.
pub fn program(app: &App) -> Option<&Path> {
    let p = &app.panes;
    if p.program.get().is_none()
        && p.real
        && let Some(found) = Home::program()
    {
        let _ = p.program.set(found);
    }
    p.program.get().map(PathBuf::as_path).filter(|p| p.is_file())
}

/// One herdr session to talk to; empty and `default` are the unnamed one.
pub fn client(app: &App, hsession: &str) -> Result<Herdr, Fail> {
    Ok(app.panes.home.session(hsession)?.with_timeout(app.settings.limit(ANSWER)))
}

/// The names of the herdr sessions that run. Empty when this machine has no herdr.
pub async fn sessions(app: &App) -> Vec<String> {
    app.panes.home.sessions().await.into_iter().filter(|s| s.running).map(|s| s.name).collect()
}

/// Make sure a herdr session runs, starting its server without a window when it does not. False: it did not come up.
pub async fn ensure_session(app: &App, name: &str) -> bool {
    let p = &app.panes;
    let Ok(herdr) = p.home.session(name) else { return false };
    if name.is_empty() {
        return false;
    }
    if herdr.is_running().await {
        return true;
    }
    // two bots of one team are woken at once: one of them starts the session
    let _one = p.starting.lock().await;
    if herdr.is_running().await {
        return true;
    }
    let Some(program) = program(app) else { return false };
    // written down first: whoever asked may hang up while it starts, and it is fresh all the same
    lock(&p.started).insert(name.into(), Instant::now());
    match p.home.ensure(name, program, server_env(std::env::vars_os())).await {
        Ok(_) => {
            lock(&p.started).insert(name.into(), Instant::now());
            app.log.add("herdr.session.started", None, json!({ "name": name }));
            true
        }
        Err(e) => {
            lock(&p.started).remove(name);
            app.log.add("herdr.session.failed", None, json!({ "name": name, "error": e.to_string() }));
            false
        }
    }
}

/// Every pane of a session we start inherits this: our own environment without what ties a program to the terminal we were
/// started from, and without a model key. That one goes to an engine when it starts, never to a whole herdr session.
///
/// A name or a value need not be UTF-8: `std::env::vars` would panic on one.
pub(super) fn server_env(all: impl Iterator<Item = (OsString, OsString)>) -> Vec<(String, OsString)> {
    let ties = |k: &str| ["HERDR_", "TMUX", "DIRENV_", "CLAUDE", "ANTHROPIC_"].iter().any(|p| k.starts_with(p));
    let drop = |k: &str| ties(k) || k.ends_with("_API_KEY") || purr_engine::is_model_key(k);
    // the mark of a herdr server we started
    let mark = ("PURRBOT_HERDR".to_string(), OsString::from("1"));
    all.filter_map(|(k, v)| Some((k.into_string().ok()?, v))).filter(|(k, _)| !drop(k) && *k != mark.0).chain([mark.clone()]).collect()
}

/// Did we start this session less than two minutes ago? Then herdr may just have restored its old panes, whose programs
/// run without what we gave them (keys).
pub fn is_fresh(app: &App, name: &str) -> bool {
    lock(&app.panes.started).get(name).is_some_and(|t| t.elapsed() < FRESH_FOR)
}
/// Did herdr bring this agent back by itself, without what we gave it? A pane we opened since is none of those, and one that
/// works has what it needs.
pub(super) fn is_restored(app: &App, a: &LiveAgent) -> bool {
    let started = lock(&app.panes.started).get(&a.hsession).copied();
    let ours = lock(&app.panes.opened).get(&(a.hsession.clone(), a.pane.clone())).copied();
    a.status != "working" && is_fresh(app, &a.hsession) && started.is_some_and(|s| ours.is_none_or(|t| t < s))
}
fn remember_opened(app: &App, ran: &Ran) {
    let mut all = lock(&app.panes.opened);
    // asked for only while a session is fresh
    all.retain(|_, t| t.elapsed() < FRESH_FOR * 2);
    all.insert((ran.hsession.clone(), ran.pane.clone()), Instant::now());
}

// ── who is live where ────────────────────────────────────────────────────────────────────────────────────────────────

/// The live agents; up to 3 s old unless `fresh`. Empty when this machine has no herdr.
pub async fn agents(app: &App, fresh: bool) -> Vec<LiveAgent> {
    look(app, fresh).await.0
}

/// thClaws and omp in panes with no session to name yet: one at the questions of its first run, or one that just started.
/// So a team page can say "it is there and waits" instead of "asleep". As old as [`agents`].
pub async fn waiting(app: &App) -> Vec<LiveAgent> {
    look(app, false).await.1
}

/// Forget the last look: a pane was closed or opened. [`agents`] never answers from before this.
pub fn invalidate(app: &App) {
    let mut s = lock(&app.panes.seen);
    s.at = None;
    s.changes += 1;
}

/// The last look, when it is still good: nothing is asked.
pub fn kept(app: &App) -> Option<Vec<LiveAgent>> {
    let s = lock(&app.panes.seen);
    s.at.is_some_and(|(_, done)| done.elapsed() < app.settings.limit(GOOD_FOR)).then(|| s.live.clone())
}

/// The panes that hold this session now, for whoever is about to write it. Only the panes that can matter are asked what
/// runs in them: those in the session's `folder` (all, when that is not known), the one herdr itself names for it, and the
/// one it was last seen in. A herdr session that hangs is waited for [`WRITER_LOOK`], not as long as a page waits. One that
/// did not say in that time holds what the last look saw in it: a slow herdr never frees a talk that is open in it.
pub async fn holding(app: &App, id: &str, folder: Option<&str>) -> Vec<LiveAgent> {
    let folder = folder.map(|f| (f.to_string(), home::real(Path::new(f))));
    let seen: Vec<LiveAgent> = lock(&app.panes.seen).live.iter().filter(|a| a.session_id == id).cloned().collect();
    let was = seen.iter().map(|a| (a.hsession.clone(), a.pane.clone())).collect();
    let only = Only { session: id, folder, was };
    let names = sessions(app).await;
    let parts = futures::future::join_all(names.iter().map(|n| in_time(app, n, WRITER_LOOK, Some(&only)))).await;
    let last = |n: &String| seen.iter().filter(|a| a.hsession == *n).cloned().collect();
    let parts = names.iter().zip(parts).flat_map(|(n, part)| part.unwrap_or_else(|| last(n)));
    parts.filter(|a| a.session_id == id).collect()
}

/// Which panes a look for one session asks about.
struct Only<'a> {
    session: &'a str,
    /// its folder, as it was said and as the disk has it
    folder: Option<(String, PathBuf)>,
    /// herdr session and pane
    was: Vec<(String, String)>,
}
impl Only<'_> {
    fn matters(&self, hsession: &str, pane: &Pane, agent: Option<&Agent>) -> bool {
        let Some((said, real)) = &self.folder else { return true };
        let there: Vec<&str> = [&pane.cwd, &pane.foreground_cwd].into_iter().filter_map(|c| c.as_deref()).collect();
        there.is_empty()
            || there.iter().any(|c| c == said || home::real(Path::new(c)) == *real)
            || agent.and_then(Agent::session_id) == Some(self.session)
            || self.was.iter().any(|(h, p)| h == hsession && *p == pane.pane_id)
    }
}

/// Both at once, from one look: [`agents`] and [`waiting`].
pub(super) async fn look(app: &App, fresh: bool) -> (Vec<LiveAgent>, Vec<LiveAgent>) {
    let p = &app.panes;
    let asked = Instant::now();
    let kept = || {
        let s = lock(&p.seen);
        // a look that began after we asked will always do. The others count from their end: a slow one would be too old
        // when it is done, and everybody who waited for it would look again, one after the other.
        let good = s.at.is_some_and(|(began, done)| began >= asked || (!fresh && done.elapsed() < app.settings.limit(GOOD_FOR)));
        good.then(|| (s.live.clone(), s.waiting.clone()))
    };
    if let Some(k) = kept() {
        return k;
    }
    let _one = p.looking.lock().await;
    if let Some(k) = kept() {
        return k;
    }
    let mut tries = 0;
    loop {
        tries += 1;
        let (began, changes) = (Instant::now(), lock(&p.seen).changes);
        let names = sessions(app).await;
        let parts = futures::future::join_all(names.iter().map(|n| in_time(app, n, LOOK_FOR, None))).await;
        let (live, waiting): (Vec<_>, Vec<_>) = parts.into_iter().flatten().flatten().partition(|a| !a.session_id.is_empty());
        let mut s = lock(&p.seen);
        if s.changes == changes {
            (s.at, s.live, s.waiting) = (Some((began, Instant::now())), live.clone(), waiting.clone());
        } else if tries < 3 {
            // something was opened or closed while we looked: look again
            continue;
        }
        return (live, waiting);
    }
}

/// `None`: it did not say in time.
async fn in_time(app: &App, name: &str, limit: Duration, only: Option<&Only<'_>>) -> Option<Vec<LiveAgent>> {
    let limit = app.settings.limit(limit);
    let found = tokio::time::timeout(limit, in_session(app, name, only)).await.ok();
    if found.is_none() {
        let error = format!("no answer within {} s", limit.as_secs_f32());
        app.log.add("herdr.read.failed", None, json!({ "hsession": name, "error": error }));
    }
    found
}

/// Our engines in one herdr session, in the order of its panes.
async fn in_session(app: &App, name: &str, only: Option<&Only<'_>>) -> Vec<LiveAgent> {
    let Ok(herdr) = client(app, name) else { return vec![] };
    let (agents, panes, spaces) = tokio::join!(herdr.agents(), herdr.panes(None), herdr.workspaces());
    let (agents, panes) = match (agents, panes) {
        (Ok(a), Ok(p)) => (a, p),
        (Err(e), _) | (_, Err(e)) => {
            // one herdr session that does not answer never hides the others
            app.log.add("herdr.read.failed", None, json!({ "hsession": name, "error": e.to_string() }));
            return vec![];
        }
    };
    let spaces = spaces.unwrap_or_default();
    let one = |p: Pane| {
        let agent = agents.iter().find(|a| a.pane_id == p.pane_id);
        let space = spaces.iter().find(|w| w.workspace_id == p.workspace_id);
        in_pane(app, &herdr, p, agent, space)
    };
    let asked =
        panes.into_iter().filter(|p| only.is_none_or(|o| o.matters(herdr.name(), p, agents.iter().find(|a| a.pane_id == p.pane_id))));
    let found: Vec<_> = futures::stream::iter(asked).map(one).buffered(8).collect().await;
    found.into_iter().flatten().collect()
}

/// Is one of our engines in this pane?
async fn in_pane(app: &App, herdr: &Herdr, pane: Pane, agent: Option<&Agent>, space: Option<&Workspace>) -> Option<LiveAgent> {
    let told = agent.and_then(Agent::session_id).map(String::from);
    let (engine, session, cwd) = match pane.agent.as_deref() {
        Some("omp") if told.is_some() => ("omp", told, None),
        // herdr does not know thClaws (unless the line that started it said so, as the Bun server's does), and omp's session
        // only from its integration: the program's arguments tell
        Some("omp" | "thclaws") | None => {
            let running = herdr.running(&pane.pane_id).await.ok()?;
            match running.programs.iter().find_map(|p| Some((engine_of(p)?, p))) {
                Some(("thclaws", p)) => {
                    let id = match resumed(p) {
                        Some(id) => Some(id),
                        None => named(app, herdr, &pane, p.pid, p.cwd.as_deref()).await,
                    };
                    ("thclaws", id, p.cwd.clone())
                }
                Some((_, p)) => ("omp", resumed(p), p.cwd.clone()),
                None if pane.agent.as_deref() == Some("omp") => ("omp", None, None),
                None => return None,
            }
        }
        // another program's agent: none of our sessions
        Some(_) => return None,
    };
    let status = status(herdr, engine, &pane, agent).await;
    let checkout = space.and_then(|w| w.worktree.as_ref()).map(|w| w.checkout_path.clone());
    let branch = match checkout {
        Some(dir) => tokio::task::spawn_blocking(move || branch(Path::new(&dir))).await.ok().flatten(),
        None => None,
    };
    let title = agent.map(|a| a.title().to_string());
    Some(LiveAgent {
        session_id: session.unwrap_or_default(),
        hsession: herdr.name().into(),
        status: status.to_string(),
        title: title.or(pane.terminal_title_stripped).unwrap_or_default(),
        name: agent.and_then(|a| a.name.clone()),
        cwd: pane.cwd.or(cwd),
        workspace: space.map(|w| w.label.clone()),
        branch,
        engine: engine.into(),
        pane: pane.pane_id,
    })
}

/// What the agent in a pane does: herdr's word where the agent itself told herdr, else what its screen says. An engine that
/// waits for a person is `blocked` in every list, and nothing types a message into its question.
async fn status(herdr: &Herdr, engine: &str, pane: &Pane, agent: Option<&Agent>) -> Status {
    let word = agent.map_or(pane.status, |a| a.status);
    // for thClaws somebody said "idle" once, when it started: only its screen tells
    if word == Status::Blocked || (engine != "thclaws" && agent.is_some_and(|a| a.screen_detection_skipped)) {
        return word;
    }
    match herdr.read(&pane.pane_id, screen::what_to_read(engine)).await {
        // herdr says "done" for an idle one that nobody looked at yet; the screen cannot know that
        Ok(s) => match screen::status(engine, &s.text) {
            Some(Status::Idle) if word == Status::Done => word,
            seen => seen.unwrap_or(word),
        },
        Err(_) => word,
    }
}

/// What the agent in a pane does right now, read this moment: before something is typed into it.
pub async fn pane_status(app: &App, hsession: &str, pane: &str) -> Result<String, Fail> {
    let herdr = client(app, hsession)?;
    let p = herdr.pane(pane).await?;
    let agent = match p.agent {
        Some(_) => herdr.agent(pane).await.ok(),
        None => None,
    };
    let engine = match p.agent.as_deref() {
        Some(a) => a.to_string(),
        None => herdr.running(pane).await?.programs.iter().find_map(engine_of).unwrap_or_default().into(),
    };
    Ok(status(&herdr, &engine, &p, agent.as_ref()).await.to_string())
}

/// Does one of our engines run in this pane right now? Without one it is a shell, and what is typed there is a command.
pub async fn has_engine(herdr: &Herdr, pane: &str) -> bool {
    herdr.running(pane).await.is_ok_and(|r| r.programs.iter().any(|p| engine_of(p).is_some()))
}

/// Which of our engines a program is, when it is one that a person can talk to.
pub(super) fn engine_of(p: &Program) -> Option<&'static str> {
    match p.argv.as_deref() {
        Some(argv) if !argv.is_empty() => engine_in(argv),
        _ => engine_in(std::slice::from_ref(&p.name)),
    }
}
/// The same, by the arguments it was started with.
pub(super) fn engine_in(argv: &[String]) -> Option<&'static str> {
    match super::procs::name_of(argv) {
        "thclaws" if !argv.iter().any(|a| a == "--serve" || a == "daemon") => Some("thclaws"),
        "omp" => Some("omp"),
        _ => None,
    }
}

/// The session a program was told to go on with: `--resume <id>`, `--resume=<id>`, `-r <id>`, and omp's `--session-id <id>`,
/// which is how it is given the id of a talk that is new.
fn resumed(p: &Program) -> Option<String> {
    resumed_in(p.argv.as_deref()?)
}
pub(super) fn resumed_in(argv: &[String]) -> Option<String> {
    let at = argv.iter().position(|a| ["--resume", "-r", "--session-id"].contains(&a.as_str())).and_then(|i| argv.get(i + 1));
    let joined = || argv.iter().find_map(|a| a.strip_prefix("--resume=").or_else(|| a.strip_prefix("--session-id=")));
    let id = at.map(String::as_str).or_else(joined)?;
    if id.contains('/') || id.ends_with(".jsonl") {
        // omp takes the session's file, too: the id is in its name
        return AgentSession { kind: "path".into(), value: id.into(), ..Default::default() }.id().map(String::from);
    }
    (!id.is_empty() && !id.starts_with('-') && id != "last").then(|| id.into())
}

/// The session of a thClaws that was started without one: what was found before, else its screen and its folder's files.
async fn named(app: &App, herdr: &Herdr, pane: &Pane, pid: u32, cwd: Option<&str>) -> Option<String> {
    let cwd = cwd.or(pane.cwd.as_deref()).unwrap_or_default().to_string();
    let process = identity::Process { terminal: pane.terminal_id.clone(), pid, cwd };
    let started = identity::starts(vec![pid]).await.get(&pid).copied();
    if let Some(id) = identity::known(app, &process, started.unwrap_or(0)) {
        return Some(id);
    }
    let text = herdr.read(&pane.pane_id, Read::unwrapped(1000)).await.ok()?.text;
    identity::look(app, &process, started, &text).await
}

/// The branch a checkout is on, from its `.git`; `None` when it is on none (a detached HEAD) or is no checkout.
pub fn branch(checkout: &Path) -> Option<String> {
    let git = checkout.join(".git");
    // a linked worktree has a file there: "gitdir: <where>"
    let dir = match std::fs::read_to_string(&git) {
        Ok(s) => checkout.join(s.trim().strip_prefix("gitdir: ")?),
        Err(_) => git,
    };
    Some(std::fs::read_to_string(dir.join("HEAD")).ok()?.trim().strip_prefix("ref: refs/heads/")?.into())
}

/// A pane of this herdr session that sits in this folder. herdr brings its panes back when a stopped session starts again:
/// ask this first, or a second agent is started beside the one that came back.
pub async fn pane_in(app: &App, hsession: &str, cwd: &str) -> Option<String> {
    let panes = client(app, hsession).ok()?.panes(None).await.ok()?;
    panes.into_iter().find(|p| p.is_in(cwd)).map(|p| p.pane_id)
}

// ── opening and closing ──────────────────────────────────────────────────────────────────────────────────────────────

/// Where something was started.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Ran {
    pub hsession: String,
    pub workspace: String,
    pub pane: String,
}

fn or_default(hsession: &str) -> &str {
    if hsession.is_empty() { DEFAULT } else { hsession }
}

/// A person's own chat folder inside a bot's: nothing runs there unfenced, and a pane has no fence.
fn persons_folder(cwd: &Path) -> Option<String> {
    let mut parts = [cwd.to_path_buf(), home::real(cwd)].into_iter().find_map(|p| {
        let names: Vec<_> = p.iter().map(|c| c.to_string_lossy().into_owned()).collect();
        names.iter().position(|n| n == ".purrbot-users").map(|at| names[at + 1..].to_vec())
    })?;
    let who = if parts.is_empty() { "a person".into() } else { parts.remove(0) };
    Some(format!(
        "this is {who}'s chat folder: it runs only fenced, as their chat does. Continue it in the chat (fenced like theirs), not in herdr or a terminal."
    ))
}

/// A new space in this folder, with this name, and the command typed into its first pane. The pane's own shell loads what
/// the folder brings (its `.envrc`), so no key passes through here.
pub async fn run_in_herdr(app: &App, hsession: &str, cwd: &str, label: &str, command: &str) -> Result<Ran, Fail> {
    let herdr = client(app, hsession)?;
    let dir = PathBuf::from(cwd);
    let (theirs, there) =
        tokio::task::spawn_blocking(move || (persons_folder(&dir), dir.is_dir())).await.map_err(|e| Fail::new(500, e.to_string()))?;
    if let Some(why) = theirs {
        return Err(Fail::new(500, why));
    }
    if !there {
        // herdr would open the home folder instead, and the command would run there
        return Err(Fail::not_found(format!("no such folder: {cwd}")));
    }
    let new =
        NewWorkspace { cwd: Some(cwd.into()), label: Some(label.chars().take(60).collect()), command: Some(command.into()), focus: false };
    // in a task of its own: when the one who asked hangs up in the middle, the space still gets its command
    let made = tokio::spawn(async move { herdr.create_workspace(new).await }).await;
    invalidate(app);
    let made = made.map_err(|e| Fail::new(500, e.to_string()))??;
    let ran = Ran { hsession: or_default(hsession).into(), workspace: made.pane.workspace_id, pane: made.pane.pane_id };
    remember_opened(app, &ran);
    app.log.add("herdr.run", None, json!({ "hsession": ran.hsession, "workspace": ran.workspace, "pane": ran.pane, "command": command }));
    Ok(ran)
}

/// The command in a pane that is there already (a long run's own pane that herdr brought back, with only a shell in it), so
/// a restart does not leave one more space behind.
pub async fn run_in_pane(app: &App, hsession: &str, pane: &str, command: &str) -> Result<Ran, Fail> {
    let done = client(app, hsession)?.run(pane, command).await;
    invalidate(app);
    done?;
    let workspace = pane.split(':').next().unwrap_or_default().to_string();
    let ran = Ran { hsession: or_default(hsession).into(), workspace, pane: pane.into() };
    remember_opened(app, &ran);
    app.log.add("herdr.run", None, json!({ "hsession": ran.hsession, "pane": pane, "command": command, "reused": true }));
    Ok(ran)
}

/// Close a pane and end what runs in it. The talk stays: it is in the session's file.
pub async fn close(app: &App, hsession: &str, pane: &str) -> Result<(), Fail> {
    let done = client(app, hsession)?.close_pane(pane).await;
    invalidate(app);
    if done.is_ok() {
        // the last look still has it: [`holding`] must not take it from there again
        lock(&app.panes.seen).live.retain(|a| a.hsession != or_default(hsession) || a.pane != pane);
        app.tickets.pane_closed(app, hsession, pane);
    }
    Ok(done?)
}

/// What [`move_from_herdr`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Moves {
    pub moved: Vec<Moved>,
    pub skipped: Vec<Skipped>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Moved {
    pub session_id: String,
    pub pane: String,
    pub hsession: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Skipped {
    pub session_id: String,
    pub reason: String,
}

/// Take sessions out of herdr: close their panes, so this server is the only writer and can go on with them. A pane whose
/// agent still works is never closed.
pub async fn move_from_herdr(app: &App, sessions: &[String]) -> Moves {
    let live = agents(app, true).await;
    let mut out = Moves::default();
    for id in sessions {
        let why = match live.iter().find(|a| a.session_id == *id) {
            None => "not open in herdr".into(),
            Some(a) if a.status == "working" => format!("still working in herdr {} {}", a.hsession, a.pane),
            Some(a) => match close(app, &a.hsession, &a.pane).await {
                Ok(()) => {
                    out.moved.push(Moved { session_id: id.clone(), pane: a.pane.clone(), hsession: a.hsession.clone() });
                    continue;
                }
                Err(e) => format!("herdr pane close failed: {}", e.message.chars().take(160).collect::<String>()),
            },
        };
        out.skipped.push(Skipped { session_id: id.clone(), reason: why });
    }
    app.log.add("herdr.move", None, json!(out));
    out
}

// ── names ────────────────────────────────────────────────────────────────────────────────────────────────────────────

/// The name of a space opened for a session: its repository's folder, as people call it, else the folder's own. Not the
/// session's title: that is often the model's words for the first message, and nobody finds a bot by them.
pub fn space_label(cwd: &str) -> String {
    let dir = home::git_root(Path::new(cwd)).unwrap_or_else(|| cwd.into());
    dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "session".into())
}

/// Is this a pane id (`w1:p2`)?
pub fn is_pane(s: &str) -> bool {
    let ok = |s: &str, c: char| s.strip_prefix(c).is_some_and(|r| !r.is_empty() && r.bytes().all(|b| b.is_ascii_alphanumeric()));
    s.split_once(':').is_some_and(|(w, p)| ok(w, 'w') && ok(p, 'p'))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use herdr_sdk::fake::{self, FakeHerdr};
    use serde_json::Value;

    use super::*;
    use crate::tempdir::Dir;

    const OMP: &str = "01a2c6bc-624a-73cd-8a2f-eac5c1ac9bc0";
    const THCLAWS: &str = "thClaws 0.162.0 (fbb282e) — model: zai/glm-5.4 · permissions: ask · session: sess-18f605085b7412b7\n❯ ";

    /// herdr session "demo" with what the recording has: thClaws in w1:p1, shells in w1:p2 and w1:p3, omp in w2:p1.
    fn demo() -> (Arc<App>, Dir, FakeHerdr) {
        demo_with(|_| {})
    }
    fn demo_with(change: impl FnOnce(&mut Settings)) -> (Arc<App>, Dir, FakeHerdr) {
        let d = Dir::new();
        let mut settings = Settings::for_test(d.path());
        change(&mut settings);
        let app = App::for_test_with(settings);
        let herdr = FakeHerdr::start(&d.path().join(".config/herdr"), "demo");
        let all = fake::recorded();
        let (mut thclaws, shell, omp) =
            (all["pane.process_info thclaws"].clone(), all["pane.process_info"].clone(), all["pane.process_info omp"].clone());
        // the recorded pid may be somebody's on this machine, and then its start would not fit the screen; this one is nobody's
        thclaws["result"]["process_info"]["foreground_processes"][0]["pid"] = json!(999_999_999);
        herdr.on("pane.process_info", move |p| match p["pane_id"].as_str() {
            Some("w1:p1") => thclaws.clone(),
            Some("w2:p1") => omp.clone(),
            _ => shell.clone(),
        });
        // the recorded list of panes was made before omp had a session, the list of agents after it
        herdr.on("pane.read", |_| screen_of(THCLAWS));
        (app, d, herdr)
    }
    fn screen_of(text: &str) -> Value {
        fake::result(json!({ "read": { "text": text } }))
    }

    #[tokio::test]
    async fn who_is_live() {
        let (app, _d, herdr) = demo();
        let live = agents(&app, false).await;
        let brief: Vec<_> = live.iter().map(|a| (a.engine.as_str(), a.session_id.as_str(), a.pane.as_str(), a.status.as_str())).collect();
        assert_eq!(brief, [("thclaws", "sess-18f605085b7412b7", "w1:p1", "idle"), ("omp", OMP, "w2:p1", "idle")]);
        assert_eq!(live[0].workspace.as_deref(), Some("api"));
        assert_eq!(live[0].cwd.as_deref(), Some("/home/purr/demo/api"));
        let v = serde_json::to_value(&live[1]).unwrap();
        assert_eq!(
            v,
            json!({ "sessionId": OMP, "pane": "w2:p1", "hsession": "demo", "status": "idle", "title": "π > web",
                    "cwd": "/home/purr/demo/web", "workspace": "web" })
        );
        assert!(waiting(&app).await.is_empty());

        // kept for 3 s, whoever asks; the words on thClaws' screen are searched once
        let looks = herdr.asked("pane.list").len();
        let (a, b, c) = tokio::join!(agents(&app, false), waiting(&app), agents(&app, false));
        assert_eq!((a.len(), b.len(), c.len(), herdr.asked("pane.list").len()), (2, 0, 2, looks));
        agents(&app, true).await;
        assert_eq!(herdr.asked("pane.list").len(), looks + 1);
        assert_eq!(herdr.asked("pane.read").iter().filter(|p| p["lines"] == 1000).count(), 1);
        invalidate(&app);
        agents(&app, false).await;
        assert_eq!(herdr.asked("pane.list").len(), looks + 2);
    }

    #[tokio::test]
    async fn a_look_that_began_after_we_asked_will_do() {
        let (app, _d, herdr) = demo();
        // three ask for a new look at once. The first looks; the second asked after that look began, so it looks again; the
        // third asked before that second look began, and takes it
        let (a, b, c) = tokio::join!(agents(&app, true), agents(&app, true), agents(&app, true));
        assert_eq!((a.len(), b.len(), c.len()), (2, 2, 2));
        assert_eq!(herdr.asked("pane.list").len(), 2);
    }

    #[tokio::test]
    async fn who_writes_is_not_held_up_by_a_herdr_that_hangs() {
        let (app, d, herdr) = demo_with(|s| s.slack = 1);
        let stuck = FakeHerdr::start(&d.path().join(".config/herdr"), "stuck");
        stuck.on("pane.list", |_| Value::Null);
        let ms = |t: Instant| t.elapsed().as_millis();

        let t = Instant::now();
        assert_eq!(agents(&app, true).await.len(), 2);
        let (whole, asked) = (ms(t), herdr.asked("pane.process_info").len());
        invalidate(&app);

        let t = Instant::now();
        let held = holding(&app, "sess-18f605085b7412b7", Some("/home/purr/demo/api")).await;
        let (one, of) = (ms(t), herdr.asked("pane.process_info").len() - asked);
        eprintln!("a page's look: {whole} ms, {asked} panes asked · a chat turn's look: {one} ms, {of} panes asked");
        assert_eq!(held.iter().map(|a| a.pane.as_str()).collect::<Vec<_>>(), ["w1:p1"]);
        assert!(whole >= 4000 && one < 2000 && of < asked, "{whole} {one} {of} {asked}");
        // one that is in no folder we know of is looked for everywhere
        assert_eq!(holding(&app, OMP, None).await.len(), 1);
    }

    #[tokio::test]
    async fn a_herdr_too_slow_for_a_turn_does_not_free_a_talk_seen_in_it() {
        const ID: &str = "sess-18f605085b7412b7";
        let (app, _d, herdr) = demo_with(|s| s.slack = 1);
        assert_eq!(agents(&app, true).await.len(), 2);
        herdr.on("pane.list", |_| Value::Null);
        let held = async || holding(&app, ID, Some("/home/purr/demo/api")).await;
        assert_eq!(held().await.iter().map(|a| a.pane.as_str()).collect::<Vec<_>>(), ["w1:p1"]);
        // one that we closed since is not held on to
        close(&app, "demo", "w1:p1").await.unwrap();
        assert!(held().await.is_empty());
    }

    #[tokio::test]
    async fn a_thclaws_that_was_reported_to_herdr() {
        let (app, _d, herdr) = demo();
        let named = |id: &str| json!({ "pane_id": id, "workspace_id": "w1", "tab_id": "w1:t1", "cwd": "/x", "agent": "thclaws", "agent_status": "idle" });
        // its program ended in the second one
        herdr.on("pane.list", move |_| fake::result(json!({ "panes": [named("w1:p1"), named("w1:p2")] })));
        let told = json!({ "pane_id": "w1:p1", "agent": "thclaws", "agent_status": "idle", "screen_detection_skipped": true });
        herdr.on("agent.list", move |_| fake::result(json!({ "agents": [told] })));
        herdr.on("pane.read", |p| {
            screen_of(if p["lines"] != 1000 { "[approval] Bash input={}\n  ⠸ Bash (touch x)   1s" } else { THCLAWS })
        });
        let live = agents(&app, true).await;
        let brief: Vec<_> = live.iter().map(|a| (a.engine.as_str(), a.pane.as_str(), a.status.as_str())).collect();
        assert_eq!(brief, [("thclaws", "w1:p1", "blocked")], "what its screen says, not what was said when it began");
        assert!(waiting(&app).await.is_empty());
    }

    #[tokio::test]
    async fn one_that_waits_for_a_person() {
        let (app, _d, herdr) = demo();
        // herdr was told by omp itself
        herdr.on("agent.list", |_| fake::recorded()["agent.list blocked"].clone());
        // herdr knows nothing of thClaws: its screen tells
        herdr.on("pane.read", |p| {
            screen_of(if p["lines"] != 1000 { "[approval] Bash input={}\n  ⠸ Bash (touch x)   1s" } else { THCLAWS })
        });
        let live = agents(&app, true).await;
        assert_eq!(live.iter().map(|a| a.status.as_str()).collect::<Vec<_>>(), ["blocked", "blocked"]);
        herdr.on("pane.get", |_| fake::result(json!({ "pane": { "pane_id": "w1:p1", "agent_status": "unknown" } })));
        assert_eq!(pane_status(&app, "demo", "w1:p1").await.unwrap(), "blocked");
    }

    #[tokio::test]
    async fn a_thclaws_that_herdr_was_told_of() {
        let (app, _d, herdr) = demo();
        // `herdr pane report-agent --agent thclaws --state idle`, as the Bun server types it in front of the program
        let pane = json!({ "pane_id": "w1:p1", "terminal_id": "t", "workspace_id": "w1", "agent": "thclaws", "agent_status": "idle", "screen_detection_skipped": true });
        let (a, b) = (pane.clone(), pane);
        herdr.on("pane.list", move |_| fake::result(json!({ "panes": [a] })));
        herdr.on("agent.list", move |_| fake::result(json!({ "agents": [b] })));
        herdr.on("pane.read", |p| {
            screen_of(if p["lines"] != 1000 { "[approval] Bash input={}\n  ⠸ Bash (touch x)   1s" } else { THCLAWS })
        });
        let live = agents(&app, true).await;
        assert_eq!((live[0].engine.as_str(), live[0].session_id.as_str()), ("thclaws", "sess-18f605085b7412b7"));
        assert_eq!(live[0].status, "blocked", "it said idle when it started, and never again");
    }

    #[tokio::test]
    async fn no_session_yet() {
        let (app, _d, herdr) = demo();
        // omp at its first questions, thClaws before it said a word
        herdr.on("agent.list", |_| fake::result(json!({ "agents": [{ "pane_id": "w2:p1", "agent": "omp", "agent_status": "idle" }] })));
        herdr.on("pane.read", |p| screen_of(if p["pane_id"] == "w2:p1" { "Up/Down select · Enter confirm · Esc skip" } else { "" }));
        assert!(agents(&app, true).await.is_empty());
        let w = waiting(&app).await;
        let brief: Vec<_> = w.iter().map(|a| (a.engine.as_str(), a.pane.as_str(), a.status.as_str())).collect();
        assert_eq!(brief, [("thclaws", "w1:p1", "unknown"), ("omp", "w2:p1", "blocked")]);
        assert_eq!(serde_json::to_value(&w[0]).unwrap()["sessionId"], "");
    }

    #[tokio::test]
    async fn without_herdr_everything_answers() {
        let (app, d) = App::for_test();
        assert!(agents(&app, true).await.is_empty() && waiting(&app).await.is_empty() && sessions(&app).await.is_empty());
        assert!(!ensure_session(&app, "demo").await && !ensure_session(&app, "").await && !ensure_session(&app, "a b").await);
        assert_eq!(pane_in(&app, "demo", "/x").await, None);
        let cwd = d.path().to_string_lossy().into_owned();
        let e = run_in_herdr(&app, "demo", &cwd, "x", "ls").await.unwrap_err();
        assert_eq!((e.status.as_u16(), e.message.contains("is not running")), (409, true));
        assert_eq!(close(&app, "a b", "w1:p1").await.unwrap_err().status.as_u16(), 400);
        // one herdr session that hangs or talks nonsense hides no other
        let good = FakeHerdr::start(&d.path().join(".config/herdr"), "good");
        let bad = FakeHerdr::start(&d.path().join(".config/herdr"), "bad");
        good.on("pane.read", |_| screen_of(""));
        bad.on("pane.list", |_| fake::error("internal_error", "no"));
        assert_eq!(sessions(&app).await, ["bad", "good"]);
        assert!(agents(&app, true).await.iter().any(|a| a.hsession == "good" && a.session_id == OMP));
    }

    #[tokio::test]
    async fn a_herdr_that_hangs_holds_nobody_up() {
        let (app, _d, herdr) = demo_with(|s| s.slack = 1);
        herdr.on("agent.list", |_| Value::Null);
        let began = Instant::now();
        let one = |n: u64| {
            let app = app.clone();
            async move {
                tokio::time::sleep(Duration::from_millis(n * 50)).await;
                agents(&app, false).await
            }
        };
        let all = futures::future::join_all((0..6).map(one)).await;
        assert!(all.iter().all(Vec::is_empty));
        assert_eq!(herdr.asked("agent.list").len(), 1, "who waited takes the answer of the one look");
        // six looks one after the other would take six times as long
        assert!(began.elapsed() < LOOK_FOR * 5, "{:?}", began.elapsed());
        let (said, _) = app.log.follow(None);
        assert!(said.iter().any(|e| e.kind == "herdr.read.failed" && e.data["error"] == "no answer within 4 s"));
    }

    #[tokio::test]
    async fn opening_and_closing() {
        let (app, d, herdr) = demo();
        let repo = d.path().join("repo");
        std::fs::create_dir_all(repo.join("web")).unwrap();
        let cwd = repo.join("web").to_string_lossy().into_owned();
        agents(&app, false).await;
        let ran = run_in_herdr(&app, "demo", &cwd, &"ก".repeat(70), "omp --resume x").await.unwrap();
        assert_eq!(ran, Ran { hsession: "demo".into(), workspace: "w3".into(), pane: "w3:p1".into() });
        assert_eq!(herdr.asked("workspace.create"), [json!({ "cwd": cwd, "label": "ก".repeat(60), "focus": false })]);
        assert_eq!(herdr.asked("pane.send_input")[0]["text"], "omp --resume x");
        let looks = herdr.asked("pane.list").len();
        agents(&app, false).await;
        assert_eq!(herdr.asked("pane.list").len(), looks + 1, "what was read before it is forgotten");

        let gone = run_in_herdr(&app, "demo", "/nowhere", "x", "ls").await.unwrap_err();
        assert_eq!((gone.status.as_u16(), gone.message.as_str()), (404, "no such folder: /nowhere"));
        let theirs = run_in_herdr(&app, "demo", &format!("{cwd}/.purrbot-users/ann-1a/x"), "x", "ls").await.unwrap_err();
        assert!(theirs.message.starts_with("this is ann-1a's chat folder: it runs only fenced"), "{theirs}");
        assert_eq!(herdr.asked("workspace.create").len(), 1);

        let again = run_in_pane(&app, "demo", "w1:p2", "ls").await.unwrap();
        assert_eq!(serde_json::to_value(again).unwrap(), json!({ "hsession": "demo", "workspace": "w1", "pane": "w1:p2" }));
        assert_eq!(pane_in(&app, "demo", "/home/purr/demo/web").await.as_deref(), Some("w2:p1"));
        assert_eq!(pane_in(&app, "demo", "/home/purr").await, None);
    }

    #[tokio::test]
    async fn sessions_leave_herdr() {
        let (app, _d, herdr) = demo();
        herdr.on("pane.read", |p| screen_of(if p["lines"] != 1000 { "  ⠙ Thinking (2s)" } else { THCLAWS }));
        // the recorded omp does not say that it reports by itself: then its screen counts, and it is no omp screen
        let ids = ["sess-18f605085b7412b7", OMP, "nobody"].map(String::from);
        let r = move_from_herdr(&app, &ids).await;
        assert_eq!(
            serde_json::to_value(&r).unwrap(),
            json!({
                "moved": [{ "sessionId": OMP, "pane": "w2:p1", "hsession": "demo" }],
                "skipped": [
                    { "sessionId": "sess-18f605085b7412b7", "reason": "still working in herdr demo w1:p1" },
                    { "sessionId": "nobody", "reason": "not open in herdr" },
                ],
            })
        );
        assert_eq!(herdr.asked("pane.close"), [json!({ "pane_id": "w2:p1" })]);
        herdr.on("pane.close", |_| fake::error("pane_not_found", "pane w2:p1 not found"));
        let r = move_from_herdr(&app, &ids[1..2]).await;
        assert_eq!(r.skipped[0].reason, "herdr pane close failed: pane w2:p1 not found");
    }

    #[test]
    fn programs_and_their_sessions() {
        let p = |argv: &str| Program { argv: Some(argv.split(' ').map(String::from).collect()), ..Default::default() };
        assert_eq!(engine_of(&p("thclaws --cli")), Some("thclaws"));
        assert_eq!(engine_of(&p("/opt/bin/thclaws")), Some("thclaws"));
        assert_eq!(engine_of(&p("bun /usr/local/bin/omp --model x")), Some("omp"));
        for other in ["thclaws --serve", "thclaws daemon", "vim omp", "bun", "/bin/sh"] {
            assert_eq!(engine_of(&p(other)), None, "{other}");
        }
        assert_eq!(engine_of(&Program { name: "omp".into(), ..Default::default() }), Some("omp"));
        assert_eq!(resumed(&p("thclaws --cli --resume sess-1")).as_deref(), Some("sess-1"));
        assert_eq!(resumed(&p("omp --resume=abc")).as_deref(), Some("abc"));
        assert_eq!(resumed(&p("omp -r abc")).as_deref(), Some("abc"));
        assert_eq!(resumed(&p("bun /usr/local/bin/omp --session-id abc")).as_deref(), Some("abc"), "a new talk of ours");
        assert_eq!(resumed(&p("omp --session-id=abc")).as_deref(), Some("abc"));
        assert_eq!(
            resumed(&p("omp --resume /home/purr/.omp/agent/sessions/-x/2026-12-30T11-36-04-426Z_01a2.jsonl")).as_deref(),
            Some("01a2")
        );
        for none in ["thclaws --resume last", "omp --resume", "omp -r --model", "omp"] {
            assert_eq!(resumed(&p(none)), None, "{none}");
        }
    }

    #[test]
    fn the_environment_of_a_herdr_we_start() {
        let all = [
            ("PATH", "/bin"),
            ("HERDR_PANE_ID", "w1:p1"),
            ("ZAI_API_KEY", "k"),
            ("CLAUDE_CODE_OAUTH_TOKEN", "k"),
            ("HF_TOKEN", "k"),
            ("THCLAWS_API_TOKEN", "k"),
            ("GH_TOKEN", "g"),
        ];
        use std::os::unix::ffi::OsStringExt;
        let odd = OsString::from_vec(vec![b'/', 0xff]);
        let all = all.iter().map(|(k, v)| (OsString::from(k), OsString::from(v)));
        let env = server_env(all.chain([("ODD".into(), odd.clone()), (odd.clone(), "x".into())]));
        let names: Vec<_> = env.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(names, ["PATH", "GH_TOKEN", "ODD", "PURRBOT_HERDR"]);
        assert_eq!(env[2].1, odd, "not UTF-8, and no panic");
    }

    #[test]
    fn names_and_branches() {
        let d = Dir::new();
        let repo = d.path().join("api");
        std::fs::create_dir_all(repo.join("src")).unwrap();
        assert_eq!(space_label(&repo.join("src/").to_string_lossy()), "src");
        std::fs::create_dir_all(repo.join(".git/worktrees/two")).unwrap();
        std::fs::write(repo.join(".git/HEAD"), "ref: refs/heads/feat/x\n").unwrap();
        assert_eq!(space_label(&repo.join("src").to_string_lossy()), "api");
        assert_eq!(space_label("/"), "session");
        assert_eq!(branch(&repo).as_deref(), Some("feat/x"));
        let two = d.path().join("two");
        std::fs::create_dir_all(&two).unwrap();
        std::fs::write(repo.join(".git/worktrees/two/HEAD"), "ref: refs/heads/two\n").unwrap();
        std::fs::write(two.join(".git"), format!("gitdir: {}\n", repo.join(".git/worktrees/two").display())).unwrap();
        assert_eq!(branch(&two).as_deref(), Some("two"));
        std::fs::write(repo.join(".git/HEAD"), "0123456789abcdef\n").unwrap();
        assert_eq!(branch(&repo), None);
        assert_eq!(branch(d.path()), None);
    }

    #[test]
    fn pane_ids() {
        assert!(is_pane("w1K:p2") && !is_pane("w1:p2; ls") && !is_pane("p2") && !is_pane("w:p"));
    }
}
