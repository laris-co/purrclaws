//! Every repository in ghq's folder, for New chat's picker: pick one by name instead of typing its path. The folder is
//! walked here, so ghq itself need not be installed. A tree can hold thousands of repositories, so the answer is kept and
//! served at once; asked again after five minutes it gives the kept list and walks behind it. The server walks once after
//! the start ([`warm`]).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::App;

/// GET /api/repos.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct List {
    /// where ghq puts a new one; `None`: this person has no ghq folder
    pub root: Option<String>,
    pub repos: Vec<String>,
}

const FRESH: Duration = Duration::from_secs(300);

#[derive(Default)]
pub struct Repos {
    kept: Mutex<Option<(Instant, Arc<List>)>>,
    /// one walk at a time, however many pages ask
    first: tokio::sync::Mutex<()>,
    behind: AtomicBool,
}

impl Repos {
    fn kept(&self) -> Option<(Instant, Arc<List>)> {
        self.kept.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }
}

async fn walk(app: &Arc<App>) -> Arc<List> {
    let (home, set, xdg) = (app.settings.home.clone(), app.env.var("GHQ_ROOT"), app.env.var("XDG_CONFIG_HOME"));
    let t0 = Instant::now();
    let Ok(list) = tokio::task::spawn_blocking(move || read(&home, set.as_deref(), xdg.as_deref())).await else {
        // it broke off: what is kept stays
        return app.repos.kept().map(|(_, l)| l).unwrap_or_default();
    };
    app.log.add("repos.walk", None, serde_json::json!({ "repos": list.repos.len(), "ms": t0.elapsed().as_millis() as u64 }));
    let list = Arc::new(list);
    *app.repos.kept.lock().unwrap_or_else(|p| p.into_inner()) = Some((Instant::now(), list.clone()));
    list
}

pub async fn list(app: &Arc<App>) -> Arc<List> {
    if let Some((at, l)) = app.repos.kept() {
        if at.elapsed() > FRESH && !app.repos.behind.swap(true, Ordering::AcqRel) {
            let app = app.clone();
            tokio::spawn(async move {
                walk(&app).await;
                app.repos.behind.store(false, Ordering::Release);
            });
        }
        return l;
    }
    let _one = app.repos.first.lock().await;
    match app.repos.kept() {
        Some((_, l)) => l,
        None => walk(app).await,
    }
}

/// The first walk, behind the start of the server.
pub fn warm(app: &Arc<App>) {
    let app = app.clone();
    tokio::spawn(async move { list(&app).await });
}

fn read(home: &Path, set: Option<&str>, xdg: Option<&str>) -> List {
    let roots = roots(home, set, xdg);
    let mut found = BTreeSet::new();
    for (n, root) in roots.iter().enumerate() {
        collect(root, n == 0, &mut found);
    }
    List { root: roots.first().map(|r| r.to_string_lossy().into_owned()), repos: found.into_iter().collect() }
}

// ghq's own order: GHQ_ROOT, else git's ghq.root (the last one written is where new ones go), else ~/ghq if it is there
fn roots(home: &Path, set: Option<&str>, xdg: Option<&str>) -> Vec<PathBuf> {
    let expand = |s: &str| match s.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => home.join(rest.trim_start_matches('/')),
        _ => PathBuf::from(s),
    };
    let named: Vec<PathBuf> = match set {
        Some(s) => std::env::split_paths(s).map(|p| expand(&p.to_string_lossy())).collect(),
        None => {
            let mut all = Vec::new();
            let xdg = xdg.map(PathBuf::from).unwrap_or_else(|| home.join(".config"));
            for f in [PathBuf::from("/etc/gitconfig"), xdg.join("git/config"), home.join(".gitconfig")] {
                git_config(&f, home, 0, &mut all);
            }
            all.reverse();
            all.iter().map(|r| expand(r)).collect()
        }
    };
    let named = if named.is_empty() { Vec::from_iter(Some(home.join("ghq")).filter(|d| d.is_dir())) } else { named };
    let mut out: Vec<PathBuf> = Vec::new();
    for r in named.into_iter().filter(|r| r.is_absolute()) {
        let r = std::fs::canonicalize(&r).unwrap_or(r);
        if !out.contains(&r) {
            out.push(r);
        }
    }
    out
}

/// Every `ghq.root` in a git config file and the files it includes (`ghq.<address>.root` too), in the order written.
fn git_config(file: &Path, home: &Path, depth: u8, out: &mut Vec<String>) {
    let Ok(text) = std::fs::read_to_string(file) else { return };
    let mut section = String::new();
    for line in text.lines() {
        let mut line = line.trim();
        if let Some(rest) = line.strip_prefix('[') {
            let Some((name, after)) = rest.split_once(']') else { continue };
            section = name.split([' ', '\t', '"', '.']).next().unwrap_or_default().to_lowercase();
            line = after.trim();
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        let (key, value) = (key.trim().to_lowercase(), config_value(value));
        match (section.as_str(), key.as_str()) {
            ("ghq", "root") if !value.is_empty() => out.push(value),
            ("include", "path") if depth < 5 => {
                let p = match value.strip_prefix("~/") {
                    Some(rest) => home.join(rest),
                    None => file.parent().unwrap_or(home).join(&value),
                };
                git_config(&p, home, depth + 1, out);
            }
            _ => {}
        }
    }
}

// a value as git reads it: quotes, escapes, a comment behind it
fn config_value(raw: &str) -> String {
    let (mut out, mut quoted, mut chars) = (String::new(), false, raw.trim().chars());
    while let Some(c) = chars.next() {
        match c {
            '"' => quoted = !quoted,
            '\\' => out.extend(chars.next()),
            '#' | ';' if !quoted => return out.trim_end().into(),
            c => out.push(c),
        }
    }
    out
}

/// `github.com`: what stands under ghq's root for a real host. Piles beside them (`_archive`, `.rescue-…`, a repository
/// put there by hand) are not picked from.
fn is_host(name: &str) -> bool {
    let mut c = name.chars();
    c.next().is_some_and(|f| f != '.' && f != '_') && c.as_str().trim_end_matches('.').contains('.')
}

fn is_repo(dir: &Path) -> bool {
    [".git", ".hg", ".svn", "_darcs", ".pijul", ".bzr", ".fslckout", "_FOSSIL_"].iter().any(|v| dir.join(v).exists())
}

// a repository's own folders are not looked into; hidden folders are left out, wherever they are
fn collect(root: &Path, main: bool, found: &mut BTreeSet<String>) {
    if !main && root.components().any(|c| c.as_os_str().to_string_lossy().starts_with('.')) {
        return;
    }
    let mut todo = vec![(root.to_path_buf(), main)];
    while let Some((dir, hosts)) = todo.pop() {
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let name = e.file_name();
            let Some(name) = name.to_str() else { continue };
            if name.starts_with('.') || (hosts && !is_host(name)) {
                continue;
            }
            let Ok(kind) = e.file_type() else { continue };
            let path = e.path();
            // a link counts when it leads to a repository, and is not followed further (it could lead back here)
            if (kind.is_dir() || kind.is_symlink() && path.is_dir()) && is_repo(&path) {
                found.extend(path.to_str().map(String::from));
            } else if kind.is_dir() {
                todo.push((path, false));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo(at: &Path) {
        std::fs::create_dir_all(at.join(".git")).unwrap();
    }

    #[test]
    fn repositories_in_a_host_folder_and_not_the_piles_beside_them() {
        let d = crate::tempdir::Dir::new();
        let (root, second) = (d.path().join("Code"), d.path().join("More"));
        for p in [
            "github.com/ann/one",
            "github.com/ann/one/vendor/inner",
            "gitlab.com/group/sub/proj",
            "_husks-1/old",
            ".rescue/x",
            "by-hand",
            "github.com/ann/.retired/two",
        ] {
            repo(&root.join(p));
        }
        std::fs::create_dir_all(root.join("github.com/ann/tree")).unwrap();
        std::fs::write(root.join("github.com/ann/tree/.git"), "gitdir: /somewhere").unwrap();
        std::fs::create_dir_all(root.join("github.com/ann/plain/deep")).unwrap();
        std::os::unix::fs::symlink(&root, root.join("github.com/ann/loop")).unwrap();
        repo(&second.join("elsewhere/three"));
        let set = format!("{}:{}", root.display(), second.display());
        let l = read(d.path(), Some(&set), None);
        let want = ["Code/github.com/ann/one", "Code/github.com/ann/tree", "Code/gitlab.com/group/sub/proj", "More/elsewhere/three"];
        assert_eq!(l.repos, want.map(|p| d.path().join(p).display().to_string()));
        assert_eq!(l.root.as_deref(), root.to_str());
    }

    #[test]
    fn the_root_is_in_gits_config() {
        let d = crate::tempdir::Dir::new();
        let home = d.path();
        assert_eq!(roots(home, None, Some("/nowhere")), Vec::<PathBuf>::new(), "no ghq here");
        std::fs::create_dir_all(home.join("ghq")).unwrap();
        assert_eq!(roots(home, None, Some("/nowhere")), [home.join("ghq")]);
        std::fs::write(home.join("more.conf"), "[ghq]\n\troot = ~/included # mine\n").unwrap();
        std::fs::write(
            home.join(".gitconfig"),
            "[user]\n name = x\n root = /no\n[include]\n path = more.conf\n[GHQ]\n Root = \"/a b;c\"\n[ghq \"https://x.example\"] root = /third\n",
        )
        .unwrap();
        // the last one written is the first
        assert_eq!(roots(home, None, Some("/nowhere")), [PathBuf::from("/third"), "/a b;c".into(), home.join("included")]);
        assert_eq!(roots(home, Some("~/x"), None), [home.join("x")]);
    }

    #[tokio::test]
    async fn the_list_is_kept() {
        let (app, d) = App::for_test();
        app.env.set("GHQ_ROOT", d.path().join("Code").to_str().unwrap());
        repo(&d.path().join("Code/github.com/ann/one"));
        let a = list(&app).await;
        assert_eq!(a.repos.len(), 1);
        repo(&d.path().join("Code/github.com/ann/two"));
        assert!(Arc::ptr_eq(&a, &list(&app).await), "no second walk within five minutes");
        // an old list is answered at once, and a new one follows
        app.repos.kept.lock().unwrap().as_mut().unwrap().0 = Instant::now().checked_sub(FRESH * 2).unwrap();
        assert!(Arc::ptr_eq(&a, &list(&app).await));
        for _ in 0..200 {
            if list(&app).await.repos.len() == 2 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the walk behind the answer never came");
    }
}
