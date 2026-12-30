//! Every herdr session with what runs in it, three times: as a map (the Live page), as a layout (this machine only, seen
//! from one chat) and as targets (where a chat could be opened). And [`everyone`]: the spaces and agents of this machine.
//!
//! These answers take a second or more when other machines are in them, so the last one is given at once and read again
//! behind it ([`cached`]).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use herdr_sdk::{Agent, Pane, Workspace};
use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::watch;

use super::machines::{self, Saved};
use super::panes::{self, LiveAgent};
use crate::App;
use crate::core::debug::now_ms;
use crate::core::git;
use crate::http::Fail;

/// How long one session may take, here or on another machine.
const WAIT: Duration = Duration::from_secs(6);

// ── this machine ─────────────────────────────────────────────────────────────────────────────────────────────────────

/// An agent in a pane: any that herdr knows (codex, claude), and ours.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Held {
    pub pane: String,
    pub workspace: String,
    /// thclaws, omp, codex, ...
    pub kind: String,
    pub status: String,
    pub title: String,
    pub cwd: String,
    pub name: Option<String>,
    pub session: Option<String>,
}

impl From<Agent> for Held {
    fn from(a: Agent) -> Self {
        Self {
            session: a.session_id().map(String::from),
            title: a.title().trim().into(),
            pane: a.pane_id,
            workspace: a.workspace_id,
            kind: a.agent.unwrap_or_default(),
            status: a.status.to_string(),
            cwd: a.cwd.unwrap_or_default(),
            name: a.name,
        }
    }
}
impl From<LiveAgent> for Held {
    fn from(a: LiveAgent) -> Self {
        Self {
            workspace: a.pane.split(':').next().unwrap_or_default().into(),
            title: a.title.trim().into(),
            pane: a.pane,
            kind: a.engine,
            status: a.status,
            cwd: a.cwd.unwrap_or_default(),
            name: a.name,
            session: Some(a.session_id).filter(|s| !s.is_empty()),
        }
    }
}

/// Its session, where the page can open it: a talk thClaws began in a terminal (`sess-...`) has no page.
fn chat_of(a: &Held) -> Option<&String> {
    a.session.as_ref().filter(|s| purr_engine::is_session_id(s))
}

/// One running herdr session.
#[derive(Debug, Clone, Default)]
pub struct Part {
    pub name: String,
    pub spaces: Vec<Workspace>,
    pub panes: Vec<Pane>,
    pub agents: Vec<Held>,
}

impl Part {
    /// The folder of a space: its checkout, else where its first pane is.
    fn folder(&self, w: &Workspace) -> String {
        let first = || self.panes.iter().find(|p| p.workspace_id == w.workspace_id)?.cwd.clone();
        w.worktree.as_ref().map(|t| t.checkout_path.clone()).or_else(first).unwrap_or_default()
    }
}

/// Every running herdr session of this machine that answers.
pub async fn everyone(app: &App, fresh: bool) -> Vec<Part> {
    let (names, (live, waiting)) = tokio::join!(panes::sessions(app), panes::look(app, fresh));
    let ours: Vec<LiveAgent> = live.into_iter().chain(waiting).collect();
    let one = |name: String| {
        let ours: Vec<_> = ours.iter().filter(|a| a.hsession == name).cloned().collect();
        async move {
            let herdr = panes::client(app, &name).ok()?;
            let asked = async { tokio::join!(herdr.workspaces(), herdr.panes(None), herdr.agents()) };
            let (spaces, panes, theirs) = tokio::time::timeout(app.settings.limit(WAIT), asked).await.ok()?;
            Some(Part { spaces: spaces.ok()?, panes: panes.ok()?, agents: together(theirs.unwrap_or_default(), ours), name })
        }
    };
    futures::future::join_all(names.into_iter().map(one)).await.into_iter().flatten().collect()
}

/// herdr's list, with what we know better of our own engines: it does not know thClaws at all, nor what omp does unless omp
/// tells it.
fn together(theirs: Vec<Agent>, ours: Vec<LiveAgent>) -> Vec<Held> {
    let mut out: Vec<Held> = theirs.into_iter().filter(|a| !ours.iter().any(|o| o.pane == a.pane_id)).map(Held::from).collect();
    out.extend(ours.into_iter().map(Held::from));
    // in the order of the panes: w2 before w10
    let place = |id: &str| id.split(':').map(|p| (p.len(), p.to_string())).collect::<Vec<_>>();
    out.sort_by_cached_key(|a| place(&a.pane));
    out
}

/// Why there is nothing to see, for a page that would be empty: no herdr here, or none that runs.
pub async fn why_empty(app: &App) -> Option<String> {
    if !panes::sessions(app).await.is_empty() {
        return None;
    }
    Some(if panes::program(app).is_none() {
        NOT_INSTALLED.into()
    } else {
        "herdr does not run on this machine now. Open a team member, and herdr starts with it.".into()
    })
}
pub const NOT_INSTALLED: &str =
    "herdr is not installed on this machine, so no agent stays open in a pane. Every bot still answers in the chat.";

/// herdr's sessions on this machine with whether each runs; none where there is no herdr.
async fn known(app: &App) -> Vec<(String, bool)> {
    let all = panes::herdr_home(app).sessions().await;
    if panes::program(app).is_none() && all.iter().all(|s| !s.running) {
        return vec![];
    }
    all.into_iter().map(|s| (s.name, s.running)).collect()
}

fn with_note(mut v: Value, note: Option<String>) -> Value {
    if let Some(n) = note {
        v["note"] = n.into();
    }
    v
}

/// The branches of these folders, read off the disk.
async fn branches(dirs: Vec<String>) -> Vec<Option<String>> {
    let n = dirs.len();
    let read = move || dirs.iter().map(|d| git::where_is(&PathBuf::from(d)).branch.filter(|_| !d.is_empty())).collect();
    tokio::task::spawn_blocking(read).await.unwrap_or_else(|_| vec![None; n])
}

// ── the map ──────────────────────────────────────────────────────────────────────────────────────────────────────────

/// `on`: the branch of each space.
fn spaces_view(spaces: &[Workspace], agents: &[Held], on: Vec<Option<String>>) -> Vec<Value> {
    let of = |w: &Workspace| agents.iter().filter(|a| a.workspace == w.workspace_id).collect::<Vec<_>>();
    let view = |(w, branch): (&Workspace, Option<String>)| {
        let agents: Vec<_> = of(w)
            .iter()
            .map(|a| json!({ "pane": a.pane, "kind": a.kind, "status": a.status, "title": a.title, "cwd": a.cwd, "sessionId": chat_of(a) }))
            .collect();
        json!({ "id": w.workspace_id, "label": w.label, "status": w.status, "focused": w.focused, "panes": w.pane_count, "branch": branch, "agents": agents })
    };
    spaces.iter().zip(on).map(view).collect()
}

/// GET /api/herdr/map: every herdr session this machine knows, running or stopped, and the machines saved in it.
pub async fn map(app: &App) -> Value {
    let here = &app.settings.machine;
    let other = |m: Saved| async move {
        let (spaces, agents) = tokio::join!(m.workspaces(app, WAIT), m.agents(app, WAIT));
        let held: Vec<Held> = agents.unwrap_or_default().into_iter().map(Held::from).collect();
        let view = match &spaces {
            Some(s) => spaces_view(s, &held, vec![None; s.len()]),
            None => vec![],
        };
        let error = spaces.is_none().then_some("not answering");
        let machine = m.host().split('.').next().unwrap_or_default();
        json!({ "name": m.session(), "machine": machine, "via": m.label, "host": m.host(), "running": spaces.is_some(), "error": error, "workspaces": view })
    };
    let others = async { futures::future::join_all(machines::saved(app).await.into_iter().map(other)).await };
    let (known, parts, others, note) = tokio::join!(known(app), everyone(app, true), others, why_empty(app));
    let mut sessions = vec![];
    for (name, running) in known {
        let part = parts.iter().find(|p| p.name == name);
        let view = match part {
            Some(p) => spaces_view(&p.spaces, &p.agents, branches(p.spaces.iter().map(|w| p.folder(w)).collect()).await),
            None => vec![],
        };
        let error = (running && part.is_none()).then_some("not answering");
        sessions.push(
            json!({ "name": name, "machine": here, "via": null, "host": null, "running": running, "error": error, "workspaces": view }),
        );
    }
    sessions.extend(others);
    with_note(json!({ "machine": here, "sessions": sessions }), note)
}

// ── the layout ───────────────────────────────────────────────────────────────────────────────────────────────────────

/// The repository a folder belongs to, by name: what a bot's other checkouts share with it.
pub fn repo_of(cwd: &str) -> Option<String> {
    let oracle = cwd.split('/').find(|p| p.ends_with("-oracle"));
    let own = || cwd.trim_end_matches('/').rsplit('/').next().filter(|p| !p.is_empty());
    oracle.or_else(own).map(String::from)
}
/// Is this folder in a checkout of that name? By whole names: `api` is not in `/srv/api-docs`.
fn is_of(cwd: &str, repo: &str) -> bool {
    cwd.split('/').any(|p| p == repo || p.strip_prefix(repo).is_some_and(|rest| rest.starts_with('.')))
}
fn is_space_of(w: &Workspace, cwd: &str, repo: &str) -> bool {
    w.label == repo || is_of(cwd, repo) || w.worktree.as_ref().is_some_and(|t| t.repo_name == repo)
}

/// GET /api/herdr/layout: the running sessions of this machine; the asking chat's repository and pane are marked.
pub async fn layout(app: &App, repo: Option<&str>, session: Option<&str>) -> Value {
    let (parts, note) = tokio::join!(everyone(app, true), why_empty(app));
    let mut sessions = vec![];
    for p in &parts {
        let of = |w: &Workspace| p.agents.iter().filter(|a| a.workspace == w.workspace_id).collect::<Vec<_>>();
        let dirs: Vec<String> = p.spaces.iter().map(|w| p.folder(w)).collect();
        let on = branches(dirs.clone()).await;
        let view = |((w, cwd), branch): ((&Workspace, &String), Option<String>)| {
            let one = |a: &&Held| {
                json!({
                    "pane": a.pane, "kind": a.kind, "status": a.status, "name": a.name, "sessionId": chat_of(a),
                    "current": session.is_some() && a.session.as_deref() == session,
                })
            };
            json!({
                "id": w.workspace_id, "label": w.label, "branch": branch,
                "worktree": w.worktree.as_ref().is_some_and(|t| t.is_linked_worktree),
                "cwd": cwd, "panes": w.pane_count, "status": w.status, "focused": w.focused,
                "bot": repo.is_some_and(|r| is_space_of(w, cwd, r)),
                "agents": of(w).iter().map(one).collect::<Vec<_>>(),
            })
        };
        let workspaces: Vec<_> = p.spaces.iter().zip(&dirs).zip(on).map(view).collect();
        sessions.push(json!({ "name": p.name, "workspaces": workspaces }));
    }
    with_note(json!({ "sessions": sessions }), note)
}

// ── the targets ──────────────────────────────────────────────────────────────────────────────────────────────────────

/// One row of GET /api/herdr/targets.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct Target {
    /// `machine:session` here, the machine's label elsewhere
    #[serde(rename = "ref")]
    at: String,
    machine: String,
    name: String,
    local: bool,
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<&'static str>,
    spaces: usize,
    agents: usize,
    bot_spaces: Vec<String>,
    original_here: bool,
}

impl Target {
    fn count(&mut self, spaces: &[Workspace], agents: usize, repo: Option<&str>) {
        let checkout = |w: &Workspace| w.worktree.as_ref().map(|t| t.checkout_path.clone()).unwrap_or_default();
        let theirs = |w: &&Workspace| repo.is_some_and(|r| is_space_of(w, &checkout(w), r));
        (self.ok, self.spaces, self.agents) = (true, spaces.len(), agents);
        self.bot_spaces = spaces.iter().filter(theirs).map(|w| w.label.clone()).collect();
    }
    /// The best place first: where the chat is open now, then where its bot has spaces, this machine before others.
    fn rank(&self) -> u8 {
        match self {
            t if t.original_here => 0,
            t if t.local && t.ok && !t.bot_spaces.is_empty() => 1,
            t if t.local && t.ok => 2,
            t if t.ok => 3,
            _ => 4,
        }
    }
}

/// GET /api/herdr/targets: where a chat can be opened in herdr.
pub async fn targets(app: &App, repo: Option<&str>, session: Option<&str>) -> Value {
    let here = &app.settings.machine;
    let other = |m: Saved| async move {
        let (spaces, agents) = tokio::join!(m.workspaces(app, WAIT), m.agents(app, WAIT));
        let machine = m.host().split('.').next().unwrap_or_default().to_string();
        let mut t = Target { at: m.label.clone(), machine, name: m.session().into(), ..Default::default() };
        match spaces {
            Some(s) => t.count(&s, agents.unwrap_or_default().len(), repo),
            None => t.error = Some("not answering"),
        }
        t
    };
    let others = async { futures::future::join_all(machines::saved(app).await.into_iter().map(other)).await };
    let (known, parts, others, note) = tokio::join!(known(app), everyone(app, true), others, why_empty(app));
    let own = |(name, running): (String, bool)| {
        let mut t = Target { at: format!("{here}:{name}"), machine: here.clone(), local: true, ..Default::default() };
        match parts.iter().find(|p| p.name == name) {
            Some(p) => {
                t.count(&p.spaces, p.agents.len(), repo);
                t.original_here = session.is_some() && p.agents.iter().any(|a| a.session.as_deref() == session);
            }
            None => t.error = Some(if running { "not answering" } else { "stopped" }),
        }
        Target { name, ..t }
    };
    let mut all: Vec<Target> = known.into_iter().map(own).chain(others).collect();
    all.sort_by(|a, b| {
        a.rank()
            .cmp(&b.rank())
            .then(b.bot_spaces.len().cmp(&a.bot_spaces.len()))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    let suggested = all.iter().find(|t| t.ok && t.local).map(|t| t.at.clone());
    with_note(json!({ "board": false, "machine": here, "sessions": all, "suggested": suggested }), note)
}

// ── the last answer at once, a new one behind it ─────────────────────────────────────────────────────────────────────

/// A session's or a folder's own answers: no more of them than this are kept.
const KEPT: usize = 100;

#[derive(Default)]
pub struct Kept(Mutex<HashMap<String, Answer>>);

#[derive(Default)]
struct Answer {
    at: u64,
    data: Option<Value>,
    /// the read that runs, and when it began
    pending: Option<(Instant, watch::Receiver<Option<Value>>)>,
}

fn lock(k: &Kept) -> MutexGuard<'_, HashMap<String, Answer>> {
    k.0.lock().unwrap_or_else(|p| p.into_inner())
}

fn said(mut v: Value, at: u64, stale: bool) -> Value {
    (v["cachedAt"], v["stale"]) = (at.into(), stale.into());
    v
}

/// What `read` says. The last answer at once (`stale: true`) with a new read behind it, or with `fresh`, and the first
/// time, that new one. There is one read at a time per key, in a task of its own: who hangs up does not end it. `fresh` is
/// never a read that began before it was asked for: that one may not know yet what was done a moment ago.
pub async fn cached<F>(app: &Arc<App>, key: String, fresh: bool, read: F) -> Result<Value, Fail>
where
    F: Future<Output = Value> + Send + 'static,
{
    let asked = Instant::now();
    let mut read = Some(read);
    let mut done = loop {
        let (mut done, too_old) = {
            let mut all = lock(&app.herdr.kept);
            if all.len() >= KEPT && !all.contains_key(&key) {
                all.retain(|_, a| a.pending.is_some());
            }
            let a = all.entry(key.clone()).or_default();
            // one whose reader broke is not waited for
            let running = a.pending.clone().filter(|(_, p)| p.has_changed().is_ok());
            let (began, done) = match (running, read.take()) {
                (None, Some(f)) => {
                    let (tell, done) = watch::channel(None);
                    a.pending = Some((Instant::now(), done.clone()));
                    let (app, key) = (app.clone(), key.clone());
                    tokio::spawn(async move {
                        let v = f.await;
                        *lock(&app.herdr.kept).entry(key).or_default() = Answer { at: now_ms(), data: Some(v.clone()), pending: None };
                        let _ = tell.send(Some(v));
                    });
                    (Instant::now(), done)
                }
                (Some(p), mine) => {
                    read = mine;
                    p
                }
                (None, None) => unreachable!("our own read ends this loop"),
            };
            if let Some(v) = a.data.clone().filter(|_| !fresh) {
                return Ok(said(v, a.at, true));
            }
            (done, fresh && began < asked)
        };
        if !too_old {
            break done;
        }
        let _ = done.wait_for(Option::is_some).await;
    };
    let v = done.wait_for(Option::is_some).await.ok().and_then(|v| v.clone());
    v.map(|v| said(v, now_ms(), false)).ok_or_else(|| Fail::new(500, "reading herdr broke off: try again"))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    #[test]
    fn repositories_by_name() {
        assert_eq!(repo_of("/srv/x/mali-oracle/web").as_deref(), Some("mali-oracle"));
        assert_eq!(repo_of("/home/purr/team/mali/").as_deref(), Some("mali"));
        assert_eq!(repo_of("/"), None);
        assert!(is_of("/srv/api/web", "api") && is_of("/srv/api.wt-1", "api") && !is_of("/srv/api-docs", "api"));
    }

    #[test]
    fn ours_and_theirs_in_the_order_of_the_panes() {
        let agent = |pane: &str, kind: &str| Agent { pane_id: pane.into(), agent: Some(kind.into()), ..Default::default() };
        let live = |pane: &str, engine: &str| LiveAgent {
            pane: pane.into(),
            engine: engine.into(),
            status: "blocked".into(),
            session_id: "s".into(),
            ..Default::default()
        };
        let all = together(vec![agent("w10:p1", "codex"), agent("w2:p1", "omp")], vec![live("w2:p1", "omp"), live("w1:p2", "thclaws")]);
        let brief: Vec<_> = all.iter().map(|a| (a.pane.as_str(), a.workspace.as_str(), a.kind.as_str(), a.status.as_str())).collect();
        assert_eq!(brief, [("w1:p2", "w1", "thclaws", "blocked"), ("w2:p1", "w2", "omp", "blocked"), ("w10:p1", "", "codex", "unknown")]);
    }

    #[test]
    fn the_best_place_first() {
        let t = |local, ok, bots: usize, original_here| {
            Target { local, ok, bot_spaces: vec![String::new(); bots], original_here, ..Default::default() }.rank()
        };
        assert_eq!(
            [t(true, true, 0, true), t(true, true, 1, false), t(true, true, 0, false), t(false, true, 3, false), t(true, false, 0, false)],
            [0, 1, 2, 3, 4]
        );
    }

    // the clock stands still: a machine that does would otherwise finish the read behind before the second ask
    #[tokio::test(start_paused = true)]
    async fn the_last_answer_at_once_and_a_new_one_behind_it() {
        let (app, _d) = App::for_test();
        let n = Arc::new(AtomicU32::new(0));
        let ask = |fresh: bool| {
            let n = n.clone();
            cached(&app, "k".into(), fresh, async move {
                tokio::time::sleep(Duration::from_millis(30)).await;
                json!({ "n": n.fetch_add(1, Ordering::Relaxed) + 1 })
            })
        };
        let (a, b) = tokio::join!(ask(false), ask(false));
        let (a, b) = (a.unwrap(), b.unwrap());
        assert_eq!((a["n"].as_u64(), b["n"].as_u64(), a["stale"].as_bool()), (Some(1), Some(1), Some(false)), "one read for both");
        let old = ask(false).await.unwrap();
        assert_eq!((old["n"].as_u64(), old["stale"].as_bool()), (Some(1), Some(true)));
        assert!(old["cachedAt"].as_u64().unwrap() <= now_ms());
        // the read that runs since then may have missed what happened after it began: both wait for one of their own
        let (a, b) = tokio::join!(ask(true), ask(true));
        assert_eq!((a.unwrap()["n"].as_u64(), b.unwrap()["n"].as_u64()), (Some(3), Some(3)));
        // a read that breaks says so, and the next one starts again
        let broken = cached(&app, "b".into(), false, async { panic!("made up") }).await.unwrap_err();
        assert_eq!(broken.message, "reading herdr broke off: try again");
        assert_eq!(cached(&app, "b".into(), false, async { json!({}) }).await.unwrap()["stale"], false);
    }
}
