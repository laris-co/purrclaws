//! The plugin library: finds the plugins, runs the ones that are switched on, and talks to them in JSON lines. A plugin
//! is a folder with a plugin.json and a TypeScript program, so this is a place where a program really has to be started:
//! `bun <entry>`, one process per plugin (plugins/README.md, plugins/sdk.ts). Core knows no plugin by name.
//!
//! - **Where:** the server's own `plugins/` (the library that ships with it), then `plugins/` in the data folder;
//!   `PURRBOT_PLUGIN_DIRS` (a `:` list) replaces both.
//! - **On, off and settings:** config.json `"plugins": { "<id>": { "on": true, "settings": { … } } }`. A "pass" field
//!   holds the NAME of a `pass` entry; its value is read when the plugin starts and handed over in the plugin's
//!   environment, so no secret is ever written to config.json.
//! - **It ends when the server does:** its stdin closes, and plugins/sdk.ts goes on that, also after a `kill -9`.
//! - **What it is for** (`provides`): a service beside the server, a way to sign in, or an engine. An engine plugin names
//!   an ACP agent; while the plugin runs, [`crate::engines::acp`] is in the server's list of engines under its id.
//!
//! An engine plugin named like an engine this server has itself is no plugin here ([`crate::engines::is_built_in`]).
//! The library's own `thclaws` is one: thClaws runs inside this server, and the folder is there for the Bun server.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, OnceLock, RwLock, Weak};
use std::time::Duration;

use async_trait::async_trait;
use indexmap::IndexMap;
use purr_engine::{EngineError, Model, without_secrets};
use regex::Regex;
use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::oneshot;

use super::manifest::{self, FieldType, Manifest, PluginRole, Signin, SigninKind, cut, text};
use super::program::Program;
use crate::App;
use crate::core::bus::BusEvent;
use crate::core::debug::now_ms;
use crate::core::env::{self, Vars, read_pass, which};
use crate::core::{den, files};
use crate::engines::{self, acp};
use crate::http::{Fail, Who, pass};
use crate::workspaces::config::{self, PluginConfig};

const LOG_LINES: usize = 60;
/// How long a plugin has for an action or a call.
pub const ANSWER: Duration = Duration::from_secs(20);
/// What a plugin says when there is nothing to run it with.
pub const NO_BUN: &str = "bun is not on the PATH, and plugins are TypeScript programs that bun runs. Install it, then restart purrclaws: curl -fsSL https://bun.sh/install | bash";

/// A plugin folder that was found.
#[derive(Debug, Clone)]
pub struct Found {
    pub manifest: Manifest,
    pub dir: PathBuf,
    pub entry: PathBuf,
    /// it ships with the server
    pub library: bool,
}

/// What a plugin's process last said about itself.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Status {
    /// off | starting | on | error
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub facts: Option<Vec<Fact>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub copy: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actions: Option<Vec<String>>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Fact {
    pub label: String,
    pub value: String,
}

impl Status {
    fn of(state: &str) -> Self {
        Self { state: state.into(), ..Default::default() }
    }
    fn error(why: impl Into<String>) -> Self {
        Self { error: Some(why.into()), ..Self::of("error") }
    }
}

/// One plugin as the page and the CLI see it.
#[derive(Debug, Clone, Serialize)]
pub struct View {
    #[serde(flatten)]
    pub manifest: Manifest,
    pub dir: Option<PathBuf>,
    /// library | home | missing (on in config.json, but not found)
    pub from: &'static str,
    pub on: bool,
    pub settings: IndexMap<String, String>,
    pub status: Status,
    pub log: Vec<String>,
    /// when its process started, ms since epoch
    pub since: Option<u64>,
}

/// A button of the sign-in page: a redirect sign-in plugin that is on and ready.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SigninButton {
    pub id: String,
    pub label: String,
    pub provider: String,
}

/// A running plugin.
struct Run {
    id: String,
    signin: Option<Signin>,
    program: OnceLock<Program>,
    status: Mutex<Status>,
    log: Mutex<VecDeque<String>>,
    since: u64,
    /// the settings it was started with: it starts again when they change
    settings: IndexMap<String, String>,
    /// good while it runs
    _pass: Option<pass::Held>,
    secrets: Vec<String>,
    stopping: AtomicBool,
    /// what waits for an answer, by id; `None` once it ended
    pending: Mutex<Option<HashMap<u64, oneshot::Sender<Value>>>>,
    engine: OnceLock<Arc<acp::AcpEngine>>,
}

/// What a test sets differently.
struct Knobs {
    /// a plugin that ran this long before it ended starts again …
    steady: Duration,
    /// … after this pause
    pause: Duration,
}
impl Default for Knobs {
    fn default() -> Self {
        Self { steady: Duration::from_secs(60), pause: Duration::from_secs(3) }
    }
}

#[derive(Default)]
pub struct Plugins {
    runs: Mutex<HashMap<String, Arc<Run>>>,
    /// the last words of a plugin that ended
    after: Mutex<HashMap<String, (Status, Vec<String>)>>,
    /// when each was started again (ms), for the limit of 3 an hour
    restarts: Mutex<HashMap<String, Vec<u64>>>,
    /// the proxy sign-in providers that are on: asked on every request, so from memory
    proxies: RwLock<Vec<String>>,
    /// one pass at a time: a restart has stopped the old process before the new one starts
    pass: tokio::sync::Mutex<()>,
    warned: Arc<Mutex<HashSet<PathBuf>>>,
    seq: AtomicU64,
    knobs: RwLock<Knobs>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Plugins {
    /// The buttons of the sign-in page: redirect sign-in plugins that are on and say they are ready. A proxy sign-in has
    /// none: its proxy names the person on every request.
    pub fn signin_buttons(&self) -> Vec<SigninButton> {
        let mut v: Vec<SigninButton> = lock(&self.runs)
            .values()
            .filter(|r| lock(&r.status).state == "on")
            .filter_map(|r| {
                let s = r.signin.as_ref().filter(|s| s.kind == SigninKind::Redirect)?;
                Some(SigninButton { id: r.id.clone(), label: s.label.clone(), provider: s.provider.clone() })
            })
            .collect();
        v.sort_by(|a, b| a.id.cmp(&b.id));
        v
    }

    /// The proxy sign-in providers that are on (`tailnet`), from memory: asked on every request.
    pub fn proxy_providers(&self) -> Vec<String> {
        self.proxies.read().unwrap_or_else(|p| p.into_inner()).clone()
    }

    fn run(&self, id: &str) -> Option<Arc<Run>> {
        lock(&self.runs).get(id).cloned()
    }

    /// For tests: what counts as "ran for a while" before a crash, and the pause before the next start.
    pub fn set_pace(&self, steady: Duration, pause: Duration) {
        let mut k = self.knobs.write().unwrap_or_else(|p| p.into_inner());
        (k.steady, k.pause) = (steady, pause);
    }
}

// ── finding plugins ──────────────────────────────────────────────────────────────────────────────────────────────────

/// Every plugin folder, in the order of the page. The first one with an id wins. What is wrong with a folder is said once.
/// Reads the disk: on the async threads use [`look`].
pub fn discover(app: &App) -> Vec<Found> {
    find(&app.settings.plugin_dirs, &app.plugins.warned)
}

fn find(roots: &[PathBuf], warned: &Mutex<HashSet<PathBuf>>) -> Vec<Found> {
    let mut out: Vec<Found> = Vec::new();
    for (i, root) in roots.iter().enumerate() {
        let Ok(names) = std::fs::read_dir(root) else { continue };
        let mut dirs: Vec<PathBuf> = names.flatten().map(|e| e.path()).filter(|d| d.join("plugin.json").is_file()).collect();
        dirs.sort();
        for dir in dirs {
            match look_at(&dir, i == 0, &out) {
                Ok(f) => out.extend(f),
                Err(why) => {
                    if lock(warned).insert(dir.clone()) {
                        eprintln!("plugin {}: {why}", dir.display());
                    }
                }
            }
        }
    }
    out
}

fn look_at(dir: &std::path::Path, library: bool, have: &[Found]) -> Result<Option<Found>, String> {
    let raw = std::fs::read(dir.join("plugin.json")).map_err(|e| e.to_string())?;
    let m = manifest::read(dir, &serde_json::from_slice(&raw).map_err(|e| format!("plugin.json is not JSON: {e}"))?)?;
    let entry = dir.join(&m.entry);
    if !entry.exists() || have.iter().any(|x| x.manifest.id == m.id) {
        return Ok(None);
    }
    if m.engine.is_some() && engines::is_built_in(&m.id) {
        // the one that ships is for the Bun server; one somebody made has to be told
        return if library { Ok(None) } else { Err(format!("the engine {} is built in: give this plugin another id", m.id)) };
    }
    // one plugin per proxy provider, so switching it off closes that way and nothing else keeps it open
    if let Some(s) = m.signin.as_ref().filter(|s| s.kind == SigninKind::Proxy)
        && let Some(twin) = have.iter().find(|x| x.manifest.signin.as_ref().is_some_and(|t| t.kind == s.kind && t.provider == s.provider))
    {
        return Err(format!("the {} sign-in is {} already: one plugin per proxy provider", s.provider, twin.manifest.id));
    }
    Ok(Some(Found { manifest: m, dir: dir.into(), entry, library }))
}

/// On: what config.json says, else plugin.json's `defaultOn`, and that only for a plugin that ships with the server (a
/// folder somebody dropped in never starts itself).
pub fn is_on(p: &Found, c: Option<&PluginConfig>) -> bool {
    c.and_then(|c| c.on).unwrap_or(p.library && p.manifest.default_on == Some(true))
}

/// Only the settings plugin.json declares, in its order.
fn pick(m: &Manifest, c: Option<&PluginConfig>) -> IndexMap<String, String> {
    let given = c.and_then(|c| c.settings.as_ref());
    m.fields.iter().filter_map(|f| Some((f.key.clone(), given?.get(&f.key).filter(|v| !v.is_empty())?.clone()))).collect()
}

/// The plugins that were found, and the switches and settings of config.json.
type Seen = (Vec<Found>, IndexMap<String, PluginConfig>);

/// The folders and the switches as they are now. Reads the disk, so not on the async threads. `None`: it could not look,
/// which is not the same as "there are none".
async fn try_look(app: &App) -> Option<Seen> {
    let (roots, warned, file) = (app.settings.plugin_dirs.clone(), app.plugins.warned.clone(), config::file(app));
    let both = move || (find(&roots, &warned), files::read_json::<config::Config>(&file).plugins.unwrap_or_default());
    tokio::task::spawn_blocking(both).await.ok()
}
async fn look(app: &App) -> Seen {
    try_look(app).await.unwrap_or_default()
}

/// The plugin with this id, on or off.
pub async fn plugin(app: &App, id: &str) -> Option<Found> {
    look(app).await.0.into_iter().find(|p| p.manifest.id == id)
}

fn proxies_of(found: &[Found], cfg: &IndexMap<String, PluginConfig>) -> Vec<String> {
    found
        .iter()
        .filter(|p| is_on(p, cfg.get(&p.manifest.id)))
        .filter_map(|p| p.manifest.signin.as_ref().filter(|s| s.kind == SigninKind::Proxy))
        .map(|s| s.provider.clone())
        .collect()
}

/// What has to be known before the first request: which proxy may name a person.
pub fn install(app: &App) {
    let on = proxies_of(&discover(app), &config::read(app).plugins.unwrap_or_default());
    *app.plugins.proxies.write().unwrap_or_else(|p| p.into_inner()) = on;
}

// ── running them ─────────────────────────────────────────────────────────────────────────────────────────────────────

/// Make the running plugins match config.json: start, stop, or start again the ones whose settings changed. It goes to
/// its end also when the caller does not wait for it (a request that was cut off).
pub async fn apply(app: &Arc<App>) {
    let app = app.clone();
    let _ = tokio::spawn(async move {
        let _one = app.plugins.pass.lock().await;
        apply_now(&app).await;
    })
    .await;
}

async fn apply_now(app: &Arc<App>) {
    let Some((found, cfg)) = try_look(app).await else { return };
    let me = &app.plugins;
    *me.proxies.write().unwrap_or_else(|p| p.into_inner()) = proxies_of(&found, &cfg);
    for p in &found {
        if app.closing.is_cancelled() {
            return;
        }
        let id = &p.manifest.id;
        let c = cfg.get(id);
        let (want, settings) = (is_on(p, c), pick(&p.manifest, c));
        if let Some(run) = me.run(id)
            && (!want || run.settings != settings)
        {
            stop(app, &run).await;
        }
        if want && me.run(id).is_none() {
            start(app, p, settings).await;
        }
        if !want
            && me.run(id).is_none()
            && let Some((s, _)) = lock(&me.after).get_mut(id)
            && s.state == "error"
        {
            *s = Status::of("off");
        }
    }
    let gone: Vec<Arc<Run>> = lock(&me.runs).values().filter(|r| !found.iter().any(|p| p.manifest.id == r.id)).cloned().collect();
    for run in gone {
        stop(app, &run).await;
    }
}

async fn start(app: &Arc<App>, p: &Found, settings: IndexMap<String, String>) {
    let (m, me) = (&p.manifest, &app.plugins);
    let refuse = |why: String| {
        lock(&me.after).insert(m.id.clone(), (Status::error(why), vec![]));
        app.bus.emit(BusEvent::Plugins);
    };
    // no model key: a plugin that needs one names it in a "pass" field
    let mut env = env::clean(app);
    env.retain(|k, _| !k.starts_with("PURRBOT_SECRET_"));
    // it writes there itself, so that folder is not behind the fence
    let data = app.settings.open("plugin-data").join(&m.id);
    // the plugin runs in its own folder: a path from here has to be a whole one
    let data = std::path::absolute(&data).unwrap_or(data);
    // its own three and its secrets: what an engine's agent gets on top of a turn's variables too
    let mut own = Vars::from([
        ("PURRBOT_PLUGIN_ID".into(), m.id.clone()),
        ("PURRBOT_PLUGIN_DATA".into(), data.display().to_string()),
        ("PURRBOT_PLUGIN_SETTINGS".into(), serde_json::to_string(&settings).unwrap_or_else(|_| "{}".into())),
    ]);
    let mut secrets = Vec::new();
    for f in m.fields.iter().filter(|f| f.kind == FieldType::Pass) {
        let Some(name) = settings.get(&f.key) else { continue };
        // it may wait a minute for a passphrase: a server that is told to stop does not
        let value = tokio::select! {
            v = read_pass(app, name) => v,
            () = app.closing.cancelled() => return,
        };
        match value {
            Ok(v) => {
                own.insert(format!("PURRBOT_SECRET_{}", f.key.to_uppercase()), v.expose().into());
                secrets.push(v.expose().to_string());
            }
            Err(e) => return refuse(format!("{}: {}", f.label, e.message)),
        }
    }
    let Some(bun) = which("bun", &env) else { return refuse(NO_BUN.into()) };
    if let Err(e) = tokio::fs::create_dir_all(&data).await {
        return refuse(format!("could not make {}: {e}", data.display()));
    }
    let host = [
        ("PURRBOT_URL".to_string(), app.own_url()),
        ("PURRBOT_PORT".into(), app.port().to_string()),
        ("PURRBOT_MACHINE".into(), app.settings.machine.clone()),
    ];
    env.extend(host);
    // the one thing it may ask this server by itself (`ctx.api`)
    let pass = pass::issue(app, pass::Kind::Plugin, || pass::Bearer { name: m.id.clone(), ..Default::default() });
    env.extend(pass.iter().map(|p| (pass::VAR.to_string(), p.token().to_string())));
    env.extend(own.clone());

    let run = Arc::new(Run {
        id: m.id.clone(),
        signin: m.signin.clone(),
        program: OnceLock::new(),
        status: Mutex::new(Status::of("starting")),
        log: Mutex::default(),
        since: now_ms(),
        settings,
        secrets,
        _pass: pass,
        stopping: AtomicBool::new(false),
        pending: Mutex::new(Some(HashMap::new())),
        engine: OnceLock::new(),
    });
    let mut c = tokio::process::Command::new(&bun);
    // behind the fence: a package that is not beside it would be fetched into, or taken from, the cache in the home, which
    // the agents write, and run in a program that holds the plugin's secrets
    if den::is_on() {
        c.arg("--no-install");
    }
    c.arg(&p.entry).current_dir(&p.dir).env_clear().envs(&env);
    let (a1, r1, a2, r2) = (Arc::downgrade(app), Arc::downgrade(&run), Arc::downgrade(app), Arc::downgrade(&run));
    let both = |a: &Weak<App>, r: &Weak<Run>| Some((a.upgrade()?, r.upgrade()?));
    let started = den::private(|| {
        Program::start(
            c,
            move |l| {
                if let Some((app, run)) = both(&a1, &r1) {
                    heard(&app, &run, &l);
                }
            },
            move |l| {
                if let Some((app, run)) = both(&a2, &r2) {
                    note(&app, &run, &l);
                }
            },
        )
    });
    let program = match started {
        Ok(p) => p,
        Err(e) => return refuse(format!("could not start {}: {e}", bun.display())),
    };
    let end = program.end();
    let _ = run.program.set(program);
    lock(&me.runs).insert(m.id.clone(), run.clone());
    lock(&me.after).remove(&m.id);
    if let Some(e) = &m.engine {
        let cmd = match (&e.script, &e.command) {
            (Some(s), _) => acp::script(&bun, &p.dir.join(s)),
            (_, c) => c.clone().unwrap_or_default(),
        };
        let warm = app.env.var("PURRBOT_WARM_MS").and_then(|v| v.parse().ok()).filter(|n| *n > 0).map_or(acp::WARM, Duration::from_millis);
        let spec = acp::Spec {
            id: acp::for_ever(&m.id),
            label: acp::for_ever(&e.label),
            note: acp::for_ever(e.note.as_deref().unwrap_or_default()),
            cmd,
            modes: e.modes.clone(),
            base: env::clean(app),
            env: own,
            data,
            warm,
            stopping: acp::STOPPING,
        };
        let engine = Arc::new(acp::AcpEngine::new(spec, Arc::new(Behind { app: Arc::downgrade(app), run: Arc::downgrade(&run) })));
        let _ = run.engine.set(engine.clone());
        app.engines.add(engine);
    }
    app.bus.emit(BusEvent::Plugins);
    let (app, p) = (Arc::downgrade(app), p.clone());
    tokio::spawn(async move {
        let code = end.await;
        if let Some(app) = app.upgrade() {
            ended(&app, &p, &run, code);
        }
    });
}

/// It ended: told to, or by itself.
fn ended(app: &Arc<App>, p: &Found, run: &Arc<Run>, code: i32) {
    let me = &app.plugins;
    let id = &run.id;
    if let Some(e) = run.engine.get() {
        // before the run is out of the list, so the next one's engine is never the one taken away
        app.engines.remove(id);
        e.retire();
    }
    // what waits gets no answer: `ask` says why
    *lock(&run.pending) = None;
    let log: Vec<String> = lock(&run.log).iter().cloned().collect();
    let was = lock(&run.status).clone();
    let told = run.stopping.load(Ordering::Relaxed);
    let last = if told {
        Status::of("off")
    } else {
        let why = was.error.clone().filter(|_| was.state == "error").unwrap_or_else(|| {
            let last = log.last().map(|l| format!(": {l}")).unwrap_or_default();
            format!("stopped (exit {code}){last}")
        });
        Status { state: "error".into(), error: Some(why), actions: Some(vec![]), ..was }
    };
    lock(&me.after).insert(id.clone(), (last, log));
    lock(&me.runs).retain(|_, r| !Arc::ptr_eq(r, run));
    app.bus.emit(BusEvent::Plugins);
    if told {
        return;
    }
    let (steady, pause) = {
        let k = me.knobs.read().unwrap_or_else(|p| p.into_inner());
        (k.steady, k.pause)
    };
    let now = now_ms();
    let mut restarts = lock(&me.restarts);
    let recent = restarts.entry(id.clone()).or_default();
    if again(now, run.since, recent, steady) {
        app.log.add("plugin.restart", None, json!({ "plugin": p.manifest.id, "code": code, "time": recent.len() }));
        let app = Arc::downgrade(app);
        tokio::spawn(async move {
            tokio::time::sleep(pause).await;
            if let Some(app) = app.upgrade() {
                apply(&app).await;
            }
        });
    }
}

/// Up for a minute or more, then gone (a crash at 3 am): once more, at most 3 times an hour. One that dies as it starts (a
/// wrong setting) stays off with its error, so it cannot loop.
fn again(now: u64, since: u64, recent: &mut Vec<u64>, steady: Duration) -> bool {
    recent.retain(|t| now.saturating_sub(*t) < 3_600_000);
    let yes = now.saturating_sub(since) >= steady.as_millis() as u64 && recent.len() < 3;
    if yes {
        recent.push(now);
    }
    yes
}

/// Tell it to stop and wait until it did: 3 seconds, then SIGTERM, 3 more, then SIGKILL.
async fn stop(app: &Arc<App>, run: &Arc<Run>) {
    run.stopping.store(true, Ordering::Relaxed);
    let Some(p) = run.program.get() else { return };
    p.say(r#"{"type":"stop"}"#);
    p.let_go();
    p.ended().await;
    // `ended` runs in a task of its own: wait until the run is out of the list
    while app.plugins.run(&run.id).is_some_and(|r| Arc::ptr_eq(&r, run)) {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// The server goes down on purpose: let every plugin stop cleanly. Nothing starts after this.
pub async fn stop_all(app: &Arc<App>) {
    app.closing.cancel();
    let _one = app.plugins.pass.lock().await;
    let runs: Vec<Arc<Run>> = lock(&app.plugins.runs).values().cloned().collect();
    futures::future::join_all(runs.iter().map(|r| stop(app, r))).await;
}

// ── what they say ────────────────────────────────────────────────────────────────────────────────────────────────────

/// What a plugin says, without its own secrets. Before it is cut to size: half a secret is not found any more.
fn hide(t: &str, secrets: &[String]) -> String {
    without_secrets(t, &secrets.iter().map(String::as_str).collect::<Vec<_>>())
}
/// A text of its answer or status, for a person to read.
fn say(v: &Value, max: usize, secrets: &[String]) -> Option<String> {
    text(&Value::String(hide(v.as_str()?, secrets)), max)
}

/// One line for a plugin's log: colour codes out, anything shaped like a token cut, the plugin's own secrets too, short.
fn clean(line: &str, secrets: &[String]) -> String {
    static COLOUR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\x1b\[[0-9;]*[A-Za-z]").expect("a fixed pattern"));
    static TOKEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"eyJ[A-Za-z0-9_-]{20,}").expect("a fixed pattern"));
    let l = COLOUR.replace_all(line, "");
    let l = TOKEN.replace_all(&l, "<token>");
    cut(hide(&l, secrets).trim(), 400).to_string()
}

fn note(app: &App, run: &Run, line: &str) {
    let l = clean(line, &run.secrets);
    if l.is_empty() {
        return;
    }
    {
        let mut log = lock(&run.log);
        log.push_back(l);
        while log.len() > LOG_LINES {
            log.pop_front();
        }
    }
    app.bus.emit(BusEvent::Plugins);
}

/// One line of its stdout: a message of the protocol, or anything else it printed.
fn heard(app: &App, run: &Run, line: &str) {
    let m = serde_json::from_str::<Value>(line).ok().filter(|v| v["type"].is_string());
    let Some(m) = m else { return note(app, run, line) };
    match m["type"].as_str().unwrap_or_default() {
        "status" => {
            *lock(&run.status) = status_of(&m, &run.secrets);
            app.bus.emit(BusEvent::Plugins);
        }
        "log" => match &m["line"] {
            Value::Null => {}
            Value::String(s) => note(app, run, s),
            other => note(app, run, &other.to_string()),
        },
        "result" => {
            let waiting = m["id"].as_u64().and_then(|id| lock(&run.pending).as_mut()?.remove(&id));
            if let Some(w) = waiting {
                let _ = w.send(m);
            }
        }
        _ => {}
    }
}

fn status_of(m: &Value, secrets: &[String]) -> Status {
    let say = |v: &Value, max| say(v, max, secrets);
    let facts = m["facts"].as_array().map(|all| {
        all.iter().take(12).filter_map(|f| Some(Fact { label: say(&f["label"], 40)?, value: say(&f["value"], 300)? })).collect()
    });
    let state = m["state"].as_str().filter(|s| ["off", "starting", "on", "error"].contains(s)).unwrap_or("on");
    Status {
        state: state.into(),
        summary: say(&m["summary"], 200),
        url: say(&m["url"], 300),
        error: say(&m["error"], 500),
        facts,
        copy: say(&m["copy"], 400),
        actions: m["actions"].as_array().map(|a| a.iter().filter_map(|x| say(x, 40)).take(10).collect()),
    }
}

// ── what the API serves ──────────────────────────────────────────────────────────────────────────────────────────────

fn view(app: &App, p: &Found, c: Option<&PluginConfig>) -> View {
    let id = &p.manifest.id;
    let (status, log, since) = match app.plugins.run(id) {
        Some(r) => (lock(&r.status).clone(), lock(&r.log).iter().cloned().collect(), Some(r.since)),
        None => {
            let (s, l) = lock(&app.plugins.after).get(id).cloned().unwrap_or_else(|| (Status::of("off"), vec![]));
            (s, l, None)
        }
    };
    View {
        dir: Some(p.dir.clone()),
        from: if p.library { "library" } else { "home" },
        on: is_on(p, c),
        settings: pick(&p.manifest, c),
        manifest: p.manifest.clone(),
        status,
        log,
        since,
    }
}

/// A plugin that is in config.json and nowhere else.
fn missing(id: &str, on: bool, settings: IndexMap<String, String>, status: Status) -> View {
    let manifest = Manifest {
        id: id.into(),
        name: id.into(),
        version: None,
        description: None,
        warning: None,
        entry: String::new(),
        fields: vec![],
        actions: vec![],
        provides: vec![],
        roles: vec![PluginRole::Admin],
        default_on: None,
        signin: None,
        engine: None,
    };
    View { manifest, dir: None, from: "missing", on, settings, status, log: vec![], since: None }
}

/// The library, then what is switched on but not there.
pub async fn views(app: &Arc<App>) -> Vec<View> {
    let (found, cfg) = look(app).await;
    let mut out: Vec<View> = found.iter().map(|p| view(app, p, cfg.get(&p.manifest.id))).collect();
    let dirs: Vec<String> = app.settings.plugin_dirs.iter().map(|d| d.display().to_string()).collect();
    for (id, c) in cfg {
        // a config.json of the Bun server may have its engine plugin switched on: built in here
        if c.on != Some(true) || found.iter().any(|p| p.manifest.id == id) || engines::is_built_in(&id) {
            continue;
        }
        let why = format!("no plugin \"{id}\" in {}", dirs.join(" or "));
        out.push(missing(&id, true, c.settings.unwrap_or_default(), Status::error(why)));
    }
    out
}

/// Settings or the CLI: switch a plugin and/or change its settings, checked against its plugin.json.
pub async fn set(app: &Arc<App>, id: &str, body: &Value) -> Result<View, Fail> {
    let (found, cfg) = look(app).await;
    let save = async |patch: PluginConfig| {
        let (app, id) = (app.clone(), id.to_string());
        let write = move || config::set_plugin(&app, &id, patch).map(|_| ());
        tokio::task::spawn_blocking(write).await.unwrap_or_else(|e| Err(anyhow::Error::from(e).into()))
    };
    let Some(p) = found.iter().find(|p| p.manifest.id == id) else {
        // a plugin that went away can still be switched off
        if body["on"] == Value::Bool(false) && cfg.contains_key(id) {
            save(PluginConfig { on: Some(false), settings: None }).await?;
            apply(app).await;
            return Ok(missing(id, false, IndexMap::new(), Status::of("off")));
        }
        return Err(Fail::not_found(format!("no plugin \"{id}\"")));
    };
    let on = match body.get("on") {
        None => None,
        Some(Value::Bool(b)) => Some(*b),
        Some(_) => return Err(Fail::bad("on is true or false")),
    };
    let settings = match body.get("settings") {
        None => None,
        Some(Value::Object(s)) => Some(checked(&p.manifest, s)?),
        Some(_) => return Err(Fail::bad("settings is an object of strings")),
    };
    save(PluginConfig { on, settings }).await?;
    apply(app).await;
    let (_, cfg) = look(app).await;
    Ok(view(app, p, cfg.get(id)))
}

fn checked(m: &Manifest, given: &serde_json::Map<String, Value>) -> Result<IndexMap<String, String>, Fail> {
    static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_./-]{1,80}$").expect("a fixed pattern"));
    let mut out = IndexMap::new();
    for (k, v) in given {
        let Some(f) = m.fields.iter().find(|f| f.key == *k) else {
            return Err(Fail::bad(format!("{} has no setting \"{k}\"", m.name)));
        };
        if v.is_null() || v == "" {
            continue;
        }
        let Some(v) = v.as_str() else { return Err(Fail::bad(format!("{} is text", f.label))) };
        let v = cut(v.trim(), 500);
        if v.is_empty() {
            continue;
        }
        if f.kind == FieldType::Pass && !NAME.is_match(v) {
            return Err(Fail::bad(format!("{} is the NAME of a pass entry (like cloudflare/tunnel-m5), never the secret itself", f.label)));
        }
        out.insert(k.clone(), v.to_string());
    }
    Ok(out)
}

/// What a button said.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Said {
    pub ok: bool,
    pub message: String,
}

/// A plugin that must be there and on.
async fn running(app: &App, id: &str) -> Result<(Found, Option<Arc<Run>>), Fail> {
    let p = plugin(app, id).await.ok_or_else(|| Fail::not_found(format!("no plugin \"{id}\"")))?;
    Ok((p, app.plugins.run(id)))
}

/// A button from plugin.json's actions, sent to the running plugin; its answer comes back.
pub async fn action(app: &Arc<App>, id: &str, action: &str) -> Result<Said, Fail> {
    let (p, run) = running(app, id).await?;
    let name = &p.manifest.name;
    if !p.manifest.actions.iter().any(|a| a.id == action) {
        return Err(Fail::not_found(format!("{name} has no action \"{action}\"")));
    }
    let run = run.ok_or_else(|| Fail::conflict(format!("{name} is off")))?;
    let Some(m) = ask(app, &run, json!({ "type": "action", "action": action }), ANSWER).await else {
        return Ok(Said { ok: false, message: format!("{name} did not answer in 20 s") });
    };
    let ok = m["ok"] == Value::Bool(true);
    let message = say(&m["message"], 500, &run.secrets).unwrap_or_else(|| if ok { "done".into() } else { "failed".into() });
    Ok(Said { ok, message })
}

/// Somebody waits for an answer. Gone with who waits, also when that is a request that was cut off.
struct Waits<'a>(&'a Run, u64);
impl Drop for Waits<'_> {
    fn drop(&mut self) {
        if let Some(p) = lock(&self.0.pending).as_mut() {
            p.remove(&self.1);
        }
    }
}

/// One message to a running plugin and its answer; `None`: none in time.
async fn ask(app: &App, run: &Run, mut message: Value, patience: Duration) -> Option<Value> {
    let id = app.plugins.seq.fetch_add(1, Ordering::Relaxed) + 1;
    message["id"] = json!(id);
    let (tx, rx) = oneshot::channel();
    if let Some(p) = lock(&run.pending).as_mut() {
        p.insert(id, tx);
    }
    let _waits = Waits(run, id);
    if let Some(p) = run.program.get()
        && !p.say(&message.to_string())
        && p.is_running()
        && !run.stopping.load(Ordering::Relaxed)
    {
        let why = "the plugin does not read what it is told: switch it off and on again";
        return Some(json!({ "ok": false, "message": why, "error": why }));
    }
    let answer = tokio::time::timeout(patience, rx).await;
    let stopped = || json!({ "ok": false, "message": "the plugin stopped", "error": "the plugin stopped" });
    Some(answer.ok()?.unwrap_or_else(|_| stopped()))
}

/// A person as a plugin may see them: no user record, so no password hash, token or passkey ever leaves the server.
pub fn person(who: &Who) -> Value {
    json!({ "id": who.id, "login": who.login, "name": who.name, "role": who.role, "how": who.how })
}

/// A method of a running plugin (`signin/start`, `signin/finish`, `engine/models`), for a person or for nobody yet
/// (`None`: signing in). 404 without such a plugin, 409 when it is off, 504 when it does not answer in time, 502 with its
/// own words when it fails.
pub async fn call(app: &App, id: &str, method: &str, params: Value, who: Option<&Who>, patience: Duration) -> Result<Value, Fail> {
    let (p, run) = running(app, id).await?;
    let name = &p.manifest.name;
    let run = run.ok_or_else(|| Fail::conflict(format!("{name} is off")))?;
    let message = json!({ "type": "call", "method": method, "params": params, "who": who.map(person) });
    let Some(mut m) = ask(app, &run, message, patience).await else {
        return Err(Fail::new(504, format!("{name} did not answer in {} s", patience.as_secs_f64().round())));
    };
    if m["ok"] != Value::Bool(true) {
        let why = say(&m["error"], 500, &run.secrets)
            .or_else(|| say(&m["message"], 500, &run.secrets))
            .unwrap_or_else(|| format!("{name} failed"));
        return Err(Fail::new(502, why));
    }
    Ok(m["value"].take())
}

/// The redirect sign-in plugin with this id, on or off.
pub async fn signin_plugin(app: &Arc<App>, id: &str) -> Option<Found> {
    plugin(app, id).await.filter(|p| p.manifest.signin.as_ref().is_some_and(|s| s.kind == SigninKind::Redirect))
}

/// Every engine plugin found, and whether it is on.
pub async fn engine_library(app: &App) -> Vec<(Found, bool)> {
    let (found, cfg) = look(app).await;
    found
        .into_iter()
        .filter(|p| p.manifest.engine.is_some())
        .map(|p| {
            let on = is_on(&p, cfg.get(&p.manifest.id));
            (p, on)
        })
        .collect()
}

/// What stands behind an engine plugin's engine: the plugin's own process.
struct Behind {
    app: Weak<App>,
    run: Weak<Run>,
}

#[async_trait]
impl acp::Behind for Behind {
    fn status(&self) -> purr_engine::Status {
        let Some(run) = self.run.upgrade() else { return purr_engine::Status { ready: false, text: "off".into() } };
        let s = lock(&run.status).clone();
        purr_engine::Status { ready: s.state == "on", text: s.summary.or(s.error).unwrap_or(s.state) }
    }

    async fn models(&self) -> purr_engine::Result<Vec<Model>> {
        let (Some(app), Some(run)) = (self.app.upgrade(), self.run.upgrade()) else {
            return Err(EngineError::Failed("the plugin is off".into()));
        };
        let v = call(&app, &run.id, "engine/models", json!({}), None, Duration::from_secs(15));
        let v = v.await.map_err(|f| EngineError::Failed(f.message))?;
        let short = |v: &Value, max| v.as_str().map(|s| cut(s, max).to_string());
        Ok(v.as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .take(200)
            .filter_map(|m| {
                let value = short(&m["value"], 120).filter(|v| !v.is_empty())?;
                Some(Model {
                    display_name: short(&m["displayName"], 120).unwrap_or_else(|| value.clone()),
                    value,
                    description: short(&m["description"], 300),
                    context: None,
                })
            })
            .collect())
    }

    fn log(&self, kind: &str, session: Option<&str>, data: Value) {
        if let Some(app) = self.app.upgrade() {
            app.log.add(kind, session, data);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_times_an_hour_and_never_one_that_dies_as_it_starts() {
        let (minute, mut recent) = (Duration::from_secs(60), vec![]);
        assert!(!again(100_000, 41_000, &mut recent, minute), "59 s is too short");
        for n in 1..=3 {
            assert!(again(n * 100_000, 0, &mut recent, minute));
        }
        assert!(!again(400_000, 0, &mut recent, minute), "the fourth in an hour");
        assert!(again(3_700_001, 0, &mut recent, minute), "an hour after the first");
    }

    #[test]
    fn log_lines_have_no_colours_and_no_secrets() {
        assert_eq!(clean("\x1b[31mred\x1b[0m  ", &[]), "red");
        assert_eq!(clean("run --token eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9 now", &[]), "run --token <token> now");
        assert_eq!(clean("got s3cret-value", &["s3cret-value".into()]), "got <key>");
        assert_eq!(clean(&"x".repeat(900), &[]).len(), 400);
    }

    #[test]
    fn a_status_is_cut_to_size_and_an_unknown_state_is_on() {
        let s = status_of(
            &json!({ "state": "great", "summary": " hi ", "facts": [{ "label": "a", "value": "b" }, { "label": "x" }, 5], "actions": ["go", 1] }),
            &[],
        );
        assert_eq!((s.state.as_str(), s.summary.as_deref()), ("on", Some("hi")));
        assert_eq!((s.facts.unwrap().len(), s.actions.unwrap()), (1, vec!["go".to_string()]));
        assert_eq!(serde_json::to_value(status_of(&json!({ "state": "off" }), &[])).unwrap(), json!({ "state": "off" }));
        // a secret at the place where the text is cut: no part of it stays
        let s = status_of(&json!({ "summary": format!("{}s3cret-value", "x".repeat(195)) }), &["s3cret-value".into()]);
        assert_eq!(s.summary.unwrap(), format!("{}<key>", "x".repeat(195)));
    }
}
