//! Start over: the server's own files are moved aside, never deleted. Sessions and repositories stay where they are.

use std::io::ErrorKind;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use nix::fcntl::OFlag;
use serde::{Deserialize, Serialize};

use crate::App;
use crate::core::den::{self, Place};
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
    let all = [
        (what.workspaces, s.data("workspaces").path().to_path_buf(), "workspaces"),
        (what.prefs, s.data("prefs.json").path().to_path_buf(), "prefs.json"),
        (what.prefs, s.data("icons").path().to_path_buf(), "icons"),
        (what.uploads, s.uploads.clone(), "uploads"),
    ];
    let all: Vec<_> = all.into_iter().filter(|(on, from, _)| *on && den::inside(|| from.exists())).collect();
    if all.is_empty() {
        return Ok(Moved { backup: None, moved: vec![] });
    }
    let backup = den::inside(|| new_folder(s.data("backups").path()))?;
    let mut moved = Vec::new();
    for (_, from, name) in all {
        // no team, face, pin or choice is saved while its file is on the way out
        let _teams = (name != "uploads").then(|| app.teams.one_writer());
        let _saving = (name == "prefs.json").then(|| app.saving());
        match shift(&from, &backup.join(name), name == "uploads") {
            Ok(()) => moved.push(name),
            // another reset was faster
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(Fail::new(500, format!("could not move {} to {}: {e}", from.display(), backup.display()))),
        }
    }
    if moved.is_empty() {
        let _ = den::inside(|| std::fs::remove_dir(&backup));
        return Ok(Moved { backup: None, moved });
    }
    Ok(Moved { backup: Some(backup), moved })
}

/// A folder named after this second that nobody else has: two resets at once never write into the same one.
fn new_folder(backups: &Path) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(backups)?;
    let stamp = chrono::Utc::now().format("%Y%m%d%H%M%S").to_string();
    let mut at = backups.join(&stamp);
    for n in 1.. {
        match std::fs::create_dir(&at) {
            Err(e) if e.kind() == ErrorKind::AlreadyExists => at = backups.join(format!("{stamp}-{n}")),
            done => return done.map(|()| at),
        }
    }
    Ok(at)
}

/// Move a file or folder into the backup. The uploads may be on another disk, or be a disk of their own (a volume), where a
/// rename cannot go: then it goes piece by piece, and each piece is removed only after its own copy. Whatever goes wrong or
/// is written in the meantime, every file is in one of the two places.
///
/// `theirs`: the source is in a folder the agents write (the uploads). Behind the fence such a source is only ever opened as
/// anybody would, never from inside the den: a folder or a file swapped for a link while this walks would otherwise lead into
/// the data folder, and your people and keys would be moved along. The backup is in the data folder, so it opens inside.
fn shift(from: &Path, to: &Path, theirs: bool) -> std::io::Result<()> {
    if !(theirs && den::is_on()) {
        match den::inside(|| std::fs::rename(from, to)) {
            Err(e) if matches!(e.kind(), ErrorKind::CrossesDevices | ErrorKind::ResourceBusy) => {}
            // docker made the folder under its volume, and root owns that one: what is in the volume is still ours
            Err(e) if e.kind() == ErrorKind::PermissionDenied && from.is_dir() => {}
            done => return done,
        }
    }
    let kind = source(theirs, || from.symlink_metadata())?;
    if kind.is_dir() {
        den::inside(|| std::fs::create_dir_all(to))?;
        let all = source(theirs, || std::fs::read_dir(from)?.map(|e| Ok(e?.file_name())).collect::<std::io::Result<Vec<_>>>())?;
        for name in all {
            match shift(&from.join(&name), &to.join(&name), theirs) {
                Err(gone) if gone.kind() == ErrorKind::NotFound => {}
                done => done?,
            }
        }
        den::inside(|| std::fs::set_permissions(to, kind.permissions()))?;
        // a mount point stays, empty; so does a folder that got a new file just now
        let _ = source(theirs, || std::fs::remove_dir(from));
        return Ok(());
    }
    if kind.is_symlink() {
        let at = source(theirs, || std::fs::read_link(from))?;
        den::inside(|| std::os::unix::fs::symlink(at, to))?;
    } else if kind.is_file() {
        // the open file is read as any other; a link or a pipe that took its place since is refused or gives nothing
        let flags = (OFlag::O_NOFOLLOW | OFlag::O_NONBLOCK).bits();
        let mut read = source(theirs, || std::fs::OpenOptions::new().read(true).custom_flags(flags).open(from))?;
        let mode = read.metadata()?.permissions();
        let mut written = den::inside(|| std::fs::File::create(to))?;
        std::io::copy(&mut read, &mut written)?;
        written.set_permissions(mode)?;
    } else {
        return Ok(()); // a pipe or a socket holds nothing
    }
    source(theirs, || std::fs::remove_file(from))
}
/// Work on the source: in the data folder, unless it is the agents' own.
fn source<T>(theirs: bool, work: impl FnOnce() -> T) -> T {
    if theirs { work() } else { den::inside(work) }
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
        put(s.data.join("workspaces/a.json"));
        put(s.data.join("prefs.json"));
        put(s.uploads.join("one.png"));
        assert_eq!(reset(&app, What::default()).unwrap(), Moved { backup: None, moved: vec![] });
        let r = reset(&app, What { workspaces: true, prefs: true, uploads: true }).unwrap();
        assert_eq!(r.moved, ["workspaces", "prefs.json", "uploads"], "no icons were there");
        let b = r.backup.unwrap();
        assert!(b.join("workspaces/a.json").is_file() && b.join("prefs.json").is_file() && b.join("uploads/one.png").is_file());
        assert!(!s.uploads.exists() && !s.data.join("workspaces").exists());
        put(s.data.join("prefs.json"));
        let again = reset(&app, What { prefs: true, ..Default::default() }).unwrap().backup.unwrap();
        assert_ne!(again, b, "a second one in the same second has its own folder");
    }

    // /dev/shm is a disk of its own on Linux: a rename from there cannot work
    #[cfg(target_os = "linux")]
    #[test]
    fn from_another_disk_piece_by_piece() {
        use std::os::unix::fs::PermissionsExt;
        let d = crate::tempdir::Dir::new();
        let from = PathBuf::from(format!("/dev/shm/purrclaws-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(from.join("b")).unwrap();
        std::fs::write(from.join("b/c"), "x").unwrap();
        std::os::unix::fs::symlink("b/c", from.join("l")).unwrap();
        std::fs::set_permissions(from.join("b"), std::fs::Permissions::from_mode(0o700)).unwrap();
        let to = d.path().join("z");
        assert_eq!(std::fs::rename(&from, &to).unwrap_err().kind(), ErrorKind::CrossesDevices);
        shift(&from, &to, true).unwrap();
        assert_eq!(std::fs::read_to_string(to.join("l")).unwrap(), "x");
        assert_eq!(std::fs::metadata(to.join("b")).unwrap().permissions().mode() & 0o777, 0o700, "private stays private");
        assert!(!from.exists());
    }

    #[test]
    fn many_at_once_lose_nothing() {
        let (app, _d) = App::for_test();
        let prefs = app.settings.data("prefs.json");
        std::fs::create_dir_all(app.settings.data("backups")).unwrap();
        let written = std::sync::atomic::AtomicUsize::new(0);
        std::thread::scope(|s| {
            for n in 0..8 {
                let (app, prefs, written) = (&app, &prefs, &written);
                s.spawn(move || {
                    for i in 0..10 {
                        // a new file under the name, only where none is
                        let f = std::fs::OpenOptions::new().write(true).create_new(true).open(prefs);
                        if let Ok(mut f) = f {
                            std::io::Write::write_all(&mut f, format!("{n}-{i}").as_bytes()).unwrap();
                            written.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        }
                        reset(app, What { prefs: true, ..Default::default() }).unwrap();
                    }
                });
            }
        });
        let _ = reset(&app, What { prefs: true, ..Default::default() }).unwrap();
        let kept =
            std::fs::read_dir(app.settings.data("backups")).unwrap().filter(|e| e.as_ref().unwrap().path().join("prefs.json").exists());
        assert_eq!(kept.count(), written.load(std::sync::atomic::Ordering::Relaxed));
    }
}
