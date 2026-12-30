//! Reading and writing purrclaws' own files: a reader never sees half a file, and a broken one is the empty value, not a
//! crash (a person may have edited it).
//!
//! What is in the data folder may be behind the fence ([`super::den`]). The functions here open it, each for its own moment, and
//! they know it by its type ([`den::DenPath`], what `Settings::data` gives). Any other path is opened as anybody would.

use std::fs::{File, Metadata};
use std::io::{Read, Write};
use std::path::Path;

use serde::Serialize;
use serde::de::DeserializeOwned;

use super::den::Place;

pub fn read(at: &(impl Place + ?Sized)) -> std::io::Result<Vec<u8>> {
    at.work(|| std::fs::read(at.path()))
}
pub fn read_text(at: &(impl Place + ?Sized)) -> std::io::Result<String> {
    at.work(|| std::fs::read_to_string(at.path()))
}
/// For reading. What counts is the moment it is opened: the open file is read as any other.
pub fn open(at: &(impl Place + ?Sized)) -> std::io::Result<File> {
    at.work(|| File::open(at.path()))
}
pub fn metadata(at: &(impl Place + ?Sized)) -> std::io::Result<Metadata> {
    at.work(|| std::fs::metadata(at.path()))
}
pub fn exists(at: &(impl Place + ?Sized)) -> bool {
    metadata(at).is_ok()
}
pub fn remove(at: &(impl Place + ?Sized)) -> std::io::Result<()> {
    at.work(|| std::fs::remove_file(at.path()))
}

/// The file's value, or the default when it is missing or broken.
pub fn read_json<T: DeserializeOwned + Default>(at: &(impl Place + ?Sized)) -> T {
    read(at).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// A file that somebody else wrote (a team file, a bot's own bot.json), whole. Only a real file of at most `max` bytes: a
/// pipe would hold its reader for ever, and `/dev/zero` has no end.
pub fn read_small(at: &(impl Place + ?Sized), max: u64) -> std::io::Result<Vec<u8>> {
    let m = metadata(at)?;
    if !m.is_file() {
        return Err(std::io::Error::other(format!("{} is not a file", at.path().display())));
    }
    let mut out = Vec::new();
    open(at)?.take(max + 1).read_to_end(&mut out)?;
    if out.len() as u64 > max {
        return Err(std::io::Error::other(format!("{} is larger than {} MB", at.path().display(), max >> 20)));
    }
    Ok(out)
}

/// Tells a file from what it was before: when it was written, its size, and which file it is ([`write`] makes a new one each
/// time, so also two of one size in the same moment are two).
pub type Version = (std::time::SystemTime, u64, u64);
pub fn version(at: &(impl Place + ?Sized)) -> Option<Version> {
    use std::os::unix::fs::MetadataExt;
    let m = metadata(at).ok()?;
    Some((m.modified().ok()?, m.len(), m.ino()))
}

/// Write the whole file or nothing: a temporary one beside it takes its place. Two spaces, like the Bun server wrote.
pub fn write_json<T: Serialize + ?Sized>(at: &(impl Place + ?Sized), value: &T) -> std::io::Result<()> {
    write(at, &serde_json::to_vec_pretty(value).map_err(std::io::Error::other)?, false)
}

/// As [`write_json`], readable by this user only (tokens, password hashes, transcripts).
pub fn write_private_json<T: Serialize + ?Sized>(at: &(impl Place + ?Sized), value: &T) -> std::io::Result<()> {
    write(at, &serde_json::to_vec_pretty(value).map_err(std::io::Error::other)?, true)
}

pub fn write(at: &(impl Place + ?Sized), bytes: &[u8], private: bool) -> std::io::Result<()> {
    at.work(|| write_here(at.path(), bytes, private))
}
fn write_here(path: &Path, bytes: &[u8], private: bool) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = dir.join(format!(".{name}.{}.tmp", uuid::Uuid::new_v4().simple()));
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(if private { 0o600 } else { 0o644 });
    }
    let done = o.open(&tmp).and_then(|mut f| f.write_all(bytes)).and_then(|()| std::fs::rename(&tmp, path));
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

/// A program on a Mac starts with 256 open files at most, and a server has one per page that listens, per session it
/// writes, per program it runs. Asks the system for what other servers ask for; more than it allows it does not give.
pub fn enough_open_files() {
    use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
    /// the most a Mac gives a program
    const ENOUGH: u64 = 10_240;
    let now = getrlimit(Resource::Nofile);
    let most = now.maximum.unwrap_or(ENOUGH).min(ENOUGH);
    if now.current.is_some_and(|c| c < most) {
        let _ = setrlimit(Resource::Nofile, Rlimit { current: Some(most), maximum: now.maximum });
    }
}

/// Add one line to a log file (JSON lines), made readable by this user only.
pub fn append_line(at: &(impl Place + ?Sized), value: &impl Serialize) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(value).map_err(std::io::Error::other)?;
    line.push(b'\n');
    at.work(|| append(at.path(), &line))
}
fn append(path: &Path, line: &[u8]) -> std::io::Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let mut o = std::fs::OpenOptions::new();
    o.append(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    // one write call: lines of two writers never mix
    o.open(path)?.write_all(line)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn whole_or_nothing_and_broken_is_empty() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("a/b.json");
        let v: BTreeMap<String, u32> = read_json(&f);
        assert!(v.is_empty());
        write_private_json(&f, &BTreeMap::from([("x", 1)])).unwrap();
        assert_eq!(read_json::<BTreeMap<String, u32>>(&f)["x"], 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o600);
        }
        std::fs::write(&f, "{ not json").unwrap();
        assert!(read_json::<BTreeMap<String, u32>>(&f).is_empty());
        assert_eq!(std::fs::read_dir(f.parent().unwrap()).unwrap().count(), 1, "no temporary file stays");
    }

    #[test]
    fn a_small_file_and_what_is_none() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("f");
        std::fs::write(&f, "12345").unwrap();
        assert_eq!(read_small(&f, 5).unwrap(), b"12345");
        assert!(read_small(&f, 4).unwrap_err().to_string().contains("is larger than"));
        assert!(read_small(d.path(), 4).unwrap_err().to_string().ends_with("is not a file"));
        assert_eq!(read_small(&d.path().join("none"), 4).unwrap_err().kind(), std::io::ErrorKind::NotFound);
    }

    #[test]
    fn lines_are_added() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("log.jsonl");
        append_line(&f, &1).unwrap();
        append_line(&f, &"two").unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "1\n\"two\"\n");
    }
}
