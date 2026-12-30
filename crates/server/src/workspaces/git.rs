//! Git for the team charter, with `gix`: no git program is started. A member is added as a commit on a branch of its own,
//! made straight from the objects: the charter's own checkout, its index and its HEAD are never touched (other agents
//! work in them), so no second worktree is needed either. Nothing here pushes, and no hook runs.

use std::path::{Path, PathBuf};

use gix::object::tree::EntryKind;
use gix::refs::transaction::PreviousValue;

use crate::http::Fail;

/// who commits where git knows nobody (a container): a person's own name always goes first
const NOBODY: (&str, &str) = ("purrclaws", "purrclaws@example.invalid");

fn fail(what: &str) -> impl Fn(gix::Error) -> Fail + '_ {
    move |e| Fail::bad(format!("git {what}: {e}"))
}

fn open(dir: &Path) -> Result<gix::Repository, Fail> {
    crate::core::git::repository(dir).ok_or_else(|| Fail::bad(format!("git: {} is not in a git repository", dir.display())))
}

// a commit needs a name and an address: git's own settings first, these where they say nothing (in memory only)
fn somebody(r: &mut gix::Repository) -> Result<(), Fail> {
    let mut c = r.config_snapshot_mut();
    for who in ["author", "committer"] {
        for (k, v) in [("nameFallback", NOBODY.0), ("emailFallback", NOBODY.1)] {
            c.set_raw_value(format!("gitoxide.{who}.{k}").as_str(), v).map_err(|e| Fail::bad(format!("git config: {e}")))?;
        }
    }
    Ok(())
}

/// The root of the checkout that holds this folder.
pub fn root(dir: &Path) -> Result<PathBuf, Fail> {
    let r = open(dir)?;
    let top = r.workdir().ok_or_else(|| Fail::bad(format!("git: {} has no checkout", dir.display())))?;
    Ok(std::fs::canonicalize(top)?)
}

/// `4fee6e1 2026-12-01 09:00 The demo charter`: the commit a folder is at, its time as its author's clock had it.
pub fn head_line(dir: &Path) -> Result<String, Fail> {
    let r = open(dir)?;
    let c = r.head_commit().map_err(|_| Fail::bad("git: no commit yet"))?;
    let line = || {
        let t = c.author().ok()?.time().ok()?;
        let at = chrono::DateTime::from_timestamp(t.seconds, 0)?.with_timezone(&chrono::FixedOffset::east_opt(t.offset)?);
        Some(format!("{} {} {}", c.id().shorten().ok()?, at.format("%Y-%m-%d %H:%M"), c.message().ok()?.summary()))
    };
    line().ok_or_else(|| Fail::bad("git: the last commit cannot be read"))
}

/// Is this folder a repository of its own (not one further up) with a commit in it? Without one no branch can be made.
pub fn has_commit(dir: &Path) -> bool {
    gix::open(dir).is_ok_and(|r| r.head_commit().is_ok())
}

/// A file as it is in the commit the checkout is at (not as somebody is editing it).
pub fn file_at_head(root: &Path, rel: &str) -> Result<Option<String>, Fail> {
    let r = open(root)?;
    let tree = r.head_commit().and_then(|c| c.tree()).map_err(fail("show"))?;
    let Some(e) = tree.lookup_entry_by_path(rel).map_err(fail("show"))? else { return Ok(None) };
    let data = e.object().map_err(fail("show"))?.data.clone();
    Ok(Some(String::from_utf8_lossy(&data).into_owned()))
}

pub struct Made {
    /// short, as git shortens it
    pub commit: String,
    /// what `git show --stat` says
    pub stat: String,
}

/// Commit these whole files on a new branch that starts where the checkout is.
pub fn commit_on_branch(root: &Path, branch: &str, files: &[(String, String)], message: &str) -> Result<Made, Fail> {
    let mut r = open(root)?;
    let name = format!("refs/heads/{branch}");
    if r.try_find_reference(name.as_str()).map_err(fail("branch"))?.is_some() {
        return Err(Fail::bad(format!(
            "git: a branch named '{branch}' already exists in {}: merge it, or give it another name",
            root.display()
        )));
    }
    somebody(&mut r)?;
    let head = r.head_commit().map_err(fail("commit"))?;
    let old = head.tree().map_err(fail("commit"))?;
    let mut tree = old.edit().map_err(fail("add"))?;
    let mut rows = Vec::new();
    for (path, text) in files {
        let was = match old.lookup_entry_by_path(path).map_err(fail("add"))? {
            Some(e) => String::from_utf8_lossy(&e.object().map_err(fail("add"))?.data).into_owned(),
            None => String::new(),
        };
        rows.push((path.clone(), changed(&was, text)));
        tree.upsert(path.as_str(), EntryKind::Blob, r.write_blob(text).map_err(fail("add"))?).map_err(fail("add"))?;
    }
    let tree = tree.write().map_err(fail("add"))?.detach();
    let commit = r.new_commit(message, tree, [head.id]).map_err(fail("commit"))?.id;
    // the branch last, and only when nobody made it meanwhile: a commit that failed halfway leaves nothing to clean up
    r.reference(name.as_str(), commit, PreviousValue::MustNotExist, "branch: Created by purrclaws").map_err(fail("branch"))?;
    let short = r.find_commit(commit).map_err(fail("commit"))?.id().shorten().map_err(fail("commit"))?;
    rows.sort();
    Ok(Made { commit: short.to_string(), stat: stat(&rows) })
}

/// Make a folder a git repository of its own, with everything in it as the first commit on `main`. One that is a
/// repository already, without a commit yet, gets the commit where it stands.
pub fn init(dir: &Path, message: &str) -> Result<(), Fail> {
    if !dir.join(".git").exists() {
        let made = gix::init(dir).map_err(fail("init"))?.git_dir().to_path_buf();
        std::fs::write(made.join("HEAD"), "ref: refs/heads/main\n")?; // whatever init.defaultBranch says
    }
    let mut r = gix::open(dir).map_err(fail("init"))?;
    somebody(&mut r)?;
    let mut tree = r.empty_tree().edit().map_err(fail("add"))?;
    for f in walkdir::WalkDir::new(dir).sort_by_file_name().into_iter().filter_entry(|e| e.file_name() != ".git") {
        let f = f.map_err(|e| Fail::new(500, e.to_string()))?;
        let Ok(rel) = f.path().strip_prefix(dir) else { continue };
        let (kind, data) = if f.file_type().is_file() {
            (if runs(f.path()) { EntryKind::BlobExecutable } else { EntryKind::Blob }, std::fs::read(f.path())?)
        } else if f.file_type().is_symlink() {
            (EntryKind::Link, std::fs::read_link(f.path())?.to_string_lossy().into_owned().into_bytes())
        } else {
            continue;
        };
        let blob = r.write_blob(data).map_err(fail("add"))?;
        tree.upsert(rel.to_string_lossy().as_ref(), kind, blob).map_err(fail("add"))?;
    }
    let tree = tree.write().map_err(fail("add"))?.detach();
    r.commit("HEAD", message, tree, gix::commit::NO_PARENT_IDS).map_err(fail("commit"))?;
    // the index too, or git would say that every file was deleted
    r.index_from_tree(&tree).map_err(fail("add"))?.write(Default::default()).map_err(fail("add"))
}

fn runs(f: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        f.metadata().is_ok_and(|m| m.permissions().mode() & 0o100 != 0)
    }
    #[cfg(not(unix))]
    false
}

// lines added and taken away, for files that are only added to in one place
fn changed(was: &str, now: &str) -> (usize, usize) {
    let (a, b): (Vec<&str>, Vec<&str>) = (was.split_inclusive('\n').collect(), now.split_inclusive('\n').collect());
    let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let tail = a[head..].iter().rev().zip(b[head..].iter().rev()).take_while(|(x, y)| x == y).count();
    (b.len() - head - tail, a.len() - head - tail)
}

// `git show --stat` for 80 columns (diff.c, show_stats)
fn stat(rows: &[(String, (usize, usize))]) -> String {
    let most = rows.iter().map(|(_, (a, d))| a + d).max().unwrap_or(0);
    let digits = most.to_string().len();
    let mut name = rows.iter().map(|(n, _)| n.chars().count()).max().unwrap_or(0);
    let mut graph = most;
    if name + digits + 6 + graph > 80 {
        graph = graph.min((80 * 3 / 8usize).saturating_sub(digits + 6).max(6));
        if name > 80 - digits - 6 - graph {
            name = 80 - digits - 6 - graph;
        } else {
            graph = 80 - digits - 6 - name;
        }
    }
    let scale = |n: usize| if n == 0 { 0 } else { 1 + n * (graph - 1) / most };
    let mut out = Vec::new();
    let (mut added, mut gone) = (0, 0);
    for (path, (a, d)) in rows {
        (added, gone) = (added + a, gone + d);
        let long = path.chars().count();
        let shown = if long > name {
            let end: String = path.chars().skip(long - (name - 3)).collect();
            format!("...{}", end.find('/').map_or(end.as_str(), |i| &end[i..]))
        } else {
            path.clone()
        };
        let (mut plus, mut minus) = (*a, *d);
        if graph <= most {
            let all = scale(a + d).max(if *a > 0 && *d > 0 { 2 } else { 0 });
            if a < d {
                plus = scale(*a);
                minus = all - plus;
            } else {
                minus = scale(*d);
                plus = all - minus;
            }
        }
        out.push(format!(" {shown:<name$} | {:>digits$} {}{}", a + d, "+".repeat(plus), "-".repeat(minus)));
    }
    let s = |n: usize| if n == 1 { "" } else { "s" };
    let mut sum = format!(" {} file{} changed", rows.len(), s(rows.len()));
    if added > 0 || gone == 0 {
        sum += &format!(", {added} insertion{}(+)", s(added));
    }
    if gone > 0 {
        sum += &format!(", {gone} deletion{}(-)", s(gone));
    }
    out.push(sum);
    out.join("\n").trim().into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    // git itself is the judge here
    fn git(dir: &Path, args: &[&str]) -> String {
        let o = Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
        String::from_utf8_lossy(&o.stdout).trim().into()
    }

    #[test]
    fn a_folder_becomes_a_repository_and_a_branch_gets_a_commit() {
        let d = tempfile::tempdir().unwrap();
        let dir = std::fs::canonicalize(d.path()).unwrap();
        std::fs::create_dir_all(dir.join("teams")).unwrap();
        std::fs::write(dir.join("teams/a.yaml"), "name: A\nmembers:\n  - name: x").unwrap();
        std::fs::write(dir.join("empty"), "").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::{PermissionsExt, symlink};
            symlink("a.yaml", dir.join("teams/b.yaml")).unwrap();
            std::fs::write(dir.join("up.sh"), "#!/bin/sh\n").unwrap();
            std::fs::set_permissions(dir.join("up.sh"), std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        init(&dir, "first").unwrap();
        assert_eq!(git(&dir, &["status", "--porcelain", "--branch"]), "## main");
        assert_eq!(git(&dir, &["log", "--format=%s"]), "first");
        assert_eq!(git(&dir, &["fsck", "--strict"]), "");
        assert_eq!(head_line(&dir.join("teams")).unwrap(), git(&dir, &["log", "-1", "--format=%h %ad %s", "--date=format:%Y-%m-%d %H:%M"]));
        assert_eq!(root(&dir.join("teams")).unwrap(), dir);

        let long = "l\n".repeat(120);
        let files = [
            ("teams/a.yaml".to_string(), "name: A\nmembers:\n  - name: x\n  - name: y\n".to_string()),
            ("oracles/y/config.yaml".to_string(), "enabled: true\n".into()),
            (format!("oracles/{}/config.yaml", "y".repeat(60)), long),
        ];
        let m = commit_on_branch(&dir, "purrbot/add-y", &files, "charter: add y\n\nwhy").unwrap();
        assert_eq!(m.commit, git(&dir, &["rev-parse", "--short", "purrbot/add-y"]));
        assert_eq!(m.stat, git(&dir, &["show", "--stat", "--format=", "purrbot/add-y"]));
        assert_eq!(git(&dir, &["show", "purrbot/add-y:teams/a.yaml"]), files[0].1.trim());
        assert_eq!(git(&dir, &["log", "-1", "--format=%P", "purrbot/add-y"]), git(&dir, &["rev-parse", "main"]));
        assert_eq!(git(&dir, &["status", "--porcelain", "--branch"]), "## main", "the checkout is as it was");
        assert!(commit_on_branch(&dir, "purrbot/add-y", &files, "x").err().unwrap().message.contains("already exists"));
        assert_eq!(file_at_head(&dir, "teams/a.yaml").unwrap().unwrap(), "name: A\nmembers:\n  - name: x");
        assert_eq!(file_at_head(&dir, "teams/none.yaml").unwrap(), None);
    }

    #[test]
    fn a_folder_outside_git() {
        let d = tempfile::tempdir().unwrap();
        assert!(root(d.path()).unwrap_err().message.contains("not in a git repository"));
        assert!(head_line(d.path()).unwrap_err().message.contains("not in a git repository"));
    }
}
