//! A page at the terminal: a server whose thClaws is a shell script, and the WebSocket.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use futures::{SinkExt, StreamExt};
use purr_engine::{Approver, CancellationToken, Engine, Events, Kept, Message as Msg, Model, Part, Role, Status, TerminalCommand, Turn};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::{Error, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

use super::Server;

pub const S1: &str = "11111111-2222-3333-4444-555555555555";
/// a session the engine does not have
pub const UNKNOWN: &str = "99999999-2222-3333-4444-555555555555";

/// thClaws, as far as a terminal cares: the script it runs, and a file with one message per line as its own history.
struct Shell(&'static str, PathBuf, &'static str);
#[async_trait]
impl Engine for Shell {
    fn id(&self) -> &'static str {
        self.2
    }
    fn label(&self) -> &'static str {
        "thClaws"
    }
    fn note(&self) -> &'static str {
        ""
    }
    async fn status(&self) -> Status {
        Status { ready: true, text: "a shell".into() }
    }
    async fn models(&self) -> purr_engine::Result<Vec<Model>> {
        Ok(vec![])
    }
    fn run(&self, _: Turn, _: Arc<dyn Approver>, _: CancellationToken) -> Events {
        futures::stream::empty().boxed()
    }
    fn terminal(&self, _: &Path, session: Option<&str>, model: Option<&str>) -> Option<TerminalCommand> {
        let argv = if self.0.starts_with('/') { vec![self.0.into()] } else { ["sh", "-c", self.0].map(String::from).to_vec() };
        let env = [
            ("SAID".into(), self.1.display().to_string()),
            ("SESSION".to_string(), session.unwrap_or("new").to_string()),
            ("MODEL".into(), model.unwrap_or("-").into()),
        ];
        Some(TerminalCommand { argv, env: env.into() })
    }
    async fn terminal_on_new(&self, cwd: &Path, session: &str, model: Option<&str>) -> purr_engine::Result<TerminalCommand> {
        self.terminal(cwd, Some(session), model).ok_or(purr_engine::EngineError::Unsupported("thClaws"))
    }
    /// what it lists as kept: the one whose id a test wrote into `kept`, beside `said`
    async fn sessions(&self, _: Option<&Path>, _: usize) -> Vec<Kept> {
        let Ok(id) = std::fs::read_to_string(self.1.with_file_name("kept")) else { return vec![] };
        let cwd = self.1.parent().map(PathBuf::from).unwrap_or_default();
        let title = std::fs::read_to_string(self.1.with_file_name("titled")).ok();
        vec![Kept { id, cwd, title, first_prompt: "hello".into(), created_at: 1, modified_at: 1 }]
    }
    async fn history(&self, s: &str) -> Option<Vec<Msg>> {
        if s == UNKNOWN {
            return None;
        }
        let text = std::fs::read_to_string(&self.1).unwrap_or_else(|_| "said before\n".into());
        let one = |(n, l): (usize, &str)| Msg {
            id: n.to_string(),
            role: if n % 2 == 0 { Role::User } else { Role::Assistant },
            model: None,
            at: None,
            parts: vec![Part::Text(l.into())],
        };
        Some(text.lines().enumerate().map(one).collect())
    }
}

pub async fn server(script: &'static str) -> Server {
    server_as("thclaws", script).await
}

/// The same under another engine's name.
pub async fn server_as(engine: &'static str, script: &'static str) -> Server {
    let s = Server::start().await;
    s.app.engines.add(Arc::new(Shell(script, s.app.settings.home.join("said"), engine)));
    s
}

pub struct Ws {
    pub socket: WebSocketStream<MaybeTlsStream<TcpStream>>,
    /// all output so far
    pub seen: Vec<u8>,
    pub told: Vec<Value>,
    pub closed: Option<u16>,
}

impl Ws {
    pub async fn open(s: &Server, query: &str, headers: &[(&'static str, &str)]) -> Result<Self, (u16, String)> {
        let url = format!("{}/api/term?cwd={}&{query}", s.base.replace("http", "ws"), s.app.settings.home.display());
        let mut r = url.into_client_request().unwrap();
        for (k, v) in headers {
            r.headers_mut().insert(*k, v.parse().unwrap());
        }
        match connect_async(r).await {
            Ok((socket, _)) => Ok(Self { socket, seen: vec![], told: vec![], closed: None }),
            Err(Error::Http(r)) => {
                let v: Value = serde_json::from_slice(r.body().as_deref().unwrap_or_default()).unwrap_or_default();
                Err((r.status().as_u16(), v["error"].as_str().unwrap_or_default().into()))
            }
            Err(e) => panic!("{e}"),
        }
    }
    pub async fn say(&mut self, v: Value) {
        self.socket.send(Message::Text(v.to_string().into())).await.unwrap();
    }
    pub async fn type_in(&mut self, s: &str) {
        self.say(json!({ "type": "input", "data": s })).await;
    }
    /// Read until this is true; false when it is not within a minute or the socket ends.
    pub async fn until(&mut self, ok: impl Fn(&Self) -> bool) -> bool {
        let end = Instant::now() + Duration::from_secs(60);
        while !ok(self) {
            match tokio::time::timeout_at(end.into(), self.socket.next()).await {
                Ok(Some(Ok(Message::Binary(b)))) => self.seen.extend_from_slice(&b),
                Ok(Some(Ok(Message::Text(t)))) => self.told.push(serde_json::from_str(&t).unwrap()),
                Ok(Some(Ok(Message::Close(c)))) => {
                    self.closed = Some(c.map_or(0, |c| c.code.into()));
                    return ok(self);
                }
                Ok(Some(Ok(_))) => {}
                _ => return ok(self),
            }
        }
        true
    }
    /// the end of the output (after a flood, all of it takes too long to look through at every message)
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.seen[self.seen.len().saturating_sub(20_000)..]).into_owned()
    }
    pub async fn shows(&mut self, words: &str) {
        assert!(self.until(|w| w.text().contains(words)).await, "no {words:?} in {:?} {:?}", self.text(), self.told);
    }
    pub async fn ended(&mut self) -> i64 {
        assert!(self.until(|w| w.told.iter().any(|t| t["type"] == "exit")).await, "no exit: {:?} {:?}", self.text(), self.told);
        self.told.iter().find(|t| t["type"] == "exit").unwrap()["code"].as_i64().unwrap()
    }
}

pub async fn info(s: &Server) -> Value {
    s.get("/api/info").await.json::<Value>().await.unwrap()["terminals"].clone()
}
