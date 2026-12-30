//! The audit log: one JSON line per action, append only, in `audit.jsonl` of the data folder. An action is any /api request
//! that is not a read, plus the pairing link: when, who, from where, what (method and path), the body's fields with
//! secrets masked and long text cut, status, ms. Nothing is ever rewritten or deleted here.

use axum::http::{HeaderMap, Method, Uri};
use serde_json::{Map, Value, json};

use super::pair;
use super::who::{How, Role, Who};
use crate::App;
use crate::core::bus::BusEvent;
use crate::core::files;

const SECRET: [&str; 8] = ["token", "secret", "password", "passwd", "key", "auth", "cookie", "bearer"];

fn is_secret(name: &str) -> bool {
    let n = name.to_lowercase();
    n.contains("pair") || SECRET.iter().any(|s| n.contains(s))
}

/// A body as the log may hold it: secret fields masked, long text and long lists cut.
pub fn mask(v: &Value, depth: usize) -> Value {
    if depth > 3 {
        return json!("…");
    }
    match v {
        Value::String(s) if s.chars().count() > 160 => {
            json!(format!("{}… ({} chars)", s.chars().take(160).collect::<String>(), s.chars().count()))
        }
        Value::Array(a) => Value::Array(a.iter().take(20).map(|x| mask(x, depth + 1)).collect()),
        Value::Object(o) => Value::Object(
            o.iter()
                .take(30)
                .map(|(k, x)| (k.clone(), if is_secret(k) { json!("***") } else { mask(x, depth + 1) }))
                .collect::<Map<_, _>>(),
        ),
        other => other.clone(),
    }
}

/// Is this request written down?
pub fn is_action(method: &Method, uri: &Uri) -> bool {
    if has_pair(uri) {
        return true;
    }
    uri.path().starts_with("/api/")
        && !matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS)
        && !["/api/debug/client", "/api/audit"].contains(&uri.path())
}

pub fn has_pair(uri: &Uri) -> bool {
    uri.query().is_some_and(|q| q.split('&').any(|p| p == "pair" || p.starts_with("pair=")))
}

/// The query as the log may hold it: never a pairing token.
fn clean_query(uri: &Uri) -> Option<String> {
    let q = uri.query().filter(|q| !q.is_empty())?;
    let parts: Vec<String> =
        q.split('&')
            .map(|p| {
                if p.split('=').next().is_some_and(is_secret) {
                    format!("{}=***", p.split('=').next().unwrap_or_default())
                } else {
                    p.into()
                }
            })
            .collect();
    Some(format!("?{}", parts.join("&")).chars().take(200).collect())
}

pub fn who_is(app: &App, headers: &HeaderMap, ip: &str, who: Option<&Who>) -> (String, Value) {
    // a header is worth something only from a proxy of ours; anybody else signs with their own address
    let ours = pair::from_our_proxy(app, ip);
    let h = |k: &str| headers.get(k).filter(|_| ours).and_then(|v| v.to_str().ok());
    let from = json!(h("x-forwarded-for").unwrap_or(ip));
    if let Some(w) = who.filter(|w| matches!(w.how, How::Session | How::Token | How::Tailnet)) {
        let role = if w.role == Role::Admin { "admin" } else { "user" };
        return (format!("{}:{} ({role})", if w.how == How::Tailnet { "tailnet" } else { "user" }, w.login), from);
    }
    if let Some(w) = who.filter(|w| w.how == How::Pass) {
        return (w.name.clone(), json!(ip));
    }
    if app.settings.fenced && who.is_none() && !ours {
        let inside = ip.parse::<std::net::IpAddr>().is_ok_and(|a| a.is_loopback());
        return (if inside { "a command inside, with no pass" } else { "a stranger" }.into(), json!(ip));
    }
    if let Some(l) = pair::tailnet_login(app, headers, ip) {
        return (format!("tailnet:{l}"), from);
    }
    let proxied = h("x-forwarded-for").is_some() || headers.keys().any(|k| k.as_str().starts_with("tailscale-"));
    let paired = h("cookie").is_some_and(|c| c.contains("purrbot_pair="))
        || h("authorization").is_some_and(|a| a.len() > 7 && a[..7].eq_ignore_ascii_case("bearer "));
    let words = match who.map(|w| w.how) {
        Some(How::Pair) => "paired device",
        Some(How::Local) => "this machine",
        _ if !ours => "a stranger",
        _ if proxied && paired => "paired device",
        _ if proxied => "tailnet (unpaired)",
        _ => "this machine",
    };
    (words.into(), from)
}

pub struct Line<'a> {
    pub action: String,
    pub uri: &'a Uri,
    pub headers: &'a HeaderMap,
    pub ip: &'a str,
    pub who: Option<&'a Who>,
    pub body: Option<Value>,
    pub status: u16,
    pub ms: Option<u64>,
}

pub fn write(app: &App, l: Line<'_>) {
    let (who, from) = who_is(app, l.headers, l.ip, l.who);
    let mut row = Map::new();
    row.insert("at".into(), json!(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)));
    row.insert("who".into(), json!(who));
    row.insert("from".into(), from);
    row.insert("action".into(), json!(l.action));
    // a line written at the door (pairing, a stranger refused) has no time and tells no query, as before
    if let Some(q) = clean_query(l.uri).filter(|_| l.ms.is_some()) {
        row.insert("query".into(), json!(q));
    }
    if let Some(b) = l.body {
        row.insert("body".into(), b);
    }
    row.insert("status".into(), json!(l.status));
    if let Some(ms) = l.ms {
        row.insert("ms".into(), json!(ms));
    }
    row.insert("machine".into(), json!(app.settings.machine));
    if files::append_line(&app.settings.data("audit.jsonl"), &Value::Object(row)).is_ok() {
        app.bus.emit(BusEvent::Audit);
    }
}

/// Signing in by a plugin's provider ends with a GET, which is no action: this line says who came back, from where, and
/// how it ended.
pub fn write_sign_in(app: &App, who: Option<&str>, from: &str, plugin: &str, result: &str, status: u16) {
    let at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let action = format!("sign in with {plugin}");
    let row = json!({ "at": at, "who": who, "from": from, "action": action, "result": result, "status": status, "machine": app.settings.machine });
    if files::append_line(&app.settings.data("audit.jsonl"), &row).is_ok() {
        app.bus.emit(BusEvent::Audit);
    }
}

/// The newest lines first (at most 2000, from the last 4 MB).
pub fn read(app: &App, limit: usize) -> Vec<Value> {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = files::open(&app.settings.data("audit.jsonl")) else { return vec![] };
    let size = f.metadata().map(|m| m.len()).unwrap_or(0);
    let _ = f.seek(SeekFrom::Start(size.saturating_sub(4_000_000)));
    let mut bytes = Vec::new();
    let _ = f.read_to_end(&mut bytes);
    let text = String::from_utf8_lossy(&bytes);
    text.lines().rev().take(limit.min(2000)).filter_map(|l| serde_json::from_str(l).ok()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_and_long_text_are_not_written() {
        let v = mask(&json!({ "password": "hunter2", "apiKey": "x", "text": "a".repeat(200), "deep": { "a": { "b": { "c": 1 } } } }), 0);
        assert_eq!((v["password"].as_str(), v["apiKey"].as_str()), (Some("***"), Some("***")));
        assert!(v["text"].as_str().unwrap().ends_with("… (200 chars)"));
        assert_eq!(v["deep"]["a"]["b"]["c"], "…");
        assert_eq!(clean_query(&"/?pair=abc&x=1".parse().unwrap()).unwrap(), "?pair=***&x=1");
    }

    #[test]
    fn nobody_signs_with_a_header_of_their_own() {
        let (app, _d) = App::for_test();
        let h = HeaderMap::from_iter([
            ("tailscale-user-login".parse().unwrap(), "owner@example.com".parse().unwrap()),
            ("x-forwarded-for".parse().unwrap(), "198.51.100.9".parse().unwrap()),
            ("host".parse().unwrap(), "box.example.ts.net".parse().unwrap()),
            ("cookie".parse().unwrap(), "purrbot_pair=guess".parse().unwrap()),
        ]);
        assert_eq!(who_is(&app, &h, "127.0.0.1", None), ("tailnet:owner@example.com".into(), json!("198.51.100.9")));
        assert_eq!(who_is(&app, &h, "192.0.2.4", None), ("a stranger".into(), json!("192.0.2.4")));
        assert_eq!(who_is(&app, &HeaderMap::new(), "192.0.2.4", None).0, "a stranger");
        assert_eq!(who_is(&app, &HeaderMap::new(), "127.0.0.1", None).0, "this machine");
        let paired = Who { how: How::Pair, ..Who::local() };
        assert_eq!(who_is(&app, &HeaderMap::new(), "192.0.2.4", Some(&paired)).0, "paired device");
    }

    #[test]
    fn reads_are_not_actions() {
        let a = |m: Method, u: &str| is_action(&m, &u.parse().unwrap());
        assert!(!a(Method::GET, "/api/config") && a(Method::PUT, "/api/config") && a(Method::GET, "/?pair=x"));
        assert!(!a(Method::POST, "/api/debug/client") && !a(Method::POST, "/other"));
    }
}
