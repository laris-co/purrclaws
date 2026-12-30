//! Behind the fence (the container): a command of an agent asks from this computer too, so that makes nobody the owner.
//! Here is the HTTP side, on a server that is told it has a fence. That the kernel holds it, and that a command cannot read
//! the keys, is tried in the real container: `scripts/proof/fence.sh`.

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{Server, error};
use futures::StreamExt;
use purr_engine::{Approver, CancellationToken, Engine, Event, Events, Outcome, Status, TerminalCommand, Turn, Usage, new_session_id};
use purrclaws::http::{pair, pass};
use purrclaws::workspaces::store::{Workspace, WsBot, save};
use reqwest::Method;
use serde_json::{Value, json};
use tokio::sync::Notify;

const JSON: (&str, &str) = ("content-type", "application/json");

async fn fenced() -> Server {
    let s = Server::start_with(|s| {
        s.fenced = true;
        s.tailnet_users = vec!["owner@example.com".into()];
        s.proxies = vec!["172.19.0.1".into()];
    })
    .await;
    pair::owner_token(&s.app).unwrap();
    s
}
fn bearer(token: &str) -> (&'static str, String) {
    ("authorization", format!("Bearer {token}"))
}
/// The status, with a token or without one.
async fn code(s: &Server, m: Method, path: &str, token: &str, body: Option<Value>) -> u16 {
    let (k, v) = bearer(token);
    let mut h = vec![JSON];
    if !token.is_empty() {
        h.push((k, v.as_str()));
    }
    s.ask(m, path, &h, body.map(|b| b.to_string()).as_deref()).await.status().as_u16()
}

/// What a command could want, and what it needs an owner for.
fn wishes() -> Vec<(Method, &'static str, Option<Value>)> {
    vec![
        (Method::GET, "/api/config", None),
        (Method::PUT, "/api/config", Some(json!({ "engine": "omp" }))),
        (Method::POST, "/api/turn", Some(json!({ "prompt": "x", "cwd": "/", "permissionMode": "bypassPermissions" }))),
        (Method::POST, "/api/approvals/card-1", Some(json!({ "allow": true }))),
        (Method::GET, "/api/approvals", None),
        (Method::GET, "/api/pair", None),
        (Method::POST, "/api/pair", Some(json!({ "renew": true }))),
        (Method::GET, "/api/term", None),
        (Method::GET, "/api/users", None),
        (Method::POST, "/api/users/invite", Some(json!({ "name": "me", "role": "admin" }))),
        (Method::POST, "/api/me/tokens", Some(json!({ "name": "mine" }))),
        (Method::PUT, "/api/plugin-library/mqtt", Some(json!({ "on": true }))),
        (Method::GET, "/api/me", None),
        (Method::GET, "/api/info", None),
        (Method::GET, "/api/sessions", None),
        (Method::GET, "/api/events", None),
        (Method::GET, "/api/debug", None),
        (Method::POST, "/mcp", Some(json!({}))),
        (Method::GET, "/openapi/json", None),
        (Method::GET, "/", None),
        (Method::GET, "/api/nothing-here", None),
    ]
}

#[tokio::test]
async fn coming_from_this_computer_makes_nobody_the_owner() {
    let s = fenced().await;
    for (m, path, body) in wishes() {
        assert_eq!(code(&s, m.clone(), path, "", body).await, 401, "{m} {path}");
    }
    // the health check asks as nobody, and hears nothing
    let _claim = purrclaws::chat::Claim::take(&s.app, &new_session_id()).unwrap();
    let r = s.get("/api/working").await;
    assert_eq!((r.status().as_u16(), r.text().await.unwrap().as_str()), (200, "[]"));
    let (_, words) = error(s.get("/api/config").await).await;
    assert!(words.contains("docker compose exec purrclaws purrbot"), "{words}");

    // made-up headers: what a proxy of ours would say, and names this server answers to
    let tailnet = [("host", "box.example.ts.net"), ("tailscale-user-login", "owner@example.com")];
    let lies: [&[(&str, &str)]; 8] = [
        &tailnet,
        &[tailnet[0], tailnet[1], ("x-forwarded-for", "172.19.0.1")],
        &[("x-forwarded-for", "127.0.0.1")],
        &[("x-real-ip", "127.0.0.1"), ("forwarded", "for=127.0.0.1")],
        &[("host", "localhost")],
        &[("host", "127.0.0.1:4747"), ("origin", "http://127.0.0.1:4747")],
        &[("cf-ray", "1"), ("cf-connecting-ip", "127.0.0.1")],
        &[("cookie", "purrbot_pair=guess; purrbot_user=guess")],
    ];
    for h in lies {
        assert_eq!(s.ask(Method::GET, "/api/config", h, None).await.status(), 401, "{h:?}");
    }
    for token in ["guess", "pbo_guess", "pbh_guess", "pbt_guess", "pbo_", "pbh_"] {
        assert_eq!(code(&s, Method::GET, "/api/config", token, None).await, 401, "{token}");
    }
}

#[tokio::test]
async fn the_owner_has_a_token_and_a_link() {
    let s = fenced().await;
    let owner = pair::owner_token(&s.app).unwrap();
    assert_eq!(owner, pair::owner_token(&s.app).unwrap(), "made once");
    assert!(owner.starts_with("pbo_") && owner.len() > 40);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(s.app.settings.data.join("owner-token")).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    let auth = bearer(&owner);
    let me: Value = s.ask(Method::GET, "/api/me", &[(auth.0, &auth.1)], None).await.json().await.unwrap();
    assert_eq!((&me["role"], &me["how"]), (&json!("admin"), &json!("local")));
    let info: Value = s.ask(Method::GET, "/api/info", &[(auth.0, &auth.1)], None).await.json().await.unwrap();
    assert_eq!(info["fenced"], true);
    // this is what `purrbot pair --new` does: only this computer may
    let old = pair::token(&s.app, false).unwrap();
    assert_eq!(code(&s, Method::POST, "/api/pair", &owner, Some(json!({ "renew": true }))).await, 200);
    assert_ne!(pair::token(&s.app, false).unwrap(), old);
    // it never leaves this computer: one that comes through a proxy was stolen
    for h in [common::REMOTE, ("host", "box.example.ts.net")] {
        assert_eq!(s.ask(Method::GET, "/api/config", &[(auth.0, &auth.1), h], None).await.status(), 401, "{h:?}");
    }
    // the link of the log, and the cookie it leaves
    let token = pair::token(&s.app, false).unwrap();
    let r = s.get(&format!("/?pair={token}")).await;
    assert_eq!(r.status(), 302);
    let cookie = r.headers()["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_string();
    assert_eq!(s.ask(Method::GET, "/api/config", &[("cookie", &cookie)], None).await.status(), 200);
}

#[tokio::test]
async fn without_a_fence_this_computer_is_the_owner_as_ever() {
    let s = Server::start().await;
    let info: Value = s.get("/api/info").await.json().await.unwrap();
    assert_eq!(info["fenced"], false);
    assert_eq!(s.get("/api/config").await.status(), 200);
    // a file that lies there from another time opens nothing
    std::fs::create_dir_all(&s.app.settings.data).unwrap();
    std::fs::write(s.app.settings.data.join("owner-token"), "pbo_old\n").unwrap();
    assert_eq!(code(&s, Method::GET, "/api/config", "pbo_old", None).await, 401);
}

/// An engine that tells what its commands would find in their environment, and runs until it is let go.
#[derive(Default)]
struct Shell {
    seen: Mutex<Vec<Turn>>,
    go: Arc<Notify>,
}
#[async_trait::async_trait]
impl Engine for Shell {
    fn id(&self) -> &'static str {
        "shell"
    }
    fn label(&self) -> &'static str {
        "Shell"
    }
    fn note(&self) -> &'static str {
        "a test"
    }
    async fn status(&self) -> Status {
        Status { ready: true, text: "here".into() }
    }
    async fn models(&self) -> purr_engine::Result<Vec<purr_engine::Model>> {
        Ok(vec![])
    }
    fn terminal(&self, _: &std::path::Path, _: Option<&str>, _: Option<&str>) -> Option<TerminalCommand> {
        Some(TerminalCommand { argv: ["sh", "-c", "echo pass=$PURRBOT_TOKEN=; read x"].map(String::from).into(), env: Default::default() })
    }
    fn run(&self, t: Turn, _a: Arc<dyn Approver>, _c: CancellationToken) -> Events {
        self.seen.lock().unwrap().push(t.clone());
        let go = self.go.clone();
        async_stream::stream! {
            yield Event::Session { id: t.resume.clone().unwrap_or_else(new_session_id), model: None, version: "Shell 1".into() };
            if t.prompt.starts_with("wait") {
                go.notified().await;
            }
            yield Event::Text("done".into());
            yield Event::Done(Outcome::ok(Usage::default(), 1));
        }
        .boxed()
    }
}

struct Rig {
    s: Server,
    engine: Arc<Shell>,
    owner: String,
}
impl Rig {
    async fn new() -> Self {
        let s = fenced().await;
        let engine = Arc::new(Shell::default());
        s.app.engines.add(engine.clone());
        for (ws, bots) in [("shop", ["mali", "ben"]), ("bank", ["ann", "joe"])] {
            let bots = bots.map(|b| {
                let cwd = s.app.settings.home.join(b).to_string_lossy().into_owned();
                std::fs::create_dir_all(&cwd).unwrap();
                WsBot { id: b.into(), name: b.to_uppercase(), cwd, engine: Some("shell".into()), ..Default::default() }
            });
            save(&s.app, &Workspace { id: ws.into(), name: ws.into(), bots: bots.into(), ..Default::default() }).unwrap();
        }
        let owner = pair::owner_token(&s.app).unwrap();
        Self { s, engine, owner }
    }
    async fn ask(&self, m: Method, path: &str, token: &str, body: Value) -> (u16, Value) {
        let (k, v) = bearer(token);
        let body = (!body.is_null()).then(|| body.to_string());
        let r = self.s.ask(m, path, &[JSON, (k, &v)], body.as_deref()).await;
        (r.status().as_u16(), r.json().await.unwrap_or_default())
    }
    /// A turn of the owner that waits: its session, and the pass its commands have.
    async fn turn(&self, order: Value) -> (String, String) {
        let n = self.engine.seen.lock().unwrap().len();
        let (k, v) = bearer(&self.owner);
        let mut r = self.s.ask(Method::POST, "/api/turn", &[JSON, (k, &v)], Some(&order.to_string())).await;
        assert_eq!(r.status(), 200);
        let first = r.chunk().await.unwrap().unwrap();
        let init: Value = serde_json::from_slice(first.split(|b| *b == b'\n').next().unwrap()).unwrap();
        tokio::spawn(async move { while let Ok(Some(_)) = r.chunk().await {} });
        let turn = self.engine.seen.lock().unwrap()[n].clone();
        (init["sessionId"].as_str().unwrap().into(), turn.env[pass::VAR].clone())
    }
    fn home(&self, bot: &str) -> String {
        self.s.app.settings.home.join(bot).to_string_lossy().into_owned()
    }
    async fn over(&self, pass: &str) {
        for _ in 0..200 {
            if self.s.app.passes.find(pass).is_none() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the pass outlived its turn");
    }
}

#[tokio::test]
async fn a_turns_pass_opens_the_hub_and_nothing_else_and_dies_with_it() {
    let r = Rig::new().await;
    let (session, pass) = r.turn(json!({ "prompt": "wait", "cwd": r.home("mali"), "workspace": "shop", "bot": "mali" })).await;
    let tree = "/api/orchestra/tree?ws=shop&bot=ben";
    assert_eq!(r.ask(Method::GET, tree, &pass, Value::Null).await.0, 200);
    for (m, path, body) in wishes() {
        assert_eq!(code(&r.s, m.clone(), path, &pass, body).await, 403, "{m} {path}");
    }
    let (_, no) = r.ask(Method::GET, "/api/config", &pass, Value::Null).await;
    assert!(no["error"].as_str().unwrap().contains("only use the hub"), "{no}");
    // it is good on this computer only
    let (k, v) = bearer(&pass);
    assert_eq!(r.s.ask(Method::GET, tree, &[(k, &v), common::REMOTE], None).await.status(), 401);

    // two turns at once have two passes, each knows whose it is
    let (other, second) = r.turn(json!({ "prompt": "wait", "cwd": r.home("ann") })).await;
    assert_ne!(pass, second);
    let whose = |p: &str| r.s.app.passes.find(p).unwrap().bearer();
    assert_eq!((whose(&pass).session, whose(&pass).workspace), (Some(session), Some("shop".into())));
    assert_eq!((whose(&second).session, whose(&second).workspace), (Some(other), Some("bank".into())), "its folder is a member's");

    r.engine.go.notify_waiters();
    r.over(&pass).await;
    // a child that lives on has a dead one
    let (status, no) = r.ask(Method::GET, tree, &pass, Value::Null).await;
    assert_eq!(status, 401);
    assert!(no["error"].as_str().unwrap().contains("that pass is over"), "{no}");
}

#[tokio::test]
async fn in_the_hub_it_speaks_as_itself() {
    let r = Rig::new().await;
    let mali = json!({ "prompt": "wait", "cwd": r.home("mali"), "workspace": "shop", "bot": "mali" });
    let (session, pass) = r.turn(mali).await;
    let (ann, _) = r.turn(json!({ "prompt": "hello", "cwd": r.home("ann"), "workspace": "bank", "bot": "ann" })).await;

    // another team is not its business
    for (m, path, body) in [
        (Method::GET, "/api/orchestra/tree?ws=bank&bot=ann", Value::Null),
        (Method::POST, "/api/orchestra/send", json!({ "ws": "bank", "bot": "ann", "text": "hi" })),
        (Method::POST, "/api/orchestra/sync", json!({ "ws": "bank", "bot": "ann" })),
    ] {
        let (status, v) = r.ask(m, path, &pass, body).await;
        assert_eq!((status, v["error"].as_str().unwrap().contains("add --ws shop")), (403, true), "{path}: {v}");
    }
    let (_, sync) = r.ask(Method::POST, "/api/orchestra/sync", &r.owner, json!({ "ws": "bank", "bot": "ann" })).await;
    let sync = format!("/api/orchestra/sync/{}", sync["id"].as_str().unwrap());
    assert_eq!(r.ask(Method::GET, &sync, &pass, Value::Null).await.0, 403);
    let report = json!({ "session": ann, "text": "all done" });
    assert_eq!(r.ask(Method::POST, &format!("{sync}/report"), &pass, report).await.0, 403);
    // nor is a session that asked it nothing
    assert_eq!(r.ask(Method::POST, "/api/orchestra/reply", &pass, json!({ "session": ann, "text": "x" })).await.0, 403);

    // a line to a teammate: under its own name, with its own address, whatever it says
    let order = json!({ "ws": "shop", "bot": "ben", "text": "please check", "from": "Nat", "replyTo": { "session": ann } });
    let (status, v) = r.ask(Method::POST, "/api/orchestra/send", &pass, order).await;
    assert_eq!((status, &v["sent"][0]["how"]), (200, &json!("turn")), "{v}");
    let heard = |n: usize| {
        let seen = r.engine.seen.lock().unwrap();
        seen.iter().filter(|t| t.prompt.contains("⌘J from")).nth(n).map(|t| t.prompt.clone())
    };
    let wait = |n: usize| async move {
        for _ in 0..200 {
            if let Some(p) = heard(n) {
                return p;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("nobody heard line {n}");
    };
    let line = wait(0).await;
    assert!(line.contains(&format!("⌘J from MALI, session {} via purrbot", &session[..8])), "{line}");
    // and without an address it is still not the person's word
    let order = json!({ "ws": "shop", "bot": "ben", "text": "again" });
    assert_eq!(r.ask(Method::POST, "/api/orchestra/send", &pass, order).await.0, 200);
    let line = wait(1).await;
    assert!(line.contains("⌘J from MALI via purrbot") && !line.contains("from Nat"), "{line}");
    r.engine.go.notify_waiters();
}

#[tokio::test]
async fn purrbot_inside_a_chat() {
    use purrclaws::hub::cli::{self, No};
    let r = Rig::new().await;
    let (_, pass) = r.turn(json!({ "prompt": "wait", "cwd": r.home("mali"), "workspace": "shop", "bot": "mali" })).await;
    let me = cli::Server::new(&r.s.base, &pass);
    let run = |line: &'static str| {
        let me = &me;
        async move {
            let mut out = Vec::new();
            let done = cli::run(me, line.split('|').map(String::from).collect(), &mut out).await;
            done.map(|()| String::from_utf8(out).unwrap())
        }
    };
    let said = run("send|ben|are you there?|--ws|shop").await.unwrap();
    assert!(said.starts_with("sent to ben · the answer comes back to this session") && said.contains("✓ new session · turn"), "{said}");
    let said = run("tree|mali|--ws|shop").await.unwrap();
    assert!(said.starts_with("main: ") && said.contains("worktree"), "{said}");
    let said = run("sync|mali|--ws|shop|--minutes|1|--no-wait").await.unwrap();
    assert!(said.contains("0 worktree sessions of mali") && said.contains("(not waiting)"), "{said}");
    let no = |e: No| match e {
        No::Error(e) | No::Usage(e) => e,
    };
    assert!(no(run("send|ann|x|--ws|bank").await.unwrap_err()).contains("your team is shop"));
    assert!(no(run("report|abc123|11111111|done").await.unwrap_err()).contains("no such sync"));
    assert!(no(run("ask|ben|x").await.unwrap_err()).contains("so not \"ask\""));
    assert_eq!(run("send|ben|x").await, Err(No::Usage("add --ws <team>".into())));
    r.engine.go.notify_waiters();
    r.over(&pass).await;
    assert!(no(run("tree|mali|--ws|shop").await.unwrap_err()).contains("that pass is over"));
}

#[tokio::test]
async fn a_chat_in_no_team_has_no_hub() {
    let r = Rig::new().await;
    std::fs::create_dir_all(r.home("alone")).unwrap();
    let (_, pass) = r.turn(json!({ "prompt": "wait", "cwd": r.home("alone"), "engine": "shell" })).await;
    let (status, v) = r.ask(Method::GET, "/api/orchestra/tree?ws=shop&bot=ben", &pass, Value::Null).await;
    assert_eq!((status, v["error"].as_str().unwrap().contains("in no team's folder")), (403, true), "{v}");
    r.engine.go.notify_waiters();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_terminals_pass_lives_as_long_as_its_program() {
    use futures::SinkExt;
    use tokio_tungstenite::tungstenite::Message;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;

    let r = Rig::new().await;
    let query = format!("cwd={}&workspace=shop&bot=mali&engine=shell", r.home("mali"));
    let address = format!("{}/api/term?{query}", r.s.base.replace("http", "ws"));
    let mut ask = address.clone().into_client_request().unwrap();
    ask.headers_mut().insert("authorization", bearer(&r.owner).1.parse().unwrap());
    let (mut ws, _) = tokio_tungstenite::connect_async(ask).await.unwrap();
    let mut seen = String::new();
    while seen.matches('=').count() < 2 {
        // the program's output is binary, what the server says about it is text
        if let Message::Binary(b) = ws.next().await.unwrap().unwrap() {
            seen.push_str(&String::from_utf8_lossy(&b));
        }
    }
    let pass = seen.split('=').nth(1).unwrap().to_string();
    assert!(pass.starts_with(pass::PREFIX), "{seen}");
    let (status, _) = r.ask(Method::GET, "/api/orchestra/tree?ws=shop&bot=mali", &pass, Value::Null).await;
    assert_eq!(status, 200);
    let (status, no) = r.ask(Method::GET, "/api/config", &pass, Value::Null).await;
    assert_eq!((status, no["error"].as_str().unwrap().contains("a terminal inside")), (403, true), "{no}");
    // a talk that has no id yet: no answer would find it
    let line = |more: Value| {
        let mut b = json!({ "ws": "shop", "bot": "ben", "text": "hi" });
        b.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        b
    };
    let (status, no) = r.ask(Method::POST, "/api/orchestra/send", &pass, line(json!({ "replyTo": {} }))).await;
    assert_eq!((status, no["error"].as_str().unwrap().contains("--no-reply")), (400, true), "{no}");
    assert_eq!(r.ask(Method::POST, "/api/orchestra/send", &pass, line(json!({}))).await.0, 200);
    // the door of the terminal itself is shut for it, and for nobody
    for (token, status) in [(pass.as_str(), 403), ("", 401)] {
        let mut ask = address.clone().into_client_request().unwrap();
        if !token.is_empty() {
            ask.headers_mut().insert("authorization", bearer(token).1.parse().unwrap());
        }
        let no = tokio_tungstenite::connect_async(ask).await.unwrap_err();
        assert!(matches!(&no, tokio_tungstenite::tungstenite::Error::Http(r) if r.status() == status), "{no}");
    }
    // Enter: the program ends, and the pass with it
    ws.send(Message::Binary(b"\r".to_vec().into())).await.unwrap();
    r.over(&pass).await;
}

#[tokio::test]
async fn a_plugin_asks_for_the_states_and_nothing_else() {
    let r = Rig::new().await;
    let held = pass::issue(&r.s.app, pass::Kind::Plugin, || pass::Bearer { name: "mqtt".into(), ..Default::default() }).unwrap();
    let (_, pass) = r.turn(json!({ "prompt": "wait", "cwd": r.home("mali"), "workspace": "shop", "bot": "mali" })).await;
    let (status, all) = r.ask(Method::GET, "/api/session-states", held.token(), Value::Null).await;
    assert_eq!((status, all.as_array().map(Vec::len)), (200, Some(1)), "every session's state, not only its own: {all}");
    for (m, path, body) in wishes() {
        assert_eq!(code(&r.s, m.clone(), path, held.token(), body).await, 403, "{m} {path}");
    }
    assert_eq!(r.ask(Method::GET, "/api/orchestra/tree?ws=shop&bot=ben", held.token(), Value::Null).await.0, 403);
    assert_eq!(r.ask(Method::GET, "/api/session-states", &pass, Value::Null).await.0, 403);
    r.engine.go.notify_waiters();
}
