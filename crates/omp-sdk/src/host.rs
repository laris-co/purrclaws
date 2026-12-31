//! The host process: one `bun` that runs omp's SDK for all turns. It is started when it is first needed, restarted when it
//! died (a few times a minute at most), and it ends with this program: its stdin closes.

use std::collections::{HashMap, VecDeque};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use purr_engine::{CancellationToken, without_secrets};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{mpsc, oneshot, watch};

use crate::Door;
use crate::wire::{End, Hidden, Keys, News, Order, What};

/// The host's source: it ships inside this program and is written to the data folder when a host starts.
const SOURCE: [(&str, &str); 3] = [
    ("host.ts", include_str!("../host/host.ts")),
    ("gate.ts", include_str!("../host/gate.ts")),
    ("tools.ts", include_str!("../host/tools.ts")),
];
/// The extension that tells omp's own program, in a terminal, where to ask for the model.
const SCREEN: &str = include_str!("../host/screen.ts");

/// Why a host went that nobody needed.
const IDLE: &str = "omp's host had nothing to do and was stopped";
/// One line of the host: a picture is the longest thing it says.
const LINE: usize = 64 << 20;
/// What one turn may have waiting for a reader that does not read.
const BACKLOG: usize = 64 << 20;

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// How long things may take. Shorter in tests.
#[derive(Debug, Clone, Copy)]
pub struct Patience {
    /// from the start of the host until omp is loaded
    pub start: Duration,
    /// a host that says nothing at all for this long while turns run is stuck: it is stopped
    pub answer: Duration,
    /// from Stop until the turn must have ended
    pub stop: Duration,
    /// starts in one minute
    pub starts: usize,
    /// a host without work for so long goes (it holds some 300 MB); the next turn starts another one
    pub idle: Duration,
}
impl Default for Patience {
    fn default() -> Self {
        Self {
            start: Duration::from_secs(60),
            answer: Duration::from_secs(45),
            stop: Duration::from_secs(8),
            starts: 4,
            idle: Duration::from_secs(300),
        }
    }
}

/// omp on this computer.
#[derive(Debug, Clone)]
pub struct Program {
    pub bun: PathBuf,
    /// the folder of @oh-my-pi/pi-coding-agent
    pub package: PathBuf,
    /// `omp 19.9.0`
    pub version: String,
}

type Spawn = dyn Fn(&mut Command) -> std::io::Result<tokio::process::Child> + Send + Sync;
/// Somebody else's way to start the process.
#[derive(Clone)]
pub struct Start(pub Arc<Spawn>);
impl std::fmt::Debug for Start {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Start")
    }
}

/// How to start a host.
#[derive(Debug, Clone)]
pub struct Launch {
    /// our own folder: omp's settings and caches, the host's source
    pub data: PathBuf,
    /// omp's own folder of sessions
    pub sessions: PathBuf,
    /// another program instead of bun with our source: tests
    pub instead: Option<Vec<OsString>>,
    /// how its process is started, when not by `spawn()`
    pub start: Option<Start>,
    /// a folder that already holds the host's source and that no other program can write. Without it the source is written
    /// into `data` at each start
    pub source: Option<PathBuf>,
    pub patience: Patience,
    /// who is asked for the model instead of Z.ai; then no key goes into the host
    pub door: Option<Door>,
    /// where the keys are, when they are in files
    pub closed: Vec<PathBuf>,
}

/// What a turn hears.
#[derive(Debug)]
pub enum Heard {
    What(What),
    Ask {
        ask: u64,
        tool: String,
        /// what the question calls it, when that is not just the tool
        name: Option<String>,
        kind: purr_engine::ToolKind,
        input: Value,
        call: String,
    },
    Done(End),
    /// the host is gone, or the turn said more than anybody read: why
    Lost(String),
}

struct Line {
    tx: mpsc::UnboundedSender<(usize, Heard)>,
    /// bytes that wait for the reader
    waiting: Arc<AtomicUsize>,
    session: String,
}

/// A turn's ear on the host. Dropping it stops the turn there.
pub struct Ear {
    pub turn: u64,
    host: Arc<Host>,
    rx: mpsc::UnboundedReceiver<(usize, Heard)>,
    waiting: Arc<AtomicUsize>,
    pub ended: bool,
}
impl Ear {
    pub async fn hear(&mut self) -> Heard {
        match self.rx.recv().await {
            Some((n, h)) => {
                self.waiting.fetch_sub(n, Ordering::Relaxed);
                h
            }
            None => Heard::Lost(self.host.why()),
        }
    }
    pub fn tell(&self, o: &Order) {
        self.host.send(o);
    }
    pub fn cancel(&self) {
        self.host.send(&Order::Cancel { turn: self.turn });
    }
    /// The turn does not stop in the host. When it is alone there, the host goes now; else as soon as it is alone
    /// ([`Host::holds_a_dead_turn`]).
    pub fn give_up(&self) {
        let mut turns = lock(&self.host.turns);
        self.host.let_go(&mut turns, self.turn);
        if turns.is_empty() {
            drop(turns);
            self.host.kill("omp's host did not stop a turn and was stopped itself");
        }
    }
}
impl Drop for Ear {
    fn drop(&mut self) {
        self.host.let_go(&mut lock(&self.host.turns), self.turn);
        if !self.ended {
            self.cancel();
        }
    }
}

/// A running host.
pub struct Host {
    /// omp's version, as it says itself
    version: OnceLock<String>,
    orders: mpsc::UnboundedSender<Vec<u8>>,
    turns: Mutex<HashMap<u64, Line>>,
    /// turns nobody listens to any more, whose session the host has not closed yet, and since when
    leaving: Mutex<HashMap<u64, Instant>>,
    replies: Mutex<HashMap<u64, oneshot::Sender<Result<Value, String>>>>,
    /// process groups of commands that run now
    commands: Mutex<HashMap<i32, purr_guard::Watched>>,
    keys: Mutex<Keys>,
    /// what stands for the key in this host: it ends with the host
    pass: Mutex<Option<crate::Pass>>,
    next: AtomicU64,
    dead: AtomicBool,
    /// why it is dead
    reason: Mutex<String>,
    /// the last lines it wrote to stderr
    last_words: Mutex<VecDeque<String>>,
    /// tells the owner of the process to stop it
    stop: watch::Sender<Option<String>>,
    /// when it last said anything
    heard: Mutex<Instant>,
    /// when somebody last wanted it. Changed only under the lock of `turns`, as is the decision that it goes for want of work
    wanted: Mutex<Instant>,
}

impl Host {
    pub fn alive(&self) -> bool {
        !self.dead.load(Ordering::Acquire)
    }
    /// Alive, and not about to be stopped.
    fn usable(&self) -> bool {
        self.alive() && self.stop.borrow().is_none()
    }
    /// omp's version, and the sessions that run now.
    pub fn holds(&self) -> (String, Vec<String>) {
        let sessions = lock(&self.turns).values().map(|l| l.session.clone()).collect();
        (self.version.get().cloned().unwrap_or_default(), sessions)
    }
    fn let_go(&self, turns: &mut HashMap<u64, Line>, turn: u64) {
        // one the host has closed is not in there any more
        if turns.remove(&turn).is_some() && self.alive() {
            lock(&self.leaving).insert(turn, Instant::now());
        }
    }
    /// A stopped turn still sits in the host and keeps its session busy: a new host is better.
    fn holds_a_dead_turn(&self, patience: Duration) -> bool {
        lock(&self.leaving).values().any(|since| since.elapsed() > patience)
    }
    /// Somebody is about to use it: it does not go for want of work now.
    fn want(&self) {
        let _turns = lock(&self.turns);
        *lock(&self.wanted) = Instant::now();
    }
    /// Go, when nobody has wanted anything for so long. Either [`Host::want`] came first and it stays, or whoever wants it
    /// next sees that it is not usable any more.
    fn go_if_idle(&self, idle: Duration) {
        let turns = lock(&self.turns);
        let busy = !turns.is_empty() || !lock(&self.replies).is_empty() || !lock(&self.leaving).is_empty();
        let mut wanted = lock(&self.wanted);
        if busy {
            *wanted = Instant::now();
        } else if wanted.elapsed() >= idle {
            self.kill(IDLE);
        }
    }
    pub fn why(&self) -> String {
        let r = lock(&self.reason).clone();
        if r.is_empty() { "omp's host stopped".into() } else { r }
    }
    fn clean(&self, s: &str) -> String {
        let k = lock(&self.keys);
        without_secrets(s, &k.0.values().map(String::as_str).collect::<Vec<_>>())
    }
    /// The key a turn needs now; sent only when it changed. A host with a pass keeps that: whoever gave it knows the key.
    pub fn set_key(&self, key: Option<&str>) {
        let keys = Keys::zai(key);
        let mut k = lock(&self.keys);
        if *k != keys && lock(&self.pass).is_none() {
            *k = keys.clone();
            self.send(&Order::Keys { keys });
        }
    }
    fn send(&self, o: &Order) {
        match serde_json::to_vec(o) {
            Ok(mut line) => {
                line.push(b'\n');
                let _ = self.orders.send(line); // a dead host has told its turns already
            }
            Err(e) => tracing::error!("an order for omp's host could not be written: {e}"),
        }
    }
    /// A new turn's number and its ear. Give the order with [`Ear::tell`].
    pub fn listen(self: &Arc<Self>, session: &str) -> Ear {
        let turn = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::unbounded_channel();
        let waiting = Arc::new(AtomicUsize::new(0));
        lock(&self.turns).insert(turn, Line { tx, waiting: waiting.clone(), session: session.into() });
        if !self.alive() {
            lock(&self.turns).remove(&turn); // it died in between: hear() says why
        }
        Ear { turn, host: self.clone(), rx, waiting, ended: false }
    }
    /// A question with one answer.
    pub async fn ask(&self, order: impl FnOnce(u64) -> Order, wait: Duration) -> Result<Value, String> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        lock(&self.replies).insert(id, tx);
        if !self.alive() {
            lock(&self.replies).remove(&id);
            return Err(self.why());
        }
        self.send(&order(id));
        let r = tokio::time::timeout(wait, rx).await;
        lock(&self.replies).remove(&id);
        match r {
            Ok(Ok(r)) => r.map_err(|e| self.clean(&e)),
            Ok(Err(_)) => Err(self.why()),
            Err(_) => Err(format!("omp's host did not answer in {} s", wait.as_secs())),
        }
    }
    /// Stop the process; its turns hear `why`.
    pub fn kill(&self, why: &str) {
        self.stop.send_if_modified(|s| {
            let first = s.is_none();
            if first {
                *s = Some(why.to_string());
            }
            first
        });
    }

    fn take(&self, n: News, size: usize) {
        *lock(&self.heard) = Instant::now();
        let (turn, heard) = match n {
            News::Ev { turn, what } => (turn, Heard::What(what)),
            News::Ask { turn, ask, tool, name, kind, input, call } => (turn, Heard::Ask { ask, tool, name, kind, input, call }),
            News::Done(e) => (e.turn, Heard::Done(e)),
            News::Cmd { pid, on } => {
                let mut c = lock(&self.commands);
                if on && pid > 1 {
                    c.insert(pid, purr_guard::watch(pid as u32));
                } else if let Some(ended) = c.remove(&pid) {
                    // `server &` goes on after its command: it ends with a server that was killed, like one of thClaws
                    ended.leave();
                }
                return;
            }
            News::Reply { id, ok, error } => {
                if let Some(tx) = lock(&self.replies).remove(&id) {
                    let _ = tx.send(error.map_or(Ok(ok), Err));
                }
                return;
            }
            News::Closed { turn } => {
                let mut turns = lock(&self.turns); // first, as in let_go
                turns.remove(&turn);
                lock(&self.leaving).remove(&turn);
                return;
            }
            News::Ready { .. } | News::Broken { .. } => return,
        };
        let mut turns = lock(&self.turns);
        let Some(line) = turns.get(&turn) else {
            // nobody listens any more: a question gets its no at once
            if let Heard::Ask { ask, .. } = heard {
                self.send(&Order::Answer { ask, ok: false, why: Some("the turn was stopped".into()) });
            }
            return;
        };
        if line.waiting.fetch_add(size, Ordering::Relaxed) + size > BACKLOG {
            // one turn that floods must not fill the memory of all: it ends here
            let _ = line.tx.send((0, Heard::Lost("this turn said more than could be shown, so it was stopped".into())));
            self.let_go(&mut turns, turn);
            self.send(&Order::Cancel { turn });
            return;
        }
        let _ = line.tx.send((size, heard));
    }

    /// The process is gone: everybody who waits hears it, and what it started stops.
    fn bury(&self, why: String) {
        *lock(&self.reason) = self.clean(&why);
        self.dead.store(true, Ordering::Release);
        lock(&self.pass).take();
        for (pid, _watched) in std::mem::take(&mut *lock(&self.commands)) {
            kill_group(pid);
        }
        for (_, l) in std::mem::take(&mut *lock(&self.turns)) {
            let _ = l.tx.send((0, Heard::Lost(self.why())));
        }
        for (_, tx) in std::mem::take(&mut *lock(&self.replies)) {
            let _ = tx.send(Err(self.why()));
        }
    }
}

#[cfg(unix)]
fn kill_group(pid: i32) {
    if let Some(p) = rustix::process::Pid::from_raw(pid) {
        let _ = rustix::process::kill_process_group(p, rustix::process::Signal::KILL);
    }
}
#[cfg(not(unix))]
fn kill_group(_pid: i32) {}

/// Write the host's source into `data/host-<hash>`: a new version never overwrites one that still runs.
fn unpack(data: &Path) -> std::io::Result<PathBuf> {
    let hash = SOURCE.iter().fold(Sha256::new(), |h, (n, s)| h.chain_update(n).chain_update(s)).finalize();
    let name: String = hash.iter().take(6).map(|b| format!("{b:02x}")).collect();
    let dir = data.join(format!("host-{name}"));
    private_dir(&dir)?;
    for (name, source) in SOURCE {
        put(&dir, name, source)?;
    }
    sweep(data, &dir);
    Ok(dir)
}
/// One file of ours in that folder, written only when it is not there as it should be.
fn put(dir: &Path, name: &str, source: &str) -> std::io::Result<PathBuf> {
    let file = dir.join(name);
    if !std::fs::read_to_string(&file).is_ok_and(|have| have == source) {
        let new = dir.join(format!(".{name}.{}", uuid::Uuid::new_v4().simple()));
        std::fs::write(&new, source)?;
        std::fs::rename(&new, &file)?;
    }
    Ok(file)
}
/// [`SCREEN`] as a file for `omp --extension`.
pub(crate) fn screen(data: &Path) -> std::io::Result<PathBuf> {
    let dir = data.join("screen");
    private_dir(&dir)?;
    put(&dir, "model-address.ts", SCREEN)
}

/// Sources of earlier versions, unused for a day. A host reads its source when it starts, so one that runs does not need
/// the files any more; another server on this folder may just be starting one.
fn sweep(data: &Path, ours: &Path) {
    const OLD: Duration = Duration::from_secs(24 * 3600);
    let _ = std::fs::File::open(ours).and_then(|d| d.set_modified(std::time::SystemTime::now()));
    for e in std::fs::read_dir(data).into_iter().flatten().flatten() {
        let named = e.file_name().to_str().is_some_and(|n| n.strip_prefix("host-").is_some_and(|h| h.len() == 12));
        let old = e.metadata().is_ok_and(|m| m.is_dir() && m.modified().is_ok_and(|t| t.elapsed().is_ok_and(|a| a > OLD)));
        if named && old && e.path() != ours {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

pub(crate) fn private_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Pictures of a session lie beside omp's sessions (`blobs/`), where a terminal's omp looks for them too.
fn share_pictures(agent: &Path, sessions: &Path) -> std::io::Result<()> {
    let Some(theirs) = sessions.parent().map(|p| p.join("blobs")) else { return Ok(()) };
    std::fs::create_dir_all(&theirs)?;
    std::fs::create_dir_all(sessions)?;
    #[cfg(unix)]
    {
        let ours = agent.join("blobs");
        if ours.symlink_metadata().is_err() {
            std::os::unix::fs::symlink(&theirs, &ours)?;
        }
    }
    Ok(())
}

/// Not for omp and not for the commands it runs: keys (omp would quietly use one it finds) and what steers omp, bun or
/// this server.
fn is_ours(name: &str) -> bool {
    let n = name.to_ascii_uppercase();
    purr_engine::is_model_key(&n)
        || ["PI_", "OMP_", "BUN_", "NODE_", "PURRBOT_", "PURRCLAWS_", "ANTHROPIC_", "OPENAI_", "CLAUDE_"].iter().any(|p| n.starts_with(p))
        || ["_KEY", "_TOKEN", "_SECRET", "_PASSWORD", "_CREDENTIALS"].iter().any(|s| n.ends_with(s))
        || n.contains("API_KEY")
}

pub(crate) fn environment() -> Vec<(OsString, OsString)> {
    std::env::vars_os().filter(|(k, _)| !is_ours(&k.to_string_lossy())).collect()
}

/// The next line without its end; `None` at the end of the stream; an error when it is longer than `max`.
async fn next_line(r: &mut (impl AsyncBufRead + Unpin), max: usize) -> std::io::Result<Option<Vec<u8>>> {
    let mut line = Vec::new();
    let n = r.take(max as u64 + 1).read_until(b'\n', &mut line).await?;
    if n == 0 {
        return Ok(None);
    }
    if line.last() == Some(&b'\n') {
        line.pop();
        Ok(Some(line))
    } else if line.len() > max {
        Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "a line without an end"))
    } else {
        Ok(None) // it died in the middle of a word
    }
}

impl Launch {
    fn command(&self, omp: &Program) -> std::io::Result<Command> {
        private_dir(&self.data)?;
        let agent = self.data.join("agent");
        private_dir(&agent)?;
        share_pictures(&agent, &self.sessions)?;
        let mut c = match &self.instead {
            Some(cmd) => {
                let mut c = Command::new(&cmd[0]);
                c.args(&cmd[1..]);
                c
            }
            None => {
                let dir = match &self.source {
                    Some(dir) => dir.clone(),
                    None => unpack(&self.data)?,
                };
                let mut c = Command::new(&omp.bun);
                // no .env and no bunfig.toml of the folder it stands in is read (a bunfig.toml can load any code first),
                // and no package is fetched
                c.args(["--no-env-file", "--config=/dev/null", "--no-install"]).arg(dir.join("host.ts")).arg(&omp.package);
                c
            }
        };
        c.env_clear()
            .envs(environment())
            .env("PI_CODING_AGENT_DIR", &agent)
            .env("PI_NO_TITLE", "1")
            // what bun keeps there it later runs: not where others may write what the source may not be written to
            .env("BUN_RUNTIME_TRANSPILER_CACHE_PATH", self.source.as_ref().map_or_else(|| self.data.join("bun"), |_| "0".into()))
            .current_dir(&agent)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        // a group of its own: Ctrl-C is for the server, which then lets it end in order
        #[cfg(unix)]
        c.process_group(0);
        Ok(c)
    }

    async fn start(&self, omp: &Program, key: Option<&str>) -> Result<Arc<Host>, String> {
        let pass = self.door.as_ref().and_then(|d| (d.pass)(None));
        // with a door the key itself never goes in, not even when there is no pass
        let keys = Keys::zai(if self.door.is_some() { pass.as_ref().map(|p| p.token.as_str()) } else { key });
        // a process, on purpose: omp is TypeScript and cannot be linked; this one serves every turn
        let (how, with) = (self.clone(), omp.clone());
        let command = tokio::task::spawn_blocking(move || how.command(&with)).await.unwrap_or_else(|e| Err(e.into()));
        let begin = |mut c: Command| match &self.start {
            Some(start) => (start.0)(&mut c),
            None => c.spawn(),
        };
        let mut child = command.and_then(begin).map_err(|e| {
            format!("omp's host did not start ({}): {e}", self.instead.as_ref().map_or(omp.bun.as_path(), |c| Path::new(&c[0])).display())
        })?;
        let watched = purr_guard::watch(child.id());
        let (Some(mut stdin), Some(stdout), Some(stderr)) = (child.stdin.take(), child.stdout.take(), child.stderr.take()) else {
            return Err("omp's host has no pipes".into());
        };
        let (orders, mut queue) = mpsc::unbounded_channel::<Vec<u8>>();
        let (stop, stopped) = watch::channel(None);
        let host = Arc::new(Host {
            version: OnceLock::new(),
            orders,
            turns: Mutex::default(),
            leaving: Mutex::default(),
            replies: Mutex::default(),
            commands: Mutex::default(),
            keys: Mutex::new(keys.clone()),
            pass: Mutex::new(pass),
            next: AtomicU64::new(1),
            dead: AtomicBool::new(false),
            reason: Mutex::default(),
            last_words: Mutex::default(),
            stop,
            heard: Mutex::new(Instant::now()),
            wanted: Mutex::new(Instant::now()),
        });
        host.send(&Order::Init {
            sessions: self.sessions.clone(),
            keys,
            door: self.door.as_ref().map(|d| (d.address)()),
            closed: self.closed.clone(),
        });
        tokio::spawn(async move {
            while let Some(line) = queue.recv().await {
                if stdin.write_all(&line).await.is_err() || stdin.flush().await.is_err() {
                    break;
                }
            }
            // the queue closes when the last Host is dropped: stdin closes, the host sees it and goes
        });
        let mut out = BufReader::with_capacity(1 << 16, stdout);
        // read from the start: omp may say more while it loads than the pipe holds, and would stand still
        let noting = tokio::spawn(note(Arc::downgrade(&host), BufReader::new(stderr)));
        let hello = async {
            loop {
                match next_line(&mut out, LINE).await {
                    Ok(Some(l)) => match serde_json::from_slice::<News>(&l) {
                        Ok(News::Ready { version, ms }) => return Ok((version, ms)),
                        Ok(News::Broken { error }) => return Err(error),
                        _ => {}
                    },
                    Ok(None) => return Err("it stopped while omp was loading".into()),
                    Err(e) => return Err(e.to_string()),
                }
            }
        };
        match tokio::time::timeout(self.patience.start, hello).await {
            Ok(Ok((version, ms))) => {
                tracing::debug!("omp {version} loaded in {ms} ms");
                let _ = host.version.set(version);
            }
            bad => {
                let why = match bad {
                    Ok(Err(e)) => e,
                    _ => format!("omp did not load in {} s", self.patience.start.as_secs()),
                };
                let _ = child.kill().await;
                let _ = tokio::time::timeout(Duration::from_millis(500), noting).await;
                let last = lock(&host.last_words).back().map(|l| format!(" ({})", l.trim())).unwrap_or_default();
                return Err(host.clean(&format!("omp's host did not start: {why}{last}")));
            }
        }
        tokio::spawn(listen(Arc::downgrade(&host), out));
        tokio::spawn(watch_over(Arc::downgrade(&host), child, stopped, self.patience, watched));
        Ok(host)
    }
}

type Weak = std::sync::Weak<Host>;

/// Everything the host says, to whom it belongs. This never waits for a turn: a slow reader holds up nobody else.
async fn listen(host: Weak, mut out: impl AsyncBufRead + Unpin) {
    loop {
        let line = next_line(&mut out, LINE).await;
        let Some(h) = host.upgrade() else { return };
        match line {
            Ok(Some(l)) => match serde_json::from_slice::<News>(&l) {
                Ok(n) => h.take(n, l.len()),
                Err(e) => tracing::warn!("omp's host said something unknown: {e}"),
            },
            Ok(None) => return h.kill("omp's host stopped"),
            Err(e) => return h.kill(&format!("omp's host said {e}")),
        }
    }
}

async fn note(host: Weak, mut err: impl AsyncBufRead + Unpin) {
    loop {
        let l = match next_line(&mut err, 1 << 20).await {
            Ok(Some(l)) => l,
            // too long to keep; but somebody has to go on reading, or the host stands still
            Err(e) if e.kind() == std::io::ErrorKind::InvalidData => continue,
            _ => return,
        };
        let Some(h) = host.upgrade() else { return };
        let line: String = h.clean(&String::from_utf8_lossy(&l)).chars().take(500).collect();
        if line.trim().is_empty() {
            continue;
        }
        tracing::warn!("omp's host: {line}");
        let mut w = lock(&h.last_words);
        w.push_back(line);
        if w.len() > 20 {
            w.pop_front();
        }
    }
}

/// Owns the process: waits for its end, ends it when told, and when it is stuck.
async fn watch_over(
    host: Weak,
    mut child: Child,
    mut stopped: watch::Receiver<Option<String>>,
    how: Patience,
    _watched: purr_guard::Watched,
) {
    let patience = how.answer;
    let mut tick = tokio::time::interval((patience / 3).min(how.idle));
    let mut pinged = 0u64;
    let end = loop {
        tokio::select! {
            r = child.wait() => break match r {
                Ok(s) => format!("omp's host stopped ({s})"),
                Err(e) => format!("omp's host is lost: {e}"),
            },
            r = stopped.changed() => {
                let why = stopped.borrow().clone();
                if r.is_err() {
                    // nobody holds the host any more: its stdin is closed; it has a moment to go by itself
                    if tokio::time::timeout(Duration::from_secs(3), child.wait()).await.is_err() {
                        let _ = child.kill().await;
                    }
                    return;
                }
                let why = why.unwrap_or_default();
                // it may be on its way out already: then its own end says more
                let gone = tokio::time::timeout(Duration::from_millis(200), child.wait()).await;
                let _ = child.kill().await;
                break match gone {
                    Ok(Ok(s)) => format!("{why} ({s})"),
                    _ => why,
                };
            }
            _ = tick.tick() => {
                let Some(h) = host.upgrade() else { continue };
                h.go_if_idle(how.idle);
                let busy = !lock(&h.turns).is_empty() || !lock(&h.replies).is_empty();
                let quiet = lock(&h.heard).elapsed();
                if !busy || quiet < patience / 3 {
                    pinged = 0;
                    continue;
                }
                if pinged > 0 && quiet >= patience {
                    let _ = child.kill().await;
                    break format!("omp's host did not answer for {} s and was stopped", quiet.as_secs());
                }
                pinged += 1;
                h.send(&Order::Ping { id: 0 });
            }
        }
    };
    if let Some(h) = host.upgrade() {
        // what it wrote last often says why
        tokio::time::sleep(Duration::from_millis(30)).await;
        let last = lock(&h.last_words).back().cloned().filter(|l| !l.starts_with("omp ")).map(|l| format!(": {l}")).unwrap_or_default();
        if end.starts_with(IDLE) {
            tracing::debug!("{end}");
        } else {
            tracing::warn!("{end}{last}");
        }
        h.bury(format!("{end}{last}"));
    }
}

/// The one host there is, started when needed.
#[derive(Default)]
pub struct Keeper {
    now: tokio::sync::Mutex<Option<Arc<Host>>>,
    /// hosts that hold a turn which does not end. They get no new one and go when their other turns are over
    old: Mutex<Vec<Arc<Host>>>,
    starts: Mutex<VecDeque<Instant>>,
    closing: CancellationToken,
}

impl Keeper {
    /// The running host, or a new one.
    pub async fn host(self: &Arc<Self>, how: &Launch, omp: Program, key: Option<Hidden>) -> Result<Arc<Host>, String> {
        let (me, how) = (self.clone(), how.clone());
        // in a task of its own: a turn that is stopped while omp loads must not take the start with it. The next turn
        // waits for the same start, and it counts once
        let start = tokio::spawn(async move {
            tokio::select! {
                biased;
                _ = me.closing.cancelled() => Err("the server is going down".into()),
                h = me.get(&how, &omp, key.as_ref().map(|k| k.0.as_str())) => h,
            }
        });
        start.await.unwrap_or_else(|e| Err(format!("omp's host did not start: {e}")))
    }
    async fn get(&self, how: &Launch, omp: &Program, key: Option<&str>) -> Result<Arc<Host>, String> {
        let mut now = self.now.lock().await;
        if let Some(h) = now.clone() {
            h.want();
            let dead = h.holds_a_dead_turn(how.patience.stop);
            if dead {
                self.retire(h.clone());
            }
            // one that is about to go is no host for a new turn, and two must not write one session
            while h.alive() && !h.usable() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            if h.usable() && !dead {
                h.set_key(key);
                return Ok(h);
            }
            *now = None;
        }
        {
            let mut s = lock(&self.starts);
            while s.front().is_some_and(|t| t.elapsed() > Duration::from_secs(60)) {
                s.pop_front();
            }
            if s.len() >= how.patience.starts {
                let wait = 60 - s.front().map_or(0, |t| t.elapsed().as_secs().min(59));
                return Err(format!("omp's host stopped {} times in a minute: it is started again in {wait} s", s.len()));
            }
            s.push_back(Instant::now());
        }
        let h = how.start(omp, key).await?;
        *now = Some(h.clone());
        Ok(h)
    }
    /// This host gets no new turn. It goes as soon as nobody listens to it: at once, when the dead turn is alone in it.
    fn retire(&self, h: Arc<Host>) {
        const WHY: &str = "omp's host did not stop a turn and was stopped itself";
        if lock(&h.turns).is_empty() {
            return h.kill(WHY);
        }
        lock(&self.old).push(h.clone());
        tokio::spawn(async move {
            while h.alive() && !lock(&h.turns).is_empty() {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            h.kill(WHY);
        });
    }
    /// The hosts that run now: one, unless an older one still ends its turns.
    pub fn running(&self) -> Vec<Arc<Host>> {
        let now = self.now.try_lock().ok().and_then(|n| n.clone()).filter(|h| h.usable());
        let mut old = lock(&self.old);
        old.retain(|h| h.alive());
        now.into_iter().chain(old.iter().cloned()).collect()
    }
    /// No more hosts; the one that runs ends its turns and goes.
    pub async fn close(&self) {
        self.closing.cancel();
        let mut all = std::mem::take(&mut *lock(&self.old));
        all.extend(self.now.lock().await.take());
        futures::future::join_all(all.iter().filter(|h| h.alive()).map(|h| async move {
            for turn in lock(&h.turns).keys() {
                h.send(&Order::Cancel { turn: *turn });
            }
            let started = Instant::now();
            while h.alive() && !lock(&h.turns).is_empty() && started.elapsed() < Duration::from_millis(1500) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            h.kill("the server is going down");
            while h.alive() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }))
        .await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_key_and_nothing_that_steers_us_goes_to_omp() {
        for n in [
            "ZAI_API_KEY",
            "GITHUB_TOKEN",
            "PI_CODING_AGENT_DIR",
            "omp_profile",
            "PURRBOT_PORT",
            "MY_PASSWORD",
            "BUN_OPTIONS",
            "ANTHROPIC_BASE_URL",
            "AWS_BEARER_TOKEN_BEDROCK",
        ] {
            assert!(is_ours(n), "{n}");
        }
        for n in ["PATH", "HOME", "LANG", "GOPATH", "SSH_AUTH_SOCK", "KEYBOARD"] {
            assert!(!is_ours(n), "{n}");
        }
    }

    #[test]
    fn the_source_is_written_once_and_repaired() {
        let d = tempfile::tempdir().unwrap();
        let dir = unpack(d.path()).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("host.ts")).unwrap(), SOURCE[0].1);
        std::fs::write(dir.join("gate.ts"), "nothing asks").unwrap();
        assert_eq!(unpack(d.path()).unwrap(), dir);
        assert_eq!(std::fs::read_to_string(dir.join("gate.ts")).unwrap(), SOURCE[1].1);
    }

    #[test]
    fn sources_of_earlier_versions_go_after_a_day() {
        let d = tempfile::tempdir().unwrap();
        let at = |n: &str, hours: u64| {
            let p = d.path().join(n);
            std::fs::create_dir(&p).unwrap();
            std::fs::write(p.join("host.ts"), "old").unwrap();
            let then = std::time::SystemTime::now() - Duration::from_secs(hours * 3600);
            std::fs::File::open(&p).unwrap().set_modified(then).unwrap();
            p
        };
        let (old, new, other) = (at("host-0123456789ab", 25), at("host-ba9876543210", 23), at("host-notes", 99));
        let ours = unpack(d.path()).unwrap();
        assert_eq!([&old, &new, &other, &ours].map(|p| p.exists()), [false, true, true, true]);
    }

    // behind the fence: the data folder is one every command of an agent writes
    #[test]
    fn a_host_with_its_own_source_takes_no_code_from_the_data_folder() {
        let d = tempfile::tempdir().unwrap();
        let (data, sealed) = (d.path().join("data"), d.path().join("sealed"));
        let mut launch = Launch {
            data: data.clone(),
            sessions: d.path().join("s/sessions"),
            instead: None,
            start: None,
            source: None,
            patience: Patience::default(),
            door: None,
            closed: vec![],
        };
        let omp = Program { bun: "bun".into(), package: "/opt/omp".into(), version: "omp".into() };
        let cache = |c: &Command| {
            let found = c.as_std().get_envs().find(|(k, _)| *k == "BUN_RUNTIME_TRANSPILER_CACHE_PATH");
            found.and_then(|(_, v)| v.map(|v| v.to_owned()))
        };
        let plain = launch.command(&omp).unwrap();
        assert_eq!(cache(&plain), Some(data.join("bun").into()));
        launch.source = Some(sealed.clone());
        let c = launch.command(&omp).unwrap();
        let args: Vec<_> = c.as_std().get_args().collect();
        // bun must read no bunfig.toml of the folder it stands in: it can load any code before the host
        assert_eq!(&args[..3], ["--no-env-file", "--config=/dev/null", "--no-install"]);
        assert_eq!(args[3], sealed.join("host.ts"));
        assert_eq!(cache(&c), Some("0".into()), "bun keeps no code anywhere");
    }

    #[tokio::test]
    async fn lines() {
        let mut r = BufReader::new(&b"one\ntwo\nhal"[..]);
        assert_eq!(next_line(&mut r, 10).await.unwrap().unwrap(), b"one");
        assert_eq!(next_line(&mut r, 10).await.unwrap().unwrap(), b"two");
        assert!(next_line(&mut r, 10).await.unwrap().is_none());
        assert!(next_line(&mut BufReader::new(&b"0123456789abc\n"[..]), 10).await.is_err());
    }
}
