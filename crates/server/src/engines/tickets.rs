//! Tickets for the model. The model key stays in this server. What calls the model from outside it (omp's host, an engine's
//! own screen in a terminal or in a herdr pane) asks this server on loopback (`http::model`) and shows a ticket where a
//! client puts its key. The server puts the key in its place and passes the call on.
//!
//! A ticket is random, opens the model's chat routes and nothing else, and ends with what it was made for: the host, the
//! turn, the terminal, or the program in the pane. A command that finds one (it is in the environment of an engine's own
//! screen) can ask the model for as long as that screen is open, and take nothing away that is of use later.
//!
//! It stands for one key: the server's, read at every call so that a new one counts at once, or the one a folder or a
//! provider of Settings brings.
//!
//! **Panes outlive the server.** Their tickets are written down as a hash and the place of the pane: enough to know a
//! ticket again after a restart, of no use to whoever reads the file. A pane's ticket is good while the program that it was
//! given to is still in that pane.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use purr_engine::{CancellationToken, Key};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use tokio::sync::Semaphore;

use crate::App;
use crate::chat::alive;
use crate::core::env::{self, Auth};
use crate::core::files;
use crate::core::secret::Secret;
use crate::herdr::panes;
use crate::http::pair;

/// How a ticket begins: it is known by sight in a log or a file.
pub const PREFIX: &str = "pbm_";
/// Calls at once on one ticket. An engine with all its helpers stays far below.
const AT_ONCE: usize = 64;
/// How long a pane's program that was seen counts as there, before the next call looks again.
const SEEN: Duration = Duration::from_secs(10);
/// How long the program may take to show itself in its pane (the shell may load a lot first).
const COMES_UP: Duration = Duration::from_secs(120);
const SWEEP: Duration = Duration::from_secs(30);
const FILE: &str = "model-tickets.json";

type Id = [u8; 32];

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}
/// What the server keeps of a ticket. 32 random bytes are behind it, so there is no way back from it.
fn id_of(token: &str) -> Id {
    Sha256::digest(token.as_bytes()).into()
}

/// All tickets that are good now.
#[derive(Default)]
pub struct Tickets {
    all: Mutex<HashMap<Id, Arc<Entry>>>,
    /// one writer of the file at a time
    writing: Mutex<()>,
}

/// The server's side of a ticket.
pub struct Entry {
    /// omp | turn | terminal | pane: for the log
    pub what: &'static str,
    key: Stands,
    /// cancelled when the ticket ends: a call that runs on it stops
    pub over: CancellationToken,
    pub calls: Arc<Semaphore>,
    pane: Mutex<Option<Pane>>,
}

/// Which key a ticket stands for.
enum Stands {
    Server,
    /// a folder's or a provider's. `from` says where it is, to look it up again after a restart
    Own {
        key: Mutex<Option<Secret>>,
        from: Option<(PathBuf, String)>,
    },
}

/// Where the program with this ticket sits.
#[derive(Clone)]
struct Pane {
    hsession: String,
    pane: String,
    /// the program, once it was seen
    pid: Option<u32>,
    since: Instant,
    seen: Option<Instant>,
}

/// A line of the file.
#[derive(Serialize, Deserialize)]
struct Kept {
    /// the ticket's hash
    id: String,
    hsession: String,
    pane: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pid: Option<u32>,
    /// the folder and the credentials that were chosen for it, when the key is not the server's
    #[serde(default, skip_serializing_if = "Option::is_none")]
    own: Option<(PathBuf, String)>,
}

/// A ticket in the hands of who asked for it. It ends when this is dropped, unless it went to a pane ([`Ticket::stays`]).
pub struct Ticket {
    token: Secret,
    id: Id,
    entry: Arc<Entry>,
    book: Option<Arc<Tickets>>,
}

impl Ticket {
    /// What to give the program in place of a key.
    pub fn token(&self) -> &str {
        self.token.expose()
    }
    /// It went to the program in this pane, and is good for as long as that one runs, also after a restart of this server.
    pub fn stays(mut self, app: &App, hsession: &str, pane: &str) {
        let at = Pane { hsession: hsession.into(), pane: pane.into(), pid: None, since: Instant::now(), seen: None };
        *lock(&self.entry.pane) = Some(at);
        self.book = None;
        app.tickets.write(app);
    }
}
impl Drop for Ticket {
    fn drop(&mut self) {
        if let Some(b) = self.book.take() {
            b.end(&self.id);
        }
    }
}
impl std::fmt::Debug for Ticket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Ticket({})", self.entry.what)
    }
}

/// Why a call is not passed on.
#[derive(Debug, PartialEq, Eq)]
pub enum No {
    /// there is no such ticket (any more)
    Over,
    /// nobody could say whether its pane is still there: worth another try
    Unsure,
    /// the ticket is good, but this server has no key
    NoKey,
}

impl Tickets {
    /// A new ticket for `what`, on this key; `None` is the server's own.
    pub fn give(self: &Arc<Self>, what: &'static str, key: Option<&Key>) -> Ticket {
        self.make(what, key.map(|k| Stands::Own { key: Mutex::new(Some(Secret::new(k.expose()))), from: None }).unwrap_or(Stands::Server))
    }
    /// The same for a pane, which may outlive this server: `cwd` and `auth` say where a key that is not the server's is.
    pub fn for_pane(self: &Arc<Self>, key: Option<&Key>, cwd: PathBuf, auth: String) -> Ticket {
        let own = key.map(|k| Stands::Own { key: Mutex::new(Some(Secret::new(k.expose()))), from: Some((cwd, auth)) });
        self.make("pane", own.unwrap_or(Stands::Server))
    }
    fn make(self: &Arc<Self>, what: &'static str, key: Stands) -> Ticket {
        let token = format!("{PREFIX}{}", pair::random(32));
        let id = id_of(&token);
        let entry = self.add(id, what, key, None);
        Ticket { token: Secret::new(token), id, entry, book: Some(self.clone()) }
    }
    fn add(&self, id: Id, what: &'static str, key: Stands, pane: Option<Pane>) -> Arc<Entry> {
        let calls = Arc::new(Semaphore::new(AT_ONCE));
        let e = Arc::new(Entry { what, key, over: CancellationToken::new(), calls, pane: Mutex::new(pane) });
        lock(&self.all).insert(id, e.clone());
        e
    }
    fn end(&self, id: &Id) -> bool {
        let gone = lock(&self.all).remove(id);
        if let Some(e) = &gone {
            e.over.cancel();
        }
        gone.is_some()
    }

    /// The ticket behind this token, if it is still good.
    pub async fn find(&self, app: &App, token: &str) -> Result<Arc<Entry>, No> {
        if !token.starts_with(PREFIX) {
            return Err(No::Over);
        }
        let id = id_of(token);
        let e = lock(&self.all).get(&id).cloned().ok_or(No::Over)?;
        let (there, changed) = self.look(app, &id, &e).await;
        if changed {
            self.write(app);
        }
        match there {
            Some(true) => Ok(e),
            Some(false) => Err(No::Over),
            None => Err(No::Unsure),
        }
    }
    /// Look for the program in its pane, and end the ticket when it is gone; and does the file have to be written again?
    async fn look(&self, app: &App, id: &Id, e: &Entry) -> (Option<bool>, bool) {
        let place = || lock(&e.pane).as_ref().map(|p| (p.pane.clone(), p.pid));
        let before = place();
        let there = e.sits_there(app).await;
        (there, if there == Some(false) { self.end(id) } else { place() != before })
    }

    /// The panes' tickets, for the next server.
    fn write(&self, app: &App) {
        let _one = lock(&self.writing);
        let mut rows: Vec<Kept> = lock(&self.all)
            .iter()
            .filter_map(|(id, e)| {
                let p = lock(&e.pane).clone()?;
                let own = match &e.key {
                    Stands::Own { from, .. } => Some(from.clone()?),
                    Stands::Server => None,
                };
                Some(Kept { id: hex(id), hsession: p.hsession, pane: p.pane, pid: p.pid, own })
            })
            .collect();
        rows.sort_by(|a, b| a.id.cmp(&b.id));
        let file = app.settings.data(FILE);
        if rows.is_empty() && !files::exists(&file) {
            return;
        }
        if let Err(e) = files::write_private_json(&file, &rows) {
            app.log.add("model.tickets.error", None, json!({ "message": e.to_string() }));
        }
    }

    /// This pane was closed: what ran in it has no use for its ticket.
    pub fn pane_closed(&self, app: &App, hsession: &str, pane: &str) {
        // the unnamed session has two names
        let name = |s: &str| if s.is_empty() { herdr_sdk::DEFAULT.to_string() } else { s.to_string() };
        let its = |e: &Entry| lock(&e.pane).as_ref().is_some_and(|p| p.pane == pane && name(&p.hsession) == name(hsession));
        let gone: Vec<Id> = lock(&self.all).iter().filter(|(_, e)| its(e)).map(|(id, _)| *id).collect();
        if !gone.is_empty() {
            for id in &gone {
                self.end(id);
            }
            self.write(app);
        }
    }

    /// The tickets of panes that outlived the last server. Each is looked at before it counts.
    pub fn read(&self, app: &App) {
        let rows: Vec<Kept> = files::read_json(&app.settings.data(FILE));
        for r in rows {
            let Some(id) = unhex(&r.id) else { continue };
            let key = r.own.map_or(Stands::Server, |from| Stands::Own { key: Mutex::new(None), from: Some(from) });
            self.add(id, "pane", key, Some(Pane { hsession: r.hsession, pane: r.pane, pid: r.pid, since: Instant::now(), seen: None }));
        }
    }

    /// Ends the tickets of programs that are gone, until this server stops.
    pub async fn sweep(&self, app: &App) {
        loop {
            tokio::select! {
                _ = app.closing.cancelled() => return,
                _ = tokio::time::sleep(SWEEP) => {}
            }
            let all: Vec<(Id, Arc<Entry>)> = lock(&self.all).iter().map(|(id, e)| (*id, e.clone())).collect();
            let mut changed = false;
            for (id, e) in all {
                changed |= self.look(app, &id, &e).await.1;
            }
            if changed {
                self.write(app);
            }
        }
    }
}

impl Entry {
    /// The key this ticket stands for, as it is now.
    pub async fn key(&self, app: &Arc<App>) -> Result<Secret, No> {
        match &self.key {
            Stands::Server => {
                let app = app.clone();
                tokio::task::spawn_blocking(move || app.glm_key()).await.ok().flatten().ok_or(No::NoKey)
            }
            Stands::Own { key, from } => {
                if let Some(k) = &*lock(key) {
                    return Ok(k.clone());
                }
                let (cwd, auth) = from.as_ref().ok_or(No::NoKey)?;
                let env = env::for_turn(app, cwd, &Auth::parse(Some(auth))).await.map_err(|_| No::NoKey)?;
                let found = Secret::new(env.key.as_ref().ok_or(No::NoKey)?.expose());
                app.log.hide(found.expose());
                *lock(key) = Some(found.clone());
                Ok(found)
            }
        }
    }

    /// Is the program that got this ticket still in its pane? `None`: herdr did not say. A ticket without a pane ends with
    /// its owner, so it is always there.
    async fn sits_there(&self, app: &App) -> Option<bool> {
        let Some(p) = lock(&self.pane).clone() else { return Some(true) };
        if p.seen.is_some_and(|t| t.elapsed() < SEEN) {
            return Some(true);
        }
        let herdr = panes::client(app, &p.hsession).ok()?;
        let running = match herdr.running(&p.pane).await {
            Ok(r) => r,
            // closed; or moved to another space, and then it has another number
            Err(herdr_sdk::Error::NotFound { .. }) => {
                return Some(match p.pid {
                    Some(pid) => self.moved(&herdr, pid).await,
                    None => false,
                });
            }
            // herdr holds the terminals of its panes: without it there is none. But it may be about to come back
            Err(_) => return None,
        };
        let others: Vec<u32> = running.programs.iter().map(|x| x.pid).filter(|n| Some(*n) != running.shell_pid).collect();
        let pid = match p.pid {
            // one that runs a program of its own in front (an editor) is not in the list; after a restart it must be seen once
            Some(n) if others.contains(&n) || p.seen.is_some() && alive(n) => Some(n),
            Some(_) => return Some(false),
            // the first in the list leads the others: what it starts has a higher number
            None => others.iter().min().copied(),
        };
        if pid.is_none() && p.since.elapsed() > COMES_UP {
            return Some(false);
        }
        if let Some(now) = lock(&self.pane).as_mut() {
            now.pid = pid;
            now.seen = pid.map(|_| Instant::now());
        }
        Some(true)
    }
    /// The program sits in another pane now: that one is its pane from here on.
    async fn moved(&self, herdr: &herdr_sdk::Herdr, pid: u32) -> bool {
        for p in herdr.panes(None).await.unwrap_or_default() {
            if herdr.running(&p.pane_id).await.is_ok_and(|r| r.programs.iter().any(|x| x.pid == pid)) {
                if let Some(now) = lock(&self.pane).as_mut() {
                    (now.pane, now.seen) = (p.pane_id, Some(Instant::now()));
                }
                return true;
            }
        }
        false
    }
}

/// The two engines whose own programs ask the model on our key. A plugin's program never gets a way to it.
fn is_ours(engine: &str) -> bool {
    ["thclaws", "omp"].contains(&engine)
}
/// A ticket for an engine's own screen in a terminal, to be held for as long as that runs. `key`: the folder's or the
/// provider's, else the server's. `None`: a plugin's program, or there is no key at all. The program is told where to ask by
/// its engine ([`purr_engine::Engine::terminal`]).
pub fn for_terminal(app: &App, engine: &str, key: Option<&Key>) -> Option<Ticket> {
    (is_ours(engine) && (key.is_some() || app.glm_key().is_some())).then(|| app.tickets.give("terminal", key))
}
/// The same for one in a herdr pane, in this folder with the credentials that are chosen for it.
pub fn for_pane(app: &App, engine: &str, key: Option<&Key>, cwd: &str) -> Option<Ticket> {
    let chosen = || env::chosen(app, cwd).unwrap_or_default();
    (is_ours(engine) && (key.is_some() || app.glm_key().is_some())).then(|| app.tickets.for_pane(key, cwd.into(), chosen()))
}

fn hex(id: &Id) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}
fn unhex(s: &str) -> Option<Id> {
    let b: Option<Vec<u8>> = (0..64).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect();
    b?.try_into().ok().filter(|_| s.len() == 64)
}
