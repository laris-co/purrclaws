use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use socket2::{Domain, SockAddr, Socket, Type};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::time::{sleep, timeout};

use crate::types::*;
use crate::{Error, Result};

/// herdr reads at most this much of a request, then drops the connection without a word.
const MAX_REQUEST: usize = 1024 * 1024;
/// More than any answer: a pane read is at most 1000 lines, a snapshot some hundred KB.
const MAX_ANSWER: u64 = 64 * 1024 * 1024;
/// herdr gives its own answer up after 5 s, and says so.
const PATIENCE: Duration = Duration::from_secs(6);

/// One herdr session. Cloning is cheap; there is no connection between calls (herdr takes one request per connection),
/// so a herdr that restarts is found again by itself.
#[derive(Debug, Clone)]
pub struct Herdr {
    name: Arc<str>,
    socket: Arc<Path>,
    patience: Duration,
}

/// What to read of a pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Read {
    pub source: Source,
    /// at most 1000; herdr's own default is all of the visible screen, or the last 80 lines
    pub lines: Option<u32>,
    /// with the colours (ANSI escape codes)
    pub colours: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// what a person sees now, also when it is scrolled up
    Visible,
    /// the end of its history, broken into lines as wide as the pane
    Recent,
    /// the same, with the lines as the program wrote them
    RecentUnwrapped,
}

impl Read {
    pub fn visible() -> Self {
        Self { source: Source::Visible, lines: None, colours: false }
    }
    pub fn recent(lines: u32) -> Self {
        Self { source: Source::Recent, lines: Some(lines), colours: false }
    }
    pub fn unwrapped(lines: u32) -> Self {
        Self { source: Source::RecentUnwrapped, lines: Some(lines), colours: false }
    }
    pub fn in_colour(self) -> Self {
        Self { colours: true, ..self }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Toward {
    #[default]
    Right,
    Down,
}

/// A new pane beside another one.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Split {
    pub direction: Toward,
    /// not given: the folder of the pane that is split
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// how much the old pane keeps, 0 to 1; not given: half
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ratio: Option<f32>,
    pub focus: bool,
}

/// A new space.
#[derive(Debug, Clone, Default)]
pub struct NewWorkspace {
    /// It must be there: herdr opens the home folder without a word when it is not.
    pub cwd: Option<String>,
    pub label: Option<String>,
    /// typed into its first pane, with Enter
    pub command: Option<String>,
    /// show it to the person at the screen
    pub focus: bool,
}

/// A new tab in a space.
#[derive(Debug, Clone, Default)]
pub struct NewTab {
    pub workspace_id: String,
    pub cwd: Option<String>,
    pub label: Option<String>,
    pub command: Option<String>,
    pub focus: bool,
}

impl Herdr {
    /// A session by its socket. [`crate::Home::session`] finds the socket by the session's name.
    pub fn new(name: &str, socket: impl Into<PathBuf>) -> Self {
        Self { name: name.into(), socket: socket.into().into(), patience: PATIENCE }
    }

    /// Wait at most this long for an answer (6 s when not said).
    pub fn with_timeout(mut self, t: Duration) -> Self {
        self.patience = t;
        self
    }

    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn socket(&self) -> &Path {
        &self.socket
    }

    /// Does somebody listen at its socket?
    pub async fn is_running(&self) -> bool {
        match timeout(Duration::from_secs(1), UnixStream::connect(&self.socket)).await {
            // its queue of callers is full: somebody is there, and busy. Called stopped, it would be started a second time.
            Ok(Err(e)) => e.kind() == ErrorKind::WouldBlock,
            r => matches!(r, Ok(Ok(_))),
        }
    }

    /// Which herdr this is. `protocol` differs from [`crate::PROTOCOL`] for an older or newer one; most calls work anyway.
    pub async fn hello(&self) -> Result<Hello> {
        read_as("ping", self.ask("ping", json!({}), self.patience).await?)
    }

    // ── what is there ────────────────────────────────────────────────────────────────────────────────────────────

    /// The coding agents herdr recognizes. It does not know every program: see [`Herdr::running`] for the others.
    pub async fn agents(&self) -> Result<Vec<Agent>> {
        self.part("agent.list", json!({}), "agents").await
    }
    /// One agent, by its pane or the name it was given.
    pub async fn agent(&self, target: &str) -> Result<Agent> {
        self.part("agent.get", json!({ "target": target }), "agent").await
    }
    pub async fn workspaces(&self) -> Result<Vec<Workspace>> {
        self.part("workspace.list", json!({}), "workspaces").await
    }
    /// The tabs of one space, or of all.
    pub async fn tabs(&self, workspace: Option<&str>) -> Result<Vec<Tab>> {
        self.part("tab.list", json!({ "workspace_id": workspace }), "tabs").await
    }
    /// The panes of one space, or of all. Their sizes are in [`Herdr::snapshot`].
    pub async fn panes(&self, workspace: Option<&str>) -> Result<Vec<Pane>> {
        self.part("pane.list", json!({ "workspace_id": workspace }), "panes").await
    }
    pub async fn pane(&self, pane: &str) -> Result<Pane> {
        self.part("pane.get", json!({ "pane_id": pane }), "pane").await
    }
    /// The programs that run in a pane's foreground, with their arguments.
    pub async fn running(&self, pane: &str) -> Result<Running> {
        self.part("pane.process_info", json!({ "pane_id": pane }), "process_info").await
    }
    /// All of it in one answer, with the layouts.
    pub async fn snapshot(&self) -> Result<Snapshot> {
        self.part("session.snapshot", json!({}), "snapshot").await
    }
    pub async fn read(&self, pane: &str, what: Read) -> Result<Screen> {
        let format = if what.colours { "ansi" } else { "text" };
        let p = json!({ "pane_id": pane, "source": what.source, "lines": what.lines, "format": format, "strip_ansi": !what.colours });
        self.part("pane.read", p, "read").await
    }

    // ── typing ───────────────────────────────────────────────────────────────────────────────────────────────────

    /// Type text into a pane, without Enter.
    pub async fn send_text(&self, pane: &str, text: &str) -> Result<()> {
        self.done("pane.send_text", json!({ "pane_id": pane, "text": text })).await
    }
    /// Press keys, one after the other: `Enter`, `Down`, `esc`, `ctrl+c`, `y`.
    pub async fn send_keys<S: AsRef<str>>(&self, pane: &str, keys: &[S]) -> Result<()> {
        let keys: Vec<_> = keys.iter().map(AsRef::as_ref).collect();
        self.done("pane.send_keys", json!({ "pane_id": pane, "keys": keys })).await
    }
    /// Type a line and press Enter: a command at a shell. It says nothing about what the command does.
    pub async fn run(&self, pane: &str, command: &str) -> Result<()> {
        self.done("pane.send_input", json!({ "pane_id": pane, "text": command, "keys": ["Enter"] })).await
    }
    /// Give an agent a message. [`Error::Blocked`] when it waits at a question of its own; [`Error::NotFound`] when herdr
    /// knows no agent there (it may still be one herdr does not recognize: [`Herdr::run`] types into any pane).
    pub async fn prompt(&self, target: &str, text: &str) -> Result<Agent> {
        self.part("agent.prompt", json!({ "target": target, "text": text }), "agent").await
    }
    /// The same, and wait until the agent is in one of these states (none given: herdr's own idea of finished).
    pub async fn prompt_and_wait(&self, target: &str, text: &str, until: &[Status], at_most: Duration) -> Result<Agent> {
        let wait = json!({ "until": until, "timeout_ms": at_most.as_millis() as u64 });
        let v = self.call_within("agent.prompt", json!({ "target": target, "text": text, "wait": wait }), at_most + self.patience).await?;
        self.take("agent.prompt", v, "agent").await
    }

    // ── moving things ────────────────────────────────────────────────────────────────────────────────────────────

    pub async fn split(&self, pane: &str, how: Split) -> Result<Pane> {
        let mut p = serde_json::to_value(how).unwrap_or_default();
        p["target_pane_id"] = pane.into();
        self.part("pane.split", p, "pane").await
    }
    /// Close a pane and end what runs in it.
    pub async fn close_pane(&self, pane: &str) -> Result<()> {
        self.done("pane.close", json!({ "pane_id": pane })).await
    }
    pub async fn close_tab(&self, tab: &str) -> Result<()> {
        self.done("tab.close", json!({ "tab_id": tab })).await
    }
    pub async fn close_workspace(&self, workspace: &str) -> Result<()> {
        self.done("workspace.close", json!({ "workspace_id": workspace })).await
    }
    pub async fn focus_pane(&self, pane: &str) -> Result<()> {
        self.done("pane.focus", json!({ "pane_id": pane })).await
    }
    pub async fn focus_tab(&self, tab: &str) -> Result<()> {
        self.done("tab.focus", json!({ "tab_id": tab })).await
    }
    pub async fn focus_workspace(&self, workspace: &str) -> Result<()> {
        self.done("workspace.focus", json!({ "workspace_id": workspace })).await
    }
    /// Bring an agent forward: its space, its tab and its pane.
    pub async fn focus_agent(&self, target: &str) -> Result<()> {
        self.done("agent.focus", json!({ "target": target })).await
    }
    /// `None` takes the name away.
    pub async fn rename_pane(&self, pane: &str, label: Option<&str>) -> Result<()> {
        self.done("pane.rename", json!({ "pane_id": pane, "label": label })).await
    }
    pub async fn rename_agent(&self, target: &str, name: Option<&str>) -> Result<()> {
        self.done("agent.rename", json!({ "target": target, "name": name })).await
    }
    pub async fn rename_tab(&self, tab: &str, label: &str) -> Result<()> {
        self.done("tab.rename", json!({ "tab_id": tab, "label": label })).await
    }
    pub async fn rename_workspace(&self, workspace: &str, label: &str) -> Result<()> {
        self.done("workspace.rename", json!({ "workspace_id": workspace, "label": label })).await
    }
    pub async fn create_workspace(&self, new: NewWorkspace) -> Result<Made> {
        let p = json!({ "cwd": new.cwd, "label": new.label, "focus": new.focus });
        self.make("workspace.create", p, new.command).await
    }
    pub async fn create_tab(&self, new: NewTab) -> Result<Made> {
        let p = json!({ "workspace_id": new.workspace_id, "cwd": new.cwd, "label": new.label, "focus": new.focus });
        self.make("tab.create", p, new.command).await
    }
    /// Stop the session's server: everything that runs in it ends.
    pub async fn stop(&self) -> Result<()> {
        self.done("server.stop", json!({})).await
    }

    async fn make(&self, method: &str, params: Value, command: Option<String>) -> Result<Made> {
        let v = self.call(method, params).await?;
        let made: Made = self.fit(method, read_as(method, v)).await?;
        if made.pane.pane_id.is_empty() {
            return Err(Error::Answer { method: method.into(), detail: "it did not name the new pane".into() });
        }
        if let Some(c) = command {
            self.run(&made.pane.pane_id, &c).await?;
        }
        Ok(made)
    }

    // ── the protocol ─────────────────────────────────────────────────────────────────────────────────────────────

    /// Any other call: herdr's `method` with its `params`; the answer's `result`. `herdr api schema --json` lists them all.
    pub async fn call(&self, method: &str, params: Value) -> Result<Value> {
        self.call_within(method, params, self.patience).await
    }

    async fn call_within(&self, method: &str, params: Value, at_most: Duration) -> Result<Value> {
        let r = self.ask(method, params, at_most).await;
        self.fit(method, r).await
    }

    async fn done(&self, method: &str, params: Value) -> Result<()> {
        self.call(method, params).await.map(drop)
    }
    async fn part<T: DeserializeOwned>(&self, method: &str, params: Value, key: &str) -> Result<T> {
        let v = self.call(method, params).await?;
        self.take(method, v, key).await
    }
    async fn take<T: DeserializeOwned>(&self, method: &str, mut result: Value, key: &str) -> Result<T> {
        let r = match result.get_mut(key) {
            Some(v) => read_as(method, v.take()),
            None => Err(Error::Answer { method: method.into(), detail: format!("no \"{key}\" in it") }),
        };
        self.fit(method, r).await
    }

    /// A call herdr does not understand, or an answer we do not: when the versions differ, that is why, so say it.
    pub(crate) async fn fit<T>(&self, method: &str, r: Result<T>) -> Result<T> {
        let detail = match &r {
            Err(Error::Refused { code, message, .. }) if code == "invalid_request" || code == "unknown_method" => {
                message.split(", expected one of").next().unwrap_or(message).to_string()
            }
            Err(Error::Answer { detail, .. }) => detail.clone(),
            _ => return r,
        };
        match self.ask("ping", json!({}), self.patience).await.and_then(|v| read_as::<Hello>("ping", v)) {
            Ok(h) if h.protocol != crate::PROTOCOL => {
                Err(Error::Protocol { version: h.version, protocol: h.protocol, method: method.into(), detail })
            }
            _ => r,
        }
    }

    /// One request on a connection of its own.
    async fn ask(&self, method: &str, params: Value, at_most: Duration) -> Result<Value> {
        let answer = async {
            let mut lines = self.open(method, params).await?;
            next_line(&mut lines).await?.ok_or_else(|| Error::Closed { session: self.name.to_string() })
        };
        let line = timeout(at_most, answer).await.map_err(|_| self.too_late(method, at_most))??;
        result_of(method, &line)
    }

    /// Connect and send a request; the connection to read the answer from.
    pub(crate) async fn open(&self, method: &str, params: Value) -> Result<BufReader<UnixStream>> {
        let mut request = Map::new();
        request.insert("id".into(), "herdr-sdk".into());
        request.insert("method".into(), method.into());
        request.insert("params".into(), params);
        let mut line = Value::Object(request).to_string();
        line.push('\n');
        if line.len() > MAX_REQUEST {
            return Err(Error::TooLong(line.len()));
        }
        let started = tokio::time::Instant::now();
        let (mut c, sent) = loop {
            match connect_and_send(&self.socket, line.as_bytes()) {
                Ok((c, sent)) => break (UnixStream::from_std(c)?, sent),
                // more callers than herdr takes at once: its queue is full for a moment
                Err(e) if e.kind() == ErrorKind::WouldBlock && started.elapsed() < self.patience => sleep(Duration::from_millis(5)).await,
                Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused) => {
                    return Err(Error::NotRunning { session: self.name.to_string(), socket: self.socket.to_path_buf() });
                }
                Err(e) => return Err(self.broken(e)),
            }
        };
        c.write_all(&line.as_bytes()[sent..]).await.map_err(|e| self.broken(e))?;
        Ok(BufReader::new(c))
    }

    /// herdr went away while we wrote: the same as an answer that never comes.
    fn broken(&self, e: std::io::Error) -> Error {
        match e.kind() {
            ErrorKind::ConnectionReset | ErrorKind::BrokenPipe => Error::Closed { session: self.name.to_string() },
            _ => e.into(),
        }
    }
    pub(crate) fn too_late(&self, method: &str, after: Duration) -> Error {
        Error::Timeout { session: self.name.to_string(), method: method.into(), after }
    }
    pub(crate) fn patience(&self) -> Duration {
        self.patience
    }
}

/// Connect, and send as much of the request as goes in at once, with nothing in between. herdr looks for the request the
/// moment it accepts the connection, and when it is not there yet it looks again 100 ms later. With tokio's own connect 9
/// of 6000 calls lost that race, more of them when several go out together; this way it was 1. Neither step waits.
fn connect_and_send(socket: &Path, line: &[u8]) -> std::io::Result<(std::os::unix::net::UnixStream, usize)> {
    let c = Socket::new(Domain::UNIX, Type::STREAM, None)?;
    c.set_nonblocking(true)?;
    c.connect(&SockAddr::unix(socket)?)?;
    let sent = match c.send(line) {
        Err(e) if e.kind() == ErrorKind::WouldBlock => 0,
        r => r?,
    };
    Ok((c.into(), sent))
}

/// The next line, without its end; `None` when herdr closed the connection.
pub(crate) async fn next_line(from: &mut BufReader<UnixStream>) -> Result<Option<Vec<u8>>> {
    let mut line = vec![];
    match from.take(MAX_ANSWER).read_until(b'\n', &mut line).await {
        Ok(_) => {}
        // closed in the middle of a write of ours or a read of theirs: the same as closed
        Err(e) if matches!(e.kind(), ErrorKind::ConnectionReset | ErrorKind::BrokenPipe) => return Ok(None),
        Err(e) => return Err(e.into()),
    }
    // a line without an end was cut off
    Ok(line.pop_if(|b| *b == b'\n').map(|_| line))
}

/// herdr's envelope: `{id, result}` or `{id, error: {code, message}}`.
pub(crate) fn result_of(method: &str, line: &[u8]) -> Result<Value> {
    let bad = |detail: String| Error::Answer { method: method.into(), detail };
    let mut v: Value = serde_json::from_slice(line).map_err(|e| bad(e.to_string()))?;
    if let Some(e) = v.get("error") {
        let s = |k: &str| e.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
        return Err(Error::from_herdr(method, s("code"), s("message")));
    }
    v.get_mut("result").map(Value::take).ok_or_else(|| bad("neither a result nor an error".into()))
}

/// `null` where we want a word or a number reads like a field that is not there: it gets its default. Otherwise one such
/// field of another herdr would cost us the whole list it stands in.
pub(crate) fn without_nulls(mut v: Value) -> Value {
    match &mut v {
        Value::Object(o) => {
            o.retain(|_, v| !v.is_null());
            o.values_mut().for_each(|v| *v = without_nulls(v.take()));
        }
        Value::Array(a) => a.iter_mut().for_each(|v| *v = without_nulls(v.take())),
        _ => {}
    }
    v
}

fn read_as<T: DeserializeOwned>(method: &str, v: Value) -> Result<T> {
    serde_json::from_value(without_nulls(v)).map_err(|e| Error::Answer { method: method.into(), detail: e.to_string() })
}
