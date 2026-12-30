//! A team's members, awake or asleep. Awake: thClaws or omp stays open in a herdr pane, in the member's folder, in the
//! herdr session its team file names. Asleep: the pane is closed and the talk stays; it still answers in the chat, one
//! message at a time.
//!
//! Waking types the engine's own terminal command into a new pane, on the member's newest talk. Only members of this
//! machine are touched here: for the others the server on their machine is asked (`PURRBOT_PEERS`).

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use futures::future::join_all;
use purr_engine::{Engine, Mode};
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::machines::{self, Machine};
use super::panes::{self, LiveAgent};
use super::{procs, rooms};
use crate::App;
use crate::chat::Claim;
use crate::core::bus::BusEvent;
use crate::core::debug::now_ms;
use crate::core::env::{self, Auth, GLM_KEY};
use crate::core::handover;
use crate::core::{files, git};
use crate::engines;
use crate::http::Fail;
use crate::http::pass;
use crate::sessions::keep::{self, Keep, Sleep};
use crate::sessions::{home, index, live};
use crate::workspaces::store::{Workspace, WsBot, slug};
use crate::workspaces::teams::{Charter, Member};
use crate::workspaces::{config, prefs};

/// How long a program may take to show itself in its pane.
const COMES_UP: Duration = Duration::from_secs(8);
/// A member on another machine: starting a herdr session there takes its time.
const PEER_WAKES: Duration = Duration::from_secs(100);
const PEER_SAYS: Duration = Duration::from_secs(8);
/// The look at the processes for another server's question: well inside its [`PEER_SAYS`].
const LOOK_FOR: Duration = Duration::from_secs(4);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    Wake,
    Sleep,
}
impl Act {
    pub fn of(word: &str) -> Option<Self> {
        match word {
            "wake" => Some(Self::Wake),
            "sleep" => Some(Self::Sleep),
            _ => None,
        }
    }
    fn word(self) -> &'static str {
        match self {
            Self::Wake => "wake",
            Self::Sleep => "sleep",
        }
    }
}

/// `?by=keeper&pane=w1:p2`: who asks, and where the keeper saw the member last.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Hint {
    pub by: Option<String>,
    pub pane: Option<String>,
}

/// Two who press Open at once, or a page and the keeper, must not start a member twice: what changes a member's pane
/// holds its folder, and a room holds its herdr session.
#[derive(Default)]
pub struct Hands {
    held: Mutex<HashMap<PathBuf, Arc<tokio::sync::Mutex<()>>>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// Take this folder for a change of its panes. True: somebody else had it, so what was seen before may be over.
async fn hold(app: &App, what: PathBuf) -> (tokio::sync::OwnedMutexGuard<()>, bool) {
    let one = {
        let mut all = lock(&app.herdr.hands.held);
        // those nobody holds or waits for
        all.retain(|_, m| Arc::strong_count(m) > 1);
        all.entry(what).or_default().clone()
    };
    match one.clone().try_lock_owned() {
        Ok(g) => (g, false),
        Err(_) => (one.lock_owned().await, true),
    }
}

/// A team with what runs of it now.
#[derive(Clone)]
pub struct Crew {
    app: Arc<App>,
    ws: Workspace,
    hint: Hint,
    here: Vec<LiveAgent>,
    others: Vec<Machine>,
}

fn last(path: &str) -> &str {
    let p = path.trim_end_matches('/');
    p.rsplit('/').next().unwrap_or(p)
}
pub(crate) fn same_folder(a: &str, b: &str) -> bool {
    !a.is_empty()
        && !b.is_empty()
        && (a.trim_end_matches('/') == b.trim_end_matches('/') || home::real(Path::new(a)) == home::real(Path::new(b)))
}

/// The agent that lives in this folder; `waiting` ones (no talk yet) count: they are there.
pub async fn who_is_here(app: &App, fresh: bool) -> Vec<LiveAgent> {
    let (mut live, waiting) = panes::look(app, fresh).await;
    // a fresh one at its prompt is idle; anything else without a talk stands at the questions of its first run
    live.extend(waiting.into_iter().map(|a| LiveAgent { status: if a.status == "idle" { a.status } else { "needs you".into() }, ..a }));
    live
}

/// The agent of a member another machine names. The folder may have another path over there; where it does not exist here,
/// the only agent in a folder of that name is the one that is meant. Two of them: neither.
fn named_here<'a>(here: &'a [LiveAgent], cwd: &str) -> Option<&'a LiveAgent> {
    let at = |same: &dyn Fn(&str) -> bool| here.iter().filter(|a| a.cwd.as_deref().is_some_and(same)).collect::<Vec<_>>();
    if let Some(a) = at(&|c| same_folder(c, cwd)).first() {
        return Some(a);
    }
    match at(&|c| last(c) == last(cwd))[..] {
        [a] if !Path::new(cwd).exists() => Some(a),
        _ => None,
    }
}

fn with(mut row: Value, more: Value) -> Value {
    if let (Value::Object(r), Value::Object(m)) = (&mut row, more) {
        r.extend(m);
    }
    row
}
fn did(row: Value, what: impl Into<String>) -> Value {
    with(row, json!({ "did": what.into() }))
}

impl Crew {
    pub async fn new(app: &Arc<App>, ws: Workspace, hint: Hint, fresh: bool) -> Self {
        let is_away = |b: &WsBot| !is_local(app, b);
        // other machines are asked over ssh: only for a team that has somebody there
        let others = async { if ws.bots.iter().any(is_away) { machines::machines(app).await } else { vec![] } };
        let (here, others) = tokio::join!(who_is_here(app, fresh), others);
        Self { app: app.clone(), ws, hint, here, others }
    }

    /// The same team as it is now.
    async fn again(&self) -> Self {
        Self { here: who_is_here(&self.app, true).await, ..self.clone() }
    }

    fn agent(&self, b: &WsBot) -> Option<&LiveAgent> {
        if self.ws.id == LOCAL {
            return named_here(&self.here, &b.cwd);
        }
        self.here.iter().find(|a| a.cwd.as_deref().is_some_and(|c| same_folder(c, &b.cwd)))
    }

    /// Where a member is and what it does.
    fn row(&self, b: &WsBot) -> Value {
        let machine = b.machine.as_deref().unwrap_or(&self.app.settings.machine);
        if is_local(&self.app, b) {
            let a = self.agent(b);
            // one that cannot stay open is awake while a chat turn of its own runs
            let answers = a.is_none() && self.app.chat.is_answering_in(Path::new(&b.cwd)) && !self.can_open(b);
            let row = json!({
                "bot": b.id, "name": b.name, "machine": machine, "local": true, "awake": a.is_some() || answers,
                "pane": a.map(|a| &a.pane), "status": a.map(|a| a.status.as_str()).or(answers.then_some("working")),
                "session": a.map(|a| &a.session_id).filter(|s| !s.is_empty()),
                "herdr": a.map(|a| &a.hsession), "liveSession": a.map(|a| &a.hsession), "ws": a.and_then(|a| a.workspace.as_ref()),
            });
            return with(row, json!(git::where_is(Path::new(&b.cwd))));
        }
        // folders are not the same on two machines: their last names are. A host can have several herdr sessions saved
        let on_host: Vec<_> =
            self.others.iter().filter(|m| m.label != "local" && m.host.to_lowercase().contains(&machine.to_lowercase())).collect();
        let sits = |m: &&Machine| m.agents.iter().find(|a| !a.cwd.is_empty() && last(&a.cwd) == last(&b.cwd)).cloned();
        let m = on_host.iter().find(|m| sits(m).is_some()).or(on_host.first());
        let a = m.and_then(sits);
        json!({
            "bot": b.id, "name": b.name, "machine": machine, "local": false, "awake": a.is_some(),
            "pane": a.as_ref().map(|a| &a.pane), "status": a.as_ref().map(|a| &a.status),
            "session": a.as_ref().and_then(|a| a.session.as_ref()), "herdr": m.map(|m| &m.label),
            "liveSession": a.as_ref().and(m).and_then(|m| m.session.as_ref()), "peer": machines::peer_of(&self.app, machine),
        })
    }

    /// The engine that answers for a member: its own, its folder's, the server's.
    fn engine_id(&self, b: &WsBot) -> String {
        let folder = || prefs::read(&self.app).engine.and_then(|e| e.get(&b.cwd).cloned());
        b.engine.clone().filter(|e| !e.is_empty()).or_else(folder).unwrap_or_else(|| engines::default_id(&self.app))
    }

    /// Can this member stay open in a pane? It takes herdr, and an engine with a terminal of its own.
    fn can_open(&self, b: &WsBot) -> bool {
        let has_terminal = |e: Arc<dyn Engine>| e.terminal(Path::new(&b.cwd), None, None).is_some();
        !is_local(&self.app, b)
            || (panes::program(&self.app).is_some() && self.app.engines.get(&self.engine_id(b)).is_some_and(has_terminal))
    }

    fn bots(&self) -> &[WsBot] {
        &self.ws.bots
    }

    // ── looking ──────────────────────────────────────────────────────────────────────────────────────────────────

    /// GET /api/workspaces/:ws/live: every member, awake or asleep, and where.
    pub async fn live(&self) -> Vec<Value> {
        let row = |b: &WsBot| {
            let keep = (b.sleep == Some(Sleep::Longrun)).then(|| keep::of(&self.app, &keep::member_key(&self.ws.id, &b.id))).flatten();
            with(self.row(b), json!({ "canOpen": self.can_open(b), "sleep": b.sleep, "keep": keep }))
        };
        let mut rows: Vec<Value> = self.bots().iter().map(row).collect();
        // one that looks asleep from here may run outside herdr over there: the server on its machine sees its processes
        let mut ask: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (i, r) in rows.iter().enumerate().filter(|(_, r)| r["local"] == false && r["awake"] == false) {
            if let Some(p) = r["peer"].as_str() {
                ask.entry(p.into()).or_default().push(i);
            }
        }
        let one = |(peer, which): (String, Vec<usize>)| async move {
            let members: Vec<_> = which.iter().map(|i| json!({ "name": self.bots()[*i].name, "cwd": self.bots()[*i].cwd })).collect();
            let r = machines::to_peer(&self.app, Method::POST, format!("{peer}/api/local/status"), PEER_SAYS);
            let said = match r.json(&json!({ "members": members })).send().await {
                Ok(r) if r.status().is_success() => r.json::<Vec<Here>>().await.unwrap_or_default(),
                _ => vec![],
            };
            which.into_iter().zip(said).collect::<Vec<_>>()
        };
        for (i, h) in join_all(ask.into_iter().map(one)).await.concat() {
            if h.awake {
                let status = h.status.unwrap_or_else(|| outside(&h.pids.unwrap_or_default()));
                rows[i]["awake"] = true.into();
                rows[i]["status"] = status.into();
            }
        }
        rows
    }

    // ── waking ───────────────────────────────────────────────────────────────────────────────────────────────────

    async fn wake(&self, b: &WsBot) -> Value {
        let row = self.row(b);
        // awake in the chat only, or in a pane herdr brought back by itself: [`Crew::open`] says what is to do
        let as_it_should = |a: &LiveAgent| !panes::is_restored(&self.app, a);
        if row["awake"] == true && (!is_local(&self.app, b) || self.agent(b).is_some_and(as_it_should)) {
            return did(row, "already awake");
        }
        if !is_local(&self.app, b) {
            let said = self.ask_peer(b, Act::Wake).await;
            return did(row, said);
        }
        match self.open(b).await {
            Ok(o) => with(row, json!({ "did": o.did, "awake": o.awake, "pane": o.pane, "herdr": o.hsession, "liveSession": o.hsession })),
            // a member that cannot be woken says why in its own row, and the others still are
            Err(e) => did(row, e.message),
        }
    }

    async fn open(&self, b: &WsBot) -> Result<Opened, Fail> {
        let app = &self.app;
        let running = panes::sessions(app).await;
        let engine = engines::pick(app, &self.engine_id(b)).await?;
        let no_herdr = panes::program(app).is_none() && running.is_empty();
        if no_herdr || engine.terminal(Path::new(&b.cwd), None, None).is_none() {
            let name = engine.label();
            return Err(Fail::conflict(format!(
                "answers on {name}, one message at a time: just write to it (nothing here keeps it open in herdr)"
            )));
        }

        // where it slept from, else the session its team file names (started when it is down, never swapped for another
        // team's), else one of the team's own name
        let slept = slept_in(app).remove(&b.cwd).filter(|s| running.contains(s));
        let hs = slept.unwrap_or_else(|| session_of(&self.ws.id, b));
        if !panes::ensure_session(app, &hs).await {
            return Err(Fail::conflict(format!("herdr session {hs} would not start")));
        }
        let start = self.command(b, &*engine).await?;

        // herdr brings its panes back when a session starts again: never a second one beside it
        let mut shell = None;
        if let Some(there) = who_is_here(app, true).await.iter().find(|a| a.cwd.as_deref().is_some_and(|c| same_folder(c, &b.cwd))) {
            // brought back by herdr itself, so without its key: that one is closed, and started again on the same talk
            if !(start.brings_key && panes::is_restored(app, there)) {
                return Ok(Opened::there(
                    &there.hsession,
                    &there.pane,
                    format!("already open in {} {}: not started again", there.hsession, there.pane),
                ));
            }
            panes::close(app, &there.hsession, &there.pane).await?;
            app.log.add("team.wake", None, json!({ "bot": b.id, "via": "restored-without-key", "closed": there.pane }));
        } else {
            shell = self.own_shell(&hs, b).await;
        }
        let folder = [b.cwd.clone()];
        let pids = tokio::task::spawn_blocking(move || procs::engines_in(&folder).concat()).await.unwrap_or_default();
        if !pids.is_empty() {
            return Ok(Opened { awake: true, pane: None, hsession: None, did: format!("already {}: not started again", outside(&pids)) });
        }

        // one writer: held until its program shows itself, so no message to the chat begins a turn meanwhile
        // its session's own page has a Wake, too: both hold the session, and who comes second finds the pane
        let held = match &start.session {
            Some(s) => Some(live::hold(app, s).await),
            None => None,
        };
        let claim = match &start.session {
            Some(s) => {
                let busy = || Fail::conflict("it answers in the chat right now: open it when that is done");
                let c = Claim::quiet(app, s).ok_or_else(busy)?;
                let there = match live::agent(app, s, true).await {
                    Some(a) => Some((a.hsession, a.pane)),
                    None => live::waking_in(app, s).await,
                };
                if let Some((hs, pane)) = there {
                    return Ok(Opened::there(&hs, &pane, format!("already open in {hs} {pane}: not started again")));
                }
                // what the engine keeps warm of this talk lets go of it
                engine.release(s).await;
                Some(c)
            }
            None => None,
        };
        let ran = match &shell {
            Some(pane) => panes::run_in_pane(app, &hs, pane, &start.line).await?,
            None => panes::run_in_herdr(app, &hs, &b.cwd, &b.name, &start.line).await?,
        };
        if let Some(s) = &start.session {
            live::is_on_its_way(app, s, &ran);
        }
        drop(held);
        let up = came_up(app, &ran).await;
        drop(claim);
        app.log.add(
            "team.wake",
            start.session.as_deref(),
            json!({ "bot": b.id, "engine": engine.id(), "resume": start.session, "reused": shell.is_some(), "up": up, "hsession": hs, "pane": ran.pane }),
        );
        app.bus.emit(BusEvent::Agents { ids: start.session.iter().cloned().collect() });
        let name = engine.label();
        let did = match &start.session {
            _ if !up => format!("{name} did not come up in {hs} {}: open that pane to see why", ran.pane),
            Some(s) => format!("{name} is open in {hs}, on its talk {}", s.chars().take(8).collect::<String>()),
            None => format!("{name} is open in {hs}, on a new talk"),
        };
        Ok(Opened { awake: up, pane: Some(ran.pane), hsession: up.then_some(hs), did })
    }

    /// The pane this member had, when herdr brought it back with only its shell in it. Another shell that happens to stand
    /// in the folder is somebody's own: nothing is typed into that.
    async fn own_shell(&self, hsession: &str, b: &WsBot) -> Option<String> {
        let herdr = panes::client(&self.app, hsession).ok()?;
        let (all, spaces) = (herdr.panes(None).await.ok()?, herdr.workspaces().await.ok()?);
        for p in all.into_iter().filter(|p| p.is_in(&b.cwd) && p.agent.is_none()) {
            let named = spaces.iter().any(|w| w.workspace_id == p.workspace_id && w.label == b.name);
            if !named && self.hint.pane.as_deref() != Some(&p.pane_id) {
                continue;
            }
            // only its shell: nothing runs in it
            if herdr.running(&p.pane_id).await.is_ok_and(|r| r.programs.iter().all(|x| Some(x.pid) == r.shell_pid)) {
                return Some(p.pane_id);
            }
        }
        None
    }

    /// The line to type: the engine's terminal command on the member's newest talk, with its key, its permission and, for
    /// a new talk, who it is.
    async fn command(&self, b: &WsBot, engine: &dyn Engine) -> Result<Start, Fail> {
        let app = &self.app;
        let cwd = Path::new(&b.cwd);
        let talks = index::list_dir(app, cwd, 100).await;
        let session = talks.iter().find(|r| r.engine == engine.id()).map(|r| r.session_id.clone());
        let models = prefs::read(app).model;
        let auth = Auth::parse(env::chosen(app, &b.cwd).as_deref());
        let turn = env::for_turn(app, cwd, &auth).await?;
        // our engines' models are provider/id; `sonnet` in an old team file means nothing to them
        let own = b.model.as_ref().filter(|_| b.engine.as_deref().is_none_or(|e| e == engine.id()));
        let model = own.or(models.get(&b.cwd)).or(turn.model.as_ref()).filter(|m| m.contains('/'));
        let Some(run) = engine.terminal(cwd, session.as_deref(), model.map(String::as_str)) else {
            return Err(Fail::conflict(format!("{} has no terminal of its own", engine.label())));
        };

        let mut words: Vec<String> = vec![];
        let mut brings_key = false;
        if is_ours(engine.id()) {
            let key = match &auth {
                Auth::Provider(id) => config::provider(app, id).map(|p| format!("$(pass show {} | head -1)", quoted(&p.key_ref))),
                // the folder's own .envrc brings it (direnv, below)
                _ if turn.key.is_some() => None,
                _ => app.glm_key().map(|_| format!("$(cat {})", quoted(&app.settings.glm_key_file.to_string_lossy()))),
            };
            // the pane's shell reads the key where it is kept: it is in no command line, no log, and herdr never has it
            if let Some(k) = key {
                brings_key = true;
                words.push(format!("{GLM_KEY}=\"{k}\""));
            }
        }
        words.extend(run.env.iter().map(|(k, v)| format!("{k}={}", quoted(v))));
        // behind the fence its commands reach the hub with a pass, as this member: read from a pipe, so it stands on no
        // screen and in no shell's history
        if let Some(token) = pass::for_member(app, &b.cwd, &self.ws.id, b, session.as_deref()) {
            let pipe = handover::offer(app, token).map_err(|e| Fail::new(500, format!("could not hand over the pass: {e}")))?;
            words.push(format!("{}=\"$(cat {})\"", pass::VAR, quoted(&pipe.to_string_lossy())));
            words.push(format!("PURRBOT_URL={}", quoted(&app.own_url())));
            words.extend(session.iter().map(|s| format!("PURRBOT_SESSION={}", quoted(s))));
        }
        if auth == Auth::Folder && (turn.key.is_some() || !turn.vars.is_empty()) {
            words.extend(["direnv", "exec", "."].map(String::from));
        }
        words.extend(run.argv.iter().map(|a| quoted(a)));
        words.extend(permission(engine.id(), Mode::of(&prefs::permission_of(app, &b.cwd))).map(String::from));
        if session.is_none()
            && let Some(file) = self.soul_file(b, engine.id())?
        {
            words.push(format!("--append-system-prompt \"$(cat {})\"", quoted(&file)));
        }
        // herdr knows omp when it sees it and thClaws not: the line says first who sits in the pane, or nothing can attach to
        // it, the page's Terminal view included (the Bun server's engine-screen.ts types the same)
        let hello = if engine.id() == "thclaws" {
            r#"herdr pane report-agent "$HERDR_PANE_ID" --source purrclaws --agent thclaws --state idle; "#
        } else {
            ""
        };
        let line = format!("{hello}{}", words.join(" "));
        // quotes hold for a shell, not for the terminal in front of it: a Ctrl-C there ends the line, and what stands
        // behind it is a command of its own. A team file is often somebody else's
        if line.chars().any(char::is_control) {
            return Err(Fail::bad(
                "the command that opens it has a control character in it (its folder, its model or its .envrc): not typed",
            ));
        }
        Ok(Start { line, session, brings_key })
    }

    /// Who the member is, where its folder does not say it already (`AGENTS.md`, which both engines read) and its engine
    /// takes it: a file of ours that the pane's shell reads, so nothing of it is typed.
    fn soul_file(&self, b: &WsBot, engine: &str) -> Result<Option<String>, Fail> {
        let Some(soul) = b.soul.as_deref().map(str::trim).filter(|s| !s.is_empty()) else { return Ok(None) };
        if engine != "omp" || ["AGENTS.md", "CLAUDE.md"].iter().any(|f| Path::new(&b.cwd).join(f).exists()) {
            return Ok(None);
        }
        let file = self.app.settings.open("souls").join(format!("{}.{}.md", slug(&self.ws.id, "team"), slug(&b.id, "bot")));
        files::write(&file, soul.as_bytes(), true)?;
        Ok(Some(file.to_string_lossy().into_owned()))
    }

    // ── putting to sleep ─────────────────────────────────────────────────────────────────────────────────────────

    async fn sleep(&self, b: &WsBot) -> Value {
        let row = self.row(b);
        // the server on its machine may see one that nobody sees from here
        let asks = !is_local(&self.app, b) && !row["peer"].is_null();
        if is_local(&self.app, b) && self.agent(b).is_none() {
            return did(row, if b.sleep == Some(Sleep::Longrun) { "already asleep" } else { "sleeps by itself after each answer" });
        }
        if row["awake"] != true && !asks {
            return did(row, "already asleep");
        }
        if !is_local(&self.app, b) {
            let said = self.ask_peer(b, Act::Sleep).await;
            return did(row, said);
        }
        let Some(a) = self.agent(b) else { return did(row, "already asleep") };
        let _held = live::hold(&self.app, &a.session_id).await;
        // looked at now: the list may be seconds old, and closing ends what runs in the pane
        let now = match panes::pane_status(&self.app, &a.hsession, &a.pane).await {
            Ok(s) => s,
            Err(e) if e.status == 404 => {
                return with(row, json!({ "did": "already asleep", "awake": false, "pane": null, "status": null }));
            }
            Err(_) => a.status.clone(),
        };
        if now == "working" {
            return did(row, format!("it works right now in {} {}: close it when that is done", a.hsession, a.pane));
        }
        // only its own pane: others in the same space stay
        let closed = panes::close(&self.app, &a.hsession, &a.pane).await;
        self.app.log.add("team.sleep", None, json!({ "bot": b.id, "hsession": a.hsession, "pane": a.pane, "ok": closed.is_ok() }));
        if let Err(e) = closed {
            return did(row, format!("could not close {}: {}", a.pane, e.message));
        }
        remember_slept(&self.app, &b.cwd, &a.hsession);
        if purr_engine::is_session_id(&a.session_id) {
            live::left_its_pane(&self.app, &a.session_id).await;
        }
        self.app.bus.emit(BusEvent::Agents { ids: Some(a.session_id.clone()).filter(|s| !s.is_empty()).into_iter().collect() });
        with(row, json!({ "did": "asleep (pane closed, transcript kept)", "awake": false, "pane": null, "status": null }))
    }

    // ── what the routes ask for ──────────────────────────────────────────────────────────────────────────────────

    /// Wake it or put it to sleep; for a long run the keeper is told, unless the keeper itself asks (it counts its tries).
    async fn act(&self, b: &WsBot, act: Act) -> Value {
        let held = if is_local(&self.app, b) { Some(hold(&self.app, home::real(Path::new(&b.cwd))).await) } else { None };
        let now = if held.as_ref().is_some_and(|(_, waited)| *waited) { Some(self.again().await) } else { None };
        let crew = now.as_ref().unwrap_or(self);
        let r = match act {
            Act::Wake => crew.wake(b).await,
            Act::Sleep => crew.sleep(b).await,
        };
        let follows = b.sleep == Some(Sleep::Longrun) && self.hint.by.as_deref() != Some("keeper") && is_local(&self.app, b);
        // there is nothing to keep awake where it cannot be open
        if follows && (act == Act::Sleep || self.can_open(b)) {
            let (state, note) = match act {
                Act::Wake => ("waking", format!("woken from the team page: {}", r["did"].as_str().unwrap_or_default())),
                Act::Sleep => ("stopped", "put to sleep from the team page: Wake or Start team brings it back".into()),
            };
            let k = Keep {
                sleep: Sleep::Longrun,
                since: String::new(),
                cwd: Some(b.cwd.clone()),
                hsession: Some(session_of(&self.ws.id, b)),
                pane: None,
                quiet_min: None,
                state: Some(state.into()),
                note: Some(note),
                at: Some(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)),
                generation: None,
                tries: Some(vec![]),
                waking_since: (act == Act::Wake).then(now_ms),
                member: Some(keep::Member { ws: self.ws.id.clone(), bot: b.id.clone(), name: b.name.clone() }),
            };
            if let Err(e) = keep::set(&self.app, &keep::member_key(&self.ws.id, &b.id), Some(k)) {
                self.app.log.add("keep.error", None, json!({ "bot": b.id, "message": e.message }));
            }
        }
        r
    }

    /// One member.
    pub async fn one(&self, bot: &str, act: Act) -> Result<Value, Fail> {
        let b = self.bots().iter().find(|b| b.id == bot).ok_or_else(|| Fail::not_found("no such bot"))?;
        Ok(self.act(b, act).await)
    }
    pub async fn all(&self, act: Act) -> Vec<Value> {
        join_all(self.bots().iter().map(|b| self.act(b, act))).await
    }

    /// As the team file says: long runs wake and are kept awake, the others wake for each message. Nobody who is awake is
    /// put to sleep here.
    pub async fn start(&self) -> Vec<Value> {
        let one = |b: &'_ WsBot| {
            let (b, sleep) = (b.clone(), b.sleep);
            async move {
                let words = match sleep {
                    Some(Sleep::Longrun) => return with(self.act(&b, Act::Wake).await, json!({ "sleep": sleep })),
                    Some(Sleep::Adhoc) => "ad hoc: wakes for each message",
                    Some(Sleep::Short) => "short: wakes for each message, warm 5 min after",
                    None => "no sleep: in its team file, left as it is",
                };
                let row = self.row(&b);
                let more = if sleep.is_some() && row["awake"] == true { " (awake now, left as it is)" } else { "" };
                with(row, json!({ "did": format!("{words}{more}"), "sleep": sleep }))
            }
        };
        join_all(self.bots().iter().map(one)).await
    }

    /// The awake members of this machine side by side in one herdr space, or each back to a space of its own.
    pub async fn room(&self, open: bool) -> Vec<Value> {
        // a pane that moves gets another id: two at once would each move panes the other has moved already
        let (_held, waited) = hold(&self.app, Path::new("rooms").join(&self.ws.id)).await;
        let now = if waited { Some(self.again().await) } else { None };
        now.as_ref().unwrap_or(self).move_room(open).await
    }
    async fn move_room(&self, open: bool) -> Vec<Value> {
        let mut by_session: BTreeMap<&str, Vec<rooms::Seat>> = BTreeMap::new();
        for b in self.bots().iter().filter(|b| is_local(&self.app, b)) {
            if let Some(a) = self.agent(b) {
                by_session.entry(&a.hsession).or_default().push(rooms::Seat { pane: a.pane.clone(), name: b.name.clone() });
            }
        }
        if by_session.is_empty() {
            return vec![json!({ "did": "no awake member on this machine" })];
        }
        let mut out = vec![];
        for (hs, seats) in by_session {
            let done = if open {
                rooms::open(&self.app, hs, &self.ws.id, &seats).await
            } else {
                rooms::close(&self.app, hs, &self.ws.id, &seats).await
            };
            let did = match &done {
                Ok(_) if open => format!("room \"{}\" open in {hs}", self.ws.id),
                Ok(0) => format!("no room \"{}\" is open in {hs}", self.ws.id),
                Ok(_) => format!("back to their own spaces in {hs}"),
                Err(e) => format!("herdr: {}", e.message),
            };
            self.app.log.add(
                "team.room",
                None,
                json!({ "ws": self.ws.id, "open": open, "session": hs, "n": seats.len(), "ok": done.is_ok() }),
            );
            out.push(json!({ "session": hs, "members": seats.len(), "did": did }));
        }
        self.app.bus.emit(BusEvent::Agents { ids: vec![] });
        out
    }

    async fn ask_peer(&self, b: &WsBot, act: Act) -> String {
        let machine = b.machine.as_deref().unwrap_or_default();
        let Some(peer) = machines::peer_of(&self.app, machine) else {
            return format!("on {machine}: no purrbot peer for that machine (PURRBOT_PEERS), ask its agent");
        };
        // its engine and model, too: over there nobody knows this team, and the default engine would open instead
        let word = |w: &Option<String>| w.clone().unwrap_or_default();
        let body = json!({ "name": b.name, "cwd": b.cwd, "session": word(&b.session), "engine": word(&b.engine), "model": word(&b.model) });
        let r = machines::to_peer(&self.app, Method::POST, format!("{peer}/api/local/{}", act.word()), PEER_WAKES).json(&body).send().await;
        let (code, said) = match r {
            Ok(r) => (r.status().as_u16(), r.json::<Value>().await.unwrap_or_default()),
            Err(e) => return format!("{machine}: {}", machines::why(e)),
        };
        let words = said["did"].as_str().or(said["error"].as_str()).map(String::from).unwrap_or_else(|| format!("HTTP {code}"));
        format!("{machine} (its purrbot): {words}")
    }
}

struct Opened {
    awake: bool,
    pane: Option<String>,
    hsession: Option<String>,
    did: String,
}
impl Opened {
    fn there(hsession: &str, pane: &str, did: String) -> Self {
        Self { awake: true, pane: Some(pane.into()), hsession: Some(hsession.into()), did }
    }
}

struct Start {
    line: String,
    session: Option<String>,
    /// herdr could not start this one by itself
    brings_key: bool,
}

/// The herdr session a member lives in: the one its team file names, else one of the team's own name.
pub fn session_of(ws: &str, b: &WsBot) -> String {
    let own = || if ws == LOCAL { herdr_sdk::DEFAULT.into() } else { slug(ws, "team") };
    b.session.clone().filter(|s| !s.is_empty()).unwrap_or_else(own)
}

fn is_local(app: &App, b: &WsBot) -> bool {
    b.machine.as_deref().is_none_or(|m| m.is_empty() || m.eq_ignore_ascii_case(&app.settings.machine))
}
/// The two engines that call the model with our key; an engine plugin never gets it.
fn is_ours(engine: &str) -> bool {
    ["thclaws", "omp"].contains(&engine)
}
fn outside(pids: &[u32]) -> String {
    format!("running outside herdr (pid {})", pids.iter().map(u32::to_string).collect::<Vec<_>>().join(", "))
}

/// The folder's permission as the program's own flag. Always said: without it both run every command without a question,
/// where the page says "Ask me".
fn permission(engine: &str, mode: Mode) -> impl Iterator<Item = &'static str> {
    let words: &[&str] = match (engine, mode) {
        ("thclaws", Mode::SkipAll) => &["--permission-mode", "auto"],
        ("thclaws", _) => &["--permission-mode", "ask"],
        ("omp", Mode::SkipAll) => &["--approval-mode", "yolo"],
        ("omp", Mode::AcceptEdits) => &["--approval-mode", "write"],
        ("omp", _) => &["--approval-mode", "always-ask"],
        _ => &[],
    };
    words.iter().copied()
}

/// A word for a shell, as it is when nothing in it means something there.
fn quoted(s: &str) -> String {
    let plain = !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_./:=@%+,".contains(&b));
    if plain { s.into() } else { format!("'{}'", s.replace('\'', r"'\''")) }
}

/// Wait until the program shows itself in its pane. False: it is not there after some seconds (not installed, or it ended).
async fn came_up(app: &App, ran: &panes::Ran) -> bool {
    let Ok(herdr) = panes::client(app, &ran.hsession) else { return false };
    let until = tokio::time::Instant::now() + COMES_UP;
    while tokio::time::Instant::now() < until {
        tokio::time::sleep(Duration::from_millis(150)).await;
        if herdr.running(&ran.pane).await.is_ok_and(|r| r.programs.iter().any(|p| panes::engine_of(p).is_some())) {
            panes::invalidate(app);
            return true;
        }
    }
    panes::invalidate(app);
    false
}

// ── where a member slept ─────────────────────────────────────────────────────────────────────────────────────────────

/// The herdr session each member went to sleep from, by its folder: it wakes there again (`slept.json`).
fn slept_in(app: &App) -> BTreeMap<String, String> {
    files::read_json(&app.settings.data("slept.json"))
}
fn remember_slept(app: &App, cwd: &str, hsession: &str) {
    let _one = lock(&app.herdr.slept);
    let mut all = slept_in(app);
    all.insert(cwd.into(), hsession.into());
    if let Err(e) = files::write_json(&app.settings.data("slept.json"), &all) {
        app.log.add("team.sleep.error", None, json!({ "message": e.to_string() }));
    }
}

// ── a charter's teams ────────────────────────────────────────────────────────────────────────────────────────────────

/// GET /api/teams?live=1: each member of the charter with the agent that runs for it now, found by its folder on its
/// machine (`live`). One that runs in another herdr session than the charter says is told so (`drift`).
pub async fn with_live(app: &App, charter: &Charter) -> Value {
    let mut v = json!(charter);
    let away = |m: &Member| m.machine.as_deref().is_some_and(|w| !w.is_empty() && !w.eq_ignore_ascii_case(&app.settings.machine));
    let others = async { if charter.teams.iter().flat_map(|t| &t.members).any(away) { machines::machines(app).await } else { vec![] } };
    let (here, others) = tokio::join!(who_is_here(app, false), others);
    for (t, team) in charter.teams.iter().enumerate() {
        for (i, m) in team.members.iter().enumerate() {
            let found = if away(m) {
                let host = m.machine.as_deref().unwrap_or_default().to_lowercase();
                let on_it = others.iter().filter(|x| x.label != "local" && x.host.to_lowercase().contains(&host));
                let at = on_it.filter_map(|x| Some((x, x.agents.iter().find(|a| last(&a.cwd) == m.name)?))).next();
                at.map(|(x, a)| (x.label.clone(), a.pane.clone(), a.status.clone(), a.session.clone(), x.session.clone()))
            } else {
                let its = |c: &str| m.body.as_deref().map_or(last(c) == m.name, |b| same_folder(c, b));
                let a = here.iter().find(|a| a.cwd.as_deref().is_some_and(its));
                a.map(|a| {
                    let talk = Some(a.session_id.clone()).filter(|s| !s.is_empty());
                    ("local".into(), a.pane.clone(), a.status.clone(), talk, Some(a.hsession.clone()))
                })
            };
            let Some((machine, pane, status, session, hs)) = found else { continue };
            let other = m.session.as_ref().zip(hs.as_ref()).filter(|(says, is)| says != is);
            let drift = other.map(|(says, is)| format!("charter says {says}, live is {is}"));
            v["teams"][t]["members"][i]["live"] =
                json!({ "machine": machine, "pane": pane, "status": status, "session": session, "herdrSession": hs, "drift": drift });
        }
    }
    v
}

// ── asked by another server ──────────────────────────────────────────────────────────────────────────────────────────

/// The stand-in team of one member another server asks about.
pub const LOCAL: &str = "__local__";

/// A member as another server names it. Its machine's herdr session and folder; a key is never sent.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Named {
    pub name: String,
    pub cwd: String,
    pub session: Option<String>,
    /// not known to an older server: it opens the member on its default engine
    pub engine: Option<String>,
    pub model: Option<String>,
}

pub fn crew_of_one(m: Named) -> Workspace {
    let word = |w: Option<String>| w.filter(|w| !w.is_empty());
    let (session, engine, model) = (word(m.session), word(m.engine), word(m.model));
    let bot = WsBot { id: "m".into(), name: m.name, cwd: m.cwd, session, engine, model, ..Default::default() };
    Workspace { id: LOCAL.into(), name: "local".into(), bots: vec![bot], ..Default::default() }
}

/// One row of POST /api/local/status.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Here {
    pub name: String,
    pub awake: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
    pub status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub herdr: Option<String>,
    /// engines in its folder that herdr does not have
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pids: Option<Vec<u32>>,
}

/// Which of these members run on this machine, in herdr or outside it.
pub async fn status_here(app: &App, members: Vec<Named>) -> Vec<Here> {
    let here = who_is_here(app, true).await;
    let mut out: Vec<Here> = members
        .iter()
        .map(|m| match named_here(&here, &m.cwd) {
            Some(a) => Here {
                name: m.name.clone(),
                awake: true,
                pane: Some(a.pane.clone()),
                status: Some(a.status.clone()),
                herdr: Some(a.hsession.clone()),
                pids: None,
            },
            None => Here { name: m.name.clone(), ..Default::default() },
        })
        .collect();
    if out.iter().all(|h| h.awake) {
        return out;
    }
    let folders: Vec<String> = members.into_iter().map(|m| m.cwd).collect();
    // a machine with very many processes takes longer than the asker waits: then what herdr knows goes out alone, or it would
    // see nobody awake here
    let n = folders.len();
    let look = tokio::task::spawn_blocking(move || procs::engines_in(&folders));
    let found = tokio::time::timeout(LOOK_FOR, look).await.ok().and_then(Result::ok).unwrap_or_else(|| vec![vec![]; n]);
    for (h, pids) in out.iter_mut().zip(found).filter(|(h, _)| !h.awake) {
        h.awake = !pids.is_empty();
        h.status = h.awake.then(|| outside(&pids));
        h.pids = Some(pids);
    }
    out
}
