//! Workspaces (teams) and their bots: one JSON file each in `workspaces/` of the data folder. Skeleton: the shapes, reading
//! and saving; importing, making and editing are issue #10.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::App;
use crate::core::files;
use crate::http::Fail;
use crate::sessions::keep::Sleep;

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
    /// who it is: added to the engine's system prompt in every turn of this bot
    #[serde(skip_serializing_if = "Option::is_none")]
    pub soul: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// the engine its turns run on; none: the folder's choice, then Settings'
    #[serde(skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
    pub cwd: String,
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
    names.iter().filter_map(|p| serde_json::from_slice::<Workspace>(&std::fs::read(p).ok()?).ok()).map(with_home).collect()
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

pub fn get(app: &App, id: &str) -> Option<Workspace> {
    serde_json::from_slice(&std::fs::read(file(app, id)).ok()?).ok().map(with_home)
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

/// The team member that lives in this folder and whose team file says how it sleeps.
pub fn member_in(app: &App, cwd: &str) -> Option<Found> {
    let clean = cwd.trim_end_matches('/');
    all(app).into_iter().find_map(|w| {
        let b = w.bots.iter().find(|b| b.sleep.is_some() && b.cwd.trim_end_matches('/') == clean)?;
        Some(Found { workspace: w.id.clone(), name: w.name.clone(), bot: b.clone() })
    })
}

/// The tag of a session a workspace's bot started.
pub fn session_tag(ws: &str, bot: &str) -> String {
    format!("purrbot:{ws}:{bot}")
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
