//! Where a folder stands in git, read from its `.git` (no git process): asked for by every card and row of the page.

use std::io::Read;
use std::path::{Path, PathBuf};

use serde::Serialize;

/// One value of GET /api/where.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Where {
    pub git: bool,
    /// `None`: not in git; "detached": a commit, no branch
    pub branch: Option<String>,
    /// the linked worktree's folder name; `None` is the main checkout
    pub worktree: Option<String>,
}

/// A checkout: its top folder, its own git folder and the one it shares with its worktrees.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checkout {
    pub top: PathBuf,
    pub git: PathBuf,
    pub common: PathBuf,
}

// The first line of one of git's small files. Any folder can be asked about, so what lies there under git's names is not
// trusted: a pipe would hold this thread for ever, a huge file the memory.
fn line(file: &Path) -> Option<String> {
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut t = Vec::new();
    std::fs::File::open(file).ok()?.take(8192).read_to_end(&mut t).ok()?;
    Some(String::from_utf8_lossy(&t).lines().next()?.trim().to_string())
}

/// The checkout a folder is in, looking upwards as git does. A linked worktree and a submodule have a `.git` file that
/// names the real folder.
pub fn checkout(dir: &Path) -> Option<Checkout> {
    // the real path, as git takes it: "above" a link or a "/.." is not what its text says
    let dir = dir.canonicalize().ok().filter(|d| d.is_dir())?;
    dir.ancestors().find_map(|top| {
        let dot = top.join(".git");
        let git = if dot.is_dir() { dot } else { top.join(line(&dot)?.strip_prefix("gitdir:")?.trim()) };
        if !git.join("HEAD").is_file() {
            return None;
        }
        let common = line(&git.join("commondir")).map(|c| git.join(c)).unwrap_or_else(|| git.clone());
        Some(Checkout { top: top.to_path_buf(), git, common })
    })
}

/// A repository for gix, without the programs its own settings name.
///
/// gix starts no hook and no fsmonitor, but to tell whether a file changed it runs the `filter.<name>.clean` that
/// `.gitattributes` asks for. A command of an agent may write both files, so a look at the list of bots would run whatever
/// it put there, outside its sandbox and with this server's rights. A filter from the person's own settings (git-lfs) stays.
pub fn repository(dir: &Path) -> Option<gix::Repository> {
    quiet(gix::discover(dir).ok()?)
}

/// The same for a repository that is open already: nothing may look for changed files in one that did not pass here.
pub fn quiet(mut repo: gix::Repository) -> Option<gix::Repository> {
    let mut config = repo.config_snapshot_mut();
    let theirs = |m: &gix::config::file::Metadata| matches!(m.source, gix::config::Source::Local | gix::config::Source::Worktree);
    let named: Vec<_> =
        config.sections_and_ids_by_name("filter").into_iter().flatten().filter(|(s, _)| theirs(s.meta())).map(|(_, id)| id).collect();
    for id in named {
        config.remove_section_by_id(id);
    }
    config.commit().ok()?;
    Some(repo)
}

impl Checkout {
    /// The branch, "detached" on a commit, `None` when HEAD cannot be read.
    pub fn branch(&self) -> Option<String> {
        let head = line(&self.git.join("HEAD"))?;
        match head.strip_prefix("ref:").map(str::trim) {
            // the newer reftable format keeps the real one elsewhere
            Some("refs/heads/.invalid") => None,
            Some(r) => Some(r.strip_prefix("refs/heads/").unwrap_or(r).to_string()),
            None => Some("detached".into()),
        }
    }
    pub fn worktree(&self) -> Option<String> {
        (self.git != self.common).then(|| self.top.file_name().map(|n| n.to_string_lossy().into_owned())).flatten()
    }
}

/// A few small files: nothing is cached, so a new branch shows at once.
pub fn where_is(dir: &Path) -> Where {
    match checkout(dir) {
        None => Where::default(),
        Some(c) => Where { git: true, branch: c.branch(), worktree: c.worktree() },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checkouts_worktrees_and_plain_folders() {
        let d = crate::tempdir::Dir::new();
        let at = |p: &str| d.path().join(p);
        let put = |p: &str, t: &str| {
            std::fs::create_dir_all(at(p).parent().unwrap()).unwrap();
            std::fs::write(at(p), t).unwrap();
        };
        let is = |p: &str| {
            let w = where_is(&at(p));
            (w.git, w.branch.unwrap_or_default(), w.worktree.unwrap_or_default())
        };
        let s = String::from;
        put("repo/.git/HEAD", "ref: refs/heads/feat/one\n");
        put("repo/web/src/a.ts", "");
        put("repo/.git/worktrees/fix/HEAD", "ref: refs/heads/fix\n");
        put("repo/.git/worktrees/fix/commondir", "../..\n");
        put("wt/login-fix/.git", &format!("gitdir: {}\n", at("repo/.git/worktrees/fix").display()));
        put("loose/.git/HEAD", "5f0c0de5f0c0de5f0c0de5f0c0de5f0c0de5f0c0\n");
        put("repo/.git/modules/sub/HEAD", "ref: refs/heads/main\n");
        put("repo/sub/.git", "gitdir: ../.git/modules/sub\n");
        put("empty/.git/readme", "not a git folder");
        assert_eq!(is("repo"), (true, s("feat/one"), s("")));
        // the old server called this one the worktree "repo": git answers with one path absolute and the other not
        assert_eq!(is("repo/web/src"), (true, s("feat/one"), s("")));
        assert_eq!(is("wt/login-fix"), (true, s("fix"), s("login-fix")));
        assert_eq!(is("loose"), (true, s("detached"), s("")));
        assert_eq!(is("repo/sub"), (true, s("main"), s("")), "a submodule is no worktree");
        std::os::unix::fs::symlink(at("repo/web"), at("link")).unwrap();
        assert_eq!(is("link"), (true, s("feat/one"), s("")), "a link into a repository");
        assert_eq!(is("repo/../empty"), (false, s(""), s("")), "the repository is not above it");
        std::fs::create_dir_all(at("pipe")).unwrap();
        assert!(std::process::Command::new("mkfifo").arg(at("pipe/.git")).status().unwrap().success());
        assert_eq!(is("pipe"), (false, s(""), s("")), "and nobody waits for it");
        assert_eq!((is("empty"), is("gone")), ((false, s(""), s("")), (false, s(""), s(""))));
    }
}
