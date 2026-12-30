//! A very long answer and a reader that fell asleep. Alone in its file: it measures the memory of its whole process.
#![cfg(target_os = "linux")]

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use common::Server;
use futures::StreamExt;
use purr_engine::{Approver, CancellationToken, Engine, Event, Events, Model, Outcome, Status, Turn, Usage, new_session_id};
use purrclaws::sessions::transcripts;
use reqwest::Method;
use serde_json::{Value, json};

const MB: usize = 150;

struct Talker;
#[async_trait]
impl Engine for Talker {
    fn id(&self) -> &'static str {
        "fake"
    }
    fn label(&self) -> &'static str {
        "Talker"
    }
    fn note(&self) -> &'static str {
        "a test"
    }
    async fn status(&self) -> Status {
        Status { ready: true, text: String::new() }
    }
    async fn models(&self) -> purr_engine::Result<Vec<Model>> {
        Ok(vec![])
    }
    fn run(&self, _: Turn, _: Arc<dyn Approver>, _: CancellationToken) -> Events {
        let word = "purr ".repeat(200); // 1 kB
        let begin = Event::Session { id: new_session_id(), model: None, version: "Talker 1".into() };
        futures::stream::iter([begin])
            .chain(futures::stream::iter(0..MB * 1000).map(move |_| Event::Text(word.clone())))
            .chain(futures::stream::iter([Event::Done(Outcome::ok(Usage::default(), 1))]))
            .boxed()
    }
}

/// Memory this process has in use, in MB.
fn memory() -> usize {
    let s = std::fs::read_to_string("/proc/self/statm").unwrap();
    s.split(' ').nth(1).unwrap().parse::<usize>().unwrap() * 4096 / 1024 / 1024
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_very_long_answer_does_not_fill_the_memory() {
    let s = Server::start().await;
    s.app.engines.add(Arc::new(Talker));
    let before = memory();
    // a reader that takes a little and then sleeps with the page open: the turn waits for it, nothing is heaped up, and
    // after a while it goes on without it
    s.app.chat.patience.write().unwrap().reader = Duration::from_millis(400);
    let body = json!({ "prompt": "x", "cwd": s.app.settings.home, "engine": "fake" }).to_string();
    let mut resp = s.ask(Method::POST, "/api/turn", &[("content-type", "application/json")], Some(&body)).await;
    assert_eq!(resp.status(), 200);
    resp.chunk().await.unwrap();
    // the most it ever has: with the reader asleep, and while the turn goes on without it
    let mut most = 0;
    let t = Instant::now();
    while !s.app.chat.busy().is_empty() {
        assert!(t.elapsed() < Duration::from_secs(180), "the turn ends");
        tokio::time::sleep(Duration::from_millis(10)).await;
        most = most.max(memory());
    }
    let timings: Value = s.get("/api/timings").await.json().await.unwrap();
    let e = transcripts::find(&s.app, timings[0]["session"].as_str().unwrap()).unwrap();
    assert!(std::fs::metadata(&e.file).unwrap().len() as usize > MB * 1_000_000, "all of it is kept");
    let after = memory();
    drop(resp);
    println!("memory in MB: {before} before, {most} at most, {after} after {MB} MB of answer");
    assert!(most < before + 60 && after < before + 60, "{before} {most} {after}");
}
