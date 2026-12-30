//! What was said in a pane belongs to the talk: thClaws and omp write it into their own files, and the page reads our
//! transcript. So when one of them pauses in its pane, and when its pane closes, the messages that are new there are added
//! to ours. Only for a session that has a transcript of ours: the others are shown from the engine's own file anyway.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

use purr_engine::{Message, Part, Role};
use serde_json::{Value, json};
use tokio::time::{MissedTickBehavior, interval};

use super::{from_line, index, transcripts};
use crate::App;
use crate::chat::{Claim, blocks};
use crate::core::debug::now_ms;
use crate::herdr::panes;

const LOOK: Duration = Duration::from_secs(3);
/// Every so many looks at all live ones: a short turn can begin and end between two looks.
const ALL: u32 = 5;
/// So much of the end of our transcript is compared.
const END: usize = 400;
const SAME: usize = 6;

/// Follow the panes until the server stops. It looks only while a page listens or a session is awake that we woke.
pub fn start(app: &Arc<App>) {
    if !app.settings.watch {
        return;
    }
    let app = app.clone();
    tokio::spawn(async move {
        let closing = app.closing.clone();
        tokio::select! { () = closing.cancelled() => {}, () = follow(&app) => {} }
    });
}

async fn follow(app: &Arc<App>) {
    let mut last: BTreeMap<String, String> = BTreeMap::new();
    let mut read = BTreeMap::new();
    let mut tick = interval(LOOK);
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut n = 0u32;
    loop {
        tick.tick().await;
        if app.bus.listening() == 0 && !app.lives.any_awake() {
            last.clear();
            continue;
        }
        n = n.wrapping_add(1);
        let now: BTreeMap<String, String> = panes::agents(app, false).await.into_iter().map(|a| (a.session_id, a.status)).collect();
        let ids: BTreeSet<&String> = last.keys().chain(now.keys()).collect();
        for id in ids {
            // while it works its file is half of the answer
            let pauses = now.get(id).is_none_or(|s| s != "working");
            if pauses && (last.get(id) != now.get(id) || n.is_multiple_of(ALL)) {
                if_written(app, id, &mut read).await;
            }
        }
        read.retain(|id, _| now.contains_key(id));
        app.lives.forget_gone(|id| now.contains_key(id));
        last = now;
    }
}

/// [`session`], but only when its engine wrote since the last time: a long history is not read again and again for nothing.
/// `read`: when each one had been written as it was read last.
async fn if_written(app: &Arc<App>, id: &str, read: &mut BTreeMap<String, u64>) {
    let engine = index::transcript_of(app, id).and_then(|t| app.engines.get(&t.engine));
    // asked before the reading: what is written meanwhile is a newer time at the next look
    let at = match engine {
        Some(e) => e.changed_at(id).await,
        None => None,
    };
    if at.is_some() && read.get(id).copied() == at {
        return;
    }
    if bring(app, id).await.is_some()
        && let Some(at) = at
    {
        read.insert(id.into(), at);
    }
}

/// Add what its engine has and we have not. How many messages that were.
pub async fn session(app: &Arc<App>, id: &str) -> usize {
    bring(app, id).await.unwrap_or(0)
}

/// `None`: not now (a turn holds the session, or a file could not be read or written).
async fn bring(app: &Arc<App>, id: &str) -> Option<usize> {
    let (at, sid) = (app.clone(), id.to_string());
    let read = tokio::task::spawn_blocking(move || our_end(&at, &sid));
    // none of ours: the page reads the engine's own
    let Some((engine, known)) = read.await.ok()? else { return Some(0) };
    let all = app.engines.get(&engine)?.history(id).await?;
    if known.new_of(all.clone()).is_empty() {
        return Some(0);
    }
    // one writer: a turn holds the session, or we do; an agent in a pane never writes our file
    let _hold = Claim::quiet(app, id)?;
    let (at, sid) = (app.clone(), id.to_string());
    let done = tokio::task::spawn_blocking(move || {
        // looked at once more now that nobody else writes: the pane was closed and this looked at it at the same moment
        let new = our_end(&at, &sid).map(|(_, known)| known.new_of(all)).unwrap_or_default();
        let count = new.len();
        write(&at, &engine, &sid, new).map(|()| count)
    })
    .await;
    match done.unwrap_or_else(|e| Err(std::io::Error::other(e))) {
        Ok(0) => Some(0),
        Ok(count) => {
            app.log.add("session.caught-up", Some(id), json!({ "messages": count }));
            Some(count)
        }
        Err(e) => {
            app.log.add("session.catch-up.failed", Some(id), json!({ "message": e.to_string() }));
            None
        }
    }
}

/// The engine of our transcript, and what it ends with.
fn our_end(app: &App, id: &str) -> Option<(String, Known)> {
    let t = index::transcript_of(app, id)?;
    Some((t.engine.clone(), Known::read(&transcripts::last_lines(&t.file, END))))
}

fn write(app: &App, engine: &str, id: &str, new: Vec<Message>) -> std::io::Result<()> {
    if new.is_empty() {
        return Ok(());
    }
    let e = transcripts::find(app, id).ok_or_else(|| std::io::Error::other("no transcript"))?;
    let (mut w, _) = transcripts::Writer::open(app, engine, &e.cwd, id)?;
    for m in new {
        let content: Value = m.parts.iter().map(blocks::of_part).collect();
        let at = m.at.unwrap_or_else(now_ms);
        match m.role {
            Role::User => w.user(content, at)?,
            Role::Assistant => w.assistant(content, m.model.as_deref(), at)?,
        }
    }
    Ok(())
}

/// What our transcript ends with.
#[derive(Default)]
struct Known {
    /// its last messages, each as who said it, its words and its calls; those with neither are left out
    marks: Vec<String>,
    /// the time of its last line
    at: u64,
}

fn mark(role: &str, parts: impl Iterator<Item = String>) -> Option<String> {
    let said: String = parts.collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
    (!said.is_empty()).then(|| format!("{role} {said}"))
}
fn mark_of(m: &Message) -> Option<String> {
    let word = |p: &Part| match p {
        Part::Text(t) => t.clone(),
        Part::ToolUse { id, .. } | Part::ToolResult { id, .. } => format!(" [{id}] "),
        _ => String::new(),
    };
    mark(if m.role == Role::User { "user" } else { "assistant" }, m.parts.iter().map(word))
}

impl Known {
    fn read(lines: &[Vec<u8>]) -> Self {
        let mut out = Self::default();
        for l in lines.iter().filter_map(|l| from_line::<Value>(l)) {
            // why a turn failed is our own line: no engine has it
            let Some(role) = l["type"].as_str().filter(|t| ["user", "assistant"].contains(t) && l["isApiErrorMessage"] != true) else {
                continue;
            };
            out.at = out.at.max(l["at"].as_u64().unwrap_or(0));
            let word = |b: &Value| match b["type"].as_str() {
                Some("text") => b["text"].as_str().unwrap_or_default().to_string(),
                Some("tool_use") => format!(" [{}] ", b["id"].as_str().unwrap_or_default()),
                Some("tool_result") => format!(" [{}] ", b["tool_use_id"].as_str().unwrap_or_default()),
                _ => String::new(),
            };
            out.marks.extend(mark(role, l["message"]["content"].as_array().into_iter().flatten().map(word)));
        }
        out
    }

    /// The messages of the engine's history that come after what we have: after the last place where it says what our
    /// transcript ends with, the longest such end first (an answer like "Done." is said more than once).
    fn new_of(&self, all: Vec<Message>) -> Vec<Message> {
        let theirs: Vec<(usize, String)> = all.iter().enumerate().filter_map(|(i, m)| Some((i, mark_of(m)?))).collect();
        // most of the time ours is simply how theirs begins
        let ours = self.marks.len();
        if ours > 0 && theirs.len() >= ours && theirs[..ours].iter().map(|(_, m)| m).eq(&self.marks) {
            return all.into_iter().skip(theirs[ours - 1].0 + 1).collect();
        }
        let end = &self.marks[self.marks.len().saturating_sub(SAME)..];
        let from = (1..=end.len()).rev().find_map(|n| {
            let tail = &end[end.len() - n..];
            let at = theirs.windows(n).rposition(|w| w.iter().map(|(_, m)| m).eq(tail))?;
            Some(theirs[at + n - 1].0 + 1)
        });
        match from {
            Some(from) => all.into_iter().skip(from).collect(),
            None if self.marks.is_empty() => all,
            // a history that was cut or rewritten: only what is surely newer
            None => all.into_iter().filter(|m| m.at.is_some_and(|t| t > self.at)).collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(role: Role, text: &str, at: u64) -> Message {
        Message { id: String::new(), role, model: None, at: Some(at), parts: vec![Part::Text(text.into())] }
    }
    fn call(id: &str, result: bool) -> Message {
        let part = if result {
            Part::ToolResult { id: id.into(), ok: true, output: "x".into(), images: vec![] }
        } else {
            Part::ToolUse { id: id.into(), name: "Bash".into(), input: json!({}) }
        };
        Message {
            id: String::new(),
            role: if result { Role::User } else { Role::Assistant },
            model: None,
            at: None,
            parts: vec![Part::Thinking("hm".into()), part],
        }
    }
    fn ours(all: &[Message]) -> Known {
        let line = |m: &Message| {
            let content: Value = m.parts.iter().map(blocks::of_part).collect();
            let role = if m.role == Role::User { "user" } else { "assistant" };
            json!({ "type": role, "at": m.at, "message": { "role": role, "content": content } }).to_string().into_bytes()
        };
        Known::read(&all.iter().map(line).collect::<Vec<_>>())
    }

    #[test]
    fn only_what_is_new() {
        use Role::{Assistant as A, User as U};
        let all = vec![
            said(U, "do it", 1),
            call("c1", false),
            call("c1", true),
            said(A, "Done.", 2),
            said(U, "do it", 3),
            call("c2", false),
            call("c2", true),
            said(A, "Done.", 4),
        ];
        for have in 0..=all.len() {
            let new = ours(&all[..have]).new_of(all.clone());
            assert_eq!(new.len(), all.len() - have, "{have}");
        }
        // of a long talk only the end is read
        for from in 1..4 {
            assert_eq!(ours(&all[from..6]).new_of(all.clone()).len(), 2, "{from}");
        }
        // an engine that changed its history: by time
        assert_eq!(ours(&[said(U, "else", 3)]).new_of(all.clone()).len(), 1);
        // a line of ours about a turn that failed is not the engine's
        let mut k = ours(&all[..4]);
        let failed = json!({ "type": "assistant", "isApiErrorMessage": true, "at": 9, "message": { "content": [{ "type": "text", "text": "429" }] } });
        k.marks.extend(Known::read(&[failed.to_string().into_bytes()]).marks);
        assert_eq!(k.new_of(all).len(), 4);
    }
    /// An engine that counts how often its history is read, and says when it changed.
    #[derive(Default)]
    struct Counts {
        said: std::sync::Mutex<Vec<Message>>,
        at: std::sync::atomic::AtomicU64,
        reads: std::sync::atomic::AtomicUsize,
    }
    #[async_trait::async_trait]
    impl purr_engine::Engine for Counts {
        fn id(&self) -> &'static str {
            "thclaws"
        }
        fn label(&self) -> &'static str {
            "thClaws"
        }
        fn note(&self) -> &'static str {
            ""
        }
        async fn status(&self) -> purr_engine::Status {
            purr_engine::Status { ready: true, text: String::new() }
        }
        async fn models(&self) -> purr_engine::Result<Vec<purr_engine::Model>> {
            Ok(vec![])
        }
        fn run(&self, _: purr_engine::Turn, _: Arc<dyn purr_engine::Approver>, _: purr_engine::CancellationToken) -> purr_engine::Events {
            Box::pin(futures::stream::empty())
        }
        async fn history(&self, _: &str) -> Option<Vec<Message>> {
            self.reads.fetch_add(1, SeqCst);
            Some(self.said.lock().unwrap().clone())
        }
        async fn changed_at(&self, _: &str) -> Option<u64> {
            Some(self.at.load(SeqCst))
        }
    }
    use std::sync::atomic::Ordering::SeqCst;

    #[tokio::test]
    async fn a_history_is_read_when_it_changed() {
        use super::super::testing::{id, transcript, user};
        let (app, _d) = App::for_test();
        let engine = Arc::new(Counts::default());
        app.engines.add(engine.clone());
        transcript(&app, &id(1), "/x/shop", "thclaws", &[user("u", "one")]);
        index::list(&app, true).await;
        *engine.said.lock().unwrap() = vec![said(Role::User, "one", 1), said(Role::Assistant, "two", 2)];
        let mut read = BTreeMap::new();
        let held = Claim::quiet(&app, &id(1)).unwrap();
        if_written(&app, &id(1), &mut read).await;
        drop(held);
        for _ in 0..5 {
            if_written(&app, &id(1), &mut read).await;
        }
        assert_eq!(engine.reads.load(SeqCst), 2, "not while a turn holds it, then once");
        engine.said.lock().unwrap().push(said(Role::User, "three", 3));
        engine.at.store(3, SeqCst);
        if_written(&app, &id(1), &mut read).await;
        assert_eq!(engine.reads.load(SeqCst), 3);
        let lines = transcripts::last_lines(&index::transcript_of(&app, &id(1)).unwrap().file, 10);
        assert_eq!(Known::read(&lines).marks, ["user one", "assistant two", "user three"]);
    }
}
