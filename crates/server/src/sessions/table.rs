//! The Sessions page's table: every session with whose it is, and which project and folder it ran in. Made from the list
//! and `origins.json` alone; no transcript is read here.
//!
//! - **who**: the person who owns it, else who started it, else `you` (a person at this computer) or `agent · <via>`; `-`
//!   when purrclaws has no record;
//! - **project**: the repository's root: the folder cut before `/wt/`, `/.claude/worktrees/` or `/.purrbot-users/`;
//! - **folder**: what is left after it, or `(root)`.

use std::sync::Arc;

use serde::Serialize;

use super::index::Row;
use super::origin::{self, Origin};
use crate::App;

/// Folders that hold copies of a repository inside it.
const NESTS: [&str; 3] = ["/wt/", "/.claude/worktrees/", "/.purrbot-users/"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Place {
    pub project: String,
    pub project_name: String,
    pub folder: String,
}

/// A session's folder as project and folder inside it.
pub fn place_of(cwd: &str) -> Place {
    let place = |project: &str, folder: String| {
        let name = project.rsplit('/').find(|p| !p.is_empty()).unwrap_or(project);
        Place { project: project.into(), project_name: name.into(), folder }
    };
    if cwd.is_empty() {
        return Place { project: String::new(), project_name: "-".into(), folder: "(root)".into() };
    }
    let clean = match cwd.trim_end_matches('/') {
        "" => "/",
        c => c,
    };
    for nest in NESTS {
        if let Some(at) = clean.find(nest).filter(|at| *at > 0) {
            let first = clean[at + nest.len()..].split('/').next().unwrap_or_default();
            return place(&clean[..at], format!("{}{first}", &nest[1..]));
        }
    }
    place(clean, "(root)".into())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Whose {
    pub who: String,
    /// owner | human | agent | unknown
    pub who_kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
}

pub fn whose(o: Option<&Origin>) -> Whose {
    let Some(o) = o else { return Whose { who: "-".into(), who_kind: "unknown", via: None } };
    let via = o.via.clone().filter(|v| !v.is_empty());
    let (who, who_kind) = if let Some(owner) = o.owner.clone().filter(|w| !w.is_empty()) {
        (owner, "owner")
    } else if o.origin == "human" {
        (o.by.clone().filter(|b| !["", "local", "pair"].contains(&b.as_str())).unwrap_or_else(|| "you".into()), "human")
    } else {
        (via.as_ref().map_or_else(|| "agent".into(), |v| format!("agent · {v}")), "agent")
    };
    Whose { who, who_kind, via }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TableRow {
    pub session_id: String,
    pub title: String,
    #[serde(flatten)]
    pub whose: Whose,
    #[serde(flatten)]
    pub place: Place,
    pub cwd: String,
    pub engine: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_at: Option<u64>,
    pub last_modified: u64,
}

/// The page's rows, in the order given.
pub fn rows<'a>(app: &App, list: impl IntoIterator<Item = &'a Arc<Row>>) -> Vec<TableRow> {
    let origins = origin::all(app);
    list.into_iter()
        .map(|r| TableRow {
            session_id: r.session_id.clone(),
            title: r.title().into(),
            whose: whose(origins.get(&r.session_id)),
            place: place_of(&r.cwd),
            cwd: r.cwd.clone(),
            engine: r.engine.clone(),
            created_at: Some(r.created_at).filter(|t| *t > 0),
            last_modified: r.last_modified,
        })
        .collect()
}

/// A row of GET /api/sessions: who started it is read now, so it is never older than the list.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListRow {
    #[serde(flatten)]
    pub row: Arc<Row>,
    /// human | agent | unknown
    pub origin: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub human_at: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    /// its folder is not there any more; left out while it is
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gone: Option<bool>,
}

pub fn list_rows<'a>(app: &App, list: impl IntoIterator<Item = &'a Arc<Row>>) -> Vec<ListRow> {
    let origins = origin::all(app);
    list.into_iter()
        .map(|r| {
            let o = origins.get(&r.session_id);
            ListRow {
                row: r.clone(),
                origin: o.map_or("unknown", |o| o.origin.as_str()).into(),
                human_at: o.and_then(|o| o.human),
                owner: o.and_then(|o| o.owner.clone()),
                gone: app.sessions.index.is_gone(&r.cwd).then_some(true),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projects_and_folders() {
        let p = |cwd: &str| {
            let p = place_of(cwd);
            (p.project, p.project_name, p.folder)
        };
        let t = |a: &str, b: &str, c: &str| (a.to_string(), b.to_string(), c.to_string());
        assert_eq!(p("/home/ann/Code/demo/"), t("/home/ann/Code/demo", "demo", "(root)"));
        assert_eq!(p("/home/ann/Code/demo/wt/fix/web"), t("/home/ann/Code/demo", "demo", "wt/fix"));
        assert_eq!(p("/c/demo/.claude/worktrees/x"), t("/c/demo", "demo", ".claude/worktrees/x"));
        assert_eq!(p("/c/demo/.purrbot-users/mai"), t("/c/demo", "demo", ".purrbot-users/mai"));
        assert_eq!(p("/wt/x"), t("/wt/x", "x", "(root)"));
        assert_eq!((p("/"), p("")), (t("/", "/", "(root)"), t("", "-", "(root)")));
    }

    #[test]
    fn whose_it_is() {
        let o = |origin: &str, via: Option<&str>, by: Option<&str>, owner: Option<&str>| {
            let w = whose(Some(&Origin {
                origin: origin.into(),
                via: via.map(Into::into),
                by: by.map(Into::into),
                owner: owner.map(Into::into),
                ..Default::default()
            }));
            (w.who, w.who_kind)
        };
        assert_eq!(whose(None).who, "-");
        assert_eq!(o("human", Some("web"), Some("local"), None), ("you".into(), "human"));
        assert_eq!(o("human", None, Some("ann"), None), ("ann".into(), "human"));
        assert_eq!(o("agent", Some("cli"), None, None), ("agent · cli".into(), "agent"));
        assert_eq!(o("agent", None, None, None), ("agent".into(), "agent"));
        assert_eq!(o("agent", None, None, Some("mai")), ("mai".into(), "owner"));
    }
}
