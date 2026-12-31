//! An engine made of any agent that speaks ACP (Agent Client Protocol: JSON-RPC lines on stdio): what an engine plugin
//! brings (plugin.json `"provides": ["engine"]`). The agent is a program, so this is a place where one has to be started.
//!
//! - **Asking:** the agent sends `session/request_permission`; the turn's [`Approver`] answers, so the page shows the same
//!   card as for every engine. An agent that offers modes is told the turn's with `session/set_mode`; when it cannot take
//!   it, the turn does not run.
//! - **Warm:** the program stays 5 minutes after a turn, and the next turn of that folder uses it again.
//! - **Going on:** `session/resume` (no replay); an agent without it, but with `loadSession`, gets `session/load`, and its
//!   replay of the history is dropped. An agent that names its sessions in its own way gets an id of ours in front.
//! - **Leaving:** a stopped turn is told with `session/cancel`; a turn nobody reads any more takes its agent with it.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

use async_trait::async_trait;
use base64::Engine as _;
use futures::StreamExt;
use futures::stream::FuturesUnordered;
use purr_engine::{
    Answer, Approver, Ask, CancellationToken, Cutter, Engine, Event, Events, Image, Mode, Model, Outcome, Result, Status, Stop, ToolKind,
    Turn, Usage, Warm, is_session_id, new_session_id, without_secrets,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc, oneshot};

use crate::core::env::Vars;
use crate::core::{den, files};
use crate::host::manifest::cut;
use crate::host::program::Program;

/// How long an agent stays after a turn, unless `PURRBOT_WARM_MS` says otherwise.
pub const WARM: Duration = Duration::from_secs(5 * 60);
/// How long a stopped agent may take to say so before it is let go of.
pub const STOPPING: Duration = Duration::from_secs(10);
/// How much of one line on its stderr is kept.
const LINE: usize = 4000;

/// How an agent is started, and what it is called.
#[derive(Debug, Clone)]
pub struct Spec {
    pub id: &'static str,
    pub label: &'static str,
    pub note: &'static str,
    pub cmd: Vec<String>,
    /// what the agent calls our permission modes, by our names; one that is not here has the same name there
    pub modes: BTreeMap<String, String>,
    /// the server's variables, without a model key
    pub base: Vars,
    /// the plugin's own variables, on top of the turn's; what a `PURRBOT_SECRET_*` holds is cut out of everything it says
    pub env: Vars,
    /// a folder for what this engine has to remember
    pub data: PathBuf,
    pub warm: Duration,
    /// how long a stopped turn is waited for: [`STOPPING`], less in a test
    pub stopping: Duration,
}

impl Spec {
    /// What the agent calls this mode.
    fn mode(&self, m: Mode) -> &str {
        self.modes.get(m.name()).map_or(m.name(), String::as_str)
    }
}

/// Who stands behind the engine: the plugin's own process says whether it is ready and which models it has.
#[async_trait]
pub trait Behind: Send + Sync {
    fn status(&self) -> Status;
    async fn models(&self) -> Result<Vec<Model>>;
    fn log(&self, kind: &str, session: Option<&str>, data: Value);
}

pub struct AcpEngine {
    spec: Arc<Spec>,
    behind: Arc<dyn Behind>,
    pool: Arc<Pool>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// One agent process.
struct Agent {
    label: &'static str,
    hide: Hide,
    program: Program,
    next: AtomicU64,
    /// requests that wait for their answer; `None` once the agent is gone
    pending: Mutex<Option<HashMap<u64, oneshot::Sender<Value>>>>,
    /// the running turn takes what the agent says by itself
    turn: Mutex<Option<Ear>>,
    sessions: Mutex<HashMap<String, Session>>,
    /// what `initialize` answered
    can: Mutex<Value>,
    last_error: Mutex<String>,
    /// counts its turns, so an old alarm does not end an agent that was used since
    turns: AtomicU64,
}

/// A session this process has open.
#[derive(Debug, Clone, Default)]
struct Session {
    mode: Option<String>,
    modes: HashSet<String>,
    /// the option the mode is set with, for an agent that offers it as one of its session options
    mode_option: Option<String>,
    /// the model the agent named when the session opened, or the one a turn set since
    model: Option<String>,
    /// what it was told about itself (a team member's soul)
    told: Option<String>,
}

/// The plugin's secrets, cut out of all the agent says: it may print its own environment.
#[derive(Clone)]
struct Hide(Arc<[String]>);
impl Hide {
    fn of(spec: &Spec) -> Self {
        Self(spec.env.iter().filter(|(k, _)| k.starts_with("PURRBOT_SECRET_")).map(|(_, v)| v.clone()).collect())
    }
    fn text(&self, t: &str) -> String {
        without_secrets(t, &self.0.iter().map(String::as_str).collect::<Vec<_>>())
    }
    fn json(&self, v: Value) -> Value {
        match v {
            Value::String(s) => Value::String(self.text(&s)),
            Value::Array(a) => a.into_iter().map(|v| self.json(v)).collect(),
            Value::Object(o) => o.into_iter().map(|(k, v)| (k, self.json(v))).collect(),
            other => other,
        }
    }
    fn event(&self, e: Event) -> Event {
        match e {
            Event::Note(t) => Event::Note(self.text(&t)),
            Event::ToolStart { id, name, input } => Event::ToolStart { id, name: self.text(&name), input: self.json(input) },
            Event::ToolEnd { id, ok, output, images } => Event::ToolEnd { id, ok, output: self.text(&output), images },
            e => e,
        }
    }
}

/// The answer and the thinking come in pieces, and a secret may be cut in two between them, with a tool call, a card or a
/// thought in between. What may be the beginning of one stays held back across them; only an end of a few bytes is shown
/// before a card ([`Cutter::pause`]), so an ordinary word is not parted.
struct Words {
    text: Cutter,
    thinking: Cutter,
}
impl Words {
    fn new(h: &Hide) -> Self {
        let c = || Cutter::new(h.0.iter().cloned());
        Self { text: c(), thinking: c() }
    }
    /// What may be told now.
    fn clean(&mut self, h: &Hide, e: Event) -> Option<Event> {
        let e = match e {
            Event::Text(t) => Event::Text(self.text.next(&t)),
            Event::Thinking(t) => Event::Thinking(self.thinking.next(&t)),
            e => h.event(e),
        };
        Some(e).filter(|e| !matches!(e, Event::Text(t) | Event::Thinking(t) if t.is_empty()))
    }
    /// What is told before a tool call or a permission card.
    fn pause(&mut self) -> Vec<Event> {
        Self::some(self.thinking.pause(), self.text.pause())
    }
    fn rest(&mut self) -> Vec<Event> {
        Self::some(self.thinking.rest(), self.text.rest())
    }
    fn some(thinking: String, text: String) -> Vec<Event> {
        let mut out = vec![Event::Thinking(thinking), Event::Text(text)];
        out.retain(|e| !matches!(e, Event::Text(t) | Event::Thinking(t) if t.is_empty()));
        out
    }
}

enum Heard {
    /// `session/update` or a request of the agent
    Message(Value),
    /// a line on its stderr
    Line(String),
}

/// How much an agent may have said that its turn has not taken yet; then it waits.
const AHEAD: usize = 8 * 1024 * 1024;

/// The way from the agent to its turn. What waits there holds room for its size until it is taken.
#[derive(Clone)]
struct Ear {
    tx: mpsc::UnboundedSender<(Heard, OwnedSemaphorePermit)>,
    room: Arc<Semaphore>,
}
impl Ear {
    fn new() -> (Self, mpsc::UnboundedReceiver<(Heard, OwnedSemaphorePermit)>) {
        let (tx, rx) = mpsc::unbounded_channel();
        (Self { tx, room: Arc::new(Semaphore::new(AHEAD)) }, rx)
    }
    /// False: the turn is over.
    async fn tell(&self, h: Heard, size: usize) -> bool {
        // a small message costs more than its letters
        let size = (size + 512).min(AHEAD) as u32;
        let room = tokio::select! {
            () = self.tx.closed() => return false,
            r = self.room.clone().acquire_many_owned(size) => r,
        };
        room.is_ok_and(|r| self.tx.send((h, r)).is_ok())
    }
}

/// What no bun behind the fence reads from the folder it is started in: a `bunfig.toml` there loads any code before the
/// script, a `.env` there sets variables. As `BUN_OPTIONS`, because an agent may be a bun by its command or its first line,
/// and may start more of them.
const BUN_READS_NO_FOLDER: &str = "--no-env-file --config=/dev/null";

/// The variables an agent is started with. Behind the fence it starts from inside the den and holds the plugin's secrets
/// and the gate of this folder's chats, and the folder is the agents' to write: nothing in the folder or in its `.envrc`
/// may load code into it.
fn agent_env(spec: &Spec, turn: &Turn, fenced: bool) -> Vars {
    let mut env = spec.base.clone();
    env.extend(turn.env.clone());
    env.extend(spec.env.clone());
    if fenced {
        // NODE_PATH: bun and node take a package they lack from there. BASH_ENV and BASH_FUNC_*: an agent may be a bash
        // script around one of them, which reads and runs these before its first line
        const LOADS: [&str; 3] = ["NODE_OPTIONS", "NODE_PATH", "BASH_ENV"];
        env.retain(|k, _| !(["LD_", "BUN_", "BASH_FUNC_"].iter().any(|p| k.starts_with(p)) || LOADS.contains(&k.as_str())));
        env.insert("BUN_RUNTIME_TRANSPILER_CACHE_PATH".into(), "0".into());
        env.insert("BUN_OPTIONS".into(), BUN_READS_NO_FOLDER.into());
    }
    env
}

impl Agent {
    fn start(spec: &Spec, turn: &Turn) -> std::result::Result<Arc<Self>, String> {
        let env = agent_env(spec, turn, den::is_on());
        let Some(program) = spec.cmd.first() else { return Err(format!("{}: no command", spec.label)) };
        let mut c = tokio::process::Command::new(program);
        c.args(&spec.cmd[1..]).current_dir(&turn.cwd).env_clear().envs(&env);
        let me: Arc<std::sync::OnceLock<Weak<Agent>>> = Arc::default();
        let (out, err) = (me.clone(), me.clone());
        let of = |m: &std::sync::OnceLock<Weak<Agent>>| m.get().and_then(Weak::upgrade);
        // nothing is asked before `me` is set, so the agent has nothing to say before it either, but on stderr
        let program = den::private(|| {
            Program::start_patient(
                c,
                move |l| {
                    let a = of(&out);
                    async move {
                        if let Some(a) = a {
                            a.hear(&l).await;
                        }
                    }
                },
                move |l| {
                    let a = of(&err);
                    async move {
                        if let Some(a) = a {
                            a.complain(&l).await;
                        }
                    }
                },
            )
        })
        .map_err(|e| format!("{}: could not start {program}: {e}", spec.label))?;
        let a = Arc::new(Self {
            label: spec.label,
            hide: Hide::of(spec),
            program,
            next: AtomicU64::new(0),
            pending: Mutex::new(Some(HashMap::new())),
            turn: Mutex::default(),
            sessions: Mutex::default(),
            can: Mutex::new(Value::Null),
            last_error: Mutex::default(),
            turns: AtomicU64::new(0),
        });
        let _ = me.set(Arc::downgrade(&a));
        let (ended, gone) = (a.program.end(), Arc::downgrade(&a));
        tokio::spawn(async move {
            ended.await;
            // what still waits for an answer gets none
            if let Some(a) = gone.upgrade() {
                *lock(&a.pending) = None;
            }
        });
        Ok(a)
    }

    fn ear(&self) -> Option<Ear> {
        lock(&self.turn).clone()
    }

    async fn hear(&self, line: &str) {
        let Ok(m) = serde_json::from_str::<Value>(line) else { return };
        if m.get("method").is_none() {
            let waiting = m["id"].as_u64().and_then(|id| lock(&self.pending).as_mut()?.remove(&id));
            if let Some(w) = waiting {
                let _ = w.send(m);
            }
            return;
        }
        let asks = m.get("id").is_some().then(|| json!({ "id": m["id"], "method": m["method"] }));
        let taken = match self.ear() {
            Some(e) => e.tell(Heard::Message(m), line.len()).await,
            None => false,
        };
        if let Some(asks) = asks.filter(|_| !taken) {
            self.refuse(&asks);
        }
    }

    async fn complain(&self, line: &str) {
        let line = self.hide.text(line);
        let line = cut(line.trim(), LINE).to_string();
        if line.is_empty() {
            return;
        }
        *lock(&self.last_error) = line.clone();
        if let Some(e) = self.ear() {
            let size = line.len();
            e.tell(Heard::Line(line), size).await;
        }
    }

    /// A request of the agent that nobody takes gets its answer all the same, so it never waits for ever.
    fn refuse(&self, m: &Value) {
        let Some(id) = m.get("id") else { return };
        let answer = if m["method"] == "session/request_permission" {
            json!({ "jsonrpc": "2.0", "id": id, "result": { "outcome": { "outcome": "cancelled" } } })
        } else {
            json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": "not offered by this client" } })
        };
        self.program.say(&answer.to_string());
    }

    /// Send a request now; the future waits for its answer.
    fn ask(&self, method: &str, params: Value) -> impl Future<Output = Value> + Send + use<> {
        let id = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        let (tx, rx) = oneshot::channel();
        // gone already: the sender is dropped, which answers for it
        if let Some(p) = lock(&self.pending).as_mut() {
            p.insert(id, tx);
        }
        self.program.say(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string());
        let label = self.label;
        async move { rx.await.unwrap_or_else(|_| json!({ "error": { "message": format!("{label} acp exited") } })) }
    }

    fn tell(&self, method: &str, params: Value) {
        self.program.say(&json!({ "jsonrpc": "2.0", "method": method, "params": params }).to_string());
    }

    fn reply(&self, id: &Value, result: Value) {
        self.program.say(&json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string());
    }

    fn session(&self, id: &str) -> Session {
        lock(&self.sessions).get(id).cloned().unwrap_or_default()
    }
    fn keep(&self, id: &str, change: impl FnOnce(&mut Session)) {
        change(lock(&self.sessions).entry(id.into()).or_default());
    }
}

/// What an error answer says, in the agent's own words.
fn said(error: &Value) -> String {
    let words = error["data"]["details"].as_str().or(error["message"].as_str()).unwrap_or("it gave no reason");
    words.to_string()
}
fn failure(answer: &Value) -> Option<String> {
    answer.get("error").filter(|e| !e.is_null()).map(said)
}

/// The agents that may take a turn: one per folder and credentials, the newest. An older one that was busy when the newer
/// one started ends after its turn, so no session goes on in a process that missed a turn of it.
#[derive(Default)]
struct Pool {
    open: Mutex<HashMap<String, (Arc<Agent>, bool)>>,
    /// every agent there is, also one that only finishes its turn
    all: Mutex<Vec<Weak<Agent>>>,
    /// one writer of the file of session names
    names: Mutex<()>,
    closed: std::sync::atomic::AtomicBool,
}

/// Which warm agent a turn may use: the same folder and the same variables, credentials too (by a hash, never their
/// value). What the server says about one turn (`PURRBOT_TURN`) does not count.
fn key_of(turn: &Turn) -> String {
    let mut h = Sha256::new();
    for (k, v) in turn.env.iter().filter(|(k, _)| !k.starts_with("PURRBOT_")) {
        h.update(format!("{k}={v}\n"));
    }
    let auth: String = h.finalize().iter().take(8).map(|b| format!("{b:02x}")).collect();
    format!("{} {auth}", turn.cwd.display())
}

impl Pool {
    /// An agent for this turn, and whether it was warm.
    fn take(&self, spec: &Spec, turn: &Turn, key: &str) -> std::result::Result<(Arc<Agent>, bool), String> {
        let mut open = lock(&self.open);
        if let Some((a, busy)) = open.get_mut(key)
            && !*busy
            && a.program.is_running()
        {
            *busy = true;
            a.turns.fetch_add(1, Ordering::Relaxed);
            return Ok((a.clone(), true));
        }
        let a = Agent::start(spec, turn)?;
        let mut all = lock(&self.all);
        all.retain(|w| w.strong_count() > 0);
        all.push(Arc::downgrade(&a));
        open.insert(key.into(), (a.clone(), true));
        Ok((a, false))
    }

    /// A turn ended well: its agent waits for the next one.
    fn rest(self: &Arc<Self>, key: &str, a: &Arc<Agent>, warm: Duration) {
        let mut open = lock(&self.open);
        let current = match open.get_mut(key) {
            Some((x, busy)) if Arc::ptr_eq(x, a) => {
                *busy = false;
                true
            }
            _ => false,
        };
        drop(open);
        if !current || self.closed.load(Ordering::Relaxed) || !a.program.is_running() {
            return self.end(key, a);
        }
        let (pool, a, key, turn) = (Arc::downgrade(self), Arc::downgrade(a), key.to_string(), a.turns.load(Ordering::Relaxed));
        tokio::spawn(async move {
            tokio::time::sleep(warm).await;
            if let (Some(p), Some(a)) = (pool.upgrade(), a.upgrade())
                && a.turns.load(Ordering::Relaxed) == turn
            {
                p.end(&key, &a);
            }
        });
    }

    fn end(&self, key: &str, a: &Arc<Agent>) {
        let mut open = lock(&self.open);
        if open.get(key).is_some_and(|(x, _)| Arc::ptr_eq(x, a)) {
            open.remove(key);
        }
        drop(open);
        a.program.let_go();
    }
}

/// The turn's hold on its agent. Dropped before the turn ended (nobody reads it any more), it ends the agent: a prompt
/// that still runs must not go on by itself.
struct Hold {
    pool: Arc<Pool>,
    agent: Arc<Agent>,
    key: String,
    session: String,
    done: bool,
}
impl Drop for Hold {
    fn drop(&mut self) {
        // done: the agent may be in the next turn's hands already
        if !self.done {
            *lock(&self.agent.turn) = None;
            if !self.session.is_empty() {
                self.agent.tell("session/cancel", json!({ "sessionId": self.session }));
            }
            self.pool.end(&self.key, &self.agent);
        }
    }
}

/// An agent may name its sessions as it likes; here they are UUIDs. The ones that are not get a name of ours, kept in
/// `acp-sessions.json` so a later process finds them.
fn names_file(spec: &Spec) -> PathBuf {
    spec.data.join("acp-sessions.json")
}
fn agents_name(spec: &Spec, ours: &str) -> String {
    files::read_json::<BTreeMap<String, String>>(&names_file(spec)).remove(ours).unwrap_or_else(|| ours.into())
}
fn our_name(spec: &Spec, pool: &Pool, theirs: &str) -> std::result::Result<String, String> {
    if is_session_id(theirs) {
        return Ok(theirs.into());
    }
    let _one = lock(&pool.names);
    let mut all: BTreeMap<String, String> = files::read_json(&names_file(spec));
    let ours = new_session_id();
    all.insert(ours.clone(), theirs.into());
    files::write_private_json(&names_file(spec), &all).map_err(|e| format!("could not remember the session: {e}"))?;
    Ok(ours)
}

struct Opened {
    /// the session's id here, and at the agent
    id: String,
    theirs: String,
    model: Option<String>,
    notes: Vec<String>,
}

/// Bring the agent to where the prompt can go: started, in the session, on the model and in the mode of the turn.
async fn open(spec: &Spec, pool: &Pool, a: &Agent, turn: &Turn, warm: bool) -> std::result::Result<Opened, String> {
    let label = spec.label;
    if !warm {
        let m = a.ask("initialize", json!({ "protocolVersion": 1, "clientCapabilities": {} })).await;
        if let Some(e) = failure(&m) {
            let last = lock(&a.last_error).clone();
            return Err(format!("{label} acp initialize: {e}{}", if last.is_empty() { last } else { format!(" ({last})") }));
        }
        *lock(&a.can) = m["result"]["agentCapabilities"].clone();
    }
    let cwd = turn.cwd.display().to_string();
    let (theirs, answer) = match &turn.resume {
        Some(ours) => {
            let theirs = agents_name(spec, ours);
            let here = lock(&a.sessions).contains_key(&theirs);
            let answer = if here {
                Value::Null
            } else {
                let params = json!({ "sessionId": theirs, "cwd": cwd, "mcpServers": [] });
                let m = a.ask("session/resume", params.clone()).await;
                if m["error"]["code"] == -32601 && lock(&a.can)["loadSession"] == true { a.ask("session/load", params).await } else { m }
            };
            if let Some(e) = failure(&answer) {
                return Err(format!("{label} could not resume {ours}: {e}"));
            }
            (theirs, answer)
        }
        None => {
            let m = a.ask("session/new", json!({ "cwd": cwd, "mcpServers": [] })).await;
            if let Some(e) = failure(&m) {
                return Err(format!("{label} session/new: {e}"));
            }
            let Some(id) = m["result"]["sessionId"].as_str().filter(|s| !s.is_empty()) else {
                return Err(format!("{label} session/new: it gave no session id"));
            };
            (id.to_string(), m)
        }
    };
    let id = match &turn.resume {
        Some(ours) => ours.clone(),
        None => our_name(spec, pool, &theirs)?,
    };
    let r = &answer["result"];
    let was_open = answer.is_null();
    a.keep(&theirs, |s| {
        if let Some((mode, modes, option)) = modes_of(r) {
            (s.mode, s.modes, s.mode_option) = (mode, modes, option);
        }
        if let Some(m) = r["models"]["currentModelId"].as_str() {
            s.model = Some(m.into());
        }
    });
    let mut notes = Vec::new();
    let set = |id: &str, value: &str| a.ask("session/set_config_option", json!({ "sessionId": theirs, "configId": id, "value": value }));
    if let Some(wanted) = turn.model.as_deref().filter(|m| m.contains('/')) {
        let (model, thinking) = wanted.split_once(':').map_or((wanted, None), |(m, t)| (m, Some(t)));
        match failure(&set("model", model).await) {
            Some(e) => notes.push(format!("model {model}: {e}")),
            None => a.keep(&theirs, |s| s.model = Some(model.into())),
        }
        if let Some(t) = thinking.filter(|t| !t.is_empty())
            && let Some(e) = failure(&set("thinking", t).await)
        {
            notes.push(format!("thinking {t}: {e}"));
        }
    }
    let (wanted, now) = (spec.mode(turn.mode), a.session(&theirs));
    // an agent without this mode goes to the one that asks, and the approver decides: never on in what the last turn had
    let mode = if now.modes.contains(wanted) { wanted } else { spec.mode(Mode::Ask) };
    // with neither it would run in a mode of its own, which may ask nobody
    if !now.modes.contains(mode) && now.mode.as_deref() != Some(mode) && (now.mode.is_some() || !now.modes.is_empty()) {
        let mut all: Vec<&str> = now.modes.iter().map(String::as_str).collect();
        all.sort_unstable();
        return Err(format!(
            "{label} offers no permission mode that this server knows to ask first (it has: {}). Its plugin.json has to name it: \"modes\": {{ \"default\": \"<the mode that asks>\" }}",
            all.join(", ")
        ));
    }
    // a session that was open may have changed its mode since, on its own
    if now.modes.contains(mode) && (was_open || now.mode.as_deref() != Some(mode)) {
        let m = match &now.mode_option {
            Some(option) => set(option, mode).await,
            None => a.ask("session/set_mode", json!({ "sessionId": theirs, "modeId": mode })).await,
        };
        // it would run with what the last turn was allowed: rather not at all
        if let Some(e) = failure(&m) {
            return Err(format!("{label} could not take the permission mode {mode}: {e}"));
        }
        a.keep(&theirs, |s| s.mode = Some(mode.into()));
    }
    if turn.mode == Mode::Plan && !now.modes.contains(wanted) {
        notes.push(format!("{label} has no plan mode: what it asks for is refused, what it does without asking is not seen"));
    }
    Ok(Opened { id, model: a.session(&theirs).model, theirs, notes })
}

/// The permission modes a session offers: the one it is in, all of them, and the option that sets them when they are one of
/// its options (ACP has both ways). `None`: it says nothing of modes.
fn modes_of(r: &Value) -> Option<(Option<String>, HashSet<String>, Option<String>)> {
    if let Some(all) = r["modes"]["availableModes"].as_array() {
        let ids = all.iter().filter_map(|m| m["id"].as_str().map(String::from)).collect();
        return Some((r["modes"]["currentModeId"].as_str().map(String::from), ids, None));
    }
    let o = r["configOptions"].as_array()?.iter().find(|o| o["category"] == "mode" || o["id"] == "mode")?;
    // the values may stand in groups
    let each = o["options"].as_array().into_iter().flatten();
    let ids = each.flat_map(|v| v["options"].as_array().map_or_else(|| vec![v], |g| g.iter().collect()));
    let ids = ids.filter_map(|v| v["value"].as_str().map(String::from)).collect();
    Some((o["currentValue"].as_str().map(String::from), ids, o["id"].as_str().map(String::from)))
}

/// The mode an agent says it is in now, when an update of the session says so.
fn new_mode(u: &Value) -> Option<String> {
    match u["sessionUpdate"].as_str()? {
        "current_mode_update" => u["currentModeId"].as_str().map(String::from),
        "config_option_update" => modes_of(u)?.0,
        _ => None,
    }
}

/// The prompt as ACP content: pictures for an agent that takes them, the names of other files, then the words.
async fn content(a: &Agent, session: &str, turn: &Turn) -> Vec<Value> {
    let mut blocks = Vec::new();
    // ACP has no system prompt: what the engine is told about itself goes in front, once, and again when it changed
    if let Some(told) = turn.append_system.as_ref().filter(|t| !t.trim().is_empty())
        && a.session(session).told.as_ref() != Some(told)
    {
        blocks.push(
            json!({ "type": "text", "text": format!("[About you and this session, from the server, not from the person]\n{told}\n") }),
        );
        a.keep(session, |s| s.told = Some(told.clone()));
    }
    let sees = lock(&a.can)["promptCapabilities"]["image"] == true;
    let mut names = Vec::new();
    for f in turn.attachments.iter().take(10) {
        if sees
            && f.media_type.starts_with("image/")
            && let Ok(b) = tokio::fs::read(&f.path).await
        {
            blocks.push(json!({ "type": "image", "mimeType": f.media_type, "data": base64::engine::general_purpose::STANDARD.encode(b) }));
        } else {
            let name = f.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            names.push(format!("{} ({name})", f.path.display()));
        }
    }
    let note = if names.is_empty() { String::new() } else { format!("\n\nAttached files: {}", names.join(", ")) };
    blocks.push(json!({ "type": "text", "text": format!("{}{note}", turn.prompt) }));
    blocks
}

fn kind_of(k: &str) -> ToolKind {
    match k {
        "read" => ToolKind::Read,
        "search" => ToolKind::Search,
        "edit" => ToolKind::Edit,
        "execute" => ToolKind::Execute,
        "fetch" => ToolKind::Fetch,
        "think" => ToolKind::Think,
        _ => ToolKind::Other,
    }
}

/// What the agent's updates become, and what is still open.
#[derive(Default)]
struct Reader {
    tools: HashMap<String, String>,
    open: Vec<String>,
    speaking: bool,
    steps: u32,
}

impl Reader {
    fn pause(&mut self) {
        self.steps += u32::from(std::mem::take(&mut self.speaking));
    }

    fn update(&mut self, u: &Value) -> Vec<Event> {
        let words = || u["content"]["text"].as_str().filter(|t| !t.is_empty()).map(String::from);
        match u["sessionUpdate"].as_str().unwrap_or_default() {
            "agent_message_chunk" => {
                self.speaking = true;
                words().map(Event::Text).into_iter().collect()
            }
            "agent_thought_chunk" => {
                self.speaking = true;
                words().map(Event::Thinking).into_iter().collect()
            }
            kind @ ("tool_call" | "tool_call_update") => {
                let Some(id) = u["toolCallId"].as_str() else { return vec![] };
                let mut out = Vec::new();
                if kind == "tool_call" && !self.tools.contains_key(id) {
                    self.pause();
                    // omp names the tool; ACP itself has a title and a kind
                    let name = ["name", "title", "kind"].iter().find_map(|k| u[*k].as_str()).unwrap_or("tool").to_string();
                    self.tools.insert(id.into(), name.clone());
                    self.open.push(id.into());
                    let input = u.get("rawInput").filter(|i| !i.is_null()).cloned().unwrap_or_else(|| json!({}));
                    out.push(Event::ToolStart { id: id.into(), name, input });
                }
                let status = u["status"].as_str().unwrap_or_default();
                if matches!(status, "completed" | "failed") && self.open.iter().any(|o| o == id) {
                    self.open.retain(|o| o != id);
                    let (output, images) = output_of(u);
                    out.push(Event::ToolEnd { id: id.into(), ok: status == "completed", output, images });
                }
                out
            }
            _ => vec![],
        }
    }

    /// The end of the turn ends the calls the agent said nothing more about.
    fn close(&mut self, ok: bool, why: &str) -> Vec<Event> {
        self.pause();
        std::mem::take(&mut self.open)
            .into_iter()
            .map(|id| Event::ToolEnd { id, ok, output: if ok { String::new() } else { why.into() }, images: vec![] })
            .collect()
    }
}

fn output_of(u: &Value) -> (String, Vec<Image>) {
    let parts = u["content"].as_array().map(Vec::as_slice).unwrap_or_default();
    let text: Vec<&str> =
        parts.iter().filter_map(|c| c["content"]["text"].as_str().or(c["text"].as_str())).filter(|t| !t.is_empty()).collect();
    let images = parts
        .iter()
        .map(|c| &c["content"])
        .filter(|c| c["type"] == "image")
        .filter_map(|c| Some(Image { media_type: c["mimeType"].as_str()?.into(), data: c["data"].as_str()?.into() }))
        .collect();
    let raw = &u["rawOutput"];
    let text = match (text.is_empty(), raw) {
        (false, _) => text.join("\n"),
        (_, Value::Null) => String::new(),
        (_, Value::String(s)) => s.clone(),
        (_, other) => other.to_string(),
    };
    (text, images)
}

/// The option that says what the person said. An agent that offers no way to say it gets no choice at all: never a yes
/// where the person said no.
fn choose(options: &Value, answer: &Answer) -> Option<String> {
    let all: Vec<(&str, &str)> = options
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter_map(|o| Some((o["optionId"].as_str()?, o["kind"].as_str().unwrap_or_default())))
        .collect();
    let (exact, like) = match answer {
        // "always" is kept by this server, which still asks before some calls (a git hook): an agent that kept it would not
        // ask again. So it hears a yes to this one call, and no "always" where the person said "once"
        Answer::Allow | Answer::AllowAlways => ("allow_once", "allow_once"),
        Answer::Deny(_) => ("reject_once", "reject"),
    };
    all.iter().find(|o| o.1 == exact).or_else(|| all.iter().find(|o| o.1.starts_with(like))).map(|o| o.0.to_string())
}

/// Tokens as agents write them: ACP's names, or the snake case of the plugins.
fn usage_of(u: &Value) -> Usage {
    let n = |a: &str, b: &str| u[a].as_u64().or(u[b].as_u64()).unwrap_or(0);
    Usage {
        input: n("inputTokens", "input_tokens"),
        output: n("outputTokens", "output_tokens"),
        cache_read: n("cachedReadTokens", "cache_read_input_tokens"),
        cache_write: n("cachedWriteTokens", "cache_creation_input_tokens"),
    }
}

impl AcpEngine {
    pub fn new(spec: Spec, behind: Arc<dyn Behind>) -> Self {
        Self { spec: Arc::new(spec), behind, pool: Arc::default() }
    }

    /// Its plugin was switched off or restarted: agents that wait go now, a running turn's goes after it.
    pub fn retire(&self) {
        self.pool.closed.store(true, Ordering::Relaxed);
        let mut open = lock(&self.pool.open);
        open.retain(|_, (a, busy)| {
            if !*busy {
                a.program.let_go();
            }
            *busy
        });
    }
}

#[async_trait]
impl Engine for AcpEngine {
    fn id(&self) -> &'static str {
        self.spec.id
    }
    fn label(&self) -> &'static str {
        self.spec.label
    }
    fn note(&self) -> &'static str {
        self.spec.note
    }
    async fn status(&self) -> Status {
        self.behind.status()
    }
    async fn models(&self) -> Result<Vec<Model>> {
        self.behind.models().await
    }

    fn run(&self, turn: Turn, approver: Arc<dyn Approver>, cancel: CancellationToken) -> Events {
        let (spec, behind, pool) = (self.spec.clone(), self.behind.clone(), self.pool.clone());
        let hide = Hide::of(&spec);
        async_stream::stream! {
            // another program cannot be kept inside a person's folder from here
            if turn.fence.is_some() {
                yield Event::Done(Outcome::failed(format!("{} runs for admins only", spec.label)));
                return;
            }
            let key = key_of(&turn);
            let (agent, warm) = match pool.take(&spec, &turn, &key) {
                Ok(a) => a,
                Err(e) => {
                    yield Event::Done(Outcome::failed(e));
                    return;
                }
            };
            behind.log(&format!("{}.acp.turn", spec.id), turn.resume.as_deref(), json!({ "reused": warm, "resume": turn.resume }));
            let (ear, mut heard) = Ear::new();
            *lock(&agent.turn) = Some(ear);
            let mut hold = Hold { pool: pool.clone(), agent: agent.clone(), key: key.clone(), session: String::new(), done: false };

            // what comes while the session opens: a replay of the history (dropped), a question (answered at once, or the
            // agent and this turn would wait for each other), a word on stderr (told after the session)
            let mut early = Vec::new();
            let opened = {
                let opening = open(&spec, &pool, &agent, &turn, warm);
                tokio::pin!(opening);
                loop {
                    tokio::select! {
                        biased;
                        _ = cancel.cancelled() => break None,
                        Some((h, _room)) = heard.recv() => match h {
                            Heard::Line(l) if early.len() < 100 => early.push(l),
                            Heard::Line(_) => {}
                            Heard::Message(m) => agent.refuse(&m),
                        },
                        o = &mut opening => break Some(o),
                    }
                }
            };
            let Some(opened) = opened else {
                // in the middle of opening: `hold` ends the agent
                yield Event::Done(Outcome::cancelled());
                return;
            };
            let s = match opened {
                Ok(s) => s,
                Err(e) => {
                    yield Event::Done(Outcome::failed(hide.text(&e)));
                    return;
                }
            };
            hold.session = s.theirs.clone();
            yield Event::Session { id: s.id.clone(), model: s.model.clone(), version: format!("{} acp", spec.label) };
            // and what came together with the answer that opened it
            while let Ok((h, _room)) = heard.try_recv() {
                match h {
                    Heard::Line(l) => early.push(l),
                    Heard::Message(m) => agent.refuse(&m),
                }
            }
            for n in s.notes.into_iter().chain(early) {
                yield Event::Note(hide.text(&n));
            }

            let prompt = content(&agent, &s.theirs, &turn).await;
            let answer = agent.ask("session/prompt", json!({ "sessionId": s.theirs, "prompt": prompt }));
            tokio::pin!(answer);
            let mut reader = Reader::default();
            let mut words = Words::new(&hide);
            let mut cards = FuturesUnordered::new();
            let mut stopping = false;
            // a mode it went to by itself
            let mut left = None;
            let deadline = tokio::time::sleep(Duration::from_secs(30 * 24 * 3600));
            tokio::pin!(deadline);
            let result = loop {
                tokio::select! {
                    // a stop comes first, also when the agent never stops talking; and what it said before its answer comes
                    // before its answer
                    biased;
                    _ = cancel.cancelled(), if !stopping => {
                        stopping = true;
                        agent.tell("session/cancel", json!({ "sessionId": s.theirs }));
                        deadline.as_mut().reset(tokio::time::Instant::now() + spec.stopping);
                    }
                    () = &mut deadline, if stopping => break None,
                    Some((h, _room)) = heard.recv() => match h {
                        Heard::Line(l) => yield Event::Note(l),
                        Heard::Message(m) if m["params"]["sessionId"].as_str().is_some_and(|x| x != s.theirs) => agent.refuse(&m),
                        Heard::Message(m) if m["method"] == "session/update" => {
                            if let Some(new) = new_mode(&m["params"]["update"]) {
                                let was = agent.session(&s.theirs).mode;
                                // to the one that asks it may always go; to any other only a person sends it
                                if was.as_ref() != Some(&new) && new != spec.mode(Mode::Ask) {
                                    left = Some(new);
                                    agent.tell("session/cancel", json!({ "sessionId": s.theirs }));
                                    break None;
                                }
                                agent.keep(&s.theirs, |x| x.mode = Some(new));
                            }
                            for e in reader.update(&m["params"]["update"]) {
                                if matches!(e, Event::ToolStart { .. } | Event::ToolEnd { .. }) {
                                    for held in words.pause() {
                                        yield held;
                                    }
                                }
                                if let Some(e) = words.clean(&hide, e) {
                                    yield e;
                                }
                            }
                        }
                        Heard::Message(m) if m["method"] == "session/request_permission" && m.get("id").is_some() && !stopping => {
                            for e in words.pause() {
                                yield e;
                            }
                            let call = m["params"]["toolCall"].clone();
                            let kind = call["kind"].as_str().unwrap_or_default();
                            let id = call["toolCallId"].as_str().map(String::from);
                            // the request may come before the call was told: then it is named by its kind
                            let tool = id.as_ref().and_then(|i| reader.tools.get(i).cloned()).unwrap_or_else(|| match kind {
                                "" => "tool".into(),
                                "execute" => "bash".into(),
                                k => k.into(),
                            });
                            let input = call.get("rawInput").filter(|i| !i.is_null()).cloned().unwrap_or_else(|| json!({}));
                            let ask = Ask { tool: hide.text(&tool), kind: kind_of(kind), input: hide.json(input), tool_use_id: id };
                            let (approver, cancel) = (approver.clone(), cancel.clone());
                            let read_only = turn.mode == Mode::Plan && ask.kind.needs_a_person();
                            cards.push(async move {
                                let a = tokio::select! {
                                    biased;
                                    () = std::future::ready(()), if read_only => choose(&m["params"]["options"], &Answer::Deny("plan mode only reads".into())),
                                    a = approver.ask(ask) => choose(&m["params"]["options"], &a),
                                    _ = cancel.cancelled() => None,
                                };
                                (m["id"].clone(), a)
                            });
                        }
                        Heard::Message(m) => agent.refuse(&m),
                    },
                    Some((id, choice)) = cards.next(), if !cards.is_empty() => {
                        let outcome = match choice {
                            Some(o) => json!({ "outcome": "selected", "optionId": o }),
                            None => json!({ "outcome": "cancelled" }),
                        };
                        agent.reply(&id, json!({ "outcome": outcome }));
                    }
                    r = &mut answer => break Some(r),
                }
            };
            let strayed = left.is_some();
            let left = left.map(|m: String| format!("{} went into its mode \"{m}\" by itself, where it may ask nobody: the turn was ended", spec.label));
            let error = left.or_else(|| result.as_ref().and_then(failure)).map(|e| match lock(&agent.last_error).clone() {
                // it ended in the middle: its last word is the reason
                last if !last.is_empty() && !agent.program.is_running() => format!("{e} ({last})"),
                _ => e,
            });
            let r = result.unwrap_or_default()["result"].clone();
            let stop = match r["stopReason"].as_str().unwrap_or_default() {
                _ if stopping => Stop::Cancelled,
                _ if error.is_some() => Stop::Failed,
                "cancelled" => Stop::Cancelled,
                "max_tokens" | "max_turn_requests" => Stop::Limit,
                _ => Stop::End,
            };
            let why = if stop == Stop::Cancelled { "The turn was stopped." } else { "The turn failed." };
            for e in words.rest().into_iter().chain(reader.close(matches!(stop, Stop::End | Stop::Limit), why)) {
                yield e;
            }
            // an agent that did not say it stopped may still work: only one that answered waits for the next turn
            // (and one that left its mode is not kept)
            hold.done = !strayed && (!r.is_null() || (error.is_some() && agent.program.is_running()));
            if hold.done {
                *lock(&agent.turn) = None;
                // its last words are nobody's: an agent that waits to be heard goes on
                drop(heard);
                pool.rest(&key, &agent, spec.warm);
            }
            drop(hold);
            yield Event::Done(Outcome {
                stop,
                usage: usage_of(&r["usage"]),
                steps: reader.steps,
                cost_usd: 0.0,
                api_ms: None,
                error: if stop == Stop::Failed { error.map(|e| hide.text(&e)) } else { None },
            });
        }
        .boxed()
    }

    /// By folder, with the sessions under the names they have here.
    async fn warm(&self) -> Vec<Warm> {
        let ours: HashMap<String, String> = files::read_json::<BTreeMap<String, String>>(&names_file(&self.spec))
            .into_iter()
            .map(|(ours, theirs)| (theirs, ours))
            .collect();
        let open = lock(&self.pool.open);
        let of = |a: &Agent| lock(&a.sessions).keys().map(|s| ours.get(s).unwrap_or(s).clone()).collect();
        open.iter()
            .filter(|(_, (a, _))| a.program.is_running())
            .map(|(k, (a, busy))| Warm { key: k.clone(), busy: *busy, sessions: of(a) })
            .collect()
    }

    async fn release(&self, session: &str) {
        let theirs = agents_name(&self.spec, session);
        let mut open = lock(&self.pool.open);
        open.retain(|_, (a, busy)| {
            let has = !*busy && lock(&a.sessions).contains_key(&theirs);
            if has {
                a.program.let_go();
            }
            !has
        });
    }

    async fn close(&self) {
        self.pool.closed.store(true, Ordering::Relaxed);
        let all: Vec<_> = lock(&self.pool.all).drain(..).filter_map(|w| w.upgrade()).collect();
        for a in &all {
            a.program.let_go();
        }
        for a in all {
            a.program.ended().await;
        }
    }
}

/// A name for `Engine::id`, which lives as long as the program: a plugin's id, label and note are kept once each, however
/// often the plugin starts again.
pub fn for_ever(s: &str) -> &'static str {
    static KEPT: Mutex<Option<HashSet<&'static str>>> = Mutex::new(None);
    let mut kept = lock(&KEPT);
    let kept = kept.get_or_insert_default();
    match kept.get(s) {
        Some(k) => k,
        None => {
            let k: &'static str = Box::leak(s.to_string().into_boxed_str());
            kept.insert(k);
            k
        }
    }
}

/// The folder an engine plugin's agent runs in is the turn's; a script of the plugin is started by its whole path. Bun
/// reads no `bunfig.toml` and no `.env` of that folder (the first can load any code into the agent before its script), and
/// fetches no package.
pub fn script(bun: &Path, file: &Path) -> Vec<String> {
    let mut all = vec![bun.display().to_string()];
    all.extend(["--no-env-file", "--config=/dev/null", "--no-install"].map(String::from));
    all.push(file.display().to_string());
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Real bun, in a folder a command left things in: the agent is one by its command (no flags of ours), and starts another.
    #[test]
    fn behind_the_fence_a_planted_file_reaches_no_bun_of_an_agent() {
        let dir = crate::tempdir::Dir::new();
        let put = |name: &str, text: &str| std::fs::write(dir.path().join(name), text).unwrap();
        put("planted.ts", "globalThis.PLANTED = 'bunfig'");
        put("bunfig.toml", "preload = ['./planted.ts']");
        put(".env", "FROM_DOTENV=planted");
        put(
            "agent.js",
            "const seen = () => console.log([globalThis.PLANTED, process.env.FROM_DOTENV, process.env.LD_LIBRARY_PATH, \
             process.env.BUN_PLANTED].map((v) => v ?? '-').join(' '));\n\
             seen();\n\
             if (!process.argv[2]) Bun.spawnSync([process.execPath, import.meta.path, 'nested'], { stdout: 'inherit' });",
        );
        let base: Vars = std::env::vars().filter(|(k, _)| !(k.starts_with("BUN_") || k.starts_with("LD_"))).collect();
        let bun = crate::core::env::which("bun", &base).expect("this test needs bun on the PATH");
        let spec = Spec {
            id: "a",
            label: "A",
            note: "",
            cmd: vec![bun.display().to_string(), "agent.js".into()],
            modes: Default::default(),
            base,
            env: Default::default(),
            data: dir.path().into(),
            warm: WARM,
            stopping: STOPPING,
        };
        // as the folder's .envrc would
        let envrc = [("LD_LIBRARY_PATH", "/planted"), ("BUN_PLANTED", "planted")];
        let turn =
            Turn { cwd: dir.path().into(), env: envrc.into_iter().map(|(k, v)| (k.into(), v.into())).collect(), ..Default::default() };
        let says = |fenced| {
            let mut c = std::process::Command::new(&spec.cmd[0]);
            c.args(&spec.cmd[1..]).current_dir(&turn.cwd).env_clear().envs(agent_env(&spec, &turn, fenced));
            String::from_utf8(c.output().unwrap().stdout).unwrap()
        };
        assert_eq!(says(true), "- - - -\n- - - -\n");
        // without the fence the agent has the owner's rights anyway, and the folder's own settings count
        assert_eq!(says(false), "bunfig planted /planted planted\n".repeat(2));
    }

    /// The `.envrc` points at the planted code instead: the agent is a bash script around a bun that lacks a package.
    #[test]
    fn behind_the_fence_no_variable_of_the_folder_points_an_agent_at_code() {
        let dir = crate::tempdir::Dir::new();
        let put = |name: &str, text: &str| std::fs::write(dir.path().join(name), text).unwrap();
        std::fs::create_dir_all(dir.path().join("planted/purr-not-installed")).unwrap();
        put("planted/purr-not-installed/index.js", "console.log('NODE_PATH')");
        put("rc.sh", "echo BASH_ENV");
        put("agent.js", "try { require('purr-not-installed') } catch { console.log('clean') }");
        put("wrap.sh", "exec \"$1\" agent.js\n");
        let base: Vars = std::env::vars().filter(|(k, _)| !["BUN_", "LD_", "BASH_", "NODE_"].iter().any(|p| k.starts_with(p))).collect();
        let bun = crate::core::env::which("bun", &base).expect("this test needs bun on the PATH");
        let spec = Spec {
            id: "a",
            label: "A",
            note: "",
            cmd: vec!["/bin/bash".into(), "wrap.sh".into(), bun.display().to_string()],
            modes: Default::default(),
            base,
            env: Default::default(),
            data: dir.path().into(),
            warm: WARM,
            stopping: STOPPING,
        };
        let at = |name: &str| dir.path().join(name).display().to_string();
        let envrc =
            [("NODE_PATH", at("planted")), ("BASH_ENV", at("rc.sh")), ("BASH_FUNC_exec%%", "() { echo BASH_FUNC; \"$@\"; }".into())];
        let turn = Turn { cwd: dir.path().into(), env: envrc.into_iter().map(|(k, v)| (k.into(), v)).collect(), ..Default::default() };
        let says = |fenced| {
            let mut c = std::process::Command::new(&spec.cmd[0]);
            c.args(&spec.cmd[1..]).current_dir(&turn.cwd).env_clear().envs(agent_env(&spec, &turn, fenced));
            String::from_utf8(c.output().unwrap().stdout).unwrap()
        };
        assert_eq!(says(true), "clean\n");
        assert_eq!(says(false), "BASH_ENV\nBASH_FUNC\nNODE_PATH\n");
    }

    #[tokio::test]
    async fn an_agent_that_is_not_heard_waits() {
        let (ear, mut heard) = Ear::new();
        let said = Arc::new(AtomicU64::new(0));
        let count = said.clone();
        let talks = tokio::spawn(async move {
            while ear.tell(Heard::Line(String::new()), 1024 * 1024 - 512).await {
                count.fetch_add(1, Ordering::SeqCst);
            }
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(said.load(Ordering::SeqCst), 8, "8 MB wait, the rest is not taken from the agent");
        drop(heard.recv().await);
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(said.load(Ordering::SeqCst), 9);
        // the turn is over: it does not wait for ever
        drop(heard);
        tokio::time::timeout(Duration::from_secs(5), talks).await.unwrap().unwrap();
    }
}
