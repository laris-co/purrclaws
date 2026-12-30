//! Why a session does not answer. Each check says ok, warn or bad and carries its proof: the line it was decided on, and
//! where that line was read (the transcript, the pane's screen, herdr, the turn log). Nothing here reads a file or a pane:
//! the route does, this only reads text.
//!
//! The words are those of Z.ai's API, as thClaws and omp pass them on. Recorded on 30 Dec 2026 from the real one: 401 (code
//! 1000), 400 for an unknown model (1211) and for a prompt over the limit (1261). 429 for no balance (1113), a used up plan
//! (1308 to 1321) and too many requests (1302, 1305) are from its documentation: four of them went through the thClaws program
//! from a stand-in, the others, and all of omp's, are only in the tests below.

use std::sync::LazyLock;

use chrono::{DateTime, SecondsFormat, Utc};
use regex::Regex;
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::herdr::ask_menu::AskMenu;
use crate::herdr::panes::LiveAgent;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Ok,
    Warn,
    Bad,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Check {
    /// quota | login | model | menu | context | stalled
    pub key: &'static str,
    pub level: Level,
    /// what a person reads; `vars` holds its pieces for a client that writes its own words
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vars: Option<Map<String, Value>>,
    /// transcript | screen | herdr
    pub from: &'static str,
    /// the line the check was decided on, as read (or what was looked for and not found)
    pub proof: String,
    /// when that line was written, when the source has a time
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
}

/// What there is to look at.
#[derive(Debug, Default)]
pub struct Input<'a> {
    /// the end of the session's transcript
    pub transcript: Option<&'a str>,
    /// when something was last written for this session, by us or by its engine; ms since epoch
    pub modified: Option<u64>,
    pub now: u64,
    /// the herdr pane that holds the session, its text, and the question it waits at
    pub agent: Option<&'a LiveAgent>,
    pub screen: Option<&'a str>,
    pub menu: Option<&'a AskMenu>,
}

/// Working for longer than this without a new line is stalled.
pub const STALL_MIN: u64 = 5;
/// The share of the context that warns, and that is bad.
const CTX_WARN: f64 = 0.7;
const CTX_BAD: f64 = 0.9;

fn re(s: &str) -> Regex {
    Regex::new(s).expect("a pattern of ours")
}

fn short(s: &str, n: usize) -> String {
    let s = s.trim();
    if s.chars().count() > n { format!("{}…", s.chars().take(n - 1).collect::<String>()) } else { s.into() }
}

fn iso(ms: u64) -> Option<String> {
    Some(DateTime::<Utc>::from_timestamp_millis(ms as i64)?.to_rfc3339_opts(SecondsFormat::Millis, true))
}
/// A line's time: `timestamp` in Claude Code's transcripts, `at` in ours.
fn time_of(l: &Value) -> Option<String> {
    l["timestamp"].as_str().map(String::from).or_else(|| iso(l["at"].as_u64()?))
}

fn text_of(l: &Value) -> String {
    match &l["message"]["content"] {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().filter_map(|b| b["text"].as_str()).collect(),
        _ => String::new(),
    }
}

/// The transcript's last error after its last real answer, and that answer.
fn tail(text: &str) -> (Option<Value>, Option<Value>) {
    let mut error = None;
    for raw in text.lines().rev().filter(|l| l.contains("\"assistant\"")) {
        // the first line may be half a line
        let Some(l) = super::from_line::<Value>(raw.as_bytes()) else { continue };
        if l["type"] != "assistant" {
            continue;
        }
        if l["isApiErrorMessage"] == true {
            error.get_or_insert(l);
        } else if l["message"]["model"] != "<synthetic>" {
            return (error, Some(l));
        }
    }
    (error, None)
}

/// What an error means for the person.
#[derive(Debug, Clone, PartialEq)]
struct Fault {
    key: &'static str,
    level: Level,
    text: String,
    vars: Map<String, Value>,
}

fn vars(v: Value) -> Map<String, Value> {
    if let Value::Object(m) = v { m } else { Map::new() }
}

/// An engine that passes the service's answer on as it is: its words, without the JSON around them.
fn plain(said: &str) -> String {
    static STATUS: LazyLock<Regex> = LazyLock::new(|| re(r"\b[45]\d\d\b"));
    let Some(at) = said.find('{') else { return said.into() };
    let v = serde_json::Deserializer::from_str(&said[at..]).into_iter::<Value>().next().and_then(Result::ok).unwrap_or_default();
    let Some(words) = v["error"]["message"].as_str() else { return said.into() };
    match STATUS.find(&said[..at]) {
        Some(s) => format!("Z.ai says no ({}): {words}", s.as_str()),
        None => format!("Z.ai says no: {words}"),
    }
}

/// `code` is what an old transcript calls the error (`rate_limit`); ours hold its words only.
fn fault(said: &str, code: Option<&str>) -> Fault {
    // "Usage limit reached for 5 hour. Your limit will reset at 2026-12-31 01:14:35", "... for the past 7 days. ... Resets at ..."
    static LIMIT: LazyLock<Regex> =
        LazyLock::new(|| re(r"(?is)usage limit reached for (?:the past )?(\d+) ?(\w+?)s?\b.*?resets? at ([\d-]+[ T][\d:]+)"));
    static SPENT: LazyLock<Regex> = LazyLock::new(|| re(r"(?is)(weekly/monthly) limit exhausted.*?reset at ([\d-]+[ T][\d:]+)"));
    static CLAUDE: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)hit your (.+?) limit\s*·\s*resets (.+)$"));
    static BUSY: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)rate limit reached for requests|temporarily overloaded|high concurrency"));
    static LOGIN: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r"(?i)\b40[13]\b|refused the key|token expired|authentication|身份验证|not logged in|no api key|api key (?:is )?(?:missing|not)|\(GLM\) key",
        )
    });
    static LONG: LazyLock<Regex> =
        LazyLock::new(|| re(r"(?i)exceeds max length|prompt (?:is )?too long|context (?:window|length)|maximum context"));
    static STOPPED: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)reached (?:its|the) limit of"));
    let make = |key, level, text: String, v: Value| Fault { key, level, text, vars: vars(v) };
    let limit = |kind: &str, resets: &str| {
        make("quota", Level::Bad, format!("{kind} limit reached · resets {resets}"), json!({ "kind": kind, "resets": resets }))
    };
    let words = plain(said.trim());
    let said = words.as_str();
    let low = said.to_lowercase();
    if let Some(c) = LIMIT.captures(said) {
        return limit(&format!("{}-{}", &c[1], c[2].to_lowercase()), &c[3]);
    }
    if let Some(c) = SPENT.captures(said).or_else(|| CLAUDE.captures(said)) {
        return limit(&c[1].to_lowercase(), &c[2]);
    }
    if low.contains("insufficient balance") || low.contains("no credit left") || low.contains("no resource package") {
        return make("quota", Level::Bad, "no balance left on this key: top it up at z.ai".into(), json!({ "kind": "balance" }));
    }
    if low.contains("package has expired") {
        return make(
            "quota",
            Level::Bad,
            "the GLM Coding Plan of this key has expired: renew it at z.ai".into(),
            json!({ "kind": "plan" }),
        );
    }
    if BUSY.is_match(said) {
        return make("quota", Level::Warn, "too many requests at once: send it again in a moment".into(), json!({ "kind": "rate" }));
    }
    if code == Some("rate_limit") || (low.contains("429") && !low.contains("does not yet include access")) {
        return make("quota", Level::Bad, short(said, 160), json!({}));
    }
    if LONG.is_match(said) {
        return make(
            "context",
            Level::Bad,
            "the talk is longer than the model can read: start a new chat, or fork it shorter".into(),
            json!({}),
        );
    }
    if code == Some("authentication_failed") || (code.is_none() && LOGIN.is_match(said)) {
        return make("login", Level::Bad, short(said, 160), json!({}));
    }
    let level = if STOPPED.is_match(said) { Level::Warn } else { Level::Bad };
    make("model", level, short(said, 120), json!({ "error": code.unwrap_or_default() }))
}

/// The error an engine shows on its pane, when nothing came after it. thClaws writes `error: …` and its prompt; omp keeps it in
/// a box over the line to type in.
fn on_screen(engine: &str, screen: &str) -> Option<String> {
    let lines: Vec<&str> = screen.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    if engine == "omp" {
        let end = lines.iter().rposition(|l| l.starts_with("Dismissed when you send"))?;
        let at = lines[..end].iter().rposition(|l| l.starts_with("✘ "))?;
        return Some(lines[at..end].join(" ").trim_start_matches("✘ ").into());
    }
    lines.iter().rev().find(|l| **l != "❯").filter(|l| l.starts_with("error: ")).map(|l| l.to_string())
}

/// The window a model reads, as far as we know it.
fn window_of(model: &str, used: f64) -> Option<f64> {
    static GLM: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)glm-(\d+)(?:\.(\d+))?(v|-air)?"));
    static CLAUDE: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)(?:opus|sonnet)-5|fable|\[1m\]"));
    if let Some(c) = GLM.captures(model) {
        let n = |i| c.get(i).and_then(|m| m.as_str().parse::<u32>().ok()).unwrap_or(0);
        return Some(match (n(1), n(2)) {
            (5, 2..) | (6.., _) => 1_000_000.0,
            (4, ..=5) => 131_072.0,
            (4, _) if c.get(3).is_some() => 131_072.0,
            _ => 200_000.0,
        });
    }
    model.contains("claude").then_some(if used > 200_000.0 || CLAUDE.is_match(model) { 1_000_000.0 } else { 200_000.0 })
}

fn context(share: f64, used: f64, window: f64) -> (Level, String, Map<String, Value>) {
    let level = match share {
        s if s >= CTX_BAD => Level::Bad,
        s if s >= CTX_WARN => Level::Warn,
        _ => Level::Ok,
    };
    let (pct, k) = ((share * 100.0).round(), |n: f64| (n / 1000.0).round());
    let v = json!({ "pct": pct.to_string(), "used": used.round().to_string(), "window": window.round().to_string() });
    (level, format!("{pct}% ({}k of {}k)", k(used), k(window)), vars(v))
}

/// How full omp says its context is: `▶─1%────╎──┃──1M─` at the end of its status row.
pub fn omp_context(screen: &str) -> Option<(f64, f64, String)> {
    static BAR: LazyLock<Regex> = LazyLock::new(|| re(r"▶─+(\d+(?:\.\d+)?)%[─╎┃]*?(\d+(?:\.\d+)?)([KkM])─*$"));
    let row = screen.lines().map(str::trim_end).rev().find(|l| BAR.is_match(l))?;
    let c = BAR.captures(row)?;
    let window = c[2].parse::<f64>().ok()? * if &c[3] == "M" { 1e6 } else { 1e3 };
    Some((c[1].parse::<f64>().ok()? / 100.0, window, format!("{}% of {}{}", &c[1], &c[2], &c[3])))
}

/// How long thClaws' step has been going on, in minutes, and its line: `⠙ Thinking (6m 2s)`. It writes its file only when a
/// turn is over, so the file's time says nothing about a long turn.
fn thclaws_step(screen: &str) -> Option<(u64, String)> {
    static TIME: LazyLock<Regex> = LazyLock::new(|| re(r"(?:(\d+)h ?)?(?:(\d+)m ?)?\d+s\)?$"));
    let last = screen.lines().map(str::trim).rfind(|l| !l.is_empty())?;
    let c = TIME.captures(last).filter(|_| crate::herdr::ask_menu::spins(last))?;
    let n = |i| c.get(i).and_then(|m| m.as_str().parse::<u64>().ok()).unwrap_or(0);
    Some((n(1) * 60 + n(2), last.split_whitespace().collect::<Vec<_>>().join(" ")))
}

pub fn check(i: &Input<'_>) -> Vec<Check> {
    let (error, answer) = i.transcript.map(tail).unwrap_or_default();
    let pane = i.agent.zip(i.screen);
    // what the pane shows now is newer than what our transcript ends with
    let shown = pane.and_then(|(a, s)| on_screen(&a.engine, s));
    let mut faults: Vec<Check> = vec![];
    let mut add = |said: &str, code: Option<&str>, from, proof, at| {
        let f = fault(said, code);
        faults.push(Check { key: f.key, level: f.level, text: f.text, vars: Some(f.vars), from, proof, at });
    };
    if let Some(s) = &shown {
        add(s, None, "screen", short(s, 300), None);
    } else if let Some(e) = &error {
        let (said, code) = (text_of(e), e["error"].as_str());
        let proof = format!("error: {} · \"{}\"", code.unwrap_or("turn failed"), short(&said, 300));
        add(&said, code, "transcript", proof, time_of(e));
    }
    let mut take = |key: &str| faults.iter().position(|f| f.key == key).map(|n| faults.remove(n));
    let answered = answer.as_ref().and_then(|a| a["timestamp"].as_str()).map(String::from);
    let fine = |key, text: &str, from, proof: String, at| Check { key, level: Level::Ok, text: text.into(), vars: None, from, proof, at };

    let mut out = vec![
        take("quota").unwrap_or_else(|| {
            fine("quota", "no limit hit", "transcript", "no rate_limit line after the last answer".into(), answered.clone())
        }),
        take("login").unwrap_or_else(|| {
            let proof = answered.as_ref().map_or("no authentication_failed line".into(), |t| format!("last answer ok at {t}"));
            fine("login", "logged in", "transcript", proof, answered.clone())
        }),
    ];
    // a model or a request the API refuses
    out.extend(take("model"));

    if let Some(a) = i.agent {
        let said = format!("herdr {} agent_status: {}", a.pane, a.status);
        if a.status == "blocked" || i.menu.is_some() {
            let q = i.menu.map(|m| m.question.join(" ")).filter(|q| !q.is_empty()).unwrap_or_else(|| "a prompt".into());
            let choices = i.menu.map(|m| format!(" · {} choices", m.options.len())).unwrap_or_default();
            out.push(Check {
                key: "menu",
                level: Level::Bad,
                text: format!("waits at: {}", short(&q, 100)),
                vars: Some(vars(json!({ "question": q }))),
                from: "screen",
                proof: format!("{said}{choices}"),
                at: None,
            });
        } else {
            out.push(fine("menu", "no menu", "herdr", format!("{said} · no question on the screen"), None));
        }
    }

    if let Some(c) = take("context") {
        out.push(c);
    } else if let Some((share, window, bar)) = pane.filter(|(a, _)| a.engine == "omp").and_then(|(_, s)| omp_context(s)) {
        let (level, text, v) = context(share, share * window, window);
        out.push(Check { key: "context", level, text, vars: Some(v), from: "screen", proof: format!("omp's status row: {bar}"), at: None });
    } else if let Some(u) = answer.as_ref().map(|a| &a["message"]["usage"]).filter(|u| u["input_tokens"].is_number()) {
        let n = |k: &str| u[k].as_f64().unwrap_or(0.0);
        let (input, read, write) = (n("input_tokens"), n("cache_read_input_tokens"), n("cache_creation_input_tokens"));
        let used = input + read + write;
        let model = answer.as_ref().and_then(|a| a["message"]["model"].as_str()).unwrap_or_default();
        if let Some(window) = window_of(model, used) {
            let (level, text, v) = context(used / window, used, window);
            let proof = format!("usage: input {input} + cache read {read} + cache write {write} = {used} / {window}");
            out.push(Check { key: "context", level, text, vars: Some(v), from: "transcript", proof, at: answered });
        }
    }

    // working, but nothing new comes
    let works = i.agent.filter(|a| a.status == "working");
    let step = works.filter(|a| a.engine == "thclaws").and(i.screen).and_then(thclaws_step);
    let still = step.map(|(min, line)| (min, "screen", line)).or_else(|| {
        let at = works.and(i.modified)?;
        let proof = format!("last change {} · herdr says working", iso(at).unwrap_or_default());
        Some((i.now.saturating_sub(at) / 60_000, "transcript", proof))
    });
    if let Some((min, from, proof)) = still {
        let stalled = min >= STALL_MIN;
        out.push(Check {
            key: "stalled",
            level: if stalled { Level::Bad } else { Level::Ok },
            text: if stalled { format!("working, no new line for {min} min") } else { "working".into() },
            vars: Some(vars(json!({ "min": min.to_string() }))),
            from,
            proof,
            at: None,
        });
    }
    out
}

/// The worst level of a set of checks.
pub fn worst(checks: &[Check]) -> Level {
    checks.iter().map(|c| c.level).max().unwrap_or(Level::Ok)
}

/// A screen's last `n` lines with text, trailing blanks cut.
pub fn screen_tail(screen: &str, n: usize) -> Vec<String> {
    let mut lines: Vec<&str> = screen.lines().map(str::trim_end).collect();
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    lines[lines.len().saturating_sub(n)..].iter().map(|l| l.to_string()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::herdr::ask_menu;

    fn answer(at: &str, usage: Value) -> String {
        json!({ "type": "assistant", "timestamp": at, "message": { "model": "claude-opus-5-5", "usage": usage, "content": [{ "type": "text", "text": "ok" }] } }).to_string()
    }
    fn api_error(at: &str, error: &str, text: &str) -> String {
        json!({ "type": "assistant", "timestamp": at, "isApiErrorMessage": true, "error": error, "message": { "model": "<synthetic>", "content": [{ "type": "text", "text": text }] } }).to_string()
    }
    /// a failed turn as our transcripts keep it
    fn failed(text: &str) -> String {
        json!({ "type": "assistant", "uuid": "u", "at": 1_798_632_862_859u64, "isApiErrorMessage": true, "message": { "role": "assistant", "content": [{ "type": "text", "text": text }] } }).to_string()
    }
    const NOW: u64 = 1_797_163_200_000;
    fn of(transcript: &str) -> Vec<Check> {
        check(&Input { transcript: Some(transcript), now: NOW, ..Default::default() })
    }
    fn get<'a>(c: &'a [Check], key: &str) -> &'a Check {
        c.iter().find(|c| c.key == key).unwrap_or_else(|| panic!("no {key} in {c:?}"))
    }
    fn recorded(name: &str) -> String {
        std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test/fixtures/health").join(name)).unwrap()
    }
    fn agent(engine: &str, status: &str) -> LiveAgent {
        LiveAgent { pane: "w1:p1".into(), hsession: "demo".into(), status: status.into(), engine: engine.into(), ..Default::default() }
    }

    #[test]
    fn a_limit_after_the_last_answer() {
        let usage = json!({ "input_tokens": 12, "cache_read_input_tokens": 301_880, "cache_creation_input_tokens": 2_506 });
        let limit = "You've hit your 5-hour limit · resets 7pm (Asia/Bangkok)";
        let c = of(&[answer("2026-12-13T11:47:31Z", usage.clone()), api_error("2026-12-13T11:52:07Z", "rate_limit", limit)].join("\n"));
        let q = get(&c, "quota");
        assert_eq!((q.level, q.text.as_str()), (Level::Bad, "5-hour limit reached · resets 7pm (Asia/Bangkok)"));
        assert_eq!(q.proof, format!("error: rate_limit · \"{limit}\""));
        assert_eq!(q.at.as_deref(), Some("2026-12-13T11:52:07Z"));
        assert_eq!((get(&c, "login").level, worst(&c)), (Level::Ok, Level::Bad));
        let ctx = get(&c, "context");
        assert_eq!(ctx.text, "30% (304k of 1000k)");
        assert_eq!(ctx.proof, "usage: input 12 + cache read 301880 + cache write 2506 = 304398 / 1000000");
        // an error before a later real answer is over
        let c = of(&[api_error("2026-12-13T10:00:00Z", "rate_limit", limit), answer("2026-12-13T11:00:00Z", usage)].join("\n"));
        assert_eq!(get(&c, "quota").level, Level::Ok);
        assert_eq!(get(&c, "login").proof, "last answer ok at 2026-12-13T11:00:00Z");
    }

    #[test]
    fn what_zai_says_through_thclaws_and_omp() {
        let in_words = |code: u32, said: &str| match code {
            401 => format!("Z.ai refused the key (401): check it, or make a new one at z.ai. It says: {said}"),
            429 => format!("The key has no quota left right now (429): try again later, or with a smaller model. It says: {said}"),
            n => format!("Z.ai did not take the request ({n}). It says: {said}"),
        };
        let cases = [
            (401, "1000", "token expired or incorrect", "login", Level::Bad, "Z.ai refused the key (401)"),
            (401, "1000", "身份验证失败。", "login", Level::Bad, ""),
            (429, "1113", "Insufficient balance or no resource package. Please recharge.", "quota", Level::Bad, "no balance left"),
            (
                429,
                "1308",
                "Usage limit reached for 5 hour. Your limit will reset at 2026-12-31 01:14:35",
                "quota",
                Level::Bad,
                "5-hour limit reached · resets 2026-12-31 01:14:35",
            ),
            (
                429,
                "1317",
                "Usage limit reached for the past 7 days. Insufficient balance for extra usage. Resets at 2026-12-31 01:14:35.",
                "quota",
                Level::Bad,
                "7-day limit reached",
            ),
            (
                429,
                "1310",
                "Weekly/Monthly Limit Exhausted. Your limit will reset at 2027-01-02 00:00:00",
                "quota",
                Level::Bad,
                "weekly/monthly limit reached · resets 2027",
            ),
            (
                429,
                "1309",
                "Your GLM Coding Plan package has expired and is temporarily unavailable.",
                "quota",
                Level::Bad,
                "the GLM Coding Plan",
            ),
            (429, "1302", "Rate limit reached for requests", "quota", Level::Warn, "too many requests"),
            (429, "1311", "Your current subscription plan does not yet include access to glm-9", "model", Level::Bad, ""),
            (400, "1261", "Prompt exceeds max length", "context", Level::Bad, "the talk is longer"),
            (400, "1211", "Unknown Model, please check the model code.", "model", Level::Bad, "Z.ai did not take"),
        ];
        for (status, code, said, key, level, text) in cases {
            let omp = format!("{status} {}", json!({ "error": { "message": said, "type": code } }));
            for words in [in_words(status, said), omp.clone()] {
                let c = of(&failed(&words));
                let bad: Vec<_> = c.iter().filter(|c| c.level != Level::Ok).collect();
                assert_eq!(bad.len(), 1, "{words}: {c:?}");
                assert_eq!((bad[0].key, bad[0].level), (key, level), "{words}");
                assert!(words == omp || bad[0].text.starts_with(text), "{:?}", bad[0].text);
                assert!(bad[0].proof.starts_with("error: turn failed · \"") && bad[0].at.as_deref() == Some("2026-12-30T12:14:22.859Z"));
            }
        }
        let c = of(&failed("put your Z.ai (GLM) key in /run/secrets/glm_key (or name another file in PURRCLAWS_GLM_KEY_FILE)"));
        assert_eq!(get(&c, "login").level, Level::Bad);
        assert_eq!(get(&of(&failed("omp has no model \"zai/glm-99\": pick another one")), "model").level, Level::Bad);
        assert_eq!(get(&of(&failed("The turn reached the limit of its steps.")), "model").level, Level::Warn);
        // our own transcripts: an answer after the error, and it is over
        let ok =
            json!({ "type": "assistant", "at": 1, "message": { "model": "zai/glm-5.4", "content": [{ "type": "text", "text": "hi" }] } });
        let c = of(&format!("half a line\n{}\n{ok}\n", failed("429")));
        assert_eq!((worst(&c), c.len(), get(&c, "quota").at.clone()), (Level::Ok, 2, None));
    }

    #[test]
    fn what_a_pane_shows() {
        for (engine, file) in [("thclaws", "thclaws-401.txt"), ("omp", "omp-401.txt")] {
            let (s, a) = (recorded(file), agent(engine, "idle"));
            let c = check(&Input { agent: Some(&a), screen: Some(&s), now: NOW, ..Default::default() });
            let l = get(&c, "login");
            assert_eq!((l.level, l.from), (Level::Bad, "screen"), "{engine}");
            assert_eq!(l.text, "Z.ai says no (401): 身份验证失败。");
            assert!(l.proof.contains("401") && l.proof.contains("\"1000\""), "{}", l.proof);
            assert_eq!(get(&c, "menu").level, Level::Ok);
        }
        // the talk went on
        let s = format!("{}hi\nHello there!\n[tokens: 3in/8out]\n❯\n", recorded("thclaws-401.txt"));
        let a = agent("thclaws", "idle");
        assert_eq!(worst(&check(&Input { agent: Some(&a), screen: Some(&s), now: NOW, ..Default::default() })), Level::Ok);
        let s = recorded("omp-401.txt");
        assert_eq!(omp_context(&s), Some((0.006, 1e6, "0.6% of 1M".into())));
        let a = agent("omp", "idle");
        let full = s.replace("0.6%", "93%");
        let c = check(&Input { agent: Some(&a), screen: Some(&full), now: NOW, ..Default::default() });
        assert_eq!((get(&c, "context").level, get(&c, "context").text.as_str()), (Level::Bad, "93% (930k of 1000k)"));
    }

    #[test]
    fn a_pane_that_waits_or_does_not_move() {
        let screen =
            std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test/fixtures/ask-menu/omp-approval.txt"))
                .unwrap();
        let a = agent("omp", "blocked");
        let menu = ask_menu::ask_at("omp", "blocked", &screen);
        let c = check(&Input { agent: Some(&a), screen: Some(&screen), menu: menu.as_ref(), now: NOW, ..Default::default() });
        let m = get(&c, "menu");
        assert_eq!((m.level, m.text.as_str()), (Level::Bad, "waits at: Allow tool: bash Command: touch one.txt && ls"));
        assert_eq!(m.proof, "herdr w1:p1 agent_status: blocked · 3 choices");
        let c = check(&Input { agent: Some(&a), screen: Some(""), now: NOW, ..Default::default() });
        assert_eq!(get(&c, "menu").text, "waits at: a prompt");

        let a = agent("thclaws", "working");
        let at = |min: u64| {
            check(&Input { agent: Some(&a), screen: Some(""), modified: Some(NOW - min * 60_000), now: NOW, ..Default::default() })
        };
        assert_eq!(get(&at(6), "stalled").text, "working, no new line for 6 min");
        assert_eq!((get(&at(6), "stalled").level, get(&at(4), "stalled").level), (Level::Bad, Level::Ok));
        // thClaws' own clock counts more than its file, which it writes when the turn is over
        for (row, bad) in
            [("  ⠙ Thinking (6m 2s)", true), ("  ⠹ Bash (make)        1h 0m 3s", true), ("  ⠹ Bash (sleep 600s)   59s", false)]
        {
            let c = check(&Input { agent: Some(&a), screen: Some(row), modified: Some(NOW - 3_600_000), now: NOW, ..Default::default() });
            assert_eq!((get(&c, "stalled").level == Level::Bad, get(&c, "stalled").from), (bad, "screen"), "{row}");
        }
        assert_eq!(screen_tail("a\nb\nc\n\n\n", 2), ["b", "c"]);
        assert!(screen_tail("", 5).is_empty());
    }

    #[test]
    fn windows() {
        for (model, k) in [
            ("zai/glm-5.4", 1000.0),
            ("zai/glm-5.3-flash", 1000.0),
            ("glm-4.6", 200.0),
            ("glm-4.5-air", 131.072),
            ("claude-haiku-4-5", 200.0),
        ] {
            assert_eq!(window_of(model, 5e4), Some(k * 1000.0), "{model}");
        }
        assert_eq!(window_of("x/y", 1.0), None);
    }
}
