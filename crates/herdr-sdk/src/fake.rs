//! A herdr with nothing behind it, for tests: a real socket that answers from a recording of herdr 0.9.5
//! (`recorded.json`: two spaces, `api` with thClaws and a shell, `web` with omp), or with what the test says.
//!
//! ```no_run
//! # async fn f(dir: &std::path::Path) -> herdr_sdk::Result<()> {
//! use herdr_sdk::{Home, fake::{self, FakeHerdr}};
//!
//! let herdr = FakeHerdr::start(dir, "demo");
//! herdr.on("pane.close", |_| fake::error("pane_not_found", "pane w1:p2 not found"));
//! assert!(Home::at(dir).session("demo")?.close_pane("w1:p2").await.is_err());
//! assert_eq!(herdr.asked("pane.close").len(), 1);
//! # Ok(()) }
//! ```

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::broadcast;
use tokio::task::JoinHandle;

type Answer = Arc<dyn Fn(&Value) -> Value + Send + Sync>;

struct State {
    answers: Mutex<HashMap<String, Answer>>,
    asked: Mutex<Vec<(String, Value)>>,
    events: broadcast::Sender<Value>,
}

pub struct FakeHerdr {
    state: Arc<State>,
    socket: PathBuf,
    server: JoinHandle<()>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// What herdr sent: an answer (`{result}` or `{error}`) by its method, errors as `error <method>`, and `events`.
pub fn recorded() -> Value {
    serde_json::from_str(include_str!("recorded.json")).expect("recorded.json is JSON")
}

/// A good answer.
pub fn result(result: Value) -> Value {
    json!({ "result": result })
}
/// herdr says no.
pub fn error(code: &str, message: &str) -> Value {
    json!({ "error": { "code": code, "message": message } })
}

impl FakeHerdr {
    /// Listen as the session `name` of the herdr whose folder is `home`. Call it inside a tokio runtime.
    pub fn start(home: &Path, name: &str) -> Self {
        let folder = if name == crate::DEFAULT { home.to_path_buf() } else { home.join("sessions").join(name) };
        std::fs::create_dir_all(&folder).expect("the session's folder");
        let socket = folder.join("herdr.sock");
        let listener = UnixListener::bind(&socket).expect("a socket (its path must be shorter than 104 bytes)");
        let state = Arc::new(State { answers: Default::default(), asked: Default::default(), events: broadcast::channel(64).0 });
        let Value::Object(all) = recorded() else { unreachable!("recorded.json is an object") };
        for (method, answer) in all.into_iter().filter(|(k, _)| !k.contains(' ') && k != "events") {
            lock(&state.answers).insert(method, Arc::new(move |_| answer.clone()));
        }
        let s = state.clone();
        let server = tokio::spawn(async move {
            while let Ok((c, _)) = listener.accept().await {
                tokio::spawn(serve(c, s.clone()));
            }
        });
        Self { state, socket, server }
    }

    /// From now on `method` is answered by this function of its params: [`result`], [`error`], or `null` for no answer at
    /// all (a herdr that hangs).
    pub fn on(&self, method: &str, answer: impl Fn(&Value) -> Value + Send + Sync + 'static) {
        lock(&self.state.answers).insert(method.into(), Arc::new(answer));
    }

    /// Send a line to everybody who subscribed.
    pub fn tell(&self, event: Value) {
        let _ = self.state.events.send(event);
    }

    /// The params of every call of this method so far.
    pub fn asked(&self, method: &str) -> Vec<Value> {
        lock(&self.state.asked).iter().filter(|(m, _)| m == method).map(|(_, p)| p.clone()).collect()
    }
}

impl Drop for FakeHerdr {
    fn drop(&mut self) {
        self.server.abort();
        let _ = std::fs::remove_file(&self.socket);
    }
}

async fn serve(c: UnixStream, state: Arc<State>) -> Option<()> {
    let mut c = BufReader::new(c);
    let mut line = String::new();
    c.read_line(&mut line).await.ok().filter(|n| *n > 0)?;
    let request: Value = serde_json::from_str(&line).ok()?;
    let method = request["method"].as_str()?.to_string();
    lock(&state.asked).push((method.clone(), request["params"].clone()));
    let mut events = state.events.subscribe();
    let answer = lock(&state.answers).get(&method).cloned();
    let mut answer = match answer {
        Some(f) => f(&request["params"]),
        None if method == "events.subscribe" => result(json!({ "type": "subscription_started" })),
        None => error("invalid_request", &format!("invalid request: unknown variant `{method}`, expected one of `ping`")),
    };
    if answer.is_null() {
        // hold the connection until the other side gives up
        let _ = c.read_line(&mut line).await;
        return None;
    }
    answer["id"] = request["id"].clone();
    let mut say = answer.to_string();
    loop {
        say.push('\n');
        c.write_all(say.as_bytes()).await.ok()?;
        if method != "events.subscribe" || answer.get("error").is_some() {
            return None;
        }
        say = events.recv().await.ok()?.to_string();
    }
}
