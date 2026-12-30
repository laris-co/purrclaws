//! Who started a session, and who last spoke in it: `origins.json`. A turn says it is a person's (`human`: the web page, a
//! phone) or a program's (`agent`: the CLI, rooms, the hub). The first turn fixes it; `human` / `agent` are the last time
//! each spoke. `owner` is the signed-in person a session belongs to: they and the admins see it, nobody else.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::App;
use crate::core::debug::now_ms;
use crate::core::den::DenPath;
use crate::core::files;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Where {
    pub cwd: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ws: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bot: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Origin {
    /// human | agent
    pub origin: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
    pub at: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub human: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    /// who ran the first turn: a login, or local / pair
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    #[serde(rename = "where", skip_serializing_if = "Option::is_none")]
    pub at_where: Option<Where>,
}

type All = Arc<HashMap<String, Origin>>;

/// The file as last read (the session list asks for every row at each look), and the lock of its writers.
#[derive(Default)]
pub struct Origins {
    cache: Mutex<Option<(SystemTime, u64, All)>>,
    writing: Mutex<()>,
}

fn file(app: &App) -> DenPath {
    app.settings.data("origins.json")
}

pub fn all(app: &App) -> All {
    let Ok(m) = files::metadata(&file(app)) else { return Arc::default() };
    let version = (m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len());
    let mut c = app.origins.cache.lock().unwrap_or_else(|p| p.into_inner());
    if let Some((t, n, v)) = c.as_ref()
        && (*t, *n) == version
    {
        return v.clone();
    }
    let v: All = Arc::new(files::read_json(&file(app)));
    *c = Some((version.0, version.1, v.clone()));
    v
}

// read, change, write: one at a time, and the next reader reads the file again
fn change<T>(app: &App, f: impl FnOnce(&mut HashMap<String, Origin>) -> T) -> T {
    let _one = app.origins.writing.lock().unwrap_or_else(|p| p.into_inner());
    let mut v: HashMap<String, Origin> = files::read_json(&file(app));
    let out = f(&mut v);
    if let Err(e) = files::write_json(&file(app), &v) {
        app.log.add("origins.error", None, json!({ "message": e.to_string() }));
    }
    *app.origins.cache.lock().unwrap_or_else(|p| p.into_inner()) = None;
    out
}

fn via_ok(v: &str) -> bool {
    let first = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    v.len() <= 40 && v.bytes().next().is_some_and(first) && v.bytes().all(|b| first(b) || b":_-".contains(&b))
}

/// One turn (or one message) into a session. `human`: a person typed it. `by` counts only when the entry is new.
pub fn note(app: &App, id: &str, human: bool, via: Option<&str>, by: Option<&str>) {
    if !purr_engine::is_session_id(id) {
        return;
    }
    let now = now_ms();
    change(app, |all| {
        let e = all.entry(id.into()).or_insert_with(|| Origin {
            origin: if human { "human" } else { "agent" }.into(),
            at: now,
            via: via.filter(|v| via_ok(v)).map(String::from),
            by: by.filter(|b| !b.is_empty() && b.len() <= 200).map(String::from),
            ..Default::default()
        });
        *(if human { &mut e.human } else { &mut e.agent }) = Some(now);
    });
}

/// A fork is a new id with the same story: it keeps the original's origin, and whoever forked it spoke last.
pub fn copy(app: &App, from: &str, to: &str, human: bool, via: Option<&str>) {
    change(app, |all| {
        if let Some(mut e) = all.get(from).cloned() {
            e.at = now_ms();
            all.insert(to.into(), e);
        }
    });
    note(app, to, human, via, None);
}

/// A person's new chat is theirs. Set once, never changed.
pub fn note_owner(app: &App, id: &str, login: &str, at: Where) {
    if !purr_engine::is_session_id(id) || login.is_empty() {
        return;
    }
    change(app, |all| {
        let e = all.entry(id.into()).or_insert_with(|| Origin { origin: "human".into(), at: now_ms(), ..Default::default() });
        if e.owner.is_none() {
            e.owner = Some(login.into());
            e.at_where = Some(at);
        }
    });
}

pub fn owner_of(app: &App, id: &str) -> Option<String> {
    all(app).get(id)?.owner.clone()
}
pub fn owned_where(app: &App, id: &str) -> Option<Where> {
    all(app).get(id)?.at_where.clone()
}

/// The fields a session's row carries.
pub fn fields(app: &App, id: &str) -> Map<String, Value> {
    let mut m = Map::new();
    match all(app).get(id) {
        None => drop(m.insert("origin".into(), json!("unknown"))),
        Some(e) => {
            m.insert("origin".into(), json!(e.origin));
            if let Some(h) = e.human {
                m.insert("humanAt".into(), json!(h));
            }
            if let Some(o) = &e.owner {
                m.insert("owner".into(), json!(o));
            }
        }
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;
    const A: &str = "11111111-2222-3333-4444-555555555555";
    const B: &str = "aaaaaaaa-2222-3333-4444-555555555555";

    #[test]
    fn the_first_turn_fixes_the_origin_and_the_owner() {
        let (app, _d) = App::for_test();
        assert_eq!(fields(&app, A)["origin"], "unknown");
        note(&app, A, false, Some("cli"), Some("local"));
        note(&app, A, true, Some("web"), Some("ann"));
        let e = all(&app)[A].clone();
        assert_eq!((e.origin.as_str(), e.via.as_deref(), e.by.as_deref()), ("agent", Some("cli"), Some("local")));
        assert!(e.human.is_some() && e.agent.is_some());
        note_owner(&app, A, "ann", Where { cwd: "/x".into(), ..Default::default() });
        note_owner(&app, A, "bob", Where::default());
        assert_eq!(owner_of(&app, A).as_deref(), Some("ann"));
        copy(&app, A, B, true, Some("NOT OK"));
        assert_eq!((all(&app)[B].origin.as_str(), owner_of(&app, B).as_deref()), ("agent", Some("ann")));
        note(&app, "../x", true, None, None);
        assert_eq!(all(&app).len(), 2);
    }
}
