//! Reading a team again (its charter or team file changed) without losing what somebody changed in the app.
//!
//! Beside each imported workspace purrclaws keeps what the file said at the last import: `workspaces/imports/<id>.json`.
//! With it, every field of every member has three values: what the file said then, what the app holds now, and what the
//! file says now. The rule (charter/README.md tells it to people):
//!
//! - nobody touched the field in the app: the file wins
//! - somebody changed it in the app: the app wins; the file's new word waits and is named in the changes
//! - a member that left the file leaves the team too, unless somebody changed it in the app
//! - a member that was added in the app stays; once the file has it too, they are one (found by its folder)
//! - the team got another name in the file: it is the same team, with its new name (`same_team`)
//!
//! Its folder, sessions and rooms are never touched: a member keeps its id for as long as it is in the team, and the
//! workspace keeps its own.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::store::{Source, TeamName, Workspace, WsBot};
use super::teams::Team;
use super::yaml::js;
use crate::App;
use crate::core::den::DenPath;
use crate::core::files;
use crate::http::Fail;

pub type Members = IndexMap<String, WsBot>;

/// What the source said at the last import, by bot id. `team`: the one team of a charter that was asked for, and the
/// `file` in teams/ it stands in.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub workspace: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    pub source: Source,
    pub at: String,
    pub members: Members,
}

fn dir(app: &App) -> DenPath {
    app.settings.data("workspaces/imports")
}
pub fn read(app: &App, id: &str) -> Option<Record> {
    serde_json::from_slice(&files::read(&dir(app).join(format!("{id}.json"))).ok()?).ok()
}
/// Every import this server remembers, also of a workspace somebody deleted since.
pub fn all(app: &App) -> Vec<Record> {
    let names = dir(app).list().into_iter().filter_map(|p| Some(p.file_name()?.to_string_lossy().into_owned()));
    let mut ids: Vec<String> = names.filter_map(|n| n.strip_suffix(".json").map(String::from)).collect();
    ids.sort();
    ids.iter().filter_map(|id| read(app, id)).collect()
}
pub fn write(app: &App, r: &Record) -> Result<(), Fail> {
    Ok(files::write_json(&dir(app).join(format!("{}.json", r.workspace)), r)?)
}

/// The team of a charter that an import was of, whatever it is called there now. A team is known by its file: people change
/// its name first of all. Without that file, by its name; and when somebody gave the file and the team new names in one go,
/// by who is in it, unless another workspace has that team.
pub fn same_team<'a>(app: &App, teams: &'a [Team], r: &Record) -> Option<&'a Team> {
    let by_name = || teams.iter().find(|t| Some(&t.name) == r.team.as_ref());
    let known = teams.iter().find(|t| Some(&t.file) == r.file.as_ref()).or_else(by_name);
    // its file is still there and cannot be read now (a mistake in it): then it is that one, not somebody who looks like it
    let there = |f: &String| Path::new(&r.source.path).join("teams").join(f).exists();
    if known.is_some() || r.file.as_ref().is_some_and(there) {
        return known;
    }
    let homes: HashSet<&str> = r.members.values().map(folder).collect();
    let others: Vec<Record> = all(app).into_iter().filter(|o| o.workspace != r.workspace && o.source.path == r.source.path).collect();
    let taken = |t: &Team| others.iter().any(|o| o.file.as_ref() == Some(&t.file) || o.team.as_ref() == Some(&t.name));
    let lives_here = |t: &Team| t.members.iter().filter_map(|m| m.body.as_deref()).any(|b| homes.contains(b.trim_end_matches('/')));
    teams.iter().find(|t| !taken(t) && lives_here(t))
}

// the fields a file says something about; the rest of a bot (its id, its main session) is the app's own
const FIELDS: [&str; 17] = [
    "name", "title", "aliases", "team", "chief", "soul", "engine", "model", "cwd", "machine", "token", "session", "tokenRef", "stateDir",
    "discord", "sleep", "quietMin",
];

// nothing, "", false and an empty list are the same: the file does not say
fn plain<'a>(b: &'a Map<String, Value>, k: &str) -> &'a Value {
    match b.get(k) {
        Some(Value::String(s)) if s.is_empty() => &Value::Null,
        Some(Value::Array(a)) if a.is_empty() => &Value::Null,
        Some(Value::Bool(false)) | None => &Value::Null,
        Some(v) => v,
    }
}
fn shown(k: &str, v: &Value) -> String {
    match v {
        Value::Null => "nothing".into(),
        _ if k == "soul" => "another soul".into(),
        Value::Array(a) => a.iter().map(js).collect::<Vec<_>>().join(", "),
        v => format!("\"{}\"", js(v)),
    }
}
fn fields(b: &WsBot) -> Map<String, Value> {
    match serde_json::to_value(b) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    }
}
fn folder(b: &WsBot) -> &str {
    b.cwd.trim_end_matches('/')
}

pub struct Merged {
    pub ws: Workspace,
    pub changes: Vec<String>,
    /// what the file says now, by the ids the members keep
    pub members: Members,
}

// Who is who: everybody by the name in the charter first, the others by their folder, and last by the id. The id says
// nothing about two members of a charter: names without English letters are "cats" and "cats-2" by their place in the file
fn pairs<'a>(prev: &'a [WsBot], next: &[WsBot]) -> (HashMap<usize, &'a WsBot>, Vec<&'a WsBot>) {
    let rules: [fn(&WsBot, &WsBot) -> bool; 4] = [
        |n, b| n.member.is_some() && b.member == n.member && b.team == n.team,
        |n, b| n.member.is_some() && b.member == n.member, // the team has another name now
        |n, b| folder(b) == folder(n),
        |n, b| b.id == n.id && !(b.member.is_some() && n.member.is_some()),
    ];
    let mut left: Vec<&WsBot> = prev.iter().collect();
    let mut who = HashMap::new();
    for same in rules {
        for (i, n) in next.iter().enumerate() {
            if !who.contains_key(&i)
                && let Some(at) = left.iter().position(|b| same(n, b))
            {
                who.insert(i, left.remove(at));
            }
        }
    }
    (who, left)
}
fn only(teams: &[TeamName]) -> Option<&TeamName> {
    if let [one] = teams { Some(one) } else { None }
}

/// `next` (the file, just read) into `prev` (the workspace as the app has it); `base` is what the file said last time.
pub fn merge(prev: &Workspace, next: Workspace, base: &Members) -> Merged {
    let mut changes = Vec::new();
    let mut members = Members::new();
    let mut bots: Vec<WsBot> = Vec::new();
    let one_team = only(&next.teams);
    if let (Some(had), Some(has)) = (only(&prev.teams), one_team) {
        if had.name != has.name {
            changes.push(format!("the team is called \"{}\" now (it was \"{}\")", has.name, had.name));
        }
        if had.brief.as_deref().unwrap_or_default() != has.brief.as_deref().unwrap_or_default() {
            changes.push("a new purpose".into());
        }
    }
    let (who, left) = pairs(&prev.bots, &next.bots);
    for (i, n) in next.bots.iter().enumerate() {
        let Some(p) = who.get(&i) else {
            let mut id = n.id.clone();
            while prev.bots.iter().chain(&bots).any(|b| b.id == id) {
                id += "-2";
            }
            let b = WsBot { id: id.clone(), ..n.clone() };
            changes.push(format!("{} joined", n.name));
            members.insert(id, b.clone());
            bots.push(b);
            continue;
        };
        members.insert(p.id.clone(), WsBot { id: p.id.clone(), ..n.clone() });
        let was = base.get(&p.id).map(fields);
        let (mine, theirs) = (fields(p), fields(n));
        let mut b = mine.clone();
        b.insert("member".into(), json!(n.member));
        for k in FIELDS {
            let (app_has, file_says) = (plain(&mine, k), plain(&theirs, k));
            if app_has == file_says {
                continue;
            }
            let name = js(&b["name"]);
            // a member the file never named (added in the app) keeps what it has; what it has not comes from the file
            let kept = was.as_ref().map_or(!app_has.is_null(), |w| app_has != plain(w, k));
            if !kept {
                match theirs.get(k) {
                    Some(v) => drop(b.insert(k.into(), v.clone())),
                    None => drop(b.shift_remove(k)),
                }
                let name = js(&b["name"]);
                changes.push(match k {
                    "team" if one_team.is_some() => continue, // said once, for the team
                    "soul" => format!("{name}: a new soul"),
                    _ => format!("{name}: {k} {} → {}", shown(k, app_has), shown(k, file_says)),
                });
            } else if was.as_ref().is_none_or(|w| plain(w, k) != file_says) {
                changes.push(format!("{name}: {k} stays as it was set in the app (the file says {})", shown(k, file_says)));
            }
        }
        bots.push(serde_json::from_value(Value::Object(b)).unwrap_or_else(|_| (*p).clone()));
    }
    for p in left {
        let was = base.get(&p.id).map(fields);
        let mine = fields(p);
        if was.as_ref().is_some_and(|w| FIELDS.iter().all(|k| plain(&mine, k) == plain(w, k))) {
            changes.push(format!("{} left the team (its folder {} stays)", p.name, p.cwd));
            continue;
        }
        if was.is_some() {
            // said once: from now on it is a member of the app's own
            changes.push(format!("{} is not in the file any more; it stays, because it was changed in the app", p.name));
        }
        let mut p = p.clone();
        // it is in the team under its new name too: who else is in it (AGENTS.md) goes by that
        if let (Some(had), Some(has)) = (only(&prev.teams), one_team)
            && p.team.as_ref() == Some(&had.name)
        {
            p.team = Some(has.name.clone());
        }
        bots.push(p);
    }
    Merged { ws: Workspace { id: prev.id.clone(), bots, ..next }, changes, members }
}
