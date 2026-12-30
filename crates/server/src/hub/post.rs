//! What is on its way outlives a restart of the server: lines that wait for a busy session, answers on their way back, and
//! syncs. All of it lies in `<data>/hub/`.
//!
//! A line is brought once. What still waited is brought by the next server. A line whose turn had begun is not said again (it
//! stands in the session already, and what it asked for may be half done): its asker hears that the turn was cut.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::json;

use super::send::{Line, ReplyTo};
use super::{Hub, lock};
use crate::App;
use crate::core::den::DenPath;
use crate::core::files;

/// Why there is no answer, when the server ended in the middle of it.
pub(super) const CUT: &str = "purrclaws was restarted while it answered";

/// A line for one session.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Order {
    /// empty: the bot has none yet, its first one starts
    pub session: String,
    pub cwd: String,
    pub line: Line,
    /// who the answer is from: the bot, and which of its sessions when several were asked
    pub from: String,
    pub reply_to: Option<ReplyTo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum What {
    Line(Box<Order>),
    Reply { to: ReplyTo, text: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Letter {
    /// a turn runs on it
    begun: bool,
    what: What,
}

/// The letters on their way, in the order they came (`App::hub`).
#[derive(Default)]
pub struct Post {
    letters: Mutex<BTreeMap<u64, Letter>>,
    next: AtomicU64,
    /// one writer of the files at a time, and each writes what is true then
    pub(super) saving: Mutex<()>,
}

pub(super) fn folder(app: &App) -> DenPath {
    app.settings.data("hub")
}
fn file(app: &App) -> DenPath {
    folder(app).join("post.json")
}

/// File work of the hub, off the async threads and one after the other. A disk that cannot be written is said in the log:
/// the letters still go, they only do not outlive the server.
pub(super) async fn save(app: &Arc<App>, f: impl FnOnce(&App) -> std::io::Result<()> + Send + 'static) {
    let app = app.clone();
    let work = move || {
        let _one = lock(&app.hub.post.saving);
        if let Err(e) = f(&app) {
            app.log.add("orchestra.not-saved", None, json!({ "error": e.to_string() }));
        }
    };
    let _ = tokio::task::spawn_blocking(work).await;
}

/// One letter, for whoever brings it. Dropped without [`Slip::done`] it stays in the file: the next server finds it.
pub(super) struct Slip {
    app: Arc<App>,
    n: u64,
}

impl Slip {
    async fn change(&self, f: impl FnOnce(&mut BTreeMap<u64, Letter>, u64)) {
        f(&mut lock(&self.app.hub.post.letters), self.n);
        save(&self.app, |app| {
            let now = lock(&app.hub.post.letters).clone();
            files::write_private_json(&file(app), &now)
        })
        .await;
    }
    /// A turn begins on it, or could not (somebody else was faster) and it waits again.
    pub async fn begun(&self, yes: bool) {
        self.change(|all, n| {
            if let Some(l) = all.get_mut(&n) {
                l.begun = yes;
            }
        })
        .await;
    }
    /// The answer goes on its way in its place.
    pub async fn becomes(&self, what: What) {
        self.change(|all, n| drop(all.insert(n, Letter { begun: false, what }))).await;
    }
    /// It arrived, or never will.
    pub async fn done(self) {
        self.change(|all, n| drop(all.remove(&n))).await;
    }
}

impl Hub {
    pub(super) async fn post(&self, what: What) -> Slip {
        let slip = Slip { app: self.app.clone(), n: self.app.hub.post.next.fetch_add(1, Ordering::Relaxed) };
        slip.becomes(what).await;
        slip
    }

    /// The server is going down: what is not brought yet is left to the next one.
    pub(super) fn closing(&self) -> bool {
        self.app.closing.is_cancelled()
    }

    /// Bring what the last server left. Once, when this one starts. What it left is read before this returns, not in the
    /// task: a line sent meanwhile would take the number of an old one and write the file over it. (One small file, read
    /// before the first request is served.)
    pub fn resume(self) -> impl Future<Output = ()> + Send + 'static {
        let left = files::read_json::<BTreeMap<u64, Letter>>(&file(&self.app));
        self.app.hub.post.next.fetch_max(left.keys().next_back().map_or(0, |n| n + 1), Ordering::Relaxed);
        lock(&self.app.hub.post.letters).extend(left.clone());
        if !left.is_empty() {
            self.app.log.add("orchestra.resumed", None, json!({ "letters": left.len() }));
        }
        self.bring_all(left)
    }

    async fn bring_all(self, left: BTreeMap<u64, Letter>) {
        let bring = left.into_iter().map(|(n, l)| {
            let (hub, slip) = (self.clone(), Slip { app: self.app.clone(), n });
            async move {
                match l.what {
                    What::Line(o) if !l.begun => hub.carry(slip, *o).await,
                    What::Line(o) => match o.reply_to {
                        Some(to) => drop(hub.bring(slip, &to, format!("[reply from {}] failed: {CUT}", o.from)).await),
                        None => slip.done().await,
                    },
                    What::Reply { to, text } if !l.begun => drop(hub.bring(slip, &to, text).await),
                    What::Reply { .. } => slip.done().await,
                }
            }
        });
        // together in one task: each one stands in its session's queue in the order it came
        futures::future::join(futures::future::join_all(bring), self.resume_syncs()).await;
    }
}
