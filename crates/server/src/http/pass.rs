//! A pass: what a program inside brings along, now that coming from this computer makes nobody the owner (`core::den`).
//!
//! The server makes one for everything it starts that has to ask it something, and puts it into that program's environment
//! as `PURRBOT_TOKEN`, where the CLI and the SDK look anyway. It is bound to what it was made for (this turn of this session
//! of this member), it opens a handful of routes ([`HUB`], [`PLUGIN`]) and nothing else, and it is dead when the [`Held`]
//! that came with it is dropped: at the end of the turn, when the terminal closes, when the plugin stops. (A herdr pane
//! ends without telling us: its pass is good while herdr shows the session in a pane.) It is in memory only, so a restart
//! ends all of them.
//!
//! A command of the agent can read it, of course: it is the agent's own. So the rule for a new route here is one question:
//! may the text of a web page that an agent reads today do this?

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use super::Fail;
use super::pair::random;
use super::who::{How, Role, Who};
use crate::App;
use crate::herdr::{panes, team_control};
use crate::workspaces::store::{self, WsBot};

/// How every pass begins, so a refusal can say what the sender has in its hand.
pub const PREFIX: &str = "pbh_";
/// The variable of a program that holds one.
pub const VAR: &str = "PURRBOT_TOKEN";

/// The hub: ask a teammate, look at one's own sessions, report. What of it is one's own is checked in `routes::orchestra`.
const HUB: &[&str] = &[
    "GET /api/orchestra/tree",
    "POST /api/orchestra/send",
    "POST /api/orchestra/reply",
    "POST /api/orchestra/sync",
    "GET /api/orchestra/sync/:id",
    "POST /api/orchestra/sync/:id/report",
];
/// What a plugin asks by itself (`ctx.api`): the state of the sessions, no word of them.
const PLUGIN: &[&str] = &["GET /api/session-states"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// one turn of a chat, with all its commands
    Turn,
    /// a terminal somebody opened
    Terminal,
    /// an engine's own screen in a herdr pane
    Pane,
    Plugin,
}

/// Whose pass this is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Bearer {
    /// the team and its member; without a team there is no hub to talk to
    pub workspace: Option<String>,
    pub bot: Option<String>,
    /// the member's name, the plugin's id
    pub name: String,
    /// `None` until a new talk has its id
    pub session: Option<String>,
    /// the turn it was made for
    pub turn: Option<String>,
    /// the folder of a pane whose talk is new: herdr knows no session to look for yet
    pub folder: Option<String>,
}

#[derive(Debug)]
pub struct Pass {
    pub kind: Kind,
    bearer: Mutex<Bearer>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Pass {
    pub fn bearer(&self) -> Bearer {
        lock(&self.bearer).clone()
    }
    /// The new talk has its id now.
    pub fn session_is(&self, session: &str) {
        lock(&self.bearer).session = Some(session.into());
    }
    /// May it call this route at all?
    pub fn opens(&self, method: &str, pattern: &str) -> bool {
        let route = format!("{} {pattern}", if method == "HEAD" { "GET" } else { method });
        let all = if self.kind == Kind::Plugin { PLUGIN } else { HUB };
        all.contains(&route.as_str())
    }
    /// The words of the refusal: the model reads them, and must not try again another way.
    pub fn refusal(&self) -> &'static str {
        match self.kind {
            Kind::Turn => "a command inside a chat may only use the hub (purrbot send, tree, sync, reply, report): the rest is the owner's",
            Kind::Terminal | Kind::Pane => {
                "a terminal inside purrclaws may only use the hub (purrbot send, tree, sync, reply, report): the rest is on the page, or with docker compose exec purrclaws purrbot"
            }
            Kind::Plugin => "a plugin may only ask for the state of the sessions",
        }
    }
    pub fn as_who(self: &Arc<Self>) -> Who {
        let b = self.bearer();
        let id = b.turn.or(b.session).unwrap_or_else(|| b.name.clone());
        let what = match self.kind {
            Kind::Turn => "a chat",
            Kind::Terminal => "a terminal",
            Kind::Pane => "a pane",
            Kind::Plugin => "a plugin",
        };
        let name = if b.name.is_empty() { what.to_string() } else { format!("{what} of {}", b.name) };
        Who {
            id,
            login: "inside".into(),
            name,
            role: Role::User,
            how: How::Pass,
            session: None,
            user: None,
            key: None,
            pass: Some(self.clone()),
        }
    }
}

type All = Arc<Mutex<HashMap<String, Arc<Pass>>>>;

/// The passes that are good now.
#[derive(Default)]
pub struct Passes {
    good: All,
    /// those of the panes, by session: held here, for nobody tells us when a pane ends
    panes: Mutex<HashMap<String, (Held, Instant)>>,
}
/// So long may the program in a pane take until herdr shows it.
const COMES_UP: Duration = Duration::from_secs(180);

/// Good for as long as this lives.
#[derive(Debug)]
pub struct Held {
    all: All,
    token: String,
    pub pass: Arc<Pass>,
}
impl Held {
    pub fn token(&self) -> &str {
        &self.token
    }
}
impl Drop for Held {
    fn drop(&mut self) {
        lock(&self.all).remove(&self.token);
    }
}

impl Passes {
    pub fn find(&self, token: &str) -> Option<Arc<Pass>> {
        lock(&self.good).get(token).cloned()
    }
}

/// A pass for something this server starts. `None` without a fence: there every program of this computer is its owner, as
/// it always was, and a pass would only take something away from it.
pub fn issue(app: &App, kind: Kind, bearer: impl FnOnce() -> Bearer) -> Option<Held> {
    if !app.settings.fenced {
        return None;
    }
    let token = format!("{PREFIX}{}", random(24));
    app.log.hide(&token);
    let pass = Arc::new(Pass { kind, bearer: Mutex::new(bearer()) });
    lock(&app.passes.good).insert(token.clone(), pass.clone());
    Some(Held { all: app.passes.good.clone(), token, pass })
}

pub fn over() -> Fail {
    Fail::new(401, "that pass is over: the turn, the terminal, the pane or the plugin it was for has ended")
}

/// Whose pass it is, for something that runs in this folder: the member it was opened for, else the one the folder belongs
/// to, whoever opened it.
pub fn bearer_in(app: &App, cwd: &str, ws: Option<&str>, bot: Option<&WsBot>, session: Option<&str>) -> Bearer {
    let found = match ws.zip(bot) {
        Some((w, b)) => Some((w.to_string(), b.clone())),
        None => store::for_path(app, cwd, ws).map(|f| (f.workspace, f.bot)),
    };
    let (workspace, bot) = found.unzip();
    Bearer {
        workspace,
        name: bot.as_ref().map(|b| b.name.clone()).unwrap_or_default(),
        bot: bot.map(|b| b.id),
        session: session.map(String::from),
        turn: None,
        folder: None,
    }
}

/// The variable for a session's program in a herdr pane. A new one ends the one it had before.
pub fn for_pane(app: &App, cwd: &str, session: &str) -> Option<(String, String)> {
    let held = issue(app, Kind::Pane, || bearer_in(app, cwd, None, None, Some(session)))?;
    let var = (VAR.to_string(), held.token().to_string());
    lock(&app.passes.panes).insert(session.into(), (held, Instant::now()));
    Some(var)
}

/// The same for a member woken from the team's page, where the talk may be new and have no id yet.
pub fn for_member(app: &App, cwd: &str, ws: &str, bot: &WsBot, session: Option<&str>) -> Option<String> {
    let folder = session.is_none().then(|| cwd.to_string());
    let held = issue(app, Kind::Pane, || Bearer { folder, ..bearer_in(app, cwd, Some(ws), Some(bot), session) })?;
    let token = held.token().to_string();
    let key = session.map(String::from).unwrap_or_else(|| cwd.to_string());
    lock(&app.passes.panes).insert(key, (held, Instant::now()));
    Some(token)
}

/// Is what this pass was made for still there? The one of a pane ends with the pane, which is looked for here.
pub async fn is_alive(app: &App, pass: &Pass) -> bool {
    let b = pass.bearer();
    let Some(key) = b.session.as_ref().or(b.folder.as_ref()).filter(|_| pass.kind == Kind::Pane) else { return true };
    let there = match &b.session {
        Some(s) => panes::agents(app, false).await.iter().any(|a| a.session_id == *s),
        // a program on a new talk is listed with those that have none yet
        None => {
            team_control::who_is_here(app, false).await.iter().any(|a| a.cwd.as_deref().is_some_and(|c| team_control::same_folder(c, key)))
        }
    };
    if there {
        return true;
    }
    let mut all = lock(&app.passes.panes);
    let coming = all.get(key).is_some_and(|(_, since)| since.elapsed() < COMES_UP);
    if !coming {
        all.remove(key);
    }
    coming
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Settings;

    fn fenced() -> (Arc<App>, crate::tempdir::Dir) {
        let d = crate::tempdir::Dir::new();
        let mut s = Settings::for_test(d.path());
        s.fenced = true;
        (App::for_test_with(s), d)
    }

    #[test]
    fn it_is_good_while_it_is_held() {
        let (app, _d) = fenced();
        let one = issue(&app, Kind::Turn, || Bearer { name: "Mali".into(), turn: Some("t1".into()), ..Default::default() }).unwrap();
        let two = issue(&app, Kind::Turn, Bearer::default).unwrap();
        assert_ne!(one.token(), two.token());
        let (first, second) = (one.token().to_string(), two.token().to_string());
        assert_eq!(app.passes.find(&first).unwrap().bearer().turn.as_deref(), Some("t1"));
        one.pass.session_is("s1");
        assert_eq!(app.passes.find(&first).unwrap().bearer().session.as_deref(), Some("s1"), "the same pass, not a copy");
        drop(one);
        assert!(app.passes.find(&first).is_none() && app.passes.find(&second).is_some());
        assert!(app.passes.find("").is_none() && app.passes.find(PREFIX).is_none());
    }

    #[test]
    fn it_opens_a_few_routes() {
        let (app, _d) = fenced();
        let turn = issue(&app, Kind::Turn, Bearer::default).unwrap();
        let plugin = issue(&app, Kind::Plugin, Bearer::default).unwrap();
        assert!(turn.pass.opens("POST", "/api/orchestra/send") && turn.pass.opens("HEAD", "/api/orchestra/tree"));
        assert!(plugin.pass.opens("GET", "/api/session-states") && !plugin.pass.opens("POST", "/api/orchestra/send"));
        for (m, p) in [("GET", "/api/config"), ("POST", "/api/turn"), ("GET", "/api/session-states"), ("GET", "/*"), ("POST", "/mcp")] {
            assert!(!turn.pass.opens(m, p), "{m} {p}");
        }
        // every route it names is there
        for r in HUB.iter().chain(PLUGIN) {
            let (m, p) = r.split_once(' ').unwrap();
            assert!(crate::http::roles::rule_for(m, p).is_some(), "{r}");
        }
        assert!(!turn.pass.as_who().is_admin());
    }

    #[test]
    fn without_a_fence_there_is_none() {
        let (app, _d) = App::for_test();
        assert!(issue(&app, Kind::Turn, Bearer::default).is_none());
    }
}
