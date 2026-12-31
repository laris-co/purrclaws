//! Asking a session that is open in a pane or a terminal, and waiting for what it says: a room, a task. It is typed in there,
//! as a person's words from the chat are, and its answer is read from its engine's own history when it pauses. Never a second
//! turn beside the one that has the talk open.

use std::sync::Arc;
use std::time::Duration;

use purr_engine::{Engine, Message, Part, Role};
use tokio::time::{Instant, sleep};

use super::{index, live, writer};
use crate::App;
use crate::http::Fail;

const LOOK: Duration = Duration::from_secs(1);
/// How long it may work on something else before our words can go in.
const PATIENCE: Duration = Duration::from_secs(15 * 60);
/// One that sits idle for so long after our words has not taken them.
const SILENT: Duration = Duration::from_secs(60);
/// A terminal of ours does not say whether its program works: it has answered when nothing new came for so long.
const QUIET: Duration = Duration::from_secs(4);

/// Its last words after this many messages, when it ended with words: one that ends with a call of a tool goes on.
fn answer_in(all: &[Message], had: usize) -> Option<String> {
    // fewer than before: the program made its history shorter while it answered. The end of it is what counts. As many as
    // before: nothing is new (its file may be written before its first message is in it)
    let new = if all.len() >= had { &all[had..] } else { &all[all.len().saturating_sub(1)..] };
    let last = new.last().filter(|m| m.role == Role::Assistant)?;
    if last.parts.iter().any(|p| matches!(p, Part::ToolUse { .. })) {
        return None;
    }
    let text: Vec<&str> = last.parts.iter().filter_map(|p| if let Part::Text(t) = p { Some(t.trim()) } else { None }).collect();
    let text = text.join("\n").trim().to_string();
    (!text.is_empty()).then_some(text)
}

async fn count(e: &Arc<dyn Engine>, id: &str) -> usize {
    e.history(id).await.map_or(0, |h| h.len())
}

/// Type these words where the session is open, and wait for its answer. How long that takes is its own matter (it may wait for
/// a person's yes); it ends when the pane closes, or when it sits there and says nothing.
pub async fn ask(app: &Arc<App>, id: &str, text: &str) -> Result<String, Fail> {
    // a new talk in a pane that nothing was said in yet is in no list: its pane says which engine it is
    let kind = match index::get(app, id).await {
        Some(row) => row.engine.clone(),
        None => live::agent(app, id, false).await.ok_or_else(|| Fail::not_found("no such session"))?.engine,
    };
    let engine = app.engines.get(&kind).ok_or_else(|| Fail::conflict(format!("no engine \"{kind}\" here")))?;
    let until = Instant::now() + PATIENCE;
    let asking = app.lives.asking(id);
    let _one = tokio::time::timeout_at(until, asking.lock())
        .await
        .map_err(|_| Fail::conflict("it is still answering another question: send it again when it is done"))?;
    let (had, before, place) = loop {
        let now = (count(&engine, id).await, engine.changed_at(id).await);
        match live::send(app, id, text).await {
            Ok((true, to)) => break (now.0, now.1, to),
            Ok((false, _)) => return Err(Fail::conflict("the terminal that had it open has ended: say it again")),
            Err(f) if f.message == live::WORKS && Instant::now() < until => sleep(LOOK).await,
            Err(f) => return Err(f),
        }
    };
    let (mut quiet_since, mut written) = (Instant::now(), before);
    let mut answer = None;
    loop {
        sleep(LOOK).await;
        // the file is asked for its time first: a long history is read only when there is something new
        let at = engine.changed_at(id).await;
        if at != written || at.is_none() {
            let new = answer_in(&engine.history(id).await.unwrap_or_default(), had);
            if new != answer || at != written {
                quiet_since = Instant::now();
            }
            (written, answer) = (at, new);
        }
        let status = match writer::of(app, id).await {
            // its pane is closed, or its terminal: what it said until then counts
            None => return answer.ok_or_else(|| Fail::conflict(format!("{place} was closed before it answered"))),
            Some(w) if w.by == "herdr" => live::agent(app, id, true).await.map(|a| a.status),
            Some(_) => None,
        };
        match (status.as_deref(), &answer) {
            (Some("working" | "blocked"), _) => quiet_since = Instant::now(),
            (Some(_), Some(a)) => return Ok(a.clone()),
            (None, Some(a)) if quiet_since.elapsed() > QUIET => return Ok(a.clone()),
            (_, None) if quiet_since.elapsed() > SILENT => {
                return Err(Fail::conflict(format!("it did not answer in {place}: look there")));
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_is_the_words_it_ends_with() {
        let say = |role, parts: Vec<Part>| Message { id: String::new(), role, model: None, at: None, parts };
        let words = |t: &str| vec![Part::Text(t.into())];
        let call = Part::ToolUse { id: "1".into(), name: "Bash".into(), input: serde_json::json!({}) };
        let mut all = vec![say(Role::User, words("hi")), say(Role::Assistant, words("hello"))];
        assert_eq!(answer_in(&all, 3), Some("hello".into()), "a history that got shorter: its end");
        // the file was written, but no message yet: the answer of the turn before is not ours
        assert_eq!(answer_in(&all, 2), None, "nothing new yet");
        all.push(say(Role::User, words("and now?")));
        assert_eq!(answer_in(&all, 2), None);
        all.push(say(Role::Assistant, vec![Part::Text("Let me look.".into()), call]));
        assert_eq!(answer_in(&all, 2), None, "it goes on after the tool");
        all.push(say(Role::Assistant, vec![Part::Thinking("hm".into()), Part::Text(" All good. ".into())]));
        assert_eq!(answer_in(&all, 2).as_deref(), Some("All good."));
    }
}
