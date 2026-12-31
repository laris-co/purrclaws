//! One turn: get everything ready for the folder, run thClaws' agent, turn what it says into our events, keep the session.
//!
//! The agent runs in a task of its own, so what was said until a stop is kept even when nobody reads the events any more.
//! Stop, a dropped stream and the end of the program are one token; the agent's stream is dropped the moment it fires, and
//! with it the open answer of the model and the running command.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use futures::StreamExt;
use purr_engine::{
    Approver, Attachment, CancellationToken, EngineError, Event, Events, Mode, Outcome, Result, Stop, Turn, error_of, new_session_id,
};
use thclaws_core::agent::{Agent, AgentEvent, TOOL_RESULT_CONTEXT_LIMIT};
use thclaws_core::types::{ContentBlock, ImageSource, Message, Role, ToolResultContent};
use thclaws_core::workdir;
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};
use tokio::time::{Instant, sleep_until};

use crate::gate::{Calls, Gate, Gated, Runs, cut};
use crate::model::{self, Meter};
use crate::store::Open;
use crate::walls::{self, Reach};
use crate::{Inner, blocking, lock, prompt, shell, store, tools};

/// Pictures over this go as a file: the service refuses bodies that are too large.
const MAX_IMAGE: u64 = 5 << 20;

/// The running step is put beside the session so often, at most: what a server that is killed hard loses.
const STEP: Duration = Duration::from_secs(1);

/// The word from the assistant's side when a turn was stopped before it said anything. Without it the model finds two
/// messages of the person in a row, and may do the stopped one. The page never shows it ([`store`]).
pub const STOPPED: &str = "(This was stopped before an answer. I leave it unless I am asked again.)";

pub fn run(inner: Arc<Inner>, turn: Turn, approver: Arc<dyn Approver>, cancel: CancellationToken) -> Events {
    async_stream::stream! {
        let id = turn.resume.clone().unwrap_or_else(new_session_id);
        let (model, budget) = model::choose(&inner, turn.model.as_deref());
        yield Event::Session { id: id.clone(), model: Some(model.clone()), version: format!("thClaws {}", crate::version()) };

        let stop = cancel.child_token();
        let _dropped = stop.clone().drop_guard();
        let (tx, mut rx) = unbounded_channel();
        let ready = Ready { inner: inner.clone(), turn, id, model, budget, approver, stop, tx };
        let work = inner.turns.spawn(ready.run());
        let mut done = false;
        while let Some(e) = rx.recv().await {
            done = matches!(e, Event::Done(_));
            yield e;
        }
        if !done {
            // thClaws panicked: the turn is over, the server is not
            let why = work.await.err().map(|e| e.to_string()).unwrap_or_default();
            yield Event::Done(Outcome::failed(format!("thClaws broke down in the middle of the turn. {why}").trim()));
        }
    }
    .boxed()
}

struct Ready {
    inner: Arc<Inner>,
    turn: Turn,
    id: String,
    model: String,
    budget: Option<u32>,
    approver: Arc<dyn Approver>,
    stop: CancellationToken,
    tx: UnboundedSender<Event>,
}

/// One turn at a time writes a session.
struct Busy(Arc<Inner>, String);

impl Busy {
    fn take(inner: &Arc<Inner>, id: &str) -> Result<Self> {
        if lock(&inner.busy).insert(id.into()) {
            Ok(Self(inner.clone(), id.into()))
        } else {
            Err(EngineError::Failed("this session is answering already: wait for the answer, or stop it first".into()))
        }
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        lock(&self.0.busy).remove(&self.1);
    }
}

/// What the preparation found.
struct Set {
    root: PathBuf,
    open: Open,
    agent: Agent,
    content: Vec<ContentBlock>,
    calls: Arc<Calls>,
    meter: Arc<Meter>,
    key: String,
}

impl Ready {
    async fn run(self) {
        let tx = self.tx.clone();
        let outcome = self.turn().await.unwrap_or_else(|e| Outcome::failed(e.to_string()));
        // the session is free again before anybody hears that the turn is over
        let _ = tx.send(Event::Done(outcome));
    }

    async fn turn(self) -> Result<Outcome> {
        let _busy = Busy::take(&self.inner, &self.id)?;
        let (me, set) = blocking(move || {
            let set = self.prepare();
            (self, set)
        })
        .await?;
        let set = set?;
        // everything thClaws does from here on is in this folder
        workdir::scope_workdir(set.root.clone(), me.drive(set)).await
    }

    /// Files, the prompt, the tools: work that waits for the disk.
    fn prepare(&self) -> Result<Set> {
        let fail = EngineError::Failed;
        let turn = &self.turn;
        let root = turn
            .cwd
            .canonicalize()
            .ok()
            .filter(|p| p.is_dir())
            .ok_or_else(|| fail(format!("there is no folder {}", turn.cwd.display())))?;
        let fenced = turn.fence.is_some();
        if let Some(f) = &turn.fence {
            let fence = f.root.canonicalize().map_err(|_| fail(format!("there is no folder {}", f.root.display())))?;
            if !root.starts_with(&fence) {
                return Err(fail(format!("{} is outside the folder this person may use", root.display())));
            }
        }
        let service = turn.service.as_ref();
        let (provider, key) = model::provider(&self.inner, &self.model, turn.key.as_ref(), service).map_err(fail)?;
        let asked = self.asked().to_string();

        let skills = tools::skills(&root, fenced);
        let names = tools::names(turn.mode == Mode::Plan, fenced, !skills.skills.is_empty());
        let mut system = prompt::build(&prompt::Parts {
            cwd: &root,
            fenced,
            skills: &skills,
            tools: &names,
            append: turn.append_system.as_deref(),
            context: service.and_then(|s| s.context),
        });
        if turn.mode == Mode::Plan {
            system.push_str(
                "\n\n# Read only\nThis turn may only look: find out what is needed and answer with a plan. Nothing can be changed or run.",
            );
        }

        let (calls, meter) = (Arc::new(Calls::default()), Arc::new(Meter::default()));
        let gate = |calls| Arc::new(Gate { approver: self.approver.clone(), calls, stop: self.stop.clone(), fenced });
        let bash = shell::Bash {
            env: turn.env.clone(),
            key: key.clone(),
            model: self.model.clone(),
            closed: self.inner.closed(),
            running: self.inner.running.clone(),
        };
        let kit = tools::Kit { root: root.clone(), names, skills, shell: Arc::new(bash) };
        let main = gate(Some(calls.clone()));
        let mut registry = kit.behind(&main);
        // a service that says how much its model takes: the talk is cut to that. Before anything is written, so a model that
        // is too small for an agent leaves nothing behind
        let size = |text: &str| thclaws_core::tokens::estimate_tokens(text);
        let tools_size = || size(&serde_json::to_string(&registry.tool_defs()).unwrap_or_default());
        let room = service.and_then(|s| s.context).map(|c| model::room(&self.model, c, size(&system), tools_size()));
        let room = room.transpose().map_err(fail)?;
        if kit.names.contains(&"Task") {
            let task = tools::Task {
                tools: kit.behind(&gate(None)),
                model: asked.clone(),
                provider: provider.clone(),
                system: tools::helper_prompt(&system),
                meter: meter.clone(),
                budget: self.budget,
                room,
            };
            registry.register(Arc::new(Gated { tool: Arc::new(task), kind: purr_engine::ToolKind::Think, runs: Runs::Async, gate: main }));
        }
        let mut open = match &turn.resume {
            Some(_) => match self.inner.store.open(&root, &self.id, fenced) {
                // the server has the talk and thClaws has not: it goes on from the server's words
                Err(EngineError::NoSession(_)) if !turn.before.is_empty() => {
                    self.inner.store.retell(&root, &self.id, &self.model, &turn.before)?
                }
                there => there?,
            },
            None => self.inner.store.create(&root, &self.id, &self.model)?,
        };
        open.set_model(&self.model)?;
        store::tidy(&root)?;
        // of a service nobody knows it: a model that does not see is asked again without the picture (thClaws' client)
        let sees = service.is_some() || model::sees(&self.model);
        let content = content(&root, &turn.prompt, &turn.attachments, sees)?;
        let agent = workdir::sync_scope_workdir(root.clone(), || {
            tools::agent(registry, provider, &asked, &system, meter.clone(), self.budget, room)
        });
        agent.set_history(open.session.messages.clone());
        Ok(Set { root, open, agent, content, calls, meter, key })
    }

    /// The model by the name its service and thClaws' catalogue know it by.
    fn asked(&self) -> &str {
        self.turn.service.as_ref().map_or(&self.model, |s| s.upstream(&self.model))
    }

    fn say(&self, e: Event) {
        let _ = self.tx.send(e);
    }

    async fn drive(&self, set: Set) -> Result<Outcome> {
        let Set { mut open, agent, content, calls, meter, key, .. } = set;
        // what the model said since its last whole message, for a turn that is cut off in the middle
        let mut said = String::new();
        let mut results: Vec<(String, bool, String)> = Vec::new();
        // calls the page has not heard of yet. thClaws holds the last three words of a message back (a key could be cut in
        // two there) and says them behind the calls of that message; the page would show them behind the tools' answers. So
        // a call is told when its message is over: a tool begins, or anything comes that is no words
        let mut called: Vec<Event> = Vec::new();
        let mut total = None;
        let (before, message) = (agent.history_snapshot().len(), content.clone());
        // when what the running step has so far goes to the disk; none: nothing new
        let mut due: Option<Instant> = None;
        let (stop, error) = {
            let mut events = Box::pin(agent.run_turn_multipart(content));
            loop {
                let e = tokio::select! {
                    biased;
                    _ = self.stop.cancelled() => break (Stop::Cancelled, None),
                    _ = self.inner.closing.cancelled() => break (Stop::Cancelled, None),
                    _ = calls.begun.notified() => {
                        called.drain(..).for_each(|e| self.say(e));
                        // the message that called it is in the talk only now: a long one was still coming at the last write
                        due.get_or_insert_with(|| Instant::now() + STEP);
                        continue;
                    }
                    _ = sleep_until(due.unwrap_or_else(Instant::now)), if due.is_some() => {
                        due = None;
                        let mut step = agent.history_snapshot();
                        close(&mut step, &said, &results, "the server ended before this did");
                        open = keep_step(open, step).await?;
                        continue;
                    }
                    e = events.next() => e,
                };
                if matches!(
                    e,
                    Some(Ok(AgentEvent::Text(_)
                        | AgentEvent::ToolCallStart { .. }
                        | AgentEvent::ToolCallResult { .. }
                        | AgentEvent::ToolCallDenied { .. }))
                ) {
                    due.get_or_insert_with(|| Instant::now() + STEP);
                }
                if !matches!(
                    e,
                    Some(Ok(AgentEvent::Text(_) | AgentEvent::Thinking(_) | AgentEvent::ToolCallStart { .. } | AgentEvent::Progress(_)))
                ) {
                    called.drain(..).for_each(|e| self.say(e));
                }
                match e {
                    None => break (Stop::Failed, Some("thClaws ended without an answer".to_string())),
                    Some(Err(e)) => {
                        break (Stop::Failed, Some(error_of(self.turn.service.as_ref(), &e.to_string(), &self.model, &[&key])));
                    }
                    Some(Ok(AgentEvent::IterationStart { .. })) => {
                        said.clear();
                        results.clear();
                        due = None;
                        // also before the first answer: a server that dies now still has what the person wrote
                        let talk = agent.history_snapshot();
                        // pictures nobody has seen wait outside the file (`Open::save`): their words are beside it
                        let waits = talk.last().is_some_and(store::has_pictures).then(|| talk.clone());
                        open = keep(open, talk).await?;
                        if let Some(talk) = waits {
                            open = keep_step(open, talk).await?;
                        }
                    }
                    Some(Ok(AgentEvent::Text(t))) => {
                        said.push_str(&t);
                        self.say(Event::Text(t));
                    }
                    Some(Ok(AgentEvent::Thinking(t))) => self.say(Event::Thinking(t)),
                    Some(Ok(AgentEvent::ToolCallStart { id, name, input })) => {
                        if calls.start(&id, &name, &input) {
                            called.push(Event::ToolStart { id, name, input });
                        }
                    }
                    Some(Ok(AgentEvent::ToolCallResult { id, name, output, .. })) => {
                        let (ok, mut text) = match output {
                            Ok(t) => (!(name == "Bash" && shell::failed(&t)), t),
                            Err(e) => (false, e.strip_prefix("tool error: ").unwrap_or(&e).to_string()),
                        };
                        // the model gets that much and a file with the rest; the page and the talk need no more
                        cut(&mut text, TOOL_RESULT_CONTEXT_LIMIT, "the model can read the rest in .thclaws/state/tool-output");
                        self.ended(&calls, &id, ok, &text);
                        results.push((id, ok, text));
                    }
                    Some(Ok(AgentEvent::ToolCallDenied { id, name })) => {
                        let why = format!("{name} is not a tool of this server");
                        self.ended(&calls, &id, false, &why);
                        results.push((id, false, why));
                    }
                    Some(Ok(AgentEvent::Done { stop_reason, usage })) => {
                        total = Some(usage);
                        break match stop_reason.as_deref() {
                            Some("max_iterations") => (Stop::Limit, Some(format!("it stopped after {} steps", agent.max_iterations))),
                            Some("length" | "max_tokens") => {
                                (Stop::Limit, Some("the answer was longer than the model may write at once".into()))
                            }
                            Some("degenerate_tool_loop") => {
                                (Stop::Limit, Some("it tried the same failing step three times and gave up".into()))
                            }
                            _ => (Stop::End, None),
                        };
                    }
                    Some(Ok(AgentEvent::UserMessageInjected { .. } | AgentEvent::Progress(_))) => {}
                }
            }
            // here the agent's stream is dropped: the model's answer is cut off, a running command is killed
        };
        // and what a tool still does on a thread of its own ends too
        self.stop.cancel();
        called.drain(..).for_each(|e| self.say(e));
        let why = if stop == Stop::Cancelled { "the turn was stopped before this ended" } else { "the turn ended before this did" };
        for id in calls.still_open() {
            self.say(Event::ToolEnd { id, ok: false, output: why.into(), images: vec![] });
        }

        let mut history = agent.history_snapshot();
        if history.len() == before {
            // stopped before thClaws took the message
            history.push(Message { role: Role::User, content: message });
        }
        close(&mut history, &said, &results, why);
        // a message whose pictures the model has not seen stays last: it waits (`Open::save`)
        if stop == Stop::Cancelled && history.last().is_some_and(|m| m.role == Role::User && !store::has_pictures(m)) {
            history.push(Message::assistant(STOPPED));
        }
        open = keep(open, history).await?;
        let (budget, usage) = (agent.budget_tokens, meter.with_helpers(&total.unwrap_or_else(|| agent.partial_turn_usage())));
        let (gone, _open) = blocking(move || (open.compact(budget), open)).await?;
        if let Ok(n @ 1..) = gone {
            self.say(Event::Note(format!("the talk is long: the model does not get its {n} oldest messages any more")));
        }
        let (priced, u) = (model::has_prices(self.turn.service.as_ref()).then(|| self.asked().to_string()), usage);
        let cost_usd = blocking(move || priced.map_or(0.0, |m| model::cost(&m, &u))).await?;
        Ok(Outcome { stop, usage, steps: meter.steps(), cost_usd, api_ms: Some(meter.ms()), error })
    }

    fn ended(&self, calls: &Calls, id: &str, ok: bool, output: &str) {
        if let Some(images) = calls.end(id) {
            self.say(Event::ToolEnd { id: id.into(), ok, output: output.into(), images });
        }
    }
}

/// Write the talk so far. The session comes back; a full disk ends the turn with a word about it.
async fn keep(mut open: Open, history: Vec<Message>) -> Result<Open> {
    blocking(move || open.save(history).map(|_| open))
        .await?
        .map_err(|e| EngineError::Failed(format!("the session could not be written: {e}")))
}

async fn keep_step(open: Open, step: Vec<Message>) -> Result<Open> {
    // not written: the turn goes on, and the whole step is saved when it ends
    blocking(move || {
        let _ = open.save_step(step);
        open
    })
    .await
}

/// Make the talk whole after a cut: the words that were on their way, and a result for every call that has none. A
/// service refuses a talk with a call without its result.
fn close(history: &mut Vec<Message>, said: &str, results: &[(String, bool, String)], why: &str) {
    let Some(last) = history.last() else { return };
    if last.role == Role::User {
        if !said.trim().is_empty() {
            history.push(Message::assistant(said));
        }
        return;
    }
    let calls: Vec<String> =
        last.content.iter().filter_map(|b| if let ContentBlock::ToolUse { id, .. } = b { Some(id.clone()) } else { None }).collect();
    if calls.is_empty() {
        return;
    }
    let content = calls
        .into_iter()
        .map(|id| {
            let (ok, text) = results.iter().find(|r| r.0 == id).map(|r| (r.1, r.2.clone())).unwrap_or((false, why.into()));
            ContentBlock::ToolResult { tool_use_id: id, content: ToolResultContent::Text(text), is_error: !ok }
        })
        .collect();
    history.push(Message { role: Role::User, content });
}

/// The person's message: the prompt, pictures the model can see, and the names of the other files.
fn content(root: &Path, prompt: &str, files: &[Attachment], sees: bool) -> Result<Vec<ContentBlock>> {
    let mut out = vec![ContentBlock::text(prompt)];
    let mut named = Vec::new();
    for f in files {
        let picture = matches!(f.media_type.as_str(), "image/png" | "image/jpeg" | "image/webp" | "image/gif");
        let small = std::fs::metadata(&f.path).is_ok_and(|m| m.is_file() && m.len() <= MAX_IMAGE);
        if picture && sees && small {
            let bytes = std::fs::read(&f.path).map_err(|e| EngineError::Failed(format!("cannot read {}: {e}", f.path.display())))?;
            let data = base64::engine::general_purpose::STANDARD.encode(bytes);
            out.push(ContentBlock::Image { source: ImageSource::Base64 { media_type: f.media_type.clone(), data } });
            continue;
        }
        let note = if picture && !sees { ", a picture; the model of this chat does not see pictures" } else { "" };
        named.push(format!("- {} ({}{note})", reachable(root, &f.path)?.display(), f.media_type));
    }
    if !named.is_empty() {
        out.push(ContentBlock::text(format!("\n\nAttached files, to be opened with your file tools:\n{}", named.join("\n"))));
    }
    Ok(out)
}

/// A name for the file that the turn's tools can open. They reach only the turn's folder, so a file from elsewhere (an
/// upload) is copied beside the sessions.
fn reachable(root: &Path, file: &Path) -> Result<PathBuf> {
    let gone = || EngineError::Failed(format!("the attached file {} is not there any more", file.display()));
    // a file: a device or a pipe has no end
    let real = file.canonicalize().ok().filter(|f| f.is_file()).ok_or_else(gone)?;
    if let Ok(rel) = real.strip_prefix(root) {
        return Ok(rel.into());
    }
    let name: String = real
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
        .chars()
        .map(|c| if c.is_control() || c == '/' || c == '\\' { '_' } else { c })
        .collect();
    let own = PathBuf::from(".thclaws/state/uploads");
    // a short random part: two uploads of one name are two files, and nothing that lies there is written over
    let name = format!("{}-{name}", &new_session_id()[..8]);
    let failed = |e: String| EngineError::Failed(format!("the attached file could not be copied into the folder: {e}"));
    // opened out here; what is written is written inside
    let mut from = std::fs::File::open(&real).map_err(|e| failed(e.to_string()))?;
    let copy = || -> std::io::Result<()> {
        let dir = store::own_dir(root, ".thclaws/state/uploads").map_err(std::io::Error::other)?;
        let mut to = std::fs::OpenOptions::new().write(true).create_new(true).open(dir.join(&name))?;
        std::io::copy(&mut from, &mut to).map(|_| ())
    };
    walls::run(&Reach::writing(root), copy).map_err(failed)?.map_err(|e| failed(e.to_string()))?;
    Ok(own.join(name))
}
