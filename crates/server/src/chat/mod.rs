//! Chat turns: running them, the permission cards, and the walls around a person who is not an admin.
pub mod approvals;
pub mod fence;
pub mod turn;

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, MutexGuard};

use purr_engine::CancellationToken;

/// What the running turns share.
#[derive(Default)]
pub struct Chat {
    pub approvals: approvals::Approvals,
    /// running turns, by turn id and by session id: what Stop cancels
    running: Mutex<HashMap<String, CancellationToken>>,
    busy: Mutex<HashSet<String>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Chat {
    /// Does a chat turn of this server write this session now?
    pub fn is_busy(&self, session: &str) -> bool {
        lock(&self.busy).contains(session)
    }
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
    pub fn register(&self, key: &str, stop: &CancellationToken) {
        lock(&self.running).insert(key.into(), stop.clone());
    }
    pub fn unregister(&self, key: &str) {
        lock(&self.running).remove(key);
    }
    /// Stop the turn with this turn id, else the one that runs in this session. False: there is none.
    pub fn stop(&self, turn: Option<&str>, session: Option<&str>) -> bool {
        let r = lock(&self.running);
        let t = turn.and_then(|k| r.get(k)).or_else(|| session.and_then(|k| r.get(k)));
        t.inspect(|t| t.cancel()).is_some()
    }
}
