//! A member's home: the folder its turns run in, made from what its team file says. Who it is stands there as `AGENTS.md`,
//! which thClaws and omp read at every new chat. `CLAUDE.md` is a link to it: some programs look for that name only, and
//! one text under two names cannot come to say two things. Its name and face are in `.purrbot/` (`icons`).
//!
//! Nothing a person or a member wrote is ever overwritten. A folder that has an AGENTS.md or a CLAUDE.md of its own keeps
//! it, and so does a home whose AGENTS.md somebody changed. Only a file that is still, to the letter, what purrclaws wrote
//! follows a new soul: `.purrbot/bot.json` keeps the hash of that text (`agentsMd`). The same for its name and its picture
//! (`wrote`): one that somebody chose on the page stays.

use std::path::Path;

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use super::store::WsBot;
use crate::core::files;
use crate::http::Fail;

fn hash(s: impl AsRef<[u8]>) -> String {
    Sha256::digest(s).iter().map(|b| format!("{b:02x}")).collect()
}
fn read(f: &Path) -> Option<String> {
    files::read_small(f, super::teams::FILE_MAX).ok().map(|b| String::from_utf8_lossy(&b).into_owned())
}
// a link that points nowhere is there too
fn there(f: &Path) -> bool {
    f.symlink_metadata().is_ok()
}

/// `.purrbot/bot.json`, with every field somebody wrote in it. Missing or broken: empty.
pub fn bot_json(cwd: &Path) -> Map<String, Value> {
    read(&cwd.join(".purrbot/bot.json")).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}
pub fn write_bot_json(cwd: &Path, patch: Map<String, Value>) -> Result<(), Fail> {
    let had = bot_json(cwd);
    let mut next = had.clone();
    next.extend(patch);
    if next == had { Ok(()) } else { save_bot_json(cwd, &next) }
}
pub fn save_bot_json(cwd: &Path, all: &Map<String, Value>) -> Result<(), Fail> {
    let text = format!("{}\n", serde_json::to_string_pretty(all).map_err(std::io::Error::other)?);
    Ok(files::write(&cwd.join(".purrbot/bot.json"), text.as_bytes(), false)?)
}

/// Who a member is, as its AGENTS.md says it: `# name · what it does`, its soul, and who else is in the team.
pub fn agents_md(b: &WsBot, team: Option<(&str, Vec<&WsBot>)>) -> String {
    let titled = |mark: &str, sep: &str, b: &WsBot| match b.title.as_deref().filter(|t| !t.is_empty()) {
        Some(t) => format!("{}{mark}{sep}{t}", b.name),
        None => format!("{}{mark}", b.name),
    };
    let mut parts = vec![format!("# {}", titled("", " · ", b))];
    parts.extend(b.soul.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(String::from));
    if let Some((name, others)) = team.filter(|(_, o)| !o.is_empty()) {
        let row = |o: &&WsBot| format!("- {}", titled(if o.chief == Some(true) { " (lead)" } else { "" }, ": ", o));
        parts.push(format!("## The team: {name}"));
        parts.push(others.iter().map(row).collect::<Vec<_>>().join("\n"));
    }
    format!("{}\n", parts.join("\n\n"))
}

/// Write who a member is into its folder. `false`: the folder has a text of its own, which stays. Without `make`, only a
/// text purrclaws wrote earlier is brought up to date; none is started.
pub fn write_soul(cwd: &Path, text: &str, make: bool) -> Result<bool, Fail> {
    let (agents, claude) = (cwd.join("AGENTS.md"), cwd.join("CLAUDE.md"));
    let now = read(&agents);
    // a copy, on a disk that knows no links: the two stay one text. (A CLAUDE.md that cannot be read is somebody's own)
    let is_file = claude.symlink_metadata().is_ok_and(|m| m.is_file());
    let twin = is_file && now.is_some() && read(&claude) == now;
    if now.as_deref() != Some(text) {
        let ours = now.as_deref().is_some_and(|n| bot_json(cwd).get("agentsMd") == Some(&json!(hash(n))));
        if !ours && (!make || there(&agents) || read(&claude).is_some()) {
            return Ok(false);
        }
        files::write(&agents, text.as_bytes(), false)?;
    }
    if twin && now.as_deref() != Some(text) {
        files::write(&claude, text.as_bytes(), false)?;
    } else if !there(&claude) {
        #[cfg(unix)]
        let linked = std::os::unix::fs::symlink("AGENTS.md", &claude).is_ok();
        #[cfg(not(unix))]
        let linked = false;
        if !linked {
            files::write(&claude, text.as_bytes(), false)?; // a disk that knows no links
        }
    }
    write_bot_json(cwd, Map::from_iter([("agentsMd".to_string(), json!(hash(text)))]))?;
    Ok(true)
}

/// Its name and its face as the charter has them, where the folder says nothing about them yet or still what purrclaws
/// wrote there (`wrote`: that name, and that picture's hash). `true`: it has another picture now.
pub fn write_face(cwd: &Path, name: &str, icon: Option<&Path>) -> Result<bool, Fail> {
    let had = bot_json(cwd);
    let says = |v: Option<&Value>| v.and_then(Value::as_str).filter(|s| !s.is_empty()).map(String::from);
    let mut wrote = had.get("wrote").and_then(Value::as_object).cloned().unwrap_or_default();
    let mut face = Map::new();
    let named = says(had.get("name"));
    if named.is_none() || named == says(wrote.get("name")) {
        face.insert("name".into(), json!(name));
        wrote.insert("name".into(), json!(name));
    }
    let dir = cwd.join(".purrbot");
    let picture = |f: &Path| files::read_small(f, super::icons::SHOWN_MAX);
    // the member can write bot.json: a picture it names outside this folder is none, and is not taken away below
    let shown = says(had.get("icon")).and_then(|i| super::icons::inside(&dir, &dir.join(i)));
    // one that cannot be read is somebody's own
    let now = shown.as_deref().map(|f| picture(f).map(hash).unwrap_or_default());
    let next = icon.filter(|i| i.exists()).map(|i| picture(i).map(|data| (i, data))).transpose()?;
    // none there: the first time, or somebody took the one from the charter away on the page
    let ours = if now.is_none() { says(wrote.get("icon")).is_none() } else { now == says(wrote.get("icon")) };
    let fresh = next.filter(|(_, data)| ours && Some(hash(data)) != now);
    let another = fresh.is_some() && now.is_some();
    if let Some((from, data)) = fresh {
        let file = format!("icon.{}", from.extension().unwrap_or_default().to_string_lossy().to_lowercase());
        files::write(&dir.join(&file), &data, false)?;
        // the old one under another ending: ours
        if let Some(old) = shown.filter(|old| std::fs::canonicalize(dir.join(&file)).is_ok_and(|new| new != *old)) {
            std::fs::remove_file(old)?;
        }
        wrote.insert("icon".into(), json!(hash(&data)));
        face.insert("icon".into(), json!(file));
    }
    face.insert("wrote".into(), Value::Object(wrote));
    write_bot_json(cwd, face)?;
    Ok(another)
}
