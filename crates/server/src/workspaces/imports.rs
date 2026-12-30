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
//!
//! Its folder, sessions and rooms are never touched: a member keeps its id for as long as it is in the team.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::store::{Source, Workspace, WsBot};
use super::yaml::js;
use crate::App;
use crate::core::den::DenPath;
use crate::core::files;
use crate::http::Fail;

pub type Members = IndexMap<String, WsBot>;

/// What the source said at the last import, by bot id. `team`: the one team of a charter that was asked for.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub workspace: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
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

/// `next` (the file, just read) into `prev` (the workspace as the app has it); `base` is what the file said last time.
pub fn merge(prev: &Workspace, next: Workspace, base: &Members) -> Merged {
    let mut changes = Vec::new();
    let mut members = Members::new();
    let mut left: Vec<&WsBot> = prev.bots.iter().collect();
    let mut bots: Vec<WsBot> = Vec::new();
    for n in &next.bots {
        let at = left.iter().position(|b| b.id == n.id).or_else(|| left.iter().position(|b| folder(b) == folder(n)));
        let Some(p) = at.map(|i| left.remove(i)) else {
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
                    "soul" => format!("{name}: a new soul"),
                    _ => format!("{name}: {k} {} → {}", shown(k, app_has), shown(k, file_says)),
                });
            } else if was.as_ref().is_none_or(|w| plain(w, k) != file_says) {
                changes.push(format!("{name}: {k} stays as it was set in the app (the file says {})", shown(k, file_says)));
            }
        }
        bots.push(serde_json::from_value(Value::Object(b)).unwrap_or_else(|_| p.clone()));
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
        bots.push(p.clone());
    }
    Merged { ws: Workspace { id: prev.id.clone(), name: prev.name.clone(), bots, ..next }, changes, members }
}
