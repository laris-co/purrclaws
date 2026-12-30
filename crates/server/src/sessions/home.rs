//! Where a turn runs and where its transcript lives. A new session asked for inside a repository starts at the repository's
//! root, so its history stays with the repository's others; the model is told the folder it was asked for. Every engine's
//! transcript is kept in `~/.purrbot/projects/<folder>/<session>.jsonl`.

use std::path::{Path, PathBuf};

use crate::App;

/// The folder name of a path: every character outside A-Z a-z 0-9 is a dash (`/home/a.b` is `-home-a-b`).
pub fn dir_name(cwd: &str) -> String {
    // the old server counted UTF-16 units, and folders it made must be found again
    cwd.encode_utf16().map(|u| char::from_u32(u as u32).filter(char::is_ascii_alphanumeric).unwrap_or('-')).collect()
}

/// The path with its links resolved; a folder that cannot be read comes back as given.
pub fn real(cwd: &Path) -> PathBuf {
    std::fs::canonicalize(cwd).unwrap_or_else(|_| cwd.into())
}

/// A folder's place in `~/.purrbot/projects`.
pub fn project_dir(app: &App, cwd: &Path) -> PathBuf {
    app.settings.transcripts.join("projects").join(dir_name(&real(cwd).to_string_lossy()))
}
pub fn transcript(app: &App, cwd: &Path, session: &str) -> PathBuf {
    project_dir(app, cwd).join(format!("{session}.jsonl"))
}

/// The root of the git checkout that holds this folder (a linked worktree's own root): the nearest folder up with a
/// `.git` in it. Read from the disk; no git is started.
pub fn git_root(dir: &Path) -> Option<PathBuf> {
    real(dir).ancestors().find(|d| d.join(".git").exists()).map(Into::into)
}

pub struct Home {
    /// where the turn runs
    pub cwd: PathBuf,
    /// the folder it was asked for, inside `cwd`; empty when they are the same
    pub sub: String,
}

/// A new session goes to the repository's root; a resumed one stays where its transcript is.
pub fn turn_home(app: &App, asked: &Path, session: Option<&str>) -> Home {
    let here = Home { cwd: asked.into(), sub: String::new() };
    let Some(root) = git_root(asked) else { return here };
    let real = real(asked);
    if root == real {
        return here;
    }
    if let Some(s) = session
        && (transcript(app, &real, s).exists() || !transcript(app, &root, s).exists())
    {
        return here;
    }
    let sub = real.strip_prefix(&root).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    Home { cwd: root, sub }
}

/// The line a moved turn gets, so the model works where it was asked.
pub fn sub_note(home: &Home, asked: &Path) -> Option<String> {
    (!home.sub.is_empty()).then(|| {
        format!(
            "You were asked to work in {} ({} inside this repo). This session started at the repo root so its history stays with the repo's other sessions: cd into that folder for commands and keep new files there unless the task says otherwise.",
            asked.display(),
            home.sub
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_session_starts_at_the_repository_root() {
        let (app, d) = App::for_test();
        let repo = d.path().join("repo");
        std::fs::create_dir_all(repo.join("web/src")).unwrap();
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let h = turn_home(&app, &repo.join("web/src"), None);
        assert_eq!((h.cwd, h.sub.as_str()), (real(&repo), "web/src"));
        assert_eq!(turn_home(&app, &repo, None).sub, "");
        assert_eq!(turn_home(&app, d.path(), None).sub, "", "outside git: where it was asked");
        assert_eq!(dir_name("/home/a.b/c_d"), "-home-a-b-c-d");
    }
}
