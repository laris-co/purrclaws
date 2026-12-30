//! The audit log: one JSON line per action, append only, in `audit.jsonl` of the data folder. An action is any /api request
//! that is not a read, plus the pairing link and a terminal: when, who, from where, what (method and path), the body's
//! fields with secrets masked and long text cut, status, ms. Nothing is ever rewritten or deleted here.
//!
//! The page shows the newest lines, so nobody may push others out of sight: a line has a size at most ([`body`], the path),
//! and of what somebody can make as many of as they like only so many are written ([`Refused`]).

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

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
        Value::Object(o) => {
            let field = |(k, x): (&String, &Value)| (cut(k, 60), if is_secret(k) { json!("***") } else { mask(x, depth + 1) });
            let mut m: Map<_, _> = o.iter().take(30).map(field).collect();
            if o.len() > 30 {
                m.insert("…".into(), json!(format!("{} more fields", o.len() - 30)));
            }
            Value::Object(m)
        }
        other => other.clone(),
    }
}

fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// The largest body in a line.
const MOST: usize = 8 * 1024;

/// A request's body for its line. The fields its route takes come first, so made-up ones beside them hide nothing.
pub fn body(v: &Value, schema: Option<&Value>) -> Value {
    let Value::Object(o) = v else { return within(mask(v, 0)) };
    let known = |k: &String| schema.is_some_and(|s| !s["properties"][k].is_null());
    let (mut all, rest): (Map<_, _>, Map<_, _>) = o.clone().into_iter().partition(|(k, _)| known(k));
    all.extend(rest);
    within(mask(&Value::Object(all), 0))
}
// lists of lists of long texts are still long: as many fields as fit
fn within(v: Value) -> Value {
    let size = |v: &Value| v.to_string().len();
    let all = size(&v);
    match v {
        v if all <= MOST => v,
        Value::Object(o) => {
            let (mut left, mut fits) = (MOST, Map::new());
            for (k, x) in o {
                // at most thirty of them, with short names: a field that does not fit is still named
                let x = if size(&x) <= left { x } else { json!("…") };
                left = left.saturating_sub(size(&x));
                fits.insert(k, x);
            }
            fits.insert("…".into(), json!(format!("cut, {all} bytes")));
            Value::Object(fits)
        }
        _ => json!(format!("… ({all} bytes)")),
    }
}

/// Is this request written down?
pub fn is_action(method: &Method, uri: &Uri) -> bool {
    // a terminal is opened with a GET, and runs anything
    if has_pair(uri) || uri.path() == "/api/term" {
        return true;
    }
    uri.path().starts_with("/api/")
        && !matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS)
        && !["/api/debug/client", "/api/audit"].contains(&uri.path())
}

pub fn has_pair(uri: &Uri) -> bool {
    // read as the front door reads it: `%70air` is `pair`
    uri.query().is_some_and(|q| url::form_urlencoded::parse(q.as_bytes()).any(|(k, _)| k == "pair"))
}

/// The query as the log may hold it: never a pairing token.
fn clean_query(uri: &Uri) -> Option<String> {
    let q = uri.query().filter(|q| !q.is_empty())?;
    let parts: Vec<String> = q
        .split('&')
        .map(|p| {
            let name = url::form_urlencoded::parse(p.as_bytes()).next().map(|(k, _)| k.into_owned()).unwrap_or_default();
            if is_secret(&name) { format!("{}=***", p.split('=').next().unwrap_or_default()) } else { p.into() }
        })
        .collect();
    Some(format!("?{}", parts.join("&")).chars().take(200).collect())
}

pub fn who_is(app: &App, headers: &HeaderMap, ip: &str, who: Option<&Who>) -> (String, Value) {
    // a header is worth something only from a proxy of ours, and of a list of addresses only the one it wrote itself
    let from = json!(pair::client_ip(app, headers, ip));
    if let Some(w) = who.filter(|w| matches!(w.how, How::Session | How::Token | How::Tailnet)) {
        let role = if w.role == Role::Admin { "admin" } else { "user" };
        return (format!("{}:{} ({role})", if w.how == How::Tailnet { "tailnet" } else { "user" }, w.login), from);
    }
    if let Some(w) = who.filter(|w| w.how == How::Pass) {
        return (w.name.clone(), json!(ip));
    }
    if app.settings.fenced && who.is_none() && !pair::from_our_proxy(app, ip) {
        let inside = ip.parse::<std::net::IpAddr>().is_ok_and(|a| a.is_loopback());
        return (if inside { "a command inside, with no pass" } else { "a stranger" }.into(), json!(ip));
    }
    if let Some(l) = pair::tailnet_login(app, headers, ip) {
        return (format!("tailnet:{l}"), from);
    }
    let words = match who.map(|w| w.how) {
        Some(How::Pair) => "paired device",
        Some(How::Local) => "this machine",
        _ if !pair::from_our_proxy(app, ip) => "a stranger",
        _ if pair::is_remote(headers, ip) => "tailnet (unpaired)",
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

/// The routes a stranger gets in by: what succeeds there is always written.
const WAYS_IN: [&str; 3] = ["/api/auth/login", "/api/auth/invite", "/api/auth/passkey/verify"];

/// What was refused lately, or done without any key, by who did it.
#[derive(Default)]
pub struct Refused(Mutex<HashMap<String, (Instant, u32)>>);
impl Refused {
    const WINDOW: Duration = Duration::from_secs(600);
    /// lines of one address, and of all together, in that time
    const EACH: u32 = 20;
    const ALL: u32 = 200;
    /// How many of this address were there before this one; `None`: it is not written.
    fn add(&self, from: &str) -> Option<u32> {
        let mut all = self.0.lock().unwrap_or_else(|p| p.into_inner());
        all.retain(|_, (since, _)| since.elapsed() < Self::WINDOW);
        let sum: u32 = all.values().map(|(_, n)| *n).sum();
        let n = &mut all.entry(from.into()).or_insert((Instant::now(), 0)).1;
        (*n < Self::EACH && sum < Self::ALL).then(|| {
            *n += 1;
            *n
        })
    }
}

/// What is added to the last line of one that is written.
const NO_MORE: &str = " (more of these from here are not written down for 10 minutes)";

/// Under which name a line counts against its share, when somebody can make as many of them as they like: a stranger
/// (whatever they are answered, but for getting in), a person with role user who is refused, and another website asking
/// with this computer's rights.
fn share_of(l: &Line<'_>, from: &str) -> Option<String> {
    let refused = (400..500).contains(&l.status);
    match l.who {
        None => {
            let got_in = l.status < 400 && WAYS_IN.contains(&l.uri.path()) || l.status == 302 && has_pair(l.uri);
            (!got_in).then(|| from.into())
        }
        Some(w) if !w.is_admin() && refused => Some(format!("person {}", w.id)),
        Some(_) if matches!(l.status, 403 | 415) => Some(format!("page at {from}")),
        _ => None,
    }
}

pub fn write(app: &App, mut l: Line<'_>) {
    let (who, from) = who_is(app, l.headers, l.ip, l.who);
    if let Some(share) = share_of(&l, from.as_str().unwrap_or_default()) {
        match app.refused.add(&share) {
            None => return,
            Some(Refused::EACH) => l.action += NO_MORE,
            _ => {}
        }
    }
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
    let mut action = format!("sign in with {}", cut(plugin, 40));
    // anybody may call the way back, with anything
    if who.is_none() && status >= 400 {
        match app.refused.add(from) {
            None => return,
            Some(Refused::EACH) => action += NO_MORE,
            _ => {}
        }
    }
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
