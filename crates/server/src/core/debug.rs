//! The server's own log, kept in memory and shown by the page's bug button (GET /api/debug). Names and sizes, never a
//! secret: what goes in here can be read by every admin.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::Value;
use tokio::sync::broadcast;

/// ms since epoch
pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

#[derive(Debug, Clone, Serialize)]
pub struct DebugEvent {
    pub seq: u64,
    pub t: u64,
    pub session: Option<String>,
    pub kind: String,
    pub data: Value,
}

const KEEP: usize = 3000;

pub struct Log {
    seq: AtomicU64,
    kept: Mutex<VecDeque<DebugEvent>>,
    tx: broadcast::Sender<DebugEvent>,
}

impl Default for Log {
    fn default() -> Self {
        Self { seq: AtomicU64::new(0), kept: Mutex::new(VecDeque::with_capacity(256)), tx: broadcast::channel(2048).0 }
    }
}

impl Log {
    pub fn add(&self, kind: &str, session: Option<&str>, data: Value) {
        let e = DebugEvent {
            seq: self.seq.fetch_add(1, Ordering::Relaxed) + 1,
            t: now_ms(),
            session: session.map(String::from),
            kind: kind.into(),
            data,
        };
        {
            let mut kept = self.kept.lock().unwrap_or_else(|p| p.into_inner());
            if kept.len() >= KEEP {
                kept.pop_front();
            }
            kept.push_back(e.clone());
        }
        let _ = self.tx.send(e);
    }
    /// what is kept now (of one session, or all), and what comes after it
    pub fn follow(&self, session: Option<&str>) -> (Vec<DebugEvent>, broadcast::Receiver<DebugEvent>) {
        let kept = self.kept.lock().unwrap_or_else(|p| p.into_inner());
        let rx = self.tx.subscribe();
        (kept.iter().filter(|e| session.is_none() || e.session.as_deref() == session).cloned().collect(), rx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn it_keeps_the_newest_and_filters_by_session() {
        let l = Log::default();
        for n in 0..KEEP + 5 {
            l.add("x", (n % 2 == 0).then_some("s1"), json!({ "n": n }));
        }
        let (all, _) = l.follow(None);
        assert_eq!(all.len(), KEEP);
        assert_eq!(all[0].seq, 6);
        assert!(l.follow(Some("s1")).0.iter().all(|e| e.session.as_deref() == Some("s1")));
    }
}
