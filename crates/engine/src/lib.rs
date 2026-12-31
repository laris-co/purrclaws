//! What an engine is to purrclaws: something that runs one turn of a chat in a folder and tells what happens.
//!
//! thClaws and omp are the two engines (`thclaws-sdk`, `omp-sdk`). The server knows only this crate's types: it starts a
//! [`Turn`], reads [`Event`]s until [`Event::Done`], and answers the engine's questions through an [`Approver`].
//!
//! Rules every engine keeps:
//!
//! - **It asks before it acts.** Any tool that writes, runs or fetches goes through [`Approver::ask`] first, and runs only
//!   on [`Answer::Allow`] or [`Answer::AllowAlways`]. A question nobody answered, a cancelled turn or a failed channel is
//!   a no (fail closed). The engine never decides by itself that a mode allows something: the approver does.
//! - **One stream, in order.** [`Event::Session`] comes first and once. Every [`Event::ToolStart`] has its
//!   [`Event::ToolEnd`]. [`Event::Done`] is last, always, also after an error or a cancel.
//! - **Session ids are UUIDs** (36 characters, lower case): the page, the routes and the file names rely on it.
//! - **Keys stay in memory.** No key in an environment variable of a child process, a file, an event or an error text.

use std::collections::BTreeMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use futures::stream::BoxStream;
use serde::{Deserialize, Serialize};
use serde_json::Value;
pub use tokio_util::sync::CancellationToken;

pub mod fake;
mod keys;
pub use keys::is_model_key;

/// What an engine may do without a person, as the page names it (Ask me, Accept edits, Skip all).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Mode {
    /// every tool that writes, runs or fetches asks
    #[default]
    #[serde(rename = "default")]
    Ask,
    /// edits inside the folder pass, the rest asks
    #[serde(rename = "acceptEdits")]
    AcceptEdits,
    /// everything passes
    #[serde(rename = "bypassPermissions")]
    SkipAll,
    /// read only: tools that change something are not offered at all
    #[serde(rename = "plan")]
    Plan,
}

impl Mode {
    /// The mode by its wire name; anything unknown is [`Mode::Ask`].
    pub fn of(name: &str) -> Self {
        match name {
            "acceptEdits" => Self::AcceptEdits,
            "bypassPermissions" => Self::SkipAll,
            "plan" => Self::Plan,
            _ => Self::Ask,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Ask => "default",
            Self::AcceptEdits => "acceptEdits",
            Self::SkipAll => "bypassPermissions",
            Self::Plan => "plan",
        }
    }
}

/// A staged upload that goes with the prompt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Attachment {
    pub path: PathBuf,
    pub media_type: String,
}

/// The walls around a turn of a person who is not an admin: files only inside `root`, no shell, no network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fence {
    pub root: PathBuf,
}

/// One turn: a prompt, the folder it runs in and what goes with it.
#[derive(Debug, Clone, Default)]
pub struct Turn {
    /// the folder; absolute, and it exists
    pub cwd: PathBuf,
    pub prompt: String,
    pub attachments: Vec<Attachment>,
    /// continue this session of the engine; `None` starts a new one
    pub resume: Option<String>,
    /// what was said in `resume` so far, words only: for an engine that has no record of it any more (its file is gone, or
    /// another server ran that chat). It begins one with these. Empty when it has its own
    pub before: Vec<Message>,
    /// `provider/id`, with `:thinking` behind it when one was chosen; `None` is the engine's default
    pub model: Option<String>,
    pub mode: Mode,
    /// added to the engine's own system prompt: a team member's soul, what the hub and the brain say
    pub append_system: Option<String>,
    pub fence: Option<Fence>,
    /// variables for the commands the engine runs (the folder's `.envrc`); never a model key
    pub env: BTreeMap<String, String>,
    /// this turn's own GLM key, when the folder or a provider from Settings brings one; `None` is the engine's own key.
    /// Only an engine that says [`Engine::takes_key`] gets one
    pub key: Option<Key>,
    /// where [`Turn::model`] is asked, when that is not Z.ai. Only an engine that [`Engine::speaks`] its wire gets one
    pub service: Option<Service>,
}

/// A model's size for a picker: `1M tokens of context`
pub fn context_in_words(tokens: u32) -> String {
    match tokens {
        1_000_000.. => format!("{}M tokens of context", tokens / 1_000_000),
        _ => format!("{}k tokens of context", tokens / 1000),
    }
}

/// How one talks to a model service.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Wire {
    /// OpenAI's chat completions, at `<base>/chat/completions`: most services, and a server of one's own (vLLM, llama.cpp,
    /// Ollama)
    Chat,
    /// Anthropic's messages, at `<base>/v1/messages`
    Messages,
}

/// A model service of Settings, as a turn gets it. The engine is told everything it needs, so it knows no service by itself:
/// one that runs inside the server gets the address and the key, one outside would get the server's own door and a ticket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Service {
    /// what stands before the model's name: `anthropic` in `anthropic/claude-opus-5-6`
    pub id: String,
    /// what people call it: `Anthropic`
    pub name: String,
    pub wire: Wire,
    /// what stands before the route of the wire, without a `/` at its end
    pub base_url: String,
    /// `None`: a server of one's own that asks for none
    pub key: Option<Key>,
    /// tokens this model takes at once, the answer included, when the service says so
    pub context: Option<u32>,
}

impl Service {
    /// The model's name as the service knows it: `anthropic/claude-opus-5-6` → `claude-opus-5-6`
    pub fn upstream<'a>(&self, model: &'a str) -> &'a str {
        model.strip_prefix(self.id.as_str()).and_then(|m| m.strip_prefix('/')).unwrap_or(model)
    }
}

/// A model key: it cannot be printed or logged by mistake.
#[derive(Clone, PartialEq, Eq)]
pub struct Key(String);

impl Key {
    pub fn new(s: impl Into<String>) -> Self {
        Self(s.into())
    }
    /// The key itself: only where it is handed to the service it opens.
    pub fn expose(&self) -> &str {
        &self.0
    }
}
impl std::fmt::Debug for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Key(***)")
    }
}

/// Something an engine keeps running between turns (a host process), and the sessions it holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Warm {
    pub key: String,
    pub busy: bool,
    pub sessions: Vec<String>,
}

/// What a tool does, for the approver and the approval card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToolKind {
    Read,
    Search,
    Edit,
    Execute,
    Fetch,
    Think,
    Other,
}

impl ToolKind {
    /// Does it change something, run something or leave the machine? Then a person is asked.
    pub fn needs_a_person(self) -> bool {
        !matches!(self, Self::Read | Self::Search | Self::Think)
    }
}

/// A tool call that waits for a yes.
#[derive(Debug, Clone, PartialEq)]
pub struct Ask {
    /// the tool's name as the engine calls it: `Bash`, `Write`, `edit`
    pub tool: String,
    pub kind: ToolKind,
    pub input: Value,
    /// the same id as the [`Event::ToolStart`] of this call, when the engine has one
    pub tool_use_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Allow,
    /// this call, and this tool for the rest of the session
    AllowAlways,
    /// no, and why (the model is told)
    Deny(String),
}

impl Answer {
    pub fn allowed(&self) -> bool {
        !matches!(self, Self::Deny(_))
    }
}

/// Who answers an engine's questions. The server's one knows the turn's mode, what was always allowed, and the person.
#[async_trait]
pub trait Approver: Send + Sync {
    async fn ask(&self, call: Ask) -> Answer;
}

/// Says no to everything: for a turn nobody watches.
pub struct DenyAll;
#[async_trait]
impl Approver for DenyAll {
    async fn ask(&self, _call: Ask) -> Answer {
        Answer::Deny("nobody is here to ask".into())
    }
}

/// Says yes to everything: Skip all, and tests.
pub struct AllowAll;
#[async_trait]
impl Approver for AllowAll {
    async fn ask(&self, _call: Ask) -> Answer {
        Answer::Allow
    }
}

/// A picture a tool gave back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Image {
    pub media_type: String,
    /// base64
    pub data: String,
}

/// Tokens of one turn (0 when the engine does not say).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    /// input tokens that were not in the cache
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    /// the model finished
    End,
    /// the person (or the server) stopped it
    Cancelled,
    /// it hit a limit: steps, or the model's output size
    Limit,
    /// it failed; [`Outcome::error`] says how
    Failed,
}

/// How a turn ended.
#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub stop: Stop,
    pub usage: Usage,
    /// how many times the model was called
    pub steps: u32,
    pub cost_usd: f64,
    /// time spent waiting for the model, when the engine measures it
    pub api_ms: Option<u64>,
    /// what went wrong, in words a person can read; no key in it
    pub error: Option<String>,
}

impl Outcome {
    pub fn ok(usage: Usage, steps: u32) -> Self {
        Self { stop: Stop::End, usage, steps, cost_usd: 0.0, api_ms: None, error: None }
    }
    pub fn failed(error: impl Into<String>) -> Self {
        Self { stop: Stop::Failed, usage: Usage::default(), steps: 0, cost_usd: 0.0, api_ms: None, error: Some(error.into()) }
    }
    pub fn cancelled() -> Self {
        Self { stop: Stop::Cancelled, usage: Usage::default(), steps: 0, cost_usd: 0.0, api_ms: None, error: None }
    }
}

/// What happens during a turn, in order.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// the session this turn runs in: first, and once
    Session {
        id: String,
        /// the model that answers, `provider/id`
        model: Option<String>,
        /// the engine's name and version: `thClaws 0.162.0`
        version: String,
    },
    /// a piece of the answer
    Text(String),
    /// a piece of the model's thinking
    Thinking(String),
    ToolStart {
        id: String,
        name: String,
        input: Value,
    },
    /// the call ended: its result, or why it did not run
    ToolEnd {
        id: String,
        ok: bool,
        output: String,
        images: Vec<Image>,
    },
    /// something the engine says about itself, for the log only
    Note(String),
    /// the end: last, and once
    Done(Outcome),
}

/// Can a turn run on this engine now, and what does it say of itself?
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Status {
    pub ready: bool,
    pub text: String,
}

/// One entry of the model picker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Model {
    pub value: String,
    pub display_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// tokens it takes at once, when that is known. The page has it in words, in the line above
    #[serde(skip)]
    pub context: Option<u32>,
}

/// A session the engine keeps in its own store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept {
    pub id: String,
    pub cwd: PathBuf,
    pub title: Option<String>,
    pub first_prompt: String,
    /// ms since epoch
    pub created_at: u64,
    pub modified_at: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    User,
    Assistant,
}

/// A piece of a message, as the page draws it.
#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    Text(String),
    Thinking(String),
    ToolUse { id: String, name: String, input: Value },
    ToolResult { id: String, ok: bool, output: String, images: Vec<Image> },
    Image(Image),
}

/// One message of a session's history.
#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub id: String,
    pub role: Role,
    pub model: Option<String>,
    /// ms since epoch, when the engine kept it
    pub at: Option<u64>,
    pub parts: Vec<Part>,
}

/// The command that opens a session (or a new one) in a terminal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalCommand {
    pub argv: Vec<String>,
    pub env: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EngineError {
    #[error("{0} cannot do that")]
    Unsupported(&'static str),
    #[error("no such session: {0}")]
    NoSession(String),
    #[error("{0}")]
    Failed(String),
}

pub type Result<T, E = EngineError> = std::result::Result<T, E>;
pub type Events = BoxStream<'static, Event>;

#[async_trait]
pub trait Engine: Send + Sync {
    /// what config files, a folder's settings and a turn name it by: `thclaws`
    fn id(&self) -> &'static str;
    /// what people call it: `thClaws`
    fn label(&self) -> &'static str;
    /// one line for the picker
    fn note(&self) -> &'static str;

    async fn status(&self) -> Status;
    async fn models(&self) -> Result<Vec<Model>>;
    /// Does a turn run on its own key ([`Turn::key`]) when it brings one? An engine that says no knows only the key it was
    /// made with, and the server then refuses a turn with another one instead of running it on the wrong account.
    fn takes_key(&self) -> bool {
        false
    }
    /// Not ready, and a key is all that is missing: a turn that brings its own ([`Turn::key`]), or one on another service
    /// ([`Turn::service`]), can run.
    async fn lacks_only_a_key(&self) -> bool {
        false
    }
    /// Which services besides Z.ai it can ask ([`Turn::service`]). The server refuses a turn on any other in words, before
    /// anything is sent.
    fn speaks(&self) -> &'static [Wire] {
        &[]
    }
    /// What it keeps warm now.
    async fn warm(&self) -> Vec<Warm> {
        Vec::new()
    }

    /// Run a turn. The events come on the stream; cancelling the token ends it with [`Stop::Cancelled`], and so does
    /// dropping the stream (nothing keeps running for a turn nobody reads).
    fn run(&self, turn: Turn, approver: Arc<dyn Approver>, cancel: CancellationToken) -> Events;

    /// The sessions it keeps itself, newest first; of one folder, or of all.
    async fn sessions(&self, _dir: Option<&Path>, _limit: usize) -> Vec<Kept> {
        Vec::new()
    }
    /// A session's messages; `None` when it is not one of its own.
    async fn history(&self, _session: &str) -> Option<Vec<Message>> {
        None
    }
    /// When a session was written last, in ms, whoever wrote it (a turn, or its own program in a terminal); `None` when that is
    /// not known. It is asked every few seconds for each live session, so it reads no messages.
    async fn changed_at(&self, _session: &str) -> Option<u64> {
        None
    }

    /// Does it still have this session, of which it ran turns? Asked before every turn that goes on; a no brings
    /// [`Turn::before`]. An engine that cannot look (an agent of a plugin) is taken at its word.
    async fn knows(&self, _session: &str) -> bool {
        true
    }
    /// Copy a session to a new id, so both can go on from here.
    async fn fork(&self, _session: &str) -> Result<String> {
        Err(EngineError::Unsupported(self.label()))
    }
    /// The command that opens it in a terminal, when it has a terminal of its own.
    fn terminal(&self, _cwd: &Path, _session: Option<&str>, _model: Option<&str>) -> Option<TerminalCommand> {
        None
    }
    /// The command that opens a NEW session in a terminal, under an id we choose: so it is known from its first moment who
    /// writes that session. An engine that gives only ids of its own says [`EngineError::Unsupported`].
    async fn terminal_on_new(&self, _cwd: &Path, _session: &str, _model: Option<&str>) -> Result<TerminalCommand> {
        Err(EngineError::Unsupported(self.label()))
    }
    /// Let go of anything kept warm for a session (another writer takes it over).
    async fn release(&self, _session: &str) {}
    /// Stop cleanly: the server is going down.
    async fn close(&self) {}
}

/// A new session id.
pub fn new_session_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// Is this a session id the page and the routes accept?
pub fn is_session_id(s: &str) -> bool {
    s.len() == 36 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b) || b == b'-')
}

/// `text` with every given secret cut out, for anything that is logged or shown. Where two of them overlap (a secret may
/// begin with another, shorter one) the whole stretch goes, whichever is named first.
pub fn without_secrets(text: &str, secrets: &[&str]) -> String {
    masked(text, &found(text, secrets))
}

/// Where the secrets stand in `text`: in order, and those that overlap as one.
fn found(text: &str, secrets: &[&str]) -> Vec<Range<usize>> {
    let mut all: Vec<Range<usize>> =
        secrets.iter().filter(|s| s.len() >= 8).flat_map(|s| text.match_indices(*s).map(|(at, m)| at..at + m.len())).collect();
    all.sort_unstable_by_key(|r| r.start);
    all.dedup_by(|next, kept| {
        let over = next.start < kept.end;
        if over {
            kept.end = kept.end.max(next.end);
        }
        over
    });
    all
}

fn masked(text: &str, found: &[Range<usize>]) -> String {
    masked_after(text, found, 0)
}

/// The same without its first `told` bytes, which were shown before.
fn masked_after(text: &str, found: &[Range<usize>], told: usize) -> String {
    let (mut out, mut done) = (String::with_capacity(text.len()), told.min(text.len()));
    for r in found {
        out.push_str(&text[done.min(r.start)..r.start]);
        out.push_str("<key>");
        done = r.end;
    }
    out.push_str(&text[done..]);
    out
}

/// Cuts secrets out of a text that comes in pieces: a secret may be printed half in one and half in the next. An end that
/// could be the beginning of a secret is held back until the next piece says what it is, whatever happens in between.
#[derive(Default)]
pub struct Cutter {
    secrets: Vec<String>,
    held: String,
    /// how much of `held` [`Cutter::pause`] has shown already
    told: usize,
}

/// A held end shorter than this is most likely the end of an ordinary word ("tests" before a secret that begins with "s").
const SHORT: usize = 4;

impl Cutter {
    pub fn new(secrets: impl IntoIterator<Item = String>) -> Self {
        Self { secrets: secrets.into_iter().filter(|s| s.len() >= 8).collect(), ..Default::default() }
    }
    /// The next piece: what may be shown now.
    pub fn next(&mut self, piece: &str) -> String {
        if self.secrets.is_empty() {
            return piece.into();
        }
        self.held.push_str(piece);
        let all: Vec<&str> = self.secrets.iter().map(String::as_str).collect();
        let text = self.held.as_str();
        let begins = |at: usize| text.get(at..).is_some_and(|end| all.iter().any(|s| s.len() > end.len() && s.starts_with(end)));
        let longest = all.iter().map(|s| s.len()).max().unwrap_or(0);
        let mut at = (text.len().saturating_sub(longest)..text.len()).find(|at| begins(*at)).unwrap_or(text.len());
        // a whole secret that the longer one begins with waits too: cut out alone, the rest of the longer one would show
        let mut whole = found(text, &all);
        if let Some(r) = whole.iter().find(|r| r.start < at && at < r.end) {
            at = r.start;
        }
        whole.retain(|r| r.end <= at);
        let shown = masked_after(&text[..at], &whole, self.told);
        self.held.drain(..at);
        self.told = self.told.saturating_sub(at);
        shown
    }
    /// Something else is shown next, a tool call or a card: a word must not end up on both sides of it. A held end of
    /// fewer than 4 bytes is shown now and still remembered, so what follows of a secret is cut out all the same. A longer
    /// one stays back.
    pub fn pause(&mut self) -> String {
        if self.held.len() >= SHORT {
            return String::new();
        }
        let now = self.held[self.told..].to_string();
        self.told = self.held.len();
        now
    }
    /// Nothing comes after it: what was held back.
    pub fn rest(&mut self) -> String {
        let (held, told) = (std::mem::take(&mut self.held), std::mem::take(&mut self.told));
        let all: Vec<&str> = self.secrets.iter().map(String::as_str).collect();
        masked_after(&held, &found(&held, &all), told)
    }
}

/// An error of Z.ai in words a person can act on, without a key in it. `raw` is what an engine got: the status and the
/// service's JSON (`401 {"error":{"message":…}}`), or what the network said.
pub fn service_error(raw: &str, model: &str, secrets: &[&str]) -> String {
    error_of(None, raw, model, secrets)
}

/// The same for the service this turn asked: [`Turn::service`], `None` for Z.ai.
pub fn error_of(service: Option<&Service>, raw: &str, model: &str, secrets: &[&str]) -> String {
    let who = service.map_or("Z.ai", |s| s.name.as_str());
    let raw = without_secrets(raw, secrets);
    let raw = raw.trim_start_matches("provider error: ").trim();
    let number = raw.strip_prefix("http ").unwrap_or(raw).split(|c: char| !c.is_ascii_digit()).next().unwrap_or_default();
    let status = Some(number).filter(|n| n.len() == 3).and_then(|n| n.parse::<u16>().ok()).filter(|n| (400..600).contains(n));
    // what the service itself says: its JSON's message, else the text behind the status
    let said = raw
        .find('{')
        .and_then(|at| serde_json::Deserializer::from_str(&raw[at..]).into_iter::<Value>().next()?.ok())
        .and_then(|v| ["/error/message", "/message", "/msg"].iter().find_map(|p| v.pointer(p)?.as_str().map(str::to_string)))
        .map(|m| format!(" It says: {}", m.trim()))
        .unwrap_or_default();
    match status {
        Some(s @ (401 | 403)) => match service {
            None => format!("Z.ai refused the key ({s}): check it, or make a new one at z.ai.{said}"),
            Some(x) if x.key.is_none() => format!("{who} asks for a key ({s}), and there is none for it here.{said}"),
            Some(_) => format!("{who} refused the key ({s}): check it.{said}"),
        },
        Some(402) => format!("The key has no credit left (402).{said}"),
        Some(429) => format!("The key has no quota left right now (429): try again later, or with a smaller model.{said}"),
        Some(404) => format!("{who} does not know {model} (404): pick another model.{said}"),
        Some(s @ 500..) => format!("{who} has a problem of its own ({s}): try again in a moment.{said}"),
        Some(s) => format!("{who} did not take the request ({s}).{said}"),
        None if no_network(raw) => format!("{who} cannot be reached: this computer has no way to it right now. Check the network."),
        None if raw.contains("stream idle") => "The model stopped answering in the middle: try again.".into(),
        None => raw.to_string(),
    }
}

fn no_network(raw: &str) -> bool {
    let low = raw.to_ascii_lowercase();
    const SIGNS: [&str; 10] = [
        "error sending request",
        "dns error",
        "connect error",
        "connection error",
        "connection refused",
        "connection reset",
        "network is unreachable",
        "unable to connect",
        "timed out",
        "fetch failed",
    ];
    SIGNS.iter().any(|m| low.contains(m))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_by_name_and_unknown_is_ask() {
        for m in [Mode::Ask, Mode::AcceptEdits, Mode::SkipAll, Mode::Plan] {
            assert_eq!(Mode::of(m.name()), m);
            assert_eq!(serde_json::to_value(m).unwrap(), m.name());
        }
        assert_eq!(Mode::of("root"), Mode::Ask);
    }

    #[test]
    fn reading_needs_nobody_the_rest_asks() {
        for k in [ToolKind::Read, ToolKind::Search, ToolKind::Think] {
            assert!(!k.needs_a_person());
        }
        for k in [ToolKind::Edit, ToolKind::Execute, ToolKind::Fetch, ToolKind::Other] {
            assert!(k.needs_a_person());
        }
    }

    #[test]
    fn session_ids() {
        assert!(is_session_id(&new_session_id()));
        assert!(!is_session_id("sess-18f6001ff45c0e63"));
        assert!(!is_session_id("../../../../../../../../etc/passwd---"));
    }

    #[test]
    fn a_key_does_not_print() {
        let t = Turn { key: Some(Key::new("made-up-key-1")), ..Default::default() };
        assert!(!format!("{t:?}").contains("made-up"));
        assert_eq!(t.key.unwrap().expose(), "made-up-key-1");
    }

    #[test]
    fn errors_say_what_to_do_and_never_the_key() {
        let key = "made-up-key-123456";
        let w = |raw: &str| service_error(raw, "zai/glm-5.4", &[key]);
        // as thClaws gives it, and as omp does
        for raw in [
            r#"provider error: http 401 Unauthorized: {"error":{"code":"401","message":"token expired or incorrect made-up-key-123456"}}"#,
            r#"401 {"error":{"message":"token expired or incorrect made-up-key-123456","type":"1000"}}"#,
            r#"401 {"message":"token expired or incorrect made-up-key-123456"}"#,
        ] {
            assert_eq!(
                w(raw),
                "Z.ai refused the key (401): check it, or make a new one at z.ai. It says: token expired or incorrect <key>"
            );
        }
        let limit =
            r#"429 {"error":{"code":"1308","message":"Usage limit reached for 5 hour. Your limit will reset at 2026-12-31 01:00:00"}}"#;
        assert!(w(limit).contains("reset at") && w(limit).contains("no quota left"));
        assert!(w("provider error: http: error sending request for url (https://api.z.ai/x)").contains("cannot be reached"));
        assert!(w("Unable to connect. Is the computer able to access the url?").contains("cannot be reached"));
        assert!(w("provider error: http 503 Service Unavailable: busy").contains("problem of its own"));
        for other in ["something else", "500000 tokens are too many", "4 of 5 steps"] {
            assert_eq!(w(other), other);
        }
    }

    #[test]
    fn an_error_names_the_service_that_was_asked() {
        let mut s = Service {
            id: "own".into(),
            name: "The box upstairs".into(),
            wire: Wire::Chat,
            base_url: "http://127.0.0.1:9/v1".into(),
            key: None,
            context: None,
        };
        let w = |s: &Service, raw: &str| error_of(Some(s), raw, "own/tiny", &["made-up-key-9"]);
        assert_eq!(w(&s, "http 401 Unauthorized: no"), "The box upstairs asks for a key (401), and there is none for it here.");
        assert!(w(&s, "http 404 Not Found: x").starts_with("The box upstairs does not know own/tiny (404)"));
        assert!(w(&s, "connection refused").starts_with("The box upstairs cannot be reached"));
        s.key = Some(Key::new("made-up-key-9"));
        let refused = w(&s, r#"401 {"error":{"message":"bad key made-up-key-9"}}"#);
        assert_eq!(refused, "The box upstairs refused the key (401): check it. It says: bad key <key>");
        assert!(!format!("{s:?}").contains("made-up"));
    }

    #[test]
    fn a_model_is_asked_by_its_own_name() {
        let s = Service { id: "own".into(), name: "own".into(), wire: Wire::Chat, base_url: String::new(), key: None, context: None };
        for (ours, theirs) in [("own/tiny", "tiny"), ("own/Qwen/Qwen3:8b", "Qwen/Qwen3:8b"), ("owner/x", "owner/x"), ("tiny", "tiny")] {
            assert_eq!(s.upstream(ours), theirs);
        }
        assert_eq!(serde_json::to_value([Wire::Chat, Wire::Messages]).unwrap(), serde_json::json!(["chat", "messages"]));
    }

    #[test]
    fn secrets_are_cut_out() {
        assert_eq!(without_secrets("401 for key abcdefgh12", &["abcdefgh12"]), "401 for key <key>");
        assert_eq!(without_secrets("a b", &["a"]), "a b", "too short to be a key");
    }

    #[test]
    fn a_secret_in_pieces_is_cut_out_too() {
        let secrets = ["made-up-key-1".to_string(), "äöü-geheim".to_string(), "short".to_string()];
        let say = |pieces: &[&str]| {
            let mut c = Cutter::new(secrets.clone());
            let shown: Vec<String> = pieces.iter().map(|p| c.next(p)).collect();
            (shown.concat() + &c.rest(), shown)
        };
        assert_eq!(say(&["it is made-", "up-k", "ey-1, ok"]).0, "it is <key>, ok");
        let every_letter: Vec<String> = "a made-up-key-1 and äöü-geheim!".chars().map(String::from).collect();
        assert_eq!(say(&every_letter.iter().map(String::as_str).collect::<Vec<_>>()).0, "a <key> and <key>!");
        // only what could still become a secret waits
        assert_eq!(say(&["hello m", "um", " made-up-key"]).1, ["hello ", "mu", "m "]);
        assert_eq!(say(&["made-up-", "keys"]).0, "made-up-keys");
        assert_eq!(say(&["short made-made-up-key-1"]).0, "short made-<key>");
        assert_eq!(Cutter::new([]).next("m"), "m");
    }

    #[test]
    fn a_card_shows_a_short_end_and_the_rest_of_a_secret_is_still_cut_out() {
        let cutter = || Cutter::new(["s3cret-value".to_string()]);
        let mut c = cutter();
        assert_eq!((c.next("the tests"), c.pause(), c.pause()), ("the test".into(), "s".into(), String::new()));
        assert_eq!((c.next(" pass"), c.next(" now"), c.rest()), (" pas".into(), "s now".into(), String::new()));
        // the secret did go on behind the card
        let mut c = cutter();
        assert_eq!(c.next("it is s3c") + &c.pause(), "it is s3c");
        assert_eq!(c.next("ret-") + &c.next("value, ok") + &c.rest(), "<key>, ok");
        // nothing follows: nothing is told twice
        let mut c = cutter();
        assert_eq!(c.next("yes") + &c.pause() + &c.rest(), "yes");
        // four bytes of it and more wait
        let mut c = cutter();
        assert_eq!((c.next("it is s3cr"), c.pause()), ("it is ".into(), String::new()));
        // an end that stops being a beginning, while another one starts inside it
        let mut c = Cutter::new(["aab-made-up".to_string()]);
        assert_eq!(c.next("aa") + &c.pause() + &c.next("a") + &c.next("b-made-up.") + &c.rest(), "aa<key>.");
    }

    #[test]
    fn a_secret_that_begins_with_another_leaves_no_tail() {
        let (short, long) = ("made-up-key".to_string(), "made-up-key-and-more".to_string());
        for secrets in [[short.clone(), long.clone()], [long.clone(), short.clone()]] {
            let all: Vec<&str> = secrets.iter().map(String::as_str).collect();
            assert_eq!(without_secrets("a made-up-key-and-more b made-up-key c", &all), "a <key> b <key> c");
            let mut c = Cutter::new(secrets.clone());
            let shown = c.next("it is made-up-key") + &c.next("-and") + &c.next("-more, ok") + &c.rest();
            assert_eq!(shown, "it is <key>, ok");
            // the short one alone is cut out once it is clear that the long one does not follow
            let mut c = Cutter::new(secrets);
            assert_eq!(c.next("is made-up-key") + &c.next(" alone") + &c.rest(), "is <key> alone");
        }
    }
}
