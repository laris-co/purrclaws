//! The way to the model for programs that must not have its key (`http::model`), over real HTTP, with a stand-in for Z.ai
//! that writes down what it was asked.

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use common::{REMOTE, Server};
use futures::StreamExt;
use herdr_sdk::fake::{FakeHerdr, result};
use purr_engine::Key;
use reqwest::Method;
use serde_json::{Value, json};
use tokio::sync::Notify;

const KEY: &str = "made-up-server-key-123";
const CHAT: &str = "/api/model/zai/chat/completions";
const MESSAGES: &str = "/api/model/zai/v1/messages";

/// What the stand-in saw of a request.
#[derive(Debug, Clone)]
struct Seen {
    at: String,
    headers: Vec<(String, String)>,
    bytes: usize,
}
impl Seen {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
}

#[derive(Default)]
struct Zai {
    seen: Mutex<Vec<Seen>>,
    /// the last piece of a "slow" answer waits for this
    go_on: Notify,
    /// answers that ended before their last piece: whoever asked is gone
    left: AtomicUsize,
}
impl Zai {
    fn last(&self) -> Seen {
        self.seen.lock().unwrap().last().cloned().expect("Z.ai was asked")
    }
    fn asked(&self) -> usize {
        self.seen.lock().unwrap().len()
    }
}
struct Leaves(Arc<Zai>, bool);
impl Drop for Leaves {
    fn drop(&mut self) {
        if !self.1 {
            self.0.left.fetch_add(1, Ordering::SeqCst);
        }
    }
}

/// The prompt says what happens.
async fn zai(State(z): State<Arc<Zai>>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let headers: Vec<_> = parts.headers.iter().map(|(k, v)| (k.to_string(), String::from_utf8_lossy(v.as_bytes()).into())).collect();
    let mut seen = Seen { at: parts.uri.to_string(), headers, bytes: 0 };
    let mut all = Vec::new();
    let mut body = body.into_data_stream();
    while let Some(Ok(b)) = body.next().await {
        seen.bytes += b.len();
        all.extend_from_slice(&b[..b.len().min(1000)]);
    }
    z.seen.lock().unwrap().push(seen);
    let v: Value = serde_json::from_slice(&all).unwrap_or_default();
    let say = v["say"].as_str().unwrap_or_default().to_string();
    let sse = [("content-type", "text/event-stream"), ("x-request-id", "r-1"), ("set-cookie", "zai=1"), ("server", "zai")];
    match say.as_str() {
        "401" => {
            let words = json!({ "error": { "code": "1001", "message": format!("the key {KEY} is wrong") } });
            (StatusCode::UNAUTHORIZED, axum::Json(words)).into_response()
        }
        "429" => (StatusCode::TOO_MANY_REQUESTS, [("retry-after", "17"), ("x-ratelimit-reset", "17")], "slowly").into_response(),
        "elsewhere" => (StatusCode::TEMPORARY_REDIRECT, [("location", "https://evil.example/")], "").into_response(),
        "slow" => {
            let pieces = async_stream::stream! {
                let mut l = Leaves(z.clone(), false);
                yield Ok::<_, std::io::Error>(Bytes::from_static(b"data: first\n\n"));
                z.go_on.notified().await;
                yield Ok(Bytes::from_static(b"data: last\n\n"));
                l.1 = true;
            };
            (sse, Body::from_stream(pieces)).into_response()
        }
        "breaks" => {
            let pieces = async_stream::stream! {
                yield Ok::<_, std::io::Error>(Bytes::from_static(b"data: first\n\n"));
                tokio::time::sleep(Duration::from_millis(50)).await; // or not even the first is sent
                yield Err(std::io::Error::other("gone"));
            };
            (sse, Body::from_stream(pieces)).into_response()
        }
        // the key in the middle of an answer, cut by the pieces
        "key" => {
            let (a, b) = KEY.split_at(9);
            let pieces = [format!("data: it is {a}"), format!("{b}, really\n\n")].map(|p| Ok::<_, std::io::Error>(Bytes::from(p)));
            (sse, Body::from_stream(futures::stream::iter(pieces))).into_response()
        }
        other => {
            let other = other.to_string();
            let pieces = async_stream::stream! {
                for n in 0..5 {
                    yield Ok::<_, std::io::Error>(Bytes::from(format!("data: {other} {n}\n\n")));
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            };
            (sse, Body::from_stream(pieces)).into_response()
        }
    }
}

struct Rig {
    s: Server,
    zai: Arc<Zai>,
}
impl Rig {
    async fn start() -> Self {
        Self::start_at(None).await
    }
    /// `own`: the server's `ZAI_BASE_URL`, as a path on the stand-in.
    async fn start_at(own: Option<&'static str>) -> Self {
        let zai_ = Arc::new(Zai::default());
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let host = format!("http://{}", l.local_addr().unwrap());
        let app = axum::Router::new().fallback(zai).with_state(zai_.clone());
        tokio::spawn(async move { axum::serve(l, app).await });
        let s = Server::start_with(move |s| {
            s.zai_base_url = own.map(|path| format!("{host}{path}"));
            s.model_host = host;
        })
        .await;
        std::fs::write(&s.app.settings.glm_key_file, format!("{KEY}\n")).unwrap();
        Self { s, zai: zai_ }
    }
    async fn ask(&self, path: &str, token: &str, say: &str) -> reqwest::Response {
        let bearer = format!("Bearer {token}");
        self.s.ask(Method::POST, path, &[("authorization", &bearer)], Some(&json!({ "say": say }).to_string())).await
    }
    fn calls(&self) -> Vec<Value> {
        self.s.app.log.since(0, None).into_iter().filter(|e| e.kind == "model.call").map(|e| e.data.clone()).collect()
    }
    /// The log's lines of the calls, once there are this many: the last one is written when its stream is dropped.
    async fn logged(&self, n: usize) -> Vec<Value> {
        until(|| self.calls().len() >= n).await;
        self.calls()
    }
}

async fn until(what: impl Fn() -> bool) {
    let t = Instant::now();
    while !what() {
        assert!(t.elapsed() < Duration::from_secs(10), "it did not happen in 10 s");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// The status, and the words a client shows.
async fn no(r: reqwest::Response) -> (u16, String) {
    let status = r.status().as_u16();
    let v: Value = r.json().await.unwrap_or_default();
    (status, v["error"]["message"].as_str().unwrap_or_default().to_string())
}

#[tokio::test]
async fn the_answer_comes_piece_by_piece_and_the_key_is_put_on_here() {
    let r = Rig::start().await;
    let t = r.s.app.tickets.give("omp", None);
    let auth = format!("Bearer {}", t.token());
    let heads = [("authorization", auth.as_str()), ("user-agent", "omp/1"), ("anthropic-version", "2023-06-01"), ("cookie", "a=b")];
    let a = r.s.ask(Method::POST, &format!("{MESSAGES}?beta=true"), &heads, Some(r#"{"say":"slow"}"#)).await;
    assert_eq!((a.status().as_u16(), &a.headers()["content-type"]), (200, &"text/event-stream".parse().unwrap()));
    assert!(a.headers().get("set-cookie").is_none() && a.headers()["x-request-id"] == "r-1");
    let mut pieces = a.bytes_stream();
    // the last piece is not even made yet
    assert_eq!(pieces.next().await.unwrap().unwrap(), "data: first\n\n");
    assert_eq!(r.zai.left.load(Ordering::SeqCst), 0);
    r.zai.go_on.notify_one();
    assert_eq!(pieces.next().await.unwrap().unwrap(), "data: last\n\n");
    assert!(pieces.next().await.is_none());

    let seen = r.zai.last();
    assert_eq!(seen.at, "/api/anthropic/v1/messages?beta=true");
    assert_eq!(seen.header("authorization"), Some(format!("Bearer {KEY}").as_str()));
    assert_eq!((seen.header("user-agent"), seen.header("anthropic-version")), (Some("omp/1"), Some("2023-06-01")));
    assert_eq!((seen.header("x-api-key"), seen.header("cookie")), (None, None));
    assert_eq!((seen.header("content-length"), seen.header("transfer-encoding")), (Some("14"), None), "sent as it came");
    assert!(!format!("{seen:?}").contains("pbm_"), "the ticket stays here");

    // the other door, with the ticket where an Anthropic client has its key
    let a = r.s.ask(Method::POST, CHAT, &[("x-api-key", t.token())], Some(r#"{"say":"hi"}"#)).await;
    assert!(a.text().await.unwrap().ends_with("data: hi 4\n\n"));
    let seen = r.zai.last();
    assert_eq!((seen.at.as_str(), seen.header("x-api-key")), ("/api/coding/paas/v4/chat/completions", Some(KEY)));
    assert_eq!(seen.header("authorization"), None);

    let calls = r.logged(2).await;
    assert_eq!(
        (&calls[0]["for"], &calls[0]["route"], &calls[0]["status"], &calls[0]["end"]),
        (&json!("omp"), &json!("/v1/messages"), &json!(200), &json!("whole"))
    );
    let log = serde_json::to_string(&r.s.app.log.since(0, None).iter().map(|e| e.data.clone()).collect::<Vec<_>>()).unwrap();
    assert!(!log.contains(KEY) && !log.contains(t.token()), "{log}");
}

#[tokio::test]
async fn thclaws_own_program_goes_where_its_chat_goes_and_omp_to_zai() {
    for (own, goes_to) in [(None, "/api/coding/paas/v4/chat/completions"), (Some("/gateway/v4"), "/gateway/v4/chat/completions")] {
        let r = Rig::start_at(own).await;
        let t = r.s.app.tickets.give("terminal", None);
        let a = r.ask("/api/model/thclaws/chat/completions", t.token(), "hi").await;
        assert_eq!(a.status().as_u16(), 200);
        a.text().await.unwrap();
        assert_eq!(r.zai.last().at, goes_to);
        // omp's door does not move with it
        r.ask(CHAT, t.token(), "hi").await.text().await.unwrap();
        assert_eq!(r.zai.last().at, "/api/coding/paas/v4/chat/completions");
        // and nothing else is behind thClaws' door
        assert_eq!(r.ask("/api/model/thclaws/v1/messages", t.token(), "hi").await.status().as_u16(), 404);
    }
}

/// omp's `models.yml` is in the agent's home: it moves nothing here. Only the server's environment does.
#[tokio::test]
async fn omp_goes_where_the_servers_environment_says() {
    let elsewhere = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let there = format!("http://{}", elsewhere.local_addr().unwrap());
    let seen = Arc::new(Zai::default());
    let app = axum::Router::new().fallback(zai).with_state(seen.clone());
    tokio::spawn(async move { axum::serve(elsewhere, app).await });
    let own = format!("{there}/zai");
    let s = Server::start_with(move |s| {
        s.omp_base_url = Some(own);
        s.model_host = "http://127.0.0.1:9".into(); // nobody is there
    })
    .await;
    std::fs::write(&s.app.settings.glm_key_file, format!("{KEY}\n")).unwrap();
    let t = s.app.tickets.give("omp", None);
    let auth = format!("Bearer {}", t.token());
    for (path, at) in [(CHAT, "/zai/chat/completions"), (MESSAGES, "/zai/v1/messages")] {
        let a = s.ask(Method::POST, path, &[("authorization", &auth)], Some(r#"{"say":"hi"}"#)).await;
        assert_eq!(a.status().as_u16(), 200);
        a.text().await.unwrap();
        assert_eq!(seen.last().at, at);
    }
}

#[tokio::test]
async fn who_goes_takes_the_call_along() {
    let r = Rig::start().await;
    let t = r.s.app.tickets.give("omp", None);
    let mut pieces = r.ask(CHAT, t.token(), "slow").await.bytes_stream();
    assert!(pieces.next().await.unwrap().is_ok());
    drop(pieces);
    until(|| r.zai.left.load(Ordering::SeqCst) == 1).await;
    assert_eq!(r.logged(1).await[0]["end"], "the asker went");
}

#[tokio::test]
async fn a_ticket_ends_with_what_it_was_made_for() {
    let r = Rig::start().await;
    let t = r.s.app.tickets.give("terminal", None);
    let token = t.token().to_string();
    let mut pieces = r.ask(CHAT, &token, "slow").await.bytes_stream();
    assert!(pieces.next().await.unwrap().is_ok());
    drop(t);
    // what runs on it stops, and does not look like a whole answer
    assert!(pieces.next().await.unwrap().is_err());
    until(|| r.zai.left.load(Ordering::SeqCst) == 1).await;
    let (status, words) = no(r.ask(CHAT, &token, "hi").await).await;
    assert!(status == 401 && words.contains("is over"), "{status} {words}");
    assert_eq!(r.zai.asked(), 1);
}

#[tokio::test]
async fn nothing_else_opens_it_and_it_opens_nothing_else() {
    let r = Rig::start().await;
    let t = r.s.app.tickets.give("omp", None);
    let pair = purrclaws::http::pair::token(&r.s.app, false).unwrap();
    for wrong in
        ["", "pbm_", "pbm_0123456789012345678901234567890123456789012", KEY, &pair, "pbt_x", &t.token()[..20], &t.token().to_uppercase()]
    {
        assert_eq!(no(r.ask(CHAT, wrong, "hi").await).await.0, 401, "{wrong}");
    }
    assert_eq!(no(r.s.ask(Method::POST, CHAT, &[], Some("{}")).await).await.0, 401, "this computer alone is not enough");

    let auth = format!("Bearer {}", t.token());
    let with = |more: (&'static str, &'static str)| vec![("authorization", auth.clone()), (more.0, more.1.to_string())];
    let from = async |more: (&'static str, &'static str), method: Method, path: &str| {
        let h = with(more);
        let h: Vec<_> = h.iter().map(|(k, v)| (*k, v.as_str())).collect();
        no(r.s.ask(method, path, &h, Some("{}")).await).await.0
    };
    let plain = ("x-a", "b");
    for path in [
        "/api/model/zai/models",
        "/api/model/zai/v1/models",
        "/api/model/zai/v1/messages/",
        "/api/model/zai/v1/messages/count_tokens",
        "/api/model/zai/%2e%2e/v1/messages",
        "/api/model/openai/chat/completions",
        "/api/model/https://evil.example/chat/completions",
        "/api/model/x",
    ] {
        assert_eq!(from(plain, Method::POST, path).await, 404, "{path}");
    }
    assert_eq!(from(plain, Method::GET, CHAT).await, 405);
    assert_eq!(from(plain, Method::PUT, CHAT).await, 405);
    // from another computer, through a proxy, by another name (a page that points its own at 127.0.0.1), from a page
    for more in [
        REMOTE,
        ("cf-ray", "1"),
        ("tailscale-user-login", "a@example.com"),
        ("host", "evil.example:4747"),
        ("origin", "http://127.0.0.1:4747"),
    ] {
        assert_eq!(from(more, Method::POST, CHAT).await, 403, "{more:?}");
    }
    assert_eq!(r.zai.asked(), 0);

    // and at the server's own routes a ticket is a wrong key, also from this computer
    for (m, path) in [(Method::GET, "/api/config"), (Method::POST, "/api/turn"), (Method::GET, "/api/me"), (Method::POST, "/api/pair")] {
        assert_eq!(r.s.ask(m, path, &[("authorization", &auth)], Some("{}")).await.status(), 401, "{path}");
    }
}

#[tokio::test]
async fn what_zai_says_comes_back_without_the_key() {
    let r = Rig::start().await;
    let t = r.s.app.tickets.give("omp", None);
    let (status, words) = no(r.ask(CHAT, t.token(), "401").await).await;
    assert_eq!((status, words.as_str()), (401, "the key <key> is wrong"));
    let a = r.ask(CHAT, t.token(), "429").await;
    assert_eq!(
        (a.status().as_u16(), &a.headers()["retry-after"], &a.headers()["x-ratelimit-reset"]),
        (429, &"17".parse().unwrap(), &"17".parse().unwrap())
    );
    assert_eq!(a.text().await.unwrap(), "slowly");
    assert_eq!(r.ask(CHAT, t.token(), "key").await.text().await.unwrap(), "data: it is <key>, really\n\n");
    // it goes nowhere else, whatever Z.ai says
    let a = r.ask(CHAT, t.token(), "elsewhere").await;
    assert!(a.status() == 502 && a.headers().get("location").is_none());
    // an answer that breaks off is not one that ended
    let mut pieces = r.ask(CHAT, t.token(), "breaks").await.bytes_stream();
    assert!(pieces.next().await.unwrap().is_ok() && pieces.next().await.unwrap().is_err());
}

#[tokio::test]
async fn no_network_and_no_key_are_said_in_words() {
    let s = Server::start().await; // its Z.ai is a closed port
    let t = s.app.tickets.give("omp", None);
    let auth = format!("Bearer {}", t.token());
    let ask = async || no(s.ask(Method::POST, CHAT, &[("authorization", &auth)], Some("{}")).await).await;
    let (status, words) = ask().await;
    assert!(status == 401 && words.contains("no Z.ai (GLM) key"), "{words}");
    std::fs::write(&s.app.settings.glm_key_file, KEY).unwrap();
    let (status, words) = ask().await;
    assert!(status == 502 && words.contains("cannot be reached"), "{words}");
}

#[tokio::test]
async fn a_request_that_is_too_large_is_not_passed_on() {
    let r = Rig::start().await;
    let t = r.s.app.tickets.give("omp", None);
    let auth = format!("Bearer {}", t.token());
    let url = format!("{}{CHAT}", r.s.base);
    // it says so itself: Z.ai is not even asked
    let big = vec![b' '; 32 * 1024 * 1024 + 1];
    let a = r.s.http.post(&url).header("authorization", &auth).body(big).send().await;
    // the server may close before all of it was sent
    assert!(a.map_or(true, |a| a.status() == 413));
    assert_eq!(r.zai.asked(), 0);
    // it does not say so: it is counted on the way, and what arrives there is never whole
    let pieces = futures::stream::iter((0..40).map(|_| Ok::<_, std::io::Error>(vec![b' '; 1024 * 1024])));
    let a = r.s.http.post(&url).header("authorization", &auth).body(reqwest::Body::wrap_stream(pieces)).send().await;
    assert!(a.map_or(true, |a| a.status() == 413));
    until(|| r.calls().iter().any(|c| c["end"] == "too large")).await;
    // the largest one passes
    let most = [br#"{"say":"hi"}"#.to_vec(), vec![b' '; 32 * 1024 * 1024 - 12]].concat();
    let a = r.s.http.post(&url).header("authorization", &auth).body(most).send().await.unwrap();
    assert_eq!((a.status().as_u16(), r.zai.last().bytes), (200, 32 * 1024 * 1024));
}

#[tokio::test]
async fn thirty_at_once_each_gets_its_own() {
    let r = Rig::start().await;
    let t = r.s.app.tickets.give("omp", None);
    let all = futures::future::join_all((0..30).map(|n| {
        let (r, token) = (&r, t.token());
        async move { r.ask(if n % 2 == 0 { CHAT } else { MESSAGES }, token, &format!("number-{n}")).await.text().await.unwrap() }
    }))
    .await;
    for (n, text) in all.iter().enumerate() {
        assert_eq!(*text, (0..5).map(|i| format!("data: number-{n} {i}\n\n")).collect::<String>());
    }
    // far more than an engine needs waits its turn
    let slow = futures::future::join_all((0..64).map(|_| r.ask(CHAT, t.token(), "slow"))).await;
    assert!(slow.iter().all(|a| a.status() == 200));
    let a = r.ask(CHAT, t.token(), "hi").await;
    assert_eq!((a.status().as_u16(), &a.headers()["retry-after"]), (429, &"1".parse().unwrap()));
    drop(slow);
    until(|| r.zai.left.load(Ordering::SeqCst) == 64).await;
    assert_eq!(r.ask(CHAT, t.token(), "hi").await.status(), 200);
}

#[tokio::test]
async fn a_ticket_knows_its_key() {
    let r = Rig::start().await;
    let (servers, own) = (r.s.app.tickets.give("omp", None), r.s.app.tickets.give("turn", Some(&Key::new("made-up-key-of-ann"))));
    let key = async |t: &str| {
        assert_eq!(r.ask(CHAT, t, "hi").await.status(), 200);
        r.zai.last().header("authorization").unwrap().to_string()
    };
    assert_eq!(key(servers.token()).await, format!("Bearer {KEY}"));
    assert_eq!(key(own.token()).await, "Bearer made-up-key-of-ann");
    // a key that was changed counts for the next call, on the same ticket
    std::fs::write(&r.s.app.settings.glm_key_file, "made-up-newer-key").unwrap();
    assert_eq!(key(servers.token()).await, "Bearer made-up-newer-key");
}

/// herdr with one pane, and the numbers of the programs in it besides its shell.
fn herdr(r: &Rig, programs: Arc<Mutex<Vec<u32>>>) -> FakeHerdr {
    let h = FakeHerdr::start(&r.s.app.settings.home.join(".config/herdr"), "team");
    h.on("pane.process_info", move |_| {
        let all: Vec<_> = programs.lock().unwrap().iter().map(|p| json!({ "pid": p, "name": "omp" })).collect();
        result(json!({ "process_info": { "pane_id": "w1:p1", "shell_pid": 10, "foreground_processes": all } }))
    });
    h
}

#[tokio::test]
async fn a_panes_ticket_is_good_after_a_restart_and_only_while_its_program_runs() {
    let r = Rig::start().await;
    let running = Arc::new(Mutex::new(vec![10, 4_000_001]));
    let h = herdr(&r, running.clone());
    let app = &r.s.app;
    let t = app.tickets.for_pane(None, "/x".into(), "server".into());
    let token = t.token().to_string();
    t.stays(app, "team", "w1:p1");
    assert_eq!(r.ask(CHAT, &token, "hi").await.status(), 200);
    let file = app.settings.data.join("model-tickets.json");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(!text.contains(&token) && !text.contains("pbm_") && text.contains("w1:p1"), "{text}");
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);

    // the next server knows it by its hash
    let next = purrclaws::App::for_test_with(app.settings.clone());
    assert!(next.tickets.find(&next, &token).await.is_err());
    next.tickets.read(&next);
    assert!(next.tickets.find(&next, &token).await.is_ok());

    // herdr gives a pane that moves to another space another number: the program is found again there
    h.on("pane.process_info", |p| match p["pane_id"].as_str() {
        Some("w7:p7") => {
            let all = [10, 4_000_001].map(|p| json!({ "pid": p, "name": "omp" }));
            result(json!({ "process_info": { "pane_id": "w7:p7", "shell_pid": 10, "foreground_processes": all } }))
        }
        _ => herdr_sdk::fake::error("pane_not_found", "no such pane"),
    });
    h.on("pane.list", |_| result(json!({ "panes": [{ "pane_id": "w7:p7", "workspace_id": "w7", "tab_id": "w7:t1" }] })));
    let next = purrclaws::App::for_test_with(app.settings.clone());
    next.tickets.read(&next);
    assert!(next.tickets.find(&next, &token).await.is_ok());
    assert!(std::fs::read_to_string(&file).unwrap().contains("w7:p7"));

    // the program ended and another one runs in that pane: over, and forgotten
    let programs = running.clone();
    h.on("pane.process_info", move |_| {
        let all: Vec<_> = programs.lock().unwrap().iter().map(|p| json!({ "pid": p, "name": "omp" })).collect();
        result(json!({ "process_info": { "pane_id": "w7:p7", "shell_pid": 10, "foreground_processes": all } }))
    });
    *running.lock().unwrap() = vec![10, 4_000_002];
    let later = purrclaws::App::for_test_with(app.settings.clone());
    later.tickets.read(&later);
    assert!(later.tickets.find(&later, &token).await.is_err());
    assert_eq!(std::fs::read_to_string(&file).unwrap().trim(), "[]");
}
