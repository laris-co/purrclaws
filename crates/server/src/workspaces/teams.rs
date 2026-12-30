//! A team charter: a folder in git that says who is in a team, read-only here.
//!
//! - `teams/<team>.yaml`: who is in it (name, purpose, lead, members, where their folders are)
//! - `oracles/<name>/config.yaml`: one member: its folder, engine, model, soul, other names (and its token's NAME)
//! - `oracles/<name>/icon.png`: its face, optional (png, jpg, webp, gif or svg)
//!
//! purrclaws ships one (`charter/`, with its README); the fleet's own has the same shape. A key is never read here, only
//! the name `pass` knows it by.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};

use serde::Serialize;
use serde_json::Value;

use super::yaml::{self, js, truthy};
use crate::App;
use crate::core::files::read_small;
use crate::sessions::keep::{Sleep, quiet_of, sleep_of};

/// No team file, member's file or CLAUDE.md is larger.
pub const FILE_MAX: u64 = 8 << 20;

/// What the team part of the server keeps in memory.
#[derive(Default)]
pub struct Teams {
    /// the charter this server works with: the one the start took into use (`charter_start`)
    in_use: Mutex<Option<String>>,
    ghq: OnceLock<String>,
    // a workspace file is read, changed and written: one at a time
    writing: Mutex<()>,
}

impl Teams {
    /// Hold this first, before `App::saving`, when both are needed.
    pub(super) fn one_writer(&self) -> MutexGuard<'_, ()> {
        self.writing.lock().unwrap_or_else(|p| p.into_inner())
    }
}

pub fn set_in_use(app: &App, dir: Option<String>) {
    *app.teams.in_use.lock().unwrap_or_else(|p| p.into_inner()) = dir;
}
/// The charter in use: what the start took, else what `PURRBOT_CHARTER` says.
pub fn in_use(app: &App) -> Option<String> {
    let taken = app.teams.in_use.lock().unwrap_or_else(|p| p.into_inner()).clone();
    taken.or_else(|| app.env.var("PURRBOT_CHARTER").map(|v| expand(app, &v)))
}

/// Where ghq keeps repositories (`{ghq}` in a charter): `GHQ_ROOT`, else ghq.root of git's own config, else `~/ghq`, as
/// ghq itself decides. No ghq is started.
pub fn ghq_root(app: &App) -> &str {
    app.teams.ghq.get_or_init(|| {
        let set = std::env::var("GHQ_ROOT").ok().and_then(|v| v.split(':').next().map(String::from)).filter(|v| !v.is_empty());
        let config = || {
            let f = gix::config::File::from_globals().ok()?;
            f.strings("ghq.root")?.last().map(|s| s.to_string()) // of several, the last one is the first in rank
        };
        let root = set.or_else(config).unwrap_or_else(|| "~/ghq".into());
        app.settings.expand(&root).to_string_lossy().trim_end_matches('/').into()
    })
}

/// A path as a charter writes it: `{ghq}` is ghq's root, `~` this person's home.
pub fn expand(app: &App, s: &str) -> String {
    let s = if s.contains("{ghq}") { s.replacen("{ghq}", ghq_root(app), 1) } else { s.into() };
    tilde(app, &s)
}
/// `~` or `~/x`; `~x` is a name like any other.
pub fn tilde(app: &App, s: &str) -> String {
    match s.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => format!("{}{rest}", app.settings.home.display()),
        _ => s.into(),
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Member {
    pub name: String,
    /// the name people see and call; none: its name
    pub display: Option<String>,
    /// other names it answers to
    pub aliases: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    pub lead: bool,
    /// its folder on its machine
    pub body: Option<String>,
    /// purrclaws makes that folder: the team gives homes by rule (`bodies: ~/team/{name}`), or its soul is written here
    pub home: bool,
    pub machine: Option<String>,
    /// runs on this computer (or no machine is named)
    pub local: bool,
    /// the folder is here
    pub exists: bool,
    /// the engine that answers for it: its config's, its line's, the team's
    pub engine: Option<String>,
    pub model: Option<String>,
    /// who it is, in words; the fleet's charters name a repository there instead (none here)
    #[serde(skip)]
    pub soul: Option<String>,
    #[serde(skip)]
    pub icon: Option<PathBuf>,
    pub token: Option<String>,
    pub session: Option<String>,
    /// where its Discord bot key lives: a `pass` entry
    pub token_ref: Option<String>,
    pub state_dir: Option<String>,
    pub discord: bool,
    /// none: the charter says nothing, so nothing is kept running for it
    pub sleep: Option<Sleep>,
    pub quiet_min: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Team {
    pub name: String,
    pub file: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub purpose: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lead: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// where the members' folders are when they name none: repo, wt, a folder, or a rule (`~/team/{name}`: homes)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bodies: Option<String>,
    pub members: Vec<Member>,
}

/// The answer of GET /api/teams.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Charter {
    pub charter: String,
    pub host: String,
    pub teams: Vec<Team>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// What a team or a member is called; empty when it has no name. YAML reads `name: 7` as a number: it is the name "7".
pub fn name_of(v: &Value) -> String {
    match &v["name"] {
        n @ (Value::String(_) | Value::Number(_)) => js(n).trim().into(),
        _ => String::new(),
    }
}
// other names: a list, or one line with commas
fn names(v: &Value) -> Vec<String> {
    let all: Vec<String> = match v {
        Value::Array(a) => a.iter().map(js).collect(),
        Value::String(s) => s.split(',').map(String::from).collect(),
        _ => vec![],
    };
    all.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).map(String::from).collect()
}
// The first of these that is a text with something in it. People write a charter by hand: a number, a list or nothing at
// all may stand anywhere, and none of it may reach a workspace's file
fn word<const N: usize>(from: [&Value; N]) -> Option<String> {
    from.into_iter().filter_map(Value::as_str).map(str::trim).find(|s| !s.is_empty()).map(String::from)
}
fn text(v: &Value) -> Option<String> {
    v.as_str().map(String::from)
}

/// `soul:` is the soul itself, or (the fleet's charters) the path of the repository that holds it.
pub fn soul_text(v: &Value) -> Option<String> {
    let s = v.as_str()?.trim();
    let path = !s.contains('\n') && ["/", "~/", "{ghq}"].iter().any(|p| s.starts_with(p));
    (!s.is_empty() && !path).then(|| s.into())
}

/// The home a team's rule gives to a member of that name; none when the team has no such rule.
pub fn home_by_rule(app: &App, team: &Team, name: &str) -> Option<String> {
    let rule = team.bodies.as_deref().filter(|b| b.contains("{name}"))?;
    Some(expand(app, rule).replacen("{name}", name, 1))
}

fn body_of(app: &App, name: &str, m: &Value, cfg: &Value, team: &Value) -> Option<String> {
    if let Some(b) = cfg["body"].as_str().filter(|b| !b.is_empty()) {
        return Some(expand(app, b)); // the member's own config is the truth
    }
    let kind = m["body"].as_str().or(team["bodies"].as_str())?;
    match (kind, team["repo"].as_str().filter(|r| !r.is_empty())) {
        ("repo", _) => cfg["soul"].as_str().map(|s| expand(app, s)),
        ("wt", Some(repo)) => Some(format!("{}/github.com/{repo}/wt/{name}", ghq_root(app))),
        _ => Some(expand(app, kind).replacen("{name}", name, 1)),
    }
}

/// Where a member's own config is: the charter's `oracles/<name>/config.yaml`, else the team's own repository (some teams
/// keep theirs there); none when it has none.
pub fn config_path(app: &App, charter: &Path, team: &Value, name: &str) -> Option<PathBuf> {
    let own = charter.join("oracles").join(name).join("config.yaml");
    if own.exists() {
        return Some(own);
    }
    let repo = team["repo"].as_str().filter(|r| !r.is_empty())?;
    let theirs = Path::new(ghq_root(app)).join("github.com").join(repo).join("oracles").join(name).join("charter.yaml");
    theirs.exists().then_some(theirs)
}

/// The names of the team files, sorted.
pub fn files(charter: &Path) -> Vec<String> {
    let dir = std::fs::read_dir(charter.join("teams")).into_iter().flatten().flatten();
    let mut names: Vec<String> = dir.map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.ends_with(".yaml")).collect();
    names.sort();
    names
}
/// A team file's name without its ending: a team answers to it too.
pub fn stem(file: &str) -> &str {
    file.strip_suffix(".yaml").unwrap_or(file)
}
/// What the team in this file is called: its `name:`, else its file's.
pub fn title_of(t: &Value, file: &str) -> String {
    Some(name_of(t)).filter(|n| !n.is_empty()).unwrap_or_else(|| stem(file).into())
}
/// Which of these teams (name, file) somebody asks for as `asked`: the one of that name. A file's name does only when no
/// team is called so: a new team "cats" beside a cats.yaml whose team has another name by now are two teams, not one.
pub fn pick<'a>(teams: impl IntoIterator<Item = (&'a str, &'a str)> + Clone, asked: &str) -> HashSet<String> {
    let files = |ok: &dyn Fn(&str, &str) -> bool| -> HashSet<String> {
        teams.clone().into_iter().filter(|(name, file)| ok(name, file)).map(|(_, file)| file.to_string()).collect()
    };
    let named = files(&|name, _| name == asked);
    if named.is_empty() { files(&|_, file| stem(file) == asked) } else { named }
}

fn load(path: &Path) -> Option<Value> {
    yaml::parse(&String::from_utf8_lossy(&read_small(path, FILE_MAX).ok()?)).ok()
}

/// Every team of a charter that can be read. What is wrong with the others is the checker's to say (`team_check`).
pub fn read(app: &App, charter: &str) -> Charter {
    let dir = Path::new(charter);
    let mut out = Charter { charter: charter.into(), host: app.settings.machine.clone(), ..Default::default() };
    if !dir.join("teams").exists() {
        out.error = Some(format!("no charter repo at {charter}"));
        return out;
    }
    for file in files(dir) {
        let Some(t) = load(&dir.join("teams").join(&file)) else { continue };
        let Some(members) = t["members"].as_array() else { continue };
        let members = members.iter().filter(|m| !name_of(m).is_empty()).map(|m| member(app, dir, &t, m)).collect();
        out.teams.push(Team {
            name: title_of(&t, &file),
            purpose: word([&t["purpose"]]),
            repo: word([&t["repo"]]),
            lead: lead_of(&t),
            machine: word([&t["machine"]]),
            session: word([&t["session"]]),
            bodies: text(&t["bodies"]),
            file,
            members,
        });
    }
    out
}
/// The charter of GET /api/teams when none is named.
pub fn read_in_use(app: &App) -> Charter {
    let dir = in_use(app).unwrap_or_else(|| format!("{}/github.com/laris-co/laris-team", ghq_root(app)));
    read(app, &dir)
}

// a member called 7 leads as `lead: 7`
fn lead_of(t: &Value) -> Option<String> {
    if t["lead"].is_number() { Some(js(&t["lead"])) } else { word([&t["lead"]]) }
}

fn member(app: &App, charter: &Path, t: &Value, m: &Value) -> Member {
    let name = name_of(m);
    let cfg = config_path(app, charter, t, &name).and_then(|p| load(&p)).unwrap_or_default();
    let body = body_of(app, &name, m, &cfg, t);
    let machine = word([&cfg["machine"], &m["machine"], &t["machine"]]);
    let local = machine.as_deref().is_none_or(|x| x.eq_ignore_ascii_case(&app.settings.machine));
    let soul = soul_text(&cfg["soul"]).or_else(|| soul_text(&m["soul"]));
    let engine = word([&cfg["engine"], &m["engine"], &t["engine"]]);
    // the team's model is for the team's engine: a member on another one has its own, or that engine's default
    let teams_model = if engine == word([&t["engine"]]) { &t["model"] } else { &Value::Null };
    let by_rule = word([&m["body"], &t["bodies"]]).is_some_and(|b| b.contains("{name}"));
    let icons = ["png", "jpg", "webp", "gif", "svg"].map(|e| charter.join("oracles").join(&name).join(format!("icon.{e}")));
    let discord = truthy(&cfg["guild"]) && truthy(&cfg["token_ref"]);
    Member {
        display: word([&cfg["display"], &m["display"]]),
        aliases: names(if cfg["aliases"].is_null() { &m["aliases"] } else { &cfg["aliases"] }),
        role: m["role"].as_str().map(|r| r.trim().into()),
        lead: lead_of(t).as_ref() == Some(&name),
        home: body.is_some() && local && (soul.is_some() || (!truthy(&cfg["body"]) && by_rule)),
        exists: local && body.as_deref().is_some_and(|b| Path::new(b).exists()),
        model: word([&cfg["model"], &m["model"], teams_model]),
        engine,
        soul,
        icon: icons.into_iter().find(|f| f.exists()),
        token: text(&cfg["claude_token"]),
        session: text(&cfg["session"]).or_else(|| text(&t["session"])),
        token_ref: cfg["token_ref"].as_str().map(|r| r.trim().strip_prefix("pass ").unwrap_or(r).trim().into()),
        state_dir: cfg["state_dir"].as_str().map(|s| expand(app, s)),
        discord,
        // its config's, its line's, `asleep: true` (the fleet's own word for ad hoc), then the team's
        sleep: sleep_of(&cfg["sleep"])
            .or_else(|| sleep_of(&m["sleep"]))
            .or((cfg["asleep"] == true).then_some(Sleep::Adhoc))
            .or_else(|| sleep_of(&t["sleep"])),
        quiet_min: [&cfg, m, t].iter().find_map(|v| quiet_of(&v["quiet"])),
        body,
        machine,
        local,
        name,
    }
}
