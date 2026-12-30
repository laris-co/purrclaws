//! omp (oh-my-pi) behind [`purr_engine::Engine`], through omp's own TypeScript SDK.
//!
//! omp cannot be linked into Rust. So one long-lived host process, a small program of ours run by `bun` (`host/`, inside
//! this crate), loads the SDK once and runs every session; this crate is its typed client. No process per turn.
//!
//! ```no_run
//! use std::sync::Arc;
//! use futures::StreamExt;
//! use purr_engine::{AllowAll, CancellationToken, Engine, Turn};
//!
//! # async fn f() {
//! let omp = omp_sdk::Omp::new("/home/ann/.config/purrbot/omp", || std::fs::read_to_string("/run/secrets/glm_key").ok());
//! let turn = Turn { cwd: "/home/ann/project".into(), prompt: "What is in this folder?".into(), ..Default::default() };
//! let mut events = omp.run(turn, Arc::new(AllowAll), CancellationToken::new());
//! while let Some(e) = events.next().await {
//!     println!("{e:?}");
//! }
//! # }
//! ```
//!
//! README.md says what the host is allowed to do, where its files are and what is left out.

mod host;
mod store;
mod turn;
mod wire;

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use purr_engine::{Approver, CancellationToken, Engine, EngineError, Events, Kept, Message, Model, Result, Status, TerminalCommand, Turn};

pub use host::Patience;
use host::{Host, Keeper, Launch, Program, lock};
use wire::{Keys, Order};

/// The model of a turn that names none.
pub const DEFAULT_MODEL: &str = "zai/glm-5.4";
/// The version this was written and tested with.
pub const TESTED: &str = "19.9.0";
const PACKAGE: &str = "@oh-my-pi/pi-coding-agent";
/// How long a list of models counts.
const MODELS_FOR: Duration = Duration::from_secs(600);

type Key = Arc<dyn Fn() -> Option<String> + Send + Sync>;

/// omp, ready to run turns. Cheap to clone; the clones share one host.
#[derive(Clone)]
pub struct Omp {
    inner: Arc<Inner>,
}

struct Inner {
    key: Key,
    key_hint: String,
    default_model: String,
    launch: Launch,
    /// where bun and omp are, once they were found
    program: OnceLock<Program>,
    keeper: Keeper,
    store: Arc<store::Store>,
    models: Mutex<Option<(Instant, Keys, Vec<Model>)>>,
}

/// A program on PATH, else in one of `also`.
fn program(name: &str, also: &[PathBuf]) -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path).map(|d| d.join(name)).chain(also.iter().cloned()).find(|p| p.is_file())
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| "/".into())
}

/// The folder of omp's package: from `omp` on PATH (a link into it), else where bun installs.
fn package(home: &Path) -> Option<PathBuf> {
    let is_it = |p: &PathBuf| p.join("package.json").is_file() && p.join("src/index.ts").is_file();
    let linked = program("omp", &["/usr/local/bin/omp".into(), home.join(".bun/bin/omp")]).and_then(|p| p.canonicalize().ok());
    let above = linked.iter().flat_map(|p| p.ancestors().map(Path::to_path_buf).collect::<Vec<_>>());
    above.chain([home.join(".bun/install/global/node_modules").join(PACKAGE)]).find(is_it)
}

fn version_in(package: &Path) -> Option<String> {
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(package.join("package.json")).ok()?).ok()?;
    v["version"].as_str().map(Into::into)
}

impl Omp {
    /// `data` is a folder of its own for omp's settings and caches; omp's sessions stay where `omp` in a terminal has them
    /// (`~/.omp/agent/sessions`). `key` (Z.ai's) is asked at the start of every turn, so a rotated key counts from the next.
    pub fn new(data: impl Into<PathBuf>, key: impl Fn() -> Option<String> + Send + Sync + 'static) -> Self {
        let sessions = home().join(".omp/agent/sessions");
        Self {
            inner: Arc::new(Inner {
                key: Arc::new(key),
                key_hint: "give it a Z.ai (GLM) key".into(),
                default_model: DEFAULT_MODEL.into(),
                launch: Launch { data: data.into(), sessions: sessions.clone(), instead: None, patience: Patience::default() },
                program: OnceLock::new(),
                keeper: Keeper::default(),
                store: Arc::new(store::Store::new(sessions)),
                models: Mutex::default(),
            }),
        }
    }

    // An engine is configured before it is shared: there is one owner here, and no host runs yet.
    fn with(self, change: impl FnOnce(&mut Inner)) -> Self {
        let mut inner = Arc::try_unwrap(self.inner).unwrap_or_else(|shared| Inner {
            key: shared.key.clone(),
            key_hint: shared.key_hint.clone(),
            default_model: shared.default_model.clone(),
            launch: shared.launch.clone(),
            program: shared.program.clone(),
            keeper: Keeper::default(),
            store: shared.store.clone(),
            models: Mutex::default(),
        });
        change(&mut inner);
        Self { inner: Arc::new(inner) }
    }
    /// What to say when there is no key: the command that puts one there.
    pub fn key_hint(self, hint: impl Into<String>) -> Self {
        self.with(|i| i.key_hint = hint.into())
    }
    /// The model of a turn that names none, `provider/id`.
    pub fn default_model(self, model: impl Into<String>) -> Self {
        self.with(|i| i.default_model = model.into())
    }
    /// omp's sessions, when they are not in `~/.omp/agent/sessions`.
    pub fn sessions_in(self, dir: impl Into<PathBuf>) -> Self {
        let dir = dir.into();
        self.with(|i| {
            i.store = Arc::new(store::Store::new(dir.clone()));
            i.launch.sessions = dir;
        })
    }
    /// How long the host may take for things.
    pub fn patience(self, p: Patience) -> Self {
        self.with(|i| i.launch.patience = p)
    }
    /// Another program instead of bun with our host: a scripted one, in tests. It speaks the lines of `src/wire.rs`.
    pub fn host_command(self, command: Vec<OsString>) -> Self {
        self.with(|i| i.launch.instead = Some(command).filter(|c| !c.is_empty()))
    }
    /// Load the host now, so the first turn does not wait for it.
    pub async fn warm(&self) -> Result<()> {
        self.inner.host().await.map(|_| ()).map_err(EngineError::Failed)
    }
}

impl Inner {
    fn keys(&self) -> Keys {
        let key = (self.key)().map(|k| k.trim().to_string()).filter(|k| !k.is_empty());
        Keys(key.map(|k| BTreeMap::from([("zai".to_string(), k)])).unwrap_or_default())
    }
    async fn host(&self) -> std::result::Result<Arc<Host>, String> {
        let omp = self.program()?;
        let keys = self.keys();
        if keys.0.is_empty() {
            return Err(format!("no GLM key: {}", self.key_hint));
        }
        self.keeper.host(&self.launch, &omp, &keys).await
    }
    /// Where bun and omp are; what is missing, with the command that puts it there. It is looked for again until it is there.
    fn program(&self) -> std::result::Result<Program, String> {
        if let Some(p) = self.program.get() {
            return Ok(p.clone());
        }
        let home = home();
        if self.launch.instead.is_some() {
            return Ok(Program { bun: "bun".into(), package: PathBuf::new() });
        }
        let bun = program("bun", &["/usr/local/bin/bun".into(), home.join(".bun/bin/bun")])
            .ok_or("bun is missing: curl -fsSL https://bun.sh/install | bash")?;
        let package = package(&home).ok_or_else(|| format!("omp is missing: bun add -g {PACKAGE}@{TESTED}"))?;
        Ok(self.program.get_or_init(|| Program { bun, package }).clone())
    }
    fn version_text(&self) -> String {
        let v = self.program().ok().and_then(|p| version_in(&p.package));
        v.map_or("omp".into(), |v| format!("omp {v}"))
    }
}

#[async_trait]
impl Engine for Omp {
    fn id(&self) -> &'static str {
        "omp"
    }
    fn label(&self) -> &'static str {
        "omp"
    }
    fn note(&self) -> &'static str {
        "oh-my-pi through its SDK: one host for all turns, approval cards"
    }

    async fn status(&self) -> Status {
        let text = if let Err(missing) = self.inner.program() {
            missing
        } else if self.inner.keys().0.is_empty() {
            format!("no GLM key: {}", self.inner.key_hint)
        } else {
            return Status { ready: true, text: self.inner.version_text() };
        };
        Status { ready: false, text }
    }

    async fn models(&self) -> Result<Vec<Model>> {
        let keys = self.inner.keys();
        if let Some((at, k, m)) = &*lock(&self.inner.models)
            && at.elapsed() < MODELS_FOR
            && *k == keys
        {
            return Ok(m.clone());
        }
        let host = self.inner.host().await.map_err(EngineError::Failed)?;
        let list = host.ask(|id| Order::Models { id }, Duration::from_secs(60)).await.map_err(EngineError::Failed)?;
        let mut list: Vec<Model> = serde_json::from_value(list).map_err(|e| EngineError::Failed(format!("omp's list of models: {e}")))?;
        // the one a turn gets by itself first, then Z.ai's, then the rest, each in omp's own order
        list.sort_by_key(|m| (m.value != self.inner.default_model, !m.value.starts_with("zai/")));
        *lock(&self.inner.models) = Some((Instant::now(), keys, list.clone()));
        Ok(list)
    }

    fn run(&self, turn: Turn, approver: Arc<dyn Approver>, cancel: CancellationToken) -> Events {
        turn::run(self.inner.clone(), turn, approver, cancel)
    }

    async fn sessions(&self, dir: Option<&Path>, limit: usize) -> Vec<Kept> {
        let (store, dir) = (self.inner.store.clone(), dir.map(Path::to_path_buf));
        tokio::task::spawn_blocking(move || store.list(dir.as_deref(), limit)).await.unwrap_or_default()
    }
    async fn history(&self, session: &str) -> Option<Vec<Message>> {
        let (store, id) = (self.inner.store.clone(), session.to_string());
        tokio::task::spawn_blocking(move || store.history(&id)).await.ok()?
    }

    async fn fork(&self, session: &str) -> Result<String> {
        let (store, id) = (self.inner.store.clone(), session.to_string());
        if tokio::task::spawn_blocking(move || store.find(&id)).await.ok().flatten().is_none() {
            return Err(EngineError::NoSession(session.into()));
        }
        let host = self.inner.host().await.map_err(EngineError::Failed)?;
        let to = uuid::Uuid::now_v7().to_string();
        host.ask(|id| Order::Fork { id, session: session.into(), to: to.clone() }, Duration::from_secs(60))
            .await
            .map_err(EngineError::Failed)?;
        Ok(to)
    }

    fn terminal(&self, _cwd: &Path, session: Option<&str>, model: Option<&str>) -> Option<TerminalCommand> {
        let mut argv = vec!["omp".to_string()];
        if let Some(s) = session {
            argv.extend(["--resume".into(), s.into()]);
        }
        if let Some(m) = model.filter(|m| m.contains('/')) {
            argv.extend(["--model".into(), m.into()]);
        }
        Some(TerminalCommand { argv, env: BTreeMap::new() })
    }

    // Nothing is kept warm for a session: a turn opens its file and closes it again, so a terminal can take over any time.
    async fn release(&self, _session: &str) {}

    async fn close(&self) {
        self.inner.keeper.close().await;
    }
}
