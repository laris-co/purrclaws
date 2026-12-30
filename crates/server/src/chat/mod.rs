//! Chat turns: running them, the permission cards, and the walls around a person who is not an admin.
pub mod approvals;
pub mod approver;
pub mod blocks;
pub mod fence;
pub mod turn;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU16, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock};
use std::time::Duration;

use indexmap::IndexMap;
use purr_engine::CancellationToken;

use crate::App;
use crate::core::bus::BusEvent;

/// What the running turns share.
#[derive(Default)]
pub struct Chat {
    pub approvals: approvals::Approvals,
    /// what a person's turn may use of this machine
    pub limits: RwLock<fence::Limits>,
    pub patience: RwLock<Patience>,
    /// running turns, by turn id and by session id: what Stop cancels
    running: Mutex<HashMap<String, Running>>,
    serial: AtomicU64,
    /// sessions a chat turn of this server writes
    busy: Mutex<HashSet<String>>,
    /// people with a fenced turn that runs
    slots: Mutex<HashSet<String>>,
    /// the session each of the last turns runs in: a program inside a turn knows only the turn (`PURRBOT_TURN`)
    sessions: Mutex<IndexMap<String, String>>,
    /// one file per session that is written now, `<pid> <port>`, shared by the servers of this machine
    locks: Option<PathBuf>,
    port: AtomicU16,
}

/// How long a turn waits for others.
#[derive(Debug, Clone, Copy)]
pub struct Patience {
    /// a reader that takes nothing for so long is gone (a computer asleep with the page open): the turn goes on without it
    pub reader: Duration,
    /// an engine that has not ended so long after Stop is dropped
    pub stop: Duration,
}
impl Default for Patience {
    fn default() -> Self {
        Self { reader: Duration::from_secs(30), stop: Duration::from_secs(20) }
    }
}

struct Running {
    serial: u64,
    stop: CancellationToken,
    approver: Option<Arc<approver::TurnApprover>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Chat {
    pub fn new(locks: PathBuf) -> Self {
        Self { locks: Some(locks), limits: RwLock::new(fence::Limits::from_env()), ..Default::default() }
    }
    fn patience(&self) -> Patience {
        *self.patience.read().unwrap_or_else(|p| p.into_inner())
    }
    /// The port this server got. A lock that names it and another process was left by a server that is gone: two never
    /// listen on one port.
    pub fn listens_on(&self, port: u16) {
        self.port.store(port, Ordering::Relaxed);
    }

    /// Does a chat turn write this session now: of this server, or of another one on this machine?
    pub fn is_busy(&self, session: &str) -> bool {
        lock(&self.busy).contains(session) || self.lock_file(session).is_some_and(|f| self.held_elsewhere(&f))
    }
    /// The sessions the chat turns of this server write.
    pub fn busy(&self) -> Vec<String> {
        let mut v: Vec<String> = lock(&self.busy).iter().cloned().collect();
        v.sort();
        v
    }
    pub fn set_busy(&self, session: &str, on: bool) {
        let mut b = lock(&self.busy);
        if on {
            b.insert(session.into())
        } else {
            b.remove(session)
        };
    }

    fn lock_file(&self, session: &str) -> Option<PathBuf> {
        purr_engine::is_session_id(session).then(|| self.locks.as_ref().map(|d| d.join(session))).flatten()
    }
    fn held_elsewhere(&self, file: &Path) -> bool {
        let Ok(text) = std::fs::read_to_string(file) else { return false };
        let mut n = text.split_whitespace().map(|x| x.parse::<u32>().unwrap_or(0));
        let (pid, port) = (n.next().unwrap_or(0), n.next().unwrap_or(0));
        let ours = u32::from(self.port.load(Ordering::Relaxed));
        pid != std::process::id() && (port == 0 || port != ours) && alive(pid)
    }
    // the file is made only when it is not there, so of two servers that want a session at the same time one gets it
    fn take_lock(&self, session: &str) -> bool {
        let Some(f) = self.lock_file(session) else { return true };
        let text = format!("{} {}", std::process::id(), self.port.load(Ordering::Relaxed));
        for _ in 0..3 {
            let _ = f.parent().map(std::fs::create_dir_all);
            match std::fs::OpenOptions::new().write(true).create_new(true).open(&f) {
                Ok(mut o) => {
                    let _ = std::io::Write::write_all(&mut o, text.as_bytes());
                    return true;
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    if self.held_elsewhere(&f) {
                        return false;
                    }
                    // left by a server that is gone
                    let _ = std::fs::remove_file(&f);
                }
                // a disk that cannot be written: this server's own list still holds
                Err(_) => return true,
            }
        }
        false
    }

    /// A turn runs: Stop finds it by this key until the guard is dropped.
    fn run(self: &Chat, app: &Arc<App>, key: &str, stop: &CancellationToken, approver: Option<Arc<approver::TurnApprover>>) -> Registered {
        let serial = self.serial.fetch_add(1, Ordering::Relaxed);
        lock(&self.running).insert(key.into(), Running { serial, stop: stop.clone(), approver });
        Registered { app: app.clone(), key: key.into(), serial }
    }
    /// Stop the turn with this turn id, else the one that runs in this session. False: there is none.
    pub fn stop(&self, turn: Option<&str>, session: Option<&str>) -> bool {
        let r = lock(&self.running);
        let t = turn.and_then(|k| r.get(k)).or_else(|| session.and_then(|k| r.get(k)));
        t.inspect(|t| t.stop.cancel()).is_some()
    }
    /// The server goes down: every turn ends, so its transcript is closed and nobody waits for its stream.
    pub fn stop_all(&self) {
        lock(&self.running).values().for_each(|t| t.stop.cancel());
    }
    /// Who answers the questions of a running turn.
    pub fn approver_of(&self, turn: &str) -> Option<Arc<approver::TurnApprover>> {
        lock(&self.running).get(turn)?.approver.clone()
    }

    /// This turn runs in this session: said as soon as the session's id is known. The last 500 are kept.
    pub fn turn_is_in(&self, turn: &str, session: &str) {
        let mut s = lock(&self.sessions);
        s.insert(turn.into(), session.into());
        if s.len() > 500 {
            s.shift_remove_index(0);
        }
    }
    pub fn session_of_turn(&self, turn: &str) -> Option<String> {
        lock(&self.sessions).get(turn).cloned()
    }

    /// One fenced turn per person. `None`: they have one that runs.
    fn take_slot(&self, app: &Arc<App>, who: &str) -> Option<Slot> {
        lock(&self.slots).insert(who.into()).then(|| Slot { app: app.clone(), who: who.into() })
    }
}

// a process with this id that is ours (another user's program that got the number later is not a server of ours)
fn alive(pid: u32) -> bool {
    i32::try_from(pid).ok().and_then(rustix::process::Pid::from_raw).is_some_and(|p| rustix::process::test_kill_process(p).is_ok())
}

/// The right to write a session. Dropping it gives the session free, also when the turn's task panics.
pub struct Claim {
    app: Arc<App>,
    pub session: String,
}

impl Claim {
    /// `None`: a chat turn writes it already, here or on another server of this machine.
    pub fn take(app: &Arc<App>, session: &str) -> Option<Self> {
        if !lock(&app.chat.busy).insert(session.into()) {
            return None;
        }
        if !app.chat.take_lock(session) {
            lock(&app.chat.busy).remove(session);
            return None;
        }
        app.bus.emit(BusEvent::TurnStarted { id: session.into() });
        app.bus.emit(BusEvent::Working { ids: app.chat.busy() });
        Some(Self { app: app.clone(), session: session.into() })
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        let chat = &self.app.chat;
        // the file first: once the session is off our list another turn may make a new one
        if let Some(f) = chat.lock_file(&self.session)
            && std::fs::read_to_string(&f).is_ok_and(|t| t.starts_with(&format!("{} ", std::process::id())))
        {
            let _ = std::fs::remove_file(f);
        }
        lock(&chat.busy).remove(&self.session);
        self.app.bus.emit(BusEvent::TurnEnded { id: self.session.clone() });
        self.app.bus.emit(BusEvent::Working { ids: chat.busy() });
    }
}

struct Registered {
    app: Arc<App>,
    key: String,
    serial: u64,
}
impl Drop for Registered {
    fn drop(&mut self) {
        let mut r = lock(&self.app.chat.running);
        // another turn may have taken the same turn id since
        if r.get(&self.key).is_some_and(|x| x.serial == self.serial) {
            r.remove(&self.key);
        }
    }
}

struct Slot {
    app: Arc<App>,
    who: String,
}
impl Drop for Slot {
    fn drop(&mut self) {
        lock(&self.app.chat.slots).remove(&self.who);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const A: &str = "11111111-2222-3333-4444-555555555555";

    #[test]
    fn one_writer_and_the_file_other_servers_read() {
        let (app, _d) = App::for_test();
        let file = app.settings.data("locks").join(A);
        let c = Claim::take(&app, A).unwrap();
        assert!(app.chat.is_busy(A) && Claim::take(&app, A).is_none());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), format!("{} 0", std::process::id()));
        drop(c);
        assert!(!app.chat.is_busy(A) && !file.exists());
        // another server of this machine: its process runs (this test's parent does)
        let other = std::os::unix::process::parent_id();
        std::fs::write(&file, format!("{other} 4999")).unwrap();
        assert!(app.chat.is_busy(A) && Claim::take(&app, A).is_none());
        assert!(app.chat.busy().is_empty(), "a refused claim leaves nothing");
        // the same port as ours: that server is gone, whoever has its number now
        app.chat.listens_on(4999);
        assert!(!app.chat.is_busy(A));
        assert!(Claim::take(&app, A).is_some());
        // a process that is gone, our own from before a restart, and rubbish
        for left in ["999999999 4747".to_string(), format!("{} 4747", std::process::id()), "x".into(), String::new()] {
            std::fs::write(&file, &left).unwrap();
            assert!(Claim::take(&app, A).is_some(), "{left}");
        }
    }

    #[test]
    fn stop_finds_the_turn_by_either_name() {
        let (app, _d) = App::for_test();
        let (a, b) = (CancellationToken::new(), CancellationToken::new());
        let one = app.chat.run(&app, "t", &a, None);
        let _two = app.chat.run(&app, "t", &b, None);
        drop(one);
        assert!(app.chat.stop(Some("t"), None), "the first turn's end does not hide the second");
        assert!(b.is_cancelled() && !a.is_cancelled());
        assert!(!app.chat.stop(Some("x"), Some("y")) && !app.chat.stop(None, None));
    }
}
