//! The team that comes with the app. `PURRBOT_CHARTER` points at a charter (`teams`); it is read at every start, so a
//! fresh install opens with a team, and a charter that was changed shows its change after a restart.
//!
//! Which folder is the charter: `PURRBOT_CHARTER` itself when it is a git repository of its own. When it is not (the one in
//! the image is read-only and has no history), the first start copies it to `~/charter` (`PURRBOT_CHARTER_HOME`), makes that
//! a repository, and uses the copy from then on: people change it there, "Add a member" commits to it, and a newer image
//! never writes over it.
//!
//! What a start does: with no workspace yet, every team of the charter is imported and its members' homes are made. Later
//! starts read the teams again; what somebody changed in the app stays (`imports`). A team whose workspace somebody deleted
//! stays deleted, and a server that already has teams of its own is left alone. Nothing here may stop the server: a charter
//! that cannot be read is said in the log and on the Team page, and the team stays as it was.

use std::path::Path;

use super::store::{self, Import};
use super::{git, imports, teams};
use crate::App;
use crate::http::Fail;

fn is_charter(dir: &str) -> bool {
    Path::new(dir).join("teams").exists()
}

// files and folders only, each with this person's own rights: a copy of read-only files must be one that can be edited
fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        if e.file_name() == ".git" {
            continue;
        }
        let (a, b) = (e.path(), to.join(e.file_name()));
        if a.is_dir() { copy_tree(&a, &b)? } else { std::fs::write(b, std::fs::read(a)?)? }
    }
    Ok(())
}

/// The charter folder this server uses for `from`: itself, or its copy (`true`: made just now).
pub fn take(from: &str, copy: &str) -> Result<(String, bool), Fail> {
    if !is_charter(from) {
        return Err(Fail::bad(format!("PURRBOT_CHARTER is {from}, which has no teams/ folder: point it at a charter (charter/README.md)")));
    }
    if Path::new(from).join(".git").exists() {
        return Ok((from.into(), false));
    }
    let to = Path::new(copy);
    let empty = std::fs::read_dir(to).map_or(true, |mut d| d.next().is_none());
    if empty {
        copy_tree(Path::new(from), to)?;
    } else if !is_charter(copy) {
        return Err(Fail::bad(format!(
            "{copy} is there already and is not a charter (no teams/ in it): move it away, or set PURRBOT_CHARTER_HOME to another folder"
        )));
    }
    if !to.join(".git").exists() {
        git::init(to, "The team charter that came with purrclaws\n")?;
    }
    Ok((copy.into(), empty))
}

/// Read the charter's teams into their workspaces, as a start does. What happened, one line each.
pub fn read(app: &App, dir: &str) -> Vec<String> {
    let found = teams::read(app, dir).teams;
    let all = imports::all(app);
    let mine: Vec<_> = all.iter().filter(|r| r.source.kind == "charter" && r.source.path == dir).collect();
    if mine.is_empty() && (!all.is_empty() || !store::all(app).is_empty()) {
        return vec![format!("{dir}: not read, this server has teams already (Workspaces > Import a team brings it in)")];
    }
    let bring = |team: Option<String>, name: String| {
        let req = Import { kind: "charter".into(), path: dir.into(), name: Some(name.clone()), save: true, team };
        match store::import(app, &req) {
            Err(e) => format!("{name}: not read, so the team is as it was. {e}"),
            Ok(done) => {
                let mut engines: Vec<&str> = Vec::new();
                for e in done.ws.bots.iter().filter_map(|b| b.engine.as_deref()) {
                    if !engines.contains(&e) {
                        engines.push(e);
                    }
                }
                let n = done.ws.bots.len();
                let on = if engines.is_empty() { String::new() } else { format!(" on {}", engines.join(", ")) };
                let what = match done.changes {
                    None => ", new here".into(),
                    Some(c) if c.is_empty() => ", nothing changed".into(),
                    Some(c) => format!("; {}", c.join("; ")),
                };
                format!("{}: {n} {}{on}{what}", done.ws.name, if n == 1 { "member" } else { "members" })
            }
        }
    };
    let mut out = Vec::new();
    for r in &mine {
        out.push(match store::get(app, &r.workspace) {
            None => format!("{}: its workspace was deleted here, so it stays away", r.team.as_ref().unwrap_or(&r.workspace)),
            Some(ws) => bring(r.team.clone(), ws.name),
        });
    }
    // a team file that was not there before
    if mine.iter().all(|r| r.team.is_some()) {
        for t in found.iter().filter(|t| !mine.iter().any(|r| r.team.as_ref() == Some(&t.name))) {
            let free = |n: &String| store::get(app, &store::id_for(n, dir)).is_none();
            let name = std::iter::once(t.name.clone()).chain((2..1000).map(|n| format!("{} {n}", t.name))).find(free);
            out.extend(name.map(|n| bring(Some(t.name.clone()), n)));
        }
    }
    if out.is_empty() {
        out.push(format!("{dir}: no team in it that can be read (POST /api/workspaces/check says what is wrong)"));
    }
    out
}

/// At the server's start, before it listens: the first page a person opens has the team. The two arguments are
/// `PURRBOT_CHARTER` and `PURRBOT_CHARTER_HOME`.
pub fn start(app: &App, charter: Option<&str>, home: Option<&str>) -> Vec<String> {
    let Some(from) = charter.map(str::trim).filter(|c| !c.is_empty()) else { return vec![] };
    let at = |s: &str| teams::expand(app, s).trim_end_matches('/').to_string();
    let from = at(from);
    let copy = at(home.map(str::trim).filter(|h| !h.is_empty()).unwrap_or("~/charter"));
    match take(&from, &copy) {
        Err(e) => vec![e.message],
        Ok((dir, made)) => {
            teams::set_in_use(app, Some(dir.clone()));
            let first = made.then(|| format!("{dir}: made from {from}, a git repository of its own"));
            first.into_iter().chain(read(app, &dir)).collect()
        }
    }
}
