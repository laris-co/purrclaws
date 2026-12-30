//! What happens behind the page: the log as a stream, the page's telemetry, times, spans, OpenTelemetry.

use crate::common::{REMOTE, Server, error};
use axum::body::Bytes;
use futures::StreamExt;
use futures::stream::BoxStream;
use purrclaws::testing::ends;
use reqwest::{Method, Response};
use serde_json::{Value, json};

/// The events of a stream, all that were read so far.
struct Reader {
    body: BoxStream<'static, reqwest::Result<Bytes>>,
    text: String,
    seen: Vec<Value>,
}
impl Reader {
    fn new(r: Response) -> Self {
        Self { body: r.bytes_stream().boxed(), text: String::new(), seen: vec![] }
    }
    /// Read on until one matches.
    async fn until(&mut self, last: impl Fn(&Value) -> bool) {
        let mut found = false;
        while !found {
            let c = ends("the wait for an event", self.body.next()).await.expect("the stream goes on").unwrap();
            self.text.push_str(std::str::from_utf8(&c).unwrap());
            while let Some(end) = self.text.find("\n\n") {
                let frame: String = self.text.drain(..end + 2).collect();
                let e: Value = serde_json::from_str(frame.trim().strip_prefix("data: ").unwrap()).unwrap();
                found |= last(&e);
                self.seen.push(e);
            }
        }
    }
}

#[tokio::test]
async fn the_kept_lines_first_then_the_live_ones() {
    let s = Server::start().await;
    s.app.log.add("turn.start", Some("one"), json!({ "n": 1 }));
    s.app.log.add("turn.start", Some("two"), json!({ "n": 2 }));
    s.app.log.add("app.x", None, json!({}));
    let r = s.get("/api/debug?session=one").await;
    assert_eq!(
        (r.headers()["content-type"].to_str().unwrap(), r.headers()["cache-control"].to_str().unwrap()),
        ("text/event-stream", "no-store")
    );
    let (mut mine, mut all) = (Reader::new(r), Reader::new(s.get("/api/debug").await));
    // both have the kept lines, then something happens
    for r in [&mut mine, &mut all] {
        r.until(|e| e["kind"] == "app.x").await;
    }
    s.app.log.add("turn.end", Some("two"), json!({}));
    s.app.log.add("turn.end", Some("one"), json!({}));
    mine.until(|e| e["kind"] == "turn.end").await;
    let mine = mine.seen;
    assert_eq!(mine.iter().map(|e| e["session"].as_str().unwrap_or("-")).collect::<Vec<_>>(), ["one", "-", "one"]);
    all.until(|e| e["kind"] == "turn.end" && e["session"] == "one").await;
    let all = all.seen;
    let numbers: Vec<u64> = all.iter().map(|e| e["seq"].as_u64().unwrap()).collect();
    assert_eq!(numbers, (1..=numbers.len() as u64).collect::<Vec<_>>(), "every event once, in order");
    assert_eq!(all[0].as_object().unwrap().keys().collect::<Vec<_>>(), ["seq", "t", "session", "kind", "data"]);
}

#[tokio::test]
async fn an_open_stream_ends_when_the_server_stops() {
    let s = Server::start().await;
    let r = s.get("/api/debug").await;
    s.app.closing.cancel();
    ends("the stream", r.bytes()).await.unwrap();
}

#[tokio::test]
async fn a_request_is_a_span_with_its_time_and_its_reason() {
    let s = Server::start().await;
    let id = "11111111-2222-3333-4444-555555555555";
    assert_eq!(s.get(&format!("/api/nothing/{id}?x=1")).await.status(), 404);
    assert_eq!(s.ask(Method::PUT, "/api/config", &[], Some(r#"{"orphanSeconds":"x"}"#)).await.status(), 422);
    let r = s.get("/api/config").await;
    let timing = r.headers()["server-timing"].to_str().unwrap();
    assert!(timing.starts_with("app;dur=") && timing.contains(", handle;dur="), "{timing}");
    let all: Vec<Value> = s.app.log.since(0, None).iter().map(|e| serde_json::to_value(&**e).unwrap()).collect();
    let kinds: Vec<&str> = all.iter().map(|e| e["kind"].as_str().unwrap()).collect();
    // a request that is refused before its handler has no span, as before
    assert_eq!(kinds, ["call", "call", "app.http", "app.http", "call", "call", "app.http"]);
    assert_eq!((all[0]["session"].as_str(), all[0]["data"]["name"].as_str()), (Some(id), Some("GET /api/nothing/:id")));
    assert_eq!(all[0]["data"]["info"], json!({ "query": "?x=1" }));
    assert_eq!((all[1]["data"]["phase"].as_str(), all[1]["data"]["error"].as_str()), (Some("end"), Some("not found")));
    assert_eq!(all[2]["data"]["path"], format!("/api/nothing/{id}?x=1"));
}

#[tokio::test]
async fn the_time_tables() {
    let s = Server::start().await;
    s.get("/api/nothing-here").await;
    s.get("/api/config").await;
    s.get("/").await;
    let keys = |v: &Value| v.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
    let of = |v: &Value, route: &str| {
        v.as_array().unwrap().iter().find(|r| r["route"] == route).cloned().unwrap_or_else(|| panic!("{route} in {v}"))
    };
    let routes: Value = s.get("/api/debug/routes").await.json().await.unwrap();
    assert_eq!(keys(&of(&routes, "GET /api/nothing-here")), ["route", "count", "p50", "p95", "max", "totalMs"]);
    let handlers: Value = s.get("/api/debug/handlers").await.json().await.unwrap();
    assert_eq!(keys(&of(&handlers, "GET /api/config")), ["route", "count", "p50", "p95", "max"]);
    of(&handlers, "GET /api/*");
    of(&handlers, "GET /*");
}

#[tokio::test]
async fn the_pages_telemetry() {
    let s = Server::start().await;
    let tell = async |body: &str| s.ask(Method::POST, "/api/debug/client", &[], Some(body)).await;
    assert_eq!(
        tell(r#"{"kind":"fetch.failed!<>","session":"s1","data":{"url":"/?pair=abcdef","status":502}}"#).await.text().await.unwrap(),
        r#"{"ok":true}"#
    );
    for body in ["", "{nope"] {
        assert_eq!(tell(body).await.status(), 200);
    }
    assert_eq!(tell(&format!(r#"{{"kind":"{}","session":null}}"#, "a".repeat(60))).await.status(), 200);
    assert_eq!(error(tell(r#"{"kind":5}"#).await).await, (422, "body.kind: must be string".into()));
    let got: Vec<(String, Value)> = s.app.log.since(0, None).iter().map(|e| (e.kind.clone(), e.data.clone())).collect();
    assert_eq!(got[0], ("app.fetch.failed".into(), json!({ "url": "/?pair=***", "status": 502 })));
    assert_eq!((got[1].clone(), got[3].0.clone()), (("app.client".into(), json!({})), format!("app.{}", "a".repeat(40))));
    assert_eq!(got.len(), 4, "the panel's own requests are not in its log");
}

#[tokio::test]
async fn open_telemetry_is_for_admins() {
    let s = Server::start().await;
    let body = r#"{"resourceLogs":[{"scopeLogs":[{"logRecords":[{"body":{"stringValue":"x"}}]}]}]}"#;
    let send = async |h: &[(&str, &str)], b: &str| s.ask(Method::POST, "/otel/v1/logs", h, Some(b)).await;
    let r = send(&[], body).await;
    assert_eq!((r.status().as_u16(), r.text().await.unwrap()), (200, r#"{"partialSuccess":{},"accepted":1}"#.to_string()));
    assert_eq!(send(&[], "{nope").await.text().await.unwrap(), r#"{"partialSuccess":{},"accepted":0}"#);
    assert_eq!(send(&[REMOTE], body).await.status(), 401);
    assert_eq!(send(&[("origin", "https://evil.example")], body).await.status(), 403);
    assert_eq!(s.app.log.since(0, None).len(), 1);
}
