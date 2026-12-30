//! Pins, and what a person chose per folder (credentials, model, arguments, engine, permission): `prefs.json`.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::config::is_engine_name;
use crate::App;
use crate::core::files;
use crate::http::Fail;

type Texts = IndexMap<String, String>;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BotLook {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Prefs {
    pub pinned_sessions: Vec<String>,
    pub pinned_folders: Vec<String>,
    pub auth: Texts,
    pub model: Texts,
    pub args: Texts,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bots: Option<IndexMap<String, BotLook>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hidden_sessions: Option<Vec<String>>,
    /// folded away in the sidebar until the eye shows them; nothing is deleted
    #[serde(skip_serializing_if = "Option::is_none")]
    pub archived_sessions: Option<Vec<String>>,
    /// engine per folder
    #[serde(skip_serializing_if = "Option::is_none")]
    pub engine: Option<Texts>,
    /// permission per folder: default | acceptEdits | bypassPermissions (the hub's turns use it too)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub perm: Option<Texts>,
}

fn file(app: &App) -> std::path::PathBuf {
    app.settings.data("prefs.json")
}

pub fn read(app: &App) -> Prefs {
    files::read_json(&file(app))
}

/// A write MERGES into what is saved: a field the caller did not send keeps its value (a PUT with only `perm` once wiped
/// every pin). Every write first copies the old file to backups/prefs (the last 30 stay).
pub fn write(app: &App, input: &Value) -> Result<Prefs, Fail> {
    change(app, |_| input.clone())
}
/// The same for a value made from what is saved: nobody writes between the reading and the writing.
pub fn change(app: &App, input: impl FnOnce(&Prefs) -> Value) -> Result<Prefs, Fail> {
    let _saving = app.saving();
    let now = read(app);
    let input = input(&now);
    let f = file(app);
    if let Ok(old) = std::fs::read(&f) {
        let dir = app.settings.data("backups/prefs");
        let stamp = chrono::Utc::now().format("%Y-%m-%dT%H-%M-%S-%3fZ");
        if files::write(&dir.join(format!("prefs-{stamp}.json")), &old, false).is_ok() {
            let mut names: Vec<_> = std::fs::read_dir(&dir)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("prefs-")))
                .collect();
            names.sort();
            for p in names.iter().take(names.len().saturating_sub(30)) {
                let aside = dir.join(format!(".old-{}", p.file_name().unwrap_or_default().to_string_lossy()));
                let _ = std::fs::rename(p, aside); // set aside, not deleted
            }
        }
    }
    let mut all = serde_json::to_value(now).ok().and_then(|v| v.as_object().cloned()).unwrap_or_default();
    all.extend(input.as_object().cloned().unwrap_or_default());
    let next = clean(&all);
    files::write_json(&f, &next)?;
    Ok(next)
}

fn clean(o: &Map<String, Value>) -> Prefs {
    let cut = |s: &str, n: usize| s.chars().take(n).collect::<String>();
    let list = |k: &str| {
        let v: Vec<String> = o.get(k).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
        v[v.len().saturating_sub(2000)..].to_vec()
    };
    let texts = |k: &str| -> Texts {
        o.get(k)
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), cut(s, 2000))))
            .collect()
    };
    let look = |v: &Value, k: &str| v[k].as_str().map(|s| cut(s, 500));
    let mut perm = texts("perm");
    perm.retain(|_, v| ["default", "acceptEdits", "bypassPermissions"].contains(&v.as_str()));
    let mut engine = texts("engine");
    engine.retain(|_, v| is_engine_name(v));
    Prefs {
        pinned_sessions: list("pinnedSessions"),
        pinned_folders: list("pinnedFolders"),
        auth: texts("auth"),
        model: texts("model"),
        args: texts("args"),
        bots: Some(
            o.get("bots")
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
                .filter(|(_, v)| v.is_object())
                .map(|(k, v)| (k.clone(), BotLook { name: look(v, "name"), icon: look(v, "icon"), color: look(v, "color") }))
                .collect(),
        ),
        hidden_sessions: Some(list("hiddenSessions")),
        archived_sessions: Some(list("archivedSessions")),
        engine: Some(engine),
        perm: Some(perm),
    }
}

/// What this folder chose, by name of the choice.
pub fn engine_of(app: &App, cwd: &str) -> Option<String> {
    read(app).engine.and_then(|e| e.get(cwd).cloned())
}
/// The folder's permission now: its own, then Settings', then ask.
pub fn permission_of(app: &App, cwd: &str) -> String {
    read(app)
        .perm
        .and_then(|p| p.get(cwd).cloned())
        .or_else(|| super::config::read(app).default_permission)
        .unwrap_or_else(|| "default".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn writes_at_once_do_not_undo_each_other() {
        let (app, _d) = App::for_test();
        for _ in 0..20 {
            write(&app, &json!({ "pinnedFolders": [], "model": {} })).unwrap();
            std::thread::scope(|s| {
                s.spawn(|| write(&app, &json!({ "pinnedFolders": ["/a"] })).unwrap());
                s.spawn(|| write(&app, &json!({ "model": { "/a": "m" } })).unwrap());
            });
            let p = read(&app);
            assert_eq!((p.pinned_folders.len(), p.model.len()), (1, 1));
        }
    }

    #[test]
    fn a_write_merges_and_keeps_a_backup() {
        let (app, _d) = App::for_test();
        write(&app, &json!({ "pinnedSessions": ["a", 5, "b"], "engine": { "/x": "omp", "/y": "NOT OK" } })).unwrap();
        let p = write(&app, &json!({ "perm": { "/x": "bypassPermissions", "/y": "root" } })).unwrap();
        assert_eq!(p.pinned_sessions, ["a", "b"]);
        assert_eq!(p.engine.as_ref().unwrap().len(), 1);
        assert_eq!(p.perm.as_ref().unwrap().len(), 1);
        assert_eq!(read(&app), p);
        assert_eq!(std::fs::read_dir(app.settings.data("backups/prefs")).unwrap().count(), 1);
        assert_eq!((permission_of(&app, "/x").as_str(), permission_of(&app, "/z").as_str()), ("bypassPermissions", "default"));
    }
}
