//! Your data: what purrclaws keeps, where and how big; all of it as one JSON file, and that file brought back, here or on
//! another machine. Bringing back only adds what is missing: nothing here is overwritten or deleted.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::{Value, json};

use super::rooms::{self, Room, RoomMsg, is_id};
use super::store;
use super::tasks::{self, Status, Task};
use crate::App;
use crate::core::den::{self, DenPath, Place};
use crate::core::files;
use crate::http::Fail;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Kept {
    pub what: &'static str,
    pub path: String,
    pub files: u64,
    pub bytes: u64,
}

// files and bytes under a folder, or of one file; a link to a file counts, a linked folder is not walked
fn size(path: &Path) -> (u64, u64) {
    walkdir::WalkDir::new(path)
        .into_iter()
        .filter_map(|e| std::fs::metadata(e.ok()?.path()).ok())
        .filter(|m| m.is_file())
        .fold((0, 0), |(n, b), m| (n + 1, b + m.len()))
}

/// A computer keeps a key in `pass`; in a container there is none, a key is a file of the computer around it.
fn settings_row(container: bool) -> &'static str {
    if container {
        "Settings (providers, defaults; no key is kept in this file)"
    } else {
        "Settings (providers, defaults; keys stay in pass)"
    }
}

/// Walks folders that may hold thousands of transcripts: not on an async thread.
pub fn map(app: &App) -> Vec<Kept> {
    let ours = |what, p: DenPath| (what, den::inside(|| size(p.path())), p.path().to_path_buf());
    let theirs = |what, p: PathBuf| (what, size(&p), p);
    [
        ours("Workspaces and bots", app.settings.data("workspaces")),
        ours("Rooms (group and one-to-one chats)", rooms::dir(app)),
        ours("Tasks", tasks::file(app)),
        ours(settings_row(app.settings.container), app.settings.data("config.json")),
        theirs("Every conversation (thClaws and omp transcripts, JSONL)", app.settings.transcripts.join("projects")),
    ]
    .into_iter()
    .map(|(what, (files, bytes), path)| Kept { what, path: path.to_string_lossy().into_owned(), files, bytes })
    .collect()
}

/// Everything but the conversations. What has a secret in it (users, tokens, passkeys, the pair token) is not read at all;
/// a bot's `token` is the name of one.
pub fn export(app: &App) -> Value {
    json!({
        "exportedAt": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        "note": "purrbot data: workspaces, bots, rooms, tasks. Conversations are the JSONL files under ~/.purrbot/projects. API keys are not here.",
        "workspaces": store::all(app),
        "rooms": rooms::all(app, None),
        "tasks": tasks::read(app),
    })
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Added {
    pub workspaces: usize,
    pub rooms: usize,
    /// new messages in rooms that were here already
    pub messages: usize,
    pub tasks: usize,
    /// already here, left as they are
    pub kept: usize,
}

fn list<'a>(d: &'a Value, key: &str) -> &'a [Value] {
    d[key].as_array().map(Vec::as_slice).unwrap_or_default()
}

/// The file comes from anywhere, so an id that becomes a file name is only a name ([`is_id`]), and only what reads as a
/// workspace, a room or a task is written, in our own words.
pub fn import(app: &App, d: &Value) -> Result<Added, Fail> {
    let _one = app.rooms.lock();
    let mut out = Added::default();
    // what the file has and we cannot take: the answer has no field for it, so the log says it
    let mut unread: Vec<String> = Vec::new();
    let mut skip = |what: &str, v: &Value, why: &str| {
        if unread.len() < 50 {
            unread.push(format!("{what} {}: {why}", rooms::cut(v["id"].as_str().unwrap_or("?"), 60)));
        }
    };
    // first, because it is the one that may refuse: a broken task file stops the import before anything is written
    let mut all_tasks = tasks::read_all(app)?;

    let teams = app.teams.one_writer();
    for raw in list(d, "workspaces") {
        if !raw["bots"].is_array() {
            skip("workspace", raw, "no bots");
            continue;
        }
        let w = match store::from_json(raw.clone()) {
            Ok(w) => w,
            Err(e) => {
                skip("workspace", raw, &e.to_string());
                continue;
            }
        };
        // a bot's id is part of addresses and file names too
        if !is_id(&w.id) || !w.bots.iter().all(|b| is_id(&b.id)) {
            skip("workspace", raw, "an id that is not a name");
            continue;
        }
        if files::exists(&store::file(app, &w.id)) {
            out.kept += 1;
        } else {
            store::save(app, &w)?;
            out.workspaces += 1;
        }
    }

    drop(teams);
    for r in list(d, "rooms") {
        let (Some(id), Some(messages)) = (r["id"].as_str(), r["messages"].as_array()) else {
            skip("room", r, "no id or no messages");
            continue;
        };
        let Some(file) = rooms::file(app, id) else {
            skip("room", r, "an id that is not a name");
            continue;
        };
        let mut had = HashSet::new();
        let messages: Vec<RoomMsg> = messages
            .iter()
            .filter(|m| m["text"].is_string())
            .filter_map(|m| serde_json::from_value::<RoomMsg>(m.clone()).ok())
            .filter(|m| !m.id.is_empty() && had.insert(m.id.clone()))
            .collect();
        if files::exists(&file) {
            let Some(here) = rooms::get(app, id) else { continue };
            match merged(here, messages) {
                (_, 0) => out.kept += 1,
                (room, n) => {
                    rooms::save(app, &room)?;
                    out.messages += n;
                }
            }
            continue;
        }
        let mut bare = r.clone();
        bare["messages"] = json!([]);
        // the bots' sessions live on the machine that made them: start fresh here, and each bot is sent the whole room on its
        // first turn
        (bare["sessions"], bare["seen"], bare["busy"]) = (json!({}), json!({}), Value::Null);
        let room = match serde_json::from_value::<Room>(bare) {
            Ok(room) => room,
            Err(e) => {
                skip("room", r, &e.to_string());
                continue;
            }
        };
        rooms::save(app, &Room { messages, ..room })?;
        out.rooms += 1;
    }

    let mut ids: HashSet<String> = all_tasks.iter().map(|t| t.id.clone()).collect();
    let before = all_tasks.len();
    for t in list(d, "tasks") {
        let Ok(mut t) = serde_json::from_value::<Task>(t.clone()) else { continue };
        if !is_id(&t.id) || t.title.is_empty() || t.workspace.is_empty() || t.bot.is_empty() || !ids.insert(t.id.clone()) {
            continue;
        }
        if t.status == Status::Doing {
            (t.status, t.result) = (Status::Failed, Some("imported while it was running".into()));
        }
        all_tasks.push(t);
    }
    out.tasks = all_tasks.len() - before;
    out.kept += list(d, "tasks").len() - out.tasks;
    if out.tasks > 0 {
        tasks::write(app, &all_tasks)?;
    }
    if !unread.is_empty() {
        app.log.add("data.import", None, json!({ "leftOut": unread }));
    }
    Ok(out)
}

/// The same room used on two machines: the messages this copy does not have, put in by time. How many a bot has read is a
/// position: it moves back to before the first new one, so each bot is sent them on its next turn.
fn merged(mut here: Room, theirs: Vec<RoomMsg>) -> (Room, usize) {
    let have: HashSet<&str> = here.messages.iter().map(|m| m.id.as_str()).collect();
    let add: Vec<RoomMsg> = theirs.into_iter().filter(|m| !have.contains(m.id.as_str())).collect();
    let n = add.len();
    if let Some(first) = add.iter().map(|m| m.at).min() {
        here.messages.extend(add);
        here.messages.sort_by_key(|m| m.at);
        let before = here.messages.iter().position(|m| m.at >= first).unwrap_or(0);
        for seen in here.seen.values_mut() {
            *seen = (*seen).min(before);
        }
    }
    (here, n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_container_does_not_speak_of_pass() {
        assert!(!settings_row(true).contains(" pass"));
        assert!(settings_row(false).contains("keys stay in pass"));
    }
}
