//! How a session lives between its messages, over real HTTP, against a herdr that is played at a real socket.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::common::{Server, error};
use async_trait::async_trait;
use herdr_sdk::fake::{self, FakeHerdr};
use purr_engine::{
    Approver, CancellationToken, Engine, Event, Events, Kept, Message, Model, Outcome, Part, Result as EngineResult, Role, Status,
    TerminalCommand, Turn,
};
use purrclaws::chat::Claim;
use purrclaws::core::bus::BusEvent;
use purrclaws::herdr::team_control::talk_in_pane;
use purrclaws::sessions::keep::{self, Keep, Sleep};
use purrclaws::sessions::{home, live};
use purrclaws::testing::{self, ends, until_so};
use purrclaws::workspaces::store::{self, Workspace, WsBot};
use reqwest::Method;
use serde_json::{Value, json};

const A: &str = "11111111-2222-3333-4444-555555555555";
const B: &str = "aaaaaaaa-2222-3333-4444-555555555555";
const NOBODY: &str = "99999999-2222-3333-4444-555555555555";

/// An engine that runs nothing and has a terminal, as thClaws and omp do; what is said there it keeps itself.
struct Terminal(&'static str, Arc<Mutex<Vec<Message>>>);
#[async_trait]
impl Engine for Terminal {
    fn id(&self) -> &'static str {
        self.0
    }
    fn label(&self) -> &'static str {
        self.0
    }
    fn note(&self) -> &'static str {
        ""
    }
    async fn status(&self) -> Status {
        Status { ready: true, text: self.0.into() }
    }
    async fn models(&self) -> EngineResult<Vec<Model>> {
        Ok(vec![])
    }
    fn run(&self, turn: Turn, _: Arc<dyn Approver>, _: CancellationToken) -> Events {
        // a turn that takes a moment and says nothing
        self.1.lock().unwrap().push(say(Role::User, &turn.prompt));
        Box::pin(futures::StreamExt::flat_map(futures::stream::once(tokio::time::sleep(Duration::from_millis(300))), move |()| {
            let id = turn.resume.clone().unwrap_or_else(purr_engine::new_session_id);
            futures::stream::iter([
                Event::Session { id, model: None, version: String::new() },
                Event::Done(Outcome::ok(Default::default(), 1)),
            ])
        }))
    }
    async fn sessions(&self, _: Option<&Path>, _: usize) -> Vec<Kept> {
        vec![]
    }
    async fn history(&self, _: &str) -> Option<Vec<Message>> {
        Some(self.1.lock().unwrap().clone())
    }
    async fn fork(&self, _: &str) -> EngineResult<String> {
        Ok(purr_engine::new_session_id())
    }
    fn terminal(&self, _: &Path, session: Option<&str>, model: Option<&str>) -> Option<TerminalCommand> {
        let mut argv = vec![self.0.to_string(), "--model".into(), model.unwrap_or("zai/glm-5.4").into()];
        argv.extend(session.into_iter().flat_map(|s| ["--resume".to_string(), s.into()]));
        Some(TerminalCommand { argv, env: BTreeMap::new() })
    }
}

#[derive(Default, Clone)]
struct Pane {
    cwd: String,
    argv: Vec<String>,
    screen: String,
    typed: Vec<String>,
}
/// A herdr with panes that can be opened, typed into and closed.
#[derive(Clone, Default)]
struct Panes(Arc<Mutex<BTreeMap<String, Pane>>>);
impl Panes {
    fn at(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, Pane>> {
        self.0.lock().unwrap()
    }
    fn put(&self, id: &str, engine: &str, session: &str, cwd: &str, screen: &str) {
        let argv = [engine, "--resume", session].map(String::from).into();
        self.at().insert(id.into(), Pane { cwd: cwd.into(), argv, screen: screen.into(), typed: vec![] });
    }
    fn screen(&self, id: &str, screen: &str) {
        self.at().get_mut(id).unwrap().screen = screen.into();
    }
    fn typed(&self, id: &str) -> Vec<String> {
        self.at()[id].typed.clone()
    }
    fn start(&self, s: &Server, name: &str) -> FakeHerdr {
        let h = FakeHerdr::start(&s.app.settings.home.join(".config/herdr"), name);
        let shown = |id: &str, p: &Pane| json!({ "pane_id": id, "terminal_id": id, "workspace_id": id.split(':').next(), "cwd": p.cwd, "agent_status": "unknown" });
        let gone = |p: &Value| fake::error("pane_not_found", &format!("pane {} not found", p["pane_id"]));
        let id = |p: &Value| p["pane_id"].as_str().unwrap_or_default().to_string();
        h.on("agent.list", |_| fake::result(json!({ "agents": [] })));
        h.on("agent.prompt", |_| fake::error("agent_not_found", "agent target not found"));
        h.on("workspace.list", |_| fake::result(json!({ "workspaces": [] })));
        let me = self.clone();
        h.on("pane.list", move |_| fake::result(json!({ "panes": me.at().iter().map(|(i, p)| shown(i, p)).collect::<Vec<_>>() })));
        let me = self.clone();
        h.on("pane.get", move |p| me.at().get(&id(p)).map_or_else(|| gone(p), |x| fake::result(json!({ "pane": shown(&id(p), x) }))));
        let me = self.clone();
        h.on("pane.process_info", move |p| {
            let Some(x) = me.at().get(&id(p)).cloned() else { return gone(p) };
            let (pid, argv) = if x.argv.is_empty() { (1, vec!["/bin/sh".to_string()]) } else { (2, x.argv) };
            fake::result(json!({ "process_info": { "pane_id": id(p), "shell_pid": 1, "foreground_processes": [{ "pid": pid, "name": argv[0], "argv": argv, "cwd": x.cwd }] } }))
        });
        let me = self.clone();
        h.on("pane.read", move |p| me.at().get(&id(p)).map_or_else(|| gone(p), |x| fake::result(json!({ "read": { "text": x.screen } }))));
        let me = self.clone();
        h.on("pane.close", move |p| me.at().remove(&id(p)).map_or_else(|| gone(p), |_| fake::result(json!({ "type": "ok" }))));
        let me = self.clone();
        h.on("workspace.create", move |p| {
            let mut all = me.at();
            let new = format!("w{}:p1", all.len() + 1);
            let pane = Pane { cwd: p["cwd"].as_str().unwrap().into(), ..Default::default() };
            let root = shown(&new, &pane);
            all.insert(new, pane);
            fake::result(json!({ "workspace": { "workspace_id": root["workspace_id"] }, "root_pane": root }))
        });
        for (method, field) in [("pane.send_input", "text"), ("pane.send_text", "text"), ("pane.send_keys", "keys")] {
            let me = self.clone();
            h.on(method, move |p| {
                let mut all = me.at();
                let Some(x) = all.get_mut(&id(p)) else { return gone(p) };
                let what = p[field].as_str().map_or_else(|| p[field].to_string(), String::from);
                if x.argv.is_empty() && what.contains(" --resume ") {
                    // the shell runs it: the program is what stands behind the pipe
                    let words: Vec<&str> = what.split(' ').collect();
                    let from = words.iter().position(|w| ["thclaws", "omp"].contains(w)).unwrap();
                    x.argv = words[from..].iter().map(|w| w.to_string()).collect();
                }
                x.typed.push(if method == "pane.send_input" { format!("{what}⏎") } else { what });
                fake::result(json!({ "type": "ok" }))
            });
        }
        h
    }
}

const PROMPT: &str = "thClaws 0.162.0 (x) — model: zai/glm-5.4 · permissions: ask · session: x\n[tokens: 3in/8out]\n❯ ";
const ASKS: &str = "[approval] Bash input={\"command\":\"ls\"}\n  ⠙ Bash (ls)  5s\n";

struct Stage {
    s: Server,
    panes: Panes,
    herdr: FakeHerdr,
    cwd: String,
}
impl std::ops::Deref for Stage {
    type Target = Server;
    fn deref(&self) -> &Server {
        &self.s
    }
}
fn transcript(s: &Server, id: &str, engine: &str, last: Value) -> String {
    let cwd = s.app.settings.home.join("shop");
    std::fs::create_dir_all(&cwd).unwrap();
    let cwd = home::real(&cwd);
    let f = home::transcript(&s.app, &cwd, id);
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    let lines = [
        json!({ "type": "engine-session", "engine": engine, "session": id, "cwd": cwd, "at": 1000 }),
        json!({ "type": "user", "uuid": "u1", "at": 1000, "message": { "role": "user", "content": [{ "type": "text", "text": "Tidy up" }] } }),
        last,
    ];
    std::fs::write(&f, lines.map(|l| format!("{l}\n")).concat()).unwrap();
    cwd.to_string_lossy().into_owned()
}
fn answered() -> Value {
    json!({ "type": "assistant", "uuid": "a1", "at": 2000, "message": { "role": "assistant", "model": "zai/glm-5.3", "content": [{ "type": "text", "text": "yes" }] } })
}
fn say(role: Role, text: &str) -> Message {
    Message { id: String::new(), role, model: Some("zai/glm-5.4".into()), at: Some(3000), parts: vec![Part::Text(text.into())] }
}
async fn alone() -> (Server, String) {
    let s = Server::start().await;
    let said = || Arc::new(Mutex::new(vec![say(Role::User, "Tidy up"), say(Role::Assistant, "yes")]));
    s.app.engines.add(Arc::new(Terminal("thclaws", said())));
    s.app.engines.add(Arc::new(Terminal("omp", said())));
    transcript(&s, B, "omp", answered());
    let cwd = transcript(&s, A, "thclaws", answered());
    (s, cwd)
}
async fn stage() -> Stage {
    let (s, cwd) = alone().await;
    let panes = Panes::default();
    let herdr = panes.start(&s, "demo");
    Stage { s, panes, herdr, cwd }
}
async fn get(s: &Server, id: &str, what: &str) -> Value {
    let r = s.get(&format!("/api/sessions/{id}/{what}")).await;
    assert_eq!(r.status(), 200, "{what}");
    r.json().await.unwrap()
}
async fn post(s: &Server, id: &str, what: &str, body: Value) -> reqwest::Response {
    s.ask(Method::POST, &format!("/api/sessions/{id}/{what}"), &[("content-type", "application/json")], Some(&body.to_string())).await
}
async fn ok(s: &Server, id: &str, what: &str, body: Value) -> Value {
    let r = post(s, id, what, body).await;
    let (status, v) = (r.status(), r.json::<Value>().await.unwrap());
    assert_eq!(status, 200, "{what}: {v}");
    v
}

#[tokio::test]
async fn without_herdr_every_route_has_an_answer() {
    let (s, _) = alone().await;
    assert_eq!(get(&s, A, "writer").await, json!({ "writer": null }));
    assert_eq!(get(&s, A, "ask").await, json!({ "ask": null }));
    assert_eq!(
        get(&s, A, "status").await,
        json!({ "kind": "turn", "engine": null, "dest": null, "model": null, "creds": [], "ctx": null, "at": null })
    );
    let h = get(&s, A, "health?lines=5").await;
    assert_eq!((h["level"].as_str(), h["checks"].as_array().unwrap().len(), h.get("screen")), (Some("ok"), 2, None));
    assert_eq!(ok(&s, A, "release", json!({})).await, json!({ "released": "free", "note": "no herdr pane holds this session" }));
    assert_eq!(s.get("/api/session-states").await.json::<Value>().await.unwrap(), json!([]));
    assert_eq!(s.get("/api/keep").await.json::<Value>().await.unwrap(), json!({}));
    let no = async |id, what, body| error(post(&s, id, what, body).await).await;
    assert_eq!(no(A, "send", json!({ "text": " " })).await, (400, "empty".into()));
    assert_eq!(no(A, "send", json!({ "text": "hi" })).await, (409, "not live".into()));
    assert_eq!(no(A, "ask", json!({ "choose": 1 })).await, (409, "the pane is not waiting at a menu (anymore)".into()));
    assert_eq!(no(A, "open-herdr", json!({})).await, (409, "this session is not running in herdr (use Fork → run in herdr)".into()));
    for (what, body) in [("summon", json!({})), ("keep", json!({ "sleep": "longrun" }))] {
        assert_eq!(no(A, what, body.clone()).await, (409, "no herdr session is running, and the default one did not start".into()));
        assert_eq!(no(NOBODY, what, body).await, (404, "no such session".into()));
    }
    assert_eq!(no(A, "fork-herdr", json!({})).await, (409, "no herdr session is running".into()));
    assert_eq!(no(A, "fork-herdr", json!({ "hsession": "x" })).await.1, "herdr session \"x\" is not running: start it in herdr first");
    assert!(no(A, "fork-herdr", json!({ "target": "other:x" })).await.1.starts_with("another machine (other:x): "));
    assert_eq!(s.get("/api/sessions").await.json::<Value>().await.unwrap().as_array().unwrap().len(), 2, "no copy was left behind");
    assert_eq!(s.get("/api/sessions/not-an-id/writer").await.status(), 404);
}

#[tokio::test]
async fn a_key_press_in_the_line_is_not_typed() {
    let s = stage().await;
    std::fs::write(&s.app.settings.glm_key_file, "made-up-key-123\n").unwrap();
    // a team file is often somebody else's, and its model goes into the line
    let thclaws = Some("thclaws".into());
    let bot = WsBot {
        id: "m".into(),
        name: "m".into(),
        cwd: s.cwd.clone(),
        engine: thclaws,
        model: Some("zai/x\u{3}id".into()),
        ..Default::default()
    };
    let team = Workspace { id: "t".into(), name: "t".into(), kind: "team".into(), bots: vec![bot], ..Default::default() };
    store::save(&s.app, &team).unwrap();
    let (status, why) = error(post(&s, A, "summon", json!({ "show": false })).await).await;
    assert!(status == 400 && why.contains("control character"), "{status} {why}");
    assert!(s.herdr.asked("workspace.create").is_empty() && s.herdr.asked("pane.send_input").is_empty());
}

#[tokio::test]
async fn awake_asleep_and_who_writes() {
    let s = stage().await;
    std::fs::write(&s.app.settings.glm_key_file, "made-up-key-123\n").unwrap();
    let mut heard = s.app.bus.subscribe();
    let v = ok(&s, A, "summon", json!({ "show": false, "quietMin": 60 })).await;
    assert_eq!(v, json!({ "summoned": "new", "hsession": "demo", "pane": "w1:p1", "workspace": "w1", "sessionId": A, "sleep": "longrun" }));
    assert_eq!(heard.try_recv().unwrap(), BusEvent::Agents { ids: vec![A.into()] }, "and no turn is told");
    // what was typed: no key in it, the session's own model, and the question the folder's permission says
    let line = s.panes.typed("w1:p1")[0].clone();
    assert!(
        line.starts_with(&format!("{}sh -c ", purrclaws::sessions::live::told("thclaws")))
            && line.ends_with(&format!(" thclaws --model zai/glm-5.3 --resume {A} --permission-mode ask⏎")),
        "{line}"
    );
    assert!(!line.contains("made-up-key"));
    let pipe = line.split(' ').find(|w| w.contains("/handover/")).unwrap();
    let read = ends("the reading of the pipe", tokio::fs::read_to_string(pipe.to_string())).await.unwrap();
    // a ticket for the model in place of the key, good while the pane is open
    let ticket = read.strip_prefix("export ZAI_API_KEY=").unwrap().trim_end().to_string();
    assert!(ticket.starts_with("pbm_"), "{read}");
    assert!(s.app.tickets.find(&s.app, &ticket).await.is_ok());
    assert_eq!(s.herdr.asked("workspace.create"), [json!({ "cwd": s.cwd, "label": "shop", "focus": false })]);

    assert_eq!(get(&s, A, "writer").await, json!({ "writer": { "by": "herdr", "pane": "w1:p1", "hsession": "demo" } }));
    let k = get(&s, A, "keep").await;
    assert_eq!((&k["sleep"], &k["keep"]["quietMin"], &k["live"]["pane"]), (&json!("longrun"), &json!(60), &json!("w1:p1")));
    // a turn is refused, and says who has it
    let r = s
        .ask(
            Method::POST,
            "/api/turn",
            &[("content-type", "application/json")],
            Some(&json!({ "prompt": "hi", "cwd": s.cwd, "sessionId": A }).to_string()),
        )
        .await;
    assert_eq!(error(r).await, (409, "this session is being written by herdr pane w1:p1".into()));
    // once more: that pane, not a second one
    assert_eq!(ok(&s, A, "summon", json!({ "show": false })).await["summoned"], "already");
    assert_eq!(keep::of(&s.app, A).unwrap().quiet_min, Some(60), "not said: it stays");

    s.panes.screen("w1:p1", "❯ go\n  ⠙ Thinking (2s)");
    assert_eq!(
        error(post(&s, A, "release", json!({})).await).await,
        (409, "herdr pane w1:p1 is working: wait for it to finish, or stop it there".into())
    );
    s.panes.screen("w1:p1", PROMPT);
    assert_eq!(ok(&s, A, "release", json!({})).await, json!({ "released": "closed", "hsession": "demo", "pane": "w1:p1" }));
    assert_eq!((get(&s, A, "writer").await, keep::of(&s.app, A)), (json!({ "writer": null }), None));
    assert!(s.app.tickets.find(&s.app, &ticket).await.is_err());
    assert!(!s.app.chat.is_busy(A));
}

#[tokio::test]
async fn what_waking_refuses() {
    let s = stage().await;
    let no = async |id, body| error(post(&s, id, "summon", body).await).await;
    let claim = Claim::take(&s.app, A).unwrap();
    assert_eq!(no(A, json!({})).await, (409, "a chat turn is running: wake it when it ends".into()));
    drop(claim);
    // an engine that is not here, or has no terminal
    transcript(&s, NOBODY, "fake", answered());
    assert!(no(NOBODY, json!({})).await.1.ends_with("has no terminal of its own: this session goes on in the chat only"));
    // a session whose first turn failed: the engine has nothing to open
    s.app.engines.add(Arc::new(Terminal("omp", Arc::default())));
    assert_eq!(no(B, json!({})).await, (409, "omp has nothing of this session yet: write to it here first".into()));
    // the folder is gone
    std::fs::remove_dir_all(&s.cwd).unwrap();
    assert_eq!(no(A, json!({})).await, (404, format!("no such folder: {}", s.cwd)));
    assert!(!s.app.chat.is_busy(A) && s.panes.at().is_empty());
}

#[tokio::test]
async fn how_it_sleeps() {
    let s = stage().await;
    let v = ok(&s, A, "keep", json!({ "sleep": "short" })).await;
    assert_eq!((&v["sleep"], &v["keep"]["cwd"], &v["fallback"]), (&json!("short"), &json!(s.cwd), &json!("adhoc")));
    assert_eq!(v["keep"].as_object().unwrap().len(), 3);
    assert_eq!(
        error(post(&s, A, "keep", json!({ "sleep": "forever" })).await).await,
        (400, "sleep must be one of adhoc, short, longrun, or null".into())
    );
    let v = ok(&s, A, "keep", json!({ "sleep": "longrun", "quietMin": 0 })).await;
    assert_eq!((&v["keep"]["state"], &v["live"]["pane"], v["keep"].get("quietMin")), (&json!("waking"), &json!("w1:p1"), None));
    // back to one message at a time: its pane is closed, and nothing of the long run stays
    s.panes.screen("w1:p1", PROMPT);
    let v = ok(&s, A, "keep", json!({ "sleep": "adhoc" })).await;
    assert_eq!((v["keep"].as_object().unwrap().len(), &v["live"], s.panes.at().len()), (3, &Value::Null, 0));
    assert_eq!(ok(&s, A, "keep", json!({ "sleep": null })).await["chosen"], Value::Null);
    assert!(keep::all(&s.app).is_empty());
}

#[tokio::test]
async fn a_message_goes_where_the_session_runs() {
    let s = stage().await;
    s.panes.put("w1:p1", "thclaws", A, &s.cwd, PROMPT);
    assert_eq!(
        ok(&s, A, "send", json!({ "text": " run the tests ", "origin": "human", "via": "web" })).await,
        json!({ "sent": true, "to": "herdr w1:p1" })
    );
    ok(&s, A, "send", json!({ "text": "one\ntwo\u{1b}[201~" })).await;
    assert_eq!(s.panes.typed("w1:p1"), ["run the tests⏎", "\u{1b}[200~one\ntwo[201~\u{1b}[201~", "[\"Enter\"]"]);
    // at a question it would be the answer; while it works it would wait there for the next question
    let no = async || error(post(&s, A, "send", json!({ "text": "yes" })).await).await;
    s.panes.screen("w1:p1", ASKS);
    assert_eq!(no().await, (409, "it waits at a question in its pane: answer that first".into()));
    s.panes.screen("w1:p1", "❯ go\n  ⠙ Thinking (2s)");
    assert!(no().await.1.starts_with("it is working, and thClaws takes no message"));
    assert_eq!(s.panes.typed("w1:p1").len(), 3);
    let all: Value = s.get("/api/sessions").await.json().await.unwrap();
    assert!(all.as_array().unwrap().iter().any(|r| r["sessionId"] == A && r["humanAt"].is_u64()));
}

#[tokio::test]
async fn two_at_once() {
    let s = stage().await;
    // two people press Wake: one pane, and both are told of it
    let wake = || ok(&s, A, "summon", json!({ "show": false }));
    let (a, b) = tokio::join!(wake(), wake());
    let mut both = [a["summoned"].as_str().unwrap(), b["summoned"].as_str().unwrap()];
    both.sort();
    assert_eq!((both, &a["pane"], s.panes.at().len()), (["already", "new"], &b["pane"], 1));
    s.panes.screen("w1:p1", PROMPT);
    ok(&s, A, "release", json!({})).await;
    // one wakes it, one puts it to sleep: whoever comes last has it, and nothing is awake that nobody knows of
    for _ in 0..5 {
        tokio::join!(post(&s, A, "summon", json!({ "show": false })), post(&s, A, "release", json!({})));
        assert_eq!(s.panes.at().len(), usize::from(keep::of(&s.app, A).is_some()));
        ok(&s, A, "release", json!({})).await;
        assert!(s.panes.at().is_empty() && keep::of(&s.app, A).is_none());
    }

    // two messages: the second one is not typed into the work of the first
    s.panes.put("w1:p1", "thclaws", A, &s.cwd, PROMPT);
    purrclaws::herdr::panes::invalidate(&s.app);
    let panes = s.panes.clone();
    tokio::spawn(async move {
        while panes.typed("w1:p1").is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        tokio::time::sleep(Duration::from_millis(120)).await;
        panes.screen("w1:p1", "❯ go\n  ⠙ Thinking (0s)");
    });
    let (a, b) = tokio::join!(post(&s, A, "send", json!({ "text": "one" })), post(&s, A, "send", json!({ "text": "two" })));
    let mut codes = [a.status().as_u16(), b.status().as_u16()];
    codes.sort();
    assert_eq!((codes, s.panes.typed("w1:p1").len()), ([200, 409], 1));
}

#[tokio::test]
async fn no_key_hides_in_a_message() {
    let s = stage().await;
    s.panes.put("w1:p1", "thclaws", A, &s.cwd, PROMPT);
    ok(&s, A, "send", json!({ "text": "a\u{3}\tb\u{1b}[A" })).await;
    ok(&s, A, "send", json!({ "text": "c\rreboot" })).await;
    assert_eq!(s.panes.typed("w1:p1"), ["a b[A⏎", "\u{1b}[200~c\nreboot\u{1b}[201~", "[\"Enter\"]"]);
    assert_eq!(error(post(&s, A, "send", json!({ "text": "\u{3}\u{4}" })).await).await, (400, "empty".into()));
    s.panes.screen("w1:p1", "[agent asks]: Which?\n  ⠙ AskUserQuestion  5s\n");
    let answer = ends("the wait for the pane", post(&s, A, "ask", json!({ "choose": 1, "text": "x\u{3}y" }))).await;
    assert_eq!(answer.status(), 409, "the played pane goes on asking");
    assert_eq!(s.panes.typed("w1:p1").last().unwrap(), "xy⏎");
    // its program ended a moment ago: a message would be a command
    let gone = live::agent(&s.app, A, false).await.unwrap();
    s.panes.at().get_mut("w1:p1").unwrap().argv.clear();
    let before = s.panes.typed("w1:p1").len();
    let e = live::type_into(&s.app, &gone, "reboot").await.unwrap_err();
    assert_eq!((e.status.as_u16(), e.message.as_str()), (409, "its program in herdr w1:p1 has ended: wake it again"));
    assert_eq!(s.panes.typed("w1:p1").len(), before);
}

#[tokio::test]
async fn a_pane_with_only_a_shell_gets_no_message() {
    let s = stage().await;
    ok(&s, A, "summon", json!({ "show": false })).await;
    // the program has not come up: the pane is a shell, and a message would run as a command
    s.panes.at().get_mut("w1:p1").unwrap().argv.clear();
    purrclaws::herdr::panes::invalidate(&s.app);
    assert_eq!(get(&s, A, "writer").await["writer"]["by"], "herdr", "still held: it is on its way");
    let (status, why) = error(post(&s, A, "send", json!({ "text": "reboot" })).await).await;
    assert_eq!((status, why.as_str()), (409, "it is still starting in herdr w1:p1: send it again in a moment"));
    assert_eq!(s.panes.typed("w1:p1").len(), 1);
}

#[tokio::test]
async fn a_question_is_shown_and_answered_once() {
    let s = stage().await;
    s.panes.put("w1:p1", "thclaws", A, &s.cwd, ASKS);
    let v = get(&s, A, "ask").await;
    assert_eq!(
        (&v["pane"], &v["hsession"], &v["ask"]["question"]),
        (&json!("w1:p1"), &json!("demo"), &json!(["[approval] Bash", "command: ls"]))
    );
    assert_eq!(error(post(&s, A, "ask", json!({ "choose": 7 })).await).await, (400, "no choice 7 on this menu".into()));
    assert_eq!(post(&s, A, "ask", json!({ "several": [] })).await.status(), 422);
    let h = get(&s, A, "health?lines=1").await;
    assert_eq!((&h["level"], &h["pane"], &h["screen"]), (&json!("bad"), &json!("w1:p1"), &json!(["  ⠙ Bash (ls)  5s"])));
    let states: Value = s.get("/api/session-states").await.json().await.unwrap();
    assert_eq!(states, json!([{ "session": A, "state": "need", "bot": "shop", "cwd": s.cwd, "pane": "w1:p1", "hsession": "demo" }]));

    // two people press at once: one answer goes in, and who only looks sees what comes after it
    let (one, two) = tokio::join!(post(&s, A, "ask", json!({ "choose": 1 })), async {
        // the first is under way, and the pane takes its time: until the second is refused
        until_so("the first answer is typed", || s.panes.typed("w1:p1").iter().any(|t| t == "y⏎")).await;
        let refused = async {
            let r = post(&s, A, "ask", json!({ "choose": 1 })).await;
            s.panes.screen("w1:p1", &format!("{ASKS}y\n  ✓ Bash (ls)  6s\nDone.\n❯"));
            r
        };
        tokio::join!(refused, get(&s, A, "ask"))
    });
    assert_eq!(one.json::<Value>().await.unwrap(), json!({ "did": "choose 1", "label": "Yes", "pane": "w1:p1" }));
    assert_eq!(error(two.0).await, (409, "another answer to this menu is on its way".into()));
    assert_eq!(two.1, json!({ "ask": null }));
    assert_eq!(s.panes.typed("w1:p1"), ["[\"ctrl+u\"]", "y⏎"]);

    s.panes.screen("w1:p1", ASKS);
    assert_eq!(ok(&s, A, "ask", json!({ "cancel": true })).await, json!({ "did": "cancel", "pane": "w1:p1" }));
    assert_eq!(s.panes.typed("w1:p1").last().unwrap(), "n⏎");
}

#[tokio::test]
async fn what_was_said_in_the_pane_is_in_the_chat() {
    let s = stage().await;
    let there: Arc<Mutex<Vec<Message>>> = Arc::default();
    s.app.engines.add(Arc::new(Terminal("thclaws", there.clone())));
    *there.lock().unwrap() =
        vec![say(Role::User, "Tidy up"), say(Role::Assistant, "yes"), say(Role::User, "And the shelves?"), say(Role::Assistant, "Done.")];
    s.panes.put("w1:p1", "thclaws", A, &s.cwd, PROMPT);
    ok(&s, A, "release", json!({})).await;
    let texts = async || {
        let all: Value = s.get(&format!("/api/sessions/{A}")).await.json().await.unwrap();
        all.as_array().unwrap().iter().map(|m| m["blocks"][0]["text"].as_str().unwrap().to_string()).collect::<Vec<_>>()
    };
    assert_eq!(texts().await, ["Tidy up", "yes", "And the shelves?", "Done."]);
    // nothing twice
    assert_eq!(purrclaws::sessions::catch_up::session(&s.app, A).await, 0);
    assert_eq!(texts().await.len(), 4);
    // a turn that runs is the only writer
    there.lock().unwrap().push(say(Role::User, "more"));
    let _turn = Claim::take(&s.app, A).unwrap();
    assert_eq!(purrclaws::sessions::catch_up::session(&s.app, A).await, 0);
}

#[tokio::test]
async fn why_it_does_not_answer() {
    let s = stage().await;
    let failed = "The key has no quota left right now (429): try again later, or with a smaller model. It says: Insufficient balance or no resource package. Please recharge.";
    transcript(
        &s,
        A,
        "thclaws",
        json!({ "type": "assistant", "at": 1_798_632_862_859u64, "isApiErrorMessage": true, "message": { "role": "assistant", "content": [{ "type": "text", "text": failed }] } }),
    );
    let h = get(&s, A, "health").await;
    let q = &h["checks"][0];
    assert_eq!(
        (&h["level"], &q["key"], &q["text"]),
        (&json!("bad"), &json!("quota"), &json!("no balance left on this key: top it up at z.ai"))
    );
    assert_eq!((&q["at"], &q["from"]), (&json!("2026-12-30T12:14:22.859Z"), &json!("transcript")));
    s.panes.put("w1:p1", "omp", B, &s.cwd, " x\n π > ◉ GLM-5.4 > 📁 ~/shop > $0.01 ▶─75%───╎─┃───1M─\n╰─");
    purrclaws::herdr::panes::invalidate(&s.app);
    let h = get(&s, B, "health").await;
    let c = h["checks"].as_array().unwrap().iter().find(|c| c["key"] == "context").unwrap();
    assert_eq!((&h["level"], &c["text"]), (&json!("warn"), &json!("75% (750k of 1000k)")));
    let st = get(&s, B, "status").await;
    assert_eq!((&st["kind"], &st["lines"]), (&json!("pane"), &json!(["π > ◉ GLM-5.4 > 📁 ~/shop > $0.01 > ctx 75%"])));
}

#[tokio::test]
async fn a_copy_in_herdr() {
    let s = stage().await;
    let v = ok(&s, B, "fork-herdr", json!({ "target": "testbox:demo", "show": false })).await;
    let new = v["sessionId"].as_str().unwrap();
    assert!(new != B && v["pane"] == "w1:p1");
    assert!(s.panes.typed("w1:p1")[0].contains(&format!("--resume {new} --approval-mode always-ask")));
    assert_eq!(s.herdr.asked("workspace.create")[0]["label"], "shop fork");
    assert_eq!(get(&s, B, "writer").await["writer"], Value::Null, "the original has no new writer");
    // the keeper brings it back after a restart, as it does a long run; "back to chat" ends that
    let k = keep::of(&s.app, new).unwrap();
    assert_eq!((k.sleep, k.hsession.as_deref(), k.pane.as_deref()), (Sleep::Longrun, Some("demo"), Some("w1:p1")));
    assert!(k.cwd.as_deref().is_some_and(|c| c == s.cwd));
    ok(&s, new, "release", json!({})).await;
    assert_eq!(keep::of(&s.app, new), None);
    let all: Value = s.get("/api/sessions").await.json().await.unwrap();
    assert!(all.as_array().unwrap().iter().any(|r| r["sessionId"] == new && r["customTitle"] == "Tidy up (herdr)"));
}

#[tokio::test]
async fn its_own_pane_again() {
    let s = stage().await;
    let shell = |cwd: &str| Pane { cwd: cwd.into(), ..Default::default() };
    s.panes.at().insert("w1:p1".into(), shell(&s.cwd));
    s.panes.at().insert("w2:p1".into(), shell("/elsewhere"));
    s.panes.put("w3:p1", "omp", B, &s.cwd, "");
    let wake = async |pane: &str| {
        let how = live::Wake { hsession: Some("demo".into()), pane: Some(pane.into()), ..Default::default() };
        let at = live::wake(&s.app, A, how).await.unwrap().pane;
        live::sleep(&s.app, A).await.unwrap();
        at
    };
    // somebody else's folder, one where something runs, one that is gone: a new pane
    for pane in ["w2:p1", "w3:p1", "w9:p1"] {
        assert_eq!(wake(pane).await, "w4:p1", "{pane}");
    }
    assert_eq!(wake("w1:p1").await, "w1:p1");
}

#[tokio::test]
async fn a_person_sees_only_what_is_theirs() {
    let s = stage().await;
    // the keeper's list is for admins; the fence stays closed: a person's own folder never opens in a pane
    let theirs = s.app.settings.home.join("shop/.purrbot-users/ann/x");
    std::fs::create_dir_all(&theirs).unwrap();
    let e = live::command(&s.app, "thclaws", &theirs.to_string_lossy(), A).await.unwrap_err();
    assert_eq!((e.status.as_u16(), e.message.starts_with("this is ann's chat folder")), (403, true));
    keep::set(&s.app, A, Some(Keep { sleep: Sleep::Longrun, ..Default::default() })).unwrap();
    for path in ["/api/keep", "/api/session-states"] {
        assert_eq!(s.ask(Method::GET, path, &[crate::common::REMOTE], None).await.status(), 401, "{path}");
    }
}

/// A team of one, `alpha`, whose folder is the one the session lives in; `said` is what its engine has of every talk.
fn team_in(s: &Stage, said: &Arc<Mutex<Vec<Message>>>) {
    s.app.engines.add(Arc::new(Terminal("thclaws", said.clone())));
    let bot = WsBot { id: "alpha".into(), name: "Alpha".into(), cwd: s.cwd.clone(), engine: Some("thclaws".into()), ..Default::default() };
    store::save(&s.app, &Workspace { id: "demo-team".into(), name: "Demo".into(), bots: vec![bot], ..Default::default() }).unwrap();
}
async fn post_to(s: &Server, path: &str, body: Value) -> Value {
    let r = s.ask(Method::POST, path, &[("content-type", "application/json")], Some(&body.to_string())).await;
    let (status, v) = (r.status(), r.json::<Value>().await.unwrap());
    assert_eq!(status, 200, "{path}: {v}");
    v
}
async fn read(s: &Server, path: &str) -> Value {
    s.get(path).await.json().await.unwrap()
}
/// The program in `w1:p1` takes the `n`th thing typed there and works.
async fn takes(s: &Stage, n: usize) -> String {
    until_so("it is typed into the pane", || s.panes.typed("w1:p1").len() >= n).await;
    s.panes.screen("w1:p1", "❯ go\n  ⠙ Thinking (2s)");
    s.panes.typed("w1:p1")[n - 1].clone()
}
/// It says `words` about what it was given, and waits at its prompt again.
fn says(s: &Stage, said: &Arc<Mutex<Vec<Message>>>, typed: &str, words: &str) {
    said.lock().unwrap().extend([say(Role::User, typed), say(Role::Assistant, words)]);
    s.panes.screen("w1:p1", PROMPT);
}
async fn answers(s: &Stage, said: &Arc<Mutex<Vec<Message>>>, n: usize, words: &str) -> String {
    let typed = takes(s, n).await;
    says(s, said, &typed, words);
    typed
}

#[tokio::test]
async fn tasks_are_typed_into_the_members_pane_one_at_a_time() {
    let s = stage().await;
    let said = Arc::new(Mutex::new(vec![]));
    team_in(&s, &said);
    s.panes.put("w1:p1", "thclaws", A, &s.cwd, PROMPT);
    let run = async |title: &str| {
        let t = post_to(&s, "/api/tasks", json!({ "workspace": "demo-team", "bot": "alpha", "title": title, "run": true })).await;
        format!("/api/tasks/{}", t["id"].as_str().unwrap())
    };
    let done = async |path: String| {
        let t = testing::until(&path, async || Some(read(&s, &path).await).filter(|t| t["status"] != "doing")).await;
        assert_eq!((t["status"].as_str(), t["sessionId"].as_str()), (Some("done"), Some(A)), "{t:#}");
        t["result"].clone()
    };
    let first = run("count").await;
    // thClaws takes pasted lines and then Enter: two entries for each message
    let typed = takes(&s, 2).await;
    assert!(s.panes.typed("w1:p1")[0].contains("Task from you") && typed.contains("Enter"));
    // The second one tries again every second, half a second after the first one looks: it would get its words in between
    // the answer and the look at it, and the first task would report what the second one was told.
    tokio::time::sleep(Duration::from_millis(500)).await;
    let second = run("sort").await;
    tokio::time::sleep(Duration::from_millis(700)).await;
    says(&s, &said, "count", "Report one");
    answers(&s, &said, 4, "Report two").await;
    assert_eq!((done(first).await, done(second).await), (json!("Report one"), json!("Report two")));
    assert!(s.panes.typed("w1:p1")[2].contains(": sort"));
    assert_eq!(s.panes.at().len(), 1, "no second pane");
}

#[tokio::test]
async fn a_room_asks_the_talk_in_the_pane_and_tells_it_the_room() {
    let s = stage().await;
    let said = Arc::new(Mutex::new(vec![]));
    team_in(&s, &said);
    s.panes.put("w1:p1", "thclaws", A, &s.cwd, PROMPT);
    let made = post_to(&s, "/api/rooms", json!({ "workspace": "demo-team", "members": ["alpha"], "name": "Desk" })).await;
    let path = format!("/api/rooms/{}", made["id"].as_str().unwrap());
    let answered = async |n: usize| {
        testing::until(&path, async || Some(read(&s, &path).await).filter(|r| r["messages"].as_array().unwrap().len() >= n)).await
    };
    post_to(&s, &format!("{path}/messages"), json!({ "text": "good morning" })).await;
    let typed = answers(&s, &said, 1, "Morning").await;
    assert!(typed.contains("You are Alpha in the purrclaws room \"Desk\"") && typed.contains("good morning"), "{typed}");
    let r = answered(2).await;
    assert_eq!((r["messages"][1]["text"].as_str(), r["sessions"]["alpha"].as_str()), (Some("Morning"), Some(A)), "{r:#}");
    // it has heard the room: only what is new, and which room it is
    post_to(&s, &format!("{path}/messages"), json!({ "text": "and now?" })).await;
    // thClaws takes pasted lines and then Enter: two entries for each message
    let typed = answers(&s, &said, 3, "Still here").await;
    assert!(typed.contains("In the purrclaws room \"Desk\".") && typed.contains("and now?") && !typed.contains("good morning"), "{typed}");
    assert_eq!(answered(4).await["messages"][3]["text"], "Still here");
}

#[tokio::test]
async fn two_rooms_of_one_talk_wait_for_each_other_after_its_pane_closed() {
    let s = stage().await;
    let said = Arc::new(Mutex::new(vec![]));
    team_in(&s, &said);
    s.panes.put("w1:p1", "thclaws", A, &s.cwd, PROMPT);
    let answered = async |path: &str, n: usize| {
        testing::until(path, async || Some(read(&s, path).await).filter(|r| r["messages"].as_array().unwrap().len() >= n)).await
    };
    let mut rooms = vec![];
    for (name, typed) in [("Desk", 1), ("Yard", 3)] {
        let made = post_to(&s, "/api/rooms", json!({ "workspace": "demo-team", "members": ["alpha"], "name": name })).await;
        let path = format!("/api/rooms/{}", made["id"].as_str().unwrap());
        post_to(&s, &format!("{path}/messages"), json!({ "text": "hello" })).await;
        answers(&s, &said, typed, "Hello").await;
        assert_eq!(answered(&path, 2).await["sessions"]["alpha"], A);
        rooms.push(path);
    }
    s.panes.at().remove("w1:p1");
    purrclaws::herdr::panes::invalidate(&s.app);
    for path in &rooms {
        post_to(&s, &format!("{path}/messages"), json!({ "text": "and now?" })).await;
    }
    for path in &rooms {
        let r = answered(path, 4).await;
        assert_eq!(r["messages"][3]["text"], "(no answer)", "{r:#}");
    }
    // the talk is both rooms': a turn says which one speaks
    let asked = format!("{:?}", said.lock().unwrap());
    for name in ["Desk", "Yard"] {
        assert!(asked.contains(&format!("In the purrclaws room \\\"{name}\\\".")), "{asked}");
    }
}

#[tokio::test]
async fn a_pane_is_taken_only_when_it_is_plain_whose_it_is() {
    let s = stage().await;
    team_in(&s, &Default::default());
    let talk = async || {
        purrclaws::herdr::panes::invalidate(&s.app);
        let bot = store::bot(&s.app, "demo-team", "alpha").unwrap();
        talk_in_pane(&s.app, "demo-team", &bot).await
    };
    assert_eq!(talk().await, None, "no pane");
    s.panes.put("w1:p1", "omp", B, &s.cwd, "");
    assert_eq!(talk().await, None, "another engine than the member's");
    s.panes.put("w1:p1", "thclaws", A, &s.cwd, PROMPT);
    assert_eq!(talk().await.as_deref(), Some(A));
    s.panes.put("w2:p1", "thclaws", NOBODY, &s.cwd, PROMPT);
    assert_eq!(talk().await, None, "two talks in the folder");
    s.panes.at().remove("w2:p1");
    let mut w = store::get(&s.app, "demo-team").unwrap();
    w.bots.push(WsBot { id: "beta".into(), name: "Beta".into(), ..w.bots[0].clone() });
    store::save(&s.app, &w).unwrap();
    assert_eq!(talk().await, None, "two members in the folder");
}
