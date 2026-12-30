//! herdr's spaces (GET /api/spaces): every space of this machine with its checkout, branch and uncommitted files, its panes
//! and the memory each holds (the pane's shell and everything under it), the worktrees no open space shows, and who else
//! holds memory on this machine.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use futures::StreamExt;
use herdr_sdk::{Pane, Workspace};
use serde::Serialize;

use super::procs::{self, Proc};
use super::{map, panes};
use crate::App;
use crate::core::debug::now_ms;
use crate::core::git::{self, Checkout};

/// How long counting the uncommitted files of one checkout may take; then none are said.
const COUNT_FOR: Duration = Duration::from_secs(6);

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpacePane {
    pub pane: String,
    /// `None`: a plain shell
    pub agent: Option<String>,
    pub status: String,
    pub session_id: String,
    pub rss_mb: u64,
    /// the biggest program in it
    pub top: String,
    pub parts: Vec<procs::Part>,
    /// the agent's own process; 0: none
    pub pid: u32,
    pub agent_mb: u64,
    pub cwd: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Space {
    pub hsession: String,
    pub id: String,
    pub label: String,
    /// empty: not in a git checkout
    pub repo: String,
    pub checkout: String,
    /// a linked worktree, not the main checkout
    pub linked: bool,
    /// the main checkout: a linked worktree's space stands under that one's
    pub root: String,
    pub number: u32,
    pub status: String,
    pub branch: String,
    /// uncommitted files
    pub dirty: usize,
    pub panes: Vec<SpacePane>,
    pub rss_mb: u64,
}

/// A worktree on disk of a repository that has an open space, with no open space of its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Closed {
    pub repo: String,
    pub path: String,
    pub branch: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Outside {
    pub pid: u32,
    pub rss_mb: u64,
    pub cmd: String,
}

/// Processes of one kind in one place.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Group {
    pub what: String,
    /// `<herdr session> <pane>`, or `outside herdr`
    #[serde(rename = "where")]
    pub at: String,
    pub rss_mb: u64,
    pub n: usize,
    pub pids: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Spaces {
    pub at: u64,
    pub spaces: Vec<Space>,
    pub closed: Vec<Closed>,
    /// agents and their servers no pane holds, the biggest first
    pub outside: Vec<Outside>,
    /// the whole machine by what and where, the biggest first
    pub top: Vec<Group>,
    pub total_mb: u64,
    /// why there are no spaces
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

// one herdr session, with the pid of every pane's shell
struct Read {
    part: map::Part,
    panes: Vec<(Pane, u32)>,
}

async fn read(app: &App, mut part: map::Part) -> Option<Read> {
    let herdr = &panes::client(app, &part.name).ok()?;
    let shell = |p: Pane| async move {
        let pid = herdr.running(&p.pane_id).await.ok().and_then(|r| r.shell_pid).unwrap_or(0);
        (p, pid)
    };
    let all = std::mem::take(&mut part.panes);
    let panes = futures::stream::iter(all).map(shell).buffered(8).collect().await;
    Some(Read { part, panes })
}

/// GET /api/spaces.
pub async fn list(app: &Arc<App>) -> Spaces {
    let (parts, note) = tokio::join!(map::everyone(app, false), map::why_empty(app));
    let read: Vec<Read> = futures::future::join_all(parts.into_iter().map(|p| read(app, p))).await.into_iter().flatten().collect();
    // from here on it is reading the disk and the list of processes
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let count_for = app.settings.limit(COUNT_FOR);
    let work = tokio::task::spawn_blocking(move || put_together(&read, &procs::all(), &flag, count_for));
    let _ended = StopOnDrop(stop);
    let (spaces, closed, outside, top) = work.await.unwrap_or_default();
    Spaces { at: now_ms(), spaces, closed, outside, top, total_mb: procs::total_mb(), note }
}

/// Whoever asked hung up: nobody needs the files counted.
struct StopOnDrop(Arc<AtomicBool>);
impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

type Found = (Vec<Space>, Vec<Closed>, Vec<Outside>, Vec<Group>);

fn put_together(read: &[Read], procs: &[Proc], stop: &Arc<AtomicBool>, count_for: Duration) -> Found {
    let mut held: HashMap<u32, String> = HashMap::new();
    let mut spaces = vec![];
    let mut repos: BTreeMap<PathBuf, (String, Checkout)> = BTreeMap::new();
    for r in read {
        for w in &r.part.spaces {
            let mine: Vec<_> = r.panes.iter().filter(|(p, _)| p.workspace_id == w.workspace_id).collect();
            let mut s = checked_out(w, mine.first().and_then(|(p, _)| p.cwd.as_deref()));
            s.hsession.clone_from(&r.part.name);
            for (p, shell) in mine {
                let agent = r.part.agents.iter().find(|a| a.pane == p.pane_id);
                let (kb, pids) = if *shell == 0 { (0, HashSet::new()) } else { procs::tree(procs, *shell) };
                held.extend(pids.iter().map(|pid| (*pid, format!("{} {}", r.part.name, p.pane_id))));
                let kind = agent.map(|a| a.kind.clone());
                let (pid, agent_mb) = procs::agent(procs, &pids, kind.as_deref());
                s.rss_mb += procs::mb(kb);
                s.panes.push(SpacePane {
                    pane: p.pane_id.clone(),
                    status: agent.map_or("shell".into(), |a| a.status.clone()),
                    session_id: agent.and_then(|a| a.session.clone()).unwrap_or_default(),
                    rss_mb: procs::mb(kb),
                    top: kind.clone().unwrap_or_else(|| procs::top(procs, &pids, *shell)),
                    parts: procs::parts(procs.iter().filter(|x| pids.contains(&x.pid) && x.pid != *shell)),
                    pid,
                    agent_mb,
                    cwd: p.cwd.clone().unwrap_or_default(),
                    agent: kind,
                });
            }
            if let Some(c) = git::checkout(Path::new(&s.checkout)).filter(|_| !s.repo.is_empty()) {
                repos.entry(real(&c.common)).or_insert_with(|| (s.repo.clone(), c));
            }
            spaces.push(s);
        }
    }
    count_changes(&mut spaces, stop, count_for);
    spaces.sort_by(|a, b| a.hsession.cmp(&b.hsession).then(a.number.cmp(&b.number)));

    let open: HashSet<PathBuf> = spaces.iter().map(|s| real(Path::new(&s.checkout))).collect();
    let mut closed = vec![];
    for (repo, c) in repos.values() {
        for (path, branch) in worktrees(c) {
            if path.is_dir() && !open.contains(&real(&path)) {
                closed.push(Closed { repo: repo.clone(), path: path.to_string_lossy().into_owned(), branch });
            }
        }
    }
    (spaces, closed, outside(procs, &held), groups(procs, &held))
}

fn real(p: &Path) -> PathBuf {
    p.canonicalize().unwrap_or_else(|_| p.into())
}
fn text(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// A space with what git says of its folder: herdr knows the checkout of a space it opened on one, for the others the
/// first pane's folder is asked.
fn checked_out(w: &Workspace, first: Option<&str>) -> Space {
    let folder = w.worktree.as_ref().map(|t| t.checkout_path.as_str()).or(first).unwrap_or_default();
    let mut s = Space {
        hsession: String::new(),
        id: w.workspace_id.clone(),
        label: w.label.clone(),
        repo: w.worktree.as_ref().map(|t| t.repo_name.clone()).unwrap_or_default(),
        checkout: folder.into(),
        linked: w.worktree.as_ref().is_some_and(|t| t.is_linked_worktree),
        root: w.worktree.as_ref().map(|t| t.repo_root.clone()).filter(|r| !r.is_empty()).unwrap_or_else(|| folder.into()),
        number: w.number,
        status: w.status.to_string(),
        branch: String::new(),
        dirty: 0,
        panes: vec![],
        rss_mb: 0,
    };
    let Some(c) = Some(folder).filter(|f| f.starts_with('/')).and_then(|f| git::checkout(Path::new(f))) else { return s };
    s.branch = c.branch().filter(|b| b != "detached").unwrap_or_default();
    if w.worktree.is_none() {
        let common = real(&c.common);
        let root = if common.ends_with(".git") { common.parent().unwrap_or(&common) } else { &common };
        s.repo = root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        s.root = text(root);
        s.linked = c.worktree().is_some();
        s.checkout = text(&c.top);
    }
    s
}

/// Every worktree of a repository with its branch, the main one first, then by path: `git worktree list`.
pub fn worktrees(c: &Checkout) -> Vec<(PathBuf, String)> {
    let common = real(&c.common);
    let on = |git: &Path| match std::fs::read_to_string(git.join("HEAD")).unwrap_or_default().trim() {
        "" => String::new(),
        h => h.strip_prefix("ref: refs/heads/").unwrap_or("(detached)").to_string(),
    };
    let main = common.parent().filter(|_| common.ends_with(".git")).map(|p| (p.to_path_buf(), on(&common)));
    let linked = |e: std::fs::DirEntry| {
        // a file that names the `.git` of the worktree; git may write it from the entry's own folder on
        let dot = std::fs::read_to_string(e.path().join("gitdir")).ok()?;
        let dot = e.path().join(dot.trim());
        Some((real(dot.parent()?), on(&e.path())))
    };
    let mut rest: Vec<_> = std::fs::read_dir(common.join("worktrees")).into_iter().flatten().flatten().filter_map(linked).collect();
    rest.sort();
    main.into_iter().chain(rest).collect()
}

/// The uncommitted files of every checkout, some at once; one that takes too long says none.
fn count_changes(spaces: &mut [Space], stop: &Arc<AtomicBool>, at_most: Duration) {
    let dirs: HashSet<String> = spaces.iter().filter(|s| !s.repo.is_empty()).map(|s| s.checkout.clone()).collect();
    let (tell, told) = std::sync::mpsc::channel();
    let todo = Arc::new(std::sync::Mutex::new(dirs.into_iter().collect::<Vec<_>>()));
    for _ in 0..4 {
        let (todo, tell, stop) = (todo.clone(), tell.clone(), stop.clone());
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                let Some(d) = todo.lock().unwrap_or_else(|p| p.into_inner()).pop() else { return };
                let n = changes(Path::new(&d), stop.clone());
                let _ = tell.send((d, n));
            }
        });
    }
    drop(tell);
    let until = std::time::Instant::now() + at_most;
    while let Ok((dir, n)) = told.recv_timeout(until.saturating_duration_since(std::time::Instant::now())) {
        for s in spaces.iter_mut().filter(|s| s.checkout == dir) {
            s.dirty = n.unwrap_or(0);
        }
    }
    stop.store(true, Ordering::Relaxed);
}

/// The lines of `git status --porcelain`, read with gix: no git is started.
fn changes(dir: &Path, stop: Arc<AtomicBool>) -> Option<usize> {
    use gix::bstr::{BStr, BString};
    use gix::status::index_worktree::iter::Summary;
    use gix::status::{Item, UntrackedFiles};
    let repo = gix::open(dir).ok()?;
    let all = repo
        .status(gix::progress::Discard)
        .ok()?
        .untracked_files(UntrackedFiles::Collapsed)
        .should_interrupt_owned(stop.clone())
        .into_iter(None::<BString>)
        .ok()?;
    let index = repo.index_or_empty().ok()?;
    // git says a folder with nothing tracked in it as one line, also when it is full of worktrees; gix names each
    let shown = |path: &BStr| -> BString {
        let mut folders = path.iter().enumerate().filter(|(_, b)| **b == b'/').map(|(i, _)| i);
        let whole = folders.find(|i| index.prefixed_entries(path[..=*i].into()).is_none_or(|e| e.is_empty()));
        path[..whole.unwrap_or(path.len())].into()
    };
    // changed in the index and again on the disk is one line; deleted in the index and there again is two
    let mut lines: HashSet<(bool, BString)> = HashSet::new();
    for item in all {
        match item.ok()? {
            Item::TreeIndex(c) => drop(lines.insert((false, c.location().to_owned()))),
            Item::IndexWorktree(c) => match c.summary() {
                Some(Summary::Added) => drop(lines.insert((true, shown(c.rela_path())))),
                Some(_) => drop(lines.insert((false, c.rela_path().to_owned()))),
                None => {}
            },
        }
    }
    (!stop.load(Ordering::Relaxed)).then_some(lines.len())
}

fn outside(procs: &[Proc], held: &HashMap<u32, String>) -> Vec<Outside> {
    let heavy = |p: &&Proc| {
        let program = p.argv[0].rsplit('/').next().unwrap_or_default();
        let ours = panes::engine_in(&p.argv).is_some() || ["purrclaws", "thclaws", "claude", "bun", "node"].contains(&program);
        ours && p.kb > 50 * 1024 && !held.contains_key(&p.pid)
    };
    let line = |p: &Proc| p.argv.join(" ").split_whitespace().collect::<Vec<_>>().join(" ").chars().take(120).collect();
    let mut out: Vec<_> = procs.iter().filter(heavy).map(|p| Outside { pid: p.pid, rss_mb: procs::mb(p.kb), cmd: line(p) }).collect();
    out.sort_by(|a, b| b.rss_mb.cmp(&a.rss_mb).then(a.pid.cmp(&b.pid)));
    out
}

fn groups(procs: &[Proc], held: &HashMap<u32, String>) -> Vec<Group> {
    let mut all: BTreeMap<(String, String), (u64, Vec<u32>)> = BTreeMap::new();
    for p in procs {
        let at = held.get(&p.pid).cloned().unwrap_or_else(|| "outside herdr".into());
        let g = all.entry((at, procs::describe(&p.argv))).or_default();
        g.0 += p.kb;
        g.1.push(p.pid);
    }
    let group = |((at, what), (kb, mut pids)): ((String, String), (u64, Vec<u32>))| {
        let n = pids.len();
        pids.sort_unstable();
        pids.truncate(8);
        Group { what, at, rss_mb: procs::mb(kb), n, pids }
    };
    let mut out: Vec<_> = all.into_iter().map(group).filter(|g| g.rss_mb >= 100).collect();
    out.sort_by_key(|g| std::cmp::Reverse(g.rss_mb));
    out.truncate(40);
    out
}

#[cfg(test)]
mod tests {
    use herdr_sdk::fake::FakeHerdr;
    use serde_json::json;

    use super::*;

    fn git(dir: &Path, args: &[&str]) {
        let ok = std::process::Command::new("git")
            .args(["-C", &text(dir), "-c", "user.email=test@example.invalid", "-c", "user.name=test", "-c", "core.hooksPath=/dev/null"])
            .args(args)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(ok.success(), "git {args:?}");
    }

    /// A repository made by git itself, with two worktrees and a mess of uncommitted files.
    fn repository(home: &Path) -> PathBuf {
        let repo = home.join("api");
        std::fs::create_dir_all(repo.join("src")).unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        for f in ["a.txt", "b.txt", "src/c.txt"] {
            std::fs::write(repo.join(f), "one\n").unwrap();
        }
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-q", "-m", "first"]);
        git(&repo, &["worktree", "add", "-q", "-b", "feat/x", "wt/x"]);
        git(&repo, &["worktree", "add", "-q", "--detach", "wt/loose"]);
        repo
    }
    fn lines_of_git(dir: &Path) -> usize {
        let o = std::process::Command::new("git").args(["-C", &text(dir), "status", "--porcelain"]).output().unwrap();
        String::from_utf8_lossy(&o.stdout).lines().count()
    }

    #[test]
    fn worktrees_and_uncommitted_files_as_git_says_them() {
        let d = crate::tempdir::Dir::new();
        let repo = repository(d.path());
        let of = |dir: &Path| worktrees(&git::checkout(dir).unwrap());
        let all = [(repo.clone(), "main"), (repo.join("wt/loose"), "(detached)"), (repo.join("wt/x"), "feat/x")];
        let all: Vec<_> = all.into_iter().map(|(p, b)| (p, b.to_string())).collect();
        assert_eq!((of(&repo), of(&repo.join("wt/x/src"))), (all.clone(), all));

        let n = |dir: &Path| changes(dir, Arc::default());
        assert_eq!((n(&repo), lines_of_git(&repo)), (Some(1), 1), "wt/ is one line");
        std::fs::write(repo.join("a.txt"), "two\n").unwrap();
        git(&repo, &["add", "a.txt"]);
        std::fs::write(repo.join("a.txt"), "three\n").unwrap();
        std::fs::remove_file(repo.join("b.txt")).unwrap();
        std::fs::create_dir_all(repo.join("new/deep")).unwrap();
        std::fs::write(repo.join("new/1"), "").unwrap();
        std::fs::write(repo.join("new/deep/2"), "").unwrap();
        std::fs::write(repo.join("src/3"), "").unwrap();
        assert_eq!((n(&repo), lines_of_git(&repo)), (Some(5), 5));
        assert_eq!((n(&repo.join("wt/x")), n(d.path())), (Some(0), None));
    }

    #[tokio::test]
    async fn a_space_with_its_panes_and_who_holds_memory() {
        let (app, d) = App::for_test();
        let repo = repository(d.path());
        std::fs::write(repo.join("wt/x/more"), "").unwrap();
        let herdr = FakeHerdr::start(&d.path().join(".config/herdr"), "demo");
        let result = herdr_sdk::fake::result;
        herdr.on("workspace.list", {
            let repo = text(&repo);
            move |_| {
                let linked =
                    json!({ "checkout_path": format!("{repo}/wt/x"), "repo_name": "api", "repo_root": repo, "is_linked_worktree": true });
                result(json!({ "workspaces": [
                    { "workspace_id": "w2", "label": "x", "number": 2, "agent_status": "idle", "worktree": linked },
                    { "workspace_id": "w1", "label": "api", "number": 1 },
                ] }))
            }
        });
        herdr.on("pane.list", {
            let src = text(&repo.join("src"));
            move |_| {
                result(json!({ "panes": [
                { "pane_id": "w1:p1", "workspace_id": "w1", "cwd": src },
                { "pane_id": "w2:p1", "workspace_id": "w2", "agent": "codex", "agent_status": "working" },
            ] }))
            }
        });
        herdr.on("agent.list", move |_| {
            result(json!({ "agents": [{ "pane_id": "w2:p1", "workspace_id": "w2", "agent": "codex", "agent_status": "working" }] }))
        });
        // this test itself plays the shell of the first pane
        herdr.on("pane.process_info", move |p| {
            let shell = (p["pane_id"] == "w1:p1").then(std::process::id);
            result(json!({ "process_info": { "shell_pid": shell, "foreground_processes": [] } }))
        });
        let got = list(&app).await;
        let brief = |s: &Space| (s.label.clone(), s.repo.clone(), s.linked, s.branch.clone(), s.dirty, s.checkout.clone(), s.root.clone());
        let (root, x) = (text(&repo), text(&repo.join("wt/x")));
        assert_eq!(
            got.spaces.iter().map(brief).collect::<Vec<_>>(),
            [
                ("api".into(), "api".into(), false, "main".into(), 1, root.clone(), root.clone()),
                ("x".into(), "api".into(), true, "feat/x".into(), 1, x, root.clone()),
            ]
        );
        let (shell, codex) = (&got.spaces[0].panes[0], &got.spaces[1].panes[0]);
        assert_eq!((shell.agent.as_deref(), shell.status.as_str(), shell.pid), (None, "shell", 0));
        assert!(shell.rss_mb > 0 && got.spaces[0].rss_mb == shell.rss_mb, "{shell:?}");
        assert_eq!(
            (codex.agent.as_deref(), codex.status.as_str(), codex.top.as_str(), codex.rss_mb),
            (Some("codex"), "working", "codex", 0)
        );
        assert_eq!(got.closed, [Closed { repo: "api".into(), path: format!("{root}/wt/loose"), branch: "(detached)".into() }]);
        assert!(got.note.is_none() && got.total_mb > 100);
    }
}
