//! Workspaces: like signing in to a different account. "This computer" shows every session here; a team is its own world of
//! bots, each with its soul, engine, model and folder, and only the sessions started for those bots (tagged
//! `purrbot:<workspace>:<bot>`). One JSON file each in `workspaces/` of the data folder.
//!
//! Where a team comes from: a team file (YAML: `teams`, `bots`), a charter (`teams`), an OpenBot agent import, or by hand.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use indexmap::IndexMap;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::charter_write::NewMember;
use super::member::engine_problem;
use super::yaml::{self, cut16, js, truthy, word};
use super::{homes, imports, maw, team_check, teams};
use crate::App;
use crate::core::files;
use crate::http::Fail;
use crate::sessions::keep::{Sleep, member_key, quiet_of, sleep_of};

/// OpenBot's limit for instructions; a longer soul is cut.
pub const SOUL_MAX: usize = 2000;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WsBot {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chief: Option<bool>,
    /// who it is (at most 2,000 characters): AGENTS.md in its folder, which thClaws and omp read
    #[serde(skip_serializing_if = "Option::is_none")]
    pub soul: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// the engine its turns run on; none: the folder's choice, then Settings'
    #[serde(skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
    pub cwd: String,
    /// its name in the charter it came from (oracles/<member>/config.yaml)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub member: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    /// other names it answers to
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aliases: Option<Vec<String>>,
    /// the session the hub talks to (else the newest one in its own checkout)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub main_session: Option<String>,
    /// the herdr session it lives in
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token_ref: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state_dir: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub discord: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sleep: Option<Sleep>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quiet_min: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Source {
    /// fleet | charter | openbot | manual
    #[serde(rename = "type")]
    pub kind: String,
    pub path: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TeamName {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brief: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Workspace {
    pub id: String,
    pub name: String,
    /// always "team"
    pub kind: String,
    pub source: Source,
    pub imported_at: String,
    pub teams: Vec<TeamName>,
    pub bots: Vec<WsBot>,
}

/// The id of "this computer" in the list: no team may have it.
const HERE: &str = "local";

/// ASCII ids for files, addresses and tags: `Purr Team!` is `purr-team`.
pub fn slug(s: &str, fallback: &str) -> String {
    let mut out = String::new();
    for c in s.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() || c == '_' {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let out: String = out.strip_prefix('-').unwrap_or(&out).chars().collect();
    let out: String = out.strip_suffix('-').unwrap_or(&out).chars().take(48).collect();
    if out.is_empty() { fallback.into() } else { out }
}

fn dir(app: &App) -> std::path::PathBuf {
    app.settings.data("workspaces")
}
pub fn file(app: &App, id: &str) -> std::path::PathBuf {
    dir(app).join(format!("{}.json", slug(id, "bot")))
}

/// All workspaces, by file name.
pub fn all(app: &App) -> Vec<Workspace> {
    let mut names: Vec<_> = std::fs::read_dir(dir(app))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    names.sort();
    names.iter().filter_map(|p| load(p)).map(with_home).collect()
}

/// The rows of GET /api/workspaces.
pub fn list(app: &App) -> Vec<Value> {
    all(app).iter().map(|w| json!({ "id": w.id, "name": w.name, "kind": w.kind, "source": w.source, "importedAt": w.imported_at, "bots": w.bots.len() })).collect()
}

// a workspace made by hand has no charter that names its herdr session: it is the workspace's own id, so its bots are
// opened together there
fn with_home(mut w: Workspace) -> Workspace {
    if w.source.kind == "manual" {
        let home = slug(&w.id, "bot");
        for b in &mut w.bots {
            b.session.get_or_insert_with(|| home.clone());
        }
    }
    w
}

// the file as it is; `get` is what everybody else asks
fn get_raw(app: &App, id: &str) -> Option<Workspace> {
    load(&file(app, id))
}
fn load(path: &Path) -> Option<Workspace> {
    let w = from_json(serde_json::from_slice(&std::fs::read(path).ok()?).ok()?).ok()?;
    (!w.id.is_empty()).then_some(w)
}
/// A workspace as this server or the Bun one saved it.
pub fn from_json(v: Value) -> serde_json::Result<Workspace> {
    serde_json::from_value(v.clone()).or_else(|_| serde_json::from_value(mended(v)))
}
// The Bun server saved what the team file said as it was (`title: 5` as a number). One such word must not cost a person the
// whole team, so it is read as an import reads it today
fn mended(mut v: Value) -> Value {
    let rows = |v: &mut Value, k: &str| v.get_mut(k).and_then(Value::as_array_mut).map(std::mem::take).unwrap_or_default();
    let words = |o: &mut Map<String, Value>| {
        for x in o.values_mut().filter(|x| x.is_number() || x.is_boolean()) {
            *x = json!(js(x));
        }
    };
    let (mut teams, mut bots) = (rows(&mut v, "teams"), rows(&mut v, "bots"));
    teams.iter_mut().filter_map(Value::as_object_mut).for_each(words);
    for b in bots.iter_mut().filter_map(Value::as_object_mut) {
        let has = |k: &str| b.get(k).unwrap_or(&Value::Null).clone();
        let flags = ["chief", "discord"].map(|k| (k, b.get(k).map(truthy)));
        let (sleep, quiet, aliases) = (sleep_of(&has("sleep")), quiet_of(&has("quietMin")), has("aliases"));
        words(b);
        b.extend(flags.into_iter().filter_map(|(k, f)| Some((k.to_string(), json!(f?)))));
        b.insert("sleep".into(), json!(sleep));
        b.insert("quietMin".into(), json!(quiet));
        b.insert("aliases".into(), json!(aliases.as_array().map(|a| a.iter().map(js).collect::<Vec<_>>())));
    }
    if let Some(o) = v.as_object_mut() {
        o.extend([("teams".to_string(), json!(teams)), ("bots".to_string(), json!(bots))]);
    }
    v
}
pub fn get(app: &App, id: &str) -> Option<Workspace> {
    get_raw(app, id).map(with_home)
}
pub fn bot(app: &App, ws: &str, bot: &str) -> Option<WsBot> {
    get(app, ws)?.bots.into_iter().find(|b| b.id == bot)
}
pub fn save(app: &App, w: &Workspace) -> Result<(), Fail> {
    Ok(files::write_json(&file(app, &w.id), w)?)
}

pub struct Found {
    pub workspace: String,
    pub name: String,
    pub bot: WsBot,
}

/// Which workspace bot a session's folder belongs to: the `<name>-oracle` folder in its path against each bot's folder
/// name or id, or the bot's own folder. The preferred workspace is looked at first.
pub fn for_path(app: &App, cwd: &str, prefer: Option<&str>) -> Option<Found> {
    let seg = cwd.split('/').find(|x| x.ends_with("-oracle"));
    let clean = cwd.trim_end_matches('/');
    let mut all = all(app);
    all.sort_by_key(|w| Some(w.id.as_str()) != prefer);
    all.into_iter().find_map(|w| {
        let b = w.bots.iter().find(|b| {
            let home = b.cwd.trim_end_matches('/');
            home == clean || seg.is_some_and(|s| home.rsplit('/').next() == Some(s) || b.id == s)
        })?;
        Some(Found { workspace: w.id.clone(), name: w.name.clone(), bot: b.clone() })
    })
}

// the team member that lives in this folder (the first one, by workspace)
fn member_where(app: &App, cwd: &str, ok: impl Fn(&WsBot) -> bool) -> Option<Found> {
    all(app).into_iter().find_map(|w| {
        let b = w.bots.iter().find(|b| slash(&b.cwd) == slash(cwd) && ok(b))?;
        Some(Found { workspace: w.id.clone(), name: w.name.clone(), bot: b.clone() })
    })
}
/// The team member that lives in this folder and whose team file says how it sleeps.
pub fn member_in(app: &App, cwd: &str) -> Option<Found> {
    member_where(app, cwd, |b| b.sleep.is_some())
}
/// The team member that brings an engine to a turn in this folder (`engine:`), or says how it sleeps.
pub fn member_at(app: &App, cwd: &str) -> Option<Found> {
    member_where(app, cwd, |b| b.engine.is_some() || b.sleep.is_some())
}

/// Whose own folder this is: the one member that lives in it. A folder that several bots of a team share is nobody's own,
/// so a chat there that names none of them stays without a tag. The preferred workspace is looked at first.
pub fn lives_in(app: &App, cwd: &str, prefer: Option<&str>) -> Option<Found> {
    let mut all = all(app);
    all.sort_by_key(|w| Some(w.id.as_str()) != prefer);
    all.into_iter().find_map(|w| {
        let mut here = w.bots.iter().filter(|b| !b.cwd.is_empty() && slash(&b.cwd) == slash(cwd));
        let b = here.next().filter(|_| here.next().is_none())?;
        Some(Found { workspace: w.id.clone(), name: w.name.clone(), bot: b.clone() })
    })
}
/// Is this folder somebody's own? A member's new chat stays in it: who it is stands there.
pub fn is_home(app: &App, cwd: &str) -> bool {
    member_where(app, cwd, |_| true).is_some()
}

/// The tag of a session a workspace's bot started.
pub fn session_tag(ws: &str, bot: &str) -> String {
    format!("purrbot:{ws}:{bot}")
}

fn slash(p: &str) -> &str {
    p.trim_end_matches('/')
}
fn last(p: &str) -> &str {
    p.rsplit('/').next().unwrap_or(p)
}
// a field as a person typed it: trimmed, and nothing when nothing is left
fn said(v: Option<&str>) -> Option<String> {
    v.map(str::trim).filter(|s| !s.is_empty()).map(String::from)
}
fn soul(v: Option<&str>) -> Option<String> {
    said(v).map(|s| cut16(&s, SOUL_MAX))
}
fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}
fn good_engine(app: &App, name: Option<&str>) -> Result<(), Fail> {
    match engine_problem(app, &name.map_or(Value::Null, |n| json!(n.trim()))) {
        Some(why) => Err(Fail::bad(why)),
        None => Ok(()),
    }
}

/// A workspace as the routes answer it: a member of a charter that names no machine says so (`machine: null`).
pub fn view(w: &Workspace) -> Value {
    let mut v = json!(w);
    for b in v["bots"].as_array_mut().into_iter().flatten().filter_map(Value::as_object_mut) {
        if b.contains_key("member") {
            b.entry("machine").or_insert(Value::Null);
        }
    }
    v
}

// ── importing ────────────────────────────────────────────────────────────────────────────────────────────────────────

/// The folders purrclaws makes for a team, with each member's own picture when its charter has one.
type Homes = IndexMap<String, Option<PathBuf>>;

#[derive(Default)]
struct Read {
    teams: Vec<TeamName>,
    bots: Vec<WsBot>,
    homes: Homes,
    /// the one team of a charter that was asked for: its file in teams/
    file: Option<String>,
}

// "claude/claude-sonnet-5" (an old team file) is "sonnet": a name our engines do not take, so such a member runs on its
// engine's default. provider/id (zai/glm-5.4) stays as it is; codex/... names an engine purrclaws does not have
fn model_alias(m: Option<String>) -> Option<String> {
    static FAMILY: LazyLock<Regex> = LazyLock::new(|| Regex::new("^claude-(opus|sonnet|haiku|fable)").expect("a pattern"));
    let m = m.filter(|m| !m.is_empty() && !m.starts_with("codex/"))?;
    let Some(id) = m.strip_prefix("claude/").or((!m.contains('/')).then_some(m.as_str())) else { return Some(m) };
    Some(FAMILY.captures(id).map_or(id, |c| c.get(1).map_or(id, |f| f.as_str())).into())
}

fn from_fleet(app: &App, path: &str) -> Result<Read, Fail> {
    let text = files::read_small(Path::new(path), teams::FILE_MAX)?;
    let d = yaml::parse(&String::from_utf8_lossy(&text)).map_err(|e| Fail::bad(format!("YAML does not parse: {e}")))?;
    let defaults = &d["defaults"];
    let mut out = Read::default();
    for (i, b) in d["bots"].as_array().into_iter().flatten().enumerate() {
        let name = word(&b["name"]).filter(|n| !n.is_empty()).ok_or_else(|| Fail::bad(format!("bots[{i}] needs a name")))?;
        let or = |k: &str| word(&b[k]).or_else(|| word(&defaults[k]));
        let cwd = word(&b["cwd"]);
        // ids stay ASCII (addresses, tags, file names): the folder's name first
        let mut id = slug(cwd.as_deref().filter(|c| !c.is_empty()).map_or(&name, |c| last(c)), &slug(&name, "bot"));
        while out.bots.iter().any(|x| x.id == id) {
            id += "-2";
        }
        let engine = or("engine");
        // the file's model is for the file's engine: a bot on another one has its own, or that engine's default
        let file_model = (engine == word(&defaults["engine"])).then(|| word(&defaults["model"])).flatten();
        let aliases: Vec<String> = b["aliases"].as_array().into_iter().flatten().map(js).collect();
        let home = app.settings.home.display();
        out.bots.push(WsBot {
            title: word(&b["title"]),
            aliases: (!aliases.is_empty()).then_some(aliases),
            team: or("team"),
            chief: Some(truthy(&b["chief"])),
            soul: word(&b["soul"]).map(|s| cut16(&s, SOUL_MAX)),
            engine,
            model: model_alias(word(&b["model"]).or(file_model)),
            cwd: match cwd {
                Some(c) => c.strip_prefix('~').map(|r| format!("{home}{r}")).unwrap_or(c),
                None => format!("{home}/.purrbot-bots/{id}"),
            },
            // the herdr session it is opened in: its own, else the file's
            session: or("session"),
            sleep: sleep_of(&b["sleep"]).or_else(|| sleep_of(&defaults["sleep"])),
            quiet_min: quiet_of(&b["quiet"]).or_else(|| quiet_of(&defaults["quiet"])),
            id,
            name,
            ..Default::default()
        });
    }
    out.teams = d["teams"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| Some(TeamName { name: word(&t["name"])?, brief: word(&t["brief"]) }))
        .collect();
    out.homes = out.bots.iter().map(|b| (b.cwd.clone(), None)).collect();
    Ok(out)
}

// The OpenBot agent import (format "openbot-agent-import", version 1): a zip with openbot-import.json in it, or that JSON
// itself. agents[].description is the soul, channels[] are teams with a lead and members
fn from_openbot(app: &App, path: &str) -> Result<Read, Fail> {
    let p = Path::new(path);
    let text = if path.ends_with(".zip") {
        team_check::unzip(p, "openbot-import.json").unwrap_or_default()
    } else {
        files::read_small(p, teams::FILE_MAX)?
    };
    let m: Value = serde_json::from_slice(&text).map_err(|_| Fail::bad("no openbot-import.json in that file"))?;
    if m["format"] != "openbot-agent-import" {
        let f = if m["format"].is_null() { "missing".into() } else { js(&m["format"]) };
        return Err(Fail::bad(format!("not an OpenBot agent import (format {f})")));
    }
    let rows = |k: &str| m[k].as_array().cloned().unwrap_or_default();
    let channels = rows("channels");
    let has = |c: &Value, key: &str| c["members"].as_array().is_some_and(|m| m.iter().any(|x| x == key));
    let (oracles, prefer) = (maw::registry(&app.settings.home), maw::prefer(&app.settings.home));
    // an old converter wrote the model as a memory line: "... runs on claude/claude-sonnet-5."
    static RUNS_ON: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"runs on ([A-Za-z0-9_./-]+?)\.?$").expect("a pattern"));
    let mut out = Read::default();
    for (i, a) in rows("agents").iter().enumerate() {
        let (Some(key), Some(name)) = (word(&a["key"]), word(&a["name"])) else {
            return Err(Fail::bad(format!("agents[{i}] needs a key and a name")));
        };
        let id = slug(&key, "bot");
        let memories = a["memories"].as_array().cloned().unwrap_or_default();
        let model = memories.iter().filter_map(Value::as_str).find_map(|x| RUNS_ON.captures(x).map(|c| c[1].to_string()));
        out.bots.push(WsBot {
            title: word(&a["title"]),
            team: channels.iter().find(|c| has(c, &key)).and_then(|c| word(&c["name"])),
            chief: Some(channels.iter().any(|c| c["lead"] == key.as_str())),
            soul: word(&a["description"]).map(|s| cut16(&s, SOUL_MAX)),
            model: model_alias(model),
            // the oracle's own repository when this machine has it (its live panes and sessions are this bot's), else a
            // folder of its own
            cwd: maw::repo_of(&id, &oracles, &prefer).unwrap_or_else(|| format!("{}/.purrbot-bots/{id}", app.settings.home.display())),
            id,
            name,
            ..Default::default()
        });
    }
    out.teams = channels.iter().filter_map(|c| Some(TeamName { name: word(&c["name"])?, brief: word(&c["instructions"]) })).collect();
    out.homes = out.bots.iter().map(|b| (b.cwd.clone(), None)).collect();
    Ok(out)
}

fn from_charter(app: &App, path: &str, team: Option<&str>) -> Result<Read, Fail> {
    let r = teams::read(app, path);
    if let Some(e) = r.error {
        return Err(Fail::bad(e));
    }
    let mut out = Read::default();
    let asked = team.map(|n| teams::pick(r.teams.iter().map(|t| (t.name.as_str(), t.file.as_str())), n));
    for t in r.teams.iter().filter(|t| asked.as_ref().is_none_or(|a| a.contains(&t.file))) {
        if team.is_some() {
            out.file.get_or_insert_with(|| t.file.clone());
        }
        for m in &t.members {
            let Some(body) = &m.body else { continue };
            // the soul is in the charter itself (a home: purrclaws writes it into the folder), or it is what the member's
            // own repository says it is, kept short
            let own = ["CLAUDE.md", "AGENTS.md"].iter().map(|f| Path::new(body).join(f)).find(|f| f.exists());
            let soul = if m.home {
                m.soul.clone()
            } else {
                own.and_then(|f| files::read_small(&f, teams::FILE_MAX).ok()).map(|b| String::from_utf8_lossy(&b).into_owned())
            };
            if m.home {
                out.homes.insert(body.clone(), m.icon.clone());
            }
            // ids are ASCII: a name without English letters leaves only the team's, and the second one like it gets a number
            let mut id = slug(&format!("{}-{}", t.name, m.name), "bot");
            while out.bots.iter().any(|b| b.id == id) {
                id += "-2";
            }
            out.bots.push(WsBot {
                id,
                name: m.display.clone().unwrap_or_else(|| m.name.clone()),
                title: m.role.clone(),
                aliases: (!m.aliases.is_empty()).then(|| m.aliases.clone()),
                team: Some(t.name.clone()),
                chief: Some(m.lead),
                soul: soul.map(|s| cut16(&s, SOUL_MAX)),
                engine: m.engine.clone(),
                model: model_alias(m.model.clone()),
                cwd: body.clone(),
                member: Some(m.name.clone()),
                token: m.token.clone(),
                machine: m.machine.clone(),
                session: m.session.clone(),
                token_ref: m.token_ref.clone(),
                state_dir: m.state_dir.clone(),
                discord: m.discord.then_some(true),
                sleep: m.sleep,
                quiet_min: m.quiet_min,
                main_session: None,
            });
        }
        out.teams.push(TeamName { name: t.name.clone(), brief: t.purpose.clone() });
    }
    if let Some(n) = team.filter(|_| out.teams.is_empty()) {
        return Err(Fail::bad(format!("no team \"{n}\" in {path}")));
    }
    Ok(out)
}

fn is_here(app: &App, b: &WsBot) -> bool {
    b.machine.as_deref().is_none_or(|m| m.is_empty() || m.eq_ignore_ascii_case(&app.settings.machine))
}

/// What there is to say about a member's home after it was written.
enum Told {
    /// it cannot be written, and why. The others got theirs
    Failed(String),
    /// it knows who it is, but its name and picture could not be put there, and why
    NoFace(String),
    /// it has an AGENTS.md or CLAUDE.md of its own, which stays
    Own,
    /// it got another picture
    Face,
}

// Every member's AGENTS.md says who else is in the team, so a change in one member reaches the others' homes. `make`: the
// folders purrclaws makes; any other one is only brought up to date while its text is still purrclaws' own (`homes`).
// Answers by the bot's id
fn write_homes(app: &App, ws: &Workspace, make: &Homes) -> HashMap<String, Told> {
    let mut out = HashMap::new();
    for b in ws.bots.iter().filter(|b| is_here(app, b)) {
        let (dir, home) = (Path::new(&b.cwd), make.get(&b.cwd));
        if home.is_none() && !dir.exists() {
            continue;
        }
        let team = ws.teams.iter().find(|t| Some(&t.name) == b.team.as_ref()).map_or(&ws.name, |t| &t.name);
        let others = ws.bots.iter().filter(|x| x.id != b.id && x.team == b.team).collect();
        let write = || -> Result<Option<Told>, Fail> {
            if home.is_some() {
                std::fs::create_dir_all(dir)?;
            }
            if !homes::write_soul(dir, &homes::agents_md(b, Some((team, others))), home.is_some())? {
                return Ok(Some(Told::Own));
            }
            let Some(icon) = home else { return Ok(None) };
            Ok(homes::write_face(dir, &b.name, icon.as_deref())
                .map_or_else(|e| Some(Told::NoFace(e.message)), |new| new.then_some(Told::Face)))
        };
        if let Some(t) = write().unwrap_or_else(|e| Some(Told::Failed(e.message))) {
            out.insert(b.id.clone(), t);
        }
    }
    out
}
fn short(app: &App, p: &str) -> String {
    let rest = p.strip_prefix(&*app.settings.home.to_string_lossy()).filter(|r| r.starts_with('/'));
    rest.map_or_else(|| p.into(), |r| format!("~{r}"))
}
fn not_written(app: &App, b: &WsBot, why: &str) -> String {
    format!("{}: its home {} could not be written, so its engine does not know who it is ({why})", b.name, short(app, &b.cwd))
}
// for somebody who changed one bot: that is saved, and this is what did not work
fn home_or_say(app: &App, b: &WsBot, homes: &HashMap<String, Told>) -> Result<(), Fail> {
    match homes.get(&b.id) {
        Some(Told::Failed(why)) => Err(Fail::bad(format!("saved, but {}", not_written(app, b, why)))),
        _ => Ok(()),
    }
}

/// The id of a workspace imported under `name`; a name with no English letters takes the file's.
pub fn id_for(name: &str, path: &str) -> String {
    let file = last(path);
    let stem = [".yaml", ".yml", ".json", ".zip"].iter().find_map(|e| file.strip_suffix(e)).unwrap_or(file);
    let id = slug(name, &slug(stem, "workspace"));
    if id == HERE { "local-team".into() } else { id }
}

#[derive(Debug, Clone, Default)]
pub struct Import {
    /// fleet | charter | openbot
    pub kind: String,
    pub path: String,
    pub name: Option<String>,
    /// false: only a preview, nothing is written
    pub save: bool,
    /// of a charter, only this team
    pub team: Option<String>,
    /// read it again into this one, which came from the same source, whatever the team is called there now
    pub workspace: Option<String>,
}
#[derive(Debug)]
pub struct Imported {
    pub ws: Workspace,
    /// into a workspace that came from the same source before: what it changed, and what it left alone. And for any import:
    /// what could not be done
    pub changes: Option<Vec<String>>,
}

/// Import, or preview. The members' folders are made for a team file and for a charter that gives homes. The same source
/// again is a re-import: what somebody changed in the app stays (`imports`).
pub fn import(app: &App, req: &Import) -> Result<Imported, Fail> {
    let _one = app.teams.one_writer();
    let path = slash(&teams::tilde(app, &req.path)).to_string();
    let charter = req.kind == "charter";
    let kind = if ["charter", "openbot"].contains(&req.kind.as_str()) { req.kind.as_str() } else { "fleet" };
    if !Path::new(&path).exists() {
        return Err(Fail::bad(format!("not found: {path}")));
    }
    let into = match req.workspace.as_deref().filter(|w| !w.is_empty()) {
        Some(w) => Some(get_raw(app, w).ok_or_else(|| Fail::bad("no such workspace"))?),
        None => None,
    };
    let from_here = |w: &Workspace| w.source.kind == kind && slash(&w.source.path) == path;
    if let Some(w) = into.as_ref().filter(|w| !from_here(w)) {
        let from = if w.source.path.is_empty() { "nowhere: it was made by hand" } else { &w.source.path };
        return Err(Fail::bad(format!("{} came from {from}, not from {path}", w.name)));
    }
    // read again: the team it was, under the name it has in the charter now
    let had = into.as_ref().and_then(|w| imports::read(app, &w.id));
    let had_team = had.as_ref().and_then(|r| r.team.clone());
    let team = match (charter, &had, &had_team) {
        (false, ..) => None,
        (true, Some(r), Some(was)) => {
            Some(imports::same_team(app, &teams::read(app, &path).teams, r).map_or_else(|| was.clone(), |t| t.name.clone()))
        }
        _ => req.team.clone().filter(|t| !t.is_empty()),
    };
    // a charter with a mistake in it is not read at all: half of it would take a member's soul or engine away
    let said = charter.then(|| team_check::check(app, &path, team.as_deref()));
    if let Some(wrong) = said.as_ref().and_then(team_check::Check::errors) {
        return Err(Fail::bad(wrong));
    }
    let read = match kind {
        "charter" => from_charter(app, &path, team.as_deref())?,
        "openbot" => from_openbot(app, &path)?,
        _ => from_fleet(app, &path)?,
    };
    if read.bots.is_empty() {
        let why = said.and_then(|c| c.words()).map(|w| format!(": {w}")).unwrap_or_default();
        return Err(Fail::bad(format!("no bots in that source{why}")));
    }
    // an engine this server does not have: that member could never answer, so nothing is imported until it is right
    for b in &read.bots {
        good_engine(app, b.engine.as_deref()).map_err(|e| Fail::bad(format!("{}: {e}", b.name)))?;
    }
    let first = read.teams.first().map(|t| t.name.clone()).filter(|n| !n.is_empty());
    let from_source = if charter && team.is_none() { Some(last(&path).to_string()) } else { first.clone() };
    let name = match (&into, &first) {
        // the workspace has its team's name until somebody gave it one of its own at the import
        (Some(w), Some(now)) if had_team.as_ref() == Some(&w.name) => now.clone(),
        (Some(w), _) => w.name.clone(),
        _ => said_name(req, from_source),
    };
    let next = Workspace {
        id: into.as_ref().map_or_else(|| id_for(&name, &path), |w| w.id.clone()),
        name,
        kind: "team".into(),
        source: Source { kind: kind.into(), path: path.clone() },
        imported_at: now_iso(),
        teams: read.teams,
        bots: read.bots,
    };
    // what the source said the last time
    let base = had.or_else(|| imports::read(app, &next.id));
    let again = match into {
        Some(w) => Some(w),
        None => get_raw(app, &next.id).filter(|p| {
            let same_name = || p.teams.first().map(|t| &t.name) == first.as_ref();
            let same_file = || read.file.is_some() && base.as_ref().is_some_and(|r| r.file == read.file);
            from_here(p) && (!charter || same_name() || same_file())
        }),
    };
    let merged = again.as_ref().map(|p| imports::merge(p, next.clone(), base.as_ref().map_or(&imports::Members::new(), |r| &r.members)));
    let first_time = merged.is_none();
    let (ws, mut changes, members) = match merged {
        Some(m) => (m.ws, m.changes, m.members),
        None => (next.clone(), vec![], next.bots.iter().map(|b| (b.id.clone(), b.clone())).collect()),
    };
    if req.save {
        let there = file(app, &next.id);
        if first_time && there.exists() {
            // another team under this name, or a file nobody can read: it is set aside, not lost
            let aside = dir(app).join("replaced");
            std::fs::create_dir_all(&aside)?;
            std::fs::rename(there, aside.join(format!("{}-{}.json", next.id, next.imported_at.replace([':', '.'], "-"))))?;
        }
        save(app, &ws)?;
        let record = imports::Record {
            workspace: ws.id.clone(),
            team: team.and(first),
            file: read.file,
            source: ws.source.clone(),
            at: ws.imported_at.clone(),
            members,
        };
        imports::write(app, &record)?;
        let written = write_homes(app, &ws, &read.homes);
        for b in &ws.bots {
            let was = again.as_ref().and_then(|w| w.bots.iter().find(|x| x.id == b.id)).and_then(|x| x.soul.as_ref());
            changes.push(match written.get(&b.id) {
                Some(Told::Failed(why)) => not_written(app, b, why),
                Some(Told::NoFace(why)) => {
                    format!("{}: its name and picture could not be put in its home {} ({why})", b.name, short(app, &b.cwd))
                }
                Some(Told::Face) => format!("{}: a new picture", b.name),
                Some(Told::Own) if b.soul.is_some() && b.soul.as_ref() != was && read.homes.contains_key(&b.cwd) => format!(
                    "{}: the AGENTS.md (or CLAUDE.md) in {} is somebody's own text and stays, so this soul is not in it",
                    b.name,
                    short(app, &b.cwd)
                ),
                _ => continue,
            });
        }
    }
    Ok(Imported { ws, changes: (!first_time || !changes.is_empty()).then_some(changes) })
}
// the name somebody gives it at the import, else what its source is called
fn said_name(req: &Import, source: Option<String>) -> String {
    said(req.name.as_deref()).or(source).filter(|n| !n.is_empty()).unwrap_or_else(|| "Imported team".into())
}

/// The team in its charter that a workspace is of now, also when it got another name there since it was read.
pub fn charter_team(app: &App, ws: &Workspace) -> Option<teams::Team> {
    let all = teams::read(app, &ws.source.path).teams;
    match imports::read(app, &ws.id).filter(|r| r.team.is_some()) {
        Some(r) => imports::same_team(app, &all, &r).cloned(),
        None => all.into_iter().find(|t| Some(&t.name) == ws.teams.first().map(|t| &t.name)),
    }
}

// ── making and changing ──────────────────────────────────────────────────────────────────────────────────────────────

fn wanted(app: &App, id: &str) -> Result<Workspace, Fail> {
    get(app, id).ok_or_else(|| Fail::bad("no such workspace"))
}

/// A workspace made by hand: it starts empty, bots are added from this computer.
pub fn create(app: &App, name: &str) -> Result<Workspace, Fail> {
    let _one = app.teams.one_writer();
    let name = cut16(name.trim(), 80);
    if name.is_empty() {
        return Err(Fail::bad("a workspace needs a name"));
    }
    let mut id = slug(&slug(&name, ""), "");
    if !id.starts_with(|c: char| c.is_ascii_alphanumeric()) {
        id = format!("ws-{}", base36(crate::core::debug::now_ms()));
    }
    // a file's name holds 48 characters of an id: past them, two ids would be one file, and the second team would be
    // written over the first
    let (start, mut n) = (id.get(..40).unwrap_or(&id).trim_end_matches('-').to_string(), 2);
    while id == HERE || file(app, &id).exists() {
        if id.len() <= 46 {
            id += "-2";
        } else {
            n += 1;
            id = format!("{start}-{n}");
        }
    }
    let ws = Workspace {
        id,
        kind: "team".into(),
        source: Source { kind: "manual".into(), path: String::new() },
        imported_at: now_iso(),
        teams: vec![TeamName { name: name.clone(), brief: None }],
        name,
        bots: vec![],
    };
    save(app, &ws)?;
    Ok(ws)
}
fn base36(mut n: u64) -> String {
    let mut out = Vec::new();
    while n > 0 {
        out.push(char::from_digit((n % 36) as u32, 36).unwrap_or('0'));
        n /= 36;
    }
    out.iter().rev().collect()
}

/// Remove the workspace's file. The bots' folders and sessions stay.
pub fn delete(app: &App, id: &str) -> Result<(), Fail> {
    let _one = app.teams.one_writer();
    match std::fs::remove_file(file(app, id)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

/// Bot settings: a field that is left out stays as it is, an empty one is cleared.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Patch {
    pub name: Option<String>,
    pub title: Option<String>,
    pub soul: Option<String>,
    pub engine: Option<String>,
    pub model: Option<String>,
    pub token: Option<String>,
    pub cwd: Option<String>,
    /// a list, or one text split at commas and new lines
    pub aliases: Option<Value>,
    /// a session id; null or anything else clears it
    #[serde(deserialize_with = "given")]
    pub main_session: Option<Value>,
}
// null is an answer too: it is not the same as "left out"
fn given<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(d).map(Some)
}

/// Change one bot of a workspace. Who it is (name, title, soul) goes on to its AGENTS.md while that is still purrclaws' own.
pub fn update_bot(app: &App, ws: &str, id: &str, p: &Patch) -> Result<WsBot, Fail> {
    let _one = app.teams.one_writer();
    let mut w = wanted(app, ws)?;
    let b = w.bots.iter_mut().find(|b| b.id == id).ok_or_else(|| Fail::bad("no such bot"))?;
    good_engine(app, p.engine.as_deref())?;
    let set = |to: &mut Option<String>, v: &Option<String>| {
        if v.is_some() {
            *to = said(v.as_deref());
        }
    };
    if let Some(n) = &p.name {
        b.name = said(Some(n)).ok_or_else(|| Fail::bad("a bot needs a name"))?;
    }
    if let Some(c) = &p.cwd {
        let c = said(Some(c)).ok_or_else(|| Fail::bad("a bot needs a folder"))?;
        b.cwd = teams::tilde(app, &c);
    }
    set(&mut b.title, &p.title);
    set(&mut b.engine, &p.engine);
    set(&mut b.model, &p.model);
    set(&mut b.token, &p.token);
    if p.soul.is_some() {
        b.soul = soul(p.soul.as_deref());
    }
    if let Some(s) = &p.main_session {
        b.main_session = s.as_str().filter(|s| purr_engine::is_session_id(s)).map(String::from);
    }
    if let Some(a) = &p.aliases {
        let given: Vec<String> = match a {
            Value::Array(a) => a.iter().map(js).collect(),
            other => js(other).split([',', '\n']).map(String::from).collect(),
        };
        let mut list: Vec<String> = Vec::new();
        for a in given.iter().filter_map(|a| said(Some(a))) {
            if a != b.name && !list.contains(&a) && list.len() < 12 {
                list.push(a);
            }
        }
        b.aliases = (!list.is_empty()).then(|| list.iter().map(|a| cut16(a, 60)).collect());
    }
    let done = b.clone();
    save(app, &w)?;
    home_or_say(app, &done, &write_homes(app, &w, &Homes::new()))?;
    Ok(done)
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct NewBot {
    pub name: Option<String>,
    pub id: Option<String>,
    pub title: Option<String>,
    pub soul: Option<String>,
    pub engine: Option<String>,
    pub model: Option<String>,
    pub token: Option<String>,
    pub cwd: Option<String>,
    pub workspace: Option<String>,
    pub team: Option<String>,
    pub chief: Option<bool>,
}
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Created {
    pub bot: WsBot,
    /// its workspace's id, or `local`
    pub workspace: String,
    pub folder: String,
    pub key: String,
}

/// New bot: its folder is made (`~/.purrbot-bots/<workspace or local>/<id>-oracle`), with its name and its soul in it, and
/// it is added to the workspace.
pub fn create_bot(app: &App, req: &NewBot) -> Result<Created, Fail> {
    let _one = app.teams.one_writer();
    let name = said(req.name.as_deref()).ok_or_else(|| Fail::bad("a bot needs a name"))?;
    let id = slug(&said(req.id.as_deref()).unwrap_or_else(|| name.clone()), "");
    if !id.starts_with(|c: char| c.is_ascii_alphanumeric()) {
        return Err(Fail::bad("give the bot an id in English letters (it names the folder), e.g. fah-fun"));
    }
    let mut ws = match req.workspace.as_deref().filter(|w| !w.is_empty() && *w != "local") {
        Some(w) => Some(wanted(app, w)?),
        None => None,
    };
    if ws.as_ref().is_some_and(|w| w.bots.iter().any(|b| b.id == id)) {
        return Err(Fail::bad(format!("this workspace already has a bot with id {id}")));
    }
    good_engine(app, req.engine.as_deref())?;
    let home = ws.as_ref().map_or("local", |w| &w.id).to_string();
    let folder = if id.ends_with("-oracle") { id.clone() } else { format!("{id}-oracle") };
    let cwd = match said(req.cwd.as_deref()) {
        Some(c) => teams::tilde(app, &c),
        None => format!("{}/.purrbot-bots/{home}/{folder}", app.settings.home.display()),
    };
    if !cwd.starts_with('/') {
        return Err(Fail::bad("the folder must be an absolute path"));
    }
    let dir = Path::new(&cwd);
    let here = |e: Fail| Fail::bad(format!("{cwd}: {}", e.message));
    std::fs::create_dir_all(dir).map_err(|e| here(e.into()))?;
    homes::write_bot_json(dir, Map::from_iter([("name".to_string(), json!(name))])).map_err(here)?;
    let bot = WsBot {
        id,
        name,
        title: said(req.title.as_deref()),
        soul: soul(req.soul.as_deref()),
        engine: said(req.engine.as_deref()),
        model: said(req.model.as_deref()),
        token: said(req.token.as_deref()),
        team: said(req.team.as_deref()).or_else(|| ws.as_ref()?.teams.first().map(|t| t.name.clone())),
        chief: req.chief.filter(|c| *c),
        cwd: cwd.clone(),
        ..Default::default()
    };
    if let Some(w) = &mut ws {
        w.bots.push(bot.clone());
        save(app, w)?;
        home_or_say(app, &bot, &write_homes(app, w, &Homes::from_iter([(cwd.clone(), None)])))?;
    } else if bot.soul.is_some() {
        homes::write_soul(dir, &homes::agents_md(&bot, None), true)?;
    }
    let oracle = cwd.rsplit('/').find(|x| x.ends_with("-oracle"));
    let key = oracle.map_or_else(|| cwd.clone(), |o| format!("oracle:{o}"));
    Ok(Created { bot, workspace: home, folder: cwd, key })
}

/// What a folder says about who lives in it: `.purrbot/bot.json`'s name, and CLAUDE.md or AGENTS.md: "# name · title" and
/// its first paragraph.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FolderIdentity {
    pub name: Option<String>,
    pub title: Option<String>,
    pub soul: Option<String>,
}
pub fn folder_identity(cwd: &Path) -> FolderIdentity {
    let mut out = FolderIdentity {
        name: homes::bot_json(cwd).get("name").and_then(Value::as_str).filter(|n| !n.is_empty()).map(String::from),
        ..Default::default()
    };
    let file = ["CLAUDE.md", "AGENTS.md"].iter().map(|f| cwd.join(f)).find(|f| f.exists());
    let Some(text) = file.and_then(|f| files::read_small(&f, teams::FILE_MAX).ok()) else { return out };
    let text = String::from_utf8_lossy(&text);
    let mut lines = text.lines();
    let first = lines.next().unwrap_or_default();
    let Some(head) = first.strip_prefix('#').filter(|r| r.starts_with(char::is_whitespace)).map(str::trim).filter(|h| !h.is_empty()) else {
        return out;
    };
    let (name, title) = head.split_once(" · ").map_or((head, None), |(n, t)| (n, Some(t)));
    out.name = out.name.or_else(|| Some(name.trim().into()));
    out.title = title.map(|t| t.trim().into());
    let para: Vec<&str> = lines.skip_while(|l| l.trim().is_empty()).take_while(|l| !l.trim().is_empty()).map(str::trim).collect();
    if para.first().is_some_and(|l| !l.starts_with('#')) {
        out.soul = Some(cut16(&para.join(" "), SOUL_MAX));
    }
    out
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct AddFolder {
    pub cwd: String,
    pub name: Option<String>,
    pub title: Option<String>,
    pub soul: Option<String>,
    pub engine: Option<String>,
    pub model: Option<String>,
    pub token: Option<String>,
}

/// Add a folder that is on this computer already (a repository, a project) as a bot. Nothing is written into the folder:
/// the bot lives in the workspace's file only.
pub fn add_folder(app: &App, ws: &str, req: &AddFolder) -> Result<WsBot, Fail> {
    let _one = app.teams.one_writer();
    let mut w = wanted(app, ws)?;
    let cwd = slash(&teams::tilde(app, &req.cwd)).to_string();
    if !cwd.starts_with('/') || !Path::new(&cwd).exists() {
        return Err(Fail::bad(format!("no such folder on this computer: {cwd}")));
    }
    let base = last(&cwd);
    if w.bots.iter().any(|b| b.cwd == cwd) {
        return Err(Fail::bad(format!("{} already has {base}", w.name)));
    }
    let mut id = slug(base, "bot");
    while w.bots.iter().any(|b| b.id == id) {
        id += "-2";
    }
    good_engine(app, req.engine.as_deref())?;
    let own = folder_identity(Path::new(&cwd));
    let bot = WsBot {
        id,
        name: said(req.name.as_deref()).or(own.name).unwrap_or_else(|| pretty(base)),
        title: said(req.title.as_deref()).or(own.title).filter(|t| !t.is_empty()),
        soul: said(req.soul.as_deref()).or(own.soul),
        engine: said(req.engine.as_deref()),
        model: said(req.model.as_deref()),
        token: said(req.token.as_deref()),
        cwd,
        team: w.teams.first().map(|t| t.name.clone()),
        ..Default::default()
    };
    w.bots.push(bot.clone());
    save(app, &w)?;
    write_homes(app, &w, &Homes::new());
    Ok(bot)
}
// "blue-door-oracle" is "Blue Door Oracle"
fn pretty(base: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for c in base.replace('-', " ").chars() {
        out.push(if inside { c } else { c.to_ascii_uppercase() });
        inside = c.is_ascii_alphanumeric() || c == '_';
    }
    out
}

// where a new member would live, and whether that is a folder of its own; none: not here
fn place(app: &App, w: &Workspace, team: &teams::Team, m: &NewMember) -> Result<Option<(String, bool)>, Fail> {
    if said(m.machine.as_deref()).is_some_and(|x| !x.eq_ignore_ascii_case(&app.settings.machine)) {
        return Ok(None);
    }
    let own = said(m.body.as_deref()).map(|b| slash(&teams::expand(app, &b)).to_string());
    let is_own = own.is_some();
    if let Some(own) = own.as_ref().filter(|o| !o.starts_with('/')) {
        return Err(Fail::bad(format!("the folder must be an absolute path (/... or ~/...): {own}")));
    }
    let Some(cwd) = own.or_else(|| teams::home_by_rule(app, team, &m.name)) else { return Ok(None) };
    if let Some(b) = w.bots.iter().find(|b| slash(&b.cwd) == cwd) {
        return Err(Fail::bad(format!("{} already has a member in {cwd}: {}", w.name, b.name)));
    }
    if is_own && !Path::new(&cwd).exists() {
        return Ok(None);
    }
    Ok(Some((cwd, is_own)))
}
/// Would `join_member` say no? Asked before the charter gets its commit.
pub fn can_join(app: &App, ws: &str, team: &teams::Team, m: &NewMember) -> Result<(), Fail> {
    place(app, &wanted(app, ws)?, team, m).map(drop)
}

/// A member that was just written into the charter joins the team at once, with the id the charter will give it: once its
/// branch is merged they are one. Its home is made when the team has a rule for homes; a folder of its own must be here
/// already (none: it is not, so the member joins when the charter is read on its machine).
pub fn join_member(app: &App, ws: &str, team: &teams::Team, m: &NewMember) -> Result<Option<WsBot>, Fail> {
    let _one = app.teams.one_writer();
    let mut w = wanted(app, ws)?;
    let Some((cwd, own)) = place(app, &w, team, m)? else { return Ok(None) };
    let mut id = slug(&format!("{}-{}", team.name, m.name), "bot");
    while w.bots.iter().any(|b| b.id == id) {
        id += "-2";
    }
    let who = if own { folder_identity(Path::new(&cwd)) } else { FolderIdentity::default() };
    let bot = WsBot {
        id,
        name: who.name.unwrap_or_else(|| m.name.clone()),
        title: said(m.role.as_deref()).or(who.title),
        team: Some(team.name.clone()),
        soul: soul(m.soul.as_deref()).or(who.soul),
        engine: said(m.engine.as_deref()),
        model: said(m.model.as_deref()),
        token: said(m.token.as_deref()),
        cwd: cwd.clone(),
        member: Some(m.name.clone()),
        ..Default::default()
    };
    w.bots.push(bot.clone());
    save(app, &w)?;
    // a folder of its own keeps its own words, unless a soul was given
    let make = !own || said(m.soul.as_deref()).is_some();
    home_or_say(app, &bot, &write_homes(app, &w, &make.then_some((cwd, None)).into_iter().collect()))?;
    Ok(Some(bot))
}

/// A long-run member on this machine, for the keeper.
#[derive(Debug, Clone, PartialEq)]
pub struct LongRun {
    /// `member:<workspace>/<bot>`: its key in keep.json
    pub key: String,
    pub ws: String,
    pub bot: String,
    pub name: String,
    pub cwd: String,
    pub hsession: String,
    pub quiet_min: Option<u64>,
}
/// The members on this machine (no machine named, or this one) whose team file says longrun: one row per folder, even when
/// two workspaces list it.
pub fn long_run_members(app: &App) -> Vec<LongRun> {
    let mut out: Vec<LongRun> = Vec::new();
    for w in all(app) {
        for b in w.bots.into_iter().filter(|b| b.sleep == Some(Sleep::Longrun) && is_here(app, b)) {
            if !out.iter().any(|x| x.cwd == b.cwd) {
                out.push(LongRun {
                    key: member_key(&w.id, &b.id),
                    ws: w.id.clone(),
                    bot: b.id,
                    name: b.name,
                    cwd: b.cwd,
                    hsession: b.session.unwrap_or_else(|| "default".into()),
                    quiet_min: b.quiet_min,
                });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_and_saved_teams() {
        assert_eq!((slug("Purr Team!", "x").as_str(), slug("ทีม", "ws").as_str()), ("purr-team", "ws"));
        let (app, _d) = App::for_test();
        let bot = WsBot {
            id: "mali".into(),
            name: "Mali".into(),
            cwd: "/home/ann/team/mali".into(),
            engine: Some("omp".into()),
            ..Default::default()
        };
        let w = Workspace {
            id: "purr".into(),
            name: "Purr".into(),
            kind: "team".into(),
            source: Source { kind: "manual".into(), path: "".into() },
            bots: vec![bot],
            ..Default::default()
        };
        save(&app, &w).unwrap();
        assert_eq!(get(&app, "purr").unwrap().bots[0].session.as_deref(), Some("purr"));
        assert_eq!(list(&app)[0]["bots"], 1);
        assert_eq!(for_path(&app, "/home/ann/team/mali/", None).unwrap().bot.id, "mali");
        assert!(for_path(&app, "/elsewhere", None).is_none());
    }
}
