//! A person with role user talks to a team bot from a folder of their own inside the bot's: `.purrbot-users/<login>`. A bot
//! works on this computer as the server's own user, and the server trusts this computer, so without walls a person could
//! have their bot read the pairing token or make them admin. The walls, on every turn of theirs:
//!
//! 1. the engine gets a [`purr_engine::Fence`]: files only inside their folder, no shell, no network. (The Bun server gave
//!    them a shell in a bubblewrap or Seatbelt sandbox; there is none here, so there are no processes to limit or sweep.)
//! 2. what writes needs an admin's yes, or the admin's choice "accept edits" for all people (Settings > People); nothing a
//!    person writes may steer an engine or git later ([`steers`]), in no mode;
//! 3. one turn at a time per person, a limit on its time and on the size of their folder.
//!
//! ANY turn in such a folder runs like that, an admin's too: files a person left there must not steer it.

use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::http::Fail;
use crate::sessions::home;

const USERS: &str = ".purrbot-users";

/// The engines that keep a [`purr_engine::Fence`]. An engine a plugin brings runs its own shell: not for a person.
pub const KEEPS_THE_FENCE: [&str; 3] = ["thclaws", "omp", "fake"];

/// What a person's turn may use, from `PURRBOT_USER_*`.
#[derive(Debug, Clone, PartialEq)]
pub struct Limits {
    pub disk_mb: f64,
    pub turn_min: f64,
    /// one file
    pub file_mb: f64,
}
impl Default for Limits {
    fn default() -> Self {
        Self { disk_mb: 500.0, turn_min: 20.0, file_mb: 200.0 }
    }
}
impl Limits {
    pub fn from_env() -> Self {
        let n = |name: &str, or: f64| {
            std::env::var(name).ok().and_then(|v| v.trim().parse().ok()).filter(|n: &f64| n.is_finite() && *n > 0.0).unwrap_or(or)
        };
        let d = Self::default();
        Self {
            disk_mb: n("PURRBOT_USER_DISK_MB", d.disk_mb),
            turn_min: n("PURRBOT_USER_TURN_MIN", d.turn_min),
            file_mb: n("PURRBOT_USER_FILE_MB", d.file_mb),
        }
    }
    pub fn time(&self) -> Duration {
        Duration::from_secs_f64((self.turn_min * 60.0).min(86_400.0 * 30.0))
    }
}

/// The name of a person's folder: their login where it is a plain name, else a readable part and a short hash behind a `~`
/// (which no plain name has), so two logins never share a folder and none can name a way out.
fn folder_name(login: &str) -> String {
    let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || "._-".contains(c);
    if login.starts_with(|c: char| c.is_ascii_alphanumeric()) && login.len() <= 80 && login.chars().all(plain) {
        return login.into();
    }
    let safe: String = login.to_lowercase().chars().map(|c| if plain(c) { c } else { '_' }).take(60).collect();
    let hash: String = Sha256::digest(login.as_bytes()).iter().take(4).map(|b| format!("{b:02x}")).collect();
    format!("{}~{hash}", safe.trim_start_matches('.'))
}

/// The person's own folder inside a bot's, made when it is not there.
pub fn user_scratch(bot_cwd: &str, login: &str) -> Result<String, Fail> {
    let root = Path::new(bot_cwd).join(USERS);
    let dir = root.join(folder_name(login));
    std::fs::create_dir_all(&dir)?;
    // never committed with the bot's repository
    let ignore = root.join(".gitignore");
    if !ignore.exists() {
        std::fs::write(ignore, "*\n")?;
    }
    Ok(dir.to_string_lossy().into_owned())
}

/// A person's folder, or a place inside one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scratch {
    /// the bot's folder it lies in
    pub bot: PathBuf,
    /// whose it is, by the folder's name; empty for the folder of all people
    pub name: String,
    /// the person's folder itself
    pub root: PathBuf,
}

/// Whose folder is this, if it is one? Also through a link.
pub fn scratch_of(dir: &Path) -> Option<Scratch> {
    [dir.to_path_buf(), home::real(dir)].iter().find_map(|p| {
        let all = p.ancestors().find(|a| a.file_name().is_some_and(|n| n == USERS))?;
        // the outermost one: a folder of that name a person made in theirs is still theirs
        let all = all.ancestors().filter(|a| a.file_name().is_some_and(|n| n == USERS)).last().unwrap_or(all);
        let name = p.strip_prefix(all).ok()?.components().next().map(|c| c.as_os_str().to_string_lossy().into_owned()).unwrap_or_default();
        Some(Scratch {
            bot: all.parent().unwrap_or(Path::new("/")).into(),
            root: if name.is_empty() { all.into() } else { all.join(&name) },
            name,
        })
    })
}

/// Why herdr and the terminal do not open such a folder.
pub fn scratch_refusal(dir: &Path) -> Option<String> {
    let s = scratch_of(dir)?;
    let name = s.name.split('~').next().filter(|n| !n.is_empty()).unwrap_or("a person");
    Some(format!(
        "this is {name}'s chat folder: it runs only fenced, as their chat does. Continue it in the chat (fenced like theirs), not in herdr or a terminal."
    ))
}

/// Why this folder is too large for another turn. Walks it: call it off the async threads.
pub fn over_disk(limits: &Limits, dir: &Path) -> Option<String> {
    let max = (limits.disk_mb * 1024.0 * 1024.0) as u64;
    let mut sum = 0u64;
    for e in walkdir::WalkDir::new(dir).follow_links(false).into_iter().flatten() {
        #[cfg(unix)]
        let size = e.metadata().map(|m| std::os::unix::fs::MetadataExt::blocks(&m) * 512).unwrap_or(0);
        #[cfg(not(unix))]
        let size = e.metadata().map(|m| m.len()).unwrap_or(0);
        sum += size;
    }
    (sum > max).then(|| {
        format!("your folder holds {} MB, over the {} MB limit: ask an admin to clear it", sum.div_ceil(1024 * 1024), limits.disk_mb)
    })
}

/// Where a path really leads, for a file that may not exist yet: links resolved as far as there is something. `None` when
/// that cannot be said (a `..` behind something that is not there, a link that leads nowhere).
fn settle(path: &Path) -> Option<PathBuf> {
    let (mut base, mut rest) = (path.to_path_buf(), Vec::new());
    loop {
        if let Ok(real) = std::fs::canonicalize(&base) {
            return Some(rest.iter().rev().fold(real, |p, n| p.join(n)));
        }
        if std::fs::symlink_metadata(&base).is_ok() {
            return None;
        }
        rest.push(base.file_name()?.to_os_string());
        base = base.parent()?.to_path_buf();
    }
}

/// `path` as a tool named it, inside `root`: the part below it. `None`: it leads outside, or cannot be told.
pub fn below(root: &Path, cwd: &Path, path: &str) -> Option<PathBuf> {
    if path.is_empty() || path.starts_with('~') || path.contains("://") || path.contains('\0') {
        return None;
    }
    settle(&cwd.join(path))?.strip_prefix(home::real(root)).ok().map(Into::into)
}

/// Where the file really is that a tool names, when its name says another place: there is a link on the way. The inner `None`
/// is a link that leads to nothing yet.
pub fn leads_to(home: &Path, cwd: &Path, name: &str) -> Option<Option<PathBuf>> {
    if name.is_empty() || name.contains("://") || name.contains('\0') {
        return None;
    }
    let real = home::real(cwd);
    let full = match name.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None => real.join(Path::new(name).strip_prefix(cwd).unwrap_or(Path::new(name))),
    };
    let mut says = PathBuf::new();
    for part in full.components() {
        match part {
            Component::ParentDir => drop(says.pop()),
            Component::CurDir => {}
            p => says.push(p),
        }
    }
    let is = settle(&full);
    (is.as_ref() != Some(&says)).then_some(is)
}

/// The files a tool call names, wherever in its input; `None` when it cannot be told (a patch in a text, no path at all).
pub fn paths_of(input: &Value) -> Option<Vec<&str>> {
    const PATH: [&str; 12] = [
        "path",
        "file_path",
        "filePath",
        "filepath",
        "file",
        "filename",
        "notebook_path",
        "target_file",
        "new_path",
        "old_path",
        "destination",
        "source",
    ];
    fn walk<'a>(v: &'a Value, depth: usize, out: &mut Vec<&'a str>) -> bool {
        match v {
            Value::Object(o) => o.iter().all(|(k, v)| match v {
                Value::String(s) if PATH.contains(&k.as_str()) => {
                    out.push(s);
                    true
                }
                Value::String(_) => !["patch", "diff", "input"].contains(&k.as_str()),
                _ => depth < 6 && walk(v, depth + 1, out),
            }),
            Value::Array(a) => a.iter().all(|v| match v {
                Value::Object(_) | Value::Array(_) => depth < 6 && walk(v, depth + 1, out),
                _ => true,
            }),
            _ => true,
        }
    }
    let mut out = Vec::new();
    // a list of plain paths: `paths`, `files`
    for k in ["paths", "files"] {
        out.extend(input[k].as_array().into_iter().flatten().filter_map(Value::as_str));
    }
    (walk(input, 0, &mut out) && !out.is_empty()).then_some(out)
}

// as a Mac's disk compares names: `AGENTS.md` is also `agents.md`, and `agentſ.md` with the long s (its capital is S)
fn names(p: &Path) -> impl Iterator<Item = String> {
    p.components().filter_map(|c| if let Component::Normal(n) = c { Some(n.to_string_lossy().to_uppercase().to_lowercase()) } else { None })
}

/// Would this file (below the folder) make something run later: git's hooks, an engine's own settings, a folder's
/// environment? "Accept edits" does not cover these.
pub fn starts_programs(below: &Path) -> bool {
    names(below).any(|n| {
        [".git", ".claude", ".thclaws", ".omp", ".pi", ".mcp.json", ".envrc", ".tool-versions", "mise.toml", ".mise.toml"]
            .contains(&n.as_str())
    })
}

/// As [`starts_programs`], and what an engine reads as orders. A person's turn never writes these.
pub fn steers(below: &Path) -> bool {
    starts_programs(below)
        || names(below).any(|n| {
            let orders = ["claude", "agents", "thclaws", "system", "append_system"].iter().any(|p| n.starts_with(p)) && n.ends_with(".md");
            orders || n.starts_with(".env") || n == ".nvmrc" || n == ".agents" || n == ".agent"
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_folder_of_their_own() {
        let d = crate::tempdir::Dir::new();
        let bot = d.path().join("alpha");
        std::fs::create_dir_all(&bot).unwrap();
        let at = |l: &str| user_scratch(bot.to_str().unwrap(), l).unwrap();
        assert!(at("mai").ends_with("/alpha/.purrbot-users/mai"));
        let all: Vec<String> =
            ["ann@example.com", "ann_example.com", "ann+example.com", "..", ".", "../../x", "", "Mai", "ใหม่"].map(at).into();
        for (n, a) in all.iter().enumerate() {
            assert_eq!(Path::new(a).parent().unwrap(), bot.join(USERS), "{a}");
            assert!(all[..n].iter().all(|b| a != b), "{a} is shared");
        }
        assert_eq!(std::fs::read_to_string(bot.join(".purrbot-users/.gitignore")).unwrap(), "*\n");
        let mai = bot.join(".purrbot-users/mai");
        let s = scratch_of(&mai.join("a/.purrbot-users/ben")).unwrap();
        assert_eq!((s.bot.as_path(), s.name.as_str(), s.root.as_path()), (bot.as_path(), "mai", mai.as_path()));
        assert!(scratch_of(&bot).is_none() && scratch_refusal(&bot).is_none());
        assert!(scratch_refusal(&mai).unwrap().starts_with("this is mai's chat folder"));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&mai, d.path().join("link")).unwrap();
            assert_eq!(scratch_of(&d.path().join("link")).unwrap().name, "mai");
        }
    }

    #[test]
    fn a_folder_over_its_size() {
        let d = crate::tempdir::Dir::new();
        std::fs::write(d.path().join("f"), vec![1; 2 * 1024 * 1024]).unwrap();
        let mut l = Limits { disk_mb: 1.0, ..Default::default() };
        assert!(over_disk(&l, d.path()).unwrap().contains("over the 1 MB limit"));
        l.disk_mb = 500.0;
        assert!(over_disk(&l, d.path()).is_none());
    }

    #[test]
    fn what_lies_below_a_folder() {
        let d = crate::tempdir::Dir::new();
        let root = d.path().join("app");
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::create_dir_all(d.path().join("app2")).unwrap();
        std::fs::write(d.path().join("secret"), "x").unwrap();
        #[cfg(unix)]
        for (to, name) in [("..", "up"), ("../secret", "s"), ("../not-there", "dangling")] {
            std::os::unix::fs::symlink(to, root.join(name)).unwrap();
        }
        let b = |p: &str| below(&root, &root, p);
        assert_eq!(b("src/new/a.txt"), Some("src/new/a.txt".into()));
        assert_eq!(b("src/../b.txt"), Some("b.txt".into()));
        assert_eq!(b(root.join("a").to_str().unwrap()), Some("a".into()));
        for out in
            ["../secret", "/etc/passwd", "up/secret", "s", "dangling", "~/x", "", "new/../../secret", "../app2/x", "memory://x", "a\0b"]
        {
            assert_eq!(b(out), None, "{out:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_name_that_leads_elsewhere() {
        let d = crate::tempdir::Dir::new();
        let home = home::real(d.path());
        let app = home.join("app");
        std::fs::create_dir_all(app.join(".git/hooks")).unwrap();
        std::fs::create_dir_all(app.join("src")).unwrap();
        std::fs::write(home.join("bashrc"), "x").unwrap();
        for (to, name) in [("../bashrc", "notes.txt"), (".git/hooks", "docs"), ("../new", "loose"), ("src", "s")] {
            std::os::unix::fs::symlink(to, app.join(name)).unwrap();
        }
        std::os::unix::fs::symlink(&app, home.join("other-name")).unwrap();
        let l = |n: &str| leads_to(&home, &app, n);
        for plain in ["src/a.rs", "new/b.txt", "./src/../c", "~/bashrc", "https://x.y/z", ""] {
            assert_eq!(l(plain), None, "{plain}");
        }
        assert_eq!(l(app.join("src/a.rs").to_str().unwrap()), None);
        assert_eq!(l("notes.txt"), Some(Some(home.join("bashrc"))));
        assert_eq!(l("docs/pre-commit"), Some(Some(app.join(".git/hooks/pre-commit"))));
        assert_eq!(l("docs/../x"), Some(Some(app.join(".git/x"))), "as the kernel reads it");
        assert_eq!(l("loose"), Some(None));
        // the folder itself is behind a link: its files are where they say
        let linked = home.join("other-name");
        assert_eq!(leads_to(&home, &linked, "src/a.rs"), None);
        assert_eq!(leads_to(&home, &linked, linked.join("src/a.rs").to_str().unwrap()), None);
    }

    #[test]
    fn the_files_a_call_names() {
        let p = |v: &Value| paths_of(v).map(|p| p.into_iter().map(String::from).collect::<Vec<_>>());
        assert_eq!(p(&json!({ "file_path": "a", "content": "path: /etc" })), Some(vec!["a".into()]));
        assert_eq!(p(&json!({ "edits": [{ "path": "a", "old": "x" }, { "path": "b" }] })), Some(vec!["a".into(), "b".into()]));
        assert_eq!(p(&json!({ "paths": ["a", "b"] })), Some(vec!["a".into(), "b".into()]));
        assert_eq!(p(&json!({ "content": "x" })), None);
        assert_eq!(p(&json!({ "path": "a", "patch": "*** Update File: /etc/passwd" })), None, "a patch may name others");
        assert_eq!(p(&json!("a")), None);
    }

    #[test]
    fn files_that_steer() {
        for f in [".git/hooks/pre-commit", "a/.Claude/settings.json", ".thclaws/mcp.json", ".thclawſ/mcp.json", ".envrc", "x/.mcp.json"] {
            assert!(starts_programs(Path::new(f)) && steers(Path::new(f)), "{f}");
        }
        for f in ["CLAUDE.local.md", "a/AGENTS.md", "agentſ.md", ".env.production"] {
            assert!(!starts_programs(Path::new(f)) && steers(Path::new(f)), "{f}");
        }
        assert!(!steers(Path::new("src/git.rs")) && !steers(Path::new("notes/claude.txt")) && !steers(Path::new("README.md")));
    }
}
