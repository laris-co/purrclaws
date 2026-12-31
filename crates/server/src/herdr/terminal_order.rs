//! What a terminal runs (GET /api/term's query): the engine of a session on that session, a new session in a folder on
//! the chosen engine, or a herdr pane attached.
//!
//! **The model.** thClaws and omp are programs of their own here and call the model themselves. They never get the key: their
//! environment has this server's address (`ZAI_BASE_URL`) and a ticket in the key's place (`ZAI_API_KEY`,
//! `engines::tickets`), for the server's key or for the one of the folder or provider that was chosen, as for a chat turn.
//! The commands these programs run inherit it, so whoever sits at the terminal (and the model, in a command it is allowed to
//! run) can ask the model with it while the terminal is open, and not a moment longer. omp also starts one helper of its own
//! per user (its worker daemon), which has the environment of the omp that started it and stays until no omp needs it. A
//! herdr pane that is attached gets no ticket from here.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use purr_engine::{EngineError, Mode};
use serde_json::json;

use super::terminals::{HISTORY, Order, size};
use super::{args, panes};
use crate::App;
use crate::chat::fence;
use crate::core::env::{self, Auth, GLM_KEY};
use crate::engines::{self, services, tickets};
use crate::http::{Fail, pass};
use crate::sessions::{index, live, names, origin, writer};
use crate::workspaces::store::WsBot;
use crate::workspaces::{prefs, store};

pub const CHAT_RUNS: &str = "a chat turn is running on this session; open the terminal when it ends";

pub fn in_a_pane(pane: &str) -> String {
    format!("this session is live in herdr pane {pane}: open that pane, or put it to sleep first")
}

/// The query of GET /api/term. The first of a repeated name counts, and an empty one is none.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Asked(Vec<(String, String)>);

impl Asked {
    pub fn read(query: &str) -> Self {
        Self(url::form_urlencoded::parse(query.as_bytes()).into_owned().collect())
    }
    fn get(&self, name: &str) -> Option<&str> {
        self.0.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str()).filter(|v| !v.is_empty())
    }
    fn number(&self, name: &str) -> f64 {
        self.get(name).and_then(|v| v.trim().parse().ok()).unwrap_or(f64::NAN)
    }
}

/// `opens`: false when somebody only asks why it was refused; then no new session is begun.
pub async fn make(app: &Arc<App>, q: &Asked, opens: bool) -> Result<Order, Fail> {
    let session = q.get("session");
    if session.is_some_and(|s| !purr_engine::is_session_id(s)) {
        return Err(Fail::bad("bad session id"));
    }
    let cwd = app.settings.expand(q.get("cwd").unwrap_or_default());
    if !cwd.is_dir() {
        return Err(Fail::bad(format!("no such folder: {}", cwd.display())));
    }
    if let Some(no) = fence::scratch_refusal(&cwd) {
        return Err(Fail::new(403, no));
    }
    if session.is_some_and(|s| app.chat.is_busy(s)) {
        app.log.add("lock.refused", session, json!({ "want": "terminal", "writer": { "by": "chat" } }));
        return Err(Fail::conflict(CHAT_RUNS));
    }
    let o = match q.get("pane") {
        Some(pane) => attach(app, q, pane, cwd).await?,
        None => engine(app, q, session, cwd, opens).await?,
    };
    let names =
        json!({ "command": o.label, "cwd": o.cwd, "cols": o.cols, "rows": o.rows, "env": o.env.len(), "ticket": o.ticket.is_some() });
    app.log.add("term.request", session, names);
    Ok(o)
}

// a herdr pane: herdr's own program draws it (its socket gives a pane's text, not a terminal to sit at)
async fn attach(app: &App, q: &Asked, pane: &str, cwd: PathBuf) -> Result<Order, Fail> {
    if !panes::is_pane(pane) {
        return Err(Fail::bad("bad pane id"));
    }
    let asked = q.get("hsession");
    if asked.is_some_and(|h| h.starts_with('-') || !h.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))) {
        return Err(Fail::bad("bad herdr session"));
    }
    // also a pane whose program has no session to name yet
    let live = [panes::agents(app, false).await, panes::waiting(app).await].concat();
    let found = live.iter().find(|a| a.pane == pane && asked.is_none_or(|h| h == a.hsession)).map(|a| a.hsession.as_str());
    // a pane that is not in the list (yet): the session that was asked for, never the same number in another one
    let hs = found.or(asked).unwrap_or_default();
    let mut argv = vec!["herdr".to_string()];
    if !hs.is_empty() && hs != "default" {
        argv.extend(["--session".into(), hs.into()]);
    }
    argv.extend(["agent", "attach", pane].map(String::from));
    if q.get("takeover").is_some() {
        argv.push("--takeover".into());
    }
    let label = argv.join(" ");
    // on the PATH, or where herdr's installer puts it
    if app.settings.real_engines
        && let Some(p) = herdr_sdk::Home::program()
    {
        argv[0] = p.to_string_lossy().into_owned();
    }
    let mut env = env::clean(app);
    // herdr's program finds its server by these
    let theirs = |k: &str| std::env::var(k).ok();
    env.extend(herdr_env(theirs, panes::herdr_home(app).dir()));
    let (cols, rows) = size(q.number("cols"), q.number("rows"));
    let key = format!("herdr:{pane}");
    let lane = format!("herdr:{hs}:{pane}");
    Ok(Order { key, lane, session: None, cwd, label, argv, env, ticket: None, pass: None, cols, rows, full_screen: true })
}

/// What `herdr agent attach` takes over from this server's environment. A socket inside herdr's folder is the one of the
/// pane this server was started in: the program would attach there, where the same pane id can be another agent. Only a
/// socket from outside (one mounted into a container) stands for the unnamed session, as `herdr_sdk::Home` reads it.
fn herdr_env(var: impl Fn(&str) -> Option<String>, dir: &Path) -> Vec<(String, String)> {
    ["HERDR_SOCKET_PATH", "HERDR_BIN_PATH"]
        .iter()
        .filter_map(|k| Some((k.to_string(), var(k)?)))
        .filter(|(k, v)| k != "HERDR_SOCKET_PATH" || !Path::new(v).starts_with(dir))
        .collect()
}

async fn engine(app: &Arc<App>, q: &Asked, session: Option<&str>, cwd: PathBuf, opens: bool) -> Result<Order, Fail> {
    if let Some(s) = session
        && let Some(w) = writer::of(app, s).await
        && w.by == "herdr"
    {
        let at = w.pane.clone().unwrap_or_default();
        return Err(Fail::conflict(in_a_pane(&at)).with("writer", json!(w)));
    }
    let given = args::parse(q.get("args").unwrap_or_default()).map_err(Fail::bad)?;
    let bot = q.get("workspace").zip(q.get("bot")).and_then(|(w, b)| store::bot(app, w, b));
    let was = match session {
        Some(s) => index::get(app, s).await,
        None => None,
    };
    let cwd = was.as_ref().map(|k| PathBuf::from(&k.cwd)).filter(|d| d.is_dir()).unwrap_or(cwd);
    if let Some(no) = fence::scratch_refusal(&cwd) {
        return Err(Fail::new(403, no));
    }
    let known = was.is_some();
    // the engine: the session's own, the page's choice, the bot's, the folder's, Settings'
    let name = was
        .map(|k| k.engine.clone())
        .filter(|e| !e.is_empty())
        .or_else(|| q.get("engine").map(String::from))
        .or_else(|| bot.as_ref().and_then(|b| b.engine.clone()))
        .or_else(|| prefs::read(app).engine.and_then(|e| e.get(cwd.to_string_lossy().as_ref()).cloned()))
        .unwrap_or_else(|| engines::default_id(app));
    let auth = Auth::parse(q.get("auth"));
    let e = engines::pick_for(app, &name, &auth).await?;
    // both programs would start another, empty talk without a word, under the name of this one
    if let Some(s) = session
        && tokio::time::timeout(app.settings.limit(HISTORY), e.history(s)).await.ok().flatten().is_none_or(|h| h.is_empty())
    {
        return Err(if known {
            Fail::conflict(format!("{} has nothing of this session yet: write to it here first", e.label()))
        } else {
            Fail::not_found(format!("no such session: {s} ({} does not have it)", e.label()))
        });
    }
    // Claude's model names (opus) mean nothing to these engines: theirs are provider/id
    let model = q.get("model").or(bot.as_ref().and_then(|b| b.model.as_deref())).filter(|m| m.contains('/'));
    // the folder's variables and the credentials that were chosen, as a chat turn gets them
    let turn = env::for_turn(app, &cwd, &auth).await?;
    engines::has_a_key(app, &name, turn.key.as_ref()).await?;
    let model = if given.model { None } else { model.or(turn.model.as_deref()) };
    services::in_a_terminal(app, e.as_ref(), model)?;
    let lane = session.map(String::from).unwrap_or_else(|| format!("new:{}:{}", e.id(), cwd.display()));
    // a new session gets its id from us: from its first moment it is known who writes it. An engine that cannot do that names
    // it itself, and so does one that runs already in this lane
    let new = (session.is_none() && opens && !app.terminals.has_lane(&lane)).then(purr_engine::new_session_id);
    let begun = match &new {
        Some(id) => match e.terminal_on_new(&cwd, id, model).await {
            Ok(run) => Some(run),
            Err(EngineError::Unsupported(_)) => None,
            Err(no) => return Err(Fail::conflict(no.to_string())),
        },
        None => None,
    };
    let its = session.map(String::from).or(new.filter(|_| begun.is_some()));
    let Some(run) = begun.or_else(|| e.terminal(&cwd, session, model)) else {
        return Err(Fail::conflict(format!("{} has no terminal of its own: this session continues in chat only", e.label())));
    };
    if let Some(id) = its.as_deref().filter(|_| session.is_none()) {
        begun_here(app, id, &cwd, q.get("workspace"), bot.as_ref()).await;
    }
    let mut env = turn.whole(app);
    env.extend(run.env);
    // for the folder's or the provider's key, else the server's
    let ticket = tickets::for_terminal(app, e.id(), turn.key.as_ref());
    env.extend(ticket.iter().map(|t| (GLM_KEY.to_string(), t.token().to_string())));
    // its commands find the hub, as this session's member, for as long as the program runs
    let member = q.get("workspace").zip(bot.as_ref());
    let whose = || pass::bearer_in(app, &cwd.to_string_lossy(), member.map(|m| m.0), member.map(|m| m.1), its.as_deref());
    let pass = pass::issue(app, pass::Kind::Terminal, whose);
    if let Some(p) = &pass {
        env.extend([(pass::VAR.to_string(), p.token().to_string()), ("PURRBOT_URL".into(), app.own_url())]);
        env.extend(its.as_ref().map(|s| ("PURRBOT_SESSION".to_string(), s.clone())));
    }
    let mut argv = run.argv;
    let program = argv.first().map(|p| p.rsplit('/').next().unwrap_or(p).to_string()).unwrap_or_default();
    let mode = Mode::of(&prefs::permission_of(app, &cwd.to_string_lossy()));
    argv.extend(ask_args(e.id(), mode, &given.argv));
    let label = [&[program], &argv[1.min(argv.len())..], &given.argv].concat().join(" ");
    argv.extend(given.argv);
    if let Some(soul) = bot.and_then(|b| b.soul).filter(|_| session.is_none()) {
        argv.extend(soul_args(e.id(), &soul));
    }
    let (cols, rows) = size(q.number("cols"), q.number("rows"));
    let key = session.map(String::from).unwrap_or_else(|| format!("new:{}", cwd.display()));
    Ok(Order { key, lane, session: its, cwd, argv, env, ticket, pass, label, cols, rows, full_screen: false })
}

/// What a chat turn notes of a new talk, for one begun in a terminal (#59): a person's own, and the member's whose bot or
/// folder it is, so that the History lists it under "Yours".
async fn begun_here(app: &Arc<App>, id: &str, cwd: &Path, workspace: Option<&str>, bot: Option<&WsBot>) {
    let tag = match workspace.zip(bot) {
        Some((w, b)) => Some(store::session_tag(w, &b.id)),
        None => store::lives_in(app, &cwd.to_string_lossy(), workspace).map(|m| store::session_tag(&m.workspace, &m.bot.id)),
    };
    let (at, sid) = (app.clone(), id.to_string());
    let noted = tokio::task::spawn_blocking(move || {
        origin::note(&at, &sid, true, Some("terminal"), None);
        tag.map_or(Ok(()), |tag| names::file_new(&at, &sid, &tag))
    });
    if let Ok(Err(e)) = noted.await {
        app.log.add("term.tag-failed", Some(id), json!(e.to_string()));
    }
}

/// The folder's permission as the program's own flag; one the person typed counts more.
fn ask_args(engine: &str, mode: Mode, given: &[String]) -> Vec<String> {
    const ALL: [&str; 3] = ["--accept-all", "--dangerously-skip-permissions", "--auto-approve"];
    let said = live::says_permission(given) || given.iter().any(|g| ALL.contains(&g.as_str()));
    if said { vec![] } else { live::permission(engine, mode).iter().map(|a| a.to_string()).collect() }
}

/// Who a team's bot is, for a new session: behind the program's own instructions, not in their place.
fn soul_args(engine: &str, soul: &str) -> Vec<String> {
    match engine {
        "omp" => vec!["--append-system-prompt".into(), soul.into()],
        // thClaws can only be given a whole prompt: its own, with the soul behind it
        "thclaws" => vec!["--system-prompt".into(), format!("{}\n\n{soul}", thclaws_sdk::thclaws_core::prompts::defaults::SYSTEM)],
        _ => vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_socket_of_the_pane_it_was_started_in_is_not_handed_to_attach() {
        let dir = Path::new("/home/x/.config/herdr");
        let with = |socket: &str| {
            let socket = socket.to_string();
            let vars = herdr_env(move |k| Some(if k == "HERDR_SOCKET_PATH" { socket.clone() } else { "/bin/herdr".into() }), dir);
            vars.into_iter().map(|(k, _)| k).collect::<Vec<_>>()
        };
        assert_eq!(with("/home/x/.config/herdr/sessions/work/herdr.sock"), ["HERDR_BIN_PATH"]);
        // one that was mounted into a container
        assert_eq!(with("/run/herdr.sock"), ["HERDR_SOCKET_PATH", "HERDR_BIN_PATH"]);
    }

    #[test]
    fn the_query_as_the_page_writes_it() {
        let q = Asked::read("cwd=%2Fhome%2Fa+b&cols=abc&rows=40&session=&pane=w1%3Ap2&pane=w9%3Ap9");
        assert_eq!((q.get("cwd"), q.get("session"), q.get("pane")), (Some("/home/a b"), None, Some("w1:p2")));
        assert_eq!(size(q.number("cols"), q.number("rows")), (100, 40));
    }

    #[test]
    fn the_program_asks_as_the_folder_says() {
        assert_eq!(ask_args("thclaws", Mode::Ask, &[]), ["--permission-mode", "ask"]);
        assert_eq!(ask_args("thclaws", Mode::SkipAll, &[]), ["--permission-mode", "auto"]);
        assert_eq!(ask_args("omp", Mode::AcceptEdits, &[]), ["--approval-mode", "write"]);
        assert!(ask_args("thclaws", Mode::Ask, &["--accept-all".into()]).is_empty());
    }

    #[test]
    fn a_soul_stands_behind_the_programs_own_words() {
        let a = soul_args("thclaws", "You are Mali.");
        assert!(a[0] == "--system-prompt" && a[1].starts_with("You are {product}") && a[1].ends_with("You are Mali."), "{a:?}");
        assert_eq!(soul_args("omp", "You are Mali."), ["--append-system-prompt", "You are Mali."]);
    }

    #[tokio::test]
    async fn a_pane_is_attached_in_the_session_that_was_asked_for() {
        let (app, d) = App::for_test();
        let ask = |rest: &str| Asked::read(&format!("cwd={}&{rest}", d.path().display()));
        let o = make(&app, &ask("pane=w1:p2&hsession=team&takeover=1"), true).await.ok().unwrap();
        assert_eq!(o.argv, ["herdr", "--session", "team", "agent", "attach", "w1:p2", "--takeover"]);
        assert!(!o.env.contains_key(GLM_KEY) && o.ticket.is_none() && o.key == "herdr:w1:p2" && o.full_screen);
        assert_eq!(make(&app, &ask("pane=w1:p2"), true).await.ok().unwrap().label, "herdr agent attach w1:p2");
        for (rest, no) in [("pane=w1:p2;ls", "bad pane id"), ("pane=w1:p2&hsession=--help", "bad herdr session")] {
            assert_eq!(make(&app, &ask(rest), true).await.err().unwrap().message, no);
        }
    }

    /// A session is opened in a terminal only when its engine has it. One that never says is given up after `HISTORY`,
    /// stretched by `Settings::limit` (8 times here).
    #[tokio::test(start_paused = true)]
    async fn an_engine_that_never_gives_a_history_is_not_waited_for_without_end() {
        let (app, d) = App::for_test();
        let mute = crate::engines::mute::Mute::new("mute");
        let asked = mute.asked.clone();
        app.engines.add(std::sync::Arc::new(mute));
        let id = purr_engine::new_session_id();
        let q = Asked::read(&format!("cwd={}&engine=mute&session={id}", d.path().display()));
        let said = tokio::time::timeout(std::time::Duration::from_secs(3600), make(&app, &q, true)).await;
        let said = said.expect("it waits for ever").err().map(|f| f.message);
        let waited = asked.lock().unwrap().expect("its history was asked for").elapsed();
        assert_eq!(said, Some(format!("no such session: {id} (Mute does not have it)")));
        assert!((std::time::Duration::from_secs(80)..std::time::Duration::from_secs(90)).contains(&waited), "{waited:?}");
    }
}
