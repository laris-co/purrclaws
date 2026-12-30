//! Reading and writing purrclaws' own JSON files: a reader never sees half a file, and a broken one is the empty value,
//! not a crash (a person may have edited it).

use std::io::Write;
use std::path::Path;

use serde::Serialize;
use serde::de::DeserializeOwned;

/// The file's value, or the default when it is missing or broken.
pub fn read_json<T: DeserializeOwned + Default>(path: &Path) -> T {
    std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// Write the whole file or nothing: a temporary one beside it takes its place. Two spaces, like the Bun server wrote.
pub fn write_json<T: Serialize + ?Sized>(path: &Path, value: &T) -> std::io::Result<()> {
    write(path, &serde_json::to_vec_pretty(value).map_err(std::io::Error::other)?, false)
}

/// As [`write_json`], readable by this user only (tokens, password hashes, transcripts).
pub fn write_private_json<T: Serialize + ?Sized>(path: &Path, value: &T) -> std::io::Result<()> {
    write(path, &serde_json::to_vec_pretty(value).map_err(std::io::Error::other)?, true)
}

pub fn write(path: &Path, bytes: &[u8], private: bool) -> std::io::Result<()> {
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

/// Add one line to a log file (JSON lines), made readable by this user only.
pub fn append_line(path: &Path, value: &impl Serialize) -> std::io::Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let mut line = serde_json::to_vec(value).map_err(std::io::Error::other)?;
    line.push(b'\n');
    let mut o = std::fs::OpenOptions::new();
    o.append(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    // one write call: lines of two writers never mix
    o.open(path)?.write_all(&line)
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
    fn lines_are_added() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("log.jsonl");
        append_line(&f, &1).unwrap();
        append_line(&f, &"two").unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "1\n\"two\"\n");
    }
}
