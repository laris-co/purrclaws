//! One chat turn: the request, its events (one JSON line each), and running it on an engine.
//!
//! [`start`] checks everything that can refuse a turn, then runs it in a task of its own. Leaving the page only detaches
//! the reader: the turn goes on to its end and lands in the session's transcript. Only Stop ends it.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::StreamExt;
use purr_engine::{CancellationToken, Engine, Event, Fence, Mode, Outcome, Stop, Turn};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{Notify, mpsc, oneshot};
use tokio_stream::wrappers::ReceiverStream;
use tokio_util::task::TaskTracker;

use super::approver::{Asker, TurnApprover, Walls};
use super::{Claim, Slot, approvals, blocks, fence, lock};
use crate::core::debug::now_ms;
use crate::core::env::{self, Auth};
use crate::engines::services;
use crate::http::{Fail, How, Who, pass, roles, users};
use crate::sessions::bot_memory::{self, Speaker};
use crate::sessions::timings::{self, Clock, End};
use crate::sessions::transcripts::{self, Entry, Writer};
use crate::sessions::{home, index, origin, proof, uploads, writer};
use crate::workspaces::{config, prefs, store};
use crate::{App, brain, engines};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TurnRequest {
    pub prompt: Option<String>,
    pub cwd: Option<String>,
    pub session_id: Option<String>,
    pub model: Option<String>,
    pub auth: Option<String>,
    pub args: Option<String>,
    pub debug: Option<bool>,
    pub attachments: Option<Vec<purr_engine::Attachment>>,
    pub workspace: Option<String>,
    pub bot: Option<String>,
    pub permission_mode: Option<String>,
    pub turn_id: Option<String>,
    pub engine: Option<String>,
    pub origin: Option<String>,
    pub via: Option<String>,
    pub trace: Option<String>,
    pub from: Option<String>,
    pub queued_at: Option<f64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tokens {
    #[serde(rename = "in")]
    pub input: u64,
    pub out: u64,
    pub cache_read: u64,
    pub cache_write: u64,
}

/// One line of the answer of POST /api/turn. `docs/contract/README.md` and server/models/chat.ts have every field.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", rename_all_fields = "camelCase")]
pub enum TurnEvent {
    Recall {
        ms: u64,
        hits: Vec<Value>,
    },
    /// `claude_code` is the engine's name and version: the page's old name for it
    Init {
        session_id: String,
        model: String,
        cwd: String,
        claude_code: String,
        /// its id in GET /api/engines
        engine: String,
        trace: String,
    },
    Delta {
        text: String,
    },
    ThinkingDelta {
        text: String,
    },
    /// thinking | writing | tool
    Phase {
        phase: &'static str,
        #[serde(skip_serializing_if = "Option::is_none")]
        tool: Option<String>,
    },
    Assistant {
        blocks: Vec<Value>,
    },
    User {
        blocks: Vec<Value>,
    },
    Approval {
        id: String,
        tool: String,
        input: Value,
        #[serde(skip_serializing_if = "Option::is_none")]
        tool_use_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        for_admin: Option<bool>,
        #[serde(flatten)]
        hints: approvals::Hints,
    },
    ApprovalDone {
        id: String,
        allow: bool,
    },
    Result {
        subtype: String,
        is_error: bool,
        session_id: String,
        ms: u64,
        turns: u32,
        cost_usd: f64,
        denied: Vec<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        api_ms: Option<u64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        tokens: Option<Tokens>,
    },
    Error {
        message: String,
    },
}

pub type TurnStream = futures::stream::BoxStream<'static, TurnEvent>;

/// Events that wait for a slow reader.
const WAITING: usize = 256;
/// A block of the answer larger than this goes out, and into the transcript, in pieces: an answer without an end does not
/// fill the memory.
const PIECE: usize = 512 * 1024;

/// The turn's way to its reader. The stream ends when it is closed, whoever still holds it (an engine keeps the approver
/// for a moment longer).
pub struct Out {
    app: Arc<App>,
    tx: Mutex<Option<mpsc::Sender<TurnEvent>>>,
    clock: Mutex<Option<Clock>>,
    session: Mutex<Option<String>>,
}

impl Out {
    pub(super) async fn send(&self, e: TurnEvent) {
        if let Some(c) = lock(&self.clock).as_mut() {
            c.see(&e);
        }
        let Some(tx) = lock(&self.tx).clone() else { return };
        let why = match tx.send_timeout(e, self.app.chat.patience().reader).await {
            Ok(()) => return,
            Err(mpsc::error::SendTimeoutError::Closed(_)) => "the reader left (page change or tab closed); the turn keeps running",
            Err(mpsc::error::SendTimeoutError::Timeout(_)) => "the reader took nothing for a while; the turn keeps running",
        };
        if lock(&self.tx).take().is_some() {
            self.log("turn.detached", json!({ "by": why }));
        }
    }
    fn close(&self) {
        lock(&self.tx).take();
    }
    fn log(&self, kind: &str, data: Value) {
        let session = lock(&self.session).clone();
        self.app.log.add(kind, session.as_deref(), data);
    }
}

/// Start a turn. An early refusal is the `Fail`; after that everything comes on the stream. Dropping the stream only
/// detaches the reader: the turn runs to its end, and Stop ends it.
pub async fn start(app: &Arc<App>, mut order: TurnRequest, who: &Who) -> Result<TurnStream, Fail> {
    let (tx, rx) = mpsc::channel(WAITING);
    let (say, hear) = oneshot::channel();
    let (app, who, at) = (app.clone(), who.clone(), now_ms());
    let turn_id: String =
        order.turn_id.take().filter(|t| !t.is_empty()).map_or_else(purr_engine::new_session_id, |t| t.chars().take(64).collect());
    // a task of its own from the first step on: a tab that is closed while the folder's .envrc is read, or the brain asked,
    // does not lose the message. And Stop finds the turn already then
    tokio::spawn(async move {
        let stop = CancellationToken::new();
        let named = app.chat.expect(&app, &turn_id, &stop);
        match Box::pin(prepare(&app, order, &who, at, turn_id, stop)).await {
            Ok(ready) => {
                lock(&ready.out.tx).replace(tx);
                let _ = say.send(Ok(()));
                ready.run(named).await;
            }
            Err(f) => drop(say.send(Err(f))),
        }
    });
    hear.await.unwrap_or_else(|_| Err(Fail::new(500, "the turn could not be started")))?;
    Ok(ReceiverStream::new(rx).boxed())
}

fn given(s: &Option<String>) -> Option<&str> {
    s.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

async fn off_thread<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, Fail> {
    tokio::task::spawn_blocking(f).await.map_err(|e| Fail::new(500, e.to_string()))
}

/// A line of arguments as a shell cuts it: quotes and backslashes.
fn words_of(text: &str) -> Result<Vec<String>, Fail> {
    let (mut words, mut word, mut quote, mut any) = (Vec::new(), String::new(), None, false);
    let mut chars = text.chars().take(2000).peekable();
    while let Some(c) = chars.next() {
        match quote {
            Some(q) if c == q => quote = None,
            Some('"') | None if c == '\\' && chars.peek().is_some() => {
                any = true;
                word.extend(chars.next());
            }
            None if c == '"' || c == '\'' => (quote, any) = (Some(c), true),
            None if c.is_whitespace() => {
                if !word.is_empty() || any {
                    words.push(std::mem::take(&mut word));
                }
                any = false;
            }
            _ => word.push(c),
        }
    }
    if quote.is_some() {
        return Err(Fail::bad("unclosed quote in arguments"));
    }
    if !word.is_empty() || any {
        words.push(word);
    }
    Ok(words)
}

/// The `--model` among a folder's extra arguments. They were made for Claude Code's command line; nothing else in them
/// means anything to the engines here, so the rest is let go. A line that cannot be read is refused as before.
fn model_argument(text: Option<&str>) -> Result<Option<String>, Fail> {
    const OURS: [&str; 12] = [
        "--resume",
        "-r",
        "--continue",
        "-c",
        "--print",
        "-p",
        "--output-format",
        "--input-format",
        "--session-id",
        "--fork-session",
        "--include-partial-messages",
        "--verbose",
    ];
    let words = words_of(text.unwrap_or_default())?;
    let (mut model, mut n) = (None, 0);
    while let Some(w) = words.get(n) {
        n += 1;
        if !w.starts_with('-') {
            return Err(Fail::bad(format!("unexpected argument \"{w}\" (flags only, e.g. --model zai/glm-5.4)")));
        }
        let (flag, inline) = w.split_once('=').map_or((w.as_str(), None), |(f, v)| (f, Some(v)));
        if OURS.contains(&flag) {
            return Err(Fail::bad(format!("{flag} is managed by purrbot")));
        }
        let value = inline.or_else(|| words.get(n).filter(|v| !v.starts_with('-')).inspect(|_| n += 1).map(String::as_str));
        if flag == "--model" {
            model = value.filter(|v| !v.is_empty()).map(String::from).or(model);
        }
    }
    Ok(model)
}

/// A name of one of Claude Code's own models (`sonnet`, `claude-opus-5-5`): settings made for the Bun server may hold one,
/// and no engine here knows it.
fn is_claudes(model: &str) -> bool {
    let m = model.to_lowercase();
    !m.contains('/') && ["claude-", "fable", "opus", "sonnet", "haiku", "best"].iter().any(|p| m.starts_with(p))
}

/// Everything a turn needs, checked. It holds the session and the person's place: dropping it gives both free.
struct Ready {
    app: Arc<App>,
    out: Arc<Out>,
    asker: Arc<Asker>,
    engine: Arc<dyn Engine>,
    turn: Turn,
    /// what its commands may ask this server; it ends with the turn
    pass: Option<pass::Held>,
    /// the name of the key it runs on
    key: proof::KeyName,
    stop: CancellationToken,
    /// a person's turn ends after this
    limit: Option<Duration>,
    turn_id: String,
    claim: Option<Claim>,
    slot: Option<Slot>,
    /// the folder it was asked for, when it runs elsewhere
    asked: Option<String>,
    /// the person's words and pictures, as the transcript keeps them
    said: Vec<Value>,
    recall: Option<(u64, Vec<brain::Hit>)>,
    workspace: Option<String>,
    bot: Option<store::WsBot>,
    /// what a new session is filed under: the bot the turn names, else the member whose own folder this is
    tag: Option<String>,
    speaker: Speaker,
    /// who runs a new session: a login, or local / pair
    by: String,
    /// a person of users.json: a new chat is theirs
    owner: Option<String>,
    who: Who,
    human: bool,
    via: Option<String>,
    trace: String,
    /// what was said in a session the engine knew before we did
    before: Vec<purr_engine::Message>,
    at: u64,
}

async fn prepare(app: &Arc<App>, order: TurnRequest, who: &Who, at: u64, turn_id: String, stop: CancellationToken) -> Result<Ready, Fail> {
    let prompt = given(&order.prompt).ok_or_else(|| Fail::bad("empty prompt"))?.to_string();
    // the team member this turn is for: it brings its soul, engine and model, and its folder when the caller names none
    let workspace = given(&order.workspace).map(String::from);
    let bot = workspace.as_deref().zip(given(&order.bot)).and_then(|(ws, b)| store::bot(app, ws, b));
    let its_own = bot.as_ref().map(|b| b.cwd.as_str());
    let asked = app.settings.expand(given(&order.cwd).or(its_own).unwrap_or_default());
    let asked = std::path::absolute(&asked).unwrap_or(asked);
    if !asked.is_dir() {
        return Err(Fail::bad(format!("no such folder: {}", asked.display())));
    }
    let session = given(&order.session_id).map(String::from);
    if let Some(s) = &session {
        if !purr_engine::is_session_id(s) {
            return Err(Fail::bad(format!("not a session id: {}", s.chars().take(80).collect::<String>())));
        }
        // the route's guard said so already; a caller inside the server passes here only
        if !roles::owns(app, who, Some(s)) {
            return Err(Fail::new(403, "not your session"));
        }
    }

    // where it runs: a known session in its own folder, a new one at the root of its repository
    let known = match session.clone() {
        Some(s) => {
            let app = app.clone();
            off_thread(move || transcripts::find(&app, &s)).await?
        }
        None => None,
    };
    let its = known.as_ref().map(|k| k.cwd.clone()).filter(|c| c.is_dir());
    // fenced: a person with role user, and ANY turn in a person's folder, an admin's too
    let scratch = fence::scratch_of(its.as_deref().unwrap_or(&asked));
    let person = !who.is_admin() || scratch.is_some();
    // the route's guard puts them there; a caller inside the server must not open the bot's own folder to them
    if !who.is_admin() && scratch.as_ref().is_none_or(|s| s.name.is_empty()) {
        return Err(Fail::new(403, "start a chat with one of the team's bots (workspace + bot)"));
    }
    let home = match its {
        Some(cwd) => {
            let sub = home::real(&asked).strip_prefix(home::real(&cwd)).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
            home::Home { cwd, sub }
        }
        // a person's turn stays in their own folder, never lifted to the repository's root
        None if person => home::Home { cwd: asked.clone(), sub: String::new() },
        // a member's new chat stays in its own folder too: who it is stands there (AGENTS.md), and a home folder that is a
        // git repository (dotfiles) is a root above every member's home
        None if session.is_none() && store::is_home(app, &asked.to_string_lossy()) => home::Home { cwd: asked.clone(), sub: String::new() },
        None => home::turn_home(app, &asked, session.as_deref()),
    };
    let cwd = home.cwd.clone();
    let cwd_text = cwd.to_string_lossy().into_owned();
    if !home.sub.is_empty() {
        app.log.add("turn.home", session.as_deref(), json!({ "asked": asked, "cwd": cwd }));
    }

    let model_arg = model_argument(order.args.as_deref())?;

    // the engine: the session's own, always; else the turn's, the team member's, the folder's, Settings'
    let (own, before) = engine_of(app, known.as_ref(), session.as_deref()).await;
    if let Some(s) = session.as_ref().filter(|_| own.is_none()) {
        // a new talk in a pane that nothing was said in yet: no engine has it, but it is there and somebody's
        if let Some(w) = writer::of(app, s).await {
            return Err(being_written(app, s, w));
        }
        // never tried on an engine by guess: its first turn here would tie the session to that one
        return Err(Fail::not_found(format!("no such session: {s} (no engine that is ready here has it)")));
    }
    let wanted = given(&order.engine).map(String::from);
    if let (Some(own), Some(w)) = (&own, &wanted)
        && own != w
    {
        let label = |id: &str| app.engines.get(id).map_or_else(|| id.to_string(), |e| e.label().to_string());
        return Err(Fail::conflict(format!(
            "this session runs on {}, and a session stays on its engine: start a new chat for {}",
            label(own),
            label(w)
        )));
    }
    // a chat that names nobody in a member's own folder is that member's too: its team lists it, whoever started it
    let tag = match workspace.as_deref().zip(bot.as_ref()) {
        Some((ws, b)) => Some(store::session_tag(ws, &b.id)),
        None if session.is_some() => None,
        None => [&asked.to_string_lossy(), cwd_text.as_str()]
            .into_iter()
            .find_map(|dir| store::lives_in(app, dir, workspace.as_deref()))
            .map(|m| store::session_tag(&m.workspace, &m.bot.id)),
    };
    let member =
        || bot.as_ref().and_then(|b| b.engine.clone()).or_else(|| store::for_path(app, &cwd_text, workspace.as_deref())?.bot.engine);
    let folder = || prefs::engine_of(app, &cwd_text).or_else(|| prefs::engine_of(app, &asked.to_string_lossy()));
    let name = own.or(wanted).or_else(member).or_else(folder).unwrap_or_else(|| engines::default_id(app));
    // whose key, and what the folder's .envrc says: the turn's choice, the bot's, the folder's, Settings'
    let bots_login = || bot.as_ref().and_then(|b| b.token.as_ref()).map(|t| format!("token:{t}"));
    let auth = given(&order.auth).map(String::from).or_else(bots_login).or_else(|| env::chosen(app, &cwd_text));
    let auth = Auth::parse(auth.as_deref());
    let engine = engines::pick_for(app, &name, &auth).await?;
    if person && !fence::KEEPS_THE_FENCE.contains(&engine.id()) {
        return Err(Fail::conflict(format!(
            "{} cannot keep a person's chat inside its folder: an admin picks thClaws or omp for this bot (Settings → Engines)",
            engine.label()
        )));
    }

    let mut own_env = env::for_turn(app, &cwd, &auth).await?;
    // a person's turn gets the key it runs on, never a variable
    if person {
        own_env.vars.clear();
    }

    let named = given(&order.model).map(String::from).or(model_arg);
    let here =
        Here { cwd: &cwd_text, asked: &asked.to_string_lossy(), bot: bot.as_ref(), transcript: known.as_ref().map(|k| k.file.clone()) };
    let model = model_of(app, engine.as_ref(), named, here, own_env.key.is_some()).await?;
    // where that model is asked: another service than Z.ai has a key of its own, and the GLM key stays here
    let service = services::for_turn(app, engine.as_ref(), model.as_deref(), who.is_admin()).await?;
    let key = match &service {
        Some(s) => proof::KeyName::of_service(s),
        None => proof::KeyName::of(app, &auth, own_env.key.is_some()),
    };
    if service.is_some() {
        own_env.key = None;
    } else {
        engines::has_a_key(app, &name, own_env.key.as_ref()).await?;
    }

    // one writer per session
    let claim = match &session {
        Some(s) => Some(claim_session(app, s).await?),
        None => None,
    };

    let mode = if person {
        Mode::of(config::user_permission(app))
    } else {
        given(&order.permission_mode).map_or_else(|| Mode::of(&prefs::permission_of(app, &cwd_text)), Mode::of)
    };
    let own_folder = person.then(|| scratch.as_ref().map_or_else(|| cwd.clone(), |s| s.root.clone()));
    let limits = app.chat.limits.read().unwrap_or_else(|p| p.into_inner()).clone();
    let mut slot = None;
    if let Some(root) = own_folder.clone() {
        let l = limits.clone();
        if let Some(big) = off_thread(move || fence::over_disk(&l, &root)).await? {
            return Err(Fail::new(429, big));
        }
        let key = scratch.as_ref().map(|s| s.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| who.login.clone());
        let taken = || Fail::new(429, "one chat at a time: wait for your other answer to finish");
        slot = Some(app.chat.take_slot(app, &key).ok_or_else(taken)?);
    }

    // the bot's notes are not a person's to read
    let recall = if person { None } else { recall(app, &cwd, &prompt, session.as_deref()).await };
    let speaker = Speaker {
        login: who.login.clone(),
        name: if who.user.is_some() { who.name.clone() } else { "the admin".into() },
        role: if who.is_admin() { "admin" } else { "user" },
    };

    // what goes behind the engine's own system prompt
    let mut system: Vec<String> = Vec::new();
    system.extend(bot.as_ref().and_then(|b| b.soul.clone()));
    let named_bot = workspace.as_deref().zip(bot.as_ref());
    if let Some((ws, b)) = named_bot {
        let others = !person && mode != Mode::SkipAll;
        system.push(bot_memory::speaker_line(&speaker, others));
        let (app, ws, id, speaker) = (app.clone(), ws.to_string(), b.id.clone(), speaker.clone());
        system.push(off_thread(move || bot_memory::prompt(&app, &ws, &id, &speaker, others)).await?);
    }
    system.extend(recall.as_ref().map(|(_, h)| brain::recall_prompt(h)));
    if let Some((ws, b)) = named_bot.filter(|_| !person) {
        system.push(hub_note(app, ws, b));
    }
    system.extend(home::sub_note(&home, &asked));
    system.retain(|s| !s.trim().is_empty());

    let files = order.attachments.unwrap_or_default();
    let along = {
        let (app, into) = (app.clone(), own_folder.clone());
        off_thread(move || uploads::along(&app, &files, into.as_deref())).await?
    };
    if !along.files.is_empty() || along.refused > 0 {
        app.log.add("turn.attachments", session.as_deref(), json!({ "files": along.files, "refused": along.refused }));
    }
    let mut said = along.content;
    said.push(json!({ "type": "text", "text": format!("{prompt}{}", along.note) }));

    let human = order.origin.as_deref() == Some("human");
    let asked_text = (!home.sub.is_empty()).then(|| asked.to_string_lossy().into_owned());
    let clock = Clock::new(timings::Start {
        trace: order.trace,
        engine: engine.id().into(),
        cwd: cwd_text.clone(),
        asked: asked_text.clone(),
        queued_at: order.queued_at,
        from: if person { Some(who.login.clone()) } else { order.from },
        via: order.via.clone(),
        origin: if human { "human" } else { "agent" },
        login: speaker.login.clone(),
        at,
    });
    app.log.add(
        "turn.start",
        session.as_deref(),
        json!({
            "prompt": prompt.chars().take(500).collect::<String>(), "cwd": cwd, "engine": engine.id(), "resume": session,
            "model": model.as_deref().unwrap_or("(default)"), "permissionMode": mode.name(), "person": person, "login": who.login,
            "trace": clock.trace, "turn": turn_id,
        }),
    );

    // a talk of ours the engine has no record of: another server ran it, or its first turn was stopped before the engine
    // wrote anything. It goes on from our words
    let lost = match (&session, &known) {
        (Some(s), Some(k)) if !engine.knows(s).await => {
            let file = k.file.clone();
            let said = off_thread(move || transcripts::said(&file)).await?;
            app.log.add("turn.retold", Some(s), json!({ "engine": engine.id(), "messages": said.len() }));
            said
        }
        _ => vec![],
    };
    let mut turn = Turn {
        before: lost,
        cwd: cwd.clone(),
        prompt,
        attachments: along.files,
        resume: session.clone(),
        model,
        mode,
        append_system: (!system.is_empty()).then(|| system.join("\n\n")),
        service,
        fence: own_folder.clone().map(|root| Fence { root }),
        ..Default::default()
    };
    own_env.give(engine.as_ref(), &mut turn)?;
    // a program the turn starts finds its way back to this server; a person's turn starts none
    if !person {
        turn.env.insert("PURRBOT_URL".into(), app.own_url());
        turn.env.insert("PURRBOT_TURN".into(), turn_id.clone());
        turn.env.extend(session.iter().map(|s| ("PURRBOT_SESSION".to_string(), s.clone())));
        turn.env.extend(bot.iter().map(|b| ("PURRBOT_BOT_NAME".to_string(), b.name.clone())));
    }
    // what its commands may ask this server: the hub, as this member of this team, in this session
    let whose = || pass::bearer_in(app, &cwd_text, workspace.as_deref(), bot.as_ref(), session.as_deref());
    let pass = if person { None } else { pass::issue(app, pass::Kind::Turn, || pass::Bearer { turn: Some(turn_id.clone()), ..whose() }) };
    turn.env.extend(pass.iter().map(|p| (pass::VAR.to_string(), p.token().to_string())));
    let trace = clock.trace.clone();
    let out =
        Arc::new(Out { app: app.clone(), tx: Mutex::default(), clock: Mutex::new(Some(clock)), session: Mutex::new(session.clone()) });
    let asker = Arc::new(Asker {
        app: app.clone(),
        out: out.clone(),
        over: stop.child_token(),
        cards: TaskTracker::new(),
        mode,
        folder: prefs::permission_of(app, &cwd_text),
        cwd: cwd.clone(),
        walls: own_folder.map(|root| Walls { root }),
        session: Mutex::new(session.clone()),
        always: Mutex::default(),
        denied: Mutex::default(),
        shown: Mutex::default(),
        more_shown: Notify::new(),
    });
    Ok(Ready {
        turn,
        pass,
        key,
        app: app.clone(),
        out,
        asker,
        engine,
        stop,
        limit: person.then(|| limits.time()),
        turn_id,
        claim,
        slot,
        asked: asked_text,
        said,
        recall,
        workspace,
        bot,
        tag,
        by: match who.how {
            How::Local => "local".into(),
            How::Pair => "pair".into(),
            _ => who.login.clone(),
        },
        owner: who.user.as_ref().map(|_| who.login.clone()),
        who: who.clone(),
        speaker,
        human,
        via: order.via,
        trace,
        before,
        at,
    })
}

/// Where a turn runs, and whose it is: what its model depends on.
pub struct Here<'a> {
    /// the folder it runs in, and the one it was asked for
    pub cwd: &'a str,
    pub asked: &'a str,
    pub bot: Option<&'a store::WsBot>,
    /// what was said in this session so far; `None`: it is a new one
    pub transcript: Option<std::path::PathBuf>,
}

/// The model of a turn: the one it names, the composer's choice for this bot, the bot's own, the engine's in Settings >
/// Engines, the one the session last answered on, Settings' old default for a new session. `None`: the engine's own default.
/// The page shows the same order (web/src/app/useTurnSettings.ts) and names its model by itself; a room, the hub and the
/// command line do not, and the app asks which it is (`chat::choice`). `own_key`: the turn brings a GLM key.
pub async fn model_of(
    app: &App,
    engine: &dyn Engine,
    named: Option<String>,
    here: Here<'_>,
    own_key: bool,
) -> Result<Option<String>, Fail> {
    let kept = prefs::models_of(app, engine.id(), here.cwd);
    // (a member's model belongs to the member's own engine: a turn that names another one runs on that one's)
    let its_own = |b: &&store::WsBot| b.engine.as_deref().is_none_or(|e| e == engine.id());
    // the member the turn names, else the one who lives in this folder (a room, the hub and the command line name none)
    let lives_here = || store::member_at(app, here.asked).or_else(|| store::member_at(app, here.cwd)).map(|f| f.bot);
    let at_home = here.bot.cloned().or_else(lives_here);
    let bots = || at_home.as_ref().filter(its_own).and_then(|b| b.model.clone()).filter(|m| !is_claudes(m));
    // (an engine plugin has models of its own, which Settings' default is none of)
    let is_new = here.transcript.is_none();
    let settings = || {
        let ours = is_new && engines::is_built_in(engine.id());
        config::read(app).default_model.filter(|m| ours && !is_claudes(m))
    };
    let model = match (named.or(kept.bot).or_else(bots).or(kept.engine), here.transcript) {
        (None, Some(file)) => off_thread(move || transcripts::last_model(&file)).await?,
        (m, _) => m.or_else(settings),
    }
    .filter(|m| m != "default");
    let no_glm = !own_key && app.glm_key().is_none();
    Ok(match model {
        None if no_glm && services::any_for(app, engine) => services::first(app, engine).await,
        m => m,
    })
}

/// The engine a session belongs to: its transcript names it. A talk that was started in a terminal has none of ours: then
/// the engine that knows it, and what was said in it so far.
pub(super) async fn engine_of(app: &App, known: Option<&Entry>, session: Option<&str>) -> (Option<String>, Vec<purr_engine::Message>) {
    if let Some(k) = known {
        return (Some(k.engine.clone()), vec![]);
    }
    if let Some(s) = session {
        for e in app.engines.list() {
            if let Some(m) = e.history(s).await {
                return (Some(e.id().into()), m);
            }
        }
    }
    (None, vec![])
}

/// The answer to a turn on a session that somebody else writes: it names where.
fn being_written(app: &App, session: &str, w: writer::Writer) -> Fail {
    app.log.add("lock.refused", Some(session), json!({ "want": "chat turn", "writer": w }));
    let by = match &w.pane {
        Some(p) if w.by == "herdr" => format!("herdr pane {p}"),
        _ => w.by.to_string(),
    };
    // open twice: every pane is named, as for a message that would be typed there
    let words = w.alone().err().unwrap_or_else(|| format!("this session is being written by {by}"));
    Fail::conflict(words).with("writer", json!(w))
}

async fn claim_session(app: &Arc<App>, session: &str) -> Result<Claim, Fail> {
    let refuse = |w| being_written(app, session, w);
    if let Some(w) = writer::of(app, session).await {
        return Err(refuse(w));
    }
    let claim = Claim::quiet(app, session).ok_or_else(|| refuse(writer::Writer::ours("chat")))?;
    // a terminal or a pane that opened between the look and the claim, or in the seconds an old look is good for
    if let Some(w) = writer::beside_chat(app, session, true).await {
        return Err(refuse(w));
    }
    Ok(claim.announced())
}

/// What the folder's brain knows about this message. It never holds a turn up for long (`brain::search`).
async fn recall(app: &App, cwd: &Path, prompt: &str, session: Option<&str>) -> Option<(u64, Vec<brain::Hit>)> {
    if !brain::is_on(app, cwd) {
        return None;
    }
    let t = Instant::now();
    let hits = match brain::search(app, cwd, prompt, 5).await {
        Ok(hits) => hits,
        Err(e) => {
            app.log.add("app.brain.error", session, json!({ "error": e.to_string() }));
            return None;
        }
    };
    let (ms, places) = (t.elapsed().as_millis() as u64, hits.iter().map(|h| h.place.as_str()).collect::<Vec<_>>());
    app.log.add("app.brain.recall", session, json!({ "hits": hits.len(), "ms": ms, "where": places }));
    Some((ms, hits))
}

fn hits_for_the_page(hits: &[brain::Hit]) -> Vec<Value> {
    hits.iter().map(|h| json!({ "where": h.place, "score": h.score, "text": h.text.chars().take(400).collect::<String>() })).collect()
}

/// Every team bot learns that the hub exists, and which bots it can ask.
fn hub_note(app: &App, ws: &str, bot: &store::WsBot) -> String {
    let id = &bot.id;
    let bots = store::get(app, ws).map(|w| w.bots).unwrap_or_default();
    let others: Vec<&str> = bots.iter().map(|b| b.id.as_str()).filter(|b| b != id).collect();
    let team = if others.is_empty() { String::new() } else { format!(" (bots: {})", others.join(", ")) };
    [
        format!("You run inside purrclaws (workspace \"{ws}\", you are bot \"{id}\"). To talk to other sessions use the hub, not panes:"),
        format!("- purrbot send <bot> \"<text>\" --ws {ws}            ask a bot's main session{team}"),
        format!("- purrbot send {id} \"<text>\" --to all --ws {ws}   your own main + every worktree session"),
        format!("- purrbot tree {id} --ws {ws}                  your sessions: branch, git, who is writing"),
        format!("- purrbot sync {id} --ws {ws}                  ask every worktree for a report, delivered to main"),
        "Answers to what you send come back to this session as a new turn after your turn ends; do not wait or poll. Do not use `purrbot ask` for this.".into(),
    ]
    .join("\n")
}

/// The turn's session, once the engine named it.
struct Open {
    session: String,
    model: String,
    transcript: Option<Writer>,
    /// Stop finds the turn by its session too
    _stops: super::Registered,
}

/// What of the answer is on its way: the message that is streamed now, its thinking and then its words.
#[derive(Default)]
struct Written {
    open: Option<Open>,
    thinking: String,
    text: String,
    /// messages of the model so far
    messages: u32,
    /// the words after the last tool call: what a team bot remembers of this talk
    answer: String,
}

impl Ready {
    async fn run(mut self, expected: Option<super::Registered>) {
        let approver = Arc::new(TurnApprover(self.asker.clone()));
        let named = self.app.chat.run(&self.app, &self.turn_id, &self.stop, Some(approver.clone()));
        drop(expected);
        let here = self.app.chat.answers_in(&self.app, &self.turn.cwd);
        let end = self.play(approver).await;
        drop(here);
        // the end row, then the session and the person's place are free, then the stream ends: whoever reads its end may
        // send the next message at once
        let clock = lock(&self.out.clock).take();
        if let Some(c) = clock {
            let app = self.app.clone();
            let _ = off_thread(move || c.end(&app, end)).await;
        }
        // before the page hears of the end: it asks for the list then
        let session = lock(&self.out.session).clone();
        index::touch(&self.app, session.into_iter().collect()).await;
        self.out.log("turn.end", json!({ "ms": now_ms().saturating_sub(self.at) }));
        drop((named, self.claim.take(), self.slot.take(), self.pass.take()));
        self.out.close();
    }

    async fn play(&mut self, approver: Arc<TurnApprover>) -> End {
        if let Some((ms, hits)) = &self.recall {
            self.out.send(TurnEvent::Recall { ms: *ms, hits: hits_for_the_page(hits) }).await;
        }
        let mut events = self.engine.run(self.turn.clone(), approver, self.stop.clone());
        let limit = self.limit;
        let over = async move {
            match limit {
                Some(l) => tokio::time::sleep(l).await,
                None => std::future::pending().await,
            }
        };
        let (stop, patience) = (self.stop.clone(), self.app.chat.patience().stop);
        let hung = async move {
            stop.cancelled().await;
            tokio::time::sleep(patience).await;
        };
        // blocked, removed, no admin any more: what they began ends with that (signing out ends nothing)
        let (app, who) = (self.app.clone(), self.who.clone());
        let not_theirs = async move { users::no_longer(&app, &who, users::may_go_on).await };
        tokio::pin!(over, hung, not_theirs);
        let (mut over_time, mut taken) = (false, false);
        let mut w = Written::default();
        let outcome = loop {
            let e = tokio::select! {
                e = events.next() => e,
                () = &mut over, if !over_time => {
                    over_time = true;
                    self.out.log("turn.wallclock", json!({ "s": limit.map(|l| l.as_secs()) }));
                    self.stop.cancel();
                    continue;
                }
                () = &mut not_theirs, if !taken => {
                    taken = true;
                    self.out.log("turn.not_theirs", json!({ "login": self.who.login }));
                    self.stop.cancel();
                    continue;
                }
                () = &mut hung => break Outcome::cancelled(),
            };
            let Some(e) = e else { break Outcome::failed(format!("{} ended without an answer", self.engine.label())) };
            match e {
                Event::Session { id, model, version } => match self.begin(id, model, version).await {
                    Ok(o) => w.open = Some(o),
                    Err(why) => break Outcome::failed(why),
                },
                Event::Text(t) => self.words(&mut w, false, t).await,
                Event::Thinking(t) => self.words(&mut w, true, t).await,
                Event::ToolStart { id, name, input } => {
                    self.flush(&mut w).await;
                    w.answer.clear();
                    self.out.log("engine.tool", json!({ "id": id, "tool": name }));
                    self.out.send(TurnEvent::Phase { phase: "tool", tool: Some(name.clone()) }).await;
                    self.message(&mut w, true, vec![blocks::tool_use(&id, &name, &input)]).await;
                    self.asker.show(&id);
                }
                Event::ToolEnd { id, ok, output, images } => {
                    self.flush(&mut w).await;
                    self.out.log("engine.tool.done", json!({ "id": id, "ok": ok, "bytes": output.len(), "images": images.len() }));
                    self.message(&mut w, false, vec![blocks::tool_result(&id, ok, &output, &images)]).await;
                }
                Event::Note(n) => self.out.log("engine.note", json!(n.chars().take(2000).collect::<String>())),
                Event::Done(o) => break o,
            }
        };
        // nothing of the engine runs on: it ends when its stream is dropped
        drop(events);
        self.asker.over.cancel();
        self.asker.cards.close();
        self.asker.cards.wait().await;
        self.flush(&mut w).await;
        self.finish(w, outcome, over_time).await
    }

    /// The session is known: take it, begin its transcript, and say on what this turn runs.
    async fn begin(&mut self, id: String, model: Option<String>, version: String) -> Result<Open, String> {
        if !purr_engine::is_session_id(&id) {
            return Err(format!("{} gave a session id that is none", self.engine.label()));
        }
        if self.claim.as_ref().is_none_or(|c| c.session != id) {
            self.claim = Some(Claim::take(&self.app, &id).ok_or("this session is being written by chat")?);
        }
        *lock(&self.out.session) = Some(id.clone());
        *lock(&self.asker.session) = Some(id.clone());
        self.pass.iter().for_each(|p| p.pass.session_is(&id));
        let stops = self.app.chat.run(&self.app, &id, &self.stop, None);
        self.app.chat.turn_is_in(&self.turn_id, &id);
        let model = model.or_else(|| self.turn.model.clone()).unwrap_or_else(|| self.engine.label().to_string());
        let cwd = self.turn.cwd.to_string_lossy().into_owned();

        let (app, engine, new) = (self.app.clone(), self.engine.clone(), self.turn.resume.is_none());
        let (asked, trace, human, via) = (self.asked.clone(), self.trace.clone(), self.human, self.via.clone());
        let by = new.then(|| self.by.clone());
        let owner = self.owner.clone().filter(|_| new);
        let (ws, bot, tag) = (self.workspace.clone(), self.bot.as_ref().map(|b| b.id.clone()), self.tag.clone());
        let (said, before, at) = (std::mem::take(&mut self.said), std::mem::take(&mut self.before), self.at);
        let recall = self.recall.take();
        let (prompt, key) = (self.turn.prompt.clone(), self.key.clone());
        let init = TurnEvent::Init {
            session_id: id.clone(),
            model: model.clone(),
            cwd: cwd.clone(),
            claude_code: version.clone(),
            engine: engine.id().into(),
            trace: trace.clone(),
        };
        let (sid, dir, shown) = (id.clone(), self.turn.cwd.clone(), model.clone());
        let transcript = off_thread(move || {
            let started = proof::Started {
                engine: engine.id(),
                label: engine.label(),
                version: &version,
                model: &shown,
                session: &sid,
                cwd: &cwd,
                asked: asked.as_deref(),
                trace: &trace,
                key: &key,
            };
            proof::log(&app, &started);
            origin::note(&app, &sid, human, via.as_deref(), by.as_deref());
            if let Some(login) = owner {
                origin::note_owner(&app, &sid, &login, origin::Where { cwd: cwd.clone(), ws: ws.clone(), bot: bot.clone() });
            }
            if let Some((ms, hits)) = recall {
                brain::save_recall(&app, &sid, &prompt, ms, &hits);
            }
            let written = Writer::open(&app, engine.id(), &dir, &sid).and_then(|(mut w, is_new)| {
                if is_new {
                    for m in &before {
                        let content = m.parts.iter().map(blocks::of_part).collect();
                        match m.role {
                            purr_engine::Role::User => w.user(content, m.at.unwrap_or(at))?,
                            purr_engine::Role::Assistant => w.assistant(content, m.model.as_deref(), m.at.unwrap_or(at))?,
                        }
                    }
                    if let Some(tag) = &tag {
                        w.tag(tag)?;
                    }
                }
                w.user(said.into(), at)?;
                Ok(w)
            });
            written.map_err(|e| app.log.add("turn.transcript.error", Some(&sid), json!({ "message": e.to_string() }))).ok()
        })
        .await
        .unwrap_or_default();
        // a new chat is in the list from its first word on
        if new {
            index::touch(&self.app, vec![id.clone()]).await;
        }
        // told when it is kept: a page that opens the session now finds it, and its owner
        self.out.send(init).await;
        Ok(Open { session: id, model, transcript, _stops: stops })
    }

    /// A piece of the answer, or of the thinking before it.
    async fn words(&self, w: &mut Written, thinking: bool, t: String) {
        if t.is_empty() {
            return;
        }
        // thClaws holds the end of its thinking back until the words have begun: it belongs to this message's thinking, and
        // must not cut the words in two
        let late = thinking && !w.text.is_empty();
        let begins = if thinking { w.thinking.is_empty() } else { w.text.is_empty() };
        if begins && !late {
            self.out.send(TurnEvent::Phase { phase: if thinking { "thinking" } else { "writing" }, tool: None }).await;
        }
        if thinking {
            w.thinking.push_str(&t);
        } else {
            w.text.push_str(&t);
            if w.answer.len() < 4000 {
                w.answer.push_str(&t);
            }
        }
        if !late {
            self.out.send(if thinking { TurnEvent::ThinkingDelta { text: t } } else { TurnEvent::Delta { text: t } }).await;
        }
        if w.text.len() + w.thinking.len() > PIECE {
            self.flush(w).await;
        }
    }

    /// The message that was streamed is whole: the page gets it in one piece, the transcript its line.
    async fn flush(&self, w: &mut Written) {
        let mut content = Vec::new();
        if !w.thinking.is_empty() {
            content.push(json!({ "type": "thinking", "thinking": std::mem::take(&mut w.thinking) }));
        }
        if !w.text.is_empty() {
            content.push(json!({ "type": "text", "text": std::mem::take(&mut w.text) }));
        }
        if !content.is_empty() {
            w.messages += 1;
            self.message(w, true, content).await;
        }
    }

    async fn message(&self, w: &mut Written, assistant: bool, content: Vec<Value>) {
        let content = Value::Array(content);
        let blocks = blocks::blocks(&content);
        if let Some(Open { transcript: Some(t), model, .. }) = &mut w.open {
            // one line at the end of an open file: not worth another thread
            let done = if assistant { t.assistant(content, Some(model), now_ms()) } else { t.user(content, now_ms()) };
            if let Err(e) = done {
                self.out.log("turn.transcript.error", json!({ "message": e.to_string() }));
            }
        }
        self.out.send(if assistant { TurnEvent::Assistant { blocks } } else { TurnEvent::User { blocks } }).await;
    }

    /// The turn is over: what went wrong in words, the bot's memory, the result.
    async fn finish(&self, w: Written, o: Outcome, over_time: bool) -> End {
        let stopped = o.stop != Stop::End && self.stop.is_cancelled() || o.stop == Stop::Cancelled;
        let failed = !stopped && o.stop != Stop::End;
        // an engine keeps its key out of its words; what goes into a file and to the page is looked at once more
        let its = self.turn.key.as_ref().or(self.turn.service.as_ref().and_then(|s| s.key.as_ref()));
        let keys = [self.app.glm_key().map(|k| k.expose().to_string()), its.map(|k| k.expose().to_string())];
        let keys: Vec<&str> = keys.iter().flatten().map(String::as_str).collect();
        let error = o.error.as_deref().map(|e| purr_engine::without_secrets(e, &keys));
        let said = error.clone().filter(|e| !e.trim().is_empty());
        let why = match o.stop {
            _ if stopped && over_time => {
                let min = self.limit.map_or(0.0, |l| l.as_secs_f64() / 60.0).ceil();
                Some(format!("This turn reached its limit of {min} min and was stopped."))
            }
            _ if stopped => Some("The turn was stopped.".to_string()),
            Stop::Limit => Some(said.unwrap_or_else(|| "The turn reached the limit of its steps.".into())),
            // a folder's own key is not this server's to mend
            Stop::Failed if self.turn.key.is_none() => Some(said.map_or("The turn failed.".into(), |w| match &self.turn.service {
                Some(s) => services::mend(&self.app, s, w),
                None => engines::with_key_hint(&self.app.settings, w),
            })),
            Stop::Failed => Some(said.unwrap_or_else(|| "The turn failed.".into())),
            _ => None,
        };
        let Some(mut open) = w.open else {
            // it never got a session: there is no result to tell, only the reason
            self.out.send(TurnEvent::Error { message: why.unwrap_or_else(|| "The turn failed.".into()) }).await;
            return if stopped { End::Stopped } else { End::Failed };
        };
        self.out.log("engine.done", json!({ "stop": format!("{:?}", o.stop), "steps": o.steps, "usage": o.usage, "error": error }));
        if let Some(t) = &mut open.transcript {
            if let Some(why) = why.as_ref().filter(|_| failed || over_time) {
                let _ = t.failed(why);
            }
            let (e, model, to) = (t.entry.clone(), open.model.clone(), proof::dest(&self.app, &open.model, self.engine.id()));
            let _ = off_thread(move || transcripts::note_turn(&e, Some(&model), &to)).await;
        }
        // whoever hears the result may ask for the list at once: it must not wait for the watcher to see the file
        crate::sessions::index::touch(&self.app, vec![open.session.clone()]).await;
        if why.is_none()
            && let Some((ws, b)) = self.workspace.as_deref().zip(self.bot.as_ref())
        {
            bot_memory::remember(&self.app, ws, &b.id, &self.speaker, &open.session, &w.answer);
        }
        let ok = why.is_none();
        // who pressed Stop knows why it ended
        if let Some(message) = why.filter(|_| failed || over_time) {
            self.out.send(TurnEvent::Error { message }).await;
        }
        let denied = lock(&self.asker.denied).clone();
        let u = o.usage;
        let tokens = Tokens { input: u.input, out: u.output, cache_read: u.cache_read, cache_write: u.cache_write };
        self.out
            .send(TurnEvent::Result {
                subtype: if ok {
                    "success"
                } else if o.stop == Stop::Limit && !stopped {
                    "error_max_turns"
                } else {
                    "error_during_execution"
                }
                .into(),
                is_error: !ok,
                session_id: open.session.clone(),
                ms: now_ms().saturating_sub(self.at),
                turns: if o.steps > 0 { o.steps } else { w.messages },
                cost_usd: o.cost_usd,
                denied,
                api_ms: o.api_ms.filter(|ms| *ms > 0),
                tokens: (tokens != Tokens::default()).then_some(tokens),
            })
            .await;
        if stopped { End::Stopped } else { End::Ran }
    }
}

/// What a turn said, for callers that wait for the end (rooms, tasks, the hub).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Said {
    /// the words after its last tool call, trimmed
    pub text: String,
    pub session: Option<String>,
    /// the engine it answered on
    pub engine: Option<String>,
}

/// Run a turn and wait for its words. A turn that failed is an error with its reason.
pub async fn ask(app: &Arc<App>, order: TurnRequest, who: &Who) -> Result<Said, Fail> {
    use futures::StreamExt;
    let mut s = start(app, order, who).await?;
    let (mut words, mut whole, mut err, mut out, mut failed) = (String::new(), String::new(), String::new(), Said::default(), false);
    while let Some(e) = s.next().await {
        match e {
            TurnEvent::Init { session_id, engine, .. } => (out.session, out.engine) = (Some(session_id), Some(engine)),
            TurnEvent::Delta { text } => words.push_str(&text),
            TurnEvent::User { .. } => words.clear(),
            TurnEvent::Assistant { blocks } => {
                if let Some(t) = blocks.iter().rev().find(|b| b["type"] == "text").and_then(|b| b["text"].as_str()) {
                    whole = t.into();
                }
            }
            TurnEvent::Result { is_error, session_id, .. } => {
                failed = is_error;
                out.session = Some(session_id);
            }
            TurnEvent::Error { message } => err = message,
            _ => {}
        }
    }
    out.text = if words.trim().is_empty() { whole.trim().into() } else { words.trim().into() };
    if failed || (out.text.is_empty() && !err.is_empty()) {
        let why = [err, out.text].into_iter().find(|s| !s.is_empty()).unwrap_or_else(|| "the turn failed".into());
        return Err(Fail::new(502, why));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn events_read_like_the_page_expects() {
        let v = |e: TurnEvent| serde_json::to_value(e).unwrap();
        assert_eq!(v(TurnEvent::ThinkingDelta { text: "x".into() }), json!({ "type": "thinking_delta", "text": "x" }));
        assert_eq!(v(TurnEvent::Phase { phase: "writing", tool: None }), json!({ "type": "phase", "phase": "writing" }));
        assert_eq!(
            v(TurnEvent::Init {
                session_id: "s".into(),
                model: "m".into(),
                cwd: "/".into(),
                claude_code: "c".into(),
                engine: "omp".into(),
                trace: "t".into()
            }),
            json!({ "type": "init", "sessionId": "s", "model": "m", "cwd": "/", "claudeCode": "c", "engine": "omp", "trace": "t" })
        );
        let r = TurnEvent::Result {
            subtype: "success".into(),
            is_error: false,
            session_id: "s".into(),
            ms: 1,
            turns: 1,
            cost_usd: 0.0,
            denied: vec![],
            api_ms: None,
            tokens: Some(Tokens { input: 5, ..Default::default() }),
        };
        assert_eq!(v(r)["tokens"], json!({ "in": 5, "out": 0, "cacheRead": 0, "cacheWrite": 0 }));
        let o: TurnRequest = serde_json::from_value(json!({ "prompt": "x", "sessionId": null, "queuedAt": 5 })).unwrap();
        assert_eq!((o.prompt.as_deref(), o.session_id, o.queued_at), (Some("x"), None, Some(5.0)));
    }

    #[test]
    fn a_turn_beside_a_talk_that_is_open_twice_names_both_panes() {
        let (app, _d) = App::for_test();
        let mut w = writer::Writer { by: "herdr", pane: Some("w1:p1".into()), hsession: Some("cafe".into()), also: vec![] };
        assert_eq!(being_written(&app, "s", w.clone()).message, "this session is being written by herdr pane w1:p1");
        w.also.push(writer::Place { hsession: "two".into(), pane: "w1:p1".into() });
        let both = "this talk is open 2 times, in herdr cafe w1:p1 and in herdr two w1:p1: close all but one of them first";
        assert_eq!(being_written(&app, "s", w).message, both);
    }
}
