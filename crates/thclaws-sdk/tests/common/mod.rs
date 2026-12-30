//! Turns on the scripted model, for the tests: a folder, an approver that keeps what it was asked, and the events.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use futures::StreamExt;
use purr_engine::*;
use serde_json::Value;
use thclaws_sdk::ThClaws;
use thclaws_sdk::script::Script;

/// So long may take what only has to happen: a busy machine stands still for seconds.
pub const LONG: Duration = Duration::from_secs(30);

/// Look until it is so; `what` is named when it never is.
pub async fn until_so(what: &str, mut so: impl AsyncFnMut() -> bool) {
    let t = Instant::now();
    while !so().await {
        assert!(t.elapsed() < LONG, "it never came: {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// Something is at once when the quickest of some tries is: a busy machine only makes some of them slower.
pub async fn at_once(what: &str, mut one: impl AsyncFnMut() -> Duration) {
    let mut quickest = Duration::MAX;
    for _ in 0..12 {
        quickest = quickest.min(tokio::time::timeout(LONG, one()).await.expect("it ends"));
        if quickest < Duration::from_millis(500) {
            return;
        }
    }
    panic!("{what} is not at once: {quickest:?}");
}

pub struct Place {
    _dir: tempfile::TempDir,
    pub root: PathBuf,
}

/// A temporary folder, without links in its path.
pub fn place() -> Place {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    Place { _dir: dir, root }
}

impl Place {
    pub fn folder(&self, name: &str) -> PathBuf {
        let p = self.root.join(name);
        std::fs::create_dir_all(&p).unwrap();
        p
    }
}

pub fn engine() -> (ThClaws, Arc<Script>) {
    let script = Arc::new(Script::default());
    let s = script.clone();
    (ThClaws::new(|| None).provider(move || s.clone()), script)
}

/// Says yes to the tools in `yes`, no to the others, after a moment.
#[derive(Default)]
pub struct Person {
    pub yes: Vec<&'static str>,
    pub thinks: Duration,
    pub asked: Mutex<Vec<Ask>>,
}

impl Person {
    pub fn who_allows(yes: &[&'static str]) -> Arc<Self> {
        Arc::new(Self { yes: yes.to_vec(), ..Default::default() })
    }
    pub fn tools(&self) -> Vec<String> {
        self.asked.lock().unwrap().iter().map(|a| a.tool.clone()).collect()
    }
}

#[async_trait]
impl Approver for Person {
    async fn ask(&self, call: Ask) -> Answer {
        let yes = self.yes.contains(&call.tool.as_str());
        self.asked.lock().unwrap().push(call);
        tokio::time::sleep(self.thinks).await;
        if yes { Answer::Allow } else { Answer::Deny("not on a Friday".into()) }
    }
}

pub fn turn(cwd: &Path, script: &str) -> Turn {
    Turn { cwd: cwd.into(), prompt: script.into(), ..Default::default() }
}

pub async fn all(e: &ThClaws, t: Turn, a: Arc<dyn Approver>) -> Vec<Event> {
    let ev: Vec<Event> = tokio::time::timeout(LONG * 4, e.run(t, a, CancellationToken::new()).collect()).await.expect("the turn hangs");
    check(&ev);
    ev
}

/// The order every engine promises.
pub fn check(ev: &[Event]) {
    assert!(matches!(ev.first(), Some(Event::Session { .. })), "the session comes first: {ev:?}");
    assert!(matches!(ev.last(), Some(Event::Done(_))), "the end comes last: {ev:?}");
    assert_eq!(ev.iter().filter(|e| matches!(e, Event::Session { .. } | Event::Done(_))).count(), 2, "once each: {ev:?}");
    let mut open = Vec::new();
    for e in ev {
        match e {
            Event::ToolStart { id, .. } => open.push(id.clone()),
            Event::ToolEnd { id, .. } => {
                let at = open.iter().position(|o| o == id).unwrap_or_else(|| panic!("an end without a start: {id}"));
                open.remove(at);
            }
            _ => {}
        }
    }
    assert!(open.is_empty(), "calls without an end: {open:?}");
}

pub fn session(ev: &[Event]) -> String {
    let Some(Event::Session { id, .. }) = ev.first() else { panic!("no session") };
    id.clone()
}
pub fn text(ev: &[Event]) -> String {
    ev.iter().filter_map(|e| if let Event::Text(t) = e { Some(t.as_str()) } else { None }).collect()
}
pub fn outcome(ev: &[Event]) -> Outcome {
    let Some(Event::Done(o)) = ev.last() else { panic!("no end") };
    o.clone()
}
pub fn ends(ev: &[Event]) -> Vec<(bool, String)> {
    ev.iter().filter_map(|e| if let Event::ToolEnd { ok, output, .. } = e { Some((*ok, output.clone())) } else { None }).collect()
}
pub fn call(name: &str, input: Value) -> String {
    format!("call {name} {input}")
}
