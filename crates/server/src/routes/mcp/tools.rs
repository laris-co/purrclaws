//! The tools of `/mcp`. Each one calls this server's own API as the person whose token was sent: the request goes through
//! the whole router in this process (no socket), with nothing but their Authorization header on it and what tells where
//! they are. So the front door says who they are, the role table holds as on the web, a token that is revoked in the middle
//! stops at the next call, the audit line has their address, and no argument of a tool can change who asks.

use std::net::SocketAddr;
use std::sync::{Arc, LazyLock, OnceLock};
use std::time::Duration;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{ConnectInfo, Request};
use axum::http::{HeaderMap, Method, header};
use axum::response::Response;
use futures::StreamExt;
use regex::Regex;
use serde_json::{Map, Value, json};
use tower::ServiceExt;

use super::type_name;
use crate::App;
use crate::core::debug::num;

/// JavaScript's largest whole number.
pub const MAX_SAFE: f64 = 9_007_199_254_740_991.0;
/// The largest answer of a route a tool reads.
const MAX_ANSWER: usize = 64 * 1024 * 1024;
/// How long a tool listens to a stream that never ends (/api/debug, /api/events).
const LISTEN: Duration = Duration::from_secs(1);

/// Names, words and schemas, as the TypeScript SDK's server listed them.
static TOOLS: LazyLock<Vec<Value>> = LazyLock::new(|| serde_json::from_str(include_str!("tools.json")).expect("tools.json is JSON"));

fn for_admins(tool: &Value) -> bool {
    matches!(tool["name"].as_str(), Some("api_get" | "api_call"))
}

pub fn list(admin: bool) -> Vec<&'static Value> {
    TOOLS.iter().filter(|t| admin || !for_admins(t)).collect()
}

fn text(t: impl Into<String>) -> Value {
    json!({ "content": [{ "type": "text", "text": t.into() }] })
}
fn failed(t: impl Into<String>) -> Value {
    json!({ "content": [{ "type": "text", "text": t.into() }], "isError": true })
}
fn pretty(v: Value) -> Value {
    text(serde_json::to_string_pretty(&whole(v)).unwrap_or_default())
}
// `3.0` is written `3`, as JavaScript does
fn whole(v: Value) -> Value {
    match v {
        Value::Number(n) if n.is_f64() => num(n.as_f64().unwrap_or_default()),
        Value::Array(a) => a.into_iter().map(whole).collect(),
        Value::Object(o) => o.into_iter().map(|(k, x)| (k, whole(x))).collect::<Map<_, _>>().into(),
        v => v,
    }
}
fn cut(t: &str, n: usize) -> String {
    t.chars().take(n).collect()
}
// encodeURIComponent
fn part(s: &str) -> String {
    let plain = |b: &u8| b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(b);
    s.bytes().map(|b| if plain(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// The person a request of `/mcp` comes from, and the API as they see it.
pub struct Caller {
    pub(super) app: Arc<App>,
    /// their Authorization, and how they came here (`pair::way_here`)
    headers: HeaderMap,
    ip: Option<ConnectInfo<SocketAddr>>,
    pub admin: bool,
    /// made at the first call (a ping needs none)
    api: OnceLock<Router>,
}

impl Caller {
    pub fn new(app: Arc<App>, headers: HeaderMap, ip: Option<ConnectInfo<SocketAddr>>, admin: bool) -> Self {
        Self { api: OnceLock::new(), app, headers, ip, admin }
    }

    async fn ask(&self, method: Method, path: &str, body: Option<Value>) -> Response {
        // read as an address, so what a model writes (`..`, spaces, a fragment) means what it means in a browser
        let url = url::Url::parse(&format!("{}{path}", self.app.own_url()));
        let uri = url.map(|u| u[url::Position::BeforePath..url::Position::AfterQuery].to_string()).unwrap_or_else(|_| "/api/".into());
        let mut req = Request::builder().method(method).uri(uri);
        if let Some(h) = req.headers_mut() {
            h.extend(self.headers.clone());
        }
        if let Some(ip) = self.ip {
            req = req.extension(ip);
        }
        if body.is_some() {
            req = req.header(header::CONTENT_TYPE, "application/json");
        }
        let body = body.map(|b| Body::from(b.to_string())).unwrap_or_default();
        match req.body(body) {
            Ok(r) => {
                self.api.get_or_init(|| crate::router(self.app.clone())).clone().oneshot(r).await.unwrap_or_else(|never| match never {})
            }
            Err(e) => axum::response::IntoResponse::into_response(crate::http::Fail::bad(e.to_string())),
        }
    }

    /// The answer's words, when it is a yes; else what the tool says instead.
    async fn read(&self, method: Method, path: &str, body: Option<Value>) -> Result<String, Value> {
        let r = self.ask(method, path, body).await;
        let status = r.status();
        let t = words(r).await;
        if status.is_success() { Ok(t) } else { Err(failed(format!("HTTP {}: {}", status.as_u16(), cut(&t, 2000)))) }
    }
    async fn json(&self, path: &str) -> Result<Value, Value> {
        let t = self.read(Method::GET, path, None).await?;
        serde_json::from_str(&t).map_err(|e| failed(format!("the answer of {path} is not JSON: {e}")))
    }
    /// One route, its answer as it is.
    async fn pass(&self, method: Method, path: &str, body: Option<Value>) -> Value {
        match self.read(method, path, body).await {
            Ok(t) => serde_json::from_str(&t).map(pretty).unwrap_or_else(|_| text(cut(&t, 20_000))),
            Err(v) => v,
        }
    }

    /// Run a tool. What goes wrong is said in its result (`isError`), for the model to read.
    pub async fn call(&self, name: &str, args: Map<String, Value>) -> Value {
        let Some(tool) = list(self.admin).into_iter().find(|t| t["name"] == name) else {
            return failed(format!("MCP error -32602: Tool {name} not found"));
        };
        let bad = check(&tool["inputSchema"], &args);
        if !bad.is_empty() {
            return failed(format!("MCP error -32602: Input validation error: Invalid arguments for tool {name}: {}", bad.join("\n")));
        }
        // the panel's call tree shows the tool, and the routes it called under it
        let session = args.get("session_id").and_then(Value::as_str).filter(|s| purr_engine::is_session_id(s));
        let span = self.app.log.open(&format!("MCP {name}"), json!({}), session);
        let out = span.here().within(self.run(name, &args)).await.unwrap_or_else(|v| v);
        span.end((out["isError"] == true).then(|| cut(out["content"][0]["text"].as_str().unwrap_or_default(), 300)));
        out
    }

    async fn run(&self, name: &str, args: &Map<String, Value>) -> Result<Value, Value> {
        let arg = |k: &str| args.get(k).and_then(Value::as_str);
        let count = |k: &str, or: u64| args.get(k).and_then(Value::as_f64).map_or(or, |n| n as u64);
        let id = arg("session_id").unwrap_or_default();
        Ok(match name {
            "whoami" => self.pass(Method::GET, "/api/me", None).await,
            "list_bots" => self.bots().await?,
            "list_chats" => {
                let rows = self.json(&format!("/api/sessions?limit={}", count("limit", 30))).await?;
                pretty(rows.as_array().into_iter().flatten().map(chat).collect())
            }
            "read_chat" => {
                let messages = self.json(&format!("/api/sessions/{}", part(id))).await?;
                let messages = messages.as_array().map(Vec::as_slice).unwrap_or_default();
                let last = &messages[messages.len().saturating_sub(count("last", 20) as usize)..];
                let said: Vec<String> = last.iter().filter_map(said).collect();
                text(if said.is_empty() { "(no text yet)".into() } else { said.join("\n\n") })
            }
            "send_message" => self.send(args, Duration::from_secs(count("wait_seconds", 120))).await,
            "list_permission_asks" => self.pass(Method::GET, "/api/approvals", None).await,
            "answer_permission" => {
                let mut body = Map::from_iter([("allow".to_string(), args["allow"].clone())]);
                body.extend(args.get("reason").map(|r| ("reason".to_string(), r.clone())));
                let path = format!("/api/approvals/{}", part(arg("id").unwrap_or_default()));
                self.pass(Method::POST, &path, Some(body.into())).await
            }
            "stop_turn" => self.pass(Method::POST, "/api/turn/stop", Some(json!({ "sessionId": id }))).await,
            "api_get" => self.pass(Method::GET, arg("path").unwrap_or_default(), None).await,
            "api_call" => {
                let method = arg("method").and_then(|m| m.parse().ok()).unwrap_or(Method::POST);
                let body = args.get("body").cloned().unwrap_or_else(|| json!({}));
                self.pass(method, arg("path").unwrap_or_default(), Some(body)).await
            }
            other => failed(format!("the tool {other} is listed and not built")),
        })
    }

    async fn bots(&self) -> Result<Value, Value> {
        let mut out = Vec::new();
        for w in self.json("/api/workspaces").await?.as_array().into_iter().flatten() {
            let Some(id) = w["id"].as_str().filter(|id| *id != "local") else { continue };
            let Ok(d) = self.json(&format!("/api/workspaces/{}", part(id))).await else { continue };
            for b in d["bots"].as_array().into_iter().flatten() {
                let mut row = Map::from_iter([("workspace".to_string(), json!(id))]);
                copy(&mut row, b, &[("bot", "id"), ("name", "name"), ("title", "title")]);
                out.push(Value::Object(row));
            }
        }
        Ok(pretty(out.into()))
    }

    async fn folder(&self, ws: &str, bot: &str) -> Result<Value, Value> {
        let team = self.json(&format!("/api/workspaces/{}", part(ws))).await?;
        let its = team["bots"].as_array().into_iter().flatten().find(|b| b["id"] == bot).map(|b| b["cwd"].clone());
        its.filter(Value::is_string).ok_or_else(|| failed(format!("no bot \"{bot}\" in {ws}: list_bots has their ids")))
    }

    /// A turn, waited for: its answer, or what there is of it when the time is up (the turn itself runs on).
    async fn send(&self, args: &Map<String, Value>, wait: Duration) -> Value {
        let or_null = |k: &str| args.get(k).cloned().unwrap_or_default();
        let given = |k: &str| args.get(k).and_then(Value::as_str).filter(|s| !s.is_empty());
        let mut order = json!({
            "prompt": args["text"], "sessionId": or_null("session_id"), "workspace": or_null("workspace"), "bot": or_null("bot"), "origin": "human", "via": "mcp"
        });
        // a bot works in its own folder. A person's turn is put there by the role table; an admin's runs where it says, and
        // the old server let it say nothing: their talk with a bot ran in the home folder, without the bot's files
        if let (true, None, Some(ws), Some(bot)) = (self.admin, given("session_id"), given("workspace"), given("bot")) {
            match self.folder(ws, bot).await {
                Ok(cwd) => order["cwd"] = cwd,
                Err(v) => return v,
            }
        }
        let mut heard = Heard { session: args.get("session_id").and_then(Value::as_str).unwrap_or_default().into(), ..Default::default() };
        let turn = async {
            let r = self.ask(Method::POST, "/api/turn", Some(order)).await;
            let status = r.status();
            if !status.is_success() {
                return Some(failed(format!("HTTP {}: {}", status.as_u16(), words(r).await)));
            }
            let (mut body, mut buf) = (r.into_body().into_data_stream(), Vec::new());
            while let Some(chunk) = body.next().await {
                match chunk {
                    Ok(c) => buf.extend_from_slice(&c),
                    Err(e) => return Some(failed(format!("the turn failed: {e}"))),
                }
                while let Some(end) = buf.iter().position(|b| *b == b'\n') {
                    let line: Vec<u8> = buf.drain(..=end).collect();
                    let Ok(event) = serde_json::from_slice::<Value>(&line) else { continue };
                    if let Some(why) = heard.event(&event) {
                        return Some(failed(format!("the turn failed: {why}")));
                    }
                }
            }
            None
        };
        match tokio::time::timeout(wait, turn).await {
            Ok(Some(failed)) => failed,
            // the old server gave an empty answer here, as if the bot had nothing to say
            Ok(None) if heard.failed && heard.answer().is_empty() => failed("the turn failed"),
            Ok(None) => pretty(json!({ "session_id": heard.session, "answer": heard.answer() })),
            Err(_) => pretty(json!({
                "session_id": heard.session, "still_running": true, "so_far": heard.answer(), "waiting_for_permission": heard.asks
            })),
        }
    }
}

/// A body as text. A stream that never ends is heard for a moment only.
async fn words(r: Response) -> String {
    let endless = r.headers().get(header::CONTENT_TYPE).is_some_and(|t| t.as_bytes().starts_with(b"text/event-stream"));
    let mut all = Vec::new();
    if endless {
        let mut body = r.into_body().into_data_stream();
        let listen = async {
            while let Some(Ok(c)) = body.next().await {
                all.extend_from_slice(&c);
                if all.len() > MAX_ANSWER {
                    break;
                }
            }
        };
        let _ = tokio::time::timeout(LISTEN, listen).await;
    } else {
        match to_bytes(r.into_body(), MAX_ANSWER).await {
            Ok(b) => all = b.into(),
            Err(e) => return format!("the answer could not be read: {e}"),
        }
    }
    String::from_utf8_lossy(&all).into_owned()
}

/// What a turn said so far.
#[derive(Default)]
struct Heard {
    session: String,
    /// the words since the last tool call
    words: String,
    /// the last whole message, for an engine that does not stream
    whole: String,
    asks: Vec<Value>,
    failed: bool,
}
impl Heard {
    /// One line of the turn. `Some`: it failed, and why.
    fn event(&mut self, e: &Value) -> Option<String> {
        match e["type"].as_str().unwrap_or_default() {
            "init" => self.session = e["sessionId"].as_str().unwrap_or(&self.session).into(),
            "delta" => self.words.push_str(e["text"].as_str().unwrap_or_default()),
            "assistant" => {
                let blocks = e["blocks"].as_array().into_iter().flatten().filter(|b| b["type"] == "text");
                if let Some(t) = blocks.filter_map(|b| b["text"].as_str()).rfind(|t| !t.is_empty()) {
                    self.whole = t.into();
                }
            }
            "user" => self.words.clear(),
            "approval" => {
                let mut row = Map::new();
                copy(&mut row, e, &[("id", "id"), ("tool", "tool"), ("input", "input")]);
                self.asks.push(Value::Object(row));
            }
            "result" => self.failed = e["isError"] == true,
            "error" => return Some(e["message"].as_str().unwrap_or_default().into()),
            _ => {}
        }
        None
    }
    fn answer(&self) -> &str {
        if self.words.is_empty() { self.whole.trim() } else { self.words.trim() }
    }
}

// the fields that are there: (new name, old name)
fn copy(to: &mut Map<String, Value>, from: &Value, names: &[(&str, &str)]) {
    to.extend(names.iter().filter_map(|(new, old)| Some((new.to_string(), from.get(old)?.clone()))));
}

fn chat(x: &Value) -> Value {
    let mut row = Map::new();
    copy(&mut row, x, &[("id", "sessionId"), ("title", "summary"), ("folder", "cwd")]);
    let changed = x["lastModified"].as_f64().and_then(|ms| chrono::DateTime::from_timestamp_millis(ms as i64));
    row.insert("changed".into(), json!(changed.map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))));
    if x["owner"].as_str().is_some_and(|o| !o.is_empty()) {
        copy(&mut row, x, &[("owner", "owner")]);
    }
    row.into()
}

fn said(m: &Value) -> Option<String> {
    let blocks = m["blocks"].as_array().into_iter().flatten().filter_map(|b| match b["type"].as_str()? {
        "text" => b["text"].as_str().filter(|t| !t.is_empty()).map(String::from),
        "tool_use" => Some(format!("[tool {}]", b["name"].as_str().unwrap_or_default())),
        _ => None,
    });
    let t = blocks.collect::<Vec<_>>().join("\n");
    let role = m["role"].as_str().or_else(|| m["type"].as_str()).unwrap_or_default();
    (!t.is_empty()).then(|| format!("{role}: {t}"))
}

/// The arguments against the tool's own schema, in the words of the old server's checker (zod): every field that is wrong.
fn check(schema: &Value, args: &Map<String, Value>) -> Vec<String> {
    let required = |k: &str| schema["required"].as_array().is_some_and(|r| r.iter().any(|x| x == k));
    let mut bad = Vec::new();
    for (k, s) in schema["properties"].as_object().into_iter().flatten() {
        let v = args.get(k);
        if v.is_none() && !required(k) {
            continue;
        }
        bad.extend(wrong(s, v).into_iter().map(|w| format!("{w} at {k}")));
    }
    bad
}

fn wrong(s: &Value, v: Option<&Value>) -> Vec<String> {
    if let Some(options) = s["enum"].as_array() {
        let names = || options.iter().map(Value::to_string).collect::<Vec<_>>().join("|");
        return if v.is_some_and(|v| options.contains(v)) { vec![] } else { vec![format!("Invalid option: expected one of {}", names())] };
    }
    let kind = s["type"].as_str().unwrap_or_default();
    let not = |want: &str| vec![format!("Invalid input: expected {want}, received {}", type_name(v))];
    match (kind, v) {
        ("string", Some(Value::String(t))) => {
            let mut bad = Vec::new();
            if let Some(n) = s["minLength"].as_u64().filter(|n| (t.encode_utf16().count() as u64) < *n) {
                bad.push(format!("Too small: expected string to have >={n} characters"));
            }
            if let Some(p) = s["pattern"].as_str()
                && !Regex::new(p).is_ok_and(|r| r.is_match(t))
            {
                bad.push(format!("Invalid string: must match pattern /{p}/"));
            }
            bad
        }
        ("integer", Some(Value::Number(n))) => {
            let n = n.as_f64().unwrap_or(f64::NAN);
            if n.fract() != 0.0 {
                return not("int");
            }
            let mut bad = Vec::new();
            if n > MAX_SAFE {
                bad.push(format!("Too big: expected int to be <={MAX_SAFE}"));
            } else if n < -MAX_SAFE {
                bad.push(format!("Too small: expected int to be >=-{MAX_SAFE}"));
            }
            if let Some(m) = s["minimum"].as_f64().filter(|m| n < *m) {
                bad.push(format!("Too small: expected number to be >={m}"));
            }
            if let Some(m) = s["maximum"].as_f64().filter(|m| n > *m) {
                bad.push(format!("Too big: expected number to be <={m}"));
            }
            bad
        }
        ("boolean", Some(Value::Bool(_))) | ("object", Some(Value::Object(_))) => vec![],
        ("integer", _) => not("number"),
        ("object", _) => not("record"),
        (other, _) => not(other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bad(tool: &str, args: Value) -> String {
        let t = TOOLS.iter().find(|t| t["name"] == tool).unwrap();
        check(&t["inputSchema"], args.as_object().unwrap()).join("; ")
    }

    // every line here is what the Bun server said (2026-12-30)
    #[test]
    fn wrong_arguments_in_the_old_words() {
        for (tool, args, want) in [
            ("list_chats", json!({ "limit": 0 }), "Too small: expected number to be >=1 at limit"),
            ("list_chats", json!({ "limit": 1.5 }), "Invalid input: expected int, received number at limit"),
            ("list_chats", json!({ "limit": null }), "Invalid input: expected number, received null at limit"),
            (
                "list_chats",
                json!({ "limit": 1e20 }),
                "Too big: expected int to be <=9007199254740991 at limit; Too big: expected number to be <=200 at limit",
            ),
            (
                "read_chat",
                json!({ "session_id": 5, "last": 0 }),
                "Invalid input: expected string, received number at session_id; Too small: expected number to be >=1 at last",
            ),
            ("send_message", json!({ "text": "" }), "Too small: expected string to have >=1 characters at text"),
            (
                "answer_permission",
                json!({}),
                "Invalid input: expected string, received undefined at id; Invalid input: expected boolean, received undefined at allow",
            ),
            ("api_get", json!({ "path": "/mcp" }), r"Invalid string: must match pattern /^\/(api|openapi)\// at path"),
            (
                "api_call",
                json!({ "method": "GET", "path": "/api/x", "body": "x" }),
                r#"Invalid option: expected one of "POST"|"PUT"|"DELETE" at method; Invalid input: expected record, received string at body"#,
            ),
            ("api_call", json!({ "method": "PUT", "path": "/api/x", "body": {}, "more": 1 }), ""),
        ] {
            assert_eq!(bad(tool, args.clone()), want, "{tool} {args}");
        }
    }

    #[test]
    fn a_user_has_no_admin_tools() {
        let names = |a: bool| list(a).iter().map(|t| t["name"].as_str().unwrap()).collect::<Vec<_>>();
        assert_eq!(names(true).len(), 10);
        assert_eq!(
            names(false),
            ["whoami", "list_bots", "list_chats", "read_chat", "send_message", "list_permission_asks", "answer_permission", "stop_turn"]
        );
    }

    #[test]
    fn the_answer_is_the_words_after_the_last_tool() {
        let mut h = Heard::default();
        for e in [
            json!({ "type": "init", "sessionId": "s" }),
            json!({ "type": "delta", "text": "let me look" }),
            json!({ "type": "approval", "id": "a", "tool": "Write", "input": { "x": 1 }, "forAdmin": true }),
            json!({ "type": "user", "blocks": [] }),
            json!({ "type": "delta", "text": " done " }),
            json!({ "type": "assistant", "blocks": [{ "type": "text", "text": "done" }, { "type": "tool_use" }] }),
        ] {
            assert_eq!(h.event(&e), None);
        }
        assert_eq!(
            (h.session.as_str(), h.answer(), h.asks[0].clone()),
            ("s", "done", json!({ "id": "a", "tool": "Write", "input": { "x": 1 } }))
        );
        assert_eq!(h.event(&json!({ "type": "error", "message": "no" })).as_deref(), Some("no"));
        h.words.clear();
        assert_eq!(h.answer(), "done");
    }

    /// A caller whose API is only a turn that says these lines, then waits as long.
    fn hears(status: u16, lines: Vec<Value>, then: Duration) -> (Caller, crate::tempdir::Dir) {
        let (app, dir) = App::for_test();
        let turn = move |axum::Json(order): axum::Json<Value>| async move {
            assert_eq!((order["origin"].as_str(), order["via"].as_str(), &order["bot"]), (Some("human"), Some("mcp"), &json!("alpha")));
            let body = async_stream::stream! {
                for l in lines {
                    // in two pieces: a line is not a chunk
                    let l = format!("{l}\n");
                    let (a, b) = l.split_at(5);
                    yield Ok::<_, std::io::Error>(a.to_string());
                    yield Ok(b.to_string());
                }
                tokio::time::sleep(then).await;
            };
            Response::builder().status(status).body(Body::from_stream(body)).unwrap()
        };
        let c = Caller::new(app, HeaderMap::new(), None, false);
        let _ = c.api.set(Router::new().route("/api/turn", axum::routing::post(turn)));
        (c, dir)
    }
    fn args() -> Map<String, Value> {
        json!({ "text": "hi", "workspace": "w", "bot": "alpha" }).as_object().unwrap().clone()
    }

    #[tokio::test]
    async fn a_message_waits_for_the_answer_and_no_longer_than_asked() {
        let say = |t: &str| json!({ "type": "delta", "text": t });
        let start = json!({ "type": "init", "sessionId": "s1" });
        let read = |v: Value| serde_json::from_str::<Value>(v["content"][0]["text"].as_str().unwrap()).unwrap();
        let (c, _d) = hears(200, vec![start.clone(), say("hel"), say("lo ")], Duration::ZERO);
        assert_eq!(read(c.call("send_message", args()).await), json!({ "session_id": "s1", "answer": "hello" }));
        let card = json!({ "type": "approval", "id": "a", "tool": "Write", "input": {} });
        let (c, _d) = hears(200, vec![start, say("wait"), card], Duration::from_secs(60));
        // a slow machine may need more than the first limit to hear all three lines
        let mut v = Value::Null;
        for limit in [100, 1000, 5000, 25_000] {
            v = read(c.send(&args(), Duration::from_millis(limit)).await);
            if !v["waiting_for_permission"][0].is_null() {
                break;
            }
        }
        assert_eq!(
            v,
            json!({ "session_id": "s1", "still_running": true, "so_far": "wait", "waiting_for_permission": [{ "id": "a", "tool": "Write", "input": {} }] })
        );
    }

    #[tokio::test]
    async fn an_admins_talk_with_a_bot_runs_in_the_bots_folder() {
        let (app, _d) = App::for_test();
        let c = Caller::new(app, HeaderMap::new(), None, true);
        let api = Router::new()
            .route(
                "/api/workspaces/w",
                axum::routing::get(|| async { axum::Json(json!({ "bots": [{ "id": "alpha", "cwd": "/bots/alpha" }] })) }),
            )
            .route(
                "/api/turn",
                axum::routing::post(|axum::Json(o): axum::Json<Value>| async move {
                    format!("{}\n", json!({ "type": "delta", "text": o["cwd"] }))
                }),
            );
        let _ = c.api.set(api);
        assert_eq!(c.call("send_message", args()).await, pretty(json!({ "session_id": "", "answer": "/bots/alpha" })));
        let mut other = args();
        other.insert("bot".into(), json!("beta"));
        assert_eq!(c.call("send_message", other).await, failed("no bot \"beta\" in w: list_bots has their ids"));
    }

    #[tokio::test]
    async fn a_turn_that_fails_says_why() {
        for (status, line, want) in [
            (200, json!({ "type": "error", "message": "no key" }), "the turn failed: no key"),
            (200, json!({ "type": "result", "isError": true }), "the turn failed"),
            (403, json!({ "error": "not your session" }), "HTTP 403: {\"error\":\"not your session\"}\n"),
        ] {
            let (c, _d) = hears(status, vec![line], Duration::ZERO);
            assert_eq!(c.call("send_message", args()).await, failed(want));
        }
    }

    #[test]
    fn chats_and_messages_as_text() {
        let c = chat(&json!({ "sessionId": "s", "summary": "t", "cwd": null, "lastModified": 1798630437314u64, "more": 1 }));
        assert_eq!(c, json!({ "id": "s", "title": "t", "folder": null, "changed": "2026-12-30T11:33:57.314Z" }));
        let m = json!({ "type": "assistant", "blocks": [{ "type": "thinking", "text": "hm" }, { "type": "text", "text": "hi" }, { "type": "tool_use", "name": "Bash" }] });
        assert_eq!(said(&m).unwrap(), "assistant: hi\n[tool Bash]");
        assert_eq!(part("../users?x=1"), "..%2Fusers%3Fx%3D1");
    }
}
