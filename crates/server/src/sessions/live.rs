//! A session between its messages: woken into a herdr pane, put to sleep again, written to where it runs, and what all the
//! live ones do now.
//!
//! Awake means that the session's own engine runs it in a pane (`thclaws --cli --resume <id>`, `omp --resume <id>`): the same
//! session, no copy. One writer: whoever wants to write asks [`super::writer::of`] first, and while a session is woken it
//! is held as a chat turn holds it.

use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use indexmap::IndexMap;
use purr_engine::{Engine, Mode};
use serde::Serialize;
use serde_json::json;

use super::keep::{self, Keep, Sleep};
use super::{catch_up, index, names, transcripts, writer};
use crate::App;
use crate::chat::{Claim, fence};
use crate::core::bus::BusEvent;
use crate::core::env::{self, Auth, GLM_KEY};
use crate::core::handover;
use crate::engines::{
    self, services,
    tickets::{self, Ticket},
};
use crate::herdr::ask_menu::{self, AskMenu};
use crate::herdr::panes::{self, LiveAgent};
use crate::herdr::{screen, wezterm};
use crate::http::{Fail, pass};
use crate::workspaces::{prefs, store};

/// A pane we woke a session into counts as its writer for so long, though its program has not shown itself yet.
const COMES_UP: Duration = Duration::from_secs(180);
/// A pane with nothing but its shell in it after this: the program did not start, or ended.
const SHELL_ONLY: Duration = Duration::from_secs(20);
/// How long an engine may take to say when it last wrote.
const ENGINE_TIME: Duration = Duration::from_secs(5);

/// Why [`type_into`] types nothing now: who has the time tries again until it is over.
pub const WORKS: &str = "it is working, and thClaws takes no message until it is done: send it again then";

/// What this module keeps in memory (`App::lives`).
#[derive(Default)]
pub struct Lives {
    /// sessions this server woke: their pane, and when
    woken: Mutex<HashMap<String, Woken>>,
    /// one writer of keep.json at a time
    keep: Mutex<()>,
    /// sessions whose question is being answered: one answer at a time, or the second one would be for the next question
    answering: Turnstiles,
    /// sessions on their way into a pane or out of it ([`hold`])
    moving: Turnstiles,
    /// talks a room or a task asks: one question at a time, or one would take the other's answer, or be refused as a second writer
    asking: Turnstiles,
    /// panes a message is typed into: one at a time, or the second one lands in the work the first one started
    typing: Turnstiles,
    /// open in a pane or a terminal
    pub(super) away: catch_up::Away,
}

/// A lock for each name, there as long as somebody has it.
#[derive(Default)]
struct Turnstiles(Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>);
impl Turnstiles {
    fn of(&self, name: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut all = lock(&self.0);
        all.retain(|_, m| Arc::strong_count(m) > 1);
        all.entry(name.into()).or_default().clone()
    }
}

#[derive(Debug, Clone)]
struct Woken {
    hsession: String,
    pane: String,
    at: Instant,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Lives {
    pub(super) fn writing_keep(&self) -> MutexGuard<'_, ()> {
        lock(&self.keep)
    }
    /// Did we wake one that was not put to sleep since?
    pub(super) fn any_awake(&self) -> bool {
        !lock(&self.woken).is_empty()
    }
    /// Who answers this session's question holds it; who only looks waits for it.
    pub fn answering(&self, id: &str) -> Arc<tokio::sync::Mutex<()>> {
        self.answering.of(id)
    }
    /// A room or a task holds it from its question to its answer, typed into a pane or run as a turn.
    pub(crate) fn asking(&self, id: &str) -> Arc<tokio::sync::Mutex<()>> {
        self.asking.of(id)
    }
    /// Those whose time to come up is over and that no pane shows (any more) are not ours to follow.
    pub(super) fn forget_gone(&self, live: impl Fn(&str) -> bool) {
        lock(&self.woken).retain(|id, w| w.at.elapsed() < COMES_UP || live(id));
    }
}

/// The agent that holds this session in a pane. `fresh`: looked at now, not up to 3 s ago.
pub async fn agent(app: &App, id: &str, fresh: bool) -> Option<LiveAgent> {
    panes::agents(app, fresh).await.into_iter().find(|a| a.session_id == id)
}

/// All that hold it: more than one when somebody opened it a second time by hand. Whoever is about to write it asks here,
/// so it never looks at every pane ([`panes::holding`]).
pub async fn agents_of(app: &App, id: &str, fresh: bool) -> Vec<LiveAgent> {
    if !fresh && let Some(all) = panes::kept(app) {
        return all.into_iter().filter(|a| a.session_id == id).collect();
    }
    // what the index has now; one it does not know yet is looked for everywhere
    let folder = index::by_prefix(app, id).map(|r| r.cwd.clone()).filter(|c| !c.is_empty());
    panes::holding(app, id, folder.as_deref()).await
}

/// This session was opened in this pane now: the pane counts as its writer before its program shows itself.
pub fn is_on_its_way(app: &App, id: &str, ran: &panes::Ran) {
    lock(&app.lives.woken).insert(id.into(), Woken { hsession: ran.hsession.clone(), pane: ran.pane.clone(), at: Instant::now() });
}

/// Somebody closed its pane from another page (a team's, the Live page). It goes on in the chat from here, with what was
/// said in the pane, and it is no long run any more: else the keeper opens it again.
pub async fn left_its_pane(app: &Arc<App>, id: &str) {
    lock(&app.lives.woken).remove(id);
    if let Some(k) = keep::of(app, id).filter(|k| k.sleep == Sleep::Longrun)
        && let Err(e) = keep::set(app, id, Some(Keep { sleep: Sleep::Adhoc, cwd: k.cwd, ..Default::default() }))
    {
        app.log.add("keep.error", Some(id), json!({ "error": e.message }));
    }
    catch_up::session(app, id).await;
}

/// The pane we woke this session into, while its program is still on its way: herdr session and pane.
pub async fn waking_in(app: &App, id: &str) -> Option<(String, String)> {
    let w = lock(&app.lives.woken).get(id).cloned()?;
    let age = w.at.elapsed();
    let look = async {
        let Ok(h) = panes::client(app, &w.hsession) else { return false };
        match h.running(&w.pane).await {
            Ok(r) => age < SHELL_ONLY || r.programs.iter().any(|p| Some(p.pid) != r.shell_pid),
            Err(_) => h.pane(&w.pane).await.is_ok(),
        }
    };
    // a herdr that does not say in time: we did open that pane, so it still counts
    let limit = app.settings.limit(panes::WRITER_LOOK);
    let on_its_way = age < COMES_UP && tokio::time::timeout(limit, look).await.unwrap_or(true);
    if !on_its_way {
        // not one that was woken while we looked
        let mut all = lock(&app.lives.woken);
        if all.get(id).is_some_and(|now| now.at == w.at) {
            all.remove(id);
        }
        return None;
    }
    Some((w.hsession.clone(), w.pane.clone()))
}

// ── waking ───────────────────────────────────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Default)]
pub struct Wake {
    /// the herdr session to wake it in; started when it does not run
    pub hsession: Option<String>,
    /// bring its window to the front
    pub show: bool,
    /// where it lived before
    pub pane: Option<String>,
    /// it is a copy: the name of its space says so
    pub copy: bool,
}

/// Where a session is awake now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Awake {
    /// new | already
    pub summoned: &'static str,
    pub hsession: String,
    pub pane: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
}

/// A session held while it goes into a pane or out of it: one at a time. Two who press Wake get the same pane; one who
/// puts it to sleep meanwhile waits for that pane, and closes it. Hold it until the choice ([`keep::set`]) is written too.
pub struct Held {
    app: Arc<App>,
    id: String,
    _one: tokio::sync::OwnedMutexGuard<()>,
}
pub async fn hold(app: &Arc<App>, id: &str) -> Held {
    let one = app.lives.moving.of(id).lock_owned().await;
    Held { app: app.clone(), id: id.into(), _one: one }
}
impl Held {
    /// Open the SAME session in a herdr pane. Live already: that pane. Somebody else writes it: refused.
    pub async fn wake(&self, how: Wake) -> Result<Awake, Fail> {
        woken(&self.app, &self.id, how).await
    }
    /// Close the pane that holds the session (what was said stays), so its next message is one turn in the chat again. A
    /// pane that works is not closed.
    pub async fn sleep(&self) -> Result<Released, Fail> {
        asleep(&self.app, &self.id).await
    }
}

/// [`Held::wake`], for who has nothing more to do about it.
pub async fn wake(app: &Arc<App>, id: &str, how: Wake) -> Result<Awake, Fail> {
    let held = hold(app, id).await;
    // on its own: an asker who hangs up in the middle does not leave a pane nobody knows of
    tokio::spawn(async move { held.wake(how).await }).await.map_err(|e| Fail::new(500, e.to_string()))?
}

async fn woken(app: &Arc<App>, id: &str, how: Wake) -> Result<Awake, Fail> {
    let there = match agent(app, id, true).await {
        Some(a) => Some((a.hsession, a.pane)),
        None => waking_in(app, id).await,
    };
    if let Some((hsession, pane)) = there {
        if how.show {
            wezterm::show(app, hsession.clone(), None, Some(pane.clone())).await;
        }
        return Ok(Awake { summoned: "already", hsession, pane, workspace: None });
    }
    if let Some(w) = writer::of(app, id).await {
        return Err(Fail::conflict(match w.by {
            "chat" => "a chat turn is running: wake it when it ends".into(),
            by => format!("the {by} view is writing this session: close it first"),
        }));
    }
    let row = index::get(app, id).await.filter(|r| !r.cwd.is_empty()).ok_or_else(|| Fail::not_found("no such session"))?;
    let hold = Claim::quiet(app, id).ok_or_else(|| Fail::conflict("a chat turn is running: wake it when it ends"))?;
    // a terminal or a pane that opened between the look and the claim
    if let Some(w) = writer::beside_chat(app, id, true).await {
        return Err(Fail::conflict(match w.pane {
            Some(p) => format!("this session was just opened in herdr pane {p}"),
            None => "the terminal view is writing this session: close it first".into(),
        }));
    }
    let Opens { line, ticket } = command(app, &row.engine, &row.cwd, id).await?;
    names::keep_title(app, id).await;
    let hs = place(app, &row.cwd, how.hsession.as_deref()).await?;
    // what the engine keeps warm for this session would go on from an old copy
    for e in app.engines.list() {
        e.release(id).await;
    }
    let ran = match own_shell(app, &hs, how.pane.as_deref(), &row.cwd).await {
        Some(pane) => panes::run_in_pane(app, &hs, &pane, &line).await?,
        None => {
            let label = panes::space_label(&row.cwd) + if how.copy { " fork" } else { "" };
            panes::run_in_herdr(app, &hs, &row.cwd, &label, &line).await?
        }
    };
    if let Some(t) = ticket {
        t.stays(app, &ran.hsession, &ran.pane);
    }
    is_on_its_way(app, id, &ran);
    drop(hold);
    app.log.add(
        "session.summon",
        Some(id),
        json!({ "engine": row.engine, "hsession": ran.hsession, "workspace": ran.workspace, "pane": ran.pane }),
    );
    app.bus.emit(BusEvent::Agents { ids: vec![id.into()] });
    if how.show {
        wezterm::show(app, ran.hsession.clone(), Some(ran.workspace.clone()), None).await;
    }
    Ok(Awake { summoned: "new", hsession: ran.hsession, pane: ran.pane, workspace: Some(ran.workspace) })
}

/// What opens a session in a pane: the line to type, and the ticket its program asks the model with. The ticket is over when
/// it is dropped: who types the line says in which pane ([`Ticket::stays`]).
#[derive(Debug)]
pub struct Opens {
    pub line: String,
    pub ticket: Option<Ticket>,
}

/// The line that opens a session of this engine in this folder: its own model, the folder's permission, its variables and
/// its way to the model. Refused with words when the engine has no terminal, is not ready, or the folder is a person's own.
pub async fn command(app: &App, engine: &str, cwd: &str, id: &str) -> Result<Opens, Fail> {
    let dir = Path::new(cwd);
    if let Some(no) = fence::scratch_refusal(dir) {
        return Err(Fail::new(403, no));
    }
    let auth = Auth::parse(env::chosen(app, cwd).as_deref());
    let e = engines::pick_for(app, engine, &auth).await?;
    let env = env::for_turn(app, dir, &auth).await?;
    engines::has_a_key(app, engine, env.key.as_ref()).await?;
    // the choice for this bot, then the one it last answered on, then the folder's variables: as a chat turn takes them.
    // Names without a provider (`sonnet`) mean nothing to our engines
    let member = store::member_at(app, cwd).map(|f| f.bot);
    let last = index::transcript_of(app, id).and_then(|t| transcripts::last_model(&t.file));
    let model = prefs::pane_model(app, e.id(), cwd, member.as_ref()).or(last).or_else(|| env.model.clone()).filter(|m| m.contains('/'));
    services::in_a_terminal(app, e.as_ref(), model.as_deref())?;
    let Some(run) = e.terminal(dir, Some(id), model.as_deref()) else {
        return Err(Fail::conflict(format!("{} has no terminal of its own: this session goes on in the chat only", e.label())));
    };
    // a first turn that failed may leave nothing with the engine: thClaws would open a new session then, and omp none
    if e.history(id).await.is_none_or(|h| h.is_empty()) {
        return Err(Fail::conflict(format!("{} has nothing of this session yet: write to it here first", e.label())));
    }
    // its commands find the hub, as this session, for as long as it is in the pane
    let mut more = run.env;
    if let Some(pass) = pass::for_pane(app, cwd, id) {
        more.extend([pass, ("PURRBOT_URL".into(), app.own_url()), ("PURRBOT_SESSION".into(), id.into())]);
    }
    pane_line(app, e.id(), cwd, run.argv, &env, &more, "")
}

/// The line that opens this program in a pane, for a session ([`command`]) and for a team member (`herdr::team_control`):
/// the folder's permission, the way to the model, the variables (through `core::handover`) and thClaws' word to herdr are
/// put together here and nowhere else. `more`: variables beside the folder's. `tail`: typed behind the arguments, as it is.
pub fn pane_line(
    app: &App,
    engine: &str,
    cwd: &str,
    mut argv: Vec<String>,
    env: &env::TurnEnv,
    more: &BTreeMap<String, String>,
    tail: &str,
) -> Result<Opens, Fail> {
    let mode = Mode::of(&prefs::permission_of(app, cwd));
    argv.extend(permission(engine, mode).iter().map(|a| a.to_string()));
    // it asks the model with a ticket, never with the key. The ticket and the folder's variables come through a pipe: they
    // are in no command line, no log, and herdr never has them
    let ticket = tickets::for_pane(app, engine, env.key.as_ref(), cwd);
    let line = handover::line(app, &argv, env, more, ticket.as_ref().map(|t| (GLM_KEY, t.token())))?;
    let line = format!("{}{line}{tail}", told(engine));
    // quotes hold for a shell, not for the terminal in front of it: a Ctrl-C there ends the line, and what stands behind it
    // is a command of its own. A team file is often somebody else's
    if line.chars().any(char::is_control) {
        return Err(Fail::bad("the command that opens it has a control character in it (its folder, its model or its .envrc): not typed"));
    }
    Ok(Opens { line, ticket })
}

/// What is typed in front of the program, so that herdr knows who sits in the pane. It knows omp when it sees it and
/// thClaws not: without this nothing can attach to it, the page's Terminal view included (the Bun server's
/// engine-screen.ts types the same).
pub fn told(engine: &str) -> &'static str {
    match engine {
        "thclaws" => r#"herdr pane report-agent "$HERDR_PANE_ID" --source purrclaws --agent thclaws --state idle; "#,
        _ => "",
    }
}

/// The folder's permission as the program's own flag. Said each time: without it thClaws and omp run every command without a
/// question, where the page says "Ask me".
pub fn permission(engine: &str, mode: Mode) -> &'static [&'static str] {
    match (engine, mode) {
        ("thclaws", Mode::SkipAll) => &["--permission-mode", "auto"],
        ("thclaws", _) => &["--permission-mode", "ask"],
        ("omp", Mode::SkipAll) => &["--approval-mode", "yolo"],
        ("omp", Mode::AcceptEdits) => &["--approval-mode", "write"],
        ("omp", _) => &["--approval-mode", "always-ask"],
        _ => &[],
    }
}

/// Does this program say what it may do without a question, as [`command`] always does?
pub fn says_permission(argv: &[String]) -> bool {
    argv.iter().any(|a| a == "--permission-mode" || a == "--approval-mode")
}

/// The herdr session to open it in: the one that was asked for, else one where another agent of the same oracle runs, else
/// the first that runs, else the unnamed one, started.
async fn place(app: &App, cwd: &str, asked: Option<&str>) -> Result<String, Fail> {
    if let Some(hs) = asked.filter(|h| !h.is_empty())
        && panes::ensure_session(app, hs).await
    {
        return Ok(hs.into());
    }
    let oracle = cwd.split('/').find(|p| p.ends_with("-oracle"));
    let near = panes::agents(app, false).await.into_iter().find(|a| oracle.is_some_and(|o| a.cwd.as_ref().is_some_and(|c| c.contains(o))));
    if let Some(a) = near {
        return Ok(a.hsession);
    }
    if let Some(first) = panes::sessions(app).await.into_iter().next() {
        return Ok(first);
    }
    if panes::ensure_session(app, herdr_sdk::DEFAULT).await {
        return Ok(herdr_sdk::DEFAULT.into());
    }
    Err(Fail::conflict("no herdr session is running, and the default one did not start"))
}

/// Its own pane again, when herdr brought it back after a restart: still in its folder, with only its shell in it.
async fn own_shell(app: &App, hsession: &str, pane: Option<&str>, cwd: &str) -> Option<String> {
    let herdr = panes::client(app, hsession).ok()?;
    let p = herdr.pane(pane?).await.ok().filter(|p| p.is_in(cwd))?;
    let r = herdr.running(&p.pane_id).await.ok()?;
    r.programs.iter().all(|x| Some(x.pid) == r.shell_pid).then_some(p.pane_id)
}

// ── putting to sleep ─────────────────────────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Released {
    /// closed | free
    pub released: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hsession: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
}

/// [`Held::sleep`], for who has nothing more to do about it.
pub async fn sleep(app: &Arc<App>, id: &str) -> Result<Released, Fail> {
    hold(app, id).await.sleep().await
}

async fn asleep(app: &Arc<App>, id: &str) -> Result<Released, Fail> {
    let live = agents_of(app, id, true).await;
    if let Some(a) = live.iter().find(|a| a.status == "working") {
        return Err(Fail::conflict(format!("herdr pane {} is working: wait for it to finish, or stop it there", a.pane)));
    }
    let mut at: Vec<(String, String)> = live.into_iter().map(|a| (a.hsession, a.pane)).collect();
    if at.is_empty() {
        at.extend(waking_in(app, id).await);
    }
    // all of them: with one left open the next message in the chat would be a second writer
    for (hsession, pane) in &at {
        let done = panes::close(app, hsession, pane).await;
        app.log.add("session.release", Some(id), json!({ "hsession": hsession, "pane": pane, "ok": done.is_ok() }));
        match done {
            Ok(()) => {}
            // somebody closed it in this moment
            Err(e) if e.status == 404 => {}
            // it stays the writer
            Err(e) => return Err(Fail::new(500, e.message)),
        }
    }
    let Some((hsession, pane)) = at.into_iter().next() else { return Ok(Released { released: "free", hsession: None, pane: None }) };
    lock(&app.lives.woken).remove(id);
    // the chat goes on from here: with what was said in the pane
    catch_up::session(app, id).await;
    app.bus.emit(BusEvent::Agents { ids: vec![id.into()] });
    Ok(Released { released: "closed", hsession: Some(hsession), pane: Some(pane) })
}

// ── writing to one that is live ──────────────────────────────────────────────────────────────────────────────────────

/// What a person wrote in the chat, for a session a terminal or a pane runs: typed there. Did it arrive, and where?
pub async fn send(app: &App, id: &str, text: &str) -> Result<(bool, String), Fail> {
    let head: String = text.chars().take(500).collect();
    let (hsession, pane) = match writer::of(app, id).await {
        None => return Err(Fail::conflict("not live")),
        Some(w) if w.by == "chat" => return Err(Fail::conflict("a chat turn is running")),
        Some(w) if w.by == "terminal" => {
            app.log.add("term.type", Some(id), json!({ "text": head }));
            return Ok((app.terminals.type_line(id, text), "terminal".into()));
        }
        Some(w) => {
            w.alone().map_err(Fail::conflict)?;
            (w.hsession.unwrap_or_default(), w.pane.unwrap_or_default())
        }
    };
    // a pane whose program is not there yet is a shell: it would run the message as a command
    let Some(a) = agent(app, id, false).await.filter(|a| a.pane == pane && a.hsession == hsession) else {
        return Err(Fail::conflict(format!("it is still starting in herdr {pane}: send it again in a moment")));
    };
    app.log.add("herdr.prompt", Some(id), json!({ "pane": pane, "text": head }));
    type_into(app, &a, text).await?;
    Ok((true, format!("herdr {pane}")))
}

/// Words as they may be typed into a pane: a line break is one, and nothing in them is a key (`\r` would send them half
/// said, ctrl+c would end the program, and the rest would go to its shell).
pub fn typeable(text: &str) -> String {
    let lines = text.replace("\r\n", "\n").replace(['\r', '\u{2028}', '\u{2029}'], "\n");
    lines.chars().filter(|c| ['\n', '\t'].contains(c) || !c.is_control()).collect()
}

/// Type a message into an agent's pane. Never into a question: there it would be the answer.
pub async fn type_into(app: &App, a: &LiveAgent, text: &str) -> Result<(), Fail> {
    let text = typeable(text);
    let text = text.trim();
    if text.is_empty() {
        return Err(Fail::bad("empty"));
    }
    // two messages at once: the second one looks at the pane when the first one is at work there
    let turnstile = app.lives.typing.of(&format!("{} {}", a.hsession, a.pane));
    let _one = turnstile.lock().await;
    match panes::pane_status(app, &a.hsession, &a.pane).await?.as_str() {
        "blocked" => return Err(Fail::conflict("it waits at a question in its pane: answer that first")),
        // it reads nothing while it works: the line would lie there and answer its next question
        "working" if a.engine == "thclaws" => {
            return Err(Fail::conflict(WORKS));
        }
        _ => {}
    }
    let herdr = panes::client(app, &a.hsession)?;
    let prompted = match a.engine.as_str() {
        // herdr does not know thClaws, and where it was told of it, it gives it no message (`agent_not_ready`)
        "thclaws" => None,
        _ => match herdr.prompt(&a.pane, text).await {
            Err(herdr_sdk::Error::NotFound { .. }) => None,
            r => Some(r.map(drop)),
        },
    };
    let done = match prompted {
        Some(r) => r,
        None if !panes::has_engine(&herdr, &a.pane).await => {
            return Err(Fail::conflict(format!("its program in herdr {} has ended: wake it again", a.pane)));
        }
        // as pasted text, or every line would be a message of its own
        None if text.contains('\n') => match herdr.send_text(&a.pane, &format!("\x1b[200~{text}\x1b[201~")).await {
            Ok(()) => herdr.send_keys(&a.pane, &["Enter"]).await,
            no => no,
        },
        // a tab is a key at its prompt
        None => herdr.run(&a.pane, &text.replace('\t', " ")).await,
    };
    if done.is_ok() && a.engine == "thclaws" {
        begun(app, a).await;
    }
    panes::invalidate(app);
    done.map_err(|e| match e {
        herdr_sdk::Error::Blocked(_) => Fail::conflict("it waits at a question in its pane: answer that first"),
        e => Fail::new(502, format!("herdr agent prompt failed: {}", e.to_string().chars().take(200).collect::<String>())),
    })
}

/// Until the pane shows that it took the message: before that it still looks idle, and the next message would be typed
/// into the work of this one.
async fn begun(app: &App, a: &LiveAgent) {
    for _ in 0..30 {
        if panes::pane_status(app, &a.hsession, &a.pane).await.is_ok_and(|s| s != "idle") {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

// ── its pane, read ───────────────────────────────────────────────────────────────────────────────────────────────────

/// The text of an agent's pane, without colours; `None` when it cannot be read.
pub async fn screen_of(app: &App, a: &LiveAgent) -> Option<String> {
    Some(panes::client(app, &a.hsession).ok()?.read(&a.pane, screen::what_to_read(&a.engine)).await.ok()?.text)
}

/// The question the pane that holds a session waits at, with the pane.
pub async fn ask_of(app: &App, id: &str) -> Option<(LiveAgent, AskMenu)> {
    let a = agent(app, id, false).await?;
    let text = screen_of(app, &a).await?;
    let menu = menu_on(&a, &text)?;
    Some((a, menu))
}
/// The question on this text of an agent's pane. What the list says of the pane may be seconds old: its screen counts too.
pub fn menu_on(a: &LiveAgent, text: &str) -> Option<AskMenu> {
    let blocked = a.status == "blocked" || screen::status(&a.engine, text) == Some(herdr_sdk::Status::Blocked);
    ask_menu::ask_at(&a.engine, if blocked { "blocked" } else { &a.status }, text)
}

/// The rows that say what a pane runs: the model, how full its context is, what it cost. The page reads the facts out of
/// them and shows them as they are when a person asks.
pub fn status_lines(engine: &str, text: &str) -> Vec<String> {
    let lines: Vec<&str> = text.lines().map(str::trim_end).filter(|l| !l.trim().is_empty()).collect();
    match engine {
        "omp" => {
            let Some(at) = lines.iter().rposition(|l| l.contains(" ▶─")) else { return vec![] };
            // the bar at its end, in words
            let (row, _) = lines[at].split_once(" ▶─").unwrap_or((lines[at], ""));
            let full = super::health::omp_context(lines[at]).map(|(share, _, _)| format!(" > ctx {}%", (share * 100.0).round()));
            vec![format!("{}{}", row.trim(), full.unwrap_or_default())]
        }
        "thclaws" => {
            let last = |start: &str| lines.iter().rev().find(|l| l.starts_with(start)).map(|l| l.to_string());
            let first = last("thClaws ").map(|l| l.split(" · session: ").next().unwrap_or_default().to_string());
            first.into_iter().chain(last("[tokens: ")).collect()
        }
        _ => lines[lines.len().saturating_sub(6)..].iter().map(|l| l.to_string()).collect(),
    }
}

/// The last `max` bytes of the session's transcript; `None` when we keep none. Reads a file: off the async threads.
pub fn end_of(app: &App, id: &str, max: u64) -> Option<String> {
    let mut f = std::fs::File::open(&index::transcript_of(app, id)?.file).ok()?;
    let size = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(size.saturating_sub(max))).ok()?;
    let mut b = vec![];
    f.take(max).read_to_end(&mut b).ok()?;
    Some(String::from_utf8_lossy(&b).into_owned())
}

/// When something was last written in this session: by us, or by its engine in a pane (our transcript does not grow there).
pub async fn last_written(app: &Arc<App>, id: &str) -> Option<u64> {
    let row = index::get(app, id).await?;
    let kept = match app.engines.get(&row.engine) {
        Some(e) => kept_at(app, &*e, &row.cwd, id).await,
        None => None,
    };
    Some(row.last_modified.max(kept.unwrap_or(0)))
}
async fn kept_at(app: &App, e: &dyn Engine, cwd: &str, id: &str) -> Option<u64> {
    let all = tokio::time::timeout(app.settings.limit(ENGINE_TIME), e.sessions(Some(Path::new(cwd)), 200)).await.ok()?;
    all.into_iter().find(|k| k.id == id).map(|k| k.modified_at)
}

// ── what a session's choice is ───────────────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize)]
pub struct TeamSays {
    pub workspace: String,
    pub name: String,
    pub member: String,
    pub sleep: Option<Sleep>,
    pub keep: Option<Keep>,
}
#[derive(Debug, Clone, Serialize)]
pub struct LiveIn {
    pub hsession: String,
    pub pane: String,
    pub status: String,
}
/// GET /api/sessions/:id/keep: the saved choice, else its team's, else what its folder gives.
#[derive(Debug, Clone, Serialize)]
pub struct KeepView {
    pub sleep: Sleep,
    pub chosen: Option<Sleep>,
    pub fallback: Sleep,
    pub keep: Option<Keep>,
    pub team: Option<TeamSays>,
    pub live: Option<LiveIn>,
}

pub async fn keep_view(app: &App, id: &str, cwd: Option<&str>) -> KeepView {
    let k = keep::of(app, id);
    let cwd = cwd.filter(|c| !c.is_empty());
    let team = cwd.and_then(|c| store::member_in(app, c)).map(|m| TeamSays {
        keep: keep::of(app, &keep::member_key(&m.workspace, &m.bot.id)),
        workspace: m.workspace,
        name: m.name,
        member: m.bot.name,
        sleep: m.bot.sleep,
    });
    // an old choice of the Bun server's: an engine kept warm for a few minutes
    let folder = cwd.and_then(|c| prefs::read(app).engine?.get(c).cloned());
    let pool = folder.unwrap_or_else(|| engines::default_id(app)) == "pool";
    let of_team = team.as_ref().and_then(|t| t.sleep);
    let fallback = of_team.unwrap_or(if pool { Sleep::Short } else { Sleep::Adhoc });
    let live = agent(app, id, false).await.map(|a| LiveIn { hsession: a.hsession, pane: a.pane, status: a.status });
    let chosen = k.as_ref().map(|k| k.sleep);
    let member_keep = || team.as_ref().filter(|t| t.sleep == Some(Sleep::Longrun)).and_then(|t| t.keep.clone());
    KeepView { sleep: chosen.unwrap_or(fallback), chosen, fallback, keep: k.clone().or_else(member_keep), team, live }
}

// ── what they all do ─────────────────────────────────────────────────────────────────────────────────────────────────

/// One live session: need (a card waits, or its pane stands at a question), work, or idle.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct State {
    pub session: String,
    pub state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// the bot's name, from its folder
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bot: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hsession: Option<String>,
}

pub async fn states(app: &App) -> Vec<State> {
    let asks: Vec<String> = app.chat.approvals.waiting(None).into_iter().filter_map(|c| c.session).collect();
    let mut out: IndexMap<String, State> = IndexMap::new();
    for a in panes::agents(app, false).await {
        let id = a.session_id;
        let state = if a.status == "blocked" || asks.contains(&id) {
            "need"
        } else if a.status == "working" || app.chat.is_busy(&id) {
            "work"
        } else {
            "idle"
        };
        // `✳ Fix the login`, omp's `π > web`: the marks in front say what it does, not what it is about
        let title = a.title.trim_start_matches(|c: char| c == 'π' || !c.is_alphanumeric()).trim().to_string();
        let cwd = a.cwd.filter(|c| !c.is_empty());
        let s = State {
            session: id.clone(),
            state,
            title: Some(title).filter(|t| !t.is_empty()),
            bot: cwd.as_deref().map(bot_name),
            cwd,
            pane: Some(a.pane),
            hsession: Some(a.hsession),
        };
        out.insert(id, s);
    }
    let only = |id: &String, state| State { session: id.clone(), state, ..Default::default() };
    for id in app.chat.busy() {
        out.entry(id.clone()).or_insert_with(|| only(&id, if asks.contains(&id) { "need" } else { "work" }));
    }
    for id in asks {
        out.entry(id.clone()).or_insert_with(|| only(&id, "need"));
    }
    out.into_values().collect()
}

/// The bot a folder belongs to, as the page names it: `nexus-oracle` is "Nexus Oracle", any other one its repository.
fn bot_name(cwd: &str) -> String {
    let parts: Vec<&str> = cwd.split('/').collect();
    // an owner right under a forge's folder is no oracle: github.com/some-oracle/repo
    let forge = |i: usize| i > 0 && parts[i - 1].contains('.') && !parts[i - 1].starts_with('.');
    let name = |p: &&str| p.len() > 7 && p.ends_with("-oracle") && p.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
    match parts.iter().enumerate().find(|(i, p)| name(p) && !forge(*i)) {
        Some((_, p)) => {
            let words = p.trim_end_matches("-oracle").split(['-', '_', '.']).filter(|w| !w.is_empty());
            let big = |w: &str| w.chars().take(1).flat_map(char::to_uppercase).chain(w.chars().skip(1)).collect::<String>();
            words.map(big).chain(["Oracle".into()]).collect::<Vec<_>>().join(" ")
        }
        None => super::table::place_of(cwd).project_name,
    }
}

/// A new choice for a long run that was just woken.
pub fn long_run(was: Option<Keep>, a: &Awake, cwd: Option<String>, quiet_min: Option<u64>) -> Keep {
    Keep {
        sleep: Sleep::Longrun,
        cwd,
        hsession: Some(a.hsession.clone()),
        pane: Some(a.pane.clone()),
        state: Some(if a.summoned == "already" { "awake" } else { "waking" }.into()),
        note: Some(format!("awake in herdr {} {}", a.hsession, a.pane)),
        at: Some(keep::iso(crate::core::debug::now_ms())),
        tries: Some(vec![]),
        waking_since: None,
        quiet_min,
        ..was.unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bots_name() {
        for (cwd, name) in [
            ("/home/ann/Code/github.com/demo-org/nexus-oracle/wt/a", "Nexus Oracle"),
            ("/srv/sai_samorn-oracle", "Sai Samorn Oracle"),
            ("/home/ann/Code/github.com/build-with-oracle/shop", "shop"),
            ("/home/ann/shop/wt/fix", "shop"),
            ("/home/ann/api", "api"),
        ] {
            assert_eq!(bot_name(cwd), name, "{cwd}");
        }
    }

    #[test]
    fn the_rows_of_a_pane() {
        let f =
            |n: &str| std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test/fixtures/health").join(n)).unwrap();
        assert_eq!(status_lines("omp", &f("omp-401.txt")), ["π > ◉ GLM-5.4 > 📁 ~/demo/bad > $0.00 > ctx 1%"]);
        assert_eq!(status_lines("thclaws", &f("thclaws-401.txt")), ["thClaws 0.162.0 (fbb282e) — model: zai/glm-5.4 · permissions: ask"]);
        assert!(status_lines("omp", "").is_empty() && status_lines("thclaws", "$ ").is_empty());
    }
}
