//! What a turn and the programs this server starts get to know: the folder's `.envrc` (through direnv), and which GLM key
//! the turn runs on. Values are read when they are needed and never leave the server: a model key is held apart
//! ([`Key`], [`Secret`]), it is in no variable a command of the model could print, in no answer and in no log.
//!
//! thClaws and omp answer on GLM (Z.ai), so three sources count: this server's key (the file compose mounts), a folder's
//! own `ZAI_API_KEY` in its `.envrc`, and a provider from Settings whose door is Z.ai's (its key is in `pass`). A Claude
//! login (`token:<name>`, `CLAUDE_CODE_OAUTH_TOKEN`) opens nothing here.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Mutex;
use std::time::Duration;

use purr_engine::{Engine, Key, Turn};
use serde::Serialize;
use serde_json::{Map, Value, json};
use tokio::io::{AsyncRead, AsyncReadExt};

use super::secret::Secret;
use crate::App;
use crate::http::Fail;
use crate::workspaces::{config, prefs};

pub type Vars = BTreeMap<String, String>;

/// The variable thClaws and omp know the GLM key by.
pub const GLM_KEY: &str = "ZAI_API_KEY";
const GLM_HOST: &str = "api.z.ai";
/// direnv may build a whole shell (nix, a virtual environment); after this a turn goes on without it
const DIRENV_WAIT: Duration = Duration::from_secs(20);
/// long enough for a person to type the passphrase of their key
const PASS_WAIT: Duration = Duration::from_secs(30);

/// This process's variables. Tests put others over them (a PATH with stand-ins for direnv and pass).
#[derive(Default)]
pub struct Env {
    over: Mutex<Vars>,
}

impl Env {
    /// A variable of this server, trimmed; `None` when it is empty.
    pub fn var(&self, name: &str) -> Option<String> {
        let over = self.over.lock().unwrap_or_else(|p| p.into_inner()).get(name).cloned();
        over.or_else(|| std::env::var(name).ok()).map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
    }
    pub fn set(&self, name: &str, value: &str) {
        self.over.lock().unwrap_or_else(|p| p.into_inner()).insert(name.into(), value.into());
    }
    fn all(&self) -> Vars {
        // vars_os: one variable that is not text must not stop the server
        let mut v: Vars = std::env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?))).collect();
        v.extend(self.over.lock().unwrap_or_else(|p| p.into_inner()).clone());
        v
    }
}

/// Variables that tie a process to the terminal this server was started from: a child that inherits them reports itself
/// as that pane (herdr), or as a child of that session.
fn of_a_terminal(name: &str) -> bool {
    const STARTS: [&str; 8] = [
        "HERDR_",
        "TMUX",
        "DIRENV_",
        "CLAUDE_PLUGIN_",
        "CODEX_COMPANION_",
        "CLAUDE_CODE_CHILD_",
        "CLAUDE_CODE_MESSAGING_",
        "CLAUDE_CODE_SESSION_",
    ];
    const NAMES: [&str; 4] = ["CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_EXECPATH", "CLAUDE_CODE_FORCE_SESSION_PERSISTENCE"];
    STARTS.iter().any(|s| name.starts_with(s)) || NAMES.contains(&name)
}

/// A model service's key or login, by the names thClaws and omp read them from the environment.
pub fn is_model_key(name: &str) -> bool {
    const NAMES: [&str; 8] = [
        "ANTHROPIC_AUTH_TOKEN",
        "ANTHROPIC_OAUTH_TOKEN",
        "CLAUDE_CODE_OAUTH_TOKEN",
        "COPILOT_GITHUB_TOKEN",
        "HF_TOKEN",
        "AWS_BEARER_TOKEN_BEDROCK",
        "THCLAWS_API_TOKEN",
        "GLM_API_KEY",
    ];
    const SERVICES: [&str; 31] = [
        "ZAI",
        "Z_AI",
        "ZHIPU",
        "ZHIPUAI",
        "ANTHROPIC",
        "OPENAI",
        "OPENAI_COMPAT",
        "GEMINI",
        "GOOGLE",
        "OPENROUTER",
        "DEEPSEEK",
        "DASHSCOPE",
        "QWENCLOUD",
        "MOONSHOT",
        "KIMI",
        "MINIMAX",
        "XAI",
        "GROQ",
        "MISTRAL",
        "CEREBRAS",
        "NVIDIA",
        "LITELLM",
        "OLLAMA_CLOUD",
        "OPENCODE",
        "OPENCODE_GO",
        "REQUESTY",
        "TOKENROUTER",
        "META",
        "THAILLM",
        "AZURE_AI_FOUNDRY",
        "AZURE_OPENAI",
    ];
    NAMES.contains(&name)
        || name.strip_suffix("_API_KEY").is_some_and(|s| SERVICES.contains(&s) || s.starts_with("THCLAWS_") || s.starts_with("AISERVER"))
}

/// The variables of a program this server starts: its own, without the ones that belong to a terminal.
pub fn base(app: &App) -> Vars {
    let mut v = app.env.all();
    v.retain(|k, _| !of_a_terminal(k));
    v.insert("HOME".into(), app.settings.home.to_string_lossy().into_owned());
    v
}

/// As [`base`], without any model key: for a program that has no business with one.
pub fn clean(app: &App) -> Vars {
    let mut v = base(app);
    v.retain(|k, _| !is_model_key(k));
    v
}

/// Where a program is, by its name on the PATH of these variables; `None`: it is not installed.
pub fn which(name: &str, vars: &Vars) -> Option<PathBuf> {
    std::env::split_paths(vars.get("PATH")?).map(|d| d.join(name)).find(|p| is_program(p))
}
fn is_program(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// What is kept of a program's output; the rest is read and thrown away.
const KEEP_OUT: usize = 4 * 1024 * 1024;
/// How long to read on after the program ended: one it left running may hold the pipe open.
const LAST_WORDS: Duration = Duration::from_millis(300);

enum Ran {
    Done {
        ok: bool,
        out: String,
        err: String,
    },
    Missing,
    /// it is there and could not be started
    Failed(std::io::Error),
    TooLong,
}

/// A program and what it started, as one process group: all of it is stopped when nobody waits for it any more.
struct Group(Option<rustix::process::Pid>);
impl Drop for Group {
    fn drop(&mut self) {
        if let Some(leader) = self.0 {
            let _ = rustix::process::kill_process_group(leader, rustix::process::Signal::KILL);
        }
    }
}

async fn take(from: Option<impl AsyncRead + Unpin>, into: &mut Vec<u8>) {
    let Some(mut from) = from else { return };
    let mut b = vec![0; 16 * 1024];
    while let Ok(n @ 1..) = from.read(&mut b).await {
        into.extend_from_slice(&b[..n.min(KEEP_OUT - into.len())]);
    }
}

// direnv and pass are programs and have no library: started here, with a time limit, and stopped when it is over
async fn run(argv: &[&str], cwd: Option<&Path>, env: &Vars, wait: Duration) -> Ran {
    let mut c = tokio::process::Command::new(argv[0]);
    c.args(&argv[1..]).env_clear().envs(env).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    c.process_group(0).kill_on_drop(true);
    if let Some(d) = cwd {
        c.current_dir(d);
    }
    let mut child = match c.spawn() {
        Ok(p) => p,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ran::Missing,
        Err(e) => return Ran::Failed(e),
    };
    let mut group = Group(child.id().and_then(|id| rustix::process::Pid::from_raw(id as i32)));
    let _watched = purr_guard::watch(child.id());
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let done = async {
        let mut read = std::pin::pin!(async { tokio::join!(take(stdout, &mut out), take(stderr, &mut err)) });
        tokio::select! {
            _ = &mut read => child.wait().await,
            end = child.wait() => {
                let _ = tokio::time::timeout(LAST_WORDS, read).await;
                end
            }
        }
    };
    match tokio::time::timeout(wait, done).await {
        Err(_) => Ran::TooLong,
        Ok(Err(e)) => Ran::Failed(e),
        Ok(Ok(end)) => {
            // it ended by itself: what it left running on purpose (an agent for ssh keys) may stay
            group.0 = None;
            let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
            Ran::Done { ok: end.success(), out: text(&out), err: text(&err) }
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FolderStatus {
    /// no `.envrc`, or no direnv
    #[default]
    None,
    Allowed,
    /// nobody ran `direnv allow` for it (or it changed since)
    Blocked,
    Error,
}

/// What a folder's `.envrc` changes.
#[derive(Default)]
struct Folder {
    status: FolderStatus,
    /// `None` is a variable it takes away
    vars: Vec<(String, Option<String>)>,
    message: Option<String>,
}

impl Folder {
    fn failed(message: impl Into<String>) -> Self {
        Self { status: FolderStatus::Error, message: Some(message.into()), ..Default::default() }
    }
    fn glm_key(&self) -> Option<&str> {
        let (_, v) = self.vars.iter().find(|(k, _)| k == GLM_KEY)?;
        v.as_deref().map(str::trim).filter(|v| !v.is_empty())
    }
}

/// `.envrc` of this folder or of one above it, as direnv looks for it (`.env` counts when its config says so).
fn has_envrc(cwd: &Path) -> bool {
    // the real path, as direnv takes it: a link can lead into a folder that has one
    let Ok(cwd) = cwd.canonicalize() else { return false };
    cwd.ancestors().any(|d| d.join(".envrc").is_file() || d.join(".env").is_file())
}

async fn folder(app: &App, cwd: &Path) -> Folder {
    let dir = cwd.to_path_buf();
    // most folders have none: no program is started for them
    if !tokio::task::spawn_blocking(move || dir.is_dir() && has_envrc(&dir)).await.unwrap_or(false) {
        return Folder::default();
    }
    // direnv tells only what CHANGES against the variables it runs in: without the server's own keys, or a folder that
    // sets the same one would seem to bring none
    let (ok, out, err) = match run(&["direnv", "export", "json"], Some(cwd), &clean(app), DIRENV_WAIT).await {
        Ran::Missing => return Folder::default(),
        Ran::Failed(e) => return Folder::failed(format!("direnv could not be started: {e}")),
        Ran::TooLong => return Folder::failed(format!("direnv did not finish the folder's .envrc in {} s.", DIRENV_WAIT.as_secs())),
        Ran::Done { ok, out, err } => (ok, out, err),
    };
    if !ok && err.contains("is blocked") {
        return Folder {
            status: FolderStatus::Blocked,
            message: Some("The folder's .envrc is not allowed yet (run `direnv allow`).".into()),
            ..Default::default()
        };
    }
    // an .envrc that stops in the middle sets nothing; direnv then prints only notes of its own
    if !ok {
        return Folder::failed("The folder's .envrc failed (run `direnv reload` in it to see why).");
    }
    let loaded = err.contains("loading");
    match serde_json::from_str::<Map<String, Value>>(out.trim()) {
        Ok(vars) => Folder {
            status: FolderStatus::Allowed,
            vars: vars.into_iter().map(|(k, v)| (k, v.as_str().map(String::from))).collect(),
            message: None,
        },
        Err(_) if !out.trim().is_empty() => Folder::failed("direnv returned something that is not JSON."),
        // it ran and changed nothing
        Err(_) => Folder { status: if loaded { FolderStatus::Allowed } else { FolderStatus::None }, ..Default::default() },
    }
}

/// The first line of a `pass` entry, by its full name (a provider's key, a plugin's "pass" setting).
pub async fn read_pass(app: &App, entry: &str) -> Result<Secret, Fail> {
    let named = !entry.is_empty() && !entry.starts_with('-') && entry.bytes().all(|b| b.is_ascii_alphanumeric() || b"_./-".contains(&b));
    let failed = || Fail::bad(format!("could not read \"{entry}\" from pass"));
    if !named {
        return Err(failed());
    }
    match run(&["pass", "show", entry], None, &base(app), PASS_WAIT).await {
        Ran::Done { ok: true, out, .. } => out.lines().next().map(str::trim).filter(|l| !l.is_empty()).map(Secret::new).ok_or_else(failed),
        Ran::Done { .. } => Err(failed()),
        Ran::Failed(e) => Err(Fail::bad(format!("could not read \"{entry}\" from pass: {e}"))),
        Ran::Missing => Err(Fail::bad(format!("could not read \"{entry}\" from pass: pass is not installed here"))),
        Ran::TooLong => Err(Fail::bad(format!("could not read \"{entry}\" from pass: no answer in {} s", PASS_WAIT.as_secs()))),
    }
}

/// Which credentials a turn was told to use.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Auth {
    /// this server's own key
    #[default]
    Server,
    /// what the folder's `.envrc` brings, else the server's
    Folder,
    /// a named Claude login: team files still carry them, no engine here can use one
    Token(String),
    Provider(String),
}

impl Auth {
    /// As the page, the CLI and team files write it; anything else is [`Auth::Server`].
    pub fn parse(s: Option<&str>) -> Self {
        let s = s.unwrap_or_default();
        if s == "folder" {
            return Self::Folder;
        }
        if let Some(n) = s.strip_prefix("token:")
            && (1..=64).contains(&n.len())
            && n.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
        {
            return Self::Token(n.into());
        }
        match s.strip_prefix("provider:") {
            Some(p) if p.len() <= 31 && config::is_engine_name(p) => Self::Provider(p.into()),
            _ => Self::Server,
        }
    }
}

/// What was chosen for this folder, when the turn itself names nothing: the folder's own choice, then Settings'.
pub fn chosen(app: &App, cwd: &str) -> Option<String> {
    prefs::read(app).auth.get(cwd).cloned().or_else(|| config::read(app).default_auth)
}

/// The environment of one turn.
#[derive(Debug, Default)]
pub struct TurnEnv {
    /// for the commands the engine runs, on top of the server's own; no model key in it
    pub vars: Vars,
    /// variables the folder takes away
    pub unset: Vec<String>,
    /// the GLM key of this turn; `None`: the server's
    pub key: Option<Key>,
    /// the model its provider names, when the turn and its bot chose none
    pub model: Option<String>,
    /// other model keys of the `.envrc`, by name: kept out of `vars`
    pub other_keys: BTreeMap<String, Key>,
}

impl TurnEnv {
    /// Put it into the engine's turn. Refused (409) when the turn brings a key and this engine cannot run on it: it would
    /// answer on the server's account without a word.
    pub fn give(self, engine: &dyn Engine, turn: &mut Turn) -> Result<(), Fail> {
        if self.key.is_some() && !engine.takes_key() {
            let name = engine.label();
            return Err(Fail::conflict(format!(
                "{name} runs on this server's own GLM key only: choose Server env as this folder's credentials"
            )));
        }
        turn.env = self.vars;
        turn.key = self.key;
        if turn.model.is_none() {
            turn.model = self.model;
        }
        Ok(())
    }
    /// The whole environment for a program started for this folder (a terminal): the server's own with the folder's
    /// changes. No model key: whoever starts the program decides how it gets [`TurnEnv::key`].
    pub fn whole(&self, app: &App) -> Vars {
        let mut v = clean(app);
        for k in &self.unset {
            v.remove(k);
        }
        v.extend(self.vars.clone());
        v
    }
}

/// Can thClaws and omp run on this provider? Only Z.ai's door takes a GLM key.
fn is_glm_door(p: &config::Provider) -> bool {
    host_of(&p.base_url).is_some_and(|h| h == "z.ai" || h.ends_with(".z.ai"))
}

fn host_of(address: &str) -> Option<String> {
    let u = url::Url::parse(address).ok()?;
    let h = u.host_str()?;
    Some(u.port().map(|p| format!("{h}:{p}")).unwrap_or_else(|| h.into()))
}

/// Everything a turn in this folder gets, with the credentials it was told to use. With `server` the folder's `.envrc` is
/// not read at all, as before.
pub async fn for_turn(app: &App, cwd: &Path, auth: &Auth) -> Result<TurnEnv, Fail> {
    let mut out = TurnEnv::default();
    if *auth == Auth::Server {
        return Ok(out);
    }
    // the provider first: a name that is not there needs no direnv
    let provider = match auth {
        Auth::Provider(id) => {
            let p = config::provider(app, id).ok_or_else(|| Fail::bad(format!("no provider \"{id}\" in Settings → Engines")))?;
            if !is_glm_door(&p) {
                let host = host_of(&p.base_url).unwrap_or_default();
                return Err(Fail::bad(format!(
                    "provider \"{}\" ({host}) cannot run a turn here: thClaws and omp answer on GLM, through Z.ai's own address ({GLM_HOST})",
                    p.name
                )));
            }
            Some(p)
        }
        _ => None,
    };
    let f = folder(app, cwd).await;
    if let Some(m) = &f.message {
        app.log.add("env.folder", None, json!({ "cwd": cwd, "status": f.status, "message": m }));
    }
    out.key = f.glm_key().map(Key::new);
    for (k, v) in f.vars {
        match v {
            _ if of_a_terminal(&k) || k == GLM_KEY => {}
            Some(v) if is_model_key(&k) => drop(out.other_keys.insert(k, Key::new(v))),
            Some(v) => drop(out.vars.insert(k, v)),
            None => out.unset.push(k),
        }
    }
    if let Some(p) = provider {
        out.key = Some(Key::new(read_pass(app, &p.key_ref).await?.expose()));
        let m = p.models.and_then(|m| m.get("default").cloned());
        out.model = m.map(|m| if m.contains('/') { m } else { format!("zai/{m}") });
    }
    // where the key came from, never what it is
    let from = match auth {
        _ if out.key.is_none() => "server".to_string(),
        Auth::Provider(id) => format!("provider {id}"),
        _ => "folder".into(),
    };
    app.log.add(
        "env.turn",
        None,
        json!({ "cwd": cwd, "key": from, "vars": out.vars.len(), "keptApart": out.other_keys.keys().collect::<Vec<_>>() }),
    );
    Ok(out)
}

/// The variables of a turn alone, for a caller that has no use for the key. A turn itself takes [`for_turn`]: only that
/// one says when it must run on another key than the server's.
pub async fn turn_env(app: &App, cwd: &Path, auth: &Auth) -> Result<Vars, Fail> {
    Ok(for_turn(app, cwd, auth).await?.vars)
}

/// The host this server's own turns go to; `None` when it has no key.
pub fn gateway(app: &App) -> Option<String> {
    app.glm_key().map(|_| glm_host(app))
}

/// Where thClaws asks for GLM: Z.ai, unless `ZAI_BASE_URL` names another address.
pub fn glm_host(app: &App) -> String {
    app.settings.zai_base_url.as_deref().and_then(host_of).unwrap_or_else(|| GLM_HOST.into())
}

/// Where a turn on this engine asks for GLM. omp does not read `ZAI_BASE_URL`: it asks Z.ai, unless
/// `PURRCLAWS_OMP_BASE_URL` names another address.
pub fn glm_host_of(app: &App, engine: &str) -> String {
    match engine {
        "thclaws" => glm_host(app),
        "omp" => app.settings.omp_base_url.as_deref().and_then(host_of).unwrap_or_else(|| GLM_HOST.into()),
        _ => GLM_HOST.into(),
    }
}

/// GET /api/auth: what a turn in this folder can run on. Names and hosts, never a value. Only what an engine here can
/// really use is offered, so `tokens` (Claude logins) is always empty.
#[derive(Debug, Serialize)]
pub struct AuthOptions {
    pub tokens: Vec<String>,
    pub providers: Vec<ProviderName>,
    pub folder: FolderAuth,
    pub server: Gateway,
}
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct ProviderName {
    pub id: String,
    pub name: String,
    pub host: String,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderAuth {
    pub status: FolderStatus,
    pub token: Option<String>,
    /// the page's old name for: the folder brings a key of its own
    pub has_claude_auth: bool,
    pub gateway: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}
#[derive(Debug, Serialize)]
pub struct Gateway {
    pub gateway: Option<String>,
}

pub async fn options(app: &App, cwd: Option<PathBuf>) -> AuthOptions {
    let f = match cwd {
        Some(d) => folder(app, &d).await,
        None => Folder::default(),
    };
    let own = app.engines.list().iter().any(|e| e.takes_key());
    let own_key = own && f.glm_key().is_some();
    let server = gateway(app);
    let providers = config::read(app).providers.unwrap_or_default();
    AuthOptions {
        tokens: Vec::new(),
        providers: providers
            .into_iter()
            .filter(|p| own && is_glm_door(p))
            .map(|p| ProviderName { host: host_of(&p.base_url).unwrap_or_default(), id: p.id, name: p.name })
            .collect(),
        folder: FolderAuth {
            status: f.status,
            token: None,
            has_claude_auth: own_key,
            gateway: if own_key { server.clone().or_else(|| Some(GLM_HOST.into())) } else { server.clone() },
            message: f.message,
        },
        server: Gateway { gateway: server },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tempdir;
    use crate::testing::{LONG, until_so};
    use std::sync::Arc;

    // direnv and pass as small scripts, first on the PATH; everything in them is made up
    fn rig() -> (Arc<App>, tempdir::Dir) {
        let (app, d) = App::for_test();
        let bin = d.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let script = |name: &str, body: &str| {
            let f = bin.join(name);
            crate::testing::program(&f, &format!("#!/bin/sh\n{body}\n"));
        };
        // the .envrc of a test folder is what direnv says about it
        // (one without: the .envrc direnv was asked for is above the temporary folder, so it is not the test's)
        script("direnv", "[ -f .envrc ] || exit 0\necho \"direnv: loading $PWD/.envrc\" >&2\n. ./.envrc");
        script("pass", "[ \"$1 $2\" = 'show glm/second' ] && { printf 'made-up-second-key\\nnote\\n'; exit 0; }\nexit 1");
        app.env.set("PATH", &format!("{}:/usr/bin:/bin", bin.display()));
        (app, d)
    }
    fn place(d: &tempdir::Dir, name: &str, envrc: Option<&str>) -> PathBuf {
        let f = d.path().join(name);
        std::fs::create_dir_all(&f).unwrap();
        if let Some(t) = envrc {
            std::fs::write(f.join(".envrc"), t).unwrap();
        }
        f
    }

    #[test]
    fn credentials_by_name() {
        let p = |s: &str| Auth::parse(Some(s));
        assert_eq!((Auth::parse(None), p("nonsense"), p("server")), (Auth::Server, Auth::Server, Auth::Server));
        assert_eq!((p("folder"), p("token:t-2")), (Auth::Folder, Auth::Token("t-2".into())));
        assert_eq!((p("provider:zai2"), p("provider:../x"), p("token:a b")), (Auth::Provider("zai2".into()), Auth::Server, Auth::Server));
    }

    #[test]
    fn keys_are_known_by_name() {
        for k in ["ZAI_API_KEY", "ANTHROPIC_AUTH_TOKEN", "OPENAI_API_KEY", "THCLAWS_GATEWAY_API_KEY", "CLAUDE_CODE_OAUTH_TOKEN"] {
            assert!(is_model_key(k), "{k}");
        }
        for k in ["DEMO_FLAVOUR", "STRIPE_API_KEY", "ANTHROPIC_BASE_URL", "PATH", "GITHUB_TOKEN"] {
            assert!(!is_model_key(k), "{k}");
        }
    }

    #[test]
    fn programs_are_found_on_the_given_path() {
        let vars = |p: &str| Vars::from([("PATH".into(), p.into())]);
        assert_eq!(which("sh", &vars("/nowhere:/bin")), Some("/bin/sh".into()));
        assert_eq!(which("no-such-program", &vars("/bin")), None);
        assert_eq!(which("etc", &vars("/")), None, "a folder is no program");
        assert_eq!(which("sh", &Vars::new()), None);
    }

    #[tokio::test]
    async fn a_folders_variables_without_its_keys() {
        let (app, d) = rig();
        app.env.set("ZAI_API_KEY", "made-up-server-key");
        app.env.set("HERDR_PANE_ID", "w1");
        let own = place(
            &d,
            "own",
            Some(
                r#"[ -z "$ZAI_API_KEY$HERDR_PANE_ID" ] || exit 3; echo '{"DIRENV_DIR":"-x","FLAVOUR":"mint","GONE":null,"ZAI_API_KEY":"made-up-folder-key","OPENAI_API_KEY":"made-up-other"}'"#,
            ),
        );
        let e = for_turn(&app, &own, &Auth::Folder).await.unwrap();
        assert_eq!(e.vars, Vars::from([("FLAVOUR".into(), "mint".into())]));
        assert_eq!((e.unset.clone(), e.key.as_ref().unwrap().expose()), (vec!["GONE".to_string()], "made-up-folder-key"));
        assert_eq!(e.other_keys.keys().collect::<Vec<_>>(), ["OPENAI_API_KEY"]);
        let whole = e.whole(&app);
        assert!(whole["PATH"].contains("/bin") && whole["FLAVOUR"] == "mint");
        assert!(!whole.contains_key("HERDR_PANE_ID") && !whole.values().any(|v| v.starts_with("made-up")), "{whole:?}");
        // with the server's credentials the folder is not even read
        let e = for_turn(&app, &own, &Auth::Server).await.unwrap();
        assert!(e.vars.is_empty() && e.key.is_none());
        // nothing of it is in the log
        let log = serde_json::to_string(&app.log.follow(None).0).unwrap();
        assert!(log.contains("env.turn") && !log.contains("made-up"), "{log}");
    }

    #[tokio::test]
    async fn folders_that_bring_nothing() {
        let (app, d) = rig();
        let status = async |f: PathBuf| {
            let o = options(&app, Some(f)).await.folder;
            (o.status, o.message.unwrap_or_default())
        };
        assert_eq!(status(place(&d, "plain", None)).await.0, FolderStatus::None);
        assert_eq!(status(d.path().join("not-there")).await.0, FolderStatus::None);
        let blocked = place(&d, "blocked", Some("echo \"direnv: error $PWD/.envrc is blocked. Run \\`direnv allow\\`\" >&2; exit 1"));
        assert_eq!(status(blocked).await, (FolderStatus::Blocked, "The folder's .envrc is not allowed yet (run `direnv allow`).".into()));
        assert_eq!(status(place(&d, "nothing", Some("exit 0"))).await.0, FolderStatus::Allowed);
        assert_eq!(status(place(&d, "noise", Some("echo hello"))).await.1, "direnv returned something that is not JSON.");
        // direnv itself, on an .envrc that stops in the middle: its own notes, and an exit code
        assert_eq!(status(place(&d, "fails", Some("echo '{\"DIRENV_DIR\":\"-x\"}'; exit 1"))).await.0, FolderStatus::Error);
        std::os::unix::fs::symlink(place(&d, "blocked/inside", None), d.path().join("link")).unwrap();
        assert!(has_envrc(&d.path().join("link")), "above the real folder");
        // (the temporary folder may be in a home that has an .envrc itself)
        assert_eq!(has_envrc(&d.path().join("blocked/../plain")), has_envrc(d.path()));
        // no direnv on this machine: as if there were no .envrc
        app.env.set("PATH", "/nowhere");
        assert_eq!(status(d.path().join("noise")).await.0, FolderStatus::None);
    }

    #[tokio::test]
    async fn a_program_that_does_not_end_goes_with_all_it_started() {
        let d = tempdir::Dir::new();
        let env = Vars::from([("PATH".into(), "/usr/bin:/bin".into())]);
        let sh = async |script: &str, ms: u64| run(&["sh", "-c", script], Some(d.path()), &env, Duration::from_millis(ms)).await;
        let alive = |pid: &str| {
            rustix::process::Pid::from_raw(pid.trim().parse().unwrap()).filter(|p| rustix::process::test_kill_process(*p).is_ok())
        };
        // a slow machine may need more than the first limit to get as far as the inner one
        let mut inner = String::new();
        for limit in [200, 1000, 5000, 25_000] {
            assert!(matches!(sh("sleep 600 & echo $! > pid; sleep 600", limit).await, Ran::TooLong));
            inner = std::fs::read_to_string(d.path().join("pid")).unwrap_or_default();
            if inner.ends_with('\n') {
                break;
            }
        }
        until_so("nothing of it is left", || alive(&inner).is_none()).await;
        // one that is left behind on purpose holds the pipe, and nobody waits for it
        let long = LONG.as_millis() as u64;
        let Ran::Done { ok: true, out, .. } = sh("sleep 600 & echo $!", long).await else { panic!("it was waited for") };
        rustix::process::kill_process(alive(&out).expect("it runs on"), rustix::process::Signal::KILL).unwrap();
        // much output is read to its end and not kept
        let Ran::Done { ok: true, err, .. } = sh("head -c 20000000 /dev/zero >&2", long).await else { panic!("it ended well") };
        assert_eq!(err.len(), KEEP_OUT);
    }

    #[tokio::test]
    async fn a_provider_is_a_second_glm_key() {
        let (app, d) = rig();
        let row = |id: &str, url: &str, key: &str| json!({ "id": id, "name": id, "baseUrl": url, "keyRef": key, "models": { "default": "glm-5.4-air" } });
        let rows = [
            row("second", "https://api.z.ai/api/anthropic", "glm/second"),
            row("lost", "https://api.z.ai/api/anthropic", "glm/lost"),
            row("other", "https://models.example.com/v1", "glm/second"),
        ];
        config::write(&app, &json!({ "providers": rows })).unwrap();
        let f = place(&d, "f", None);
        let ask = async |id: &str| for_turn(&app, &f, &Auth::Provider(id.into())).await;
        let e = ask("second").await.unwrap();
        assert_eq!((e.key.as_ref().unwrap().expose(), e.model.as_deref()), ("made-up-second-key", Some("zai/glm-5.4-air")));
        assert_eq!(ask("nosuch").await.unwrap_err().message, "no provider \"nosuch\" in Settings → Engines");
        assert_eq!(ask("lost").await.unwrap_err().message, "could not read \"glm/lost\" from pass");
        assert!(ask("other").await.unwrap_err().message.contains("models.example.com"));
        assert!(read_pass(&app, "-c x").await.is_err());
        let names: Vec<_> = options(&app, None).await.providers.into_iter().map(|p| p.id).collect();
        assert_eq!(names, ["second", "lost"], "only what an engine here can use");

        // an engine that has only its own key refuses, instead of answering on it
        struct OwnKeyOnly;
        #[async_trait::async_trait]
        impl Engine for OwnKeyOnly {
            fn id(&self) -> &'static str {
                "x"
            }
            fn label(&self) -> &'static str {
                "X"
            }
            fn note(&self) -> &'static str {
                ""
            }
            async fn status(&self) -> purr_engine::Status {
                purr_engine::Status { ready: true, text: String::new() }
            }
            async fn models(&self) -> purr_engine::Result<Vec<purr_engine::Model>> {
                Ok(vec![])
            }
            fn run(&self, _: Turn, _: Arc<dyn purr_engine::Approver>, _: purr_engine::CancellationToken) -> purr_engine::Events {
                Box::pin(futures::stream::empty())
            }
        }
        let mut t = Turn::default();
        assert_eq!(e.give(&OwnKeyOnly, &mut t).unwrap_err().status.as_u16(), 409);
        ask("second").await.unwrap().give(&purr_engine::fake::FakeEngine::default(), &mut t).unwrap();
        assert_eq!((t.key.unwrap().expose(), t.model.as_deref()), ("made-up-second-key", Some("zai/glm-5.4-air")));
    }

    #[tokio::test]
    async fn the_picker_says_where_turns_go() {
        let (app, d) = rig();
        assert_eq!(options(&app, None).await.server.gateway, None, "no key, no door");
        std::fs::write(&app.settings.glm_key_file, "made-up-server-key\n").unwrap();
        let own = place(&d, "own", Some(r#"echo '{"ZAI_API_KEY":"made-up-folder-key"}'"#));
        let v = serde_json::to_value(options(&app, Some(own)).await).unwrap();
        assert_eq!(
            v,
            json!({ "tokens": [], "providers": [], "folder": { "status": "allowed", "token": null, "hasClaudeAuth": true, "gateway": "api.z.ai" }, "server": { "gateway": "api.z.ai" } })
        );
    }
}
