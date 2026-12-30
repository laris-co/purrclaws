//! Files staged for a turn: POST /api/upload puts one into the uploads folder, a turn names it by its path. Only files
//! that lie in that folder ever reach a turn, whatever path a client sends.

use std::path::{Path, PathBuf};

use purr_engine::Attachment;
use serde::Serialize;
use serde_json::{Value, json};

use crate::App;
use crate::chat::blocks;
use crate::http::Fail;

/// The largest file.
pub const MAX: usize = 20 * 1024 * 1024;
/// At most this many go with one turn.
const PER_TURN: usize = 10;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Staged {
    pub path: PathBuf,
    pub media_type: String,
    pub name: String,
    pub size: usize,
}

/// A name that is safe in a path: everything outside `A-Za-z0-9_.-` becomes one `_`, and the last 80 characters stay.
fn clean(name: &str) -> String {
    let mut out = String::new();
    let mut gap = false;
    for c in name.chars() {
        if c.is_ascii_alphanumeric() || "_.-".contains(c) {
            out.push(c);
            gap = false;
        } else if !gap {
            out.push('_');
            gap = true;
        }
    }
    out.split_off(out.len().saturating_sub(80))
}

/// Save one file. Blocking: call it off the async threads.
pub fn save(app: &App, name: Option<&str>, media_type: Option<&str>, bytes: &[u8]) -> Result<Staged, Fail> {
    if bytes.is_empty() {
        return Err(Fail::bad("empty upload"));
    }
    if bytes.len() > MAX {
        return Err(Fail::new(413, "file over 20 MB"));
    }
    let name = clean(name.filter(|n| !n.is_empty()).unwrap_or("file"));
    let media_type = media_type.filter(|t| !t.is_empty()).unwrap_or("application/octet-stream").chars().take(100).collect();
    // the random part is long: another person's staged file cannot be guessed
    let random = uuid::Uuid::new_v4().simple().to_string();
    let file = format!("{}-{}-{name}", chrono::Utc::now().format("%Y%m%d%H%M%S"), &random[..16]);
    let path = app.settings.uploads.join(file);
    crate::core::files::write(&path, bytes, true)?;
    Ok(Staged { path, media_type, name, size: bytes.len() })
}

/// The real path of a staged file, or `None` for anything else: outside the folder, a way around (`..`, a link), a folder.
pub fn staged(app: &App, path: &Path) -> Option<PathBuf> {
    let root = std::fs::canonicalize(&app.settings.uploads).ok()?;
    let real = std::fs::canonicalize(path).ok()?;
    (path.is_absolute() && real.parent() == Some(root.as_path()) && real.is_file()).then_some(real)
}

/// What a turn takes along, and how its transcript keeps it: pictures as they are, other files by name.
#[derive(Debug, Default)]
pub struct Along {
    pub files: Vec<Attachment>,
    pub content: Vec<Value>,
    /// `\n\nAttached files: …`, behind the person's words; empty when there is nothing to name
    pub note: String,
    /// how many were refused: not staged here
    pub refused: usize,
}

/// A copy of a staged file in the `uploads` of a person's folder; `None` when that leads somewhere else (a link that was
/// left there) or cannot be written.
fn copy_into(dir: &Path, from: &Path, name: &str) -> Option<PathBuf> {
    let to = dir.join("uploads");
    std::fs::create_dir_all(&to).ok()?;
    if std::fs::canonicalize(&to).ok()? != std::fs::canonicalize(dir).ok()?.join("uploads") {
        return None;
    }
    let to = to.join(name);
    // a second turn may name the same file; a link in its place is never written through
    if std::fs::symlink_metadata(&to).is_ok() {
        std::fs::remove_file(&to).ok()?;
    }
    std::fs::copy(from, &to).ok()?;
    Some(to)
}

/// The staged files among `asked`. With `into` (a fenced turn, whose engine sees only that folder) each is copied there
/// first. Blocking.
pub fn along(app: &App, asked: &[Attachment], into: Option<&Path>) -> Along {
    let mut out = Along::default();
    let mut named = Vec::new();
    for a in asked.iter().take(PER_TURN) {
        let Some(mut path) = staged(app, &a.path) else {
            out.refused += 1;
            continue;
        };
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if let Some(d) = into {
            let Some(copy) = copy_into(d, &path, &name) else {
                out.refused += 1;
                continue;
            };
            path = copy;
        }
        // the kinds a model can look at; any other picture is a file with a name
        if ["image/png", "image/jpeg", "image/gif", "image/webp"].contains(&a.media_type.as_str()) {
            let bytes = std::fs::read(&path).unwrap_or_default();
            out.content.push(
                blocks::picture(&a.media_type, &bytes)
                    .unwrap_or_else(|| json!({ "type": "text", "text": format!("[{name}: a picture too large to show]") })),
            );
        } else {
            named.push(format!("{} ({name})", path.display()));
        }
        out.files.push(Attachment { path, media_type: a.media_type.clone() });
    }
    if !named.is_empty() {
        out.note = format!("\n\nAttached files: {}", named.join(", "));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_cleaned_and_sizes_checked() {
        let (app, _d) = App::for_test();
        assert_eq!(clean("../../a b/ภาพ.png"), ".._.._a_b_.png");
        assert_eq!(clean(&"x".repeat(200)).len(), 80);
        let s = save(&app, Some("my shot.png"), Some("image/png"), b"123").unwrap();
        assert_eq!((s.name.as_str(), s.size), ("my_shot.png", 3));
        assert_eq!(s.path.parent().unwrap(), app.settings.uploads);
        let why = |bytes: &[u8]| save(&app, None, None, bytes).map_err(|f| (f.status.as_u16(), f.message)).unwrap_err();
        assert_eq!(why(b""), (400, "empty upload".into()));
        assert_eq!(why(&vec![0; MAX + 1]), (413, "file over 20 MB".into()));
        assert_eq!(save(&app, None, None, b"1").unwrap().media_type, "application/octet-stream");
    }

    #[test]
    fn only_staged_files_go_along() {
        let (app, d) = App::for_test();
        let ok = save(&app, Some("notes.txt"), Some("text/plain"), b"hello").unwrap().path;
        let shot = save(&app, Some("a.png"), Some("image/png"), b"png").unwrap().path;
        let secret = d.path().join("secret.txt");
        std::fs::write(&secret, "key").unwrap();
        let up = &app.settings.uploads;
        std::fs::create_dir_all(up.join("sub")).unwrap();
        std::fs::write(up.join("sub/x.txt"), "x").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&secret, up.join("link.txt")).unwrap();
        for bad in [
            secret.clone(),
            up.join("../secret.txt"),
            up.join("sub/../../secret.txt"),
            up.join("link.txt"),
            up.join("sub"),
            up.join("sub/x.txt"),
            up.clone(),
            "notes.txt".into(),
            "".into(),
            up.join("gone.txt"),
        ] {
            assert!(staged(&app, &bad).is_none(), "{}", bad.display());
        }
        let at = |p: &Path, t: &str| Attachment { path: p.into(), media_type: t.into() };
        let a = along(&app, &[at(&ok, "text/plain"), at(&secret, "text/plain"), at(&shot, "image/png")], None);
        assert_eq!((a.files.len(), a.refused, a.content.len()), (2, 1, 1));
        assert!(a.note.starts_with("\n\nAttached files: ") && a.note.contains("notes.txt)") && !a.note.contains("secret"));
        // a fenced turn gets its own copy
        let own = d.path().join("own");
        std::fs::create_dir_all(&own).unwrap();
        let a = along(&app, &[at(&ok, "text/plain"), at(&shot, "image/png")], Some(&own));
        assert!(a.files.len() == 2 && a.files.iter().all(|f| f.path.starts_with(&own) && f.path.is_file()));
        // again, and with a link in the way: nothing is written behind it, and nothing outside is named
        assert_eq!(along(&app, &[at(&ok, "text/plain")], Some(&own)).files.len(), 1);
        #[cfg(unix)]
        {
            let (away, trap) = (d.path().join("away"), d.path().join("trap"));
            std::fs::create_dir_all(&away).unwrap();
            std::fs::create_dir_all(&trap).unwrap();
            std::os::unix::fs::symlink(&away, trap.join("uploads")).unwrap();
            let a = along(&app, &[at(&ok, "text/plain")], Some(&trap));
            assert_eq!((a.files.len(), a.refused, std::fs::read_dir(&away).unwrap().count()), (0, 1, 0));
        }
        // a drawing is no picture for a model: it goes by its name
        let a = along(&app, &[at(&shot, "image/svg+xml")], None);
        assert!(a.content.is_empty() && a.files.len() == 1 && a.note.contains("a.png)"));
    }
}
