//! An engine with no model behind it, for tests: it plays a script chosen by the prompt, asks for real, and remembers its
//! sessions in memory. `PURRCLAWS_FAKE_ENGINE=1` puts it in the server's list.
//!
//! | prompt contains | what it does |
//! |---|---|
//! | `write <name.ext>` | asks to write a file, writes it when allowed, says what happened |
//! | `think` | thinks before it answers |
//! | `fail` | ends with an error |
//! | `flood <MB>` | says that many megabytes as fast as they are taken |
//! | `slow` | says a word every 50 ms for a long time (to be stopped) |
//! | anything else | answers `You said: <prompt>` |

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use futures::StreamExt;
use serde_json::json;

use crate::*;

type Sessions = HashMap<String, (Kept, Vec<Message>)>;

#[derive(Default)]
pub struct FakeEngine {
    kept: Arc<Mutex<Sessions>>,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

#[async_trait]
impl Engine for FakeEngine {
    fn id(&self) -> &'static str {
        "fake"
    }
    fn label(&self) -> &'static str {
        "Fake"
    }
    fn note(&self) -> &'static str {
        "no model: a script for tests"
    }
    async fn status(&self) -> Status {
        Status { ready: true, text: "fake 1.0".into() }
    }
    async fn models(&self) -> Result<Vec<Model>> {
        Ok(vec![Model { value: "fake/echo".into(), display_name: "Echo".into(), description: Some("says it back".into()), context: None }])
    }
    fn takes_key(&self) -> bool {
        true
    }

    fn run(&self, turn: Turn, approver: Arc<dyn Approver>, cancel: CancellationToken) -> Events {
        let kept = self.kept.clone();
        async_stream::stream! {
            let id = turn.resume.clone().unwrap_or_else(new_session_id);
            let model = turn.model.clone().unwrap_or_else(|| "fake/echo".into());
            yield Event::Session { id: id.clone(), model: Some(model.clone()), version: "Fake 1.0".into() };
            let usage = Usage { input: turn.prompt.len() as u64, output: 5, ..Default::default() };
            let mut said = String::new();
            let mut parts = Vec::new();
            let mut outcome = Outcome::ok(usage, 1);
            let word = |w: &str| Event::Text(w.to_string());

            if turn.prompt.contains("think") {
                yield Event::Thinking("Let me think. ".into());
                yield Event::Thinking("Done.".into());
                parts.push(Part::Thinking("Let me think. Done.".into()));
            }
            if turn.prompt.contains("fail") {
                outcome = Outcome::failed("the fake engine was told to fail");
            } else if let Some(mb) = turn.prompt.split("flood ").nth(1).and_then(|r| r.split_whitespace().next()?.parse::<usize>().ok()) {
                let line = format!("{}\n", "x".repeat(1023));
                for _ in 0..mb.min(1024) * 1024 {
                    if cancel.is_cancelled() {
                        outcome = Outcome::cancelled();
                        break;
                    }
                    yield word(&line);
                }
                // it does not remember that: a real engine keeps its sessions in files
                said = format!("{mb} MB");
            } else if turn.prompt.contains("slow") {
                for n in 0..2000 {
                    if cancel.is_cancelled() {
                        outcome = Outcome::cancelled();
                        break;
                    }
                    let w = format!("{n} ");
                    said.push_str(&w);
                    yield word(&w);
                    tokio::select! {
                        _ = cancel.cancelled() => {}
                        _ = tokio::time::sleep(Duration::from_millis(50)) => {}
                    }
                }
            } else if let Some(name) = turn.prompt.split("write ").nth(1).and_then(|r| r.split_whitespace().next()).filter(|n| n.contains('.')) {
                let (call, input) = (format!("call-{}", uuid::Uuid::new_v4().simple()), json!({ "file_path": turn.cwd.join(name), "content": "made by the fake engine\n" }));
                yield Event::ToolStart { id: call.clone(), name: "Write".into(), input: input.clone() };
                let answer = tokio::select! {
                    a = approver.ask(Ask { tool: "Write".into(), kind: ToolKind::Edit, input: input.clone(), tool_use_id: Some(call.clone()) }) => a,
                    _ = cancel.cancelled() => Answer::Deny("the turn was stopped".into()),
                };
                let (ok, output) = match answer {
                    Answer::Deny(why) => (false, why),
                    // a name only: no way out of the folder
                    _ if name.contains('/') || name.contains("..") => (false, "only a file name, please".into()),
                    _ => match tokio::fs::write(turn.cwd.join(name), "made by the fake engine\n").await {
                        Ok(()) => (true, format!("wrote {name}")),
                        Err(e) => (false, e.to_string()),
                    },
                };
                yield Event::ToolEnd { id: call.clone(), ok, output: output.clone(), images: vec![] };
                parts.push(Part::ToolUse { id: call.clone(), name: "Write".into(), input });
                parts.push(Part::ToolResult { id: call, ok, output: output.clone(), images: vec![] });
                said = if ok { format!("I wrote {name}.") } else { format!("I did not write {name}: {output}") };
                yield word(&said);
                if cancel.is_cancelled() {
                    outcome = Outcome::cancelled();
                }
            } else {
                said = format!("You said: {}", turn.prompt);
                for w in said.split_inclusive(' ') {
                    yield word(w);
                }
            }
            if !said.is_empty() {
                parts.push(Part::Text(said));
            }
            {
                let mut all = kept.lock().unwrap_or_else(|p| p.into_inner());
                let t = now();
                let (k, m) = all.entry(id.clone()).or_insert_with(|| {
                    (Kept { id: id.clone(), cwd: turn.cwd.clone(), title: None, first_prompt: turn.prompt.clone(), created_at: t, modified_at: t }, Vec::new())
                });
                k.modified_at = t;
                m.push(Message { id: new_session_id(), role: Role::User, model: None, at: Some(t), parts: vec![Part::Text(turn.prompt.clone())] });
                m.push(Message { id: new_session_id(), role: Role::Assistant, model: Some(model), at: Some(t), parts });
            }
            yield Event::Done(outcome);
        }
        .boxed()
    }

    async fn sessions(&self, dir: Option<&Path>, limit: usize) -> Vec<Kept> {
        let all = self.kept.lock().unwrap_or_else(|p| p.into_inner());
        let mut v: Vec<Kept> = all.values().map(|(k, _)| k.clone()).filter(|k| dir.is_none_or(|d| k.cwd == d)).collect();
        v.sort_by_key(|k| std::cmp::Reverse(k.modified_at));
        v.truncate(limit);
        v
    }
    async fn history(&self, session: &str) -> Option<Vec<Message>> {
        self.kept.lock().unwrap_or_else(|p| p.into_inner()).get(session).map(|(_, m)| m.clone())
    }
    async fn changed_at(&self, session: &str) -> Option<u64> {
        self.kept.lock().unwrap_or_else(|p| p.into_inner()).get(session).map(|(k, _)| k.modified_at)
    }
    async fn fork(&self, session: &str) -> Result<String> {
        let mut all = self.kept.lock().unwrap_or_else(|p| p.into_inner());
        let (mut k, m) = all.get(session).cloned().ok_or_else(|| EngineError::NoSession(session.into()))?;
        let id = new_session_id();
        k.id = id.clone();
        all.insert(id.clone(), (k, m));
        Ok(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn all(e: &FakeEngine, prompt: &str, dir: &Path, a: Arc<dyn Approver>, c: CancellationToken) -> Vec<Event> {
        e.run(Turn { cwd: dir.into(), prompt: prompt.into(), ..Default::default() }, a, c).collect().await
    }

    #[tokio::test]
    async fn it_says_it_back_and_keeps_the_session() {
        let e = FakeEngine::default();
        let dir = std::env::temp_dir();
        let ev = all(&e, "hello there", &dir, Arc::new(DenyAll), CancellationToken::new()).await;
        let Event::Session { id, .. } = &ev[0] else { panic!("the session comes first") };
        assert!(is_session_id(id));
        let text: String = ev.iter().filter_map(|e| if let Event::Text(t) = e { Some(t.as_str()) } else { None }).collect();
        assert_eq!(text, "You said: hello there");
        assert!(matches!(ev.last(), Some(Event::Done(o)) if o.stop == Stop::End));
        assert_eq!(e.history(id).await.unwrap().len(), 2);
        assert_eq!(e.sessions(Some(&dir), 10).await.len(), 1);
        assert_ne!(&e.fork(id).await.unwrap(), id);
    }

    #[tokio::test]
    async fn a_no_means_the_file_is_not_written() {
        let e = FakeEngine::default();
        let dir = std::env::temp_dir().join(new_session_id());
        std::fs::create_dir_all(&dir).unwrap();
        let ev = all(&e, "write a.txt", &dir, Arc::new(DenyAll), CancellationToken::new()).await;
        assert!(ev.iter().any(|e| matches!(e, Event::ToolEnd { ok: false, .. })));
        assert!(!dir.join("a.txt").exists());
        all(&e, "write a.txt", &dir, Arc::new(AllowAll), CancellationToken::new()).await;
        assert!(dir.join("a.txt").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn stop_ends_it_and_says_so() {
        let e = FakeEngine::default();
        let c = CancellationToken::new();
        let c2 = c.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(120)).await;
            c2.cancel();
        });
        let ev = all(&e, "slow please", &std::env::temp_dir(), Arc::new(DenyAll), c).await;
        assert!(matches!(ev.last(), Some(Event::Done(o)) if o.stop == Stop::Cancelled));
        assert!(ev.len() < 20);
    }
}
