//! The server's own log, kept in memory and shown by the page's bug button (GET /api/debug). Names and sizes, never a
//! secret: what goes in here can be read by every admin, so [`Log::add`] masks what looks like one ([`scrub`]) whoever
//! wrote it.
//!
//! It also holds the call tree of the panel's Calls tab. A span knows its parent through a task-local, so what a route
//! calls nests under the route by itself: [`Log::traced`], [`Log::tried`], [`Log::traced_now`]. A task or a blocking thread
//! that is started inside a span takes it along with [`here`].

use std::borrow::Cow;
use std::collections::{HashSet, VecDeque};
use std::fmt::Display;
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, RwLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use regex::{Regex, RegexSet};
use serde::Serialize;
use serde_json::{Map, Value, json};
use tokio::sync::watch;

/// ms since epoch
pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// A number as JavaScript writes it: `3`, not `3.0`.
pub fn num(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 9e15 { json!(n as i64) } else { json!(n) }
}

/// Milliseconds with one decimal.
pub fn ms1(ms: f64) -> Value {
    num((ms * 10.0).round() / 10.0)
}

#[derive(Debug, Clone, Serialize)]
pub struct DebugEvent {
    pub seq: u64,
    pub t: u64,
    pub session: Option<String>,
    pub kind: String,
    pub data: Value,
}

/// The log keeps the newest events: so many, and together so large (roughly, in bytes).
const KEEP: usize = 4000;
const ALL: usize = 64 * 1024 * 1024;
/// The largest event, and the longest kind and session: a client says all three.
const HEAVY: usize = 256 * 1024;
const NAME: usize = 200;

#[derive(Default)]
struct Kept {
    events: VecDeque<(usize, Arc<DebugEvent>)>,
    weight: usize,
}

pub struct Log {
    kept: Mutex<Kept>,
    /// the number of the newest event: a reader waits here, then reads what it has not seen
    newest: watch::Sender<u64>,
    spans: AtomicU64,
    /// secrets this server knows by heart (the pairing token, the GLM key): never in the log, wherever they stand
    hidden: RwLock<HashSet<String>>,
}

impl Default for Log {
    fn default() -> Self {
        Self { kept: Default::default(), newest: watch::channel(0).0, spans: AtomicU64::new(0), hidden: Default::default() }
    }
}

impl Log {
    fn kept(&self) -> MutexGuard<'_, Kept> {
        self.kept.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn add(&self, kind: &str, session: Option<&str>, data: Value) {
        let mut data = not_too_heavy(data);
        let (kind, session) = {
            let hidden = self.hidden.read().unwrap_or_else(|p| p.into_inner());
            scrub(&mut data, false, &hidden);
            let name = |s: &str| clean(s, &hidden).chars().take(NAME).collect::<String>();
            (name(kind), session.map(name))
        };
        let weight = weigh(&data, usize::MAX);
        let mut kept = self.kept();
        let seq = *self.newest.borrow() + 1;
        kept.weight += weight;
        kept.events.push_back((weight, Arc::new(DebugEvent { seq, t: now_ms(), session, kind, data })));
        while kept.events.len() > KEEP || kept.weight > ALL {
            let Some((gone, _)) = kept.events.pop_front() else { break };
            kept.weight -= gone;
        }
        // still under the lock, so numbers and order agree
        self.newest.send_replace(seq);
    }

    /// Never show this value in the log.
    pub fn hide(&self, secret: &str) {
        let known = |h: &HashSet<String>| secret.len() < 8 || h.contains(secret);
        if !known(&self.hidden.read().unwrap_or_else(|p| p.into_inner())) {
            self.hidden.write().unwrap_or_else(|p| p.into_inner()).insert(secret.into());
        }
    }

    /// What is kept after event number `seq`: of one session (and what belongs to none), or everything.
    pub fn since(&self, seq: u64, session: Option<&str>) -> Vec<Arc<DebugEvent>> {
        let kept = self.kept();
        let first = kept.events.front().map_or(0, |(_, e)| e.seq);
        let skip = (seq + 1).saturating_sub(first) as usize;
        kept.events
            .iter()
            .skip(skip)
            .map(|(_, e)| e)
            .filter(|e| session.is_none_or(|s| e.session.as_deref().is_none_or(|x| x == s)))
            .cloned()
            .collect()
    }
    /// Changes when something was written; its value is the newest event's number.
    pub fn newest(&self) -> watch::Receiver<u64> {
        self.newest.subscribe()
    }

    /// What is kept now, and the way to hear of more.
    pub fn follow(&self, session: Option<&str>) -> (Vec<Arc<DebugEvent>>, watch::Receiver<u64>) {
        let newest = self.newest();
        (self.since(0, session), newest)
    }

    /// Open a span by hand; [`Open::end`] closes it. `None`: the session of the span around it.
    pub fn open(&self, name: &str, info: Value, session: Option<&str>) -> Open<'_> {
        let parent = here();
        let session = session.map(Arc::from).or_else(|| parent.as_ref().and_then(|p| p.session.clone()));
        let span: Arc<str> = format!("s{}", self.spans.fetch_add(1, Ordering::Relaxed) + 1).into();
        let o = Open {
            log: self,
            here: Here { span, session },
            parent: parent.map(|p| p.span),
            name: name.into(),
            t0: Instant::now(),
            ended: false,
        };
        let mut d = o.row("start");
        d.insert("info".into(), info);
        self.add("call", o.here.session.as_deref(), Value::Object(d));
        o
    }

    /// Run this and show it in the call tree, with its time.
    pub async fn traced<T>(&self, name: &str, info: Value, work: impl Future<Output = T>) -> T {
        let o = self.open(name, info, None);
        let out = o.here().within(work).await;
        o.end(None);
        out
    }
    /// As [`Log::traced`], for work that can fail: the span says why.
    pub async fn tried<T, E: Display>(&self, name: &str, info: Value, work: impl Future<Output = Result<T, E>>) -> Result<T, E> {
        let o = self.open(name, info, None);
        let out = o.here().within(work).await;
        o.end(out.as_ref().err().map(|e| e.to_string()));
        out
    }
    /// As [`Log::traced`], for work that does not wait.
    pub fn traced_now<T>(&self, name: &str, info: Value, work: impl FnOnce() -> T) -> T {
        let o = self.open(name, info, None);
        let out = o.here().enter(work);
        o.end(None);
        out
    }
}

/// A place in the call tree.
#[derive(Debug, Clone)]
pub struct Here {
    span: Arc<str>,
    session: Option<Arc<str>>,
}

tokio::task_local! {
    static HERE: Here;
}

/// The span this code runs in: take it into a new task (`within`) or a blocking thread (`enter`).
pub fn here() -> Option<Here> {
    HERE.try_with(Clone::clone).ok()
}

impl Here {
    pub async fn within<T>(self, work: impl Future<Output = T>) -> T {
        HERE.scope(self, work).await
    }
    pub fn enter<T>(self, work: impl FnOnce() -> T) -> T {
        HERE.sync_scope(self, work)
    }
}

/// A span that is open. Dropped without an end (the client went away in the middle), it says so, or the panel would show
/// it as running for ever.
pub struct Open<'a> {
    log: &'a Log,
    here: Here,
    parent: Option<Arc<str>>,
    name: String,
    t0: Instant,
    ended: bool,
}

impl Open<'_> {
    pub fn here(&self) -> Here {
        self.here.clone()
    }
    pub fn end(mut self, error: Option<String>) {
        self.close(error);
    }
    fn row(&self, phase: &str) -> Map<String, Value> {
        let mut d = Map::new();
        d.insert("span".into(), json!(&*self.here.span));
        d.insert("parent".into(), json!(self.parent.as_deref()));
        d.insert("name".into(), json!(self.name));
        d.insert("phase".into(), json!(phase));
        d
    }
    fn close(&mut self, error: Option<String>) {
        if std::mem::replace(&mut self.ended, true) {
            return;
        }
        let mut d = self.row("end");
        d.insert("ms".into(), ms1(self.t0.elapsed().as_secs_f64() * 1000.0));
        if let Some(e) = error {
            d.insert("error".into(), json!(e));
        }
        self.log.add("call", self.here.session.as_deref(), Value::Object(d));
    }
}
impl Drop for Open<'_> {
    fn drop(&mut self) {
        self.close(Some("given up before it ended".into()));
    }
}

/// The longest text of one field: an image or a whole file in an engine's event would fill the memory 4000 times over.
const LONG: usize = 20_000;

/// Does a field with this name hold a secret? (`tokenName`, `input_tokens` and `tokens` do not.)
fn is_secret(name: &str) -> bool {
    let n: String = name.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect();
    [
        "password",
        "passwd",
        "passphrase",
        "secret",
        "token",
        "apikey",
        "authorization",
        "cookie",
        "cookies",
        "privatekey",
        "accesskey",
        "secretkey",
        "glmkey",
    ]
    .iter()
    .any(|s| n.ends_with(s))
}

static SHAPES: LazyLock<Vec<(Regex, &str)>> = LazyLock::new(|| {
    [
        // our own: API tokens, the passes and the owner's token, tickets for the model and the two cookies
        (r"pbt_[A-Za-z0-9_-]{6,}", "pbt_***"),
        (r"pbm_[A-Za-z0-9_-]{6,}", "pbm_***"),
        // by their shape: a pass is made for every turn, so a list of them would only grow
        (r"pb([ho])_[A-Za-z0-9_-]{16,}", "pb${1}_***"),
        (r"(purrbot_(?:pair|user)=)[^;\s]+", "$1***"),
        // a header, and what an address carries: pairing and invite links, the way back from a sign-in provider
        (r"(?i)\b(bearer )[A-Za-z0-9._~+/=-]{8,}", "$1***"),
        (r#"(?i)([?&#](?:pair|invite|code|state|key|[a-z_-]*(?:token|secret|password|api_?key))=)[^&\s"'#]+"#, "$1***"),
        // a variable in a command line
        (r#"\b([A-Z0-9_]*(?:TOKEN|SECRET|PASSWORD|PASSWD|APIKEY|_KEY)=)(?:'[^']*'|"[^"]*"|\S+)"#, "$1***"),
        // the same as an option, as JSON inside a text (also JSON inside JSON), as a header, and in an address
        (r"(?i)(--[a-z-]*(?:token|secret|password|api-?key)[= ])\S+", "$1***"),
        (r#"(?i)("[a-z_-]*(?:token|secret|password|api_?key|private_?key)\\*"\s*:\s*\\*")[^"\\]+"#, "$1***"),
        (r"(?i)\b(authorization\W{1,4}basic )\S+", "$1***"),
        (r"(://)[^/\s:@]*:[^/\s@]+@", "$1***@"),
        // well known keys: Z.ai, `sk-`, GitHub, Slack, AWS, Google, a JWT, a private key
        (r"\b[0-9a-f]{32}\.[A-Za-z0-9]{16}\b", "***"),
        (r"\bsk-[A-Za-z0-9_-]{16,}", "sk-***"),
        (r"\b(gh[pousr]_|github_pat_)[A-Za-z0-9_]{20,}", "$1***"),
        (r"\bxox[a-z]-[A-Za-z0-9-]{10,}", "xox*-***"),
        (r"\bAKIA[A-Z0-9]{16}\b", "AKIA***"),
        (r"\bAIza[A-Za-z0-9_-]{30,}", "AIza***"),
        (r"\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]+", "eyJ***"),
        (r"(?s)-----BEGIN [A-Z ]*PRIVATE KEY-----.*?(?:-----END [A-Z ]*PRIVATE KEY-----|\z)", "*** private key ***"),
    ]
    .into_iter()
    .map(|(r, to)| (Regex::new(r).expect("a pattern of this file"), to))
    .collect()
});

/// All shapes in one look: is one of them in here at all? Every request writes a few lines, and nearly none holds a secret.
static ANY_SHAPE: LazyLock<RegexSet> =
    LazyLock::new(|| RegexSet::new(SHAPES.iter().map(|(r, _)| r.as_str())).expect("the patterns of this file"));

/// A short word of letters only holds none of the shapes: each needs one of these signs, or 20 letters.
fn may_hold_one(text: &str) -> bool {
    text.len() >= 20 || text.len() >= 6 && text.bytes().any(|b| matches!(b, b'_' | b'=' | b':' | b'.' | b'-' | b' ' | b'#' | b'&'))
}

/// The text without secrets, and not too long.
fn clean<'a>(text: &'a str, hidden: &HashSet<String>) -> Cow<'a, str> {
    let long = text.len() > LONG;
    // far more than will be shown is not even looked at (an image in an engine's event)
    let end = if text.len() > 8 * LONG { (0..=8 * LONG).rev().find(|i| text.is_char_boundary(*i)).unwrap_or(0) } else { text.len() };
    let mut out = Cow::Borrowed(&text[..end]);
    for h in hidden {
        if out.contains(h.as_str()) {
            out = Cow::Owned(out.replace(h.as_str(), "***"));
        }
    }
    if may_hold_one(&out) && ANY_SHAPE.is_match(&out) {
        for (r, to) in SHAPES.iter() {
            if let Cow::Owned(s) = r.replace_all(&out, *to) {
                out = Cow::Owned(s);
            }
        }
    }
    if long {
        // after the masks, so no secret is cut in half and stays
        let n = text.chars().count();
        if n > LONG {
            out = Cow::Owned(format!("{}… ({n} chars)", out.chars().take(LONG).collect::<String>()));
        }
    }
    out
}

/// About how many bytes this takes, a text counted up to `most`.
fn weigh(v: &Value, most: usize) -> usize {
    32 + match v {
        Value::String(s) => s.len().min(most),
        Value::Array(a) => a.iter().map(|x| weigh(x, most)).sum(),
        Value::Object(o) => o.iter().map(|(k, x)| 32 + k.len() + weigh(x, most)).sum(),
        _ => 0,
    }
}

/// An event that would fill the log by itself keeps its small fields and says how large the others were.
fn not_too_heavy(mut v: Value) -> Value {
    let told = |n: usize| json!(format!("… ({n} bytes)"));
    let all = weigh(&v, LONG);
    if all <= HEAVY {
        return v;
    }
    if let Value::Object(o) = &mut v {
        for x in o.values_mut() {
            let n = weigh(x, LONG);
            if n > LONG + 32 {
                *x = told(n);
            }
        }
        if weigh(&v, LONG) <= HEAVY {
            return v;
        }
    }
    json!({ "tooLarge": told(all) })
}

/// Mask what must not be read in the panel. `all`: this value stands under a secret's name.
fn scrub(v: &mut Value, all: bool, hidden: &HashSet<String>) {
    match v {
        Value::String(s) if all && !s.is_empty() => *s = "***".into(),
        Value::Number(_) if all => *v = "***".into(),
        Value::String(s) => {
            if let Cow::Owned(x) = clean(s, hidden) {
                *s = x;
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| scrub(x, all, hidden)),
        Value::Object(o) => {
            if o.keys().any(|k| matches!(clean(k, hidden), Cow::Owned(_))) {
                *o = std::mem::take(o).into_iter().map(|(k, x)| (clean(&k, hidden).into_owned(), x)).collect();
            }
            o.iter_mut().for_each(|(k, x)| scrub(x, all || is_secret(k), hidden));
        }
        _ => {}
    }
}

/// OpenTelemetry's logs and metrics (OTLP as JSON), one event per record: `otel.<event name>`, `otel.metric`. The number of
/// records. A shape that is not OTLP is nothing, never an error.
pub fn otel_ingest(log: &Log, metrics: bool, body: &Value) -> usize {
    fn value(v: &Value) -> Option<Value> {
        let number = |v: &Value| v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())).map(num);
        [("stringValue", false), ("intValue", true), ("doubleValue", true), ("boolValue", false)]
            .iter()
            .find_map(|(k, n)| v.get(k).filter(|x| !x.is_null()).and_then(|x| if *n { number(x) } else { Some(x.clone()) }))
            .or_else(|| v["arrayValue"]["values"].as_array().map(|a| a.iter().map(|x| value(x).unwrap_or(Value::Null)).collect()))
    }
    fn attributes(v: &Value) -> Map<String, Value> {
        let all = v["attributes"].as_array().into_iter().flatten();
        all.filter_map(|a| Some((a["key"].as_str()?.to_string(), value(&a["value"])?))).collect()
    }
    fn each<'a>(v: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> + use<'a> {
        v[key].as_array().into_iter().flatten()
    }
    let session = |a: &Map<String, Value>| a.get("session.id").and_then(Value::as_str).map(String::from);
    let mut n = 0;
    if metrics {
        for m in each(body, "resourceMetrics").flat_map(|r| each(r, "scopeMetrics")).flat_map(|s| each(s, "metrics")) {
            let data = ["sum", "gauge", "histogram"].iter().map(|k| &m[*k]).find(|d| !d.is_null());
            for p in data.into_iter().flat_map(|d| each(d, "dataPoints")) {
                let a = attributes(p);
                let of = |k: &str| p[k].as_f64().or_else(|| p[k].as_str().and_then(|s| s.parse().ok()));
                let mut d = Map::new();
                d.insert("name".into(), m["name"].clone());
                d.insert("value".into(), num(of("asDouble").or_else(|| of("asInt")).unwrap_or(0.0)));
                let sid = session(&a);
                d.extend(a);
                log.add("otel.metric", sid.as_deref(), Value::Object(d));
                n += 1;
            }
        }
    } else {
        for r in each(body, "resourceLogs").flat_map(|r| each(r, "scopeLogs")).flat_map(|s| each(s, "logRecords")) {
            let a = attributes(r);
            let name = match a.get("event.name").cloned().or_else(|| value(&r["body"])) {
                Some(Value::String(s)) => s,
                Some(v) => v.to_string(),
                None => "log".into(),
            };
            let kind = format!("otel.{}", name.strip_prefix("claude_code.").unwrap_or(&name));
            log.add(&kind, session(&a).as_deref(), Value::Object(a));
            n += 1;
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(l: &Log) -> Vec<Value> {
        l.since(0, None).iter().map(|e| e.data.clone()).collect()
    }

    #[test]
    fn it_keeps_the_newest_and_a_session_sees_its_own_and_nobodys() {
        let l = Log::default();
        for n in 0..KEEP + 5 {
            l.add("x", [Some("s1"), Some("s2"), None][n % 3], json!({ "n": n }));
        }
        let all = l.since(0, None);
        assert_eq!((all.len(), all[0].seq, *l.newest().borrow()), (KEEP, 6, KEEP as u64 + 5));
        assert!(l.since(0, Some("s1")).iter().all(|e| e.session.as_deref() != Some("s2")));
        assert!(l.since(0, Some("s1")).iter().any(|e| e.session.is_none()));
        assert_eq!(l.since(KEEP as u64 + 3, None).iter().map(|e| e.seq).collect::<Vec<_>>(), [KEEP as u64 + 4, KEEP as u64 + 5]);
        assert!(l.since(KEEP as u64 + 5, None).is_empty());
    }

    #[test]
    fn no_secret_stays_in_a_line() {
        let l = Log::default();
        l.hide("Zq9-by-heart_77");
        l.add(
            "x",
            None,
            json!({
                "path": "/?pair=abcDEF123&x=1", "back": "/api/auth/signin/google/callback?state=st4te&code=4/0Abc", "invite": "http://h/?invite=qwe123",
                "argv": ["env", "ANTHROPIC_AUTH_TOKEN=abc.def", "thclaws"], "run": "GH_TOKEN='two words' thclaws", "head": "Authorization: Bearer abcdefgh12345", "mine": "pbt_abcdef123456", "pass": "saw pbh_AbCdEfGh12345678_-xy and pbo_ZyXwVuTs87654321 here",
                "cookie": "purrbot_user=abc", "line": "cookie purrbot_pair=abc; x", "known": "see Zq9-by-heart_77 there", "apiKey": "k", "env": { "GLM_API_KEY": "v", "list_token": ["a", 1] },
                "zai": "0123456789abcdef0123456789abcdef.AbCdEfGhIjKlMnOp"
            }),
        );
        let t = data(&l)[0].to_string();
        for s in [
            "abcDEF",
            "st4te",
            "0Abc",
            "qwe123",
            "abc.def",
            "abcdefgh",
            "abcdef123456",
            "AbCdEfGh12345678",
            "ZyXwVuTs87654321",
            "=abc",
            "by-heart",
            "\"k\"",
            "\"v\"",
            "\"a\"",
            "AbCd",
        ] {
            assert!(!t.contains(s), "{s} in {t}");
        }
        assert!(t.contains("&x=1") && t.contains("ANTHROPIC_AUTH_TOKEN=***") && t.contains("see *** there"), "{t}");
    }

    #[test]
    fn no_secret_stays_in_a_name_or_in_a_text() {
        let l = Log::default();
        l.hide("Zq9-by-heart_77");
        for t in [
            r#"DB_PASSWORD="two words" run"#,
            "GLM_KEY=words run",
            "https://nat:words@example.com/x.git",
            "Authorization: Basic d29yZHM6d29yZHM=",
            r#"it sent {"password": "two words", "a": 1}"#,
            r#"{\"access_token\":\"words\"}"#,
            "tool --api-key words --x",
            "tool --password=words",
        ] {
            l.add("x", None, json!({ "text": t }));
        }
        l.add("x", None, json!({ "password": 123456 }));
        l.add("x", None, json!({ "Zq9-by-heart_77": 1 }));
        l.add("otel.it said Zq9-by-heart_77", Some("pbt_abcdef123456"), json!({}));
        let t = serde_json::to_string(&l.since(0, None)).unwrap();
        for s in ["words", "d29y", "123456", "by-heart", "abcdef"] {
            assert!(!t.contains(s), "{s} in {t}");
        }
        l.add(&"k".repeat(5000), Some(&"s".repeat(5000)), json!({}));
        let e = l.since(11, None);
        assert_eq!((e[0].kind.len(), e[0].session.as_ref().unwrap().len()), (NAME, NAME));
    }

    // 4000 events of any size would fill the memory: /api/debug/client takes 64 MB, /otel 16 MB
    #[test]
    fn the_log_has_a_largest_size() {
        let l = Log::default();
        let many = |n: usize| (0..n).map(|i| json!(format!("{i:0>1000}"))).collect::<Value>();
        l.add("big", None, json!({ "url": "/x", "list": many(2000) }));
        assert_eq!(data(&l)[0]["url"], "/x");
        assert!(data(&l)[0]["list"].as_str().unwrap().starts_with("… ("), "{}", data(&l)[0]);
        l.add("big", None, many(2000));
        assert!(data(&l)[1].to_string().len() < 100);
        l.add("picture", None, json!({ "type": "image", "data": "a".repeat(5_000_000) }));
        assert_eq!(data(&l)[2]["type"], "image");
        // twice as much as it keeps, made once
        let some = many(200);
        for _ in 0..650 {
            l.add("x", None, some.clone());
        }
        let all = l.since(0, None);
        let bytes: usize = all.iter().map(|e| e.data.to_string().len()).sum();
        assert!(bytes <= ALL && all.len() > 200, "{bytes} bytes in {} events", all.len());
        assert_eq!(all.last().unwrap().seq, 653);
        assert_eq!(l.since(652, None).len(), 1, "the numbers still fit");
    }

    #[test]
    fn names_counts_and_plain_words_stay() {
        let l = Log::default();
        let d = json!({ "tokenName": "work", "usage": { "input_tokens": 5 }, "tokens": { "in": 1 }, "token": null, "text": "the token of the bearer is a secret, key=1", "path": "/api/sessions?limit=5&session=abc" });
        l.add("x", None, d.clone());
        assert_eq!(data(&l)[0], d);
        l.add("x", None, json!("ก".repeat(LONG + 1)));
        assert!(data(&l)[1].as_str().unwrap().ends_with("… (20001 chars)"));
    }

    #[tokio::test]
    async fn calls_nest_and_say_how_they_ended() {
        let l = Log::default();
        let o = l.open("GET /api/x", json!({ "query": "" }), Some("s"));
        let inside = async {
            l.traced("outer()", json!({}), async { l.traced_now("inner()", json!({ "n": 1 }), || 5) }).await;
            l.tried("bad()", json!({}), async { Err::<(), _>("it broke") }).await
        };
        assert!(o.here().within(inside).await.is_err());
        o.end(None);
        drop(l.open("left()", json!({}), None));
        let d = data(&l);
        let row = |name: &str, phase: &str| d.iter().find(|x| x["name"] == name && x["phase"] == phase).unwrap();
        assert_eq!(row("outer()", "start")["parent"], row("GET /api/x", "start")["span"]);
        assert_eq!(row("inner()", "start")["parent"], row("outer()", "start")["span"]);
        assert_eq!(row("bad()", "end")["error"], "it broke");
        assert_eq!((&row("left()", "start")["parent"], &row("left()", "end")["error"]), (&Value::Null, &json!("given up before it ended")));
        assert!(row("GET /api/x", "end")["ms"].is_number() && row("GET /api/x", "end").get("error").is_none());
        assert!(l.since(0, None)[..8].iter().all(|e| e.session.as_deref() == Some("s")), "what is called belongs to the caller's session");
    }

    // the events the Bun server made of the same two bodies (2026-12-30)
    #[test]
    fn open_telemetry() {
        let l = Log::default();
        let logs = json!({ "resourceLogs": [{ "scopeLogs": [{ "logRecords": [
            { "body": { "stringValue": "claude_code.api_request" }, "attributes": [
                { "key": "session.id", "value": { "stringValue": "s-otel" } }, { "key": "n", "value": { "intValue": "5" } }, { "key": "d", "value": { "doubleValue": 1.5 } },
                { "key": "b", "value": { "boolValue": false } }, { "key": "l", "value": { "arrayValue": { "values": [{ "intValue": 1 }, { "stringValue": "x" }] } } }, { "key": "none", "value": {} }] },
            { "attributes": [{ "key": "event.name", "value": { "stringValue": "user_prompt" } }] }, {}
        ] }] }] });
        assert_eq!(otel_ingest(&l, false, &logs), 3);
        let metrics = json!({ "resourceMetrics": [{ "scopeMetrics": [{ "metrics": [
            { "name": "tokens", "sum": { "dataPoints": [{ "asDouble": 2.5, "attributes": [{ "key": "session.id", "value": { "stringValue": "s-otel" } }] }, { "asInt": "7" }, {}] } },
            { "name": "h", "histogram": { "dataPoints": [{ "asInt": 3 }] } }, { "name": "none" }] }] }] });
        assert_eq!(otel_ingest(&l, true, &metrics), 4);
        assert_eq!(otel_ingest(&l, false, &json!({ "resourceLogs": 5 })), 0);
        let got: Vec<_> = l.since(0, None).iter().map(|e| (e.kind.clone(), e.session.is_some(), e.data.to_string())).collect();
        let want = [
            ("otel.api_request", true, r#"{"session.id":"s-otel","n":5,"d":1.5,"b":false,"l":[1,"x"]}"#),
            ("otel.user_prompt", false, r#"{"event.name":"user_prompt"}"#),
            ("otel.log", false, "{}"),
            ("otel.metric", true, r#"{"name":"tokens","value":2.5,"session.id":"s-otel"}"#),
            ("otel.metric", false, r#"{"name":"tokens","value":7}"#),
            ("otel.metric", false, r#"{"name":"tokens","value":0}"#),
            ("otel.metric", false, r#"{"name":"h","value":3}"#),
        ];
        assert_eq!(got, want.map(|(k, s, d)| (k.to_string(), s, d.to_string())));
    }
}
