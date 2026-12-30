//! purrclaws as an MCP server (streamable HTTP, `/mcp`), for thClaws, Claude Code and any other MCP client:
//!
//!   claude mcp add --transport http purrbot https://<your server>/mcp --header "Authorization: Bearer pbt_..."
//!
//! The token is a personal API token (Settings > Account > API tokens) or the pairing token: the tools act AS that person
//! ([`tools`]). Stateless: every request stands alone, no MCP session id. The few messages of the protocol are read here by
//! hand, as the TypeScript SDK's server read them (its words, its codes, its batches), which the `rmcp` crate does not do.

mod tools;

use std::net::SocketAddr;
use std::sync::Arc;

use axum::body::to_bytes;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::any;
use axum::{Json, Router};
use futures::future::join_all;
use indexmap::IndexMap;
use serde_json::{Map, Value, json};

use super::Routes;
use crate::http::{Fail, How, Who, crowd, pair};
use crate::{App, VERSION};

/// The protocol's versions this server speaks, the newest first.
const VERSIONS: [&str; 5] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05", "2024-10-07"];
const MAX_BODY: usize = 4 * 1024 * 1024;
const MAX_BATCH: usize = 100;

const PARSE: i32 = -32700;
const INVALID: i32 = -32600;
const NO_METHOD: i32 = -32601;
const INTERNAL: i32 = -32603;
const SERVER: i32 = -32000;

pub fn routes() -> Routes {
    Router::new().route("/mcp", any(mcp))
}

async fn mcp(State(app): State<Arc<App>>, who: Who, req: Request) -> Response {
    // for a token's holder: the person this very header names, never a cookie beside it, for the tools send the header on
    let auth = pair::header(req.headers(), "authorization");
    let bearer = auth.get(..7).is_some_and(|b| b.eq_ignore_ascii_case("bearer ")) && auth.len() > 7;
    let (true, true, Some(auth)) = (bearer, matches!(who.how, How::Token | How::Pair), req.headers().get(header::AUTHORIZATION).cloned())
    else {
        return Fail::new(401, "MCP needs Authorization: Bearer <your purrbot API token>").into_response();
    };
    match *req.method() {
        Method::POST => {
            let ip = req.extensions().get::<ConnectInfo<SocketAddr>>().copied();
            let mut headers = pair::way_here(req.headers());
            headers.insert(header::AUTHORIZATION, auth);
            let person = (!who.is_admin()).then(|| who.id.clone());
            post(tools::Caller::new(app, headers, ip, who.is_admin()), person, req).await.unwrap_or_else(|r| *r)
        }
        // no session to end
        Method::DELETE => match version_ok(req.headers()) {
            Ok(()) => StatusCode::OK.into_response(),
            Err(r) => *r,
        },
        // GET too: this server has nothing to say by itself. The old one opened a stream and closed it at once, and the
        // SDK's client asked again every second for as long as it lived; a 405 is the protocol's "no stream here"
        _ => {
            let mut r = refuse(405, SERVER, "Method not allowed.");
            r.headers_mut().insert(header::ALLOW, header::HeaderValue::from_static("POST, DELETE"));
            *r
        }
    }
}

type Refusal = Box<Response>;

/// The request as a whole is refused: a JSON-RPC error that answers no message.
fn refuse(status: u16, code: i32, message: &str) -> Refusal {
    let status = StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_REQUEST);
    Box::new((status, Json(json!({ "jsonrpc": "2.0", "error": { "code": code, "message": message }, "id": null }))).into_response())
}

fn version_ok(h: &HeaderMap) -> Result<(), Refusal> {
    match h.get("mcp-protocol-version").map(|v| String::from_utf8_lossy(v.as_bytes())) {
        Some(v) if !VERSIONS.contains(&v.as_ref()) => {
            let m = format!("Bad Request: Unsupported protocol version: {v} (supported versions: {})", VERSIONS.join(", "));
            Err(refuse(400, SERVER, &m))
        }
        _ => Ok(()),
    }
}

fn is_json(h: &HeaderMap) -> bool {
    let t = pair::header(h, "content-type");
    let (kind, rest) = t.split_once(';').unwrap_or((t, ""));
    kind.trim().eq_ignore_ascii_case("application/json") && !rest.contains(',')
}

/// `person`: who asks, when they have role user. This route reads its body itself, so their share is taken here
/// (`http::crowd`).
async fn post(caller: tools::Caller, person: Option<String>, req: Request) -> Result<Response, Refusal> {
    let (parts, body) = req.into_parts();
    let accept = pair::header(&parts.headers, "accept");
    if !accept.contains("application/json") || !accept.contains("text/event-stream") {
        return Err(refuse(406, SERVER, "Not Acceptable: Client must accept both application/json and text/event-stream"));
    }
    if !is_json(&parts.headers) {
        return Err(refuse(415, SERVER, "Unsupported Media Type: Content-Type must be application/json"));
    }
    let place = caller.app.crowd.place(person.as_deref()).await;
    let bytes = to_bytes(body, MAX_BODY)
        .await
        .map_err(|_| refuse(413, SERVER, &format!("Payload Too Large: Request body must not exceed {MAX_BODY} bytes")))?;
    if person.is_some() && crowd::too_many_values(&bytes, crowd::MOST_VALUES) {
        return Err(refuse(413, SERVER, "Payload Too Large: too many values"));
    }
    let list = match serde_json::from_slice(&bytes) {
        Ok(Value::Array(a)) => a,
        Ok(v) => vec![v],
        Err(_) => return Err(refuse(400, PARSE, "Parse error: Invalid JSON")),
    };
    if list.len() > MAX_BATCH {
        return Err(refuse(400, INVALID, &format!("Invalid Request: Batch must not exceed {MAX_BATCH} messages")));
    }
    drop(place); // read: what a tool does may take long
    let messages: Option<Vec<Message>> = list.into_iter().map(Message::read).collect();
    let messages = messages.ok_or_else(|| refuse(400, PARSE, "Parse error: Invalid JSON-RPC message"))?;
    let starts =
        messages.iter().any(|m| matches!(m, Message::Ask(a) if a.method == "initialize" && initialize_is_wrong(a.params()).is_none()));
    if starts && messages.len() > 1 {
        return Err(refuse(400, INVALID, "Invalid Request: Only one initialization request is allowed"));
    }
    // the first message agrees on a version, every later one names it
    if !starts {
        version_ok(&parts.headers)?;
    }
    // notifications and answers need none
    let asks: Vec<Ask> = messages.into_iter().filter_map(|m| if let Message::Ask(a) = m { Some(a) } else { None }).collect();
    if asks.is_empty() {
        return Ok(StatusCode::ACCEPTED.into_response());
    }
    // one answer per id, in the order they came
    let answers: IndexMap<String, Value> = join_all(asks.iter().map(|a| answer(&caller, a))).await.into_iter().collect();
    let mut answers: Vec<Value> = answers.into_values().collect();
    Ok(if answers.len() == 1 { Json(answers.remove(0)).into_response() } else { Json(answers).into_response() })
}

/// A request that wants an answer.
struct Ask {
    id: Value,
    method: String,
    params: Value,
}
impl Ask {
    fn params(&self) -> &Value {
        &self.params
    }
}

enum Message {
    Ask(Ask),
    /// a notification, or an answer to a request this server never made
    Told,
}

impl Message {
    /// `None`: not JSON-RPC 2.0. Strict, as the SDK is: no other field beside its own.
    fn read(v: Value) -> Option<Self> {
        let Value::Object(mut o) = v else { return None };
        let only = |o: &Map<String, Value>, names: &[&str]| o.keys().all(|k| k == "jsonrpc" || names.contains(&k.as_str()));
        let id_ok = |id: &Value| id.is_string() || is_whole(id);
        if o.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
            return None;
        }
        if o.get("method").is_some_and(Value::is_string) {
            let params = match o.get("params") {
                None => true,
                Some(p) => p.is_object() && meta_ok(p),
            };
            if !params || !only(&o, &["id", "method", "params"]) {
                return None;
            }
            let Some(id) = o.remove("id") else { return Some(Self::Told) };
            let (Some(Value::String(method)), true) = (o.remove("method"), id_ok(&id)) else { return None };
            return Some(Self::Ask(Ask { id, method, params: o.remove("params").unwrap_or_default() }));
        }
        let answered = o.get("result").is_some_and(Value::is_object) && o.get("id").is_some_and(id_ok) && only(&o, &["id", "result"]);
        let failed = o.get("error").is_some_and(|e| is_whole(&e["code"]) && e["message"].is_string())
            && o.get("id").is_none_or(id_ok)
            && only(&o, &["id", "error"]);
        (answered || failed).then_some(Self::Told)
    }
}

fn is_whole(v: &Value) -> bool {
    v.as_f64().is_some_and(|n| n.fract() == 0.0 && n.abs() <= tools::MAX_SAFE)
}
fn meta_ok(params: &Value) -> bool {
    match params.get("_meta") {
        None => true,
        Some(m) => m.is_object() && m.get("progressToken").is_none_or(|t| t.is_string() || is_whole(t)),
    }
}

/// What JavaScript's checker calls a value.
fn type_name(v: Option<&Value>) -> &'static str {
    match v {
        None => "undefined",
        Some(Value::Null) => "null",
        Some(Value::Bool(_)) => "boolean",
        Some(Value::Number(_)) => "number",
        Some(Value::String(_)) => "string",
        Some(Value::Array(_)) => "array",
        Some(Value::Object(_)) => "object",
    }
}

/// The first field that is not what the protocol says, as the SDK's words for it. `want`: path, type, may be missing.
fn wrong(params: &Value, want: &[(&[&str], &str, bool)]) -> Option<String> {
    let mut bad = Vec::new();
    for (path, kind, optional) in want {
        let mut at = (!params.is_null()).then_some(params);
        let mut inside = true;
        for (i, k) in path.iter().enumerate() {
            inside = i == 0 || at.is_some_and(Value::is_object);
            at = if i == 0 { at } else { at.and_then(|v| v.get(k)) };
        }
        let fits = match *kind {
            "string" => at.is_some_and(Value::is_string),
            _ => at.is_some_and(Value::is_object),
        };
        // a field of something that is wrong itself was told with it
        if inside && !fits && !(*optional && at.is_none()) {
            bad.push(json!({ "expected": kind, "code": "invalid_type", "path": path, "message": format!("Invalid input: expected {kind}, received {}", type_name(at)) }));
        }
    }
    (!bad.is_empty()).then(|| serde_json::to_string_pretty(&bad).unwrap_or_default())
}

fn initialize_is_wrong(params: &Value) -> Option<String> {
    wrong(
        params,
        &[
            (&["params"], "object", false),
            (&["params", "protocolVersion"], "string", false),
            (&["params", "capabilities"], "object", false),
            (&["params", "clientInfo"], "object", false),
            (&["params", "clientInfo", "name"], "string", false),
            (&["params", "clientInfo", "version"], "string", false),
        ],
    )
}

async fn answer(caller: &tools::Caller, ask: &Ask) -> (String, Value) {
    let p = &ask.params;
    let out: Result<Value, (i32, String)> = match ask.method.as_str() {
        "initialize" => match initialize_is_wrong(p) {
            Some(w) => Err((INTERNAL, w)),
            None => {
                let version = p["protocolVersion"].as_str().filter(|v| VERSIONS.contains(v)).unwrap_or(VERSIONS[0]);
                Ok(
                    json!({ "protocolVersion": version, "capabilities": { "tools": { "listChanged": true } }, "serverInfo": { "name": "purrbot", "version": VERSION } }),
                )
            }
        },
        "ping" => Ok(json!({})),
        "tools/list" => match wrong(p, &[(&["params"], "object", true), (&["params", "cursor"], "string", true)]) {
            Some(w) => Err((INTERNAL, w)),
            None => Ok(json!({ "tools": tools::list(caller.admin) })),
        },
        "tools/call" if p["task"].is_object() => Err((INTERNAL, "Server does not support task creation (required for tools/call)".into())),
        "tools/call" => {
            let want: &[(&[&str], &str, bool)] =
                &[(&["params"], "object", false), (&["params", "name"], "string", false), (&["params", "arguments"], "record", true)];
            match wrong(p, want) {
                Some(w) => Err((INTERNAL, w)),
                None => {
                    Ok(caller.call(p["name"].as_str().unwrap_or_default(), p["arguments"].as_object().cloned().unwrap_or_default()).await)
                }
            }
        }
        _ => Err((NO_METHOD, "Method not found".into())),
    };
    let v = match out {
        Ok(result) => json!({ "result": result, "jsonrpc": "2.0", "id": ask.id }),
        Err((code, message)) => json!({ "jsonrpc": "2.0", "id": ask.id, "error": { "code": code, "message": message } }),
    };
    (ask.id.to_string(), v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_a_message() {
        let ask = |v: Value| matches!(Message::read(v), Some(Message::Ask(_)));
        let told = |v: Value| matches!(Message::read(v), Some(Message::Told));
        let no = |v: Value| Message::read(v).is_none();
        assert!(
            ask(json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }))
                && ask(json!({ "jsonrpc": "2.0", "id": "a", "method": "x", "params": {} }))
        );
        assert!(told(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })));
        assert!(told(json!({ "jsonrpc": "2.0", "id": 1, "result": {} })));
        assert!(told(json!({ "jsonrpc": "2.0", "error": { "code": 1, "message": "x" } })));
        for v in [
            json!([]),
            json!({ "id": 1, "method": "ping" }),
            json!({ "jsonrpc": "2.0", "id": 1.5, "method": "ping" }),
            json!({ "jsonrpc": "2.0", "id": null, "method": "ping" }),
            json!({ "jsonrpc": "2.0", "id": 1, "method": "ping", "params": [1] }),
            json!({ "jsonrpc": "2.0", "id": 1, "method": "ping", "params": { "_meta": 5 } }),
            json!({ "jsonrpc": "2.0", "id": 1, "method": "ping", "extra": 1 }),
            json!({ "jsonrpc": "2.0", "id": 1 }),
        ] {
            assert!(no(v.clone()), "{v}");
        }
    }

    // the TypeScript SDK's own words (1.32.2)
    #[test]
    fn a_wrong_field_is_named() {
        let w = initialize_is_wrong(&json!({ "protocolVersion": 5, "capabilities": {}, "clientInfo": {} })).unwrap();
        let v: Value = serde_json::from_str(&w).unwrap();
        assert_eq!(
            v[0],
            json!({ "expected": "string", "code": "invalid_type", "path": ["params", "protocolVersion"], "message": "Invalid input: expected string, received number" })
        );
        assert_eq!(v[1]["path"], json!(["params", "clientInfo", "name"]));
        assert_eq!(serde_json::from_str::<Value>(&initialize_is_wrong(&Value::Null).unwrap()).unwrap().as_array().unwrap().len(), 1);
        assert!(
            initialize_is_wrong(&json!({ "protocolVersion": "x", "capabilities": {}, "clientInfo": { "name": "a", "version": "1" } }))
                .is_none()
        );
    }
}
