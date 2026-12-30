//! `/mcp` over real HTTP. What a real client (the TypeScript SDK) makes of it: `scripts/proof/mcp-client.ts`.

mod common;

use common::{Server, error};
use reqwest::{Method, Response};
use serde_json::{Value, json};

const BOTH: (&str, &str) = ("accept", "application/json, text/event-stream");
const JSON: (&str, &str) = ("content-type", "application/json");

struct Mcp {
    s: Server,
    auth: String,
}
impl Mcp {
    async fn start() -> Self {
        let s = Server::start().await;
        let auth = format!("Bearer {}", purrclaws::http::pair::token(&s.app, false).unwrap());
        Self { s, auth }
    }
    async fn post(&self, body: &Value) -> Response {
        self.s.ask(Method::POST, "/mcp", &[BOTH, JSON, ("authorization", &self.auth)], Some(&body.to_string())).await
    }
    async fn tool(&self, name: &str, args: Value) -> (bool, String) {
        let r =
            self.post(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": args } })).await;
        assert_eq!(r.status(), 200);
        let v: Value = r.json().await.unwrap();
        let v = &v["result"];
        (v["isError"] == true, v["content"][0]["text"].as_str().unwrap().into())
    }
}
fn ping(id: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": "ping" })
}

#[tokio::test]
async fn the_handshake_and_wrong_versions() {
    let m = Mcp::start().await;
    let init = |v: &str| json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": v, "capabilities": {}, "clientInfo": { "name": "t", "version": "1" } } });
    for (asked, given) in [("2025-06-18", "2025-06-18"), ("1999-01-01", "2025-11-25")] {
        let v: Value = m.post(&init(asked)).await.json().await.unwrap();
        assert_eq!(v["result"]["protocolVersion"], given);
        assert_eq!(v["result"]["capabilities"], json!({ "tools": { "listChanged": true } }));
    }
    let r = m.post(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).await;
    assert_eq!((r.status().as_u16(), r.text().await.unwrap()), (202, String::new()));
    let h = [BOTH, JSON, ("authorization", m.auth.as_str()), ("mcp-protocol-version", "1999-01-01")];
    let r = m.s.ask(Method::POST, "/mcp", &h, Some(&ping(json!(1)).to_string())).await;
    assert_eq!(r.status(), 400);
    let v: Value = r.json().await.unwrap();
    assert!(
        v["error"]["message"]
            .as_str()
            .unwrap()
            .starts_with("Bad Request: Unsupported protocol version: 1999-01-01 (supported versions: 2025-11-25")
    );
    assert_eq!(
        m.s.ask(Method::POST, "/mcp", &h, Some(&init("2025-06-18").to_string())).await.status(),
        200,
        "the handshake itself agrees on one"
    );
}

#[tokio::test]
async fn batches() {
    let m = Mcp::start().await;
    let v: Value = m
        .post(&json!([ping(json!("z")), { "jsonrpc": "2.0", "method": "notifications/initialized" }, ping(json!(3))]))
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(v, json!([{ "result": {}, "jsonrpc": "2.0", "id": "z" }, { "result": {}, "jsonrpc": "2.0", "id": 3 }]));
    let v: Value = m.post(&json!([ping(json!(1))])).await.json().await.unwrap();
    assert_eq!(v, json!({ "result": {}, "jsonrpc": "2.0", "id": 1 }));
    assert_eq!(m.post(&json!([])).await.status(), 202);
    assert_eq!(m.post(&json!((0..101).map(|n| ping(json!(n))).collect::<Vec<_>>())).await.status(), 400);
    assert_eq!(m.post(&json!([ping(json!(1)), { "a": 1 }])).await.status(), 400);
}

#[tokio::test]
async fn only_with_a_token() {
    let m = Mcp::start().await;
    let body = ping(json!(1)).to_string();
    let send = async |h: &[(&str, &str)]| {
        let h: Vec<_> = [BOTH, JSON].iter().chain(h).copied().collect();
        m.s.ask(Method::POST, "/mcp", &h, Some(&body)).await
    };
    let words = "MCP needs Authorization: Bearer <your purrbot API token>".to_string();
    assert_eq!(error(send(&[]).await).await, (401, words.clone()), "this computer is an admin, and no token's holder");
    let cookie = format!("purrbot_pair={}", &m.auth[7..]);
    assert_eq!(error(send(&[("cookie", &cookie)]).await).await, (401, words));
    assert_eq!(send(&[("cookie", &cookie), ("authorization", "Bearer pbt_revoked")]).await.status(), 401);
    assert_eq!(send(&[("authorization", &m.auth), ("origin", "https://evil.example")]).await.status(), 403);
    assert_eq!(send(&[("authorization", &m.auth)]).await.status(), 200);
}

#[tokio::test]
async fn other_methods_and_headers() {
    let m = Mcp::start().await;
    let a = ("authorization", m.auth.as_str());
    let r = m.s.ask(Method::GET, "/mcp", &[a, ("accept", "text/event-stream")], None).await;
    assert_eq!(
        (r.status().as_u16(), r.headers()["allow"].to_str().unwrap()),
        (405, "POST, DELETE"),
        "no stream here: a client does not ask again"
    );
    assert_eq!(m.s.ask(Method::DELETE, "/mcp", &[a], None).await.status(), 200);
    let body = ping(json!(1)).to_string();
    assert_eq!(m.s.ask(Method::POST, "/mcp", &[a, JSON, ("accept", "application/json")], Some(&body)).await.status(), 406);
    assert_eq!(m.s.ask(Method::POST, "/mcp", &[a, BOTH, ("content-type", "text/plain")], Some(&body)).await.status(), 415);
    let long = format!(r#"{{"jsonrpc":"2.0","id":1,"method":"ping","params":{{"x":"{}"}}}}"#, "a".repeat(4 * 1024 * 1024));
    assert_eq!(m.s.ask(Method::POST, "/mcp", &[a, BOTH, JSON], Some(&long)).await.status(), 413);
}

#[tokio::test]
async fn the_tools_go_through_the_same_door() {
    let m = Mcp::start().await;
    assert_eq!(m.tool("api_get", json!({ "path": "/api/config" })).await, (false, "{}".into()));
    let put = json!({ "method": "PUT", "path": "/api/config", "body": { "orphanSeconds": 5 } });
    assert_eq!(m.tool("api_call", put).await, (false, "{\n  \"orphanSeconds\": 5\n}".into()));
    let bad = json!({ "method": "PUT", "path": "/api/config", "body": { "orphanSeconds": "x" } });
    assert_eq!(
        m.tool("api_call", bad).await,
        (true, r#"HTTP 422: {"error":"body.orphanSeconds: must be number","on":"body","property":"orphanSeconds"}"#.into())
    );
    assert!(!m.tool("api_get", json!({ "path": "/api/x/../config?a=b c#d" })).await.0, "read as an address");
    assert!(m.tool("api_get", json!({ "path": "http://evil.example/api/" })).await.0);
    assert!(m.tool("read_chat", json!({ "session_id": "../config" })).await.0, "an id is one part of the address");
    assert_eq!(m.tool("nope", json!({})).await, (true, "MCP error -32602: Tool nope not found".into()));
    // a stream without an end is heard for a moment
    let (bad, t) = m.tool("api_get", json!({ "path": "/api/debug" })).await;
    assert!(!bad && t.starts_with("data: {\"seq\":1,"), "{t}");
    // the panel shows the tool, and the route under it
    let calls: Vec<Value> = m.s.app.log.since(0, None).iter().filter(|e| e.kind == "call").map(|e| e.data.clone()).collect();
    assert_eq!((calls[0]["name"].as_str(), calls[1]["name"].as_str()), (Some("MCP api_get"), Some("GET /api/config")));
    assert_eq!(calls[1]["parent"], calls[0]["span"]);
    // and the audit log the action, never the token
    let log = std::fs::read_to_string(m.s.app.settings.data.join("audit.jsonl")).unwrap();
    assert!(log.contains("PUT /api/config") && !log.contains(&m.auth[7..]), "{log}");
    let kept = serde_json::to_string(&m.s.app.log.since(0, None).iter().map(|e| e.data.clone()).collect::<Vec<_>>()).unwrap();
    assert!(!kept.contains(&m.auth[7..]));
}
