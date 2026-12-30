//! An install from before the fence has its data in the home folder, where every command of an agent reads and writes it.
//! The first start behind the fence takes it in, before anything else runs: once, and whole or not at all.
//!
//! - It is copied into `.arriving`; a start that is cut off there begins again, and nothing was taken away yet.
//! - Then `.arriving` is called `.arrived`: from that moment on the new place counts. What is in it moves up, the old files
//!   go, and the folder goes last. A start that is cut off there goes on from where it was.
//! - A data folder with anything in it is never filled again. So a command that puts a `users.json` into the old place
//!   later puts it nowhere.
//!
//! Only files and folders come along. A link is somebody's way to another file, and behind the fence it would be opened with
//! more rights than whoever made it had.

use std::io::{Error, ErrorKind, Result};
use std::path::Path;

use super::den;

/// Programs the server starts write these themselves, so they stay where they are (`Settings::open`).
const STAYS: &[&str] = &["omp", "plugin-data", "plugins", "proof", "souls", "thclaws-folders"];
const ARRIVING: &str = ".arriving";
const ARRIVED: &str = ".arrived";

/// Take the data in `old` over into `data`. The answer is a line for the log, when there is something to say.
pub fn move_in(old: &Path, data: &Path) -> Result<Option<String>> {
    if old == data || !old.is_dir() {
        return Ok(None);
    }
    den::at(data, || take(old, data)).map_err(|e| Error::new(e.kind(), format!("could not take over {}: {e}", old.display())))
}

fn names(dir: &Path) -> Result<Vec<String>> {
    let mut all: Vec<String> = std::fs::read_dir(dir)?.map(|e| Ok(e?.file_name().to_string_lossy().into_owned())).collect::<Result<_>>()?;
    all.sort();
    Ok(all)
}

fn take(old: &Path, data: &Path) -> Result<Option<String>> {
    let (arriving, arrived) = (data.join(ARRIVING), data.join(ARRIVED));
    let theirs: Vec<String> = names(old)?.into_iter().filter(|n| !STAYS.contains(&n.as_str())).collect();
    if !arrived.is_dir() {
        if names(data)?.iter().any(|n| n != ARRIVING) {
            let left = ["users.json", "config.json", "workspaces"].iter().any(|n| theirs.iter().any(|t| t == n));
            return Ok(left.then(|| format!("{} has data of an older purrclaws; this one does not read it any more", old.display())));
        }
        if theirs.is_empty() {
            return Ok(None);
        }
        match std::fs::remove_dir_all(&arriving) {
            Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
            _ => std::fs::create_dir(&arriving)?,
        }
        for n in &theirs {
            copy(&old.join(n), &arriving.join(n))?;
        }
        std::fs::File::open(&arriving)?.sync_all()?;
        std::fs::rename(&arriving, &arrived)?;
        std::fs::File::open(data)?.sync_all()?;
    }
    let ours = names(&arrived)?;
    for n in &ours {
        std::fs::rename(arrived.join(n), data.join(n))?;
    }
    let mut left = Vec::new();
    for n in &theirs {
        let (from, to) = (old.join(n), data.join(n));
        match from.symlink_metadata() {
            Ok(m) if m.is_dir() && to.is_dir() => std::fs::remove_dir_all(&from)?,
            Ok(m) if m.is_file() && to.is_file() => std::fs::remove_file(&from)?,
            _ => left.push(n.as_str()),
        }
    }
    std::fs::remove_dir(&arrived)?;
    let rest = if left.is_empty() { String::new() } else { format!(" ({} stayed: no plain file)", left.join(", ")) };
    Ok(Some(format!("the data moved from {} to {}, where the agents' commands cannot open it{rest}", old.display(), data.display())))
}

fn copy(from: &Path, to: &Path) -> Result<()> {
    let m = from.symlink_metadata()?;
    if m.is_dir() {
        std::fs::create_dir(to)?;
        for n in names(from)? {
            copy(&from.join(&n), &to.join(&n))?;
        }
    } else if m.is_file() {
        std::fs::copy(from, to)?;
        std::fs::File::open(to)?.sync_all()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tempdir::Dir;

    fn put(at: &Path, what: &str) {
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, what).unwrap();
    }
    fn read(at: &Path) -> String {
        std::fs::read_to_string(at).unwrap_or_else(|_| "-".into())
    }
    fn install() -> (Dir, std::path::PathBuf, std::path::PathBuf) {
        let d = Dir::new();
        let (old, data) = (d.path().join("home/.config/purrbot"), d.path().join("var/data"));
        for (f, t) in
            [("users.json", "people"), ("pair-token", "t"), ("rooms/a.json", "room"), ("omp/agent/x", "omp"), ("plugin-data/mqtt/y", "p")]
        {
            put(&old.join(f), t);
        }
        std::fs::create_dir_all(&data).unwrap();
        (d, old, data)
    }

    #[test]
    fn once_and_only_what_is_the_servers() {
        let (_d, old, data) = install();
        std::os::unix::fs::symlink("/etc/passwd", old.join("link")).unwrap();
        let said = move_in(&old, &data).unwrap().unwrap();
        assert!(said.contains("the data moved from") && said.contains("(link stayed"), "{said}");
        assert_eq!((read(&data.join("users.json")), read(&data.join("rooms/a.json"))), ("people".into(), "room".into()));
        assert_eq!(names(&old).unwrap(), ["link", "omp", "plugin-data"], "what a program writes itself stays, and no key does");
        assert_eq!(names(&data).unwrap(), ["pair-token", "rooms", "users.json"], "no trace of the move");

        // a command of an agent puts an admin where the data used to be
        put(&old.join("users.json"), "me, admin");
        let said = move_in(&old, &data).unwrap().unwrap();
        assert!(said.contains("does not read it any more"), "{said}");
        assert_eq!(read(&data.join("users.json")), "people");
    }

    #[test]
    fn a_new_install_takes_nothing_later() {
        let d = Dir::new();
        let (old, data) = (d.path().join("old"), d.path().join("data"));
        std::fs::create_dir_all(&data).unwrap();
        assert_eq!(move_in(&old, &data).unwrap(), None);
        put(&data.join("owner-token"), "x");
        put(&old.join("user-sessions.json"), "mine");
        assert_eq!(move_in(&old, &data).unwrap(), None);
        assert_eq!(names(&data).unwrap(), ["owner-token"]);
    }

    #[test]
    fn a_start_that_was_cut_off_goes_on() {
        // while it copied: half a file is there, and the old ones are whole
        let (_d, old, data) = install();
        put(&data.join(".arriving/users.json"), "peo");
        move_in(&old, &data).unwrap();
        assert_eq!(read(&data.join("users.json")), "people");

        // after it was copied: one file is up, the others are not, and one old one is gone
        let (_d, old, data) = install();
        for f in ["rooms/a.json", "pair-token"] {
            put(&data.join(".arrived").join(f), &read(&old.join(f)));
        }
        std::fs::rename(old.join("users.json"), data.join("users.json")).unwrap();
        move_in(&old, &data).unwrap();
        assert_eq!(names(&data).unwrap(), ["pair-token", "rooms", "users.json"]);
        assert_eq!(names(&old).unwrap(), ["omp", "plugin-data"]);
    }
}
