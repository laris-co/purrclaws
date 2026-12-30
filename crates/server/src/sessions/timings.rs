//! Every hop of one message, stamped and joined by one trace id.
//!
//! A turn leaves a start row in proof-log.jsonl when it begins ([`super::proof`]). A [`Clock`] watches the turn's events
//! and, when the turn ends, adds its END row to the same log. GET /api/proof folds an end row into its start row;
//! GET /api/timings turns the pairs into wait / wake / work per message:
//!
//! ```text
//! wait = startedAt - queuedAt      the caller's queue
//! wake = firstTokenAt - startedAt  waking the session up to its first output
//! work = endedAt - firstTokenAt
//! ```
//!
//! Names and numbers only: never the prompt, the answer, or an error's text (its kind only).

use std::collections::HashMap;
use std::path::PathBuf;

use serde::Serialize;
use serde_json::{Map, Value, json};

use super::transcripts::last_lines;
use crate::App;
use crate::chat::turn::{Tokens, TurnEvent};
use crate::core::debug::now_ms;
use crate::core::files;

pub fn log_file(app: &App) -> PathBuf {
    app.settings.data("proof-log.jsonl")
}

fn shaped(s: &str, max: usize, more: &[u8]) -> bool {
    (1..=max).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || more.contains(&b))
}
/// The caller's trace id when it has the right shape, else a new one.
pub fn trace_of(x: Option<&str>) -> String {
    x.filter(|t| shaped(t, 64, b"._:-")).map(String::from).unwrap_or_else(|| format!("t-{}", uuid::Uuid::new_v4()))
}
/// A sender's name when it has the right shape.
fn from_of(x: Option<&str>) -> Option<String> {
    x.filter(|t| shaped(t, 40, b"_.@:-")).map(String::from)
}
fn via_of(x: Option<&str>) -> Option<String> {
    let first = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    x.filter(|v| v.bytes().next().is_some_and(first) && shaped(v, 40, b":_-") && !v.bytes().any(|b| b.is_ascii_uppercase()))
        .map(String::from)
}
/// A queue time only when it is a time before now, and not weeks ago.
fn queued_of(x: Option<f64>, now: u64) -> Option<u64> {
    let x = x.filter(|x| x.is_finite() && *x >= 0.0)? as u64;
    (x <= now && now - x < 30 * 86_400_000).then_some(x)
}

/// What the clock is told when the turn starts.
#[derive(Debug, Clone, Default)]
pub struct Start {
    pub trace: Option<String>,
    pub engine: String,
    pub cwd: String,
    /// the folder it was asked for, when it is not where it ran
    pub asked: Option<String>,
    pub queued_at: Option<f64>,
    pub from: Option<String>,
    pub via: Option<String>,
    /// human | agent
    pub origin: &'static str,
    pub login: String,
    /// when the request came in
    pub at: u64,
}

/// How the turn's runner saw it end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    Ran,
    Stopped,
    Failed,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct EndRow<'a> {
    kind: &'static str,
    at: u64,
    trace: &'a str,
    session: Option<&'a str>,
    engine: &'a str,
    model: Option<&'a str>,
    cwd: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    asked: Option<&'a str>,
    queued_at: Option<u64>,
    started_at: u64,
    first_token_at: Option<u64>,
    ended_at: u64,
    duration_ms: Option<u64>,
    api_ms: Option<u64>,
    cost_usd: Option<f64>,
    tokens: Option<Tokens>,
    num_turns: Option<u32>,
    ok: bool,
    error: Option<&'a str>,
    origin: &'a str,
    via: Option<String>,
    from: Option<String>,
    login: &'a str,
}

struct Ran {
    ms: u64,
    api_ms: Option<u64>,
    cost_usd: f64,
    tokens: Option<Tokens>,
    turns: u32,
    /// the kind of its failure
    error: Option<String>,
}

/// Watches one turn's events and writes its end row once.
pub struct Clock {
    pub trace: String,
    start: Start,
    queued_at: Option<u64>,
    first_token_at: Option<u64>,
    session: Option<String>,
    model: Option<String>,
    result: Option<Ran>,
}

impl Clock {
    pub fn new(start: Start) -> Self {
        let (trace, queued_at) = (trace_of(start.trace.as_deref()), queued_of(start.queued_at, start.at));
        Self { trace, start, queued_at, first_token_at: None, session: None, model: None, result: None }
    }
    /// One event of the turn, as it goes out.
    pub fn see(&mut self, e: &TurnEvent) {
        match e {
            TurnEvent::Init { session_id, model, .. } => {
                (self.session, self.model) = (Some(session_id.clone()), Some(model.clone()).filter(|m| !m.is_empty()));
            }
            TurnEvent::Result { subtype, is_error, session_id, ms, turns, cost_usd, api_ms, tokens, .. } => {
                self.session = Some(session_id.clone());
                let named = subtype != "success" && shaped(subtype, 40, b"_-");
                let error = (*is_error || subtype != "success").then(|| if named { subtype.clone() } else { "error".into() });
                self.result = Some(Ran { ms: *ms, api_ms: *api_ms, cost_usd: *cost_usd, tokens: *tokens, turns: *turns, error });
            }
            TurnEvent::Delta { .. } | TurnEvent::ThinkingDelta { .. } | TurnEvent::Phase { .. } | TurnEvent::Assistant { .. } => {
                self.first_token_at.get_or_insert_with(now_ms);
            }
            _ => {}
        }
    }
    /// Write the end row.
    pub fn end(self, app: &App, how: End) {
        let r = self.result.as_ref();
        let error = match how {
            End::Stopped => Some("stopped"),
            End::Failed if r.is_none() => Some("exception"),
            _ if r.is_none() => Some("no-result"),
            _ => r.and_then(|r| r.error.as_deref()),
        };
        let now = now_ms();
        let row = EndRow {
            kind: "end",
            at: now,
            trace: &self.trace,
            session: self.session.as_deref(),
            engine: &self.start.engine,
            model: self.model.as_deref(),
            cwd: &self.start.cwd,
            asked: self.start.asked.as_deref(),
            queued_at: self.queued_at,
            started_at: self.start.at,
            first_token_at: self.first_token_at,
            ended_at: now,
            duration_ms: r.map(|r| r.ms),
            api_ms: r.and_then(|r| r.api_ms),
            cost_usd: r.map(|r| r.cost_usd),
            tokens: r.and_then(|r| r.tokens),
            num_turns: r.map(|r| r.turns),
            ok: error.is_none(),
            error,
            origin: self.start.origin,
            via: via_of(self.start.via.as_deref()),
            from: from_of(self.start.from.as_deref()),
            login: &self.start.login,
        };
        if let Err(e) = files::append_line(&log_file(app), &row) {
            app.log.add("timings.error", self.session.as_deref(), json!({ "message": e.to_string() }));
        }
    }
}

pub fn is_end(r: &Value) -> bool {
    r["kind"] == "end"
}

/// Start rows with their end rows folded in (by trace), oldest first. An end row whose start is not among them is left out:
/// it is no proof of what ran (GET /api/timings has it).
pub fn fold_ends(rows: Vec<Value>) -> Vec<Value> {
    let mut by_trace: HashMap<String, usize> = HashMap::new();
    let mut out: Vec<Value> = Vec::new();
    for r in rows {
        let trace = r["trace"].as_str().map(String::from);
        if !is_end(&r) {
            if let Some(t) = trace {
                by_trace.insert(t, out.len());
            }
            out.push(r);
        } else if let Some(at) = trace.and_then(|t| by_trace.remove(&t))
            && let (Some(start), Value::Object(end)) = (out[at].as_object_mut(), r)
        {
            // the start row's own fields stay (its model is what the backend answered with); the end's are added
            for (k, v) in end.into_iter().filter(|(k, _)| k != "kind" && k != "at") {
                if start.get(&k).is_none_or(Value::is_null) {
                    start.insert(k, v);
                }
            }
        }
    }
    out
}

/// The oracle a folder is: its last part.
fn oracle_of(dir: &str) -> String {
    let d = dir.trim_end_matches('/');
    d.rsplit('/').next().filter(|n| !n.is_empty()).unwrap_or(dir).into()
}

#[derive(Debug, Clone, Default)]
pub struct Query {
    pub since: Option<f64>,
    pub oracle: Option<String>,
    /// 0: all
    pub limit: usize,
}

/// The timed turns of the log, newest first. Reads the log: call it off the async threads.
pub fn read(app: &App, q: &Query) -> Vec<Value> {
    use std::io::{BufRead, BufReader};
    let Ok(f) = std::fs::File::open(log_file(app)) else { return vec![] };
    let want = q.oracle.as_ref().map(|o| o.to_lowercase()).filter(|o| !o.is_empty());
    // what the end row does not say: the session and the model its start row names
    let mut starts: HashMap<String, (Value, Value)> = HashMap::new();
    let mut out = Vec::new();
    for l in BufReader::new(f).split(b'\n').map_while(Result::ok) {
        let Ok(r) = serde_json::from_slice::<Value>(&l) else { continue };
        let trace = r["trace"].as_str().unwrap_or_default().to_string();
        if !is_end(&r) {
            starts.insert(trace, (r["session"].clone(), r["model"].clone()));
            continue;
        }
        let ended = r["endedAt"].as_f64().unwrap_or(0.0);
        if q.since.is_some_and(|s| s > 0.0 && ended < s) {
            continue;
        }
        let oracle = oracle_of(r["asked"].as_str().or(r["cwd"].as_str()).unwrap_or_default());
        if want.as_ref().is_some_and(|w| !oracle.to_lowercase().contains(w)) {
            continue;
        }
        let (session, model) = starts.remove(&trace).unwrap_or_default();
        let diff = |a: &str, b: &str| match (r[a].as_f64(), r[b].as_f64()) {
            (Some(a), Some(b)) if a >= b => json!((a - b) as u64),
            _ => Value::Null,
        };
        let or = |a: &Value, b: &Value| if a.is_null() { b.clone() } else { a.clone() };
        let begin = if r["queuedAt"].is_null() { "startedAt" } else { "queuedAt" };
        out.push(json!({
            "trace": trace, "session": or(&r["session"], &session), "oracle": oracle, "engine": r["engine"], "model": or(&model, &r["model"]),
            "from": r["from"], "via": r["via"], "direct": r["direct"].as_bool().unwrap_or(false),
            "queuedAt": r["queuedAt"], "startedAt": r["startedAt"], "firstTokenAt": r["firstTokenAt"], "endedAt": r["endedAt"],
            "waitMs": diff("startedAt", "queuedAt"), "wakeMs": diff("firstTokenAt", "startedAt"), "workMs": diff("endedAt", "firstTokenAt"),
            "totalMs": (ended - r[begin].as_f64().unwrap_or(ended)) as i64, "apiMs": r["apiMs"], "costUsd": r["costUsd"], "tokens": r["tokens"],
            "numTurns": r["numTurns"], "ok": r["ok"].as_bool().unwrap_or(false), "error": r["error"],
        }));
    }
    out.reverse();
    if q.limit > 0 {
        out.truncate(q.limit);
    }
    out
}

/// The last rows of the log as objects, oldest first.
pub fn tail(app: &App, max: usize) -> Vec<Value> {
    let rows = last_lines(&log_file(app), max).into_iter().filter_map(|l| serde_json::from_slice::<Value>(&l).ok());
    rows.filter(|r| r.as_object().is_some_and(|o: &Map<_, _>| !o.is_empty())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(subtype: &str, is_error: bool) -> TurnEvent {
        TurnEvent::Result {
            subtype: subtype.into(),
            is_error,
            session_id: "s1".into(),
            ms: 900,
            turns: 2,
            cost_usd: 0.0012,
            denied: vec![],
            api_ms: Some(7),
            tokens: Some(Tokens { input: 7, out: 3, cache_read: 100, cache_write: 20 }),
        }
    }
    fn clock(trace: &str, cwd: &str) -> Clock {
        Clock::new(Start {
            trace: Some(trace.into()),
            engine: "fake".into(),
            cwd: cwd.into(),
            origin: "agent",
            login: "local".into(),
            at: now_ms(),
            ..Default::default()
        })
    }

    #[test]
    fn shapes_of_what_a_caller_sends() {
        assert_eq!(trace_of(Some("oc-20261216-ab12cd")), "oc-20261216-ab12cd");
        assert!(trace_of(Some("no spaces")).starts_with("t-") && trace_of(None).len() == 38);
        assert_eq!((from_of(Some("iss")), from_of(Some("a b"))), (Some("iss".into()), None));
        assert_eq!((via_of(Some("oracle-chat")), via_of(Some("Web")), via_of(Some("-x"))), (Some("oracle-chat".into()), None, None));
        let now = 1_800_000_000_000;
        assert_eq!(queued_of(Some(now as f64 - 1500.0), now), Some(now - 1500));
        assert_eq!((queued_of(Some(now as f64 + 1.0), now), queued_of(Some(5.0), now), queued_of(Some(f64::NAN), now)), (None, None, None));
    }

    #[test]
    fn an_end_row_has_every_stamp_and_only_the_kind_of_a_failure() {
        let (app, _d) = App::for_test();
        let at = now_ms();
        let mut c = Clock::new(Start {
            trace: Some("t1".into()),
            engine: "fake".into(),
            cwd: "/x/lisa-oracle".into(),
            queued_at: Some(at as f64 - 1500.0),
            from: Some("iss".into()),
            via: Some("web".into()),
            origin: "human",
            login: "local".into(),
            at,
            asked: None,
        });
        c.see(&TurnEvent::Init {
            session_id: "s1".into(),
            model: "zai/glm-5.4".into(),
            cwd: "/x".into(),
            claude_code: "v".into(),
            engine: "thclaws".into(),
            trace: "t1".into(),
        });
        c.see(&TurnEvent::Delta { text: "h".into() });
        c.see(&result("success", false));
        c.end(&app, End::Ran);
        for (n, how, r) in [
            ("a", End::Stopped, Some(result("error_during_execution", true))),
            ("b", End::Failed, None),
            ("c", End::Ran, None),
            ("d", End::Ran, Some(result("error_api", true))),
            ("e", End::Ran, Some(result("the key was sk-123 refused", true))),
        ] {
            let mut c = clock(n, "/x/other");
            if let Some(r) = r {
                c.see(&r);
            }
            c.end(&app, how);
        }
        let t = read(&app, &Query { oracle: Some("LISA".into()), ..Default::default() });
        assert_eq!(t.len(), 1);
        assert_eq!((t[0]["waitMs"].as_u64(), t[0]["ok"].as_bool(), t[0]["costUsd"].as_f64()), (Some(1500), Some(true), Some(0.0012)));
        assert_eq!(t[0]["tokens"], json!({ "in": 7, "out": 3, "cacheRead": 100, "cacheWrite": 20 }));
        assert_eq!(t[0]["totalMs"].as_u64().unwrap(), t[0]["endedAt"].as_u64().unwrap() - (at - 1500));
        let kinds: Vec<_> = read(&app, &Query::default()).iter().map(|t| t["error"].as_str().unwrap_or("-").to_string()).collect();
        assert_eq!(kinds, ["error", "error_api", "no-result", "exception", "stopped", "-"], "newest first");
        assert_eq!(read(&app, &Query { limit: 2, ..Default::default() }).len(), 2);
        assert!(read(&app, &Query { since: Some(now_ms() as f64 + 9e6), ..Default::default() }).is_empty());
    }

    #[test]
    fn ends_fold_into_their_starts() {
        let rows = vec![
            json!({ "at": 1, "trace": "a", "model": "m1", "keyRef": null }),
            json!({ "at": 2, "trace": "b" }),
            json!({ "kind": "end", "at": 3, "trace": "a", "model": "m2", "ok": true }),
            json!({ "kind": "end", "at": 4, "trace": "gone", "ok": true }),
        ];
        assert_eq!(
            fold_ends(rows),
            [json!({ "at": 1, "trace": "a", "model": "m1", "keyRef": null, "ok": true }), json!({ "at": 2, "trace": "b" })]
        );
    }
}
