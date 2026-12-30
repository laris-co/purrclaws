//! Other machines and their agents, read only: the ones saved in herdr (`herdr machine list`), reached over ssh, and the
//! ones of the servers in `PURRBOT_PEERS`. Nothing is sent to another machine from here: what is to change there, the
//! server on it does.
//!
//! herdr reaches another machine only through its program ([`ask`]), and never one that is switched off in its list.

use std::process::Stdio;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use herdr_sdk::{Agent, DEFAULT, Read, Workspace};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::Mutex;

use super::{map, panes};
use crate::App;

/// How long an answer about other machines is good for.
const GOOD_FOR: Duration = Duration::from_secs(10);
/// ssh to a machine that sleeps takes its time to fail.
const OTHER: Duration = Duration::from_secs(15);
const PEER: Duration = Duration::from_secs(8);

type Look<T> = Mutex<Option<(Instant, T)>>;
/// The last answers. A lock is held while one is fetched: who comes meanwhile waits for it and takes it.
#[derive(Default)]
pub struct Kept {
    saved: Look<Vec<Saved>>,
    machines: Look<Vec<Machine>>,
    peers: Look<Vec<Machine>>,
}

async fn kept<T: Clone>(at: &Look<T>, read: impl Future<Output = T>) -> T {
    let mut k = at.lock().await;
    if let Some((when, v)) = k.as_ref().filter(|(when, _)| when.elapsed() < GOOD_FOR) {
        let _ = when;
        return v.clone();
    }
    let v = read.await;
    *k = Some((Instant::now(), v.clone()));
    v
}

/// The one place where the herdr program is run: for other machines, which its socket does not know. `None`: no herdr
/// here, it failed, or it took too long (then it is ended).
async fn ask(app: &App, args: &[&str], at_most: Duration) -> Option<Vec<u8>> {
    let program = panes::program(app)?;
    let run = tokio::process::Command::new(program)
        .args(args)
        .env_clear()
        .envs(panes::server_env(std::env::vars_os()))
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .output();
    let out = tokio::time::timeout(at_most, run).await.ok()?.ok()?;
    out.status.success().then_some(out.stdout)
}

/// A machine as herdr has it saved.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Saved {
    pub label: String,
    /// `user@host`
    pub target: String,
    pub session: Option<String>,
    enabled: bool,
}

impl Saved {
    /// The host without the user.
    pub fn host(&self) -> &str {
        self.target.rsplit('@').next().unwrap_or(&self.target)
    }
    pub fn session(&self) -> &str {
        self.session.as_deref().filter(|s| !s.is_empty()).unwrap_or(DEFAULT)
    }

    /// One of its lists (`agent list`, `workspace list`). `None`: it did not answer.
    pub async fn list<T: DeserializeOwned>(&self, app: &App, what: &str, key: &str, at_most: Duration) -> Option<Vec<T>> {
        let out = ask(app, &["--machine", &self.label, what, "list"], at_most).await?;
        let mut v: Value = serde_json::from_slice(&out).ok()?;
        // null reads like a field that is not there
        let rows = herdr_sdk::without_nulls(v.get_mut("result")?.get_mut(key)?.take());
        serde_json::from_value(rows).ok()
    }
    pub async fn agents(&self, app: &App, at_most: Duration) -> Option<Vec<Agent>> {
        self.list(app, "agent", "agents", at_most).await
    }
    pub async fn workspaces(&self, app: &App, at_most: Duration) -> Option<Vec<Workspace>> {
        self.list(app, "workspace", "workspaces", at_most).await
    }
}

/// The saved machines that are switched on, each once.
pub async fn saved(app: &App) -> Vec<Saved> {
    kept(&app.herdr.machines.saved, async {
        let out = ask(app, &["machine", "list", "--json"], Duration::from_secs(5)).await.unwrap_or_default();
        let all: Vec<Saved> = serde_json::from_slice(&out).map(|v: Value| parse(herdr_sdk::without_nulls(v))).unwrap_or_default();
        switched_on(all)
    })
    .await
}
fn parse(v: Value) -> Vec<Saved> {
    let rows = v.as_array().cloned().unwrap_or_default();
    rows.into_iter().filter_map(|r| serde_json::from_value(r).ok()).collect()
}
fn switched_on(all: Vec<Saved>) -> Vec<Saved> {
    let mut out: Vec<Saved> = vec![];
    for m in all.into_iter().filter(|m| m.enabled && !m.label.is_empty() && !m.label.starts_with('-')) {
        if !out.iter().any(|o| o.target == m.target && o.session() == m.session()) {
            out.push(m);
        }
    }
    out
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct At {
    pub pane: String,
    pub status: String,
    pub agent: String,
    pub title: String,
    pub cwd: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// the herdr session of the pane, for this machine's own
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hsession: Option<String>,
}

/// One row of GET /api/machines.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Machine {
    pub label: String,
    pub host: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    pub agents: Vec<At>,
    /// it answered
    pub ok: bool,
    /// the server that told us
    #[serde(skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
}

impl Machine {
    fn none(label: String, host: String, via: &str) -> Self {
        Self { label, host, via: Some(via.into()), ..Default::default() }
    }
}

fn short(title: &str) -> String {
    title.chars().take(80).collect()
}

impl From<Agent> for At {
    fn from(a: Agent) -> Self {
        Self {
            session: a.session_id().filter(|s| purr_engine::is_session_id(s)).map(String::from),
            title: short(a.title()),
            pane: a.pane_id,
            status: a.status.to_string(),
            agent: a.agent.unwrap_or_default(),
            cwd: a.cwd.unwrap_or_default(),
            hsession: None,
        }
    }
}

/// This machine (`local`) and the ones saved in herdr, with their agents. All are asked at once.
pub async fn machines(app: &App) -> Vec<Machine> {
    kept(&app.herdr.machines.machines, async {
        let others = saved(app).await;
        let other = |m: Saved| async move {
            let agents = m.agents(app, OTHER).await;
            Machine {
                ok: agents.is_some(),
                agents: agents.unwrap_or_default().into_iter().map(At::from).collect(),
                session: Some(m.session().into()),
                label: m.label,
                host: m.target,
                via: None,
            }
        };
        let (here, others) = tokio::join!(local(app), futures::future::join_all(others.into_iter().map(other)));
        [vec![here], others].concat()
    })
    .await
}

async fn local(app: &App) -> Machine {
    let (mut agents, mut ok) = (vec![], false);
    for part in map::everyone(app, false).await {
        ok = true;
        agents.extend(part.agents.into_iter().map(|a| At {
            pane: a.pane,
            status: a.status,
            agent: a.kind,
            title: short(&a.title),
            cwd: a.cwd,
            session: a.session,
            hsession: Some(part.name.clone()),
        }));
    }
    Machine { label: "local".into(), host: "this Mac".into(), session: None, agents, ok, via: None }
}

/// The last lines of a pane, as plain text. Empty: no such machine or pane, or no answer.
pub async fn pane_text(app: &App, label: &str, pane: &str, lines: u32) -> String {
    let lines = lines.clamp(1, 200);
    if !panes::is_pane(pane) {
        return String::new();
    }
    if label.contains("__") {
        return peer_text(app, label, pane, lines).await.unwrap_or_default();
    }
    if label == "local" {
        // pane ids repeat between herdr's sessions: the one where an agent sits in it, else the unnamed one
        let live = panes::agents(app, false).await;
        let at = live.iter().find(|a| a.pane == pane).map(|a| a.hsession.as_str()).unwrap_or(DEFAULT);
        let Ok(herdr) = panes::client(app, at) else { return String::new() };
        return herdr.read(pane, Read::unwrapped(lines)).await.map(|s| s.text).unwrap_or_default();
    }
    let Some(m) = saved(app).await.into_iter().find(|m| m.label == label) else { return String::new() };
    let n = lines.to_string();
    let args = ["--machine", &m.label, "pane", "read", pane, "--source", "recent-unwrapped", "--lines", &n];
    ask(app, &args, OTHER).await.map(|o| String::from_utf8_lossy(&o).into_owned()).unwrap_or_default()
}

// ── the servers of other machines ────────────────────────────────────────────────────────────────────────────────────

static HTTP: LazyLock<reqwest::Client> = LazyLock::new(reqwest::Client::new);

/// A request to another server: it lets us in by our tailnet login, or by `PURRBOT_PEER_TOKEN`.
pub fn to_peer(method: reqwest::Method, url: String, at_most: Duration) -> reqwest::RequestBuilder {
    let r = HTTP.request(method, url).timeout(at_most);
    match std::env::var("PURRBOT_PEER_TOKEN").ok().filter(|t| !t.is_empty()) {
        Some(t) => r.bearer_auth(t),
        None => r,
    }
}

/// `https://box.example:4747` is `box`.
fn peer_name(url: &str) -> String {
    let host = url::Url::parse(url).ok().and_then(|u| u.host_str().map(String::from)).unwrap_or_default();
    host.split('.').next().unwrap_or_default().to_lowercase()
}
/// The server that runs on this machine, from `PURRBOT_PEERS`.
pub fn peer_of<'a>(app: &'a App, machine: &str) -> Option<&'a str> {
    let want = machine.to_lowercase();
    app.settings.peers.iter().find(|u| !want.is_empty() && peer_name(u) == want).map(String::as_str)
}

/// Why a request to another server failed, without its address: the caller says which one.
pub fn why(e: reqwest::Error) -> String {
    if e.is_timeout() {
        return "no answer in time".into();
    }
    e.without_url().to_string()
}

/// What the servers of other machines see, each machine as `<server>__<label>`: so a box that cannot reach a machine over
/// ssh still sees it through one that can.
pub async fn peers(app: &Arc<App>) -> Vec<Machine> {
    kept(&app.herdr.machines.peers, async {
        let one = |url: String| async move {
            let name = peer_name(&url);
            let gone = |why: String| vec![Machine::none(format!("{name}__unreachable"), format!("{url} ({why})"), &url)];
            let r = match to_peer(reqwest::Method::GET, format!("{url}/api/machines"), PEER).send().await {
                Ok(r) if !r.status().is_success() => return gone(format!("HTTP {}", r.status().as_u16())),
                Ok(r) => r.json::<Vec<Machine>>().await,
                Err(e) => Err(e),
            };
            let theirs = match r {
                Ok(m) => m,
                Err(e) => return gone(why(e)),
            };
            let named = |m: Machine| Machine {
                host: if m.label == "local" { format!("{name} (peer)") } else { m.host },
                label: format!("{name}__{}", m.label),
                via: Some(url.clone()),
                ..m
            };
            // what they have from others is not theirs to tell: two servers that know each other would go round
            theirs.into_iter().filter(|m| !m.label.contains("__")).map(named).collect()
        };
        futures::future::join_all(app.settings.peers.iter().cloned().map(one)).await.concat()
    })
    .await
}

async fn peer_text(app: &App, label: &str, pane: &str, lines: u32) -> Option<String> {
    let (name, rest) = label.split_once("__")?;
    let peer = peer_of(app, name)?;
    // both are names of letters, digits, dots, dashes and a colon: nothing in them needs an escape
    let url = format!("{peer}/api/machines/{rest}/pane/{pane}?lines={lines}");
    let r = to_peer(reqwest::Method::GET, url, PEER).send().await.ok()?;
    if r.status().is_success() { r.text().await.ok() } else { None }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn only_machines_that_are_switched_on_and_each_once() {
        let m = |label: &str, target: &str, session: Value, on: bool| json!({ "id": "x", "label": label, "target": target, "session": session, "enabled": on });
        let all = json!([
            m("box", "ann@box.example", json!(null), true),
            m("box-again", "ann@box.example", json!("default"), true),
            m("box-team", "ann@box.example", json!("team"), true),
            m("off", "ann@off.example", json!("default"), false),
            m("--help", "x", json!(null), true),
            "not a machine",
        ]);
        let on = switched_on(parse(herdr_sdk::without_nulls(all)));
        assert_eq!(on.iter().map(|m| (m.label.as_str(), m.session(), m.host())).collect::<Vec<_>>(), [
            ("box", "default", "box.example"),
            ("box-team", "team", "box.example")
        ]);
    }

    #[test]
    fn servers_by_the_name_of_their_machine() {
        let d = crate::tempdir::Dir::new();
        let mut s = crate::Settings::for_test(d.path());
        s.peers = vec!["https://box.example:4747".into(), "not an address".into()];
        let app = App::new(s);
        assert_eq!(peer_of(&app, "Box"), Some("https://box.example:4747"));
        assert_eq!((peer_of(&app, "other"), peer_of(&app, "")), (None, None));
    }
}
