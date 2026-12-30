//! Which session a thClaws in a pane is on that was started without one. herdr does not know thClaws, and thClaws tells it
//! only on its screen, in its first lines. A screen scrolls away, and anybody can print a line that looks the same: so what
//! stands there counts only when it fits the process.
//!
//! What fits: thClaws names a session by the time it made it, in nanoseconds (`sess-18f605085b7412b7`), and makes it as it
//! starts. The second kind is a session that was there and empty: thClaws takes that one instead of a new one. Both can be
//! checked with the process' own start and the session's file in its folder; and when the screen says nothing (any more), the
//! files of the folder alone say it for the first kind.
//!
//! What was found is kept in `<data>/thclaws-panes.json`, for the time after a restart of this server.
//!
//! Whatever this server opens names its session in the program's arguments, and none of this is asked.

use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use serde_json::Value;

use super::{procs, screen};
use crate::App;
use crate::core::files;

/// From the start of the program to its session: it reads its settings and starts its MCP servers before.
const STARTS_FOR: u64 = 120_000;
/// A process' start is known in whole seconds.
const ROUNDED: u64 = 1_500;
const SESSIONS: &str = ".thclaws/state/sessions";
const KEPT: usize = 500;

/// By the terminal of the pane, the process and its start: none of them alone is one program for ever.
#[derive(Default)]
pub struct Known(Mutex<Option<BTreeMap<String, String>>>);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// A thClaws process in a pane.
#[derive(Debug, Clone)]
pub struct Process {
    pub terminal: String,
    pub pid: u32,
    pub cwd: String,
}

fn key(p: &Process, started: u64) -> String {
    format!("{} {} {started}", p.terminal, p.pid)
}

/// When thClaws made this session, in ms; `None` for ids of another kind (ours are UUIDs).
fn made_at(id: &str) -> Option<u64> {
    let ns = u64::from_str_radix(id.strip_prefix("sess-")?, 16).ok()?;
    Some(ns / 1_000_000)
}

fn made_by(id: &str, started: u64) -> bool {
    made_at(id).is_some_and(|at| (started.saturating_sub(ROUNDED)..=started + STARTS_FOR).contains(&at))
}

/// Was this session of the folder empty when the process started? The first message in its file tells.
fn was_empty(folder: &Path, id: &str, started: u64) -> bool {
    let Ok(file) = std::fs::File::open(folder.join(format!("{id}.jsonl"))) else { return false };
    let mut lines = BufReader::new(file).split(b'\n').map_while(Result::ok);
    let Some(header) = lines.next().and_then(|l| serde_json::from_slice::<Value>(&l).ok()).filter(|v| v["type"] == "header") else {
        return false;
    };
    let ms = |v: &Value| v.as_u64().unwrap_or(0) * 1000;
    let said = |l: Vec<u8>| {
        let is_message = [r#"{"type":"user""#, r#"{"type":"assistant""#].iter().any(|s| l.starts_with(s.as_bytes()));
        is_message.then(|| serde_json::from_slice::<Value>(&l).ok()).flatten()
    };
    let first = lines.find_map(said);
    ms(&header["created_at"]) <= started + ROUNDED && first.is_none_or(|m| ms(&m["timestamp"]) + ROUNDED >= started)
}

/// The session of a program that started at `started`, out of what its screen names and its folder has.
fn find(cwd: &Path, started: u64, on_screen: &[String]) -> Option<String> {
    let folder = cwd.join(SESSIONS);
    // the first line of this kind that fits: a later one is something else that was printed
    if let Some(id) = on_screen.iter().find(|id| made_by(id, started) || was_empty(&folder, id, started)) {
        return Some(id.clone());
    }
    let names = std::fs::read_dir(&folder).ok()?.flatten().filter_map(|e| e.file_name().into_string().ok());
    let ids = names.filter_map(|n| Some(n.strip_suffix(".jsonl")?.to_string())).filter(|id| made_by(id, started));
    // it makes one as it starts; a later one there is another program's, or a new talk begun inside this one
    ids.min_by_key(|id| made_at(id))
}

/// The session this process was found on before.
pub fn known(app: &App, p: &Process, started: u64) -> Option<String> {
    let mut all = lock(&app.panes.known.0);
    all.get_or_insert_with(|| files::read_json(&app.settings.data("thclaws-panes.json"))).get(&key(p, started)).cloned()
}

/// Find it out, and keep it.
pub async fn look(app: &App, p: &Process, started: Option<u64>, text: &str) -> Option<String> {
    let on_screen: Vec<String> = screen::thclaws_sessions(text).map(String::from).collect();
    let Some(started) = started else {
        // the process cannot be asked (another person's, or it is gone in this moment): the screen's first word, read once
        // and not written down, as nothing says that it is true
        let id = on_screen.into_iter().next()?;
        lock(&app.panes.known.0).get_or_insert_default().insert(key(p, 0), id.clone());
        return Some(id);
    };
    let cwd = PathBuf::from(&p.cwd);
    let id = tokio::task::spawn_blocking(move || find(&cwd, started, &on_screen)).await.ok()??;
    let now = {
        let mut all = lock(&app.panes.known.0);
        let all = all.get_or_insert_default();
        if all.len() >= KEPT {
            // those that ended long ago; the living ones are found once more
            all.clear();
        }
        all.insert(key(p, started), id.clone());
        all.clone()
    };
    if let Err(e) = files::write_json(&app.settings.data("thclaws-panes.json"), &now) {
        app.log.add("herdr.identity.not-saved", Some(&id), serde_json::json!({ "error": e.to_string() }));
    }
    Some(id)
}

/// When these processes started, in ms.
pub async fn starts(pids: Vec<u32>) -> HashMap<u32, u64> {
    tokio::task::spawn_blocking(move || procs::started(&pids)).await.unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tempdir::Dir;

    const STARTED: u64 = 1_798_600_000_000;
    fn id(ms: u64) -> String {
        format!("sess-{:x}", ms * 1_000_000)
    }
    fn write(d: &Dir, id: &str, created: u64, said: &[u64]) {
        let folder = d.path().join(SESSIONS);
        std::fs::create_dir_all(&folder).unwrap();
        let mut text =
            format!("{{\"type\":\"header\",\"id\":\"{id}\",\"created_at\":{}}}\n{{\"type\":\"plan_snapshot\"}}\n", created / 1000);
        for at in said {
            text += &format!("{{\"type\":\"user\",\"content\":[],\"timestamp\":{}}}\n", at / 1000);
        }
        std::fs::write(folder.join(format!("{id}.jsonl")), text).unwrap();
    }

    #[test]
    fn the_time_is_in_the_name() {
        assert_eq!(made_at("sess-18f605085b7412b7"), Some(0x18f605085b7412b7 / 1_000_000));
        for no in ["sess-", "sess-zz", "11111111-2222-3333-4444-555555555555", "sess-ffffffffffffffffffff"] {
            assert_eq!(made_at(no), None, "{no}");
        }
    }

    #[test]
    fn what_the_screen_says_must_fit_the_process() {
        let d = Dir::new();
        let (own, other, long_ago) = (id(STARTED + 900), id(STARTED + 3_600_000), id(STARTED - 3_600_000));
        let find = |on: &[&String]| find(d.path(), STARTED, &on.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        // its own line, before it wrote a file; another line of this kind was printed later
        assert_eq!(find(&[&own, &other, &long_ago]).as_ref(), Some(&own));
        // its own has scrolled away
        assert_eq!(find(&[&other, &long_ago]), None);
        write(&d, &long_ago, STARTED - 3_600_000, &[STARTED - 3_500_000]);
        write(&d, &other, STARTED + 3_600_000, &[STARTED + 3_600_000]);
        write(&d, &own, STARTED + 900, &[STARTED + 60_000]);
        assert_eq!(find(&[&other, &long_ago]).as_ref(), Some(&own), "its file says it");
        assert_eq!(find(&[]).as_ref(), Some(&own));
    }

    #[test]
    fn an_empty_session_that_was_there_is_taken() {
        let d = Dir::new();
        let ours = "11111111-2222-3333-4444-555555555555".to_string();
        write(&d, &ours, STARTED - 60_000, &[]);
        let find = |id: &String| find(d.path(), STARTED, std::slice::from_ref(id));
        assert_eq!(find(&ours).as_ref(), Some(&ours));
        write(&d, &ours, STARTED - 60_000, &[STARTED + 5_000]);
        assert_eq!(find(&ours).as_ref(), Some(&ours));
        write(&d, &ours, STARTED - 60_000, &[STARTED - 5_000]);
        assert_eq!(find(&ours), None, "somebody talked in it before this program was there");
        assert_eq!(find(&"22222222-2222-3333-4444-555555555555".to_string()), None);
    }

    #[tokio::test]
    async fn it_is_still_known_after_a_restart() {
        let (app, d) = App::for_test();
        let p = Process { terminal: "t1".into(), pid: 7, cwd: d.path().to_string_lossy().into_owned() };
        let own = id(STARTED + 900);
        let line = format!("thClaws 0.162.0 (fbb282e) — model: zai/glm-5.4 · permissions: ask · session: {own}\n");
        assert_eq!(look(&app, &p, Some(STARTED), &line).await.as_ref(), Some(&own));
        let next = App::for_test_with(crate::Settings::for_test(d.path()));
        assert_eq!(known(&next, &p, STARTED).as_ref(), Some(&own));
        assert_eq!(known(&next, &p, STARTED + 1000), None, "another process that got the same number");
        assert_eq!(look(&next, &p, None, &line).await.as_ref(), Some(&own));
    }
}
