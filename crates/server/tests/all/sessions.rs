//! The sessions a person sees, over real HTTP: the list, the table, one session's messages, what can be done to one, and
//! the stream of events.

use std::path::PathBuf;

use crate::common::{Server, error};
use futures::StreamExt;
use purr_engine::{DenyAll, Turn};
use purrclaws::core::bus::BusEvent;
use purrclaws::sessions::{home, origin};
use purrclaws::testing::{ends, until_so};
use reqwest::Method;
use serde_json::{Value, json};

const A: &str = "11111111-2222-3333-4444-555555555555";
const B: &str = "aaaaaaaa-2222-3333-4444-555555555555";
const NOBODY: &str = "99999999-2222-3333-4444-555555555555";

fn transcript(s: &Server, id: &str, cwd: &str, engine: &str, asked: &str) -> PathBuf {
    let f = home::transcript(&s.app, std::path::Path::new(cwd), id);
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    let lines = [
        json!({ "type": "engine-session", "engine": engine, "session": id, "cwd": cwd, "at": 1000 }),
        json!({ "type": "user", "uuid": "u1", "message": { "role": "user", "content": [{ "type": "text", "text": asked }] } }),
        json!({ "type": "assistant", "uuid": "a1", "message": { "role": "assistant", "model": "m/1", "content": [{ "type": "text", "text": "yes" }] } }),
    ];
    std::fs::write(&f, lines.map(|l| format!("{l}\n")).concat()).unwrap();
    f
}
async fn json_of(s: &Server, path: &str) -> Value {
    let r = s.get(path).await;
    assert_eq!(r.status(), 200, "{path}");
    r.json().await.unwrap()
}
async fn post(s: &Server, path: &str, body: Value) -> reqwest::Response {
    s.ask(Method::POST, path, &[], Some(&body.to_string())).await
}

#[tokio::test]
async fn the_list_and_the_table() {
    let s = Server::start().await;
    let cwd = s.app.settings.home.join("demo");
    std::fs::create_dir_all(&cwd).unwrap();
    let cwd = cwd.to_string_lossy().into_owned();
    transcript(&s, A, &cwd, "thclaws", "Fix the login page");
    transcript(&s, B, "/gone/demo/wt/fix", "omp", "Tidy");
    origin::note(&s.app, A, true, Some("web"), Some("local"));
    let l = json_of(&s, "/api/sessions").await;
    assert_eq!(l.as_array().unwrap().len(), 2);
    let a = l.as_array().unwrap().iter().find(|r| r["sessionId"] == A).unwrap();
    assert_eq!(
        (a["summary"].as_str(), a["origin"].as_str(), a["engine"].as_str()),
        (Some("Fix the login page"), Some("human"), Some("thclaws"))
    );
    assert!(a["humanAt"].is_u64() && a.get("gone").is_none() && a.get("customTitle").is_none());
    assert_eq!(l.as_array().unwrap().iter().find(|r| r["sessionId"] == B).unwrap()["gone"], true);
    assert_eq!(json_of(&s, "/api/sessions?limit=1").await.as_array().unwrap().len(), 1);
    assert_eq!(json_of(&s, "/api/sessions?dir=~/demo").await[0]["sessionId"], A);
    assert_eq!(s.get("/api/sessions?limit=lots").await.status(), 422);
    let t = json_of(&s, "/api/sessions/table?refresh=1").await;
    let b = t["rows"].as_array().unwrap().iter().find(|r| r["sessionId"] == B).unwrap();
    assert_eq!(
        (b["who"].as_str(), b["projectName"].as_str(), b["folder"].as_str(), b["cwd"].as_str()),
        (Some("-"), Some("demo"), Some("wt/fix"), Some("/gone/demo/wt/fix"))
    );
    assert!(t["builtAt"].is_u64() && t["buildMs"].is_u64() && t["refreshing"] == false);
}

#[tokio::test]
async fn messages_and_their_version() {
    let s = Server::start().await;
    transcript(&s, A, "/x", "thclaws", "hello");
    let r = s.get(&format!("/api/sessions/{A}")).await;
    let etag = r.headers()["etag"].to_str().unwrap().to_string();
    assert_eq!(r.headers()["content-type"], "application/json");
    assert_eq!(r.json::<Value>().await.unwrap()[1]["model"], "m/1");
    let r = s.ask(Method::GET, &format!("/api/sessions/{A}"), &[("if-none-match", &etag)], None).await;
    assert_eq!((r.status().as_u16(), r.headers()["etag"].to_str().unwrap()), (304, etag.as_str()));
    assert_eq!(r.text().await.unwrap(), "");
    assert_eq!(json_of(&s, &format!("/api/sessions/{NOBODY}")).await, json!([]));
    assert_eq!(error(s.get("/api/sessions/not-an-id").await).await, (404, "not found".into()));
    assert_eq!(json_of(&s, &format!("/api/sessions/{A}/meta")).await, json!({ "cwd": "/x", "title": "hello" }));
    assert_eq!(error(s.get(&format!("/api/sessions/{NOBODY}/meta")).await).await, (404, "no such session".into()));
}

#[tokio::test]
async fn a_name_a_copy_and_a_bot() {
    let s = Server::start().await;
    let cwd = s.app.settings.home.clone();
    let turn = Turn { cwd: cwd.clone(), prompt: "hello".into(), resume: Some(A.into()), ..Default::default() };
    s.app.engines.get("fake").unwrap().run(turn, std::sync::Arc::new(DenyAll), Default::default()).count().await;
    transcript(&s, A, &cwd.to_string_lossy(), "fake", "hello");
    let at = |what: &str| format!("/api/sessions/{A}/{what}");
    let r = post(&s, &at("rename"), json!({ "title": "  Login  " })).await;
    assert_eq!(r.json::<Value>().await.unwrap(), json!({ "ok": true, "title": "Login" }));
    assert_eq!(error(post(&s, &at("rename"), json!({ "title": " " })).await).await, (400, "empty title".into()));
    assert_eq!(error(post(&s, &format!("/api/sessions/{NOBODY}/rename"), json!({ "title": "x" })).await).await.0, 404);
    s.app.chat.set_busy(A, true);
    assert_eq!(
        error(post(&s, &at("rename"), json!({ "title": "x" })).await).await,
        (409, "this session is being written by chat; rename it when that ends".into())
    );
    // a copy may be made while the original is written
    let f: Value = post(&s, &at("fork"), json!({ "origin": "human", "via": "web" })).await.json().await.unwrap();
    s.app.chat.set_busy(A, false);
    let new = f["sessionId"].as_str().unwrap();
    assert_eq!(json_of(&s, &format!("/api/sessions/{new}/meta")).await["title"], "Login (fork)");
    assert_eq!(json_of(&s, &format!("/api/sessions/{new}")).await.as_array().unwrap().len(), 2);
    assert_eq!(origin::all(&s.app)[new].origin, "human");
    assert_eq!(error(post(&s, &format!("/api/sessions/{NOBODY}/fork"), json!({})).await).await, (404, "no such session".into()));
    // filed under the bot that lives in its folder
    assert_eq!(error(post(&s, &at("file"), json!({})).await).await, (404, "no team workspace has this oracle as a bot".into()));
    let ws = json!({ "id": "purr", "name": "Purr", "kind": "team", "source": { "type": "manual", "path": "" }, "importedAt": "", "teams": [],
        "bots": [{ "id": "mali", "name": "Mali", "cwd": cwd }] });
    std::fs::create_dir_all(s.app.settings.data("workspaces")).unwrap();
    std::fs::write(s.app.settings.data("workspaces/purr.json"), ws.to_string()).unwrap();
    let r = post(&s, &at("file"), json!({ "workspace": "local" })).await;
    assert_eq!(r.json::<Value>().await.unwrap(), json!({ "workspace": "purr", "bot": "mali", "name": "Mali" }));
    let l = json_of(&s, "/api/sessions").await;
    assert_eq!(l.as_array().unwrap().iter().find(|r| r["sessionId"] == A).unwrap()["tag"], "purrbot:purr:mali");
}

#[tokio::test]
async fn events_reach_many_and_a_slow_one_holds_nobody_up() {
    let s = Server::start().await;
    let r = s.get("/api/events").await;
    assert_eq!(r.headers()["content-type"], "text/event-stream");
    assert_eq!(r.headers()["cache-control"], "no-cache, no-transform");
    // one that never reads
    let _slow = s.get("/api/events").await;
    let mut many = Vec::new();
    for _ in 0..20 {
        let mut b = s.get("/api/events").await.bytes_stream();
        assert_eq!(&b.next().await.unwrap().unwrap()[..], b"retry: 2000\ndata: {\"type\":\"hello\"}\n\n");
        many.push(b);
    }
    assert_eq!(s.app.bus.listening(), 22);
    let big = vec![A.to_string(); 100];
    for _ in 0..3000 {
        s.app.bus.emit(BusEvent::Sessions { ids: big.clone() });
        tokio::task::yield_now().await;
    }
    s.app.bus.emit(BusEvent::Tasks);
    // all of them at once, as twenty pages do: read one after the other, the last one waits so long with a full socket
    // that the connection is given up (seen beside busy loops: "Connection timed out")
    futures::future::join_all(many.iter_mut().map(|b| async move {
        let mut text = Vec::new();
        while !String::from_utf8_lossy(&text).contains("tasks.changed") {
            // the end of the piece before: the word may lie across two
            text.drain(..text.len().saturating_sub(20));
            text.extend(ends("the wait for an event", b.next()).await.unwrap().unwrap());
        }
    }))
    .await;
    // when the server stops, the streams end (all but those nobody reads: their connection is cut later)
    s.app.closing.cancel();
    for mut b in many {
        ends("an event stream", async { while b.next().await.is_some() {} }).await;
    }
    until_so("only the two that nobody reads are left", || s.app.bus.listening() <= 2).await;
}

/// The page hears the bus over a WebSocket, which does not count among the six connections a browser opens to one server.
#[tokio::test]
async fn events_over_a_websocket_too() {
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    use tokio_tungstenite::tungstenite::{Error, Message};
    let s = Server::start().await;
    let at = format!("{}/api/events", s.base.replacen("http", "ws", 1));
    let (mut ws, _) = tokio_tungstenite::connect_async(&at).await.unwrap();
    let mut next = async || timeout(Duration::from_secs(5), ws.next()).await.unwrap().map(Result::unwrap);
    assert_eq!(next().await, Some(Message::text(r#"{"type":"hello"}"#)));
    s.app.bus.emit(BusEvent::Sessions { ids: vec![A.into()] });
    assert_eq!(next().await, Some(Message::text(format!(r#"{{"type":"sessions.changed","ids":["{A}"]}}"#))));
    // a page of another site gets none, and nobody hears it without a sign-in
    for (name, value, status) in [("origin", "https://evil.example", 403), ("x-forwarded-for", "203.0.113.9", 401)] {
        let mut r = at.as_str().into_client_request().unwrap();
        r.headers_mut().insert(name, value.parse().unwrap());
        let Err(Error::Http(r)) = tokio_tungstenite::connect_async(r).await else { panic!("{name}: it got in") };
        assert_eq!(r.status(), status, "{name}");
    }
    // the server goes down: the socket is closed properly, and nobody listens on the bus any more
    s.app.closing.cancel();
    assert!(matches!(next().await, Some(Message::Close(_))));
    timeout(Duration::from_secs(5), async {
        while s.app.bus.listening() > 0 {
            tokio::time::sleep(Duration::from_millis(20)).await
        }
    })
    .await
    .unwrap();
}
