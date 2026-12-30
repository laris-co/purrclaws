//! One line to main, to all worktrees, or to one session; and answers that find their way back to whoever asked.

use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::time::Instant;

use super::post::{Order, Slip, What};
use super::sync::Asking;
use super::{Hub, Tree, cut, lock, name_in_a_line, on_one_line, short};
use crate::http::Fail;
use crate::sessions::live;
use crate::sessions::writer::Writer;
use crate::workspaces::store::{Workspace, WsBot};

/// How long a line waits for a session that answers something else.
const PATIENCE: Duration = Duration::from_secs(15 * 60);
const LOOK: Duration = Duration::from_secs(1);

/// Where the line went, per session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Sent {
    /// empty: the bot had no session yet, its first one starts
    pub session: String,
    pub branch: Option<String>,
    /// turn | live | queued | error
    pub how: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Who gets the answer: a session (a new turn there, or typed into it when it is live), or a herdr pane.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ReplyTo {
    Session(String),
    Pane { hsession: Option<String>, pane: String },
}

/// A line in its two forms: a live session reads it in its terminal and must send its answer itself; a turn's answer is
/// picked up here.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Line {
    /// what is typed into a terminal or a pane; [`Typed`] says what stands behind it
    pub typed: String,
    pub how: Typed,
    pub asked: String,
    /// the team and the bot whose session it goes into, when that is known
    pub bot: Option<(String, String)>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Typed {
    /// the line is all of it
    AsItIs,
    /// where it was typed: a person asked, and reads the answer there
    There,
    /// the command that sends the answer back, in the name of this bot
    Back { from: String, to: ReplyTo },
}
impl Line {
    pub(super) fn plain(text: &str) -> Self {
        Self { typed: text.into(), how: Typed::AsItIs, asked: text.into(), bot: None }
    }
    fn bot(&self) -> Option<(&str, &str)> {
        self.bot.as_ref().map(|(w, b)| (w.as_str(), b.as_str()))
    }
    fn typed_to(&self, w: &Writer) -> String {
        let line = &self.typed;
        match &self.how {
            Typed::AsItIs => line.clone(),
            Typed::There => {
                let place = w.pane.as_ref().map_or("Terminal view".into(), |p| format!("herdr pane {p}"));
                format!("{line}\n(How: typed into your {place} by purrbot.)")
            }
            Typed::Back { from, to: ReplyTo::Session(s) } => {
                format!("{line}\nAnswer back with: purrbot reply {s} \"[reply from {from}] <your answer>\"")
            }
            Typed::Back { from, to: ReplyTo::Pane { hsession, pane } } => {
                let at = hsession.as_ref().map(|h| format!(" --session {h}")).unwrap_or_default();
                format!("{line}\nAnswer back with: herdr{at} agent prompt {pane} \"[reply from {from}] <your answer>\"")
            }
        }
    }
}

/// Who wants to know that a turn begins on a line: from then on it is never said again.
pub(super) enum Told<'a> {
    Nobody,
    Letter(&'a Slip),
    Sync(&'a Asking),
}
impl Told<'_> {
    async fn begun(&self, yes: bool) {
        match self {
            Self::Nobody => {}
            Self::Letter(s) => s.begun(yes).await,
            Self::Sync(a) => a.begun(yes).await,
        }
    }
}

pub(super) enum Done {
    Typed,
    Said(String),
}

struct Target {
    id: String,
    cwd: String,
    branch: Option<String>,
}

impl Hub {
    /// Put a line into a session, whatever it is doing: wait while a chat turn writes it, then type it in when it is live,
    /// else run one turn. Lines to one session go in one after the other. `cwd: None`: the session's own folder.
    pub(super) async fn deliver(
        &self,
        id: &str,
        cwd: Option<&str>,
        line: &Line,
        patience: Option<Duration>,
        told: Told<'_>,
    ) -> Result<Done, String> {
        let late = || format!("it was still answering something else after {} minutes", patience.unwrap_or_default().as_secs() / 60);
        let until = patience.map(|p| Instant::now() + p);
        let queue = {
            let mut all = lock(&self.app.hub.queues);
            all.retain(|_, q| Arc::strong_count(q) > 1); // nobody waits there any more
            all.entry(id.into()).or_default().clone()
        };
        let _my_turn = match until {
            Some(t) => tokio::time::timeout_at(t, queue.lock()).await.map_err(|_| late())?,
            None => queue.lock().await,
        };
        loop {
            if self.closing() {
                return Err("purrclaws stops".into());
            }
            match self.hands.writer(id).await {
                Some(w) if w.by == "chat" => {}
                Some(w) => match self.hands.type_into(id, &line.typed_to(&w)).await {
                    // it reads nothing while it works: like a chat turn, it is waited for
                    Err(why) if why == live::WORKS => {}
                    r => return r.map(|_| Done::Typed),
                },
                None => {
                    let cwd = match cwd {
                        Some(c) => c.to_string(),
                        None => self.hands.folder(id).await.ok_or("no such session")?,
                    };
                    told.begun(true).await;
                    match self.hands.turn(id, &cwd, line.asked.clone(), line.bot()).await {
                        Ok(text) => return Ok(Done::Said(text)),
                        // somebody else's turn was faster than ours: wait for that one too
                        Err(f) if f.more.contains_key("writer") => told.begun(false).await,
                        Err(f) => return Err(f.message),
                    }
                }
            }
            if until.is_some_and(|t| Instant::now() >= t) {
                return Err(late());
            }
            tokio::time::sleep(LOOK).await;
        }
    }

    /// Bring an answer to whoever asked. False: it could not be brought (the log says why).
    pub async fn reply(&self, to: &ReplyTo, text: &str) -> bool {
        let slip = self.post(What::Reply { to: to.clone(), text: text.into() }).await;
        self.bring(slip, to, text.into()).await
    }
    pub(super) async fn bring(&self, slip: Slip, to: &ReplyTo, text: String) -> bool {
        let done = match to {
            ReplyTo::Session(id) => self.deliver(id, None, &Line::plain(&text), Some(PATIENCE), Told::Letter(&slip)).await.map(drop),
            ReplyTo::Pane { hsession, pane } => {
                let until = Instant::now() + PATIENCE;
                loop {
                    match self.hands.type_into_pane(hsession.as_deref(), pane, cut(&text, 12_000)).await {
                        Err(why) if why == live::WORKS && Instant::now() < until => tokio::time::sleep(LOOK).await,
                        r => break r,
                    }
                }
            }
        };
        let (session, pane) = match to {
            ReplyTo::Session(id) => (Some(id.as_str()), None),
            ReplyTo::Pane { pane, .. } => (None, Some(pane)),
        };
        self.app.log.add("orchestra.reply", session, json!({ "pane": pane, "ok": done.is_ok(), "error": done.as_ref().err() }));
        if done.is_ok() || !self.closing() {
            slip.done().await;
        }
        done.is_ok()
    }

    /// Bring a line, and its answer back. In a task of its own: it goes on without the asker, who may be gone when it ends.
    pub(super) async fn carry(&self, slip: Slip, o: Order) {
        // it may be in a terminal by the time the line goes in
        self.note_ask(&o.session, o.reply_to.as_ref());
        let done = if o.session.is_empty() {
            slip.begun(true).await;
            self.hands.turn("", &o.cwd, o.line.asked.clone(), o.line.bot()).await.map(Done::Said).map_err(|f| f.message)
        } else {
            self.deliver(&o.session, Some(&o.cwd), &o.line, Some(PATIENCE), Told::Letter(&slip)).await
        };
        let from = &o.from;
        let back = match done {
            // it was told how to answer
            Ok(Done::Typed) => return slip.done().await,
            // the server stops, and every turn with it: the next one tells the asker, or tries again
            _ if self.closing() => return,
            Ok(Done::Said(a)) if a.is_empty() => format!("[reply from {from}] (no answer)"),
            Ok(Done::Said(a)) => format!("[reply from {from}] {a}"),
            Err(why) => {
                self.app.log.add("orchestra.failed", Some(&o.session), json!({ "bot": from, "error": why }));
                format!("[reply from {from}] failed: {why}")
            }
        };
        match o.reply_to {
            Some(to) => {
                slip.becomes(What::Reply { to: to.clone(), text: back.clone() }).await;
                self.bring(slip, &to, back).await;
            }
            None => slip.done().await,
        }
    }

    /// `to`: "main", "all" (every worktree, else main), or a session of this bot (its id, or the start of it).
    pub async fn send(
        &self,
        w: &Workspace,
        bot: &WsBot,
        to: &str,
        text: &str,
        reply_to: Option<ReplyTo>,
        from: Option<&str>,
    ) -> Result<Vec<Sent>, Fail> {
        let tree = self.tree(w, bot).await;
        // a person's line to all: the worktrees send their answers to main themselves, main sums up
        let to_main = tree.main.as_deref().filter(|_| to == "all" && reply_to.is_none() && tree.worktrees().next().is_some());
        let targets = targets(&tree, to, reply_to.is_none())?;
        let text = cut(text, if to == "all" && reply_to.is_none() { 4000 } else { 8000 });
        let label = match to {
            "all" => format!("all {}", bot.name),
            "main" => format!("{} main", bot.name),
            _ => "you".into(),
        };
        let count = if targets.len() > 1 { format!(" · {} sessions", targets.len()) } else { String::new() };
        let guide = match to_main {
            Some(main) => format!(
                "(Do what is asked. Then send your answer to {name}'s main session yourself, with exactly this command:\n\
                 purrbot send {id} \"<your answer, a few lines>\" --to {main} --ws {ws} --no-reply\n\
                 Main collects every worktree's answer, sums up for {person} and sends next steps.)",
                name = bot.name,
                id = bot.id,
                ws = w.id,
                person = self.person
            ),
            None => how_to_answer(&w.id, bot, reply_to.is_none().then_some(self.person.as_str())),
        };
        let line = format!("[⌘J from {} → {label}{count}] {text}\n{guide}", self.sender(from, reply_to.as_ref()));

        let several = targets.len() > 1;
        let sent = targets.into_iter().map(|t| self.send_one(&w.id, bot, t, &line, reply_to.clone(), several));
        let sent = futures::future::join_all(sent).await;
        let went: Vec<_> = sent.iter().map(|s| format!("{}:{}", short(&s.session), s.how)).collect();
        self.app.log.add("orchestra.send", None, json!({ "bot": bot.id, "to": to, "sent": went }));
        Ok(sent)
    }

    // who sent it, from which machine, and where an answer goes: the agent that reads the line must know all three
    fn sender(&self, from: Option<&str>, reply_to: Option<&ReplyTo>) -> String {
        let host = &self.app.settings.machine;
        let name = name_in_a_line(from.unwrap_or_default());
        let with = if name.is_empty() { String::new() } else { format!("{name}, ") };
        match reply_to {
            None => format!("{} via purrbot ⌘J on {host}", if name.is_empty() { &self.person } else { &name }),
            Some(ReplyTo::Session(s)) => format!("{with}session {} via purrbot on {host}", short(s)),
            Some(ReplyTo::Pane { hsession, pane }) => {
                on_one_line(&format!("{with}herdr {} {pane} on {host}", hsession.as_deref().unwrap_or_default()))
            }
        }
    }

    async fn send_one(&self, ws: &str, bot: &WsBot, t: Target, line: &str, reply_to: Option<ReplyTo>, several: bool) -> Sent {
        let first = if t.id.is_empty() { " (your first)" } else { "" };
        let how = match reply_to {
            Some(_) => " Just answer here in plain text: purrbot hands your reply to the asker. Do not send it yourself.",
            None => "",
        };
        let asked = format!("{line}\n(How: purrbot runs this as one turn in your session{first}.{how})");
        let back = match &reply_to {
            None => Typed::There,
            Some(to) => Typed::Back { from: bot.name.clone(), to: to.clone() },
        };
        let line = Line { typed: line.into(), how: back, asked, bot: Some((ws.into(), bot.id.clone())) };

        let sent = |how, note: Option<String>| Sent { session: t.id.clone(), branch: t.branch.clone(), how, note };
        let writer = if t.id.is_empty() { None } else { self.hands.writer(&t.id).await };
        let queued = || sent("queued", Some("answering now; goes in when it is done".into()));
        let out = match &writer {
            Some(w) if w.by == "chat" => queued(),
            Some(w) => {
                // before it reads the line: its answer may come at once
                self.note_ask(&t.id, reply_to.as_ref());
                match self.hands.type_into(&t.id, &line.typed_to(w)).await {
                    Ok(()) => return sent("live", Some(w.pane.clone().unwrap_or_else(|| w.by.into()))),
                    Err(why) if why == live::WORKS => queued(),
                    Err(why) => return sent("error", Some(format!("could not type into its pane: {why}"))),
                }
            }
            None => sent("turn", None),
        };
        let which = if several { format!(" · {}", t.branch.as_deref().unwrap_or(short(&t.id))) } else { String::new() };
        let order = Order { from: format!("{}{which}", bot.name), session: t.id, cwd: t.cwd, line, reply_to };
        let slip = self.post(What::Line(Box::new(order.clone()))).await;
        let hub = self.clone();
        tokio::spawn(async move { hub.carry(slip, order).await });
        out
    }
}

// where the line goes; a session is there once, even when it is main and a worktree's
fn targets(tree: &Tree, to: &str, from_a_person: bool) -> Result<Vec<Target>, Fail> {
    let place = |id: &str| {
        let p = tree.all.iter().find(|p| p.id == id)?;
        Some(Target { id: p.id.clone(), cwd: p.cwd.clone(), branch: p.branch.clone() })
    };
    // a bot with no session yet: its first one starts here, and is its main from then on
    let first = || Target { id: String::new(), cwd: tree.bot.cwd.clone(), branch: None };
    let main = || tree.main.as_deref().and_then(place);
    let mut out: Vec<Target> = match to {
        "main" => vec![main().unwrap_or_else(first)],
        "all" => {
            let worktrees =
                tree.worktrees().filter(|n| Some(&n.sessions[0].id) != tree.main.as_ref()).filter_map(|n| place(&n.sessions[0].id));
            // a person's line to all is for the worktrees: main gets their answers
            let main_too = !from_a_person || tree.worktrees().next().is_none();
            main().filter(|_| main_too).into_iter().chain(worktrees).collect()
        }
        id => {
            // reports name a session by its first 8 letters
            let mut like = tree.all.iter().filter(|p| id.len() >= 8 && p.id.starts_with(id));
            let one = place(id).or_else(|| like.next().filter(|_| like.next().is_none()).and_then(|p| place(&p.id)));
            return one.map(|t| vec![t]).ok_or_else(|| Fail::bad("no such session in this bot"));
        }
    };
    if out.is_empty() {
        out.push(main().unwrap_or_else(first));
    }
    Ok(out)
}

// spelled out: where the reply goes, and the exact command for reaching main or a teammate
fn how_to_answer(ws: &str, bot: &WsBot, reader: Option<&str>) -> String {
    let here = reader.map(|who| format!("(Answer here in this session: your reply is what {who} reads in purrbot.)")).unwrap_or_default();
    format!(
        "{here}(To tell {}'s main session: purrbot send {} \"<text>\" --ws {ws} · another bot: purrbot send <bot-id> \"<text>\" --ws {ws} · their answer comes back to you as a new turn.)",
        bot.name, bot.id
    )
}
