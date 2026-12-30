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
use std::time::{Duration, Instant, SystemTime};

use super::imports::Record;
use super::store::{self, Import, Source};
use super::{git, imports, teams};
use crate::App;
use crate::core::den::{self, DenPath, Place};
use crate::core::files::{self, read_small};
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
        if a.is_dir() { copy_tree(&a, &b)? } else { std::fs::write(b, read_small(&a, 64 << 20)?)? }
    }
    Ok(())
}

// A server may be stopped in the middle of its first start, and half a charter must never be taken for the whole one. So
// the copy is made in PART, with its first commit; READY is the name it gets when it is complete; then it moves up. (All
// of it inside the folder: that may be a disk of its own, with nothing writable beside it.) The Bun server does the same with the same names: a start
// that one of them did not finish, the other one does.
const PART: &str = ".purrclaws-part";
const READY: &str = ".purrclaws-ready";

fn make_copy(from: &Path, to: &Path) -> Result<(), Fail> {
    let (part, ready) = (to.join(PART), to.join(READY));
    if !ready.exists() {
        if part.exists() {
            std::fs::remove_dir_all(&part)?; // ours, and half
        }
        copy_tree(from, &part)?;
        let _ = history(&part); // a team can be read without it; `take` asks again, and says what is wrong
        std::fs::rename(&part, &ready)?;
    }
    for e in std::fs::read_dir(&ready)? {
        let e = e?;
        std::fs::rename(e.path(), to.join(e.file_name()))?;
    }
    Ok(std::fs::remove_dir(&ready)?)
}

const FIRST: &str = "The team charter that came with purrclaws\n";

// The folder's own repository with everything in it committed: its own, because a home folder can be a repository too. A
// team can be read without it: what needs it says so when somebody asks (Add a member, the commit beside the files)
fn history(dir: &Path) -> Result<(), Fail> {
    if git::has_commit(dir) { Ok(()) } else { git::init(dir, FIRST) }
}

/// The charter folder this server uses.
#[derive(Debug, PartialEq)]
pub struct Taken {
    pub dir: String,
    /// it is a copy, made just now
    pub made: bool,
    /// what is wrong with the folder, which does not keep its teams from being read
    pub trouble: Option<String>,
}
/// `from` itself, or its copy, made when it is not there yet.
pub fn take(from: &str, copy: &str) -> Result<Taken, Fail> {
    if !is_charter(from) {
        return Err(Fail::bad(format!("PURRBOT_CHARTER is {from}, which has no teams/ folder: point it at a charter (charter/README.md)")));
    }
    if Path::new(from).join(".git").exists() {
        return Ok(Taken { dir: from.into(), made: false, trouble: None });
    }
    let to = Path::new(copy);
    let made = to.join(READY).exists() || std::fs::read_dir(to).map_or(true, |d| d.flatten().all(|e| e.file_name() == PART));
    if made {
        make_copy(Path::new(from), to).map_err(|e| Fail::bad(format!("{copy}: the charter could not be copied there: {e}")))?;
    } else if !is_charter(copy) {
        return Err(Fail::bad(format!(
            "{copy} is there already and is not a charter (no teams/ in it): move it away, or set PURRBOT_CHARTER_HOME to another folder"
        )));
    }
    let why = history(to).err();
    let trouble = why.map(|e| format!("{copy} has no history, so nobody can add a member on the page: {}", e.message));
    Ok(Taken { dir: copy.into(), made, trouble })
}

/// Read the charter's teams into their workspaces, as a start does. What happened, one line each.
pub fn read(app: &App, dir: &str) -> Vec<String> {
    let found = teams::read(app, dir).teams;
    let all = imports::all(app);
    let ours = |s: &Source| s.kind == "charter" && s.path == dir;
    let mut mine: Vec<Record> = all.iter().filter(|r| ours(&r.source)).cloned().collect();
    // a team of this charter without a record of its import: the start that brought it was cut off before it wrote one
    for w in store::all(app).into_iter().filter(|w| ours(&w.source) && !all.iter().any(|r| r.workspace == w.id)) {
        let team = if let [one] = w.teams.as_slice() { Some(one.name.clone()) } else { None };
        mine.push(Record { workspace: w.id, team, source: w.source, ..Default::default() });
    }
    if mine.is_empty() && (!all.is_empty() || !store::all(app).is_empty()) {
        return vec![format!("{dir}: not read, this server has teams already (Workspaces > Import a team brings it in)")];
    }
    // `into`: a workspace that is there; else `team` is new here and gets one called `called`
    let bring = |into: Option<&String>, team: Option<String>, called: String| {
        let name = into.is_none().then(|| called.clone());
        let req = Import { kind: "charter".into(), path: dir.into(), name, save: true, team, workspace: into.cloned() };
        let done = match store::import(app, &req) {
            Err(e) => return format!("{called}: not read, so the team is as it was. {e}"),
            Ok(done) => done,
        };
        let mut engines: Vec<&str> = Vec::new();
        for e in done.ws.bots.iter().filter_map(|b| b.engine.as_deref()) {
            if !engines.contains(&e) {
                engines.push(e);
            }
        }
        let n = done.ws.bots.len();
        let on = if engines.is_empty() { String::new() } else { format!(" on {}", engines.join(", ")) };
        let news: String = done.changes.iter().flatten().map(|c| format!("; {c}")).collect();
        let what = if into.is_none() {
            ", new here"
        } else if news.is_empty() {
            ", nothing changed"
        } else {
            ""
        };
        format!("{}: {n} {}{on}{what}{news}", done.ws.name, if n == 1 { "member" } else { "members" })
    };
    let mut out = Vec::new();
    for r in &mine {
        out.push(match store::get(app, &r.workspace) {
            None => format!("{}: its workspace was deleted here, so it stays away", r.team.as_ref().unwrap_or(&r.workspace)),
            Some(ws) => bring(Some(&ws.id), r.team.clone(), ws.name),
        });
    }
    // a team file that was not there before
    if mine.iter().all(|r| r.team.is_some()) {
        let known: Vec<&str> = mine.iter().filter_map(|r| imports::same_team(app, &found, r)).map(|t| t.file.as_str()).collect();
        for t in found.iter().filter(|t| !known.contains(&t.file.as_str())) {
            let free = |n: &String| store::get(app, &store::id_for(n, dir)).is_none();
            let name = std::iter::once(t.name.clone()).chain((2..1000).map(|n| format!("{} {n}", t.name))).find(free);
            out.extend(name.map(|n| bring(None, Some(t.name.clone()), n)));
        }
    }
    if out.is_empty() {
        out.push(format!("{dir}: no team in it that can be read (POST /api/workspaces/check says what is wrong)"));
    }
    out
}

// Two servers that start on one home at the same moment would make the copy into each other's hands: the second waits
// until the first is done (a tenth of a second). A server killed in between leaves its lock: older than this it is nobody's.
// The Bun server holds the same folder
const LOCK_MAX: Duration = Duration::from_secs(5);
struct Lock(DenPath);
impl Lock {
    fn take(dir: DenPath) -> std::io::Result<Self> {
        if let Some(up) = dir.path().parent() {
            den::inside(|| std::fs::create_dir_all(up))?;
        }
        let since = Instant::now();
        loop {
            match den::inside(|| std::fs::create_dir(dir.path())) {
                Ok(()) => return Ok(Self(dir)),
                Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => return Err(e),
                Err(_) => {}
            }
            let made = files::metadata(&dir).and_then(|m| m.modified()).ok();
            let age = made.and_then(|t| SystemTime::now().duration_since(t).ok()).unwrap_or_default();
            if age > LOCK_MAX || since.elapsed() > LOCK_MAX {
                match den::inside(|| std::fs::remove_dir_all(dir.path())) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
                    _ => continue,
                }
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}
impl Drop for Lock {
    fn drop(&mut self) {
        let _ = den::inside(|| std::fs::remove_dir_all(self.0.path()));
    }
}

/// At the server's start, before it listens: the first page a person opens has the team. The two arguments are
/// `PURRBOT_CHARTER` and `PURRBOT_CHARTER_HOME`.
pub fn start(app: &App, charter: Option<&str>, home: Option<&str>) -> Vec<String> {
    let Some(from) = charter.map(str::trim).filter(|c| !c.is_empty()) else { return vec![] };
    let at = |s: &str| {
        let s = teams::expand(app, s);
        let whole = std::path::absolute(&s).map(|p| p.to_string_lossy().into_owned()).unwrap_or(s);
        whole.trim_end_matches('/').to_string()
    };
    let from = at(from);
    let copy = at(home.map(str::trim).filter(|h| !h.is_empty()).unwrap_or("~/charter"));
    let _one = match Lock::take(app.settings.data("charter.lock")) {
        Ok(l) => l,
        Err(e) => return vec![format!("{from}: not read, the data folder cannot be written: {e}")],
    };
    match take(&from, &copy) {
        Err(e) => vec![e.message],
        Ok(t) => {
            teams::set_in_use(app, Some(t.dir.clone()));
            let own = if t.trouble.is_none() { ", a git repository of its own" } else { "" };
            let first = t.made.then(|| format!("{}: made from {from}{own}", t.dir));
            first.into_iter().chain(t.trouble).chain(read(app, &t.dir)).collect()
        }
    }
}
