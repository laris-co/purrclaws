//! A sync: every worktree is asked, each in the way it can hear, and when all reports are in (or at the deadline) main gets
//! them as one message.
//!
//! - idle: one turn; its answer is the report
//! - live in herdr or the Terminal view: typed there, with the command that reports back
//! - answering something else: not asked, marked busy

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::Notify;
use tokio::time::Instant;

use super::post::{self, CUT};
use super::send::{Done, Line, Told, Typed};
use super::{Hub, cut, lock, on_one_line, plural, short};
use crate::App;
use crate::core::debug::now_ms;
use crate::core::files;
use crate::sessions::live;
use crate::workspaces::store::{Workspace, WsBot};

fn default_ask(person: &str) -> String {
    format!("Report in 3 short lines: what you are doing, what is done, what is stuck or needs {person}.")
}
/// How a worktree that is asked in a turn answers: its reply IS the report, so no tools and no sending anywhere.
pub(super) const TURN_RULE: &str = "Answer from what you already know, in plain text. Do not use any tools and do not message anyone: your reply is the report, and purrbot hands it to main.";
/// How often a busy main is looked at again.
const LOOK: Duration = Duration::from_secs(3);
const KEEP: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Via {
    Turn,
    Live,
    Busy,
    Error,
}

/// The machine, and for a live session the pane it was in when the ask went out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Where {
    pub machine: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub herdr: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub terminal: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub session: String,
    pub branch: Option<String>,
    pub cwd: String,
    #[serde(rename = "where")]
    pub place: Where,
    pub via: Via,
    /// null until it reports
    pub text: Option<String>,
    pub at: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Delivered {
    To { to: String, at: u64 },
    Error { error: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncBot {
    pub ws: String,
    pub id: String,
    pub name: String,
}

impl SyncBot {
    fn of(&self) -> Option<(String, String)> {
        Some((self.ws.clone(), self.id.clone()))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sync {
    pub id: String,
    pub bot: SyncBot,
    pub main: Option<String>,
    pub main_cwd: String,
    pub ask: String,
    pub started: u64,
    pub deadline: u64,
    pub reports: Vec<Report>,
    pub delivered: Option<Delivered>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Ack {
    pub ok: bool,
    /// reports still missing
    pub waiting: usize,
    pub delivered: Option<Delivered>,
}

pub(super) struct Running {
    kept: Kept,
    /// a report came in
    news: Arc<Notify>,
}

/// A sync with what the next server needs to go on with it (`<data>/hub/sync-<id>.json`).
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Kept {
    sync: Sync,
    /// who it is for
    person: String,
    /// what every worktree reads first
    header: String,
    /// sessions that heard it: typed there, or their turn began
    asked: HashSet<String>,
}

fn file(app: &App, id: &str) -> PathBuf {
    post::folder(app).join(format!("sync-{id}.json"))
}

/// One worktree that is asked.
pub(super) struct Asking {
    hub: Hub,
    sync: String,
    session: String,
}
impl Asking {
    /// Its turn begins (or does not: somebody else was faster).
    pub async fn begun(&self, yes: bool) {
        self.hub.change(&self.sync, |k| {
            if yes {
                k.asked.insert(self.session.clone());
                // its pane closed meanwhile: it answers in a turn after all
                if let Some(r) = own(&mut k.sync, &self.session) {
                    r.via = Via::Turn;
                }
            } else {
                k.asked.remove(&self.session);
            }
        });
        self.hub.save_sync(&self.sync).await;
    }
}

impl Sync {
    pub(super) fn waiting(&self) -> usize {
        self.reports.iter().filter(|r| r.at.is_none()).count()
    }

    /// The one message main gets.
    fn collection(&self, person: &str) -> String {
        let n = self.reports.len();
        let mut lines = vec![
            format!("[purrbot sync {} → {} main] {n} worktree report{} for: \"{}\"", self.id, self.bot.name, plural(n), self.ask),
            String::new(),
        ];
        for (i, r) in self.reports.iter().enumerate() {
            let place = match (&r.place.pane, r.place.terminal) {
                (Some(p), _) => format!("herdr {} {p}", r.place.herdr.as_deref().unwrap_or("default")),
                (None, Some(true)) => "Terminal view".into(),
                _ => "purrbot".into(),
            };
            let how = match r.via {
                Via::Turn => "answered in one purrbot turn",
                Via::Live => "answered from its pane",
                Via::Busy => "busy",
                Via::Error => "error",
            };
            let id = short(&r.session);
            lines.push(format!("{}. {} · session {id} · {} · {place} · {how}", i + 1, r.branch.as_deref().unwrap_or(id), r.place.machine));
            let text = r.text.as_deref().filter(|t| !t.is_empty()).map(on_one_line);
            lines.push(format!("   {}", text.as_deref().map_or("(no report before the deadline)", |t| cut(t, 700))));
            lines.push(String::new());
        }
        lines.push(format!(
            "You are main. Sum this up for {person} in a few lines: who is done, who is stuck, what each one should do next. Then act: for each worktree that has a clear next step that does not need {person}, send it with: purrbot send {} \"<step>\" --to <session id> --ws {}. List what you sent and what waits for {person}.",
            self.bot.id, self.bot.ws
        ));
        lines.join("\n")
    }
}

impl Hub {
    pub fn sync(&self, id: &str) -> Option<Sync> {
        lock(&self.app.hub.syncs).get(id).map(|r| r.kept.sync.clone())
    }

    fn change<T>(&self, id: &str, f: impl FnOnce(&mut Kept) -> T) -> Option<T> {
        let mut all = lock(&self.app.hub.syncs);
        let r = all.get_mut(id)?;
        let out = f(&mut r.kept);
        r.news.notify_one(); // kept for the collector when it is not waiting right now
        Some(out)
    }
    /// Write down how a sync stands now.
    async fn save_sync(&self, id: &str) {
        let id = id.to_string();
        post::save(&self.app, move |app| {
            let now = lock(&app.hub.syncs).get(&id).map(|r| r.kept.clone());
            now.map_or(Ok(()), |k| files::write_private_json(&file(app, &id), &k))
        })
        .await;
    }
    /// Remember a sync; the oldest beyond [`KEEP`] are forgotten.
    fn remember(&self, kept: Kept) -> (Arc<Notify>, Vec<String>) {
        let news = Arc::new(Notify::new());
        let mut all = lock(&self.app.hub.syncs);
        all.insert(kept.sync.id.clone(), Running { kept, news: news.clone() });
        let over = all.len().saturating_sub(KEEP);
        (news, all.drain(..over).map(|(id, _)| id).collect())
    }

    /// The syncs of the last server: those that are done can be read, the others go on. A worktree whose turn was cut is an
    /// error in the report; one that was asked in its pane still sends its own.
    pub(super) async fn resume_syncs(&self) {
        let dir = post::folder(&self.app);
        let read = move || {
            let files = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path());
            let is_one = |p: &PathBuf| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("sync-"));
            let one = |p: PathBuf| serde_json::from_slice::<Kept>(&std::fs::read(p).ok()?).ok();
            let mut all: Vec<Kept> = files.filter(is_one).filter(|p| p.extension().is_some_and(|e| e == "json")).filter_map(one).collect();
            all.sort_by_key(|k| k.sync.started);
            all
        };
        for mut k in tokio::task::spawn_blocking(read).await.unwrap_or_default() {
            if k.sync.delivered.is_some() {
                self.remember(k);
                continue;
            }
            for r in k.sync.reports.iter_mut().filter(|r| r.at.is_none() && r.via == Via::Turn && k.asked.contains(&r.session)) {
                (r.via, r.text, r.at) = (Via::Error, Some(CUT.into()), Some(now_ms()));
            }
            let left = Duration::from_millis(k.sync.deadline.saturating_sub(now_ms()));
            self.app.log.add("orchestra.sync-resumed", k.sync.main.as_deref(), json!({ "id": k.sync.id, "waiting": k.sync.waiting() }));
            self.go_on(k, left).await;
        }
    }

    // ask those who were not asked, and wait for the reports
    async fn go_on(&self, k: Kept, wait: Duration) {
        let (sync, header, asked) = (k.sync.clone(), k.header.clone(), k.asked.clone());
        let id = sync.id.clone();
        let (news, forgotten) = self.remember(k);
        self.save_sync(&id).await;
        if !forgotten.is_empty() {
            let gone = move |app: &App| forgotten.iter().try_for_each(|id| remove(&file(app, id)));
            post::save(&self.app, gone).await;
        }
        for r in sync.reports.iter().filter(|r| r.at.is_none() && !asked.contains(&r.session)) {
            tokio::spawn(self.clone().ask_one(sync.clone(), r.clone(), header.clone(), wait));
        }
        tokio::spawn(self.clone().collect(id, news, Instant::now() + wait));
    }

    /// Ask every worktree. The sync comes back at once; the asks and the collecting go on behind it.
    pub async fn start_sync(&self, w: &Workspace, bot: &WsBot, ask: Option<&str>, minutes: Option<f64>) -> Sync {
        let tree = self.tree(w, bot).await;
        let id = new_id();
        let ask = ask.map(str::trim).filter(|a| !a.is_empty()).map_or_else(|| default_ask(&self.person), String::from);
        // as long as a line may be: every sync is kept, and goes into every worktree's message
        let ask = cut(&ask, 8000).to_string();
        let wait = Duration::from_secs_f64(minutes.unwrap_or(6.0).clamp(0.0, 7.0 * 24.0 * 60.0) * 60.0);
        let host = &self.app.settings.machine;
        let header = format!(
            "[purrbot sync {id} · from {name} main on {host} → all {name} worktrees] {ask}\n(Your answer is collected by purrbot and handed to {name}'s main session with the others; main sums up for {person} and sends next steps.)",
            name = bot.name,
            person = self.person
        );
        let reports = tree.worktrees().map(|n| {
            let s = &n.sessions[0];
            let w = s.writer.as_ref();
            let busy = w.is_some_and(|w| w.by == "chat");
            Report {
                session: s.id.clone(),
                branch: n.branch.clone(),
                cwd: n.cwd.clone(),
                place: Where {
                    machine: host.clone(),
                    herdr: w.and_then(|w| w.hsession.clone()),
                    pane: w.and_then(|w| w.pane.clone()),
                    terminal: w.filter(|w| w.by == "terminal").map(|_| true),
                },
                via: match w {
                    None => Via::Turn,
                    Some(_) if busy => Via::Busy,
                    Some(_) => Via::Live,
                },
                text: busy.then(|| "(answering something else right now)".into()),
                at: busy.then(now_ms),
            }
        });
        let (started, reports) = (now_ms(), reports.collect::<Vec<_>>());
        // nobody to ask and nobody to tell: whoever asked hears it now
        let nobody = tree.main.is_none() && reports.is_empty();
        let sync = Sync {
            id: id.clone(),
            bot: SyncBot { ws: w.id.clone(), id: bot.id.clone(), name: bot.name.clone() },
            main: tree.main.clone(),
            main_cwd: tree.main_cwd().into(),
            ask,
            started,
            deadline: started + wait.as_millis() as u64,
            reports,
            delivered: nobody.then(no_main),
        };
        self.go_on(Kept { sync: sync.clone(), person: self.person.clone(), header, asked: HashSet::new() }, wait).await;
        self.app.log.add("orchestra.sync", sync.main.as_deref(), json!({ "id": sync.id, "bot": bot.id, "worktrees": sync.reports.len() }));
        sync
    }

    async fn ask_one(self, sync: Sync, Report { session, cwd, .. }: Report, header: String, wait: Duration) {
        let bot = sync.bot.of();
        let sync = sync.id;
        let live = format!("{header}\nWhen done, run exactly: purrbot report {sync} {} \"<your 3 lines>\"", short(&session));
        let line = Line { typed: live, how: Typed::AsItIs, asked: format!("{header}\n{TURN_RULE}"), bot };
        let me = Asking { hub: self.clone(), sync: sync.clone(), session: session.clone() };
        let (via, text) = match self.deliver(&session, Some(&cwd), &line, Some(wait), Told::Sync(&me)).await {
            // its report comes through `purrbot report`
            Ok(Done::Typed) => {
                self.change(&sync, |k| {
                    k.asked.insert(session.clone());
                    if let Some(r) = own(&mut k.sync, &session) {
                        r.via = Via::Live;
                    }
                });
                return self.save_sync(&sync).await;
            }
            // the server stops, and every turn with it: the next one goes on
            _ if self.closing() => return,
            Ok(Done::Said(t)) if t.is_empty() => (Via::Turn, "(no answer)".into()),
            // main reads 700 characters of it, the page the rest; an answer without an end is not kept whole
            Ok(Done::Said(t)) => (Via::Turn, cut(&t, 12_000).into()),
            Err(why) => (Via::Error, why),
        };
        self.change(&sync, |k| {
            if let Some(r) = own(&mut k.sync, &session)
                && r.at.is_none()
            {
                // a live one that could not be typed into
                let text = if r.via == Via::Live { format!("could not type into its pane: {text}") } else { text };
                (r.via, r.text, r.at) = (via, Some(text), Some(now_ms()));
            }
        });
        self.save_sync(&sync).await;
    }

    /// A live worktree's report. `None`: no such sync, or it did not ask that session.
    pub async fn report(&self, sync: &str, session: &str, text: &str) -> Option<Ack> {
        if session.is_empty() {
            return None;
        }
        let ack = self.change(sync, |k| {
            let s = &mut k.sync;
            let r = s.reports.iter_mut().find(|r| r.session.starts_with(session))?;
            (r.text, r.at) = (Some(cut(text, 2000).into()), Some(now_ms()));
            Some(Ack { ok: true, waiting: s.waiting(), delivered: s.delivered.clone() })
        })??;
        self.save_sync(sync).await;
        Some(ack)
    }

    // wait for the reports, then bring them to main
    async fn collect(self, id: String, news: Arc<Notify>, deadline: Instant) {
        while self.sync(&id).is_some_and(|s| s.waiting() > 0) {
            if tokio::time::timeout_at(deadline, news.notified()).await.is_err() {
                break;
            }
        }
        let Some(s) = self.sync(&id) else { return };
        let person = lock(&self.app.hub.syncs).get(&id).map(|r| r.kept.person.clone()).unwrap_or_default();
        let done = async |d: Delivered| {
            self.change(&id, |k| k.sync.delivered = Some(d));
            self.save_sync(&id).await;
        };
        let Some(main) = s.main else { return done(Delivered::Error { error: "this bot has no main session yet".into() }).await };
        loop {
            // read again at each try: a late report still goes along
            let Some(text) = self.sync(&id).map(|s| s.collection(&person)) else { return };
            match self.hands.writer(&main).await {
                Some(w) if w.by == "chat" => tokio::time::sleep(LOOK).await,
                Some(w) => {
                    return match self.hands.type_into(&main, &text).await {
                        Ok(()) => {
                            done(Delivered::To { to: format!("main (live, {})", w.pane.as_deref().unwrap_or(w.by)), at: now_ms() }).await
                        }
                        Err(why) if why == live::WORKS => {
                            tokio::time::sleep(LOOK).await;
                            continue;
                        }
                        Err(why) => done(Delivered::Error { error: format!("could not type into main's pane: {why}") }).await,
                    };
                }
                None => {
                    // main's answer may take long: whoever waits for the sync is told as its turn starts
                    done(Delivered::To { to: "main (turn)".into(), at: now_ms() }).await;
                    let line = Line { bot: s.bot.of(), ..Line::plain(&text) };
                    if let Err(why) = self.deliver(&main, Some(&s.main_cwd), &line, None, Told::Nobody).await
                        && !self.closing()
                    {
                        self.app.log.add("orchestra.failed", Some(&main), json!({ "sync": id, "error": why }));
                        done(Delivered::Error { error: why }).await;
                    }
                    return;
                }
            }
        }
    }
}

fn remove(f: &Path) -> std::io::Result<()> {
    std::fs::remove_file(f).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) })
}

fn no_main() -> Delivered {
    Delivered::Error { error: "this bot has no main session yet".into() }
}

fn own<'a>(s: &'a mut Sync, session: &str) -> Option<&'a mut Report> {
    s.reports.iter_mut().find(|r| r.session == session)
}

/// 6 letters or digits.
fn new_id() -> String {
    use rand::Rng;
    let mut r = rand::rng();
    (0..6).map(|_| char::from(b"0123456789abcdefghijklmnopqrstuvwxyz"[r.random_range(0..36)])).collect()
}
