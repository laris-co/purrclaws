//! Start over: the server's own files are moved aside, never deleted. Sessions and repositories stay where they are.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::App;
use crate::http::Fail;

#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(default)]
pub struct What {
    pub workspaces: bool,
    pub prefs: bool,
    pub uploads: bool,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Moved {
    /// the folder everything went to; `None` when there was nothing
    pub backup: Option<PathBuf>,
    pub moved: Vec<&'static str>,
}

pub fn reset(app: &App, what: What) -> Result<Moved, Fail> {
    let s = &app.settings;
    let stamp = chrono::Utc::now().format("%Y%m%d%H%M%S").to_string();
    // twice in one second: the first backup is not written into
    let backup = (0..)
        .map(|n| s.data("backups").join(if n == 0 { stamp.clone() } else { format!("{stamp}-{n}") }))
        .find(|p| !p.exists())
        .unwrap_or_default();
    let all = [
        (what.workspaces, s.data("workspaces"), "workspaces"),
        (what.prefs, s.data("prefs.json"), "prefs.json"),
        (what.prefs, s.data("icons"), "icons"),
        (what.uploads, s.uploads.clone(), "uploads"),
    ];
    let mut moved = Vec::new();
    for (_, from, name) in all.into_iter().filter(|(on, from, _)| *on && from.exists()) {
        std::fs::create_dir_all(&backup)?;
        shift(&from, &backup.join(name))
            .map_err(|e| Fail::new(500, format!("could not move {} to {}: {e}", from.display(), backup.display())))?;
        moved.push(name);
    }
    Ok(Moved { backup: (!moved.is_empty()).then_some(backup), moved })
}

/// Move a file or folder. The uploads may be on another disk (a volume of their own), where a rename cannot go: then
/// everything is copied first, and the old one goes only when that worked.
fn shift(from: &Path, to: &Path) -> std::io::Result<()> {
    match std::fs::rename(from, to) {
        Err(e) if e.kind() == std::io::ErrorKind::CrossesDevices => {}
        done => return done,
    }
    copy(from, to)?;
    if !from.is_dir() {
        return std::fs::remove_file(from);
    }
    // the folder itself may be a mount point: it stays, empty
    for e in std::fs::read_dir(from)? {
        let e = e?;
        if e.file_type()?.is_dir() { std::fs::remove_dir_all(e.path())? } else { std::fs::remove_file(e.path())? }
    }
    let _ = std::fs::remove_dir(from);
    Ok(())
}

fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
    for e in walkdir::WalkDir::new(from) {
        let e = e?;
        let at = match e.path().strip_prefix(from) {
            Ok(rel) if !rel.as_os_str().is_empty() => to.join(rel),
            _ => to.to_path_buf(),
        };
        if e.file_type().is_dir() {
            std::fs::create_dir_all(&at)?;
        } else if e.file_type().is_symlink() {
            std::os::unix::fs::symlink(std::fs::read_link(e.path())?, &at)?;
        } else {
            std::fs::copy(e.path(), &at)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_is_moved_aside_and_nothing_is_lost() {
        let (app, _d) = App::for_test();
        let s = &app.settings;
        let put = |p: PathBuf| {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "x").unwrap();
        };
        put(s.data("workspaces/a.json"));
        put(s.data("prefs.json"));
        put(s.uploads.join("one.png"));
        assert_eq!(reset(&app, What::default()).unwrap(), Moved { backup: None, moved: vec![] });
        let r = reset(&app, What { workspaces: true, prefs: true, uploads: true }).unwrap();
        assert_eq!(r.moved, ["workspaces", "prefs.json", "uploads"], "no icons were there");
        let b = r.backup.unwrap();
        assert!(b.join("workspaces/a.json").is_file() && b.join("prefs.json").is_file() && b.join("uploads/one.png").is_file());
        assert!(!s.uploads.exists() && !s.data("workspaces").exists());
        put(s.data("prefs.json"));
        let again = reset(&app, What { prefs: true, ..Default::default() }).unwrap().backup.unwrap();
        assert_ne!(again, b, "a second one in the same second has its own folder");
    }

    #[test]
    fn a_copy_is_whole() {
        let d = crate::tempdir::Dir::new();
        std::fs::create_dir_all(d.path().join("a/b")).unwrap();
        std::fs::write(d.path().join("a/b/c"), "x").unwrap();
        std::os::unix::fs::symlink("b/c", d.path().join("a/l")).unwrap();
        copy(&d.path().join("a"), &d.path().join("z")).unwrap();
        assert_eq!(std::fs::read_to_string(d.path().join("z/l")).unwrap(), "x");
    }
}
