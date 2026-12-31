//! The pages about herdr over HTTP: with no herdr at all, with one of its own (a recording behind a real socket), and with
//! other machines behind a stand-in for its program.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::common::{Server, error};
use async_trait::async_trait;
use herdr_sdk::fake::{self, FakeHerdr, result};
use purr_engine::{Approver, CancellationToken, Engine, Events, Kept, Message, Model, Part, Role, Status, TerminalCommand, Turn};
use purrclaws::herdr::map::NOT_INSTALLED;
use purrclaws::workspaces::store::{self, Source, Workspace, WsBot};
use reqwest::Method;
use serde_json::{Value, json};

const OMP: &str = "01a2c6bc-624a-73cd-8a2f-eac5c1ac9bc0";
/// a talk that is in no pane of the recording
const TALK: &str = "02b3d7cd-624a-73cd-8a2f-eac5c1ac9bc0";

/// omp as far as waking needs it: a terminal, and the talks it keeps.
struct Omp(Vec<Kept>);
#[async_trait]
impl Engine for Omp {
    fn id(&self) -> &'static str {
        "omp"
    }
    fn label(&self) -> &'static str {
        "omp"
    }
    fn note(&self) -> &'static str {
        ""
    }
    async fn status(&self) -> Status {
        Status { ready: true, text: "omp 1".into() }
    }
    async fn models(&self) -> purr_engine::Result<Vec<Model>> {
        Ok(vec![])
    }
    fn run(&self, _: Turn, _: Arc<dyn Approver>, _: CancellationToken) -> Events {
        unreachable!("no turn runs here")
    }
    async fn sessions(&self, dir: Option<&Path>, _: usize) -> Vec<Kept> {
        self.0.iter().filter(|k| dir.is_none_or(|d| d == k.cwd)).cloned().collect()
    }
    async fn history(&self, _: &str) -> Option<Vec<Message>> {
        Some(vec![Message { id: "m".into(), role: Role::User, model: None, at: None, parts: vec![Part::Text("hi".into())] }])
    }
    fn terminal(&self, _: &Path, session: Option<&str>, model: Option<&str>) -> Option<TerminalCommand> {
        let more = [("--resume", session), ("--model", model)].into_iter().filter_map(|(k, v)| Some([k.to_string(), v?.to_string()]));
        Some(TerminalCommand { argv: [vec!["omp".to_string()], more.flatten().collect()].concat(), env: Default::default() })
    }
}

struct Box_(Server);
impl Box_ {
    async fn new() -> Self {
        Self(Server::start().await)
    }
    fn home(&self) -> &Path {
        &self.0.app.settings.home
    }
    fn folder(&self, name: &str) -> String {
        let d = self.home().join("team").join(name);
        std::fs::create_dir_all(&d).unwrap();
        d.to_string_lossy().into()
    }
    fn herdr(&self, session: &str) -> FakeHerdr {
        let h = FakeHerdr::start(&self.home().join(".config/herdr"), session);
        h.on("pane.read", |_| result(json!({ "read": { "text": "" } })));
        h
    }
    /// A stand-in for herdr's program: it writes down what it was asked, and says what this shell script says.
    fn program(&self, script: &str) {
        let f = self.home().join(".local/bin/herdr");
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        purrclaws::testing::program(&f, &format!("#!/bin/sh\necho \"$*\" >> {}/asked\n{script}\n", self.home().display()));
    }
    fn asked(&self) -> String {
        std::fs::read_to_string(self.home().join("asked")).unwrap_or_default()
    }
    fn team(&self, bots: Vec<WsBot>) {
        let w = Workspace {
            id: "clowder".into(),
            name: "Clowder".into(),
            kind: "team".into(),
            source: Source { kind: "charter".into(), path: "/x".into() },
            bots,
            ..Default::default()
        };
        store::save(&self.0.app, &w).unwrap();
    }
    fn bot(&self, id: &str, cwd: &str) -> WsBot {
        WsBot {
            id: id.into(),
            name: id.into(),
            cwd: cwd.into(),
            engine: Some("omp".into()),
            session: Some("demo".into()),
            ..Default::default()
        }
    }
    async fn get(&self, path: &str) -> Value {
        let r = self.0.get(path).await;
        assert_eq!(r.status(), 200, "{path}");
        r.json().await.unwrap()
    }
    async fn post(&self, path: &str, body: Value) -> Value {
        let r = self.0.ask(Method::POST, path, &[], Some(&body.to_string())).await;
        assert_eq!(r.status(), 200, "{path}");
        r.json().await.unwrap()
    }
}

#[tokio::test]
async fn without_herdr_every_route_answers_and_says_why() {
    let b = Box_::new().await;
    assert_eq!(b.get("/api/herdr?fresh=1").await, json!([]));
    let map = b.get("/api/herdr/map").await;
    assert_eq!(
        (&map["machine"], &map["sessions"], &map["note"], &map["stale"]),
        (&json!("testbox"), &json!([]), &json!(NOT_INSTALLED), &json!(false))
    );
    assert_eq!(b.get("/api/herdr/map").await["stale"], true, "the last answer at once");
    assert_eq!(b.get("/api/herdr/layout?cwd=/x/y-oracle").await["sessions"], json!([]));
    let t = b.get(&format!("/api/herdr/targets?session={OMP}")).await;
    assert_eq!(
        (&t["board"], &t["sessions"], &t["suggested"], &t["note"]),
        (&json!(false), &json!([]), &Value::Null, &json!(NOT_INSTALLED))
    );
    assert_eq!(b.get("/api/machines").await, json!([{ "label": "local", "host": "this Mac", "agents": [], "ok": false }]));
    let s = b.get("/api/spaces").await;
    assert_eq!((&s["spaces"], &s["closed"], &s["note"]), (&json!([]), &json!([]), &json!(NOT_INSTALLED)));
    assert!(s["totalMb"].as_u64().unwrap() > 100 && b.get("/api/agents").await["rows"].is_array());
    assert_eq!(b.post("/api/herdr/show", json!({ "hsession": "demo" })).await["how"], "failed");
    let moved = b.post("/api/herdr/move", json!({ "sessionIds": [OMP, "no-id"] })).await;
    assert_eq!(moved, json!({ "moved": [], "skipped": [{ "sessionId": OMP, "reason": "not open in herdr" }], "filed": [] }));

    b.0.app.engines.add(Arc::new(Omp(vec![])));
    let long = WsBot { sleep: Some(purrclaws::sessions::keep::Sleep::Longrun), ..b.bot("mali", &b.folder("mali")) };
    b.team(vec![long, b.bot("kru", &b.folder("kru"))]);
    let live = b.get("/api/workspaces/clowder/live").await;
    assert_eq!(
        (&live[0]["awake"], &live[0]["canOpen"], &live[0]["keep"], &live[0]["git"]),
        (&json!(false), &json!(false), &Value::Null, &json!(false))
    );
    let start = b.post("/api/workspaces/clowder/start", json!({})).await;
    let chat = "answers on omp, one message at a time: just write to it (nothing here keeps it open in herdr)";
    assert_eq!((&start[0]["did"], &start[1]["did"]), (&json!(chat), &json!("no sleep: in its team file, left as it is")));
    assert_eq!(b.get("/api/workspaces/clowder/live").await[0]["keep"], Value::Null, "nothing is kept awake where nothing can be");
    let slept = b.post("/api/workspaces/clowder/sleep-all", json!({})).await;
    assert_eq!((&slept[0]["did"], &slept[1]["did"]), (&json!("already asleep"), &json!("sleeps by itself after each answer")));
    assert_eq!(b.post("/api/workspaces/clowder/room-in", json!({})).await, json!([{ "did": "no awake member on this machine" }]));
}

#[tokio::test]
async fn words_these_routes_do_not_have() {
    let b = Box_::new().await;
    b.team(vec![b.bot("mali", "/x")]);
    let ask = |m: Method, path: &'static str| b.0.ask(m, path, &[], Some("{}"));
    for path in ["/api/workspaces/clowder/dance", "/api/workspaces/clowder/bots/mali/dance", "/api/local/dance"] {
        assert_eq!(error(ask(Method::POST, path).await).await, (404, "not found".into()), "{path}");
    }
    for path in ["/api/workspaces/clowder/wake-all", "/api/workspaces/clowder/bots/mali/sleep"] {
        assert_eq!(error(b.0.get(path).await).await, (405, "POST".into()), "{path}");
    }
    assert_eq!(error(ask(Method::POST, "/api/workspaces/clowder/bots/nobody/wake").await).await, (404, "no such bot".into()));
    assert_eq!(error(b.0.get("/api/workspaces/nobody/live").await).await, (404, "no such workspace".into()));
    assert_eq!(error(ask(Method::POST, "/api/local/wake").await).await, (400, "name and cwd".into()));
    assert_eq!(error(b.0.get("/api/machines/local/pane/nope").await).await, (404, "not found".into()));
    let bad = "bad herdr session, workspace or pane";
    for body in [json!({ "hsession": "a b" }), json!({}), json!({ "hsession": "--help" }), json!({ "hsession": "demo", "pane": "x" })] {
        let r = b.0.ask(Method::POST, "/api/herdr/show", &[], Some(&body.to_string())).await;
        assert_eq!(error(r).await, (400, bad.into()), "{body}");
    }
}

#[tokio::test]
async fn the_map_with_other_machines() {
    let b = Box_::new().await;
    let _demo = b.herdr("demo");
    std::fs::create_dir_all(b.home().join(".config/herdr/sessions/old")).unwrap();
    b.program(
        r#"case "$*" in
  "machine list --json") echo '[{"label":"box","target":"ann@box.example","session":null,"enabled":true},{"label":"down","target":"ann@down.example","session":"team","enabled":true},{"label":"off","target":"ann@off.example","enabled":false}]' ;;
  "--machine box workspace list") echo '{"result":{"workspaces":[{"workspace_id":"w1","label":"shop","pane_count":2,"agent_status":"working"}]}}' ;;
  "--machine box agent list") echo '{"result":{"agents":[{"pane_id":"w1:p1","workspace_id":"w1","agent":"omp","agent_status":"working","cwd":"/srv/shop","terminal_title_stripped":"count"}]}}' ;;
  "--machine box pane read w1:p1 --source recent-unwrapped --lines 200") echo 'the last lines' ;;
  *) exit 1 ;;
esac"#,
    );
    let map = b.get("/api/herdr/map").await;
    let brief: Vec<_> = map["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| (s["name"].as_str().unwrap(), s["machine"].as_str().unwrap(), s["running"] == true, s["error"].as_str()))
        .collect();
    let no = Some("not answering");
    assert_eq!(
        brief,
        [
            ("default", "testbox", false, None),
            ("demo", "testbox", true, None),
            ("old", "testbox", false, None),
            ("default", "box", true, None),
            ("team", "down", false, no)
        ]
    );
    assert_eq!(map["note"], Value::Null);
    let there = &map["sessions"][3];
    assert_eq!((&there["via"], &there["host"], &there["workspaces"][0]["label"]), (&json!("box"), &json!("box.example"), &json!("shop")));
    assert_eq!(
        there["workspaces"][0]["agents"],
        json!([{ "pane": "w1:p1", "kind": "omp", "status": "working", "title": "count", "cwd": "/srv/shop", "sessionId": null }])
    );
    // thClaws, which herdr itself does not know, and omp
    let here = &map["sessions"][1]["workspaces"];
    let kinds: Vec<_> =
        here.as_array().unwrap().iter().flat_map(|w| w["agents"].as_array().unwrap()).map(|a| a["kind"].as_str().unwrap()).collect();
    assert!(kinds.contains(&"omp"), "{here}");

    let m = b.get("/api/machines").await;
    assert_eq!(
        m.as_array().unwrap().iter().map(|m| (m["label"].as_str().unwrap(), m["ok"] == true)).collect::<Vec<_>>(),
        [("local", true), ("box", true), ("down", false)]
    );
    let text = |path: &'static str| async { b.0.get(path).await.text().await.unwrap() };
    assert_eq!(text("/api/machines/box/pane/w1:p1?lines=900").await, "the last lines\n");
    assert_eq!(text("/api/machines/off/pane/w1:p1").await, "", "one that is switched off is never asked");
    let asked = b.asked();
    assert!(!asked.contains("off") && asked.matches("machine list --json").count() == 1, "{asked}");

    let t = b.get(&format!("/api/herdr/targets?session={OMP}")).await;
    let brief: Vec<_> =
        t["sessions"].as_array().unwrap().iter().map(|s| (s["ref"].as_str().unwrap(), s["ok"] == true, s["error"].as_str())).collect();
    let stopped = Some("stopped");
    assert_eq!(
        brief,
        [
            ("testbox:demo", true, None),
            ("box", true, None),
            ("testbox:default", false, stopped),
            ("testbox:old", false, stopped),
            ("down", false, no)
        ]
    );
    assert_eq!((&t["suggested"], &t["sessions"][0]["originalHere"]), (&json!("testbox:demo"), &json!(true)));
    let l = b.get(&format!("/api/herdr/layout?session={OMP}")).await;
    let web = l["sessions"][0]["workspaces"].as_array().unwrap().iter().find(|w| w["label"] == "web").unwrap();
    assert_eq!((&web["bot"], &web["agents"][0]["current"], &web["agents"][0]["sessionId"]), (&json!(true), &json!(true), &json!(OMP)));
}

#[tokio::test]
async fn a_member_wakes_on_its_talk_and_goes_to_sleep() {
    let b = Box_::new().await;
    b.program("exit 1");
    let herdr = b.herdr("demo");
    let up = Arc::new(AtomicBool::new(true));
    let is_up = up.clone();
    herdr.on("pane.process_info", move |p| match p["pane_id"].as_str() {
        Some("w3:p1") if !is_up.load(Ordering::Relaxed) => fake::recorded()["pane.process_info"].clone(),
        Some("w2:p1" | "w3:p1") => fake::recorded()["pane.process_info omp"].clone(),
        _ => fake::recorded()["pane.process_info"].clone(),
    });
    let (mali, kru) = (b.folder("mali"), b.folder("kru's"));
    let talk = Kept { id: TALK.into(), cwd: mali.clone().into(), title: None, first_prompt: "".into(), created_at: 1, modified_at: 1 };
    b.0.app.engines.add(Arc::new(Omp(vec![talk])));
    let key = &b.0.app.settings.glm_key_file;
    std::fs::write(key, "made-up-key-for-a-test").unwrap();
    let new = WsBot { soul: Some("You are Kru.\nYou're kind.".into()), model: Some("zai/glm-5.4".into()), ..b.bot("kru", &kru) };
    let long = WsBot { sleep: Some(purrclaws::sessions::keep::Sleep::Longrun), ..b.bot("mali", &mali) };
    b.team(vec![long, new, b.bot("web", "/home/purr/demo/web")]);

    let live = b.get("/api/workspaces/clowder/live").await;
    assert_eq!(
        live.as_array().unwrap().iter().map(|r| (r["awake"] == true, r["canOpen"] == true)).collect::<Vec<_>>(),
        [(false, true), (false, true), (true, true)]
    );
    assert_eq!(
        (&live[2]["pane"], &live[2]["session"], &live[2]["herdr"], &live[2]["ws"]),
        (&json!("w2:p1"), &json!(OMP), &json!("demo"), &json!("web"))
    );

    let r = b.post("/api/workspaces/clowder/bots/mali/wake", json!({})).await;
    assert_eq!((&r["did"], &r["awake"], &r["pane"]), (&json!("omp is open in demo, on its talk 02b3d7cd"), &json!(true), &json!("w3:p1")));
    let typed = |n: usize| herdr.asked("pane.send_input")[n]["text"].as_str().unwrap().to_string();
    // the key is not typed and not handed over: a ticket is, through a pipe that is read once
    let line = typed(0);
    assert!(line.starts_with("sh -c ") && line.ends_with(&format!(" omp --resume {TALK} --approval-mode always-ask")), "{line}");
    let pipe = line.split(' ').find(|w| w.contains("/handover/")).unwrap().to_string();
    let read = purrclaws::testing::ends("the reading of the pipe", tokio::fs::read_to_string(pipe)).await.unwrap();
    let ticket = read.strip_prefix("export ZAI_API_KEY=").unwrap().trim_end();
    assert!(ticket.starts_with("pbm_") && b.0.app.tickets.find(&b.0.app, ticket).await.is_ok(), "{read}");
    assert_eq!(herdr.asked("workspace.create")[0], json!({ "cwd": mali, "label": "mali", "focus": false }));
    let k = &b.get("/api/workspaces/clowder/live").await[0]["keep"];
    assert_eq!(
        (&k["state"], &k["note"]),
        (&json!("waking"), &json!("woken from the team page: omp is open in demo, on its talk 02b3d7cd"))
    );

    let r = b.post("/api/workspaces/clowder/bots/kru/wake", json!({})).await;
    assert_eq!(r["did"], "omp is open in demo, on a new talk");
    let soul = b.0.app.settings.open("souls/clowder.kru.md");
    assert!(
        typed(1)
            .ends_with(&format!("omp --model zai/glm-5.4 --approval-mode always-ask --append-system-prompt \"$(cat {})\"", soul.display())),
        "{}",
        typed(1)
    );
    assert_eq!(std::fs::read_to_string(&soul).unwrap(), "You are Kru.\nYou're kind.");
    // the line of a new talk is built once: one pipe waits for that pane's shell (mali's was read above)
    assert_eq!(std::fs::read_dir(b.0.app.settings.open("handover")).unwrap().count(), 1);
    let said = b.0.app.log.follow(None).0;
    assert!(!said.is_empty() && !json!(said).to_string().contains("made-up-key"), "the key is in no log");

    // its program ends at once: said, not called awake
    up.store(false, Ordering::Relaxed);
    let r = b.post("/api/workspaces/clowder/bots/kru/wake", json!({})).await;
    assert_eq!((&r["did"], &r["awake"]), (&json!("omp did not come up in demo w3:p1: open that pane to see why"), &json!(false)));
    // a chat turn runs on that talk: two writers would split it
    b.0.app.chat.set_busy(TALK, true);
    let r = b.post("/api/workspaces/clowder/bots/mali/wake", json!({})).await;
    assert_eq!(r["did"], "it answers in the chat right now: open it when that is done");

    let sleep = "/api/workspaces/clowder/bots/web/sleep";
    herdr.on("pane.get", |_| result(json!({ "pane": { "pane_id": "w2:p1", "agent": "omp", "agent_status": "working" } })));
    herdr.on("agent.get", |_| {
        result(json!({ "agent": { "pane_id": "w2:p1", "agent": "omp", "agent_status": "working", "screen_detection_skipped": true } }))
    });
    assert_eq!(b.post(sleep, json!({})).await["did"], "it works right now in demo w2:p1: close it when that is done");
    assert!(herdr.asked("pane.close").is_empty());
    herdr.on("agent.get", |_| {
        result(json!({ "agent": { "pane_id": "w2:p1", "agent": "omp", "agent_status": "idle", "screen_detection_skipped": true } }))
    });
    let r = b.post(sleep, json!({})).await;
    assert_eq!((&r["did"], &r["awake"]), (&json!("asleep (pane closed, transcript kept)"), &json!(false)));
    assert_eq!(herdr.asked("pane.close"), [json!({ "pane_id": "w2:p1" })]);
    let slept: Value = serde_json::from_slice(&std::fs::read(b.0.app.settings.data.join("slept.json")).unwrap()).unwrap();
    assert_eq!(slept, json!({ "/home/purr/demo/web": "demo" }));
}

#[tokio::test]
async fn two_who_open_a_member_at_once_get_one() {
    let b = Box_::new().await;
    // herdr is down: its program starts it, and this session is a fresh one then
    // it stays as long as the test's folder is there, and no longer
    b.program("while [ -e \"${0%/.local/bin/herdr}/asked\" ]; do sleep 1; done");
    let (mali, kru) = (b.folder("mali"), b.folder("kru"));
    b.0.app.engines.add(Arc::new(Omp(vec![])));
    std::fs::write(&b.0.app.settings.glm_key_file, "made-up-key-for-a-test").unwrap();
    b.team(vec![b.bot("mali", &mali), b.bot("kru", &kru)]);
    let starts = async {
        purrclaws::testing::until_so("herdr is started", || b.asked().contains("--session demo server")).await;
        let herdr = b.herdr("demo");
        // it brings back a pane of kru's, started without the key; mali's comes when somebody opens it
        let panes = Arc::new(std::sync::Mutex::new(vec![("w1:p1".to_string(), kru.clone())]));
        let pane = |id: &str, cwd: &str| json!({ "pane_id": id, "workspace_id": &id[..2], "tab_id": "t1", "agent": "omp", "agent_status": "idle", "cwd": cwd });
        let all = panes.clone();
        herdr.on("pane.list", move |_| {
            result(json!({ "panes": all.lock().unwrap().iter().map(|(id, cwd)| pane(id, cwd)).collect::<Vec<_>>() }))
        });
        herdr.on("agent.list", |_| result(json!({ "agents": [] })));
        herdr.on("workspace.list", |_| result(json!({ "workspaces": [] })));
        let all = panes.clone();
        herdr.on("workspace.create", move |p| {
            let mut all = all.lock().unwrap();
            let (id, cwd) = (format!("w{}:p1", all.len() + 5), p["cwd"].as_str().unwrap().to_string());
            all.push((id.clone(), cwd.clone()));
            result(json!({ "workspace": { "workspace_id": &id[..2], "label": p["label"] }, "root_pane": pane(&id, &cwd), "tab": { "tab_id": "t1" } }))
        });
        let all = panes.clone();
        herdr.on("pane.close", move |p| {
            all.lock().unwrap().retain(|(id, _)| *id != p["pane_id"]);
            result(json!({ "type": "ok" }))
        });
        // only what is in a pane runs: the restored one until it is closed
        herdr.on("pane.process_info", |_| fake::recorded()["pane.process_info omp"].clone());
        herdr
    };
    let wake = |bot: &'static str| b.0.ask(Method::POST, bot, &[], Some("{}"));
    let (herdr, a, c, k) = tokio::join!(
        starts,
        wake("/api/workspaces/clowder/bots/mali/wake"),
        wake("/api/workspaces/clowder/bots/mali/wake"),
        wake("/api/workspaces/clowder/bots/kru/wake"),
    );
    let said = |r: Value| r["did"].as_str().unwrap().to_string();
    let mut mali_said = [said(a.json().await.unwrap()), said(c.json().await.unwrap())];
    mali_said.sort();
    assert_eq!(mali_said, ["already awake", "omp is open in demo, on a new talk"]);
    assert_eq!(said(k.json().await.unwrap()), "omp is open in demo, on a new talk");
    let made: Vec<_> = herdr.asked("workspace.create").iter().map(|p| p["label"].as_str().unwrap().to_string()).collect();
    assert_eq!(made.iter().filter(|l| *l == "mali").count(), 1, "{made:?}");
    assert_eq!(herdr.asked("pane.close"), [json!({ "pane_id": "w1:p1" })], "only the one herdr brought back without its key");
    assert_eq!(b.asked().matches("--session demo server").count(), 1);

    // the same for Close
    let sleep = "/api/workspaces/clowder/bots/mali/sleep";
    herdr.on("pane.get", |p| result(json!({ "pane": { "pane_id": p["pane_id"], "agent": "omp", "agent_status": "idle" } })));
    let (x, y) = tokio::join!(b.post(sleep, json!({})), b.post(sleep, json!({})));
    let mut both = [said(x), said(y)];
    both.sort();
    assert_eq!(both, ["asleep (pane closed, transcript kept)", "sleeps by itself after each answer"]);
}

#[tokio::test]
async fn opened_from_the_team_page_and_from_the_session_at_once() {
    let b = Box_::new().await;
    b.program("exit 1");
    let herdr = b.herdr("demo");
    let mali = b.folder("mali");
    let talk = Kept { id: TALK.into(), cwd: mali.clone().into(), title: None, first_prompt: "hi".into(), created_at: 1, modified_at: 1 };
    b.0.app.engines.add(Arc::new(Omp(vec![talk])));
    b.team(vec![b.bot("mali", &mali)]);
    // a pane is only a shell for a moment, then the program shows itself in it
    let made: Arc<std::sync::Mutex<Vec<std::time::Instant>>> = Default::default();
    let all = made.clone();
    let pane = move |n: usize| json!({ "pane_id": format!("w{n}:p1"), "workspace_id": format!("w{n}"), "tab_id": "t1", "cwd": mali });
    let one = pane.clone();
    herdr.on("workspace.create", move |_| {
        let mut all = all.lock().unwrap();
        all.push(std::time::Instant::now());
        let n = all.len();
        result(json!({ "workspace": { "workspace_id": format!("w{n}"), "label": "mali" }, "root_pane": one(n), "tab": { "tab_id": "t1" } }))
    });
    let all = made.clone();
    herdr.on("pane.list", move |_| result(json!({ "panes": (1..=all.lock().unwrap().len()).map(&pane).collect::<Vec<_>>() })));
    herdr.on("agent.list", |_| result(json!({ "agents": [] })));
    herdr.on("workspace.list", |_| result(json!({ "workspaces": [] })));
    let all = made.clone();
    herdr.on("pane.process_info", move |p| {
        let n: usize = p["pane_id"].as_str().unwrap()[1..2].parse().unwrap();
        let up = all.lock().unwrap().get(n - 1).is_some_and(|t| t.elapsed().as_millis() > 700);
        let program = if up {
            json!({ "pid": 9, "name": "omp", "argv": ["omp", "--resume", TALK] })
        } else {
            json!({ "pid": 5, "name": "sh", "argv": ["sh"] })
        };
        result(json!({ "process_info": { "shell_pid": 5, "foreground_processes": [program] } }))
    });
    for round in 0..2 {
        let team = b.post("/api/workspaces/clowder/bots/mali/wake", json!({}));
        let session = format!("/api/sessions/{TALK}/summon");
        let session = b.post(&session, json!({ "show": false }));
        let (t, s) = if round == 0 {
            tokio::join!(team, session)
        } else {
            let (s, t) = tokio::join!(session, team);
            (t, s)
        };
        assert_eq!((&t["pane"], &s["pane"]), (&json!("w1:p1"), &json!("w1:p1")), "round {round}: {t} {s}");
    }
    assert_eq!(made.lock().unwrap().len(), 1, "one pane for one talk");
    // the session's Wake made it a long run; closed from the team page it is none, or the keeper would open it again
    assert_eq!(b.get("/api/keep").await[TALK]["sleep"], "longrun");
    tokio::time::sleep(std::time::Duration::from_millis(800)).await;
    let r = b.post("/api/workspaces/clowder/bots/mali/sleep", json!({})).await;
    assert_eq!(r["did"], "asleep (pane closed, transcript kept)");
    assert_eq!(b.get("/api/keep").await[TALK]["sleep"], "adhoc");
}

#[tokio::test]
async fn what_a_team_file_may_not_type() {
    let b = Box_::new().await;
    b.program("exit 1");
    let herdr = b.herdr("demo");
    // what is typed shows itself at once: this is not about how long one waits for it
    herdr.on("pane.process_info", |_| fake::recorded()["pane.process_info omp"].clone());
    b.0.app.engines.add(Arc::new(Omp(vec![])));
    // a Ctrl-C would end the line in front of it, quotes or not
    let bad = WsBot { model: Some("zai/x\u{3}touch /tmp/not-typed\r".into()), ..b.bot("bad", &b.folder("bad")) };
    let odd = WsBot { model: Some("zai/$(id)'; id".into()), ..b.bot("odd", &b.folder("odd")) };
    let out = WsBot { session: Some("../../x".into()), ..b.bot("out", &b.folder("out")) };
    b.team(vec![bad, odd, out, b.bot("gone", "/nowhere/gone")]);
    let r = b.post("/api/workspaces/clowder/wake-all", json!({})).await;
    let said: Vec<_> = r.as_array().unwrap().iter().map(|r| r["did"].as_str().unwrap()).collect();
    assert!(said[0].contains("control character") && said[3] == "no such folder: /nowhere/gone", "{said:?}");
    assert_eq!(said[2], "herdr session ../../x would not start");
    let typed = herdr.asked("pane.send_input");
    assert_eq!(typed.len(), 1, "{typed:?}");
    assert!(typed[0]["text"].as_str().unwrap().contains(r"--model 'zai/$(id)'\''; id'"), "{typed:?}");
}

#[tokio::test]
async fn asked_by_another_machine() {
    let b = Box_::new().await;
    let _herdr = b.herdr("demo");
    let members = json!({ "members": [{ "name": "Web", "cwd": "/srv/other/web" }, { "name": "Ann", "cwd": "/nowhere/ann" }] });
    assert_eq!(
        b.post("/api/local/status", members).await,
        json!([
            { "name": "Web", "awake": true, "pane": "w2:p1", "status": "idle", "herdr": "demo" },
            { "name": "Ann", "awake": false, "status": null, "pids": [] },
        ])
    );
    let r = b.post("/api/local/sleep", json!({ "name": "Ann", "cwd": "/nowhere/ann", "token": "t2" })).await;
    assert_eq!((&r["bot"], &r["did"]), (&json!("m"), &json!("sleeps by itself after each answer")));

    // and asking one: a second server is that machine
    let far = Box_::new().await;
    let _theirs = far.herdr("demo");
    let away = |id: &str, cwd: &str| WsBot { machine: Some("127".into()), ..b.bot(id, cwd) };
    b.team(vec![away("web", "/x/web"), away("ann", "/x/ann"), WsBot { machine: Some("nobody".into()), ..b.bot("bob", "/x/bob") }]);
    b.0.app.env.set("PURRBOT_PEERS", &far.0.base);
    let live = b.get("/api/workspaces/clowder/live").await;
    assert_eq!(
        (&live[0]["awake"], &live[0]["status"], &live[0]["local"], &live[0]["peer"]),
        (&json!(true), &json!("idle"), &json!(false), &json!(far.0.base))
    );
    assert_eq!((&live[1]["awake"], &live[2]["peer"]), (&json!(false), &Value::Null));
    let r = b.post("/api/workspaces/clowder/wake-all", json!({})).await;
    // on its own engine, not on that server's default one
    assert_eq!(
        r[1]["did"],
        format!("127 (its purrbot): {}", "no engine \"omp\" here (there is: fake): pick another one in Settings → Engines")
    );
    assert_eq!(r[2]["did"], "on nobody: no purrbot peer for that machine (PURRBOT_PEERS), ask its agent");
    // the folder has another path over there: Close finds the one that is shown as awake
    let r = b.post("/api/workspaces/clowder/bots/web/sleep", json!({})).await;
    assert_eq!(r["did"], "127 (its purrbot): asleep (pane closed, transcript kept)");
    let m = b.get("/api/machines").await;
    let theirs = m.as_array().unwrap().iter().find(|m| m["label"] == "127__local").unwrap();
    assert_eq!((&theirs["host"], &theirs["via"], &theirs["ok"]), (&json!("127 (peer)"), &json!(far.0.base), &json!(true)));
}

#[tokio::test]
async fn a_team_side_by_side_and_apart_again() {
    let b = Box_::new().await;
    let herdr = b.herdr("demo");
    b.team(vec![b.bot("api", "/home/purr/demo/api"), b.bot("web", "/home/purr/demo/web")]);
    let all = fake::recorded();
    let (thclaws, omp) = (all["pane.process_info thclaws"].clone(), all["pane.process_info omp"].clone());
    herdr.on("pane.process_info", move |p| if p["pane_id"] == "w2:p1" { omp.clone() } else { thclaws.clone() });
    herdr.on("pane.move", |p| {
        let n = if p["pane_id"] == "w1:p1" { 1 } else { 2 };
        result(json!({ "type": "pane_move", "move_result": { "changed": true, "pane": { "pane_id": format!("w9:p{n}"), "tab_id": "w9:t1", "workspace_id": "w9" } } }))
    });
    let r = b.post("/api/workspaces/clowder/room-in", json!({})).await;
    assert_eq!(r, json!([{ "session": "demo", "members": 2, "did": "room \"clowder\" open in demo" }]));
    let moves = herdr.asked("pane.move");
    assert_eq!(moves[0]["destination"], json!({ "type": "new_workspace", "label": "clowder" }));
    assert_eq!(moves[1]["destination"], json!({ "type": "tab", "tab_id": "w9:t1", "target_pane_id": "w9:p1", "split": "right" }));
    let r = b.post("/api/workspaces/clowder/room-out", json!({})).await;
    assert_eq!(r[0]["did"], "no room \"clowder\" is open in demo");
}

#[tokio::test]
async fn a_talk_leaves_herdr_and_is_filed() {
    let b = Box_::new().await;
    let herdr = b.herdr("demo");
    let web = "/home/purr/demo/web";
    let talk = Kept { id: OMP.into(), cwd: web.into(), title: None, first_prompt: "hi".into(), created_at: 1, modified_at: 1 };
    b.0.app.engines.add(Arc::new(Omp(vec![talk])));
    b.team(vec![b.bot("web", web)]);
    let r = b.post("/api/herdr/move", json!({ "sessionIds": [OMP], "workspace": "clowder" })).await;
    assert_eq!(
        r,
        json!({
            "moved": [{ "sessionId": OMP, "pane": "w2:p1", "hsession": "demo" }], "skipped": [],
            "filed": [{ "sessionId": OMP, "workspace": "clowder", "bot": "web", "name": "web" }],
        })
    );
    assert_eq!(herdr.asked("pane.close").len(), 1);
    let row = b.get(&format!("/api/sessions?dir={web}")).await;
    assert_eq!((&row[0]["sessionId"], &row[0]["tag"]), (&json!(OMP), &json!("purrbot:clowder:web")));
}

#[tokio::test]
async fn a_charters_members_with_what_runs_for_them() {
    let b = Box_::new().await;
    let _herdr = b.herdr("demo");
    let dir = b.home().join("charter/teams");
    std::fs::create_dir_all(&dir).unwrap();
    let team = "name: day\nsession: cafe\nmembers:\n  - name: web\n    body: /home/purr/demo/web\n  - name: ann\n    body: /nowhere/ann\n";
    std::fs::write(dir.join("day.yaml"), team).unwrap();
    let v = b.get("/api/teams?path=~/charter&live=1").await;
    let m = &v["teams"][0]["members"];
    assert_eq!(
        m[0]["live"],
        json!({ "machine": "local", "pane": "w2:p1", "status": "idle", "session": OMP, "herdrSession": "demo", "drift": "charter says cafe, live is demo" })
    );
    assert!(m[1].get("live").is_none() && b.get("/api/teams?path=~/charter").await["teams"][0]["members"][0].get("live").is_none());
}

/// What a new container leaves (docker compose): herdr brings a member's pane back with only its shell in it.
#[tokio::test]
async fn wake_uses_the_empty_shell_herdr_brought_back() {
    let b = Box_::new().await;
    b.program("exit 1");
    let herdr = b.herdr("demo");
    let mali = b.folder("mali");
    b.0.app.engines.add(Arc::new(Omp(vec![])));
    std::fs::write(&b.0.app.settings.glm_key_file, "made-up-key-for-a-test").unwrap();
    b.team(vec![b.bot("mali", &mali)]);
    let cwd = mali.clone();
    herdr.on("pane.list", move |_| result(json!({ "panes": [{ "pane_id": "w1:p1", "workspace_id": "w1", "tab_id": "t1", "cwd": cwd }] })));
    herdr.on("agent.list", |_| result(json!({ "agents": [] })));
    herdr.on("workspace.list", |_| result(json!({ "workspaces": [{ "workspace_id": "w1", "label": "mali" }] })));
    // the shell alone, until the line is typed into it
    let typed = Arc::new(AtomicBool::new(false));
    let is_typed = typed.clone();
    herdr.on("pane.process_info", move |_| {
        let program = if is_typed.load(Ordering::Relaxed) {
            json!({ "pid": 9, "name": "omp", "argv": ["omp"] })
        } else {
            json!({ "pid": 5, "name": "sh", "argv": ["sh"] })
        };
        result(json!({ "process_info": { "shell_pid": 5, "foreground_processes": [program] } }))
    });
    herdr.on("pane.send_input", move |_| {
        typed.store(true, Ordering::Relaxed);
        result(json!({ "type": "ok" }))
    });

    let r = b.post("/api/workspaces/clowder/bots/mali/wake", json!({})).await;
    assert_eq!((&r["did"], &r["pane"]), (&json!("omp is open in demo, on a new talk"), &json!("w1:p1")), "{r}");
    assert!(herdr.asked("workspace.create").is_empty(), "no second pane");
    assert!(herdr.asked("pane.send_input")[0]["text"].as_str().unwrap().contains(" omp "), "typed into the shell it had");
}

/// herdr knows omp when it sees it and thClaws not: without the report nothing can attach to a thClaws pane, the page's
/// Terminal view included.
#[tokio::test]
async fn a_thclaws_member_is_told_to_herdr() {
    let b = Box_::new().await;
    purrclaws::engines::thclaws::install(&b.0.app);
    b.program("exit 1");
    let herdr = b.herdr("demo");
    let siam = b.folder("siam");
    std::fs::write(&b.0.app.settings.glm_key_file, "made-up-key-for-a-test").unwrap();
    b.team(vec![WsBot { engine: Some("thclaws".into()), ..b.bot("siam", &siam) }]);
    herdr.on("pane.list", |_| result(json!({ "panes": [] })));
    herdr.on("agent.list", |_| result(json!({ "agents": [] })));
    herdr.on("workspace.list", |_| result(json!({ "workspaces": [] })));
    let typed = Arc::new(AtomicBool::new(false));
    let is_typed = typed.clone();
    herdr.on("pane.process_info", move |_| {
        let program = if is_typed.load(Ordering::Relaxed) {
            json!({ "pid": 9, "name": "thclaws", "argv": ["thclaws", "--cli"] })
        } else {
            json!({ "pid": 5, "name": "sh", "argv": ["sh"] })
        };
        result(json!({ "process_info": { "shell_pid": 5, "foreground_processes": [program] } }))
    });
    herdr.on("pane.send_input", move |_| {
        typed.store(true, Ordering::Relaxed);
        result(json!({ "type": "ok" }))
    });

    let r = b.post("/api/workspaces/clowder/bots/siam/wake", json!({})).await;
    assert!(!herdr.asked("pane.send_input").is_empty(), "{r}");
    let line = herdr.asked("pane.send_input")[0]["text"].as_str().unwrap().to_string();
    let report = "herdr pane report-agent \"$HERDR_PANE_ID\" --source purrclaws --agent thclaws --state idle; sh -c ";
    assert!(line.starts_with(report) && line.contains(" thclaws --cli"), "{line}");
    // what it asks the model with comes through the pipe: neither the key nor a ticket is typed
    assert!(!line.contains("made-up-key-for-a-test") && !line.contains("pbm_"), "{line}");
}

#[tokio::test]
async fn behind_the_fence_a_woken_member_gets_a_pass_that_no_screen_shows() {
    let b = Box_(Server::start_with(|s| s.fenced = true).await);
    b.program("exit 1");
    let herdr = b.herdr("demo");
    herdr.on("pane.process_info", |p| match p["pane_id"].as_str() {
        Some("w2:p1" | "w3:p1") => fake::recorded()["pane.process_info omp"].clone(),
        _ => fake::recorded()["pane.process_info"].clone(),
    });
    let kru = b.folder("kru");
    b.0.app.engines.add(Arc::new(Omp(vec![])));
    std::fs::write(&b.0.app.settings.glm_key_file, "made-up-key-for-a-test").unwrap();
    b.team(vec![WsBot { soul: Some("You are Kru.".into()), ..b.bot("kru", &kru) }]);
    let owner = format!("Bearer {}", purrclaws::http::pair::owner_token(&b.0.app).unwrap());
    let ask = |m: Method, path: &'static str, key: String| {
        let s = &b.0;
        async move { s.ask(m, path, &[("authorization", &key), ("content-type", "application/json")], Some("{}")).await }
    };
    let r: Value = ask(Method::POST, "/api/workspaces/clowder/bots/kru/wake", owner).await.json().await.unwrap();
    assert_eq!(r["did"], "omp is open in demo, on a new talk", "{r}");

    let typed = herdr.asked("pane.send_input")[0]["text"].as_str().unwrap().to_string();
    assert!(!typed.contains("pbh_"), "the pass is on no screen: {typed}");
    // the soul is where the pane's shell can read it
    assert!(typed.contains(&b.0.app.settings.open("souls/clowder.kru.md").display().to_string()), "{typed}");
    // the pane's shell takes its variables from a pipe, the pass with the ticket
    let pipe = typed.split(r#"exec "$@"' "#).nth(1).and_then(|x| x.split(' ').next()).expect(&typed).to_string();
    let script = tokio::task::spawn_blocking(move || std::fs::read_to_string(pipe.trim_matches('\'')).unwrap()).await.unwrap();
    assert!(script.contains("export PURRBOT_URL="), "{script}");
    let token = script.lines().find_map(|l| l.strip_prefix("export PURRBOT_TOKEN=")).expect(&script).to_string();
    assert!(token.starts_with("pbh_"), "{token}");
    let pass = format!("Bearer {token}");
    assert_eq!(ask(Method::GET, "/api/orchestra/tree?ws=clowder&bot=kru", pass.clone()).await.status(), 200);
    assert_eq!(ask(Method::GET, "/api/config", pass).await.status(), 403);
}

/// thClaws as far as waking needs it: herdr does not know it by itself.
struct Claws(Omp);
#[async_trait]
impl Engine for Claws {
    fn id(&self) -> &'static str {
        "thclaws"
    }
    fn label(&self) -> &'static str {
        "thClaws"
    }
    fn note(&self) -> &'static str {
        ""
    }
    async fn status(&self) -> Status {
        self.0.status().await
    }
    async fn models(&self) -> purr_engine::Result<Vec<Model>> {
        self.0.models().await
    }
    fn run(&self, t: Turn, a: Arc<dyn Approver>, c: CancellationToken) -> Events {
        self.0.run(t, a, c)
    }
    async fn sessions(&self, dir: Option<&Path>, n: usize) -> Vec<Kept> {
        self.0.sessions(dir, n).await
    }
    async fn history(&self, id: &str) -> Option<Vec<Message>> {
        self.0.history(id).await
    }
    fn terminal(&self, _: &Path, session: Option<&str>, model: Option<&str>) -> Option<TerminalCommand> {
        let more = [("--resume", session), ("--model", model)].into_iter().filter_map(|(k, v)| Some([k.to_string(), v?.to_string()]));
        Some(TerminalCommand { argv: [vec!["thclaws".to_string()], more.flatten().collect()].concat(), env: Default::default() })
    }
}

#[tokio::test]
async fn a_session_woken_from_its_chat_says_who_it_is_and_takes_the_model_the_page_chose() {
    let b = Box_::new().await;
    b.program("exit 1");
    let herdr = b.herdr("demo");
    let mali = b.folder("mali");
    let talk = Kept { id: TALK.into(), cwd: mali.clone().into(), title: None, first_prompt: "hi".into(), created_at: 1, modified_at: 1 };
    b.0.app.engines.add(Arc::new(Claws(Omp(vec![talk]))));
    std::fs::write(&b.0.app.settings.glm_key_file, "made-up-key-for-a-test").unwrap();
    let prefs = json!({ "model": { "thclaws:*": "zai/glm-4.5" } }).to_string();
    let r = b.0.ask(Method::PUT, "/api/prefs", &[("content-type", "application/json")], Some(&prefs)).await;
    assert_eq!(r.status(), 200);
    herdr.on("workspace.create", move |_| {
        let pane = json!({ "pane_id": "w1:p1", "workspace_id": "w1", "tab_id": "t1", "cwd": mali });
        result(json!({ "workspace": { "workspace_id": "w1", "label": "mali" }, "root_pane": pane, "tab": { "tab_id": "t1" } }))
    });
    for method in ["pane.list", "agent.list", "workspace.list"] {
        herdr.on(method, |_| result(json!({ "panes": [], "agents": [], "workspaces": [] })));
    }
    herdr.on("pane.process_info", |_| {
        let program = json!({ "pid": 9, "name": "thclaws", "argv": ["thclaws", "--cli"] });
        result(json!({ "process_info": { "shell_pid": 5, "foreground_processes": [program] } }))
    });

    let r = b.post(&format!("/api/sessions/{TALK}/summon"), json!({ "show": false })).await;
    assert_eq!(r["pane"], "w1:p1", "{r}");
    let typed = herdr.asked("pane.send_input")[0]["text"].as_str().unwrap().to_string();
    assert!(typed.starts_with(purrclaws::sessions::live::told("thclaws")) && typed.contains("--agent thclaws"), "{typed}");
    assert!(typed.contains("zai/glm-4.5"), "{typed}");
}
