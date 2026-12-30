//! Where a folder or a file lives on GitHub: the truth a bot's local folder is a copy of. Read from the checkout's own
//! files (`.git/config` and `HEAD`): no git is started, nothing is fetched. Another host, or no checkout: `null`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use indexmap::IndexMap;
use regex::Regex;

use crate::sessions::home;

const KEEP: Duration = Duration::from_secs(60);
/// Paths answered in one request.
const MOST: usize = 200;

type Cache = HashMap<String, (Instant, Option<String>)>;
static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(Default::default);
static REMOTE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"github\.com[:/]+([^/\s]+)/([^/\s]+?)(?:\.git)?/?$").expect("a fixed pattern"));

/// `https://github.com/owner/repo` of a remote, ssh or https.
pub fn to_github(remote: &str) -> Option<String> {
    let m = REMOTE.captures(remote)?;
    Some(format!("https://github.com/{}/{}", &m[1], &m[2]))
}

/// A checkout's git folder: its own (HEAD is there) and the one it shares with its worktrees (config is there).
fn git_dirs(top: &Path) -> Option<(PathBuf, PathBuf)> {
    let dot = top.join(".git");
    let own = if dot.is_dir() {
        dot
    } else {
        // a linked worktree or a submodule: a file that says where
        let text = std::fs::read_to_string(&dot).ok()?;
        top.join(text.trim().strip_prefix("gitdir:")?.trim())
    };
    let common = std::fs::read_to_string(own.join("commondir")).ok().map(|c| own.join(c.trim())).unwrap_or_else(|| own.clone());
    Some((own, common))
}

/// The address of the remote `origin` in a git config file.
fn origin(config: &str) -> Option<String> {
    let mut here = false;
    for line in config.lines().map(str::trim) {
        if let Some(head) = line.strip_prefix('[') {
            let head = head.split(']').next().unwrap_or_default();
            let (section, name) = head.split_once(char::is_whitespace).unwrap_or((head, ""));
            here = section.eq_ignore_ascii_case("remote") && name.trim() == "\"origin\"";
        } else if here
            && let Some((k, v)) = line.split_once('=')
            && k.trim().eq_ignore_ascii_case("url")
        {
            let v = v.split([' ', '\t']).find(|p| !p.is_empty()).unwrap_or_default().trim_matches('"');
            return Some(v.into());
        }
    }
    None
}

fn look(path: &str) -> Option<String> {
    let p = Path::new(path);
    let file = std::fs::metadata(p).ok()?.is_file();
    // links in the way are resolved, as git does; the last name of a file stays
    let real = if file { home::real(p.parent()?).join(p.file_name()?) } else { home::real(p) };
    let top = home::git_root(if file { real.parent()? } else { &real })?;
    let (own, common) = git_dirs(&top)?;
    let repo = to_github(&origin(&std::fs::read_to_string(common.join("config")).ok()?)?)?;
    let rel = real.strip_prefix(&top).ok()?;
    if rel.starts_with(".git") {
        return None; // git's own files are not on GitHub
    }
    let rel = rel.to_string_lossy();
    if rel.is_empty() {
        return Some(repo);
    }
    let head = std::fs::read_to_string(own.join("HEAD")).unwrap_or_default();
    let branch = head.trim().strip_prefix("ref: refs/heads/").unwrap_or("HEAD");
    Some(format!("{repo}/{}/{branch}/{rel}", if file { "blob" } else { "tree" }))
}

/// A folder's (`tree`) or a file's (`blob`) page on GitHub, or none. Kept for a minute.
pub fn url(path: &str) -> Option<String> {
    let lock = || CACHE.lock().unwrap_or_else(|p| p.into_inner());
    if let Some((at, u)) = lock().get(path)
        && at.elapsed() < KEEP
    {
        return u.clone();
    }
    let u = look(path);
    let mut c = lock();
    if c.len() > 5000 {
        c.retain(|_, (at, _)| at.elapsed() < KEEP);
    }
    c.insert(path.into(), (Instant::now(), u.clone()));
    u
}

pub fn urls(paths: &[String]) -> IndexMap<String, Option<String>> {
    paths.iter().take(MOST).map(|p| (p.clone(), url(p))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remotes() {
        for r in ["git@github.com:o/r.git", "https://github.com/o/r", "ssh://git@github.com/o/r.git/", "https://x:y@github.com/o/r.git"] {
            assert_eq!(to_github(r).as_deref(), Some("https://github.com/o/r"), "{r}");
        }
        assert_eq!(to_github("git@gitlab.com:o/r.git"), None);
        let c = "[core]\n\tbare = false\n[remote \"up\"]\n\turl = https://github.com/a/b\n[Remote \"origin\"] ; ours\n\tfetch = x\n\tURL = \"git@github.com:o/r.git\" # here\n";
        assert_eq!(origin(c).as_deref(), Some("git@github.com:o/r.git"));
        assert_eq!(origin("[remote \"up\"]\nurl = x\n"), None);
    }

    #[test]
    fn folders_files_and_worktrees() {
        let d = crate::tempdir::Dir::new();
        let w = |p: &str, text: &str| {
            let f = d.path().join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, text).unwrap();
        };
        w("r/.git/config", "[remote \"origin\"]\n\turl = git@github.com:o/r.git\n");
        w("r/.git/HEAD", "ref: refs/heads/fix/login\n");
        w("r/web/a.ts", "");
        w("r/.git/worktrees/x/HEAD", "0123456789\n");
        w("r/.git/worktrees/x/commondir", "../..\n");
        w("r/wt/x/.git", &format!("gitdir: {}\n", d.path().join("r/.git/worktrees/x").display()));
        w("r/wt/x/b.ts", "");
        let u = |p: &str| url(&d.path().join(p).to_string_lossy());
        assert_eq!(u("r").as_deref(), Some("https://github.com/o/r"));
        assert_eq!(u("r/web").as_deref(), Some("https://github.com/o/r/tree/fix/login/web"));
        assert_eq!(u("r/web/a.ts").as_deref(), Some("https://github.com/o/r/blob/fix/login/web/a.ts"));
        assert_eq!(u("r/wt/x/b.ts").as_deref(), Some("https://github.com/o/r/blob/HEAD/b.ts"));
        assert_eq!((u(""), u("r/none")), (None, None));
        w("r/.github/a.yml", "");
        assert_eq!((u("r/.git"), u("r/.git/HEAD")), (None, None));
        assert_eq!(u("r/.github").as_deref(), Some("https://github.com/o/r/tree/fix/login/.github"));
    }
}
