//! thClaws as a library, behind [`purr_engine::Engine`]: a turn runs inside the program that uses this crate. No `thclaws`
//! process is started, not for a turn and not for a question.
//!
//! ```no_run
//! use std::sync::Arc;
//! use futures::StreamExt;
//! use purr_engine::{AllowAll, CancellationToken, Engine, Turn};
//!
//! # async fn f() {
//! // first line of main(): thclaws_sdk::maybe_handle_confine_subcommand();
//! let thclaws = thclaws_sdk::ThClaws::new(|| std::fs::read_to_string("/run/secrets/glm_key").ok());
//! let turn = Turn { cwd: "/home/ann/project".into(), prompt: "What is in this folder?".into(), ..Default::default() };
//! let mut events = thclaws.run(turn, Arc::new(AllowAll), CancellationToken::new());
//! while let Some(e) = events.next().await {
//!     println!("{e:?}");
//! }
//! # }
//! ```
//!
//! What it adds to thClaws, because many turns of many people share one process here:
//!
//! - **Its own folder per turn.** Everything runs inside thClaws' task-local working folder, and thClaws is told that the
//!   process is shared: code that lost the folder refuses instead of using the server's. thClaws' few tools and prompts
//!   that read the *process'* folder anyway are replaced ([`tools`], [`prompt`]).
//! - **A question before every tool that changes, runs or fetches** ([`gate`]). The gate is around the tool itself, so a
//!   helper (Task) cannot get past it, and the reason of a no reaches the model.
//! - **A chosen list of tools** ([`tools::TOOLS`]). thClaws keeps plan mode, the open tool groups, payments, the browser
//!   and team mailboxes in process-wide slots; the tools that write those are not here at all.
//! - **The key in memory.** It goes from the caller's closure into the HTTP client, and nowhere else ([`model`]).

mod documents;
mod gate;
mod model;
mod prompt;
mod running;
pub mod script;
mod search;
mod shell;
mod store;
pub mod tools;
mod turn;
mod walls;

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Once};
use std::time::Duration;

use async_trait::async_trait;
pub use model::{can_chat, undated};
use purr_engine::{
    Approver, CancellationToken, Engine, EngineError, Events, Kept, Message, Model, Result, Status, TerminalCommand, Turn, Wire,
};
pub use thclaws_core;
use thclaws_core::providers::Provider;
use tokio_util::task::TaskTracker;
pub use walls::maybe_handle_confine_subcommand;

/// The GLM Coding Plan's address.
pub const CODING_PLAN: &str = "https://api.z.ai/api/coding/paas/v4";
/// The model of a turn that names none.
pub const DEFAULT_MODEL: &str = "zai/glm-5.4";

type Key = Arc<dyn Fn() -> Option<String> + Send + Sync>;
type Address = Arc<dyn Fn() -> String + Send + Sync>;
type MakeProvider = Arc<dyn Fn() -> Arc<dyn Provider> + Send + Sync>;

/// thClaws, ready to run turns. Cheap to clone; the clones are one engine.
#[derive(Clone)]
pub struct ThClaws {
    inner: Arc<Inner>,
}

struct Inner {
    key: Key,
    key_hint: String,
    key_file: Option<PathBuf>,
    key_folder: Option<PathBuf>,
    default_model: String,
    base_url: String,
    /// where thClaws' own program asks for the model, when that is not [`CODING_PLAN`]
    screen_asks: Option<Address>,
    /// the model behind the turns, in tests
    provider: Option<MakeProvider>,
    /// the clients of the keys used last, the newest first, for the next turns
    clients: Mutex<Vec<(String, Arc<dyn Provider>)>>,
    store: store::Store,
    running: Arc<running::Running>,
    /// sessions a turn is writing now
    busy: Mutex<HashSet<String>>,
    /// the program is going down
    closing: CancellationToken,
    turns: TaskTracker,
}

impl ThClaws {
    /// `key` is asked at the start of every turn, so a rotated key counts from the next one.
    pub fn new(key: impl Fn() -> Option<String> + Send + Sync + 'static) -> Self {
        // Process-wide in thClaws, and the same for every turn: this process is shared, and nothing runs unasked.
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            thclaws_core::workdir::set_multiuser(true);
            thclaws_core::permissions::set_current_mode(thclaws_core::permissions::PermissionMode::Ask);
        });
        Self {
            inner: Arc::new(Inner {
                key: Arc::new(key),
                key_hint: "give it a Z.ai (GLM) key".into(),
                key_file: None,
                key_folder: None,
                default_model: DEFAULT_MODEL.into(),
                base_url: CODING_PLAN.into(),
                screen_asks: None,
                provider: None,
                clients: Mutex::default(),
                store: store::Store::default(),
                running: Arc::default(),
                busy: Mutex::default(),
                closing: CancellationToken::new(),
                turns: TaskTracker::new(),
            }),
        }
    }

    // An engine is configured before it is shared, so there is one owner here. A clone that exists already keeps the old
    // settings.
    fn with(self, change: impl FnOnce(&mut Inner)) -> Self {
        let mut inner = match Arc::try_unwrap(self.inner) {
            Ok(i) => i,
            Err(shared) => Inner {
                key: shared.key.clone(),
                key_hint: shared.key_hint.clone(),
                key_file: shared.key_file.clone(),
                key_folder: shared.key_folder.clone(),
                default_model: shared.default_model.clone(),
                base_url: shared.base_url.clone(),
                screen_asks: shared.screen_asks.clone(),
                provider: shared.provider.clone(),
                clients: Mutex::default(),
                store: shared.store.clone(),
                running: shared.running.clone(),
                busy: Mutex::default(),
                closing: CancellationToken::new(),
                turns: TaskTracker::new(),
            },
        };
        change(&mut inner);
        Self { inner: Arc::new(inner) }
    }

    /// What a person does to give the key: the text of [`Engine::status`] while there is none.
    pub fn key_hint(self, hint: impl Into<String>) -> Self {
        self.with(|i| i.key_hint = hint.into())
    }
    /// The file the key is read from, if it is in one: the commands of a turn cannot open it, whoever allowed them.
    pub fn key_file(self, file: impl Into<PathBuf>) -> Self {
        self.with(|i| i.key_file = Some(file.into()))
    }
    /// The folder with the keys of other services ([`purr_engine::Turn::service`]), a file each: closed in the same way.
    pub fn key_folder(self, folder: impl Into<PathBuf>) -> Self {
        self.with(|i| i.key_folder = Some(folder.into()))
    }
    /// A talk that the `thclaws` program began in `cwd` as `theirs` (`sess-…`) can go on here as `id`. True: it was copied.
    pub fn adopt(&self, cwd: &Path, theirs: &str, id: &str) -> Result<bool> {
        self.inner.store.adopt(cwd, theirs, id)
    }

    /// The model of a turn that names none, instead of [`DEFAULT_MODEL`].
    pub fn default_model(self, model: impl Into<String>) -> Self {
        self.with(|i| i.default_model = model.into())
    }
    /// Another address than [`CODING_PLAN`].
    pub fn base_url(self, url: impl Into<String>) -> Self {
        self.with(|i| i.base_url = url.into())
    }
    /// thClaws' own program ([`Engine::terminal`]) asks for the model here instead of [`CODING_PLAN`]: at whoever started
    /// it, so that program needs no key of the service. Asked for each terminal.
    pub fn screen_asks(self, address: impl Fn() -> String + Send + Sync + 'static) -> Self {
        self.with(|i| i.screen_asks = Some(Arc::new(address)))
    }
    /// A file that remembers the folders turns ran in, so sessions are found again after a restart by their id alone.
    /// Without it only the folders of this run are known.
    pub fn folders_file(self, file: impl Into<PathBuf>) -> Self {
        self.with(|i| i.store = store::Store::at(file.into()))
    }
    /// A file with the commands that run now. When the server is killed hard they run on; the next one that is given the same
    /// file ends them first.
    pub fn commands_file(self, file: impl Into<PathBuf>) -> Self {
        self.with(|i| i.running = Arc::new(running::Running::at(file.into())))
    }
    /// Another model than Z.ai's behind the turns: a script in a test.
    pub fn provider(self, make: impl Fn() -> Arc<dyn Provider> + Send + Sync + 'static) -> Self {
        self.with(|i| i.provider = Some(Arc::new(make)))
    }
}

impl Inner {
    fn key(&self) -> Option<String> {
        (self.key)().map(|k| k.trim().to_string()).filter(|k| !k.is_empty())
    }
    /// What no command of a turn opens: the files with keys, each by itself (a Mac closes a file by its path) and their
    /// folder. A file tool that reads one gives the model a placeholder.
    fn closed(&self) -> Vec<PathBuf> {
        let inside = self.key_folder.iter().flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten());
        let files: Vec<_> = inside.map(|e| e.path()).filter(|f| f.is_file()).collect();
        for f in &files {
            let first = std::fs::read_to_string(f).ok().and_then(|t| t.lines().map(str::trim).find(|l| !l.is_empty()).map(String::from));
            thclaws_core::secret_redact::register("MODEL_KEY", &first.unwrap_or_default());
        }
        self.key_file.iter().cloned().chain(files).chain(self.key_folder.clone()).collect()
    }
}

/// thClaws' version: `0.162.0`
pub fn version() -> &'static str {
    thclaws_core::version::VERSION
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// The largest place not after `at` where a text can be cut.
fn floor(text: &str, at: usize) -> usize {
    (0..=at.min(text.len())).rev().find(|i| text.is_char_boundary(*i)).unwrap_or(0)
}

/// File work off the async threads.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f).await.map_err(|_| EngineError::Failed("reading or writing the session failed".into()))
}

#[async_trait]
impl Engine for ThClaws {
    fn id(&self) -> &'static str {
        "thclaws"
    }
    fn label(&self) -> &'static str {
        "thClaws"
    }
    fn note(&self) -> &'static str {
        "an open agent in Rust, on GLM; it runs inside this server"
    }

    async fn status(&self) -> Status {
        let i = self.inner.clone();
        // the closure may read a file
        let ready = blocking(move || i.provider.is_some() || i.key().is_some()).await.unwrap_or(false);
        let text = if ready {
            format!("thClaws {} · {}", version(), self.inner.default_model)
        } else {
            format!("no key: {}", self.inner.key_hint)
        };
        Status { ready, text }
    }

    async fn models(&self) -> Result<Vec<Model>> {
        let first = self.inner.default_model.clone();
        blocking(move || model::catalogue(&first)).await
    }

    /// A folder or a provider of Settings may bring its own: the client is made per key, so it is one more argument.
    fn takes_key(&self) -> bool {
        true
    }

    async fn lacks_only_a_key(&self) -> bool {
        !self.status().await.ready
    }

    fn speaks(&self) -> &'static [Wire] {
        &[Wire::Chat, Wire::Messages]
    }

    fn run(&self, turn: Turn, approver: Arc<dyn Approver>, cancel: CancellationToken) -> Events {
        turn::run(self.inner.clone(), turn, approver, cancel)
    }

    async fn sessions(&self, dir: Option<&Path>, limit: usize) -> Vec<Kept> {
        let (i, dir) = (self.inner.clone(), dir.map(Path::to_path_buf));
        blocking(move || i.store.list(dir.as_deref(), limit)).await.unwrap_or_default()
    }

    async fn history(&self, session: &str) -> Option<Vec<Message>> {
        let (i, id) = (self.inner.clone(), session.to_string());
        blocking(move || i.store.history(&id)).await.ok().flatten()
    }

    async fn changed_at(&self, session: &str) -> Option<u64> {
        let (i, id) = (self.inner.clone(), session.to_string());
        blocking(move || i.store.changed_at(&id)).await.ok().flatten()
    }

    async fn knows(&self, session: &str) -> bool {
        let (i, id) = (self.inner.clone(), session.to_string());
        blocking(move || i.store.find(&id).is_some()).await.unwrap_or_default()
    }

    async fn fork(&self, session: &str) -> Result<String> {
        let (i, id) = (self.inner.clone(), session.to_string());
        blocking(move || i.store.fork(&id)).await?
    }

    fn terminal(&self, _cwd: &Path, session: Option<&str>, model: Option<&str>) -> Option<TerminalCommand> {
        let mut argv = vec!["thclaws".to_string(), "--cli".into()];
        // the thinking level behind the model is this crate's; the command line does not know it
        let (model, _) = model::choose(&self.inner, model);
        argv.extend(["--model".into(), model]);
        if let Some(s) = session {
            argv.extend(["--resume".into(), s.into()]);
        }
        let mut env: BTreeMap<_, _> = self.inner.screen_asks.iter().map(|a| ("ZAI_BASE_URL".to_string(), a())).collect();
        // each screen listens for its own tools. With no port named they all take 18443, and the second one says "loopback
        // listener not started"; port 0 will not do, thClaws then tells its tools "port 0"
        env.extend(free_port().map(|p| ("THCLAWS_LOOPBACK_PORT".to_string(), p.to_string())));
        Some(TerminalCommand { argv, env })
    }

    async fn terminal_on_new(&self, cwd: &Path, session: &str, model: Option<&str>) -> Result<TerminalCommand> {
        let (i, dir, id) = (self.inner.clone(), cwd.to_path_buf(), session.to_string());
        let (name, _) = model::choose(&self.inner, model);
        blocking(move || i.store.begin(&dir, &id, &name)).await??;
        self.terminal(cwd, Some(session), model).ok_or(EngineError::Unsupported("thClaws"))
    }

    async fn close(&self) {
        self.inner.closing.cancel();
        self.inner.turns.close();
        // each turn writes what was said so far, then ends
        let _ = tokio::time::timeout(Duration::from_secs(5), self.inner.turns.wait()).await;
    }
}

/// A port of this computer that nobody listens on now.
fn free_port() -> Option<u16> {
    std::net::TcpListener::bind(("127.0.0.1", 0)).and_then(|l| l.local_addr()).ok().map(|a| a.port())
}

/// The example in the README is compiled with the tests.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
pub struct Readme;
