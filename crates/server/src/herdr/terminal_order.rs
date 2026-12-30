//! What a terminal runs (GET /api/term's query): the engine of a session on that session, a new session in a folder on
//! the chosen engine, or a herdr pane attached.
//!
//! **The model key.** thClaws and omp are programs of their own here and call the model themselves, so each needs the key.
//! It goes into that one process' environment (`ZAI_API_KEY`), read from the key file when the terminal starts. The other
//! ways were worse: both programs' own stores (`~/.config/thclaws/.env`, omp's `agent.db`) would leave it on the disk,
//! where it outlives the terminal and a key that was changed, and a command line can be read by every process. What stays
//! true: the commands these programs run inherit their environment, so whoever sits at the terminal can read the key. That
//! is an admin, who can read the key file as well. It is in no answer, no log and no audit line, and herdr never gets it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use purr_engine::Mode;
use serde_json::{Value, json};

use super::terminals::{Order, size};
use super::{args, panes};
use crate::App;
use crate::engines;
use crate::http::Fail;
use crate::sessions::{home, writer};
use crate::workspaces::{config, prefs, store};

pub const CHAT_RUNS: &str = "a chat turn is running on this session; open the terminal when it ends";
/// The variable both programs read Z.ai's key from.
const KEY: &str = "ZAI_API_KEY";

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

pub async fn make(app: &Arc<App>, q: &Asked) -> Result<Order, Fail> {
    let session = q.get("session");
    if session.is_some_and(|s| !purr_engine::is_session_id(s)) {
        return Err(Fail::bad("bad session id"));
    }
    let cwd = app.settings.expand(q.get("cwd").unwrap_or_default());
    if !cwd.is_dir() {
        return Err(Fail::bad(format!("no such folder: {}", cwd.display())));
    }
    if let Some(no) = scratch_refusal(&cwd) {
        return Err(Fail::new(403, no));
    }
    if session.is_some_and(|s| app.chat.is_busy(s)) {
        app.log.add("lock.refused", session, json!({ "want": "terminal", "writer": { "by": "chat" } }));
        return Err(Fail::conflict(CHAT_RUNS));
    }
    let o = match q.get("pane") {
        Some(pane) => attach(app, q, pane, cwd).await?,
        None => engine(app, q, session, cwd).await?,
    };
    let names = json!({ "command": o.label, "cwd": o.cwd, "cols": o.cols, "rows": o.rows, "env": o.env.len(), "modelKey": o.env.contains_key(KEY) });
    app.log.add("term.request", session, names);
    Ok(o)
}

/// One writer: what an engine keeps warm for this session lets go of it.
pub async fn let_go(app: &App, o: &Order) {
    if let Some(s) = &o.session {
        for e in app.engines.list() {
            e.release(s).await;
        }
    }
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
    let mut env = base_env();
    // herdr's program finds its server by these
    env.extend(["HERDR_SOCKET_PATH", "HERDR_BIN_PATH"].iter().filter_map(|k| Some((k.to_string(), std::env::var(k).ok()?))));
    let (cols, rows) = size(q.number("cols"), q.number("rows"));
    let key = format!("herdr:{pane}");
    let lane = format!("herdr:{hs}:{pane}");
    Ok(Order { key, lane, session: None, cwd, label, argv, env, cols, rows, full_screen: true })
}

async fn engine(app: &Arc<App>, q: &Asked, session: Option<&str>, cwd: PathBuf) -> Result<Order, Fail> {
    if let Some(s) = session
        && let Some(w) = writer::of(app, s).await
        && w.by == "herdr"
    {
        let at = w.pane.clone().unwrap_or_default();
        return Err(Fail::conflict(format!("this session is live in herdr pane {at}: open that pane, or put it to sleep first"))
            .with("writer", json!(w)));
    }
    let given = args::parse(q.get("args").unwrap_or_default()).map_err(Fail::bad)?;
    let bot = q.get("workspace").zip(q.get("bot")).and_then(|(w, b)| store::bot(app, w, b));
    let was = match session {
        Some(s) => {
            let (a, s) = (app.clone(), s.to_string());
            tokio::task::spawn_blocking(move || kept_by(&a, &s)).await.map_err(anyhow::Error::from)?
        }
        None => None,
    };
    let cwd = was.as_ref().map(|k| k.1.clone()).filter(|d| d.is_dir()).unwrap_or(cwd);
    if let Some(no) = scratch_refusal(&cwd) {
        return Err(Fail::new(403, no));
    }
    // the engine: the session's own, the page's choice, the bot's, the folder's, Settings'
    let name = was
        .map(|k| k.0)
        .or_else(|| q.get("engine").map(String::from))
        .or_else(|| bot.as_ref().and_then(|b| b.engine.clone()))
        .or_else(|| prefs::read(app).engine.and_then(|e| e.get(cwd.to_string_lossy().as_ref()).cloned()))
        .unwrap_or_else(|| engines::default_id(app));
    let e = engines::pick(app, &name).await?;
    // Claude's model names (opus) mean nothing to these engines: theirs are provider/id
    let model = q.get("model").or(bot.as_ref().and_then(|b| b.model.as_deref())).filter(|m| m.contains('/'));
    let model = if given.model { None } else { model };
    let Some(run) = e.terminal(&cwd, session, model) else {
        return Err(Fail::conflict(format!("{} has no terminal of its own: this session continues in chat only", e.label())));
    };
    let mut env = base_env();
    if q.get("auth") == Some("folder") {
        env.extend(folder_env(app, &cwd).await);
    }
    env.extend(run.env);
    // the key file; or the server's own variable, where a person started it with one
    if is_ours(e.id())
        && let Some(k) = app.glm_key().map(|k| k.expose().to_string()).or_else(|| std::env::var(KEY).ok())
    {
        env.insert(KEY.into(), k);
    }
    let mut argv = run.argv;
    let program = argv.first().map(|p| p.rsplit('/').next().unwrap_or(p).to_string()).unwrap_or_default();
    let perm = prefs::read(app).perm.and_then(|p| p.get(cwd.to_string_lossy().as_ref()).cloned());
    let mode = Mode::of(perm.or_else(|| config::read(app).default_permission).as_deref().unwrap_or_default());
    argv.extend(ask_args(e.id(), mode, &given.argv));
    let label = [&[program], &argv[1.min(argv.len())..], &given.argv].concat().join(" ");
    argv.extend(given.argv);
    if let Some(soul) = bot.and_then(|b| b.soul).filter(|_| session.is_none()) {
        argv.extend(soul_args(e.id(), soul));
    }
    let (cols, rows) = size(q.number("cols"), q.number("rows"));
    let key = session.map(String::from).unwrap_or_else(|| format!("new:{}", cwd.display()));
    let lane = session.map(String::from).unwrap_or_else(|| format!("new:{}:{}", e.id(), cwd.display()));
    Ok(Order { key, lane, session: session.map(String::from), cwd, argv, env, label, cols, rows, full_screen: false })
}

/// The two engines that call Z.ai with our key. A plugin's program never gets it.
fn is_ours(engine: &str) -> bool {
    ["thclaws", "omp"].contains(&engine)
}

/// The folder's permission as the program's own flag. Said each time: without it thClaws (and omp) run every command
/// without a question, where the page says "Ask me". A flag the person typed counts more.
fn ask_args(engine: &str, mode: Mode, given: &[String]) -> Vec<String> {
    let (flag, all, value) = match (engine, mode) {
        ("thclaws", Mode::SkipAll) => ("--permission-mode", "--accept-all", "auto"),
        ("thclaws", _) => ("--permission-mode", "--accept-all", "ask"),
        ("omp", Mode::SkipAll) => ("--approval-mode", "--auto-approve", "yolo"),
        ("omp", Mode::AcceptEdits) => ("--approval-mode", "--auto-approve", "write"),
        ("omp", _) => ("--approval-mode", "--auto-approve", "always-ask"),
        _ => return vec![],
    };
    if given.iter().any(|g| g == flag || g == all) { vec![] } else { vec![flag.into(), value.into()] }
}

fn soul_args(engine: &str, soul: String) -> Vec<String> {
    match engine {
        "omp" => vec!["--append-system-prompt".into(), soul],
        _ => vec![],
    }
}

/// Which engine a session belongs to, and its folder: the first line of its transcript in `~/.purrbot/projects`.
fn kept_by(app: &App, session: &str) -> Option<(String, PathBuf)> {
    use std::io::{BufRead, Read};
    let name = format!("{session}.jsonl");
    std::fs::read_dir(app.settings.transcripts.join("projects")).ok()?.flatten().find_map(|d| {
        let f = std::fs::File::open(d.path().join(&name)).ok()?;
        let mut line = String::new();
        std::io::BufReader::new(f.take(64 * 1024)).read_line(&mut line).ok()?;
        let v: Value = serde_json::from_str(&line).ok()?;
        (v["type"] == "engine-session").then_some(())?;
        Some((v["engine"].as_str()?.into(), v["cwd"].as_str()?.into()))
    })
}

/// A person's own chat folder is theirs to write: whatever lies there would steer a program that runs unfenced in it.
fn scratch_refusal(dir: &Path) -> Option<String> {
    [dir.to_path_buf(), home::real(dir)].iter().find_map(|d| {
        let mut parts = d.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).skip_while(|c| c != ".purrbot-users");
        parts.next()?;
        let who = parts.next().unwrap_or_else(|| "a person".into());
        Some(format!("this is {who}'s chat folder: it runs only fenced, as their chat does. Continue it in the chat (fenced like theirs), not in herdr or a terminal."))
    })
}

/// This server's environment without what ties a program to the terminal the server was started from, and without the
/// way to the model key.
fn base_env() -> BTreeMap<String, String> {
    const DROP: [&str; 9] =
        ["HERDR_", "TMUX", "DIRENV_", "CLAUDECODE", "CLAUDE_CODE_", "CLAUDE_PLUGIN_", "CODEX_COMPANION_", "PURRCLAWS_GLM_KEY", KEY];
    std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .filter(|(k, _)| !DROP.iter().any(|d| k.starts_with(d)))
        .collect()
}

#[derive(serde::Deserialize)]
struct Direnv(BTreeMap<String, Option<String>>);

/// What the folder's `.envrc` sets (a turn "with the folder's credentials"). direnv is a program with a shell behind it:
/// there is no library that reads an `.envrc`. One that is not allowed, or fails, gives nothing.
async fn folder_env(app: &App, cwd: &Path) -> BTreeMap<String, String> {
    let ask = tokio::process::Command::new("direnv")
        .args(["export", "json"])
        .current_dir(cwd)
        .env_clear()
        .envs(base_env())
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    let said = match tokio::time::timeout(Duration::from_secs(10), ask).await {
        Ok(Ok(o)) => serde_json::from_slice::<Direnv>(&o.stdout).ok(),
        _ => None,
    };
    let vars: BTreeMap<_, _> = said
        .map(|d| d.0.into_iter().filter(|(k, _)| !k.starts_with("DIRENV_")).filter_map(|(k, v)| Some((k, v?))).collect())
        .unwrap_or_default();
    app.log.add("term.envrc", None, json!({ "cwd": cwd, "names": vars.keys().collect::<Vec<_>>() }));
    vars
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_query_as_the_page_writes_it() {
        let q = Asked::read("cwd=%2Fhome%2Fa+b&cols=abc&rows=40&session=&pane=w1%3Ap2&pane=w9%3Ap9");
        assert_eq!((q.get("cwd"), q.get("session"), q.get("pane")), (Some("/home/a b"), None, Some("w1:p2")));
        assert_eq!(size(q.number("cols"), q.number("rows")), (100, 40));
    }

    #[test]
    fn a_persons_chat_folder_opens_no_terminal() {
        assert!(scratch_refusal(Path::new("/srv/mali/.purrbot-users/ann-1f/x")).unwrap().starts_with("this is ann-1f's chat folder"));
        assert!(scratch_refusal(Path::new("/srv/mali/.purrbot-users")).unwrap().starts_with("this is a person's"));
        assert!(scratch_refusal(Path::new("/srv/mali")).is_none());
    }

    #[test]
    fn the_program_asks_as_the_folder_says() {
        assert_eq!(ask_args("thclaws", Mode::Ask, &[]), ["--permission-mode", "ask"]);
        assert_eq!(ask_args("thclaws", Mode::SkipAll, &[]), ["--permission-mode", "auto"]);
        assert_eq!(ask_args("omp", Mode::AcceptEdits, &[]), ["--approval-mode", "write"]);
        assert!(ask_args("thclaws", Mode::Ask, &["--accept-all".into()]).is_empty());
    }

    #[tokio::test]
    async fn a_pane_is_attached_in_the_session_that_was_asked_for() {
        let (app, d) = App::for_test();
        let ask = |rest: &str| Asked::read(&format!("cwd={}&{rest}", d.path().display()));
        let o = make(&app, &ask("pane=w1:p2&hsession=team&takeover=1")).await.ok().unwrap();
        assert_eq!(o.argv, ["herdr", "--session", "team", "agent", "attach", "w1:p2", "--takeover"]);
        assert!(!o.env.contains_key(KEY) && o.key == "herdr:w1:p2" && o.full_screen);
        assert_eq!(make(&app, &ask("pane=w1:p2")).await.ok().unwrap().label, "herdr agent attach w1:p2");
        for (rest, no) in [("pane=w1:p2;ls", "bad pane id"), ("pane=w1:p2&hsession=--help", "bad herdr session")] {
            assert_eq!(make(&app, &ask(rest)).await.err().unwrap().message, no);
        }
    }
}
