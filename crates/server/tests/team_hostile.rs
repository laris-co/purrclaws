//! What goes wrong around teams at night: files that are no files, words YAML reads in its own way, names that are too
//! long, two requests at once, a start that was cut off, and what an older server left behind.

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use common::Server;
use purrclaws::App;
use purrclaws::workspaces::charter_write::{NewMember, add_member_text, member_config};
use purrclaws::workspaces::store::{self, Import, NewBot};
use purrclaws::workspaces::{charter_start, icons, imports, prefs, team_check, teams, yaml};
use reqwest::Method;
use serde_json::{Value, json};

fn put(file: &Path, text: &str) {
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, text).unwrap();
}
fn pipe(file: &Path) {
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    assert!(Command::new("mkfifo").arg(file).status().unwrap().success());
}
fn cats(root: &Path) -> PathBuf {
    let dir = root.join("shipped");
    put(&dir.join("teams/cats.yaml"), "name: Cats\nbodies: ~/team/{name}\nmembers:\n  - name: ada\n  - name: bo\n");
    put(&dir.join("oracles/ada/config.yaml"), "engine: omp\nsoul: You are Ada.\n");
    dir
}
fn start(app: &App, from: &Path) -> Vec<String> {
    charter_start::start(app, from.to_str(), None)
}
// a reader that waits for ever fails the test instead of stopping it
fn soon<T: Send + 'static>(what: &str, f: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || tx.send(f()));
    rx.recv_timeout(Duration::from_secs(10)).unwrap_or_else(|_| panic!("{what}: no answer"))
}

#[test]
fn a_pipe_is_not_waited_for() {
    let (app, d) = App::for_test();
    let root = d.path().to_path_buf();
    pipe(&root.join("p.yaml"));
    pipe(&root.join("bot/.purrbot/bot.json"));
    let (a, f) = (app.clone(), root.join("p.yaml").to_string_lossy().into_owned());
    let e = soon("import", move || store::import(&a, &Import { kind: "fleet".into(), path: f, ..Default::default() }).err().unwrap());
    assert!(e.message.contains("not a file"), "{e}");
    let (a, f) = (app.clone(), root.join("p.yaml").to_string_lossy().into_owned());
    assert!(!soon("check", move || team_check::check(&a, &f, None)).ok);
    let (a, f) = (app.clone(), root.join("bot").to_string_lossy().into_owned());
    assert_eq!(soon("a face", move || icons::identity(&a, "k", &f)).name, None);
    let charter = cats(&root);
    pipe(&charter.join("oracles/bo/config.yaml"));
    let (a, c) = (app.clone(), charter.to_string_lossy().into_owned());
    assert_eq!(soon("a charter", move || teams::read(&a, &c)).teams[0].members.len(), 2);
}

#[test]
fn a_file_without_an_end_is_not_read() {
    let (app, _d) = App::for_test();
    let e = soon("import", move || store::import(&app, &Import { kind: "fleet".into(), path: "/dev/zero".into(), ..Default::default() }));
    assert!(e.err().unwrap().message.contains("not a file"));
}

#[test]
fn a_long_name_twice_is_two_workspaces() {
    let (app, d) = App::for_test();
    let long = "a very long name for a team that nobody can say in one breath at all";
    let first = store::create(&app, long).unwrap();
    let cwd = d.path().join("x-oracle").to_string_lossy().into_owned();
    let new = NewBot { name: Some("X".into()), workspace: Some(first.id.clone()), cwd: Some(cwd), ..Default::default() };
    store::create_bot(&app, &new).unwrap();
    let mut ids = vec![first.id.clone()];
    for _ in 0..12 {
        let w = store::create(&app, long).unwrap();
        assert!(!ids.contains(&w.id), "{} again", w.id);
        assert_eq!(store::get(&app, &w.id).unwrap().id, w.id);
        ids.push(w.id);
    }
    assert_eq!(store::get(&app, &first.id).unwrap().bots.len(), 1, "the first one still has its bot");
    assert_eq!(store::list(&app).len(), 13);
    // cut in front of a dash
    let dash = format!("{} b", "a".repeat(47));
    assert_ne!(store::create(&app, &dash).unwrap().id, store::create(&app, &dash).unwrap().id);
    assert_eq!(store::list(&app).len(), 15);
    // `local` is this computer
    assert_ne!(store::create(&app, "Local").unwrap().id, "local");
}

#[test]
fn a_member_is_written_so_that_yaml_reads_it_back() {
    for name in ["123", "007", "1e5", "0x10", "true", "null", "yes", "mee"] {
        let m = NewMember { name: name.into(), ..Default::default() };
        let text = add_member_text("members:\n  - name: a\n", &m).unwrap();
        assert_eq!(yaml::parse(&text).unwrap()["members"][1]["name"], json!(name), "{text}");
    }
    for soul in ["one\rbody: /etc", "one\u{2028}body: /etc", "one\u{85}two", "bell \u{7} here", "a\r\nb", "\u{feff}x", "tab\there\n\n  in"]
    {
        let m = NewMember { name: "mee".into(), soul: Some(soul.into()), role: Some(soul.into()), ..Default::default() };
        let v = yaml::parse(&member_config(&m, "x", "2026-12-30")).unwrap_or_else(|e| panic!("{soul:?}: {e}"));
        assert_eq!(v["soul"].as_str().unwrap().trim_end(), soul.trim().replace("\r\n", "\n"));
        assert!(v.get("body").is_none(), "{soul:?}");
        let v = yaml::parse(&add_member_text("members:\n  - name: a\n", &m).unwrap()).unwrap();
        assert_eq!(v["members"][1]["role"], soul.trim());
    }
}

#[test]
fn a_start_that_was_cut_off_is_finished_by_the_next_one() {
    // the team was saved, and then the power went: no record of the import, no homes
    let (app, d) = App::for_test();
    let from = cats(d.path());
    start(&app, &from);
    std::fs::rename(app.settings.data.join("workspaces/imports"), d.path().join("gone")).unwrap();
    std::fs::rename(d.path().join("team"), d.path().join("gone-too")).unwrap();
    assert_eq!(start(&app, &from), ["Cats: 2 members on omp, nothing changed"]);
    assert!(d.path().join("team/ada/AGENTS.md").exists() && imports::all(&app).len() == 1);

    // in the middle of the copy
    let (app, d) = App::for_test();
    let from = cats(d.path());
    put(&d.path().join("charter/.purrclaws-part/teams/cats.yaml"), "name: Ca");
    assert!(start(&app, &from)[1].contains("2 members"), "a half copy is made again");
    // between the copy and its place
    let (app, d) = App::for_test();
    let from = cats(d.path());
    start(&app, &from);
    let mine = d.path().join("charter");
    std::fs::create_dir(mine.join(".purrclaws-ready")).unwrap();
    std::fs::rename(mine.join("oracles"), mine.join(".purrclaws-ready/oracles")).unwrap();
    assert!(start(&app, &from).last().unwrap().contains("nothing changed"));
    assert!(mine.join("oracles/ada/config.yaml").exists() && !mine.join(".purrclaws-ready").exists());
    let git = Command::new("git").arg("-C").arg(&mine).args(["status", "--porcelain"]).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&git.stdout), "");
}

#[test]
fn what_an_older_server_saved_is_read_and_never_written_over() {
    let (app, d) = App::for_test();
    let old = json!({ "id": "day", "name": "Day", "kind": "team", "source": { "type": "fleet", "path": "/x" }, "importedAt": "2026",
        "teams": [{ "name": 7, "lead": "x" }],
        "bots": [{ "id": "a", "name": "A", "title": 5, "chief": 1, "cwd": "/a", "sleep": "sometimes", "quietMin": 89.6, "aliases": [1, "b"] }] });
    put(&app.settings.data.join("workspaces/day.json"), &old.to_string());
    let b = store::bot(&app, "day", "a").expect("a number as a title does not lose the team");
    assert_eq!((b.title.as_deref(), b.chief, b.sleep, b.quiet_min), (Some("5"), Some(true), None, Some(90)));
    assert_eq!(b.aliases.unwrap(), ["1", "b"]);
    // one nobody can read is no row, and an import under its name sets it aside
    put(&app.settings.data.join("workspaces/night.json"), "{ half");
    put(&app.settings.data.join("workspaces/empty.json"), "{}");
    assert_eq!(store::list(&app).len(), 1);
    let f = d.path().join("night.yaml");
    put(&f, "bots:\n  - { name: Z, soul: hi }\n");
    let req =
        Import { kind: "fleet".into(), path: f.to_string_lossy().into(), name: Some("Night".into()), save: true, ..Default::default() };
    store::import(&app, &req).unwrap();
    let kept = std::fs::read_dir(app.settings.data.join("workspaces/replaced")).unwrap().next().unwrap().unwrap().path();
    assert_eq!(std::fs::read_to_string(kept).unwrap(), "{ half");
}

#[test]
fn a_home_that_cannot_be_made_names_the_folder() {
    let (app, d) = App::for_test();
    put(&d.path().join("file"), "x");
    let cwd = d.path().join("file/a").to_string_lossy().into_owned();
    let f = d.path().join("t.yaml");
    put(&f, &format!("bots:\n  - {{ name: Z, soul: hi, cwd: {cwd} }}\n"));
    let e = store::import(&app, &Import { kind: "fleet".into(), path: f.to_string_lossy().into(), save: true, ..Default::default() });
    // the team is saved, and what did not work is said
    let done = e.unwrap();
    assert_eq!(done.ws.bots.len(), 1);
    assert!(done.changes.unwrap()[0].starts_with("Z: its home ~/file/a could not be written, so its engine does not know who it is ("));
    let e = store::create_bot(&app, &NewBot { name: Some("Z".into()), cwd: Some(cwd.clone()), ..Default::default() }).unwrap_err();
    assert!(e.message.contains(&cwd), "{e}");
}

async fn send(s: &Server, m: Method, path: &str, body: Value) -> (u16, Value) {
    let r = s.ask(m, path, &[], Some(&body.to_string())).await;
    (r.status().as_u16(), r.json().await.unwrap())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn many_at_once_lose_nothing() {
    let s = Arc::new(Server::start().await);
    let app = s.app.clone();
    let from = cats(&app.settings.home);
    tokio::task::spawn_blocking(move || start(&app, &from)).await.unwrap();
    let mut jobs = tokio::task::JoinSet::new();
    for i in 0..12 {
        let s = s.clone();
        jobs.spawn(
            async move { send(&s, Method::POST, "/api/workspaces/cats/charter/members", json!({ "name": format!("m{i}x") })).await },
        );
    }
    while let Some(r) = jobs.join_next().await {
        let (status, v) = r.unwrap();
        assert_eq!((status, &v["inWorkspace"]), (200, &json!(true)), "{v}");
    }
    let (_, w) = send(&s, Method::GET, "/api/workspaces/cats", json!({})).await;
    assert_eq!(w["bots"].as_array().unwrap().len(), 14);
    // faces kept on this computer: twelve at once, twelve kept
    let mut pins = tokio::task::JoinSet::new();
    let mut jobs = tokio::task::JoinSet::new();
    for i in 0..12 {
        let app = s.app.clone();
        jobs.spawn_blocking(move || icons::set(&app, &format!("k{i}"), "", true, "image/png", b"png").unwrap());
        // while the page saves something else in the same file
        let app = s.app.clone();
        pins.spawn_blocking(move || prefs::write(&app, &json!({ "model": { "/x": format!("m{i}") } })).unwrap());
    }
    while let Some(r) = jobs.join_next().await {
        assert!(r.unwrap().icon_url.is_some());
    }
    while let Some(r) = pins.join_next().await {
        r.unwrap();
    }
    assert!(prefs::read(&s.app).model["/x"].starts_with('m'));
    for i in 0..12 {
        assert!(icons::path(&s.app, &format!("k{i}"), "").is_some(), "k{i} lost its face");
    }
}

#[tokio::test]
async fn a_member_that_cannot_join_leaves_no_commit() {
    let s = Server::start().await;
    let app = s.app.clone();
    let from = cats(&app.settings.home);
    tokio::task::spawn_blocking(move || start(&app, &from)).await.unwrap();
    let body = format!("{}/team/ada", s.app.settings.home.display());
    let (status, v) = send(&s, Method::POST, "/api/workspaces/cats/charter/members", json!({ "name": "zoe", "body": body })).await;
    assert_eq!((status, v["error"].as_str()), (400, Some(format!("Cats already has a member in {body}: ada").as_str())));
    let git =
        Command::new("git").arg("-C").arg(s.app.settings.home.join("charter")).args(["branch", "--list", "purrbot/*"]).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&git.stdout), "", "it said no, so nothing may be left of it");
}

#[test]
fn a_long_memory_is_read_from_its_end() {
    let (app, _d) = App::for_test();
    let line =
        |n: usize| json!({ "at": n, "login": "m", "name": "M", "role": "user", "session": "s", "gist": "x".repeat(180) }).to_string();
    let all: String = (0..20_000).map(|n| line(n) + "\n").collect();
    assert!(all.len() > 4_000_000);
    put(&app.settings.data.join("memory/t--a.jsonl"), &all);
    let l = purrclaws::sessions::bot_memory::read(&app, "t", "a", 100_000);
    assert_eq!(l.last().unwrap().at, 19_999);
    assert!(l.len() < 10_000 && l.len() > 1000, "{} lines: the newest two million bytes are enough", l.len());
}
