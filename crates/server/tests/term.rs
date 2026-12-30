//! The terminal over a real WebSocket, with a shell script in the place of thClaws.

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use common::{REMOTE, Server, error};
use futures::{SinkExt, StreamExt};
use purr_engine::{Approver, CancellationToken, Engine, Events, Message as Msg, Model, Part, Role, Status, TerminalCommand, Turn};
use purrclaws::http::who::Role as Rank;
use purrclaws::http::{Who, roles};
use purrclaws::sessions::{transcripts, writer};
use reqwest::Method;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::{Error, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

const S1: &str = "11111111-2222-3333-4444-555555555555";
/// a session the engine does not have
const UNKNOWN: &str = "99999999-2222-3333-4444-555555555555";

/// thClaws, as far as a terminal cares: the script it runs, and a file with one message per line as its own history.
struct Shell(&'static str, PathBuf);
#[async_trait]
impl Engine for Shell {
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
        Status { ready: true, text: "a shell".into() }
    }
    async fn models(&self) -> purr_engine::Result<Vec<Model>> {
        Ok(vec![])
    }
    fn run(&self, _: Turn, _: Arc<dyn Approver>, _: CancellationToken) -> Events {
        futures::stream::empty().boxed()
    }
    fn terminal(&self, _: &Path, session: Option<&str>, model: Option<&str>) -> Option<TerminalCommand> {
        let argv = if self.0.starts_with('/') { vec![self.0.into()] } else { ["sh", "-c", self.0].map(String::from).to_vec() };
        let env = [
            ("SAID".into(), self.1.display().to_string()),
            ("SESSION".to_string(), session.unwrap_or("new").to_string()),
            ("MODEL".into(), model.unwrap_or("-").into()),
        ];
        Some(TerminalCommand { argv, env: env.into() })
    }
    async fn terminal_on_new(&self, cwd: &Path, session: &str, model: Option<&str>) -> purr_engine::Result<TerminalCommand> {
        self.terminal(cwd, Some(session), model).ok_or(purr_engine::EngineError::Unsupported("thClaws"))
    }
    async fn history(&self, s: &str) -> Option<Vec<Msg>> {
        if s == UNKNOWN {
            return None;
        }
        let text = std::fs::read_to_string(&self.1).unwrap_or_else(|_| "said before\n".into());
        let one = |(n, l): (usize, &str)| Msg {
            id: n.to_string(),
            role: if n % 2 == 0 { Role::User } else { Role::Assistant },
            model: None,
            at: None,
            parts: vec![Part::Text(l.into())],
        };
        Some(text.lines().enumerate().map(one).collect())
    }
}

async fn server(script: &'static str) -> Server {
    let s = Server::start().await;
    s.app.engines.add(Arc::new(Shell(script, s.app.settings.home.join("said"))));
    s
}

struct Ws {
    socket: WebSocketStream<MaybeTlsStream<TcpStream>>,
    /// all output so far
    seen: Vec<u8>,
    told: Vec<Value>,
    closed: Option<u16>,
}

impl Ws {
    async fn open(s: &Server, query: &str, headers: &[(&'static str, &str)]) -> Result<Self, (u16, String)> {
        let url = format!("{}/api/term?cwd={}&{query}", s.base.replace("http", "ws"), s.app.settings.home.display());
        let mut r = url.into_client_request().unwrap();
        for (k, v) in headers {
            r.headers_mut().insert(*k, v.parse().unwrap());
        }
        match connect_async(r).await {
            Ok((socket, _)) => Ok(Self { socket, seen: vec![], told: vec![], closed: None }),
            Err(Error::Http(r)) => {
                let v: Value = serde_json::from_slice(r.body().as_deref().unwrap_or_default()).unwrap_or_default();
                Err((r.status().as_u16(), v["error"].as_str().unwrap_or_default().into()))
            }
            Err(e) => panic!("{e}"),
        }
    }
    async fn say(&mut self, v: Value) {
        self.socket.send(Message::Text(v.to_string().into())).await.unwrap();
    }
    async fn type_in(&mut self, s: &str) {
        self.say(json!({ "type": "input", "data": s })).await;
    }
    /// Read until this is true; false when it is not within a minute or the socket ends.
    async fn until(&mut self, ok: impl Fn(&Self) -> bool) -> bool {
        let end = Instant::now() + Duration::from_secs(60);
        while !ok(self) {
            match tokio::time::timeout_at(end.into(), self.socket.next()).await {
                Ok(Some(Ok(Message::Binary(b)))) => self.seen.extend_from_slice(&b),
                Ok(Some(Ok(Message::Text(t)))) => self.told.push(serde_json::from_str(&t).unwrap()),
                Ok(Some(Ok(Message::Close(c)))) => {
                    self.closed = Some(c.map_or(0, |c| c.code.into()));
                    return ok(self);
                }
                Ok(Some(Ok(_))) => {}
                _ => return ok(self),
            }
        }
        true
    }
    /// the end of the output (after a flood, all of it takes too long to look through at every message)
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.seen[self.seen.len().saturating_sub(100_000)..]).into_owned()
    }
    async fn shows(&mut self, words: &str) {
        assert!(self.until(|w| w.text().contains(words)).await, "no {words:?} in {:?} {:?}", self.text(), self.told);
    }
    async fn ended(&mut self) -> i64 {
        assert!(self.until(|w| w.told.iter().any(|t| t["type"] == "exit")).await, "no exit: {:?} {:?}", self.text(), self.told);
        self.told.iter().find(|t| t["type"] == "exit").unwrap()["code"].as_i64().unwrap()
    }
}

async fn info(s: &Server) -> Value {
    s.get("/api/info").await.json::<Value>().await.unwrap()["terminals"].clone()
}

async fn wait_for(what: &str, ok: impl Fn() -> bool) {
    for _ in 0..200 {
        if ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("never: {what}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_with_input_size_and_an_end() {
    let s = server("echo $SESSION $MODEL $TERM; stty size; read a; echo got:$a; read b; stty size; exit 7").await;
    let mut w = Ws::open(&s, &format!("session={S1}&cols=91&rows=33&model=zai/glm-5.4"), &[]).await.unwrap();
    w.shows(&format!("{S1} zai/glm-5.4 xterm-256color\r\n33 91")).await;
    let hello = &w.told[0];
    assert_eq!((hello["type"].as_str(), hello["fresh"].as_bool()), (Some("attached"), Some(true)));
    assert!(hello["pid"].as_u64().unwrap() > 1 && hello["command"].as_str().unwrap().starts_with("sh -c"), "{hello}");
    let t = info(&s).await;
    assert_eq!(
        (t[0]["key"].as_str(), &t[0]["running"], &t[0]["attached"], &t[0]["exitCode"]),
        (Some(S1), &json!(true), &json!(true), &Value::Null)
    );

    w.type_in("แมว\r").await;
    w.shows("got:แมว").await;
    w.say(json!({ "type": "resize", "cols": 120, "rows": 40 })).await;
    w.socket.send(Message::Binary(b"x\r".to_vec().into())).await.unwrap();
    w.shows("40 120").await;
    assert_eq!(w.ended().await, 7);
    assert_eq!(info(&s).await[0]["exitCode"], 7);
    assert!(!s.app.terminals.is_running(S1));
    // opening it again starts it anew
    let mut w = Ws::open(&s, &format!("session={S1}"), &[]).await.unwrap();
    w.shows("30 100").await;
    assert_eq!(w.told[0]["fresh"], true);
}

#[tokio::test(flavor = "multi_thread")]
async fn coming_back_taking_over_and_nobody() {
    let s = server("echo hello-from-before; cat").await;
    std::fs::create_dir_all(&s.app.settings.data).unwrap();
    std::fs::write(s.app.settings.data.join("config.json"), r#"{"orphanSeconds":1}"#).unwrap();
    let q = format!("session={S1}");
    let mut a = Ws::open(&s, &q, &[]).await.unwrap();
    a.shows("hello-from-before").await;
    let pid = a.told[0]["pid"].clone();
    // a second page takes it over; the first one is told, and nothing it types counts any more
    let mut b = Ws::open(&s, &q, &[]).await.unwrap();
    b.shows("hello-from-before").await;
    assert_eq!((&b.told[0]["fresh"], &b.told[0]["pid"]), (&json!(false), &pid));
    assert!(a.until(|w| w.closed.is_some()).await);
    assert_eq!((a.told.last().unwrap()["type"].as_str(), a.closed), (Some("takenover"), Some(4000)));
    // a reload: gone and back in time, the same program with its last screen
    drop(b);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let mut c = Ws::open(&s, &format!("{q}&cols=60"), &[]).await.unwrap();
    c.shows("hello-from-before").await;
    assert_eq!(c.told[0]["pid"], pid);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(s.app.terminals.is_running(S1), "somebody watches: the timer of the reload must not end it");
    // nobody comes back
    drop(c);
    wait_for("ended for want of a watcher", || !s.app.terminals.is_running(S1)).await;
    assert_eq!(info(&s).await[0]["exitCode"], 143);
    let (log, _) = s.app.log.follow(None);
    assert_eq!(log.iter().filter(|e| e.kind == "term.orphan-kill").count(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn end_ends_also_a_program_that_does_not_listen() {
    let s = server("trap '' TERM HUP; echo ready; while :; do sleep 1; done").await;
    let mut w = Ws::open(&s, "", &[]).await.unwrap();
    w.shows("ready").await;
    w.say(json!({ "type": "end" })).await;
    assert_eq!(w.ended().await, 137);
    let key = info(&s).await[0]["key"].as_str().unwrap().to_string();
    assert_eq!(key, format!("new:{}", s.app.settings.home.display()));
}

#[tokio::test(flavor = "multi_thread")]
async fn one_writer_both_ways() {
    let s = server("printf '\\033[?2004h'; echo ready; cat -v").await;
    let q = format!("session={S1}");
    s.app.chat.set_busy(S1, true);
    let no = Ws::open(&s, &q, &[]).await.err().unwrap();
    assert_eq!(no, (409, "a chat turn is running on this session; open the terminal when it ends".into()));
    assert!(!s.app.terminals.is_running(S1));
    s.app.chat.set_busy(S1, false);
    let mut w = Ws::open(&s, &q, &[]).await.unwrap();
    w.shows("ready").await;
    // what a chat turn asks first
    assert_eq!(writer::of(&s.app, S1).await.unwrap().by, "terminal");
    // a message from the chat page is typed there; one with several lines as one piece
    assert!(s.app.terminals.type_line(S1, "one line"));
    w.shows("one line\r\none line").await;
    // and nothing in it is a key: ctrl+c, the end of the paste
    assert!(s.app.terminals.type_line(S1, "\x03\x1b[201~a\nb"));
    w.shows("^[[200~[201~a").await;
    assert!(!s.app.terminals.type_line(UNKNOWN, "x"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_session_is_known_from_its_first_moment() {
    let s = server("echo \"it is $SESSION.\"; cat").await;
    let mut w = Ws::open(&s, "", &[]).await.unwrap();
    w.shows(".").await;
    let id = w.text().split("it is ").nth(1).unwrap()[..36].to_string();
    assert!(purr_engine::is_session_id(&id), "{id}");
    assert_eq!(writer::of(&s.app, &id).await.unwrap().by, "terminal");
    let turn = json!({ "prompt": "hi", "cwd": s.app.settings.home, "sessionId": id }).to_string();
    let no = s.ask(Method::POST, "/api/turn", &[("content-type", "application/json")], Some(&turn)).await;
    assert_eq!(error(no).await, (409, "this session is being written by terminal".into()));
    // by its id it is the same program, not a second one on this talk; and so it is for who opens "new" here again
    for q in [format!("session={id}"), String::new()] {
        let mut other = Ws::open(&s, &q, &[]).await.unwrap();
        other.shows(&id).await;
        assert_eq!((&other.told[0]["fresh"], &other.told[0]["pid"]), (&json!(false), &w.told[0]["pid"]), "{q}");
    }
    assert!(s.app.terminals.type_line(&id, "from the chat"));
    // asking why a terminal was refused begins no session
    assert_eq!(error(s.get(&format!("/api/term?cwd={}", s.app.settings.home.display())).await).await.0, 400);
    assert_eq!(info(&s).await.as_array().unwrap().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_was_said_there_is_in_the_chat_afterwards() {
    let s = server("read a; echo \"$a\" >> $SAID; echo answer to \"$a\" >> $SAID; echo kept").await;
    let home = s.app.settings.home.clone();
    std::fs::write(home.join("said"), "one\nanswer to one\n").unwrap();
    let (mut t, _) = transcripts::Writer::open(&s.app, "thclaws", &home, S1).unwrap();
    t.user(json!([{ "type": "text", "text": "one" }]), 1).unwrap();
    t.assistant(json!([{ "type": "text", "text": "answer to one" }]), None, 2).unwrap();
    let mut w = Ws::open(&s, &format!("session={S1}"), &[]).await.unwrap();
    w.type_in("two\r").await;
    w.ended().await;
    // the session has a writer until it is all written down
    wait_for("free again", || !s.app.terminals.is_running(S1)).await;
    let all: Value = s.get(&format!("/api/sessions/{S1}")).await.json().await.unwrap();
    let said: Vec<_> = all.as_array().unwrap().iter().map(|m| m["blocks"][0]["text"].as_str().unwrap_or_default()).collect();
    assert_eq!(said, ["one", "answer to one", "two", "answer to two"], "{all}");
}

#[tokio::test(flavor = "multi_thread")]
async fn admins_and_our_own_pages_only() {
    let s = server("echo in").await;
    let evil = Ws::open(&s, "", &[("origin", "https://evil.example")]).await.err().unwrap();
    assert_eq!(evil, (403, "origin not allowed".into()));
    let null = Ws::open(&s, "", &[("origin", "null")]).await.err().unwrap();
    assert_eq!(null.0, 403);
    assert_eq!(Ws::open(&s, "", &[REMOTE]).await.err().unwrap().0, 401);
    let ann = Who { role: Rank::User, id: "ann".into(), login: "ann".into(), ..Who::local() };
    let rule = roles::rule_for("GET", "/api/term");
    assert_eq!(roles::allowed(Some(&ann), rule).unwrap_err().status.as_u16(), 403);
    assert!(roles::allowed(Some(&Who::local()), rule).is_ok());
    assert_eq!(info(&s).await, json!([]), "nothing was started");
    let base = s.base.clone();
    assert!(Ws::open(&s, "", &[("origin", &base)]).await.is_ok());
}

/// Somebody new with a password, signed in from another computer: their cookie.
async fn person(s: &Server, login: &str, role: &str) -> String {
    let body = json!({ "login": login, "role": role }).to_string();
    let json = ("content-type", "application/json");
    let r: Value = s.ask(Method::POST, "/api/users/invite", &[json], Some(&body)).await.json().await.unwrap();
    let token = r["link"].as_str().unwrap().split("?invite=").nth(1).unwrap();
    let body = json!({ "token": token, "password": "correct horse battery" }).to_string();
    let r = s.ask(Method::POST, "/api/auth/invite", &[json, REMOTE], Some(&body)).await;
    assert_eq!(r.status(), 200);
    r.headers()["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_is_refused_and_a_blocked_admin_is_put_out() {
    let s = server("echo in; cat").await;
    let mai = person(&s, "mai", "user").await;
    let no = Ws::open(&s, "", &[REMOTE, ("cookie", &mai)]).await.err().unwrap();
    assert_eq!(no, (403, "admins only".into()));
    assert_eq!(info(&s).await, json!([]), "nothing was started");

    let boss = person(&s, "boss", "admin").await;
    let mut w = Ws::open(&s, &format!("session={S1}"), &[REMOTE, ("cookie", &boss)]).await.unwrap();
    w.shows("in").await;
    let all: Value = s.get("/api/users").await.json().await.unwrap();
    let id = all.as_array().unwrap().iter().find(|u| u["login"] == "boss").unwrap()["id"].as_str().unwrap().to_string();
    let body = json!({ "status": "blocked" }).to_string();
    let r = s.ask(Method::PUT, &format!("/api/users/{id}"), &[("content-type", "application/json")], Some(&body)).await;
    assert_eq!(r.status(), 200);
    assert!(w.until(|w| w.closed.is_some()).await);
    assert_eq!(w.closed, Some(4003));
    // what they started is there for another admin, until nobody came for orphanSeconds
    assert_eq!((&info(&s).await[0]["running"], &info(&s).await[0]["attached"]), (&json!(true), &json!(false)));
}

#[tokio::test(flavor = "multi_thread")]
async fn wrong_values_and_junk() {
    let s = server("stty size; cat > /dev/null").await;
    for (q, status, words) in [
        ("session=nope", 400, "bad session id"),
        ("pane=x", 400, "bad pane id"),
        ("args=hello", 400, "unexpected argument \"hello\" (flags only, e.g. --model zai/glm-5.4)"),
        ("args=--resume%20x", 400, "--resume is managed by purrbot"),
    ] {
        assert_eq!(Ws::open(&s, q, &[]).await.err().unwrap(), (status, words.into()), "{q}");
    }
    // not another, empty talk under this one's name
    let gone = Ws::open(&s, &format!("session={UNKNOWN}"), &[]).await.err().unwrap();
    assert_eq!(gone, (404, format!("no such session: {UNKNOWN} (thClaws does not have it)")));
    assert_eq!(error(s.get("/api/term?cwd=/no/such/folder").await).await, (400, "no such folder: /no/such/folder".into()));
    assert_eq!(error(s.get("/api/term?cwd=/").await).await, (400, "upgrade failed".into()));
    for (cols, want) in [("abc", "30 100"), ("0", "30 100"), ("-5", "30 100"), ("99999999", "30 1000"), ("NaN", "30 100"), ("1", "30 20")] {
        let mut w = Ws::open(&s, &format!("cols={cols}"), &[]).await.unwrap();
        w.shows(want).await;
        w.say(json!({ "type": "end" })).await;
        w.ended().await;
    }
    let mut w = Ws::open(&s, "", &[]).await.unwrap();
    w.shows("30 100").await;
    for junk in [
        "",
        "{",
        "[]",
        "null",
        "5",
        r#"{"type":5}"#,
        r#"{"type":"resize","cols":"x"}"#,
        r#"{"type":"resize","cols":-1,"rows":1e99}"#,
        r#"{"type":"input","data":{}}"#,
    ] {
        w.socket.send(Message::Text(junk.into())).await.unwrap();
    }
    w.socket.send(Message::Binary((0..=255u8).cycle().take(100_000).collect::<Vec<_>>().into())).await.unwrap();
    w.say(json!({ "type": "resize", "cols": 1e300, "rows": 0.2 })).await;
    assert_eq!(s.get("/api/working").await.status(), 200);
    w.say(json!({ "type": "end" })).await;
    w.ended().await;
}

// memory of this process in MB (0 where there is no /proc)
fn memory() -> u64 {
    let s = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    s.lines().find_map(|l| l.strip_prefix("VmRSS:")).and_then(|l| l.trim().split(' ').next()?.parse::<u64>().ok()).unwrap_or(0) / 1024
}

#[tokio::test(flavor = "multi_thread")]
async fn a_flood_and_a_watcher_who_does_not_read() {
    let s = server("yes 0123456789 | head -c 50000000; echo; echo the-end; cat").await;
    let before = memory();
    let slow = Ws::open(&s, &format!("session={S1}"), &[]).await.unwrap();
    let t = Instant::now();
    // it never reads: it is dropped, the program goes on, and the rest of the server answers all the time
    let mut longest = Duration::ZERO;
    loop {
        let t = Instant::now();
        assert_eq!(s.get("/api/working").await.status(), 200);
        longest = longest.max(t.elapsed());
        if info(&s).await[0]["attached"] == false {
            break;
        }
        assert!(t.elapsed() < Duration::from_secs(20));
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    println!("dropped after {:?}, slowest other answer {longest:?}, memory {before} -> {} MB", t.elapsed(), memory());
    assert!(longest < Duration::from_secs(1), "{longest:?}");
    // measured before the next watcher: what that one has read is in this process too
    assert!(memory() < before + 40, "{before} -> {} MB", memory());
    tokio::time::sleep(Duration::from_secs(2)).await; // with nobody to wait for, the rest goes by quickly
    let mut w = Ws::open(&s, &format!("session={S1}"), &[]).await.unwrap();
    w.shows("the-end").await;
    drop(slow);
    // and one who reads gets all of it (in the same test: the memory above is the whole process')
    let s = server("yes 0123456789 | head -c 50000000; echo the-end").await;
    let mut w = Ws::open(&s, "", &[]).await.unwrap();
    let t = Instant::now();
    w.ended().await;
    println!("50 MB in {:?}", t.elapsed());
    // the terminal writes \r\n for every \n
    assert!(w.seen.len() > 54_000_000 && w.seen.ends_with(b"the-end\r\n"), "{}", w.seen.len());
}

#[tokio::test(flavor = "multi_thread")]
async fn twenty_at_once_and_the_server_stops() {
    let s = server("echo mine:$SESSION; cat").await;
    let t = Instant::now();
    let mut all = futures::future::join_all((10..30).map(|n| {
        let (s, id) = (&s, format!("{n}111111-2222-3333-4444-555555555555"));
        async move {
            let mut w = Ws::open(s, &format!("session={id}"), &[]).await.unwrap();
            w.shows(&format!("mine:{id}")).await;
            w.type_in(&format!("typed-{n}\r")).await;
            w.shows(&format!("typed-{n}\r\ntyped-{n}")).await;
            w
        }
    }))
    .await;
    println!("20 terminals in {:?}", t.elapsed());
    assert_eq!(info(&s).await.as_array().unwrap().len(), 20);
    // two pages that open one session at the same moment get one program
    let q = format!("session={S1}");
    let (mut a, mut b) = tokio::join!(async { Ws::open(&s, &q, &[]).await.unwrap() }, async { Ws::open(&s, &q, &[]).await.unwrap() });
    a.until(|w| !w.told.is_empty()).await;
    b.until(|w| !w.told.is_empty()).await;
    assert_eq!(a.told[0]["pid"], b.told[0]["pid"]);
    let pids: Vec<u64> = all.iter().map(|w| w.told[0]["pid"].as_u64().unwrap()).collect();

    s.app.terminals.stop_all();
    s.app.terminals.stopped().await;
    assert!(info(&s).await.as_array().unwrap().iter().all(|t| t["running"] == false));
    assert_eq!(all[0].ended().await, 143);
    if Path::new("/proc/self").exists() {
        assert!(pids.iter().all(|p| !Path::new(&format!("/proc/{p}")).exists()), "a program is left");
    }
    // and none starts any more
    let mut w = Ws::open(&s, "", &[]).await.unwrap();
    assert_eq!(w.ended().await, 127);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_that_is_not_there() {
    let s = server("/no/such/program").await;
    let mut w = Ws::open(&s, "", &[]).await.unwrap();
    assert_eq!(w.ended().await, 127);
    assert!(w.text().contains("/no/such/program"), "{}", w.text());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_program_gets_a_ticket_and_nobody_gets_the_key() {
    let s = server("echo \"$ZAI_API_KEY.\"; env | grep -c GLM_KEY_FILE; read x; echo done").await;
    let key = "made-up-key-0123456789";
    std::fs::write(&s.app.settings.glm_key_file, format!("{key}\n")).unwrap();
    let mut w = Ws::open(&s, "", &[]).await.unwrap();
    w.shows(".\r\n0\r\n").await;
    let ticket = format!("pbm_{}", w.text().split("pbm_").nth(1).unwrap().split('.').next().unwrap());
    // good for as long as the program runs
    assert!(s.app.tickets.find(&s.app, &ticket).await.is_ok());
    w.type_in("\r").await;
    w.ended().await;
    assert!(s.app.tickets.find(&s.app, &ticket).await.is_err());
    let (log, _) = s.app.log.follow(None);
    let all = format!("{:?} {} {}", w.told, serde_json::to_string(&log).unwrap(), info(&s).await);
    assert!(log.iter().any(|e| e.kind == "term.request" && e.data["ticket"] == true));
    assert!(!all.contains(key) && !all.contains(&ticket) && !w.text().contains(key));
    assert!(!std::fs::read_to_string(s.app.settings.data.join("audit.jsonl")).unwrap_or_default().contains(key));
    // an engine that is not ours does not get it
    s.app.engines.add(Arc::new(purr_engine::fake::FakeEngine::default()));
    let no = Ws::open(&s, "engine=fake", &[]).await.err().unwrap();
    assert_eq!(no, (409, "Fake has no terminal of its own: this session continues in chat only".into()));
}
