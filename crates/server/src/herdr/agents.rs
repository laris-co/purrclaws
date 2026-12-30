//! Every agent of this machine, whatever holds it (GET /api/agents): the ones in herdr's panes, thClaws and omp running
//! outside herdr, and the chats this server answered in the last minutes. Each with a flag when somebody should look.
//!
//! How old a talk is comes from its files: a working agent writes every few seconds, so one that is "working" and has not
//! written for ten minutes hangs.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use futures::StreamExt;
use serde::Serialize;
use serde_json::{Value, json};

use super::{map, panes, procs};
use crate::App;
use crate::core::debug::now_ms;
use crate::sessions::{home, origin};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Pane,
    /// a program of its own, in no pane
    Background,
    /// a chat of this server
    Headless,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub kind: Kind,
    /// thclaws, omp, codex, ...
    pub agent: String,
    pub status: String,
    pub flag: &'static str,
    /// minutes since the talk was written; `None`: its files are not known here
    pub age_min: Option<f64>,
    /// empty: none yet
    pub session_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hsession: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// a chat no person began: a room, the hub, the command line
    #[serde(skip_serializing_if = "Option::is_none")]
    pub programmatic: Option<bool>,
    /// of one outside herdr
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
}

#[derive(Debug, Clone, Copy)]
pub struct Ask {
    /// chats answered in the last so many minutes
    pub minutes: f64,
    pub stalled_min: f64,
    pub stale_hours: f64,
    pub titles: bool,
}
impl Default for Ask {
    fn default() -> Self {
        Self { minutes: 15.0, stalled_min: 10.0, stale_hours: 12.0, titles: true }
    }
}

fn is_ours(agent: &str) -> bool {
    ["thclaws", "omp"].contains(&agent)
}

/// The flag of a row in a pane. `restore_error`: herdr brought the pane back after a restart, but not what ran in it.
fn flag(r: &Row, restore_error: bool, q: &Ask) -> &'static str {
    let older = |minutes: f64| r.age_min.is_some_and(|a| a > minutes);
    match r.status.as_str() {
        _ if r.kind != Kind::Pane => "",
        _ if restore_error => "GHOST",
        // at the questions of its first run
        "blocked" if r.session_id.is_empty() && is_ours(&r.agent) => "WAITING",
        "blocked" => "BLOCKED",
        "working" if older(q.stalled_min) => "STALLED",
        _ if older(q.stale_hours * 60.0) => "stale",
        _ => "",
    }
}

/// Flagged ones first, then working, chats, done, idle; the newest first inside each.
fn sort(rows: &mut [Row]) {
    let flags = |f: &str| match f {
        "STALLED" => 0,
        "BLOCKED" => 1,
        "GHOST" | "WAITING" => 2,
        "stale" => 4,
        _ => 3,
    };
    let states = |s: &str| match s {
        "working" | "running" => 0,
        "blocked" => 1,
        "headless" => 2,
        "done" => 3,
        "idle" => 4,
        _ => 9,
    };
    rows.sort_by(|a, b| {
        (flags(a.flag), states(&a.status))
            .cmp(&(flags(b.flag), states(&b.status)))
            .then(a.age_min.unwrap_or(1e9).total_cmp(&b.age_min.unwrap_or(1e9)))
    });
}

/// A test's or a probe's folder: its chats are counted, not listed.
fn throwaway(cwd: &str) -> Option<String> {
    let path = cwd.strip_prefix("/private").filter(|p| p.starts_with('/')).unwrap_or(cwd);
    let temporary = path.starts_with("/var/folders/") || path.starts_with("/tmp/");
    if !temporary && !cwd.contains("/.oracle/probe-cwd") {
        return None;
    }
    let word = match cwd.rsplit_once("/T/") {
        Some((_, rest)) => rest.split('-').next(),
        None => cwd.rsplit('/').next(),
    };
    Some(word.filter(|w| !w.is_empty()).unwrap_or("?").into())
}

/// GET /api/agents.
pub async fn list(app: &Arc<App>, q: Ask) -> Value {
    let now = now_ms();
    let mut rows = vec![];
    let mut held: HashSet<u32> = HashSet::new();
    let mut shells = vec![];
    for part in map::everyone(app, false).await {
        for a in part.agents {
            shells.push((part.name.clone(), a.pane.clone()));
            rows.push(Row {
                kind: Kind::Pane,
                agent: if a.kind.is_empty() { "?".into() } else { a.kind },
                status: a.status,
                session_id: a.session.unwrap_or_default(),
                hsession: Some(part.name.clone()),
                pane: Some(a.pane),
                name: a.name,
                cwd: Some(a.cwd).filter(|c| !c.is_empty()),
                title: Some(a.title).filter(|t| q.titles && !t.is_empty()),
                ..Default::default()
            });
        }
    }
    // the processes the panes hold, so the others stand out
    let shell = |(hs, pane): (String, String)| async move { panes::client(app, &hs).ok()?.running(&pane).await.ok()?.shell_pid };
    let shells: Vec<u32> = futures::stream::iter(shells).map(shell).buffered(8).filter_map(|p| async move { p }).collect().await;

    let seen: HashSet<String> = rows.iter().map(|r| r.session_id.clone()).filter(|s| !s.is_empty()).collect();
    let work = {
        let app = app.clone();
        tokio::task::spawn_blocking(move || {
            let all = procs::all();
            for s in shells {
                held.extend(procs::tree(&all, s).1);
            }
            let outside = procs::engines(&all, &held);
            let running: HashSet<String> = outside.iter().filter_map(|r| r.session.clone()).collect();
            let seen = seen.union(&running).cloned().collect();
            (outside, chats(&app, now, &q, &seen))
        })
    };
    let (outside, (mut chats, throwaway)) = work.await.unwrap_or_default();
    rows.extend(outside.into_iter().map(|p| Row {
        kind: Kind::Background,
        agent: p.engine.into(),
        status: "running".into(),
        session_id: p.session.unwrap_or_default(),
        cwd: Some(p.cwd).filter(|c| !c.is_empty()),
        pid: Some(p.pid),
        ..Default::default()
    }));
    ages(app, now, &mut rows, q.titles).await;
    for r in &mut rows {
        r.flag = flag(r, false, &q);
        // herdr says it only when asked for that one pane: asked where something looks wrong
        if r.kind == Kind::Pane && (r.flag == "stale" || (is_ours(&r.agent) && r.age_min.is_none())) && restore_error(app, r).await {
            r.flag = "GHOST";
        }
    }
    rows.append(&mut chats);
    sort(&mut rows);
    // the old server's word for Claude Code's own service of background sessions: there is none here
    json!({ "at": now, "daemon": false, "rows": rows, "throwaway": throwaway })
}

async fn restore_error(app: &App, r: &Row) -> bool {
    let (Some(hs), Some(pane)) = (&r.hsession, &r.pane) else { return false };
    let Ok(herdr) = panes::client(app, hs) else { return false };
    let got = herdr.call("pane.get", json!({ "pane_id": pane })).await;
    got.is_ok_and(|v| v["pane"]["restore_error"].as_str().is_some_and(|e| !e.is_empty()))
}

fn minutes(now: u64, then: u64) -> f64 {
    now.saturating_sub(then) as f64 / 60_000.0
}
fn modified(file: &Path) -> Option<u64> {
    let t = file.metadata().ok()?.modified().ok()?;
    Some(t.duration_since(SystemTime::UNIX_EPOCH).ok()?.as_millis() as u64)
}

/// When each talk was written last: our transcript of it, or the engine's own store. Each folder is asked once.
async fn ages(app: &Arc<App>, now: u64, rows: &mut [Row], titles: bool) {
    let mut asked: HashMap<(String, String), Vec<purr_engine::Kept>> = HashMap::new();
    for r in rows.iter_mut().filter(|r| !r.session_id.is_empty()) {
        let Some(cwd) = r.cwd.clone() else { continue };
        let key = (r.agent.clone(), cwd.clone());
        if !asked.contains_key(&key) {
            let kept = match app.engines.get(&r.agent) {
                Some(e) => e.sessions(Some(Path::new(&cwd)), 100).await,
                None => vec![],
            };
            asked.insert(key.clone(), kept);
        }
        let own = asked[&key].iter().find(|k| k.id == r.session_id);
        let ours = modified(&home::transcript(app, Path::new(&cwd), &r.session_id));
        r.age_min = own.map(|k| k.modified_at).max(ours).map(|t| minutes(now, t));
        if titles && r.title.is_none() {
            r.title = own.and_then(|k| k.title.clone().or_else(|| Some(one_line(&k.first_prompt)))).filter(|t| !t.is_empty());
        }
    }
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(80).collect()
}

/// The chats written in the last minutes that nothing else holds, and how many ran in folders made to be thrown away.
fn chats(app: &App, now: u64, q: &Ask, seen: &HashSet<String>) -> (Vec<Row>, BTreeMap<String, u32>) {
    let folders = std::fs::read_dir(app.settings.transcripts.join("projects")).into_iter().flatten().flatten();
    let files = folders.flat_map(|d| std::fs::read_dir(d.path()).into_iter().flatten().flatten().map(|f| f.path()));
    let since = now.saturating_sub((q.minutes.max(0.0) * 60_000.0) as u64);
    let origins = origin::all(app);
    let (mut rows, mut thrown) = (vec![], BTreeMap::new());
    for (f, at) in files.filter_map(|f| modified(&f).filter(|t| *t >= since).map(|t| (f, t))) {
        let Some(id) = f.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(".jsonl")).map(String::from) else { continue };
        if seen.contains(&id) || id.starts_with("agent-") {
            continue;
        }
        let head = Head::read(&f);
        if let Some(word) = throwaway(&head.cwd) {
            *thrown.entry(word).or_default() += 1;
            continue;
        }
        rows.push(Row {
            kind: Kind::Headless,
            agent: head.engine,
            status: "headless".into(),
            age_min: Some(minutes(now, at)),
            cwd: Some(head.cwd).filter(|c| !c.is_empty()),
            title: Some(head.said).filter(|t| q.titles && !t.is_empty()),
            programmatic: q.titles.then(|| origins.get(&id).is_some_and(|o| o.origin == "agent")),
            session_id: id,
            ..Default::default()
        });
    }
    (rows, thrown)
}

/// What the first lines of a transcript say.
#[derive(Default)]
struct Head {
    engine: String,
    cwd: String,
    /// the first message
    said: String,
}

impl Head {
    fn read(file: &PathBuf) -> Self {
        let mut head = Self { engine: "?".into(), ..Default::default() };
        let mut bytes = vec![];
        let Ok(f) = std::fs::File::open(file) else { return head };
        let _ = f.take(64 * 1024).read_to_end(&mut bytes);
        for line in String::from_utf8_lossy(&bytes).lines() {
            let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
            let text = |k: &str| v[k].as_str().unwrap_or_default().to_string();
            match v["type"].as_str() {
                Some("engine-session") => (head.engine, head.cwd) = (text("engine"), text("cwd")),
                Some("user") if head.said.is_empty() => {
                    let c = &v["message"]["content"];
                    let first = || c.as_array()?.iter().find_map(|p| p["text"].as_str());
                    head.said = one_line(c.as_str().or_else(first).unwrap_or_default());
                }
                _ => {}
            }
            if !head.said.is_empty() && !head.cwd.is_empty() {
                break;
            }
        }
        head
    }
}

#[cfg(test)]
mod tests {
    use herdr_sdk::fake::{self, FakeHerdr};

    use super::*;

    fn pane(status: &str, age: Option<f64>) -> Row {
        Row { agent: "omp".into(), session_id: "s1".into(), status: status.into(), age_min: age, ..Default::default() }
    }

    #[test]
    fn the_flags_one_case_each() {
        let q = Ask::default();
        let is = |r: Row| flag(&r, false, &q);
        assert_eq!(is(pane("working", Some(0.2))), "");
        assert_eq!(is(pane("working", Some(25.0))), "STALLED", "a turn that hangs keeps its word");
        assert_eq!(flag(&pane("working", Some(25.0)), false, &Ask { stalled_min: 30.0, ..q }), "");
        assert_eq!(is(pane("blocked", Some(1.0))), "BLOCKED");
        assert_eq!(is(pane("idle", Some(13.0 * 60.0))), "stale");
        assert_eq!(flag(&pane("idle", Some(13.0 * 60.0)), false, &Ask { stale_hours: 24.0, ..q }), "");
        assert_eq!(flag(&pane("idle", Some(13.0 * 60.0)), true, &q), "GHOST");
        assert_eq!(is(Row { session_id: "".into(), ..pane("blocked", None) }), "WAITING", "its first questions");
        assert_eq!(is(Row { session_id: "".into(), agent: "codex".into(), ..pane("blocked", None) }), "BLOCKED");
        assert_eq!(is(Row { session_id: "".into(), ..pane("idle", None) }), "");
        assert_eq!(is(Row { kind: Kind::Headless, ..pane("headless", Some(99999.0)) }), "");
    }

    #[test]
    fn who_needs_a_look_stands_first() {
        let r = |status: &str, flag: &'static str, age: f64| Row { flag, session_id: format!("{status}-{age}"), ..pane(status, Some(age)) };
        let mut rows = [
            r("idle", "", 1.0),
            r("done", "", 5.0),
            r("idle", "stale", 900.0),
            r("working", "", 3.0),
            r("working", "STALLED", 40.0),
            r("headless", "", 2.0),
            r("working", "", 1.0),
        ];
        sort(&mut rows);
        let order: Vec<_> = rows.iter().map(|r| r.session_id.as_str()).collect();
        assert_eq!(order, ["working-40", "working-1", "working-3", "headless-2", "done-5", "idle-1", "idle-900"]);
    }

    #[test]
    fn folders_made_to_be_thrown_away() {
        assert_eq!(throwaway("/private/var/folders/41/x/T/bench-cc-t53k").as_deref(), Some("bench"));
        assert_eq!(throwaway("/tmp/cmp3").as_deref(), Some("cmp3"));
        assert_eq!(throwaway("/home/beta/.oracle/probe-cwd").as_deref(), Some("probe-cwd"));
        assert_eq!(throwaway("/opt/Code/github.com/demo-org/erp-oracle"), None);
    }

    #[tokio::test]
    async fn panes_and_chats_in_one_list() {
        let (app, d) = App::for_test();
        let herdr = FakeHerdr::start(&d.path().join(".config/herdr"), "demo");
        herdr.on("pane.read", |_| fake::result(json!({ "read": { "text": "" } })));
        herdr.on("pane.get", |p| {
            let lost = (p["pane_id"] == "w2:p1").then_some("its shell did not start");
            fake::result(json!({ "pane": { "pane_id": p["pane_id"], "restore_error": lost } }))
        });
        // not a folder below /tmp, where a test's own home is
        let chat = |id: &str, cwd: &str| {
            let f = home::transcript(&app, Path::new(cwd), id);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            let lines = [
                json!({ "type": "engine-session", "engine": "thclaws", "session": id, "cwd": cwd }),
                json!({ "type": "user", "message": { "role": "user", "content": [{ "type": "text", "text": "Count  the\nboxes" }] } }),
            ];
            std::fs::write(f, lines.map(|l| l.to_string()).join("\n")).unwrap();
        };
        let (mine, thrown) = ("a1000000-0000-4000-8000-000000000001", "a1000000-0000-4000-8000-000000000002");
        chat(mine, "/home/purr/shop");
        chat(thrown, "/tmp/bench/x");
        origin::note(&app, mine, false, Some("cli"), None);
        let v = list(&app, Ask::default()).await;
        let rows = v["rows"].as_array().unwrap();
        let of = |kind: &str| rows.iter().filter(|r| r["kind"] == kind).collect::<Vec<_>>();
        let omp = of("pane").into_iter().find(|r| r["pane"] == "w2:p1").unwrap();
        assert_eq!((omp["agent"].as_str(), omp["flag"].as_str(), omp["hsession"].as_str()), (Some("omp"), Some("GHOST"), Some("demo")));
        let chats = of("headless");
        assert_eq!(chats.len(), 1, "{v}");
        let c = chats[0];
        assert_eq!(
            (c["agent"].as_str(), c["title"].as_str(), c["programmatic"].as_bool()),
            (Some("thclaws"), Some("Count the boxes"), Some(true))
        );
        assert_eq!((c["sessionId"].as_str(), c["cwd"].as_str()), (Some(mine), Some("/home/purr/shop")));
        assert_eq!((&v["throwaway"], v["daemon"].as_bool()), (&json!({ "x": 1 }), Some(false)));
        let none = list(&app, Ask { minutes: 0.0, titles: false, ..Default::default() }).await;
        assert!(none["rows"].as_array().unwrap().iter().all(|r| r["kind"] != "headless"));
    }
}
