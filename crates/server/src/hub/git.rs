//! What the hub shows of a checkout, read with gix: no git is started. All of it is slow work on the disk, so it runs off
//! the async threads, and a checkout that takes longer than [`PATIENCE`] shows no git state instead of holding the page.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gix::bstr::{BStr, BString};
use gix::remote::Direction;
use gix::status::{Item, UntrackedFiles};
use serde::Serialize;

use crate::core::debug::now_ms;

const PATIENCE: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct State {
    /// the lines `git status --porcelain` would have
    pub changed: usize,
    /// `None`: no upstream
    pub ahead: Option<usize>,
    pub behind: Option<usize>,
    /// the last commit: hash, subject, age
    pub last: Option<String>,
}

/// `None`: no folder, no git, or too slow.
pub async fn state(cwd: &str) -> Option<State> {
    let stop = Arc::new(AtomicBool::new(false));
    let (dir, flag) = (PathBuf::from(cwd), stop.clone());
    let work = tokio::task::spawn_blocking(move || read_state(&dir, flag));
    let got = tokio::time::timeout(PATIENCE, work).await;
    stop.store(true, Ordering::Relaxed); // too late: the thread ends at its next file
    got.ok()?.ok()?
}

/// The branch a folder is on; `HEAD` when it is on none.
pub async fn branch(cwd: &str) -> Option<String> {
    let dir = PathBuf::from(cwd);
    tokio::task::spawn_blocking(move || {
        let repo = open(&dir)?;
        let head = repo.head().ok()?;
        match &head.kind {
            gix::head::Kind::Symbolic(r) => Some(r.name.shorten().to_string()),
            gix::head::Kind::Detached { .. } => Some("HEAD".into()),
            gix::head::Kind::Unborn(_) => None,
        }
    })
    .await
    .ok()?
}

/// Every worktree of the repository this folder is in, the main one first, with its branch: `git worktree list`.
pub fn worktrees(dir: &Path) -> Vec<(PathBuf, Option<String>)> {
    let Some(repo) = open(dir) else { return vec![] };
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.into());
    let on = |git_dir: &Path| {
        let head = std::fs::read_to_string(git_dir.join("HEAD")).ok()?;
        head.trim().strip_prefix("ref: refs/heads/").map(String::from)
    };
    let main = repo.main_repo().ok().and_then(|m| Some((real(m.workdir()?), on(m.git_dir()))));
    let linked = repo.worktrees().unwrap_or_default();
    main.into_iter().chain(linked.iter().filter_map(|w| Some((real(&w.base().ok()?), on(w.git_dir()))))).collect()
}

fn open(dir: &Path) -> Option<gix::Repository> {
    if dir.is_dir() { gix::discover(dir).ok() } else { None }
}

fn read_state(dir: &Path, stop: Arc<AtomicBool>) -> Option<State> {
    let repo = open(dir)?;
    let changed = changed(&repo, stop)?;
    let (ahead, behind) = distance(&repo).unzip();
    Some(State { changed, ahead, behind, last: last(&repo) })
}

fn changed(repo: &gix::Repository, stop: Arc<AtomicBool>) -> Option<usize> {
    let all = repo
        .status(gix::progress::Discard)
        .ok()?
        .untracked_files(UntrackedFiles::Collapsed)
        .should_interrupt_owned(stop.clone())
        .into_iter(None::<BString>)
        .ok()?;
    let index = repo.index_or_empty().ok()?;
    // git shows a folder with nothing tracked in it as one line, also when it is full of worktrees (`wt/`); gix names each
    let shown = |path: &BStr| {
        let mut folders = path.iter().enumerate().filter(|(_, b)| **b == b'/').map(|(i, _)| i);
        let whole = folders.find(|i| index.prefixed_entries(path[..=*i].into()).is_none_or(|e| e.is_empty()));
        path[..whole.unwrap_or(path.len())].into()
    };
    // a file changed in the index and again on the disk is one line; one deleted in the index and there again is two
    let mut paths: HashSet<(bool, BString)> = HashSet::new();
    for item in all {
        match item.ok()? {
            Item::TreeIndex(c) => {
                paths.insert((false, c.location().to_owned()));
            }
            Item::IndexWorktree(c) => {
                use gix::status::index_worktree::iter::Summary;
                if let Some(what) = c.summary() {
                    let new = what == Summary::Added;
                    paths.insert((new, if new { shown(c.rela_path()) } else { c.rela_path().to_owned() }));
                }
            }
        }
    }
    (!stop.load(Ordering::Relaxed)).then_some(paths.len())
}

/// How many commits HEAD is ahead of and behind its upstream.
fn distance(repo: &gix::Repository) -> Option<(usize, usize)> {
    let name = repo.head_name().ok()??;
    let key = format!("branch.{}.remote", name.shorten());
    // a remote named "." is this repository: the upstream is a branch of its own
    let upstream = if repo.config_snapshot().string(&key).is_some_and(|r| r.as_slice() == b".") {
        repo.branch_remote_ref_name(name.as_ref(), Direction::Fetch)?.ok()?
    } else {
        repo.branch_remote_tracking_ref_name(name.as_ref(), Direction::Fetch)?.ok()?
    };
    let theirs = repo.find_reference(upstream.as_ref()).ok()?.into_fully_peeled_id().ok()?.detach();
    let ours = repo.head_id().ok()?.detach();
    let only = |a: gix::ObjectId, b: gix::ObjectId| Some(repo.rev_walk([a]).with_hidden([b]).all().ok()?.flatten().count());
    if ours == theirs { Some((0, 0)) } else { Some((only(ours, theirs)?, only(theirs, ours)?)) }
}

fn last(repo: &gix::Repository) -> Option<String> {
    let c = repo.head_commit().ok()?;
    let subject = c.message().ok()?.summary().to_string();
    let then = c.time().ok()?.seconds;
    Some(format!("{} {subject} ({})", c.short_id().ok()?, age(now_ms() as i64 / 1000 - then)))
}

/// git's own words for a time gone by (`%cr`).
fn age(seconds: i64) -> String {
    let say = |n: i64, unit: &str| format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" });
    if seconds < 0 {
        return "in the future".into();
    }
    if seconds < 90 {
        return say(seconds, "second");
    }
    let minutes = (seconds + 30) / 60;
    if minutes < 90 {
        return say(minutes, "minute");
    }
    let hours = (minutes + 30) / 60;
    if hours < 36 {
        return say(hours, "hour");
    }
    let days = (hours + 12) / 24;
    match days {
        ..14 => say(days, "day"),
        14..70 => say((days + 3) / 7, "week"),
        70..365 => say((days + 15) / 30, "month"),
        365..1825 => {
            let months = (days * 12 * 2 + 365) / (365 * 2);
            let (years, months) = (months / 12, months % 12);
            let y = format!("{years} year{}", if years == 1 { "" } else { "s" });
            if months == 0 { format!("{y} ago") } else { format!("{y}, {}", say(months, "month")) }
        }
        _ => say((days + 183) / 365, "year"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tempdir;

    // git itself makes the test's repositories and says what is right
    fn git(dir: &Path, args: &[&str]) -> String {
        let who = ["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "init.defaultBranch=main", "-c", "commit.gpgsign=false"];
        let o = std::process::Command::new("git").arg("-C").arg(dir).args(who).args(args).output().unwrap();
        assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8_lossy(&o.stdout).trim_end().to_string()
    }
    fn write(dir: &Path, name: &str, text: &str) {
        let f = dir.join(name);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, text).unwrap();
    }
    fn commit(dir: &Path, name: &str, text: &str, words: &str) {
        write(dir, name, text);
        git(dir, &["add", "-A"]);
        git(dir, &["commit", "-qm", words]);
    }
    async fn same_as_git(dir: &Path) -> State {
        let s = state(&dir.to_string_lossy()).await.unwrap();
        let lines = git(dir, &["status", "--porcelain"]);
        assert_eq!(s.changed, lines.lines().count(), "{lines}");
        // the age has a test of its own: a second may pass between the two
        assert_eq!(
            s.last.as_deref().and_then(|l| l.rsplit_once(" (")).map(|l| l.0),
            Some(git(dir, &["log", "-1", "--format=%h %s"]).as_str())
        );
        s
    }

    #[tokio::test]
    async fn it_counts_what_git_status_lists() {
        let d = tempdir::Dir::new();
        let repo = d.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        assert_eq!(state(&repo.to_string_lossy()).await, None, "no git here");
        assert_eq!(state("/no/such/folder").await, None);
        git(&repo, &["init", "-q"]);
        let unborn = state(&repo.to_string_lossy()).await.unwrap();
        assert_eq!((unborn.changed, unborn.last), (0, None));
        assert_eq!(branch(&repo.to_string_lossy()).await, None);
        for n in ["a", "b", "c", "e", "f"] {
            write(&repo, n, &format!("the file {n}\nwith two lines\n"));
        }
        write(&repo, ".gitignore", "out/\n");
        commit(&repo, "deep/d", "d\n", "Two lines\nof one subject\n\nand a body");
        assert_eq!(same_as_git(&repo).await.changed, 0);
        // changed twice, moved, gone from the index but not from the disk, a new folder, an ignored one
        write(&repo, "a", "1\n");
        git(&repo, &["add", "a"]);
        write(&repo, "a", "2\n");
        git(&repo, &["mv", "b", "b2"]);
        git(&repo, &["rm", "-q", "--cached", "c"]);
        std::fs::remove_file(repo.join("e")).unwrap();
        write(&repo, "new/one", "1");
        write(&repo, "new/two", "2");
        write(&repo, "deep/new", "3");
        write(&repo, "out/x", "4");
        let s = same_as_git(&repo).await;
        assert_eq!((s.changed, s.ahead, s.behind), (7, None, None));
        // a folder inside it is the same checkout
        assert_eq!(state(&repo.join("deep").to_string_lossy()).await.unwrap().changed, 7);
        for n in ["one", "two"] {
            git(&repo, &["worktree", "add", "-q", "--detach", &format!("wt/{n}")]);
        }
        assert_eq!(same_as_git(&repo).await.changed, 8, "a folder of worktrees is one line");
        // the same date on the disk is not a change
        write(&repo, "f", "the file f\nwith two lines\n");
        assert_eq!(same_as_git(&repo).await.changed, 8);
    }

    #[tokio::test]
    async fn ahead_behind_and_the_worktrees() {
        let d = tempdir::Dir::new();
        let (far, repo, tree) = (d.path().join("far"), d.path().join("repo"), d.path().join("elsewhere/fix"));
        std::fs::create_dir_all(&far).unwrap();
        git(&far, &["init", "-q"]);
        commit(&far, "a", "1", "one");
        git(d.path(), &["clone", "-q", "far", "repo"]);
        for n in ["2", "3", "4"] {
            commit(&far, "a", n, n);
        }
        commit(&repo, "mine", "1", "mine");
        git(&repo, &["fetch", "-q"]);
        git(&repo, &["worktree", "add", "-q", "--track", "-b", "login/fix", &tree.to_string_lossy(), "main"]);
        commit(&tree, "b", "1", "a bigger button");
        let s = same_as_git(&repo).await;
        assert_eq!((s.ahead, s.behind), (Some(1), Some(3)));
        let s = same_as_git(&tree).await;
        assert_eq!((s.ahead, s.behind), (Some(1), Some(0)), "its upstream is this repository's own main");
        let want = vec![(repo.clone(), Some("main".into())), (tree.clone(), Some("login/fix".into()))];
        assert_eq!(worktrees(&repo), want);
        assert_eq!(worktrees(&tree), want, "the same list from a linked one");
        assert_eq!(branch(&tree.to_string_lossy()).await.as_deref(), Some("login/fix"));
        git(&tree, &["checkout", "-q", "--detach"]);
        assert_eq!(worktrees(&repo)[1].1, None);
        assert_eq!(branch(&tree.to_string_lossy()).await.as_deref(), Some("HEAD"));
        assert_eq!(worktrees(d.path()), vec![]);
    }

    #[test]
    fn ages_in_gits_words() {
        const DAY: i64 = 86_400;
        for (s, want) in [
            (-5, "in the future"),
            (1, "1 second ago"),
            (89, "89 seconds ago"),
            (90, "2 minutes ago"),
            (3600 * 2, "2 hours ago"),
            (DAY * 2, "2 days ago"),
            (DAY * 14, "2 weeks ago"),
            (DAY * 75, "3 months ago"),
            (DAY * 366, "1 year ago"),
            (DAY * 400, "1 year, 1 month ago"),
            (DAY * 3650, "10 years ago"),
        ] {
            assert_eq!(age(s), want, "{s}");
        }
    }
}
