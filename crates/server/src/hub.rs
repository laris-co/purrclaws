//! The hub: a bot has one main session and many worktree sessions. Its tree shows them at a glance (branch, git, who
//! writes, last words); `send` puts a line into one of them or all; `sync` asks every worktree for a report and hands the
//! collection to main as one message.
//!
//! What the hub reaches the sessions with is a trait ([`Hands`]), so every path has a test: live, idle, busy, failing,
//! slow, gone.

pub mod cli;
pub mod git;
mod hands;
mod post;
mod send;
mod sync;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use futures::StreamExt;
use indexmap::IndexMap;
use serde::Serialize;

use crate::App;
use crate::chat::fence;
use crate::core::debug::now_ms;
use crate::http::{Fail, How, Who};
use crate::sessions::home;
use crate::sessions::writer::Writer;
use crate::workspaces::store::{self, Workspace, WsBot};

pub use hands::{Hands, Row};
pub use send::{ReplyTo, Sent};
pub use sync::{Ack, Delivered, Report, Sync, Via, Where};

/// What the hub remembers: the syncs, what is on its way ([`post`]: both also on the disk), and the queue in front of each
/// session.
#[derive(Default)]
pub struct State {
    post: post::Post,
    syncs: Mutex<IndexMap<String, sync::Running>>,
    queues: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// a session that was asked in its terminal or pane, and who asked: it brings its answer there itself
    asked: Mutex<IndexMap<(String, String), ()>>,
}
/// So many open questions are kept.
const ASKED: usize = 1000;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

#[derive(Clone)]
pub struct Hub {
    app: Arc<App>,
    hands: Arc<dyn Hands>,
    /// the person all of it is for, as the agents read it
    person: String,
}

/// Nobody is signed in: a request of this computer or of a paired device, as every agent's `purrbot` is.
const SOMEBODY: &str = "the person who runs this";

/// A name inside a line of ours: it cannot close the brackets around it, or begin a line of its own.
fn name_in_a_line(name: &str) -> String {
    let name: String = name.chars().filter(|c| !"[]".contains(*c) && !c.is_control()).collect();
    cut(name.trim(), 40).to_string()
}

/// One checkout of the bot's repository with its sessions.
#[derive(Debug, Clone, Serialize)]
pub struct Node {
    pub cwd: String,
    /// the bot's own checkout (not a worktree)
    pub main: bool,
    pub branch: Option<String>,
    pub git: Option<git::State>,
    /// newest first, at most 6
    pub sessions: Vec<NodeSession>,
    /// worktrees only: the newest session's last words
    pub last: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct NodeSession {
    pub id: String,
    pub title: String,
    pub at: u64,
    pub writer: Option<Writer>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TreeBot {
    pub id: String,
    pub name: String,
    pub cwd: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Tree {
    pub bot: TreeBot,
    pub main: Option<String>,
    /// the main checkout first, then the worktrees by newest activity
    pub nodes: Vec<Node>,
    /// every session of the bot with its folder and that folder's branch, also those the nodes leave out
    #[serde(skip)]
    all: Vec<Place>,
}

#[derive(Debug, Clone)]
struct Place {
    id: String,
    cwd: String,
    branch: Option<String>,
}

impl Tree {
    fn worktrees(&self) -> impl Iterator<Item = &Node> {
        self.nodes.iter().filter(|n| !n.main)
    }
    /// The folder main's next turn runs in.
    fn main_cwd(&self) -> &str {
        self.all.iter().find(|p| Some(&p.id) == self.main.as_ref()).map_or(&self.bot.cwd, |p| &p.cwd)
    }
}

/// A bot by its id, its name or any other name it answers to ("mali", "Mali Oracle", "มะลิ").
pub fn find_bot<'a>(w: &'a Workspace, name: &str) -> Option<&'a WsBot> {
    let low = name.trim().to_lowercase();
    let is = |n: &String| {
        let n = n.to_lowercase();
        n == low || n.strip_suffix("oracle").and_then(|s| s.strip_suffix(['-', ' '])) == Some(low.as_str())
    };
    let by_name = |b: &&WsBot| is(&b.id) || is(&b.name) || b.aliases.iter().flatten().any(is);
    w.bots.iter().find(|b| b.id == name).or_else(|| w.bots.iter().find(by_name))
}

/// The team and its bot, or the 404 of every hub route.
pub fn bot_of(app: &App, ws: &str, name: &str) -> Result<(Workspace, WsBot), Fail> {
    let found = store::get(app, ws).and_then(|w| find_bot(&w, name).cloned().map(|b| (w, b)));
    found.ok_or_else(|| Fail::not_found("no such bot in that workspace"))
}

/// The bot of this team that a folder belongs to: its own folder, or its `<name>-oracle` folder anywhere in the path.
fn bot_at<'a>(w: &'a Workspace, cwd: &str) -> Option<&'a WsBot> {
    let oracle = cwd.split('/').find(|x| x.ends_with("-oracle"));
    let clean = cwd.trim_end_matches('/');
    w.bots.iter().find(|b| {
        let own = b.cwd.trim_end_matches('/');
        own == clean || oracle.is_some_and(|s| own.rsplit('/').next() == Some(s) || b.id == s)
    })
}

/// The first `n` characters as the old server counted them (UTF-16 units).
pub(crate) fn cut(s: &str, n: usize) -> &str {
    let mut left = n;
    let end = s.char_indices().find(|(_, c)| left.checked_sub(c.len_utf16()).map(|l| left = l).is_none());
    end.map_or(s, |(i, _)| &s[..i])
}
/// The last `n` of them.
fn cut_start(s: &str, n: usize) -> &str {
    let mut left = n;
    let end = s.char_indices().rev().find(|(_, c)| left.checked_sub(c.len_utf16()).map(|l| left = l).is_none());
    end.map_or(s, |(i, c)| &s[i + c.len_utf8()..])
}
/// Every run of white space as one space.
fn on_one_line(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c.is_whitespace() {
            true if out.ends_with(' ') => {}
            true => out.push(' '),
            false => out.push(c),
        }
    }
    out
}
fn short(id: &str) -> &str {
    cut(id, 8)
}
fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

fn ago(at: u64) -> String {
    // + 0.0: a file written a moment after we looked at the clock is "0m ago", not "-0m ago"
    let m = ((now_ms() as f64 - at as f64) / 60_000.0).round() + 0.0;
    match m {
        m if m < 60.0 => format!("{m}m ago"),
        m if m < 1440.0 => format!("{}h ago", (m / 60.0).round()),
        m => format!("{}d ago", (m / 1440.0).round()),
    }
}

fn state(w: Option<&Writer>) -> String {
    match w {
        None => "idle".into(),
        Some(w) if w.by == "herdr" => format!("live in herdr {}", w.pane.as_deref().unwrap_or_default()),
        Some(w) if w.by == "terminal" => "live in the Terminal view".into(),
        Some(_) => "answering now".into(),
    }
}

// a bot's sessions by checkout, before git and the writers are asked
struct Checkouts {
    home: String,
    /// folder, the branch git's list of worktrees has for it, its sessions (newest first)
    list: Vec<(String, Option<String>, Vec<Row>)>,
}

fn checkouts(w: &Workspace, bot: &WsBot, rows: Vec<Row>) -> Checkouts {
    let text = |p: &Path| p.to_string_lossy().trim_end_matches('/').to_string();
    let home = home::real(Path::new(&bot.cwd));
    // a new session of a bot that lives inside a repository runs at the repository's root (sessions::home): that is its
    // own checkout too, not a worktree
    let root = home::git_root(&home);
    let worktrees = git::worktrees(&home);
    let whole_repo = worktrees.iter().any(|(p, _)| *p == home);
    let tag = store::session_tag(&w.id, &bot.id);

    // none: the folder of a person with role user
    let mut known: HashMap<Option<String>, Option<(PathBuf, bool)>> = HashMap::new();
    let mut by_cwd: IndexMap<PathBuf, Vec<Row>> = IndexMap::new();
    for row in rows {
        let found = known.entry(row.cwd.clone()).or_insert_with_key(|cwd| {
            let Some(cwd) = cwd else { return Some((home.clone(), false)) };
            // A person's chat is theirs, tagged with this bot or not: a line "to all" would be theirs to read, and their
            // session's words would go to main, which stands behind no fence
            if fence::scratch_of(Path::new(cwd)).is_some() {
                return None;
            }
            let place = home::real(Path::new(cwd));
            let place = if Some(&place) == root.as_ref() { home.clone() } else { place };
            let mine = match bot_at(w, cwd) {
                Some(b) => b.id == bot.id,
                // a worktree of the bot's repository, wherever it is on the disk
                None => whole_repo && place != home && worktrees.iter().any(|(p, _)| *p == place),
            };
            Some((place, mine))
        });
        let Some((place, in_reach)) = found else { continue };
        // `in_reach` through the list of worktrees says nothing about a session another bot started there
        let others = row.tag.as_deref().is_some_and(|t| t != tag) && row.cwd.as_deref().is_none_or(|c| bot_at(w, c).is_none());
        if row.tag.as_deref() == Some(&tag) || (*in_reach && !others) {
            by_cwd.entry(place.clone()).or_default().push(row);
        }
    }
    let mut list: Vec<_> = by_cwd
        .into_iter()
        .map(|(p, mut rows)| {
            rows.sort_by_key(|r| std::cmp::Reverse(r.at));
            let branch = worktrees.iter().find(|(w, _)| *w == p).and_then(|(_, b)| b.clone());
            (text(&p), branch, rows)
        })
        .collect();
    let home = text(&home);
    list.sort_by_key(|(cwd, _, rows)| (*cwd != home, std::cmp::Reverse(rows[0].at)));
    Checkouts { home, list }
}

impl Hub {
    pub fn of(app: &Arc<App>) -> Self {
        Self { app: app.clone(), hands: Arc::new(hands::Real(app.clone())), person: SOMEBODY.into() }
    }
    /// The hub for whoever asks: the agents are told who that is.
    pub fn of_person(app: &Arc<App>, who: &Who) -> Self {
        // an agent's pass is no person's name
        let known = who.pass.is_none() && (who.user.is_some() || !matches!(who.how, How::Local | How::Pair));
        let name = if known { name_in_a_line(&who.name) } else { String::new() };
        Self { person: if name.is_empty() { SOMEBODY.into() } else { name }, ..Self::of(app) }
    }

    /// Was this session asked something by that one, in its terminal or pane?
    pub fn was_asked(&self, session: &str, by: &str) -> bool {
        lock(&self.app.hub.asked).contains_key(&(session.to_string(), by.to_string()))
    }
    fn note_ask(&self, session: &str, reply_to: Option<&ReplyTo>) {
        let Some(ReplyTo::Session(by)) = reply_to else { return };
        let mut all = lock(&self.app.hub.asked);
        all.insert((session.into(), by.clone()), ());
        while all.len() > ASKED {
            all.shift_remove_index(0);
        }
    }

    /// Every checkout of the bot's repository that has a session.
    pub async fn tree(&self, w: &Workspace, bot: &WsBot) -> Tree {
        let rows = self.hands.sessions().await;
        let found = {
            let (w, bot) = (w.clone(), bot.clone());
            tokio::task::spawn_blocking(move || checkouts(&w, &bot, rows)).await
        };
        let Checkouts { home, list } = found.unwrap_or_else(|_| Checkouts { home: bot.cwd.clone(), list: vec![] });

        let mut nodes = Vec::with_capacity(list.len());
        for (cwd, branch, rows) in &list {
            nodes.push(self.node(cwd, *cwd == home, branch.clone(), rows));
        }
        // each one reads a git status: a few at a time, or forty worktrees fight over the disk
        let nodes: Vec<Node> = futures::stream::iter(nodes).buffered(8).collect().await;
        let all: Vec<Place> = list
            .iter()
            .zip(&nodes)
            .flat_map(|((cwd, _, rows), n)| rows.iter().map(|r| Place { id: r.id.clone(), cwd: cwd.clone(), branch: n.branch.clone() }))
            .collect();
        let chosen = bot.main_session.clone().filter(|m| all.iter().any(|p| p.id == *m));
        let main = chosen.or_else(|| nodes.iter().find(|n| n.main).map(|n| n.sessions[0].id.clone()));
        Tree { bot: TreeBot { id: bot.id.clone(), name: bot.name.clone(), cwd: home }, main, nodes, all }
    }

    async fn node(&self, cwd: &str, main: bool, branch: Option<String>, rows: &[Row]) -> Node {
        let last = async { if main { None } else { self.hands.last_words(&rows[0].id, cwd).await } };
        let branch = async { if branch.is_some() { branch } else { git::branch(cwd).await } };
        let writers = futures::future::join_all(rows.iter().take(6).map(|r| self.hands.writer(&r.id)));
        let (git, branch, last, writers) = tokio::join!(git::state(cwd), branch, last, writers);
        let sessions = rows.iter().zip(writers).map(|(r, writer)| NodeSession { id: r.id.clone(), title: r.title(), at: r.at, writer });
        let last = last.map(|t| cut_start(on_one_line(&t).trim(), 420).to_string()).filter(|t| !t.is_empty());
        Node { cwd: cwd.into(), main, branch, git, sessions: sessions.collect(), last }
    }
}

/// Bring what the last server left on its way. After the port is ours: a second server that could not start brings nothing.
pub fn start(app: &Arc<App>) {
    tokio::spawn(Hub::of(app).resume());
}

impl Hub {
    /// The state of the worktrees as one message for main.
    pub fn report_of(&self, tree: &Tree) -> String {
        report(tree, &self.person)
    }
}
fn report(tree: &Tree, person: &str) -> String {
    let n = tree.worktrees().count();
    let when = chrono::Utc::now().with_timezone(&chrono_tz::Asia::Bangkok).format("%Y-%m-%d %H:%M");
    let mut lines = vec![format!("[purrbot sync → {} main] {when} · {n} worktree{}", tree.bot.name, plural(n)), String::new()];
    for (i, n) in tree.worktrees().enumerate() {
        let s = &n.sessions[0];
        let name = n.branch.as_deref().or(n.cwd.rsplit('/').next()).unwrap_or_default();
        lines.push(format!("{}. {name} · {} · {}", i + 1, state(s.writer.as_ref()), ago(s.at)));
        let more = if n.sessions.len() > 1 { format!(" (+{} more)", n.sessions.len() - 1) } else { String::new() };
        lines.push(format!("   session {} \"{}\"{more}", short(&s.id), s.title));
        if let Some(g) = &n.git {
            let upstream = match (g.ahead, g.behind) {
                (Some(a), Some(b)) => format!(" · ahead {a} · behind {b}"),
                _ => " · no upstream".into(),
            };
            let last = g.last.as_ref().map(|l| format!(" · last {l}")).unwrap_or_default();
            lines.push(format!("   git: {} changed{upstream}{last}", g.changed));
        }
        lines.push(format!("   path: {}", n.cwd));
        if let Some(l) = &n.last {
            lines.push(format!("   last words: \"{l}\""));
        }
        lines.push(String::new());
    }
    if n == 0 {
        lines.extend(["No worktree sessions right now.".into(), String::new()]);
    }
    lines.push(format!("You are main for this bot. Read this as the state of your worktrees: say in a few lines what each one is doing, which are stuck, done or need {person}, and what you would send each one next. Do not change files for this."));
    lines.join("\n")
}
