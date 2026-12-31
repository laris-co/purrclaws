//! The page's Terminal view: a program in a pseudo-terminal, over a WebSocket.
//!
//! - One watcher per terminal: whoever opens it last has it, and the one before is told (`takenover`).
//! - The program outlives its watcher. What it wrote last is kept and drawn again when somebody comes back; when nobody
//!   does for `orphanSeconds`, it is ended.
//! - One writer per session: [`Terminals::is_running`] is what a chat turn asks first.
//!
//! What goes over the socket (the page and the iOS app speak it):
//!
//! | from the server | |
//! |---|---|
//! | binary | the program's output, as it wrote it |
//! | `{"type":"attached","fresh","pid","command"}` | first, once |
//! | `{"type":"exit","code"}` | the program ended |
//! | `{"type":"takenover"}`, then close 4000 | another watcher has it now |
//! | close 4001 | the watcher read too slowly |
//! | close 4003 | the person may not come in any more (blocked, another role) |
//!
//! | from the page | |
//! |---|---|
//! | binary, or `{"type":"input","data"}` | typed |
//! | `{"type":"resize","cols","rows"}` | the size of its window |
//! | `{"type":"end"}` | end the program |
//!
//! A pseudo-terminal has blocking reads and writes only, so each terminal has three threads of its own (output, input, the
//! end) and none of the async runtime's. A program that writes faster than its watcher reads has to wait, as in any
//! terminal; a watcher that takes nothing for [`SLOW`] is dropped, so nothing piles up without end.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc as threads;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

use axum::extract::ws::{CloseFrame, Message, WebSocket};
use bytes::Bytes;
use futures::{SinkExt, StreamExt};
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize};
use rustix::process::{Pid, Signal, kill_process_group};
use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};
use tokio_util::task::TaskTracker;

use crate::App;
use crate::core::bus::BusEvent;
use crate::core::debug::now_ms;
use crate::engines::tickets::Ticket;
use crate::http::{Who, pass, users};
use crate::sessions::{catch_up, index, live, names, writer};
use crate::workspaces::config;

/// The last output that is kept, for whoever comes back.
const KEPT: usize = 512 * 1024;
/// Output on its way to a watcher: this many pieces of at most [`PIECE`] bytes.
const QUEUE: usize = 128;
const PIECE: usize = 16 * 1024;
/// Several small pieces go out as one message of about this size.
const MESSAGE: usize = 64 * 1024;
/// How long the program waits for a watcher that takes nothing.
const SLOW: Duration = Duration::from_secs(5);
/// Typed text that the program has not read yet. More than this is thrown away (and logged).
const MAX_TYPED: usize = 4 * 1024 * 1024;
/// A watcher that says nothing for this long, not even to a ping, is gone (a laptop that went to sleep).
const SILENT: Duration = Duration::from_secs(120);
const PING: Duration = Duration::from_secs(30);
/// How often it is asked whether the person at a terminal may still be there.
const STILL_IN: Duration = Duration::from_secs(1);
/// How long an engine may take to tell a session's history: one that hangs must hold up neither other terminals nor the
/// server's end.
pub(super) const HISTORY: Duration = Duration::from_secs(10);
/// From the polite signal to the one no program can ignore.
const PATIENCE: Duration = Duration::from_secs(3);

/// What a terminal runs. `env` is the program's whole environment, with a ticket for the model in it: it goes to the program
/// and nowhere else, so this type cannot be printed.
pub struct Order {
    /// a session id, `new:<folder>`, or `herdr:<pane>`: what GET /api/info shows
    pub key: String,
    /// tells two terminals with the same key apart (a new session on another engine)
    pub lane: String,
    pub session: Option<String>,
    pub cwd: PathBuf,
    pub argv: Vec<String>,
    pub env: BTreeMap<String, String>,
    /// the ticket in `env`: over when the program has ended
    pub ticket: Option<Ticket>,
    /// what its commands may ask this server; it ends with the program
    pub pass: Option<pass::Held>,
    /// the command as the page shows it
    pub label: String,
    pub cols: u16,
    pub rows: u16,
    /// it draws a whole screen and draws it again after a resize (herdr): old output for another width is no use then
    pub full_screen: bool,
}

/// A size a terminal can have, whatever was asked for.
pub fn size(cols: f64, rows: f64) -> (u16, u16) {
    let fit = |n: f64, low: f64, high: f64, none: u16| if n.is_finite() && n > 0.0 { n.clamp(low, high) as u16 } else { none };
    (fit(cols, 20.0, 1000.0, 100), fit(rows, 5.0, 500.0, 30))
}

enum Typed {
    Bytes(Vec<u8>),
    /// The program ended: nothing is typed any more, and its thread goes
    End,
    /// Enter, a moment after the text, so the program takes the text as typed
    Enter,
}

enum Out {
    Bytes(Bytes),
    Exit(i32),
}

/// Why a watcher has to go.
enum Gone {
    TakenOver,
    Slow,
    /// blocked, or no admin any more
    Out,
}

struct Owner {
    id: u64,
    out: mpsc::Sender<Out>,
    gone: mpsc::UnboundedSender<Gone>,
}

#[derive(Default)]
struct State {
    kept: VecDeque<u8>,
    /// the oldest output is no longer there
    cut: bool,
    owner: Option<Owner>,
    /// counts how often somebody came or left: an old timer sees that it is not its turn any more
    turns: u64,
    cols: u16,
    rows: u16,
    /// the program takes pasted text as one piece (it switched bracketed paste on)
    pastes: bool,
}

/// Where a piece of output goes: the watcher's number and its queue.
type Address = (u64, mpsc::Sender<Out>);
impl State {
    fn address(&self) -> Option<Address> {
        self.owner.as_ref().map(|w| (w.id, w.out.clone()))
    }
}

struct Term {
    key: String,
    lane: String,
    session: Option<String>,
    pid: u32,
    started_at: u64,
    full_screen: bool,
    master: Mutex<Box<dyn MasterPty + Send>>,
    input: threads::Sender<Typed>,
    waiting: AtomicUsize,
    read: AtomicU64,
    state: Mutex<State>,
    /// its process is gone (its last output may still be on the way): the number may belong to another one now
    reaped: AtomicBool,
    exit: watch::Sender<Option<i32>>,
    ticket: Mutex<Option<Ticket>>,
    runtime: tokio::runtime::Handle,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

#[derive(Default)]
pub struct Terminals {
    all: Mutex<HashMap<String, Arc<Term>>>,
    /// sessions whose terminal is about to start, or whose last words are written down: a chat turn has to wait for both.
    /// One may be in here twice
    held: Mutex<Vec<String>>,
    /// one start at a time for a lane and for a session, so two pages that open the same one get the same terminal.
    /// Different ones start at the same time
    turns: Mutex<HashMap<String, Weak<tokio::sync::Mutex<()>>>>,
    /// every start under way holds it: the server's end waits for them
    starting: tokio::sync::RwLock<()>,
    stopping: AtomicBool,
    /// what was said in ended terminals, on its way into the transcripts
    writing: TaskTracker,
    next: AtomicU64,
}

impl Terminals {
    /// The one that runs this session, in whatever lane: it may have been opened as a new one.
    fn find(&self, session: &str) -> Option<Arc<Term>> {
        lock(&self.all).values().find(|t| t.session.as_deref() == Some(session) && t.runs()).cloned()
    }
    /// Wait for whoever starts a terminal under this name. Names nobody holds any more are forgotten.
    async fn turn(&self, name: &str) -> tokio::sync::OwnedMutexGuard<()> {
        let one = {
            let mut all = lock(&self.turns);
            all.retain(|_, w| w.strong_count() > 0);
            all.get(name).and_then(Weak::upgrade).unwrap_or_else(|| {
                let one = Arc::default();
                all.insert(name.into(), Arc::downgrade(&one));
                one
            })
        };
        one.lock_owned().await
    }
    pub(super) fn has_lane(&self, lane: &str) -> bool {
        lock(&self.all).get(lane).is_some_and(|t| t.runs())
    }

    /// Does a terminal of ours run this session?
    pub fn is_running(&self, session: &str) -> bool {
        lock(&self.held).iter().any(|s| s == session) || self.find(session).is_some()
    }

    /// When this terminal has ended, what was said in it goes into our transcript. The session counts as running until
    /// then: a chat turn must not write between, and the page loads the history once more when its writer is gone.
    fn writes_down(&self, app: &Arc<App>, t: &Arc<Term>) {
        let (app, t) = (app.clone(), t.clone());
        // before the task runs: a program that ends at once leaves no gap
        let held = Held::hold(&app, t.session.as_deref());
        self.writing.spawn(async move {
            if let Some(s) = &t.session {
                catch_up::away(&app, s).await;
            }
            let _ = t.exit.subscribe().wait_for(Option::is_some).await;
            if let Some(s) = &t.session {
                let said = tokio::time::timeout(app.settings.limit(HISTORY), catch_up::back(&app, s)).await;
                t.log(
                    &app,
                    "term.said",
                    json!({ "messages": said.as_ref().ok(), "error": said.is_err().then_some("no answer from its engine") }),
                );
                index::touch(&app, vec![s.clone()]).await;
                // a talk that began here is only its engine's: the engines are asked again, so that the History has it now
                // and not at the next full look (#59)
                if index::get(&app, s).await.is_none() {
                    index::rebuild(&app).await;
                }
            }
            drop(held);
            t.tell(&app);
        });
    }

    /// Type a line into the terminal that runs this session. False: there is none.
    pub fn type_line(&self, session: &str, text: &str) -> bool {
        let Some(t) = self.find(session) else { return false };
        // a bot's words come here too: nothing in them may be a key
        let text = live::typeable(text).replace('\t', " ");
        let text = text.trim();
        if text.is_empty() {
            return false;
        }
        // Enter inside a message would send it in pieces: a program that knows pasted text gets it as one
        let typed = if text.contains('\n') && lock(&t.state).pastes { format!("\x1b[200~{text}\x1b[201~") } else { text.into() };
        t.type_in(Typed::Bytes(typed.into_bytes())) && t.type_in(Typed::Enter)
    }

    /// `terminals` in GET /api/info.
    pub fn view(&self) -> Value {
        let mut all: Vec<Arc<Term>> = lock(&self.all).values().cloned().collect();
        all.sort_by_key(|t| (t.started_at, t.pid));
        all.iter()
            .map(|t| {
                let code = *t.exit.borrow();
                json!({ "key": t.key, "running": code.is_none(), "exitCode": code, "attached": lock(&t.state).owner.is_some(), "startedAt": t.started_at })
            })
            .collect()
    }

    /// End every terminal, and start no new one: the server is going down.
    pub fn stop_all(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        for t in lock(&self.all).values() {
            t.stop();
        }
    }

    /// Wait until every terminal has ended (after [`Self::stop_all`]).
    pub async fn stopped(&self) {
        // a start that was under way when the server was told to stop
        let _none_starts = tokio::time::timeout(PATIENCE, self.starting.write()).await;
        self.stop_all();
        let all: Vec<Arc<Term>> = lock(&self.all).values().cloned().collect();
        let over = futures::future::join_all(all.iter().map(|t| async {
            let _ = t.exit.subscribe().wait_for(Option::is_some).await;
        }));
        let _ = tokio::time::timeout(PATIENCE + Duration::from_secs(2), over).await;
        self.writing.close();
        let _ = tokio::time::timeout(Duration::from_secs(3), self.writing.wait()).await;
    }
}

/// Holds a session for a terminal while it starts, and while what was said in it is written down.
struct Held(Arc<App>, Option<String>);
impl Held {
    fn hold(app: &Arc<App>, session: Option<&str>) -> Self {
        if let Some(s) = session {
            lock(&app.terminals.held).push(s.into());
        }
        Self(app.clone(), session.map(String::from))
    }
}
impl Drop for Held {
    fn drop(&mut self) {
        if let Some(s) = &self.1 {
            let mut held = lock(&self.0.terminals.held);
            if let Some(n) = held.iter().position(|x| x == s) {
                held.swap_remove(n);
            }
        }
    }
}

impl Term {
    fn runs(&self) -> bool {
        self.exit.borrow().is_none()
    }

    fn log(&self, app: &App, kind: &str, mut data: Value) {
        data["pid"] = json!(self.pid);
        app.log.add(kind, self.session.as_deref(), data);
    }

    /// Pages that show this session ask again who writes it.
    fn tell(&self, app: &App) {
        if let Some(s) = &self.session {
            app.bus.emit(BusEvent::Sessions { ids: vec![s.clone()] });
        }
    }

    /// Start the program. Blocking (fork and exec): not for the async runtime.
    fn start(app: &Arc<App>, o: Order, runtime: tokio::runtime::Handle) -> anyhow::Result<Arc<Self>> {
        let pair = portable_pty::native_pty_system().openpty(pty_size(o.cols, o.rows))?;
        let mut c = CommandBuilder::new(o.argv.first().map(String::as_str).unwrap_or_default());
        c.args(o.argv.iter().skip(1));
        c.cwd(&o.cwd);
        c.env_clear();
        for (k, v) in &o.env {
            c.env(k, v);
        }
        c.env("TERM", "xterm-256color");
        c.env("COLORTERM", "truecolor");
        // before the program: what can fail here must not leave one behind
        let (output, typing) = (pair.master.try_clone_reader()?, pair.master.take_writer()?);
        let child = pair.slave.spawn_command(c)?;
        // our end of the program's side: while it is open, the end of the output never comes
        drop(pair.slave);
        let (input, typed) = threads::channel();
        let t = Arc::new(Self {
            key: o.key,
            lane: o.lane,
            session: o.session,
            pid: child.process_id().unwrap_or_default(),
            started_at: now_ms(),
            full_screen: o.full_screen,
            master: Mutex::new(pair.master),
            input,
            waiting: AtomicUsize::new(0),
            read: AtomicU64::new(0),
            state: Mutex::new(State { cols: o.cols, rows: o.rows, ..Default::default() }),
            reaped: AtomicBool::new(false),
            exit: watch::channel(None).0,
            ticket: Mutex::new(o.ticket),
            runtime,
        });
        t.log(app, "term.spawn", json!({ "command": o.label, "cwd": o.cwd, "cols": o.cols, "rows": o.rows }));

        if let Err(e) = t.attend(app, child, o.pass, output, typing, typed) {
            // no thread to be had: nobody would see this program or could end it
            t.signal(Signal::KILL);
            return Err(e.into());
        }
        Ok(t)
    }

    /// The three threads of a program: its output, its input, its end.
    fn attend(
        self: &Arc<Self>,
        app: &Arc<App>,
        mut child: Box<dyn Child + Send + Sync>,
        pass: Option<pass::Held>,
        output: Box<dyn Read + Send>,
        typing: Box<dyn Write + Send>,
        typed: threads::Receiver<Typed>,
    ) -> std::io::Result<()> {
        let (done, output_done) = threads::channel::<()>();
        let me = self.clone();
        let a = app.clone();
        std::thread::Builder::new().name("term-out".into()).spawn(move || {
            me.read_output(&a, output);
            drop(done);
        })?;
        // it holds the terminal weakly: when nobody else has it, there is nothing left to type
        let me = Arc::downgrade(self);
        std::thread::Builder::new().name("term-in".into()).spawn(move || write_input(&me, typing, typed))?;
        let me = self.clone();
        let a = app.clone();
        // it leads a session: when the server is killed, that ends with all its jobs
        let watched = purr_guard::watch(child.process_id());
        std::thread::Builder::new().name("term-end".into()).spawn(move || {
            let code = child.wait().map(|s| exit_code(&s)).unwrap_or(1);
            drop(pass);
            me.reaped.store(true, Ordering::SeqCst);
            drop(watched);
            // what it left running has no more use for it
            lock(&me.ticket).take();
            // what it wrote last comes before the news that it ended. Something it left running may keep the output open:
            // then the end is when nothing more comes
            let (mut seen, mut held) = (me.read.load(Ordering::Relaxed), false);
            while let Err(threads::RecvTimeoutError::Timeout) = output_done.recv_timeout(Duration::from_millis(300)) {
                let now = me.read.load(Ordering::Relaxed);
                if std::mem::replace(&mut seen, now) == now {
                    held = true;
                    break;
                }
            }
            // the thread that types goes, but only when the output is over: closing its end of the terminal types a new
            // line and an end of input, which a page would see
            if !held {
                let _ = me.input.send(Typed::End);
            }
            me.exit.send_replace(Some(code));
            me.log(&a, "term.exit", json!({ "code": code, "ranMs": now_ms().saturating_sub(me.started_at) }));
            let to = lock(&me.state).address();
            me.deliver(&a, to, Out::Exit(code));
            me.tell(&a);
        })?;
        Ok(())
    }

    fn read_output(self: &Arc<Self>, app: &Arc<App>, mut from: Box<dyn Read + Send>) {
        let mut buf = vec![0; PIECE];
        loop {
            // Linux says EIO when the program's side is closed, macOS says 0
            let n = match from.read(&mut buf) {
                Ok(0) => return,
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => return,
            };
            // kept and addressed in one step: a watcher who comes in between gets this piece once, not twice and not never
            let to = self.keep(&buf[..n]);
            self.deliver(app, to, Out::Bytes(Bytes::copy_from_slice(&buf[..n])));
            self.read.fetch_add(n as u64, Ordering::Relaxed);
        }
    }

    fn keep(&self, b: &[u8]) -> Option<Address> {
        const PASTES: &[u8] = b"\x1b[?2004h";
        let mut s = lock(&self.state);
        s.kept.extend(b);
        if !s.pastes {
            // it may have come in two pieces: look a little further back than this one
            let from = s.kept.len().saturating_sub(b.len() + PASTES.len());
            let tail: Vec<u8> = s.kept.range(from..).copied().collect();
            s.pastes = tail.windows(PASTES.len()).any(|w| w == PASTES);
        }
        let over = s.kept.len().saturating_sub(KEPT);
        if over > 0 {
            s.kept.drain(..over);
            s.cut = true;
        }
        s.address()
    }

    /// Give a piece to the watcher, in order. Waits while its queue is full, but not for ever. Only for our own threads.
    /// No lock is held meanwhile: somebody else may take over.
    fn deliver(self: &Arc<Self>, app: &Arc<App>, to: Option<Address>, mut o: Out) {
        let Some((id, out)) = to else { return };
        let since = Instant::now();
        while let Err(mpsc::error::TrySendError::Full(back)) = out.try_send(o) {
            if since.elapsed() > SLOW {
                return self.leave(app, id, Some(Gone::Slow));
            }
            o = back;
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn type_in(&self, t: Typed) -> bool {
        let n = if let Typed::Bytes(b) = &t { b.len() } else { 1 };
        if self.waiting.fetch_add(n, Ordering::Relaxed) + n > MAX_TYPED || self.input.send(t).is_err() {
            self.waiting.fetch_sub(n, Ordering::Relaxed);
            return false;
        }
        true
    }

    fn resize(&self, cols: u16, rows: u16) {
        if self.runs() {
            let _ = lock(&self.master).resize(pty_size(cols, rows));
        }
    }

    /// Ask the program to end; one that does not listen is ended the hard way a little later.
    fn stop(self: &Arc<Self>) {
        self.signal(Signal::TERM);
        let t = self.clone();
        self.runtime.spawn(async move {
            tokio::time::sleep(PATIENCE).await;
            t.signal(Signal::KILL);
        });
    }

    // to its whole group: the program leads a session of its own, so its process id is the group's
    fn signal(&self, s: Signal) {
        if let Some(pid) = i32::try_from(self.pid).ok().filter(|p| *p > 1).and_then(Pid::from_raw)
            && !self.reaped.load(Ordering::SeqCst)
        {
            let _ = kill_process_group(pid, s);
        }
    }

    /// This watcher is gone. When nobody comes back in time, the program is ended.
    fn leave(self: &Arc<Self>, app: &Arc<App>, id: u64, why: Option<Gone>) {
        let turn = {
            let mut s = lock(&self.state);
            if s.owner.as_ref().is_none_or(|w| w.id != id) {
                return;
            }
            if let (Some(w), Some(g)) = (s.owner.take(), why) {
                match g {
                    Gone::Slow => self.log(app, "term.slow", json!({ "waitedMs": SLOW.as_millis() as u64 })),
                    Gone::Out => self.log(app, "term.signed-out", json!({})),
                    Gone::TakenOver => {}
                }
                let _ = w.gone.send(g);
            }
            s.turns += 1;
            s.turns
        };
        let wait = Duration::from_secs(config::read(app).orphan_seconds.unwrap_or(30));
        self.log(app, "term.detach", json!({ "orphanKillInMs": self.runs().then_some(wait.as_millis() as u64) }));
        if self.runs() {
            let (t, app) = (self.clone(), app.clone());
            self.runtime.spawn(async move {
                tokio::time::sleep(wait).await;
                if lock(&t.state).turns == turn && t.runs() {
                    t.log(&app, "term.orphan-kill", json!({ "idleMs": wait.as_millis() as u64 }));
                    t.stop();
                }
            });
        }
    }
}

fn pty_size(cols: u16, rows: u16) -> PtySize {
    PtySize { cols, rows, pixel_width: 0, pixel_height: 0 }
}

/// The code a shell would show: 128 and the signal's number when a signal ended it (143: asked to end).
fn exit_code(s: &portable_pty::ExitStatus) -> i32 {
    // the library gives the signal's name only ("Terminated", on macOS "Terminated: 15")
    match s.signal() {
        None => s.exit_code() as i32,
        Some(n) => {
            let known = [
                ("Hangup", 1),
                ("Interrupt", 2),
                ("Quit", 3),
                ("Abort", 6),
                ("Killed", 9),
                ("Segmentation", 11),
                ("Broken pipe", 13),
                ("Terminated", 15),
            ];
            // one of the rare others: it failed, and nobody asked it to end
            known.iter().find(|(k, _)| n.starts_with(k)).map_or(1, |k| 128 + k.1)
        }
    }
}

fn write_input(t: &std::sync::Weak<Term>, mut to: Box<dyn Write + Send>, typed: threads::Receiver<Typed>) {
    while let Ok(x) = typed.recv() {
        let (n, ok) = match x {
            Typed::End => return,
            Typed::Bytes(b) => (b.len(), to.write_all(&b)),
            Typed::Enter => {
                std::thread::sleep(Duration::from_millis(60));
                (1, to.write_all(b"\r"))
            }
        };
        let Some(t) = t.upgrade() else { return };
        t.waiting.fetch_sub(n, Ordering::Relaxed);
        if ok.is_err() {
            return;
        }
    }
}

/// One watcher's side of a terminal.
struct Seat {
    term: Arc<Term>,
    id: u64,
    fresh: bool,
    /// what was written before it came
    before: Vec<u8>,
    out: mpsc::Receiver<Out>,
    gone: mpsc::UnboundedReceiver<Gone>,
}

/// Take a seat at the terminal of this order: the one that runs already, else a new one.
async fn sit(app: &Arc<App>, o: Order) -> anyhow::Result<Seat> {
    let all = &app.terminals;
    let (cols, rows) = (o.cols, o.rows);
    let going = all.starting.read().await;
    // the lane first, then the session, so two never wait for each other
    let lane = all.turn(&o.lane).await;
    let session = match o.session.as_deref().filter(|s| *s != o.lane) {
        Some(s) => Some(all.turn(s).await),
        None => None,
    };
    anyhow::ensure!(!all.stopping.load(Ordering::SeqCst), "the server is stopping");
    let in_lane = lock(&all.all).get(&o.lane).filter(|t| t.runs()).cloned();
    let running = in_lane.or_else(|| all.find(o.session.as_deref()?));
    let fresh = running.is_none();
    let term = match running {
        Some(t) => t,
        None => {
            // first say that this session is ours, then look whether a chat turn has it: the other order would let both in
            let _held = Held::hold(app, o.session.as_deref());
            anyhow::ensure!(!o.session.as_deref().is_some_and(|s| app.chat.is_busy(s)), super::terminal_order::CHAT_RUNS);
            // what an engine keeps warm for this session lets go of it; only now no chat turn can warm it again
            if let Some(s) = &o.session {
                // or a pane it was opened in while this order was made
                if let Some(w) = writer::in_herdr(app, s, true).await {
                    anyhow::bail!(super::terminal_order::in_a_pane(&w.pane.unwrap_or_default()));
                }
                let all = app.engines.list();
                let _ = tokio::time::timeout(HISTORY, futures::future::join_all(all.iter().map(|e| e.release(s)))).await;
                names::keep_title(app, s).await;
            }
            let (a, rt) = (app.clone(), tokio::runtime::Handle::current());
            let t = tokio::task::spawn_blocking(move || Term::start(&a, o, rt)).await??;
            all.writes_down(app, &t);
            let mut m = lock(&all.all);
            // ended ones are told by GET /api/info for a while, then forgotten
            m.retain(|_, t| t.runs() || lock(&t.state).owner.is_some() || now_ms().saturating_sub(t.started_at) < 600_000);
            m.insert(t.lane.clone(), t.clone());
            drop(m);
            t.tell(app);
            t
        }
    };
    drop((session, lane, going));

    let (out, out_rx) = mpsc::channel(QUEUE);
    let (gone, gone_rx) = mpsc::unbounded_channel();
    let id = all.next.fetch_add(1, Ordering::Relaxed) + 1;
    let mut s = lock(&term.state);
    let same = (s.cols, s.rows) == (cols, rows);
    let was = s.owner.replace(Owner { id, out, gone });
    s.turns += 1;
    (s.cols, s.rows) = (cols, rows);
    let kept = s.kept.len();
    if term.full_screen && !fresh && !same {
        // drawn for another width, it would land scattered; the program draws its screen again after the resize below
        s.kept.clear();
        s.cut = false;
    }
    let mut before: Vec<u8> = s.kept.iter().copied().collect();
    if s.cut
        && let Some(n) = before.iter().take(4096).position(|b| *b == b'\n')
    {
        // the oldest line is only its second half, and perhaps the end of a colour code
        before.drain(..=n);
    }
    // a terminal that ended a moment ago still says so
    if let (Some(code), Some(w)) = (*term.exit.borrow(), &s.owner) {
        let _ = w.out.try_send(Out::Exit(code));
    }
    drop(s);
    term.log(
        app,
        "term.attach",
        json!({ "fresh": fresh, "cols": cols, "rows": rows, "keptBytes": kept, "tookOverFromAnotherView": was.is_some() }),
    );
    if let Some(w) = was {
        let _ = w.gone.send(Gone::TakenOver);
    }
    if !fresh && !same {
        let t = term.clone();
        tokio::spawn(async move {
            if t.full_screen {
                // two sizes, so it sees a change even when it has this one already
                t.resize((cols - 1).max(20), rows);
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
            t.resize(cols, rows);
        });
    }
    Ok(Seat { term, id, fresh, before, out: out_rx, gone: gone_rx })
}

/// Run a watcher's socket until it closes.
pub async fn watch(app: Arc<App>, who: Who, order: Order, mut socket: WebSocket) {
    let label = order.label.clone();
    let session = order.session.clone();
    let seat = match sit(&app, order).await {
        Ok(s) => s,
        Err(e) => {
            // the page has a terminal on the screen by now: the reason goes there
            app.log.add("term.failed", session.as_deref(), json!({ "command": label, "error": format!("{e:#}") }));
            let _ = socket.send(text(json!({ "type": "attached", "fresh": true, "pid": 0, "command": label }))).await;
            let _ = socket.send(Message::Binary(format!("\x1b[31m{e:#}\x1b[0m\r\n").into())).await;
            let _ = socket.send(text(json!({ "type": "exit", "code": 127 }))).await;
            let _ = socket.send(Message::Close(None)).await;
            return;
        }
    };
    let Seat { term, id, fresh, before, out, gone } = seat;
    let (sink, mut stream) = socket.split();
    let hello = json!({ "type": "attached", "fresh": fresh, "pid": term.pid, "command": label });
    let sending = send(sink, hello, before, out, gone);
    let reading = async {
        while let Ok(Some(Ok(m))) = tokio::time::timeout(SILENT, stream.next()).await {
            if lock(&term.state).owner.as_ref().is_none_or(|w| w.id != id) {
                continue; // somebody else has it now; the close is on its way
            }
            term.told(&app, m);
        }
    };
    // the socket stays open for hours: a block has to count here too, not only at the next request
    let staying = async {
        while users::still_in(&app, &who) {
            tokio::time::sleep(STILL_IN).await;
        }
        term.leave(&app, id, Some(Gone::Out));
        // the other side says goodbye
        std::future::pending::<()>().await;
    };
    tokio::select! { _ = sending => {}, _ = reading => {}, _ = staying => {} }
    term.leave(&app, id, None);
}

fn text(v: Value) -> Message {
    Message::Text(v.to_string().into())
}

type Sink = futures::stream::SplitSink<WebSocket, Message>;

async fn send(mut sink: Sink, hello: Value, before: Vec<u8>, mut out: mpsc::Receiver<Out>, mut gone: mpsc::UnboundedReceiver<Gone>) {
    let mut ping = tokio::time::interval_at(tokio::time::Instant::now() + PING, PING);
    if sink.send(text(hello)).await.is_err() {
        return;
    }
    let mut first: VecDeque<Message> = before.chunks(MESSAGE).map(|b| Message::Binary(Bytes::copy_from_slice(b))).collect();
    'watched: loop {
        // whoever has to go goes now, not after what is still queued for them
        let why = 'gone: {
            if first.is_empty() {
                tokio::select! {
                    biased;
                    g = gone.recv() => break 'gone g,
                    o = out.recv() => collect(o, &mut out, &mut first),
                    _ = ping.tick() => first.push_back(Message::Ping(Bytes::new())),
                }
            }
            let Some(m) = first.pop_front() else { return };
            tokio::select! {
                biased;
                g = gone.recv() => break 'gone g,
                r = sink.send(m) => if r.is_err() { return } else { continue 'watched },
            }
        };
        let mut last = Vec::new();
        let (code, reason) = match why {
            None => return,
            Some(Gone::Slow) => (4001, "too slow"),
            Some(Gone::Out) => (4003, "signed out"),
            Some(Gone::TakenOver) => {
                last.push(text(json!({ "type": "takenover" })));
                (4000, "taken over")
            }
        };
        last.push(Message::Close(Some(CloseFrame { code, reason: reason.into() })));
        let bye = async {
            for m in last {
                let _ = sink.send(m).await;
            }
        };
        let _ = tokio::time::timeout(Duration::from_secs(2), bye).await;
        return;
    }
}

// what waits in the queue, small pieces put together
fn collect(first: Option<Out>, out: &mut mpsc::Receiver<Out>, to: &mut VecDeque<Message>) {
    let mut bytes: Vec<u8> = Vec::new();
    let mut next = first;
    while let Some(o) = next {
        match o {
            Out::Bytes(b) => bytes.extend_from_slice(&b),
            Out::Exit(code) => {
                if !bytes.is_empty() {
                    to.push_back(Message::Binary(std::mem::take(&mut bytes).into()));
                }
                to.push_back(text(json!({ "type": "exit", "code": code })));
            }
        }
        next = if bytes.len() < MESSAGE { out.try_recv().ok() } else { None };
    }
    if !bytes.is_empty() {
        to.push_back(Message::Binary(bytes.into()));
    }
}

impl Term {
    // a message from the page; anything else than the three it may send means nothing
    fn told(self: &Arc<Self>, app: &App, m: Message) {
        let typed = match m {
            Message::Binary(b) => b.to_vec(),
            Message::Text(s) => {
                let Ok(v) = serde_json::from_str::<Value>(&s) else { return };
                match v["type"].as_str() {
                    Some("input") => v["data"].as_str().unwrap_or_default().as_bytes().to_vec(),
                    Some("resize") => {
                        let (Some(c), Some(r)) = (v["cols"].as_f64(), v["rows"].as_f64()) else { return };
                        if c <= 0.0 || r <= 0.0 {
                            return;
                        }
                        let (cols, rows) = size(c, r);
                        {
                            let mut s = lock(&self.state);
                            (s.cols, s.rows) = (cols, rows);
                        }
                        return self.resize(cols, rows);
                    }
                    Some("end") => {
                        self.log(app, "term.end", json!({ "by": "page (End button or left Terminal view)" }));
                        return self.stop();
                    }
                    _ => return,
                }
            }
            _ => return,
        };
        let n = typed.len();
        if n > 0 && self.runs() && !self.type_in(Typed::Bytes(typed)) {
            self.log(app, "term.input-dropped", json!({ "bytes": n, "why": "the program does not read" }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_nobody_can_use() {
        assert_eq!(size(120.0, 40.0), (120, 40));
        for bad in [f64::NAN, f64::INFINITY, 0.0, -3.0] {
            assert_eq!(size(bad, bad), (100, 30), "{bad}");
        }
        assert_eq!(size(1.0, 1.0), (20, 5));
        assert_eq!(size(1e9, 1e9), (1000, 500));
        assert_eq!(size(99.9, 30.2), (99, 30));
    }

    #[test]
    fn codes_as_a_shell_shows_them() {
        use portable_pty::ExitStatus as S;
        let codes = [
            S::with_exit_code(3),
            S::with_signal("Terminated"),
            S::with_signal("Terminated: 15"),
            S::with_signal("Killed"),
            S::with_signal("Hangup"),
            S::with_signal("Bus error"),
        ];
        assert_eq!(codes.map(|s| exit_code(&s)), [3, 143, 143, 137, 129, 1]);
    }

    /// An engine that never lets go of a session.
    struct Stuck;
    #[async_trait::async_trait]
    impl purr_engine::Engine for Stuck {
        fn id(&self) -> &'static str {
            "stuck"
        }
        fn label(&self) -> &'static str {
            "Stuck"
        }
        fn note(&self) -> &'static str {
            ""
        }
        async fn status(&self) -> purr_engine::Status {
            purr_engine::Status { ready: true, text: String::new() }
        }
        async fn models(&self) -> purr_engine::Result<Vec<purr_engine::Model>> {
            Ok(Vec::new())
        }
        fn run(&self, _: purr_engine::Turn, _: Arc<dyn purr_engine::Approver>, _: purr_engine::CancellationToken) -> purr_engine::Events {
            futures::stream::empty().boxed()
        }
        async fn release(&self, _: &str) {
            std::future::pending().await
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_terminal_does_not_wait_for_another_that_is_slow_to_start() {
        let (app, dir) = App::for_test();
        app.engines.add(Arc::new(Stuck));
        let order = |lane: &str, session: Option<String>| Order {
            key: lane.into(),
            lane: lane.into(),
            session,
            cwd: dir.path().into(),
            argv: vec!["/bin/sleep".into(), "30".into()],
            env: BTreeMap::new(),
            ticket: None,
            pass: None,
            label: "sleep".into(),
            cols: 80,
            rows: 24,
            full_screen: false,
        };
        let id = purr_engine::new_session_id();
        let slow = order(&id, Some(id.clone()));
        let a = app.clone();
        let stuck = tokio::spawn(async move { sit(&a, slow).await.map(drop) });
        tokio::time::sleep(Duration::from_millis(100)).await;
        let quick = tokio::time::timeout(Duration::from_secs(5), sit(&app, order("new:other", None))).await;
        assert_eq!(quick.expect("it waited for the other").err().map(|e| e.to_string()), None);
        assert!(!stuck.is_finished());
        stuck.abort();
        app.terminals.stop_all();
    }

    /// What was said in a terminal is asked of its engine when the program ends. One that never answers is given up after
    /// [`HISTORY`], stretched by `Settings::limit` (8 times here), and the session is let go.
    #[cfg(unix)]
    #[tokio::test(start_paused = true)]
    async fn the_history_after_a_terminal_is_not_waited_for_without_end() {
        let (app, dir) = App::for_test();
        let mute = crate::engines::mute::Mute::new("mute");
        let asked = mute.asked.clone();
        app.engines.add(Arc::new(mute));
        let id = purr_engine::new_session_id();
        // a transcript of ours: without one there is nothing to add to, and the engine is not asked
        let (mut ours, _) = crate::sessions::transcripts::Writer::open(&app, "mute", dir.path(), &id).unwrap();
        ours.user(json!([{ "type": "text", "text": "hi" }]), now_ms()).unwrap();
        let order = Order {
            key: id.clone(),
            lane: id.clone(),
            session: Some(id.clone()),
            cwd: dir.path().into(),
            argv: vec!["/bin/sleep".into(), "0".into()],
            env: BTreeMap::new(),
            ticket: None,
            pass: None,
            label: "sleep".into(),
            cols: 80,
            rows: 24,
            full_screen: false,
        };
        let seat = sit(&app, order).await.unwrap();
        // the program ends in real time and the wait passes on tokio's clock: the program is waited for first
        while seat.term.runs() {
            std::thread::sleep(Duration::from_millis(5));
            tokio::task::yield_now().await;
        }
        let let_go = async {
            while app.terminals.is_running(&id) {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(3600), let_go).await.expect("it waits for ever");
        let waited = asked.lock().unwrap().expect("its history was asked for").elapsed();
        assert!((Duration::from_secs(80)..Duration::from_secs(90)).contains(&waited), "{waited:?}");
    }
}
