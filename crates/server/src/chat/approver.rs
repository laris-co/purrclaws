//! Who answers an engine's question "may I run this tool?" in a chat turn: the turn's mode, what was always allowed in this
//! session, the folder's choice as it is NOW (it may change while the turn runs), and else a person, through a card.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use purr_engine::{Answer, Approver, Ask, CancellationToken, Mode, ToolKind};
use serde_json::{Value, json};
use tokio::sync::Notify;
use tokio_util::task::TaskTracker;

use super::turn::{Out, TurnEvent};
use super::{approvals, fence, lock};
use crate::App;
use crate::workspaces::prefs;

/// The walls of a person's turn.
#[derive(Debug, Clone)]
pub struct Walls {
    /// their own folder
    pub root: PathBuf,
}

/// Handed to the engine for one turn.
pub struct TurnApprover(pub(super) Arc<Asker>);

pub struct Asker {
    pub(super) app: Arc<App>,
    pub(super) out: Arc<Out>,
    /// Stop, or the turn's end: no card of it waits any longer
    pub(super) over: CancellationToken,
    /// cards on show: the turn's stream ends after their last word
    pub(super) cards: TaskTracker,
    pub(super) mode: Mode,
    /// what the folder was set to when the turn began
    pub(super) folder: String,
    pub(super) cwd: PathBuf,
    /// a person's turn; `None`: an admin's
    pub(super) walls: Option<Walls>,
    pub(super) session: Mutex<Option<String>>,
    /// allowed for this turn, for a session that has no id yet
    pub(super) always: Mutex<HashSet<String>>,
    pub(super) denied: Mutex<Vec<String>>,
    /// tool calls the reader of the stream has seen
    pub(super) shown: Mutex<HashSet<String>>,
    pub(super) more_shown: Notify,
}

enum Verdict {
    Yes,
    No(String),
    /// a person decides
    Person,
}

impl Asker {
    /// The page has drawn this tool call: its card may come now.
    pub(super) fn show(&self, tool_use_id: &str) {
        lock(&self.shown).insert(tool_use_id.into());
        self.more_shown.notify_waiters();
    }

    // an engine asks from its own task, so its question can overtake the event that names the call
    async fn wait_until_shown(&self, id: &str) {
        let seen = async {
            loop {
                let more = self.more_shown.notified();
                if lock(&self.shown).contains(id) {
                    return;
                }
                more.await;
            }
        };
        let _ = tokio::time::timeout(Duration::from_millis(500), seen).await;
    }

    fn was_allowed(&self, tool: &str) -> bool {
        lock(&self.always).contains(tool) || lock(&self.session).as_deref().is_some_and(|s| self.app.chat.approvals.always_allows(s, tool))
    }

    fn decide(&self, call: &Ask) -> Verdict {
        if self.over.is_cancelled() {
            return Verdict::No("The turn was stopped.".into());
        }
        match &self.walls {
            Some(w) => self.decide_for_a_person(w, call),
            None => self.decide_for_an_admin(call),
        }
    }

    fn decide_for_an_admin(&self, call: &Ask) -> Verdict {
        if !call.kind.needs_a_person() {
            return Verdict::Yes;
        }
        if self.mode == Mode::Plan {
            return Verdict::No("This turn only plans: nothing is changed or run, and nothing outside its folder is read.".into());
        }
        // the folder's choice as it is now, both ways: who takes "Skip all" back while a turn runs means this turn too
        let now = prefs::permission_of(&self.app, &self.cwd.to_string_lossy());
        let skip = Mode::SkipAll.name();
        let mode = if self.mode == Mode::SkipAll && self.folder == skip && now != skip { Mode::of(&now) } else { self.mode };
        if mode == Mode::SkipAll || now == skip {
            return Verdict::Yes;
        }
        let files = if call.kind == ToolKind::Edit { files_below(&self.cwd, &self.cwd, &call.input) } else { None };
        // "always" was said to a card with a harmless file on it: a file that makes programs run later is asked for each time
        let harmless = files.as_ref().is_none_or(|f| !f.iter().any(|p| fence::starts_programs(p)));
        if harmless && (self.was_allowed(&call.tool) || mode == Mode::AcceptEdits && files.is_some()) {
            return Verdict::Yes;
        }
        Verdict::Person
    }

    /// What the card says besides the call itself: where a file really is when its name does not tell, and that it makes
    /// programs run later.
    fn hints(&self, call: &Ask) -> approvals::Hints {
        let mut h = approvals::Hints::default();
        for name in fence::paths_of(&call.input).unwrap_or_default() {
            let to = fence::leads_to(&self.app.settings.home, &self.cwd, name);
            let real = to.as_ref().map_or_else(|| PathBuf::from(name), |t| t.clone().unwrap_or_default());
            if call.kind == ToolKind::Edit && (fence::starts_programs(&real) || fence::starts_programs(Path::new(name))) {
                h.starts_programs.push(name.into());
            }
            h.leads_to.extend(to.map(|to| approvals::Leads { path: name.into(), to }));
        }
        h
    }

    // what the walls forbid no yes can open; the rest is an admin's to allow
    fn decide_for_a_person(&self, w: &Walls, call: &Ask) -> Verdict {
        if !call.kind.needs_a_person() {
            return Verdict::Yes;
        }
        if call.kind == ToolKind::Edit {
            let Some(files) = files_below(&w.root, &self.cwd, &call.input) else {
                return Verdict::No("This chat works only with files in its own folder.".into());
            };
            if let Some(f) = files.iter().find(|p| fence::steers(p)) {
                return Verdict::No(format!("This chat may not write {}: files like it steer the engine or git.", f.display()));
            }
            let limits = self.app.chat.limits.read().unwrap_or_else(|p| p.into_inner()).clone();
            if text_size(&call.input) as f64 > limits.file_mb * 1024.0 * 1024.0 {
                return Verdict::No(format!("That is over the {} MB limit for one file.", limits.file_mb));
            }
            if let Some(big) = fence::over_disk(&limits, &w.root) {
                return Verdict::No(big);
            }
            if self.mode == Mode::AcceptEdits {
                return Verdict::Yes;
            }
        }
        // only an admin can have said "always" here: a person cannot answer these cards
        if self.was_allowed(&call.tool) { Verdict::Yes } else { Verdict::Person }
    }

    /// The answer to a tool call: decided here, or by a person.
    async fn answer(self: &Arc<Self>, call: Ask) -> Answer {
        let (tool, id, me) = (call.tool.clone(), call.tool_use_id.clone(), self.clone());
        // reading settings and following links is disk work
        let look = move || match me.decide(&call) {
            Verdict::Person => Ok((me.hints(&call), call)),
            Verdict::Yes => Err(Answer::Allow),
            Verdict::No(why) => Err(Answer::Deny(why)),
        };
        let (hints, call) = match tokio::task::spawn_blocking(look).await {
            Ok(Ok(card)) => card,
            Ok(Err(decided)) => return decided,
            Err(_) => return Answer::Deny("This call could not be checked.".into()),
        };
        // in a task of its own: an engine that is stopped lets go of its question, and the page still hears the end of it
        let me = self.clone();
        let asking = self.cards.spawn(async move { me.ask_a_person(tool, id, call.input, hints).await });
        asking.await.unwrap_or_else(|_| Answer::Deny("nobody could answer".into()))
    }

    async fn ask_a_person(&self, tool: String, id: Option<String>, input: Value, hints: approvals::Hints) -> Answer {
        if let Some(id) = &id {
            self.wait_until_shown(id).await;
        }
        let session = lock(&self.session).clone();
        let mut card = approvals::new_card(session, &self.cwd.to_string_lossy(), &tool, input, self.walls.is_some());
        card.hints = hints.clone();
        let card_id = card.id.clone();
        let for_admin = card.admin_only.then_some(true);
        let event =
            TurnEvent::Approval { id: card.id.clone(), tool: tool.clone(), input: card.input.clone(), tool_use_id: id, for_admin, hints };
        // the stream names the card only once it can be answered
        let (ready, wait) = tokio::sync::oneshot::channel();
        let (a, ()) = tokio::join!(approvals::ask(&self.app, card, &self.over, |_| _ = ready.send(())), async {
            if wait.await.is_ok() {
                self.out.send(event).await;
            }
        });
        self.out.send(TurnEvent::ApprovalDone { id: card_id, allow: a.allowed() }).await;
        if a == Answer::AllowAlways {
            lock(&self.always).insert(tool);
        }
        a
    }
}

#[async_trait]
impl Approver for TurnApprover {
    async fn ask(&self, call: Ask) -> Answer {
        let tool = call.tool.clone();
        let a = self.0.answer(call).await;
        if !a.allowed() {
            lock(&self.0.denied).push(tool);
        }
        a
    }
}

/// The files a call names, below `root`; `None` when one is outside or it cannot be told.
fn files_below(root: &Path, cwd: &Path, input: &Value) -> Option<Vec<PathBuf>> {
    fence::paths_of(input)?.into_iter().map(|p| fence::below(root, cwd, p)).collect()
}

fn text_size(v: &Value) -> usize {
    match v {
        Value::String(s) => s.len(),
        Value::Array(a) => a.iter().map(text_size).sum(),
        Value::Object(o) => o.values().map(text_size).sum(),
        _ => 0,
    }
}

/// What a tool does, by the name a program gives it (POST /api/approvals/ask); unknown names ask.
pub fn kind_of(tool: &str) -> ToolKind {
    match tool.to_lowercase().as_str() {
        "read" | "ls" => ToolKind::Read,
        "glob" | "grep" | "find" => ToolKind::Search,
        "write" | "edit" | "multiedit" | "notebookedit" => ToolKind::Edit,
        "bash" => ToolKind::Execute,
        "webfetch" | "websearch" | "fetch" => ToolKind::Fetch,
        "todowrite" | "exitplanmode" => ToolKind::Think,
        _ => ToolKind::Other,
    }
}

/// The answer of POST /api/approvals/ask.
pub fn as_behavior(a: Answer, input: Value) -> Value {
    match a {
        Answer::Deny(why) => json!({ "behavior": "deny", "message": why }),
        _ => json!({ "behavior": "allow", "updatedInput": input }),
    }
}
