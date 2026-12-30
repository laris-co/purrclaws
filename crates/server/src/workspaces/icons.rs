//! A bot's name, colour and picture. The truth is `<bot folder>/.purrbot/bot.json`, which travels with the repository and
//! which an agent can write itself; else this computer's prefs; else the page draws a cat.

use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::Serialize;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use super::homes;
use super::prefs::{self, BotLook};
use crate::App;
use crate::core::den::{DenPath, Place};
use crate::core::files;
use crate::http::Fail;

pub const MAX: usize = 4 * 1024 * 1024;
/// A picture an agent put there itself may be larger than one that is sent here, but not without end.
pub const SHOWN_MAX: u64 = 32 << 20;
const TYPES: [(&str, &str); 5] =
    [("image/png", "png"), ("image/jpeg", "jpg"), ("image/webp", "webp"), ("image/gif", "gif"), ("image/svg+xml", "svg")];

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Identity {
    /// repo | local; none: the automatic cat
    pub source: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon_url: Option<String>,
}

fn repo_dir(folder: &str) -> PathBuf {
    Path::new(folder).join(".purrbot")
}
// the folder's own word about its bot; none when it has no bot.json that can be read
fn repo_look(folder: &str) -> Option<BotLook> {
    if folder.is_empty() {
        return None;
    }
    let all: Value = serde_json::from_slice(&files::read_small(&repo_dir(folder).join("bot.json"), super::teams::FILE_MAX).ok()?).ok()?;
    let t = |k: &str| all[k].as_str().map(String::from);
    all.is_object().then(|| BotLook { name: t("name"), icon: t("icon"), color: t("color") })
}
fn local_look(app: &App, key: &str) -> Option<BotLook> {
    prefs::read(app).bots?.get(key).cloned()
}

// a file that is really inside this folder, links followed: an icon may not name a way out
pub(super) fn inside(dir: &Path, file: &Path) -> Option<PathBuf> {
    let real = std::fs::canonicalize(file).ok().filter(|p| p.is_file())?;
    real.starts_with(std::fs::canonicalize(dir).ok()?).then_some(real)
}
// a picture of ours: prefs.json has its whole path, and the data folder may have moved since
fn ours(app: &App, icon: &str) -> Option<DenPath> {
    let p = app.settings.data("icons").join(Path::new(icon).file_name()?);
    files::metadata(&p).is_ok_and(|m| m.is_file()).then_some(p)
}

/// A bot's picture: a file of its repository, or one that was chosen for this computer.
#[derive(Debug, PartialEq, Eq)]
pub enum Picture {
    Theirs(PathBuf),
    Here(DenPath),
}
impl Place for Picture {
    fn path(&self) -> &Path {
        match self {
            Self::Theirs(p) => p,
            Self::Here(p) => p.path(),
        }
    }
    fn work<T>(&self, work: impl FnOnce() -> T) -> T {
        match self {
            Self::Theirs(p) => p.work(work),
            Self::Here(p) => p.work(work),
        }
    }
}

/// The picture of a bot, if it has one.
pub fn path(app: &App, key: &str, folder: &str) -> Option<Picture> {
    let repo = repo_look(folder).and_then(|l| l.icon).filter(|i| !i.is_empty());
    if let Some(p) = repo.and_then(|i| inside(&repo_dir(folder), &repo_dir(folder).join(i))) {
        return Some(Picture::Theirs(p));
    }
    ours(app, &local_look(app, key)?.icon?).map(Picture::Here)
}

// encodeURIComponent
fn encode(s: &str) -> String {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b);
    s.bytes().map(|b| if plain(b) { char::from(b).to_string() } else { format!("%{b:02X}") }).collect()
}

pub fn identity(app: &App, key: &str, folder: &str) -> Identity {
    let (source, look) = match (repo_look(folder), local_look(app, key)) {
        (Some(l), _) => ("repo", l),
        (None, Some(l)) => ("local", l),
        _ => return Identity::default(),
    };
    // the picture's time is in its address, so the page may keep it for a year
    let version = |p: Picture| {
        files::metadata(&p).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).unwrap_or_default()
    };
    let icon_url = path(app, key, folder).map(|p| {
        let v = (version(p).as_secs_f64() * 1000.0).round();
        format!("/api/bots/icon?key={}&folder={}&v={v}", encode(key), encode(folder))
    });
    Identity { source: Some(source), name: look.name, color: look.color, icon_url }
}

/// The type a picture is served with, by its ending.
pub fn content_type(p: &Path) -> &'static str {
    let ext = p.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    TYPES.iter().find(|(_, e)| *e == ext).map_or("application/octet-stream", |(t, _)| t)
}

/// Save a new picture: in the bot's repository, or (`local`) for this computer only.
pub fn set(app: &App, key: &str, folder: &str, local: bool, content_type: &str, image: &[u8]) -> Result<Identity, Fail> {
    // prefs.json and bot.json are read, changed and written: two at once would lose one
    let _one = app.teams.one_writer();
    let kind = content_type.split(';').next().unwrap_or_default().trim().to_lowercase();
    let ext =
        TYPES.iter().find(|(t, _)| *t == kind).map(|(_, e)| *e).ok_or_else(|| Fail::bad("icon must be png, jpeg, webp, gif or svg"))?;
    if image.is_empty() || image.len() > MAX {
        return Err(Fail::bad("icon must be under 4 MB"));
    }
    if local {
        let dir = app.settings.data("icons");
        let name: String = Sha256::digest(key.as_bytes()).iter().take(8).map(|b| format!("{b:02x}")).collect();
        let file = dir.join(format!("{name}.{ext}"));
        files::write(&file, image, false)?;
        let old = local_look(app, key).and_then(|l| l.icon).and_then(|i| ours(app, &i));
        if let Some(old) = old.filter(|o| o.file_name() != file.file_name()) {
            let _ = files::remove(&old); // the one it had, of another type
        }
        change_local(app, key, |l| l.icon = Some(file.path().to_string_lossy().into_owned()))?;
    } else {
        if folder.is_empty() || !Path::new(folder).is_dir() {
            return Err(Fail::bad(format!("no such folder: {folder}")));
        }
        let dir = repo_dir(folder);
        files::write(&dir.join(format!("icon.{ext}")), image, false)?;
        for (_, e) in TYPES.iter().filter(|(_, e)| *e != ext) {
            let _ = std::fs::remove_file(dir.join(format!("icon.{e}")));
        }
        homes::write_bot_json(Path::new(folder), Map::from_iter([("icon".to_string(), json!(format!("icon.{ext}")))]))?;
    }
    Ok(identity(app, key, folder))
}

/// Drop the picture from one place; the bot's other fields stay.
pub fn clear(app: &App, key: &str, folder: &str, local: bool) -> Result<Identity, Fail> {
    let _one = app.teams.one_writer();
    if local {
        let old = local_look(app, key).and_then(|l| l.icon).and_then(|i| ours(app, &i));
        if let Some(old) = old {
            files::remove(&old)?;
        }
        if local_look(app, key).is_some() {
            change_local(app, key, |l| l.icon = None)?;
        }
    } else if let Some(icon) = repo_look(folder).and_then(|l| l.icon).filter(|i| !i.is_empty()) {
        let dir = repo_dir(folder);
        if let Some(p) = inside(&dir, &dir.join(icon)) {
            std::fs::remove_file(p)?;
        }
        let mut all = homes::bot_json(Path::new(folder));
        all.shift_remove("icon");
        homes::save_bot_json(Path::new(folder), &all)?;
    }
    Ok(identity(app, key, folder))
}

fn change_local(app: &App, key: &str, f: impl FnOnce(&mut BotLook)) -> Result<(), Fail> {
    let next = |now: &prefs::Prefs| {
        let mut bots = now.bots.clone().unwrap_or_default();
        f(bots.entry(key.into()).or_default());
        json!({ "bots": bots })
    };
    prefs::change(app, next).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_the_repository_and_on_this_computer() {
        let (app, d) = App::for_test();
        let folder = d.path().join("a b");
        std::fs::create_dir_all(folder.join(".purrbot")).unwrap();
        std::fs::write(folder.join(".purrbot/bot.json"), r##"{"name":"Alpha","color":"#64b5f6","own":[1]}"##).unwrap();
        let f = folder.to_string_lossy().into_owned();
        let i = set(&app, "oracle:a", &f, false, "image/PNG; x=1", b"png").unwrap();
        assert_eq!((i.source, i.name.as_deref(), i.color.as_deref()), (Some("repo"), Some("Alpha"), Some("#64b5f6")));
        let url = i.icon_url.unwrap();
        assert!(url.starts_with("/api/bots/icon?key=oracle%3Aa&folder=%2F") && url.contains("a%20b&v=1"), "{url}");
        // another type takes the place of the first
        set(&app, "oracle:a", &f, false, "image/webp", b"webp").unwrap();
        assert!(!folder.join(".purrbot/icon.png").exists());
        assert_eq!(content_type(path(&app, "x", &f).unwrap().path()), "image/webp");
        assert_eq!(homes::bot_json(&folder)["own"], json!([1]), "what an agent wrote there stays");
        assert_eq!(clear(&app, "oracle:a", &f, false).unwrap().icon_url, None);
        assert!(!folder.join(".purrbot/icon.webp").exists());

        assert_eq!(identity(&app, "k", ""), Identity::default());
        let i = set(&app, "k", "", true, "image/png", b"png").unwrap();
        assert_eq!((i.source, i.icon_url.is_some()), (Some("local"), true));
        set(&app, "k", "", true, "image/gif", b"gif").unwrap();
        assert_eq!(std::fs::read_dir(app.settings.data("icons")).unwrap().count(), 1);
        assert_eq!(clear(&app, "k", "", true).unwrap(), Identity { source: Some("local"), ..Default::default() });
    }

    #[test]
    fn what_is_refused() {
        let (app, d) = App::for_test();
        let f = d.path().to_string_lossy().into_owned();
        let e = |t: &str, b: &[u8], f: &str| set(&app, "k", f, false, t, b).unwrap_err().message;
        assert_eq!(e("text/plain", b"x", &f), "icon must be png, jpeg, webp, gif or svg");
        assert_eq!(e("image/png", b"", &f), "icon must be under 4 MB");
        assert_eq!(e("image/png", &vec![0; MAX + 1], &f), "icon must be under 4 MB");
        assert_eq!(e("image/png", b"x", "/not/there"), "no such folder: /not/there");
    }

    #[test]
    fn an_icon_may_not_name_a_way_out() {
        let (app, d) = App::for_test();
        let folder = d.path().join("bot");
        std::fs::create_dir_all(folder.join(".purrbot")).unwrap();
        std::fs::write(d.path().join("secret"), "s").unwrap();
        let f = folder.to_string_lossy().into_owned();
        #[cfg(unix)]
        std::os::unix::fs::symlink(d.path().join("secret"), folder.join(".purrbot/link.png")).unwrap();
        for icon in ["../../secret".into(), d.path().join("secret").to_string_lossy().into_owned(), "link.png".into(), ".".to_string()] {
            homes::write_bot_json(&folder, Map::from_iter([("icon".to_string(), json!(icon))])).unwrap();
            assert_eq!(path(&app, "k", &f), None, "{icon}");
            clear(&app, "k", &f, false).unwrap();
            assert!(d.path().join("secret").exists());
        }
        prefs::write(&app, &json!({ "bots": { "k": { "icon": d.path().join("secret") } } })).unwrap();
        assert_eq!(path(&app, "k", ""), None);
    }
}
