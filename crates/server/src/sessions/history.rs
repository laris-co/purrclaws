//! One session's messages, as the small blocks the page draws.
//!
//! The page looks at an open chat every few seconds, so an unchanged transcript costs one look at the file: its version
//! is its size and time (and how many recalls were saved), sent as the ETag, and the page's `If-None-Match` is answered
//! before anything is read. A transcript that grew is not read again either: only its new lines are. Of one over
//! [`WHOLE`] only the end is read: a session that lives for weeks may pass 2 GB, and what is wanted is at the end.
//!
//! What was read is shared: an answer is written out of it piece by piece as the asker takes it, so many slow readers of
//! one long talk cost no copy each. An asker who goes away stops nothing: the read ends and is there for the next one.

use std::collections::VecDeque;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use axum::body::Body;
use bytes::Bytes;
use purr_engine::{Image, Message, Part, Role};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::{cut, from_line, index};
use crate::App;
use crate::core::files;

/// Up to this size a transcript is read whole; of a larger one, [`END`] of its end.
pub const WHOLE: u64 = 64 * 1024 * 1024;
pub const END: u64 = 16 * 1024 * 1024;
/// Sessions kept read, and how much of them in all.
const KEEP: usize = 8;
const KEEP_BYTES: usize = 256 * 1024 * 1024;

// ── blocks ──

fn image(media_type: Option<&str>, data: Option<&str>) -> Value {
    match data {
        // small enough to go inside the answer
        Some(d) if !d.is_empty() && d.len() < 4 * 1024 * 1024 => {
            json!({ "type": "image", "src": format!("data:{};base64,{d}", media_type.unwrap_or("image/png")) })
        }
        Some(_) => json!({ "type": "image", "src": null, "note": "image too large to show" }),
        None => json!({ "type": "image", "src": null, "note": "image" }),
    }
}
fn image_block(b: &Value) -> Value {
    let s = &b["source"];
    if s["type"] == "base64" { image(s["media_type"].as_str(), Some(s["data"].as_str().unwrap_or_default())) } else { image(None, None) }
}
fn result(id: Option<&str>, ok: bool, text: &str, mut images: Vec<Value>) -> Value {
    images.retain(|i| i["src"].is_string());
    let mut m = Map::from_iter([("type".to_string(), json!("tool_result"))]);
    if let Some(id) = id {
        m.insert("toolUseId".into(), json!(id));
    }
    m.insert("isError".into(), json!(!ok));
    m.insert("text".into(), json!(cut(text, 4000)));
    m.insert("images".into(), json!(images));
    Value::Object(m)
}

/// A message's content as a transcript holds it, cut into what the page draws.
pub fn blocks(content: Value) -> Vec<Value> {
    let list = match content {
        Value::String(s) => return vec![json!({ "type": "text", "text": s })],
        Value::Array(a) => a,
        _ => return vec![],
    };
    list.into_iter()
        .map(|b| {
            let kind = b["type"].as_str().unwrap_or_default().to_string();
            // the named fields, moved over; one that is not there stays away
            let take = |mut b: Value, fields: &[(&str, &str)]| {
                let mut m = Map::from_iter([("type".to_string(), json!(kind))]);
                for (from, to) in fields {
                    if let Some(v) = b.get_mut(*from) {
                        m.insert((*to).into(), v.take());
                    }
                }
                Value::Object(m)
            };
            match kind.as_str() {
                "text" => take(b, &[("text", "text")]),
                "thinking" => take(b, &[("thinking", "text")]),
                "tool_use" => take(b, &[("id", "id"), ("name", "name"), ("input", "input")]),
                "image" => image_block(&b),
                "tool_result" => {
                    let (text, images) = match &b["content"] {
                        Value::String(s) => (s.clone(), vec![]),
                        Value::Array(a) => (
                            a.iter().map(|x| x["text"].as_str().unwrap_or_default()).collect::<Vec<_>>().join("\n"),
                            a.iter().filter(|x| x["type"] == "image").map(image_block).collect(),
                        ),
                        _ => (String::new(), vec![]),
                    };
                    let bad = b["is_error"].as_bool().unwrap_or(false);
                    result(b["tool_use_id"].as_str(), !bad, &text, images)
                }
                "" => json!({}),
                other => json!({ "type": other }),
            }
        })
        .collect()
}

fn block_of(p: &Part) -> Value {
    let pic = |i: &Image| image(Some(&i.media_type), Some(&i.data));
    match p {
        Part::Text(t) => json!({ "type": "text", "text": t }),
        Part::Thinking(t) => json!({ "type": "thinking", "text": t }),
        Part::ToolUse { id, name, input } => json!({ "type": "tool_use", "id": id, "name": name, "input": input }),
        Part::ToolResult { id, ok, output, images } => result(Some(id), *ok, output, images.iter().map(pic).collect()),
        Part::Image(i) => pic(i),
    }
}

/// An engine's own message as rows of the page. What tools gave back is a user's row there: an answer that holds its
/// tool calls and their results is several rows.
fn rows_of(m: &Message) -> Vec<Row> {
    let mut out: Vec<(&str, Vec<Value>)> = Vec::new();
    for p in &m.parts {
        let role = if m.role == Role::User || matches!(p, Part::ToolResult { .. }) { "user" } else { "assistant" };
        match out.last_mut().filter(|l| l.0 == role) {
            Some(l) => l.1.push(block_of(p)),
            None => out.push((role, vec![block_of(p)])),
        }
    }
    let id = |n: usize| if n == 0 { m.id.clone() } else { format!("{}-{n}", m.id) };
    out.into_iter()
        .enumerate()
        .map(|(n, (role, b))| Row::new(role, &id(n), m.at, m.model.as_deref().filter(|_| role == "assistant").map(|m| json!(m)), b))
        .collect()
}

// ── rows ──

/// A message, ready to send.
struct Row {
    json: String,
    /// when it was written, ms: told only to an asker who wants it (`?times=1`), so that every other answer stays as it was
    at: Option<u64>,
    /// a person's words, to find the message a recall was made for
    asked: Option<String>,
}

impl Row {
    fn new(role: &str, uuid: &str, at: Option<u64>, model: Option<Value>, blocks: Vec<Value>) -> Self {
        let asked = (role == "user").then(|| {
            let t: Vec<&str> = blocks.iter().filter(|b| b["type"] == "text").map(|b| b["text"].as_str().unwrap_or_default()).collect();
            t.join(" ")
        });
        let mut m = Map::from_iter([("role".to_string(), json!(role)), ("uuid".to_string(), json!(uuid))]);
        if let Some(model) = model {
            m.insert("model".into(), model);
        }
        m.insert("blocks".into(), Value::Array(blocks));
        Self { json: Value::Object(m).to_string(), at, asked: asked.filter(|a| !a.is_empty()) }
    }

    /// A line of a transcript; `None`: it holds no message.
    fn read(line: &[u8]) -> Option<Self> {
        #[derive(Deserialize)]
        struct Line {
            #[serde(rename = "type")]
            kind: String,
            uuid: Option<String>,
            at: Option<u64>,
            message: Option<Value>,
        }
        let l: Line = from_line(line)?;
        let mut m = l.message.filter(|m| !m.is_null() && (l.kind == "user" || l.kind == "assistant"))?;
        let content = m.get_mut("content").map(Value::take).unwrap_or_default();
        let model = m.get_mut("model").map(Value::take).filter(Value::is_string);
        Some(Self::new(&l.kind, l.uuid.as_deref().unwrap_or_default(), l.at, model, blocks(content)))
    }
}

// ── recalls ──

#[derive(Deserialize)]
struct Recall {
    #[serde(default)]
    prompt: String,
    #[serde(default)]
    ms: Value,
    #[serde(default)]
    hits: Value,
}
// what the brain found for this session's messages (saved by the turn, one line each)
fn recalls(app: &App, id: &str) -> Vec<Recall> {
    let text = files::read_text(&app.settings.data("recall").join(format!("{id}.jsonl"))).unwrap_or_default();
    text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

/// The answer's size at which a piece of it is sent.
const PIECE: usize = 64 * 1024;

/// A session's messages, on their way to somebody.
#[derive(Default)]
pub struct Talk {
    rows: Vec<Arc<Row>>,
    recalls: Vec<Recall>,
    /// every message with its time
    pub times: bool,
}

impl Talk {
    /// The answer as one JSON list, a piece at a time: each saved recall stands right after the message it was made for (in
    /// order, found by its words).
    fn pieces(self) -> impl Iterator<Item = Bytes> {
        let times = self.times;
        let mut rows = self.rows.into_iter();
        let mut recalls = self.recalls.into_iter().enumerate().peekable();
        let (mut open, mut over) = (b'[', false);
        std::iter::from_fn(move || {
            if over {
                return None;
            }
            let mut out = Vec::new();
            while out.len() < PIECE {
                let Some(r) = rows.next() else {
                    if open == b'[' {
                        out.push(open);
                    }
                    out.push(b']');
                    over = true;
                    break;
                };
                out.push(std::mem::replace(&mut open, b','));
                match r.at.filter(|_| times) {
                    // (a row is an object with a role at least: the time goes behind its first brace)
                    Some(at) => out.extend_from_slice(format!("{{\"at\":{at},{}", &r.json[1..]).as_bytes()),
                    None => out.extend_from_slice(r.json.as_bytes()),
                }
                let for_this =
                    |c: &Recall| !c.prompt.is_empty() && r.asked.as_ref().is_some_and(|asked| asked.contains(cut(&c.prompt, 60)));
                if let Some((k, c)) = recalls.next_if(|(_, c)| for_this(c)) {
                    let recall =
                        json!({ "role": "recall", "uuid": format!("recall-{k}"), "blocks": [], "recall": { "ms": c.ms, "hits": c.hits } });
                    out.extend_from_slice(format!(",{recall}").as_bytes());
                }
            }
            Some(out.into())
        })
    }
    #[cfg(test)]
    pub(super) fn json(self) -> Value {
        serde_json::from_slice(&self.pieces().collect::<Vec<_>>().concat()).unwrap()
    }
    pub fn into_body(self) -> Body {
        Body::from_stream(futures::stream::iter(self.pieces().map(Ok::<_, std::convert::Infallible>)))
    }
}

// ── transcripts, kept read ──

/// A transcript's version: size and time.
type Version = (u64, u64);

struct Loaded {
    file: PathBuf,
    version: Version,
    /// up to here (the end of a whole line) it is in `rows`
    end: u64,
    /// the bytes before `end`: a file that does not have them there is another one
    before: Vec<u8>,
    rows: Vec<Arc<Row>>,
    /// a last line without its end
    last: Option<Arc<Row>>,
    bytes: usize,
}

const BEFORE: u64 = 64;
fn bytes_before(f: &mut File, end: u64) -> std::io::Result<Vec<u8>> {
    let from = end.saturating_sub(BEFORE);
    let mut b = vec![0; (end - from) as usize];
    f.seek(SeekFrom::Start(from))?;
    f.read_exact(&mut b)?;
    Ok(b)
}

fn read(file: &Path, was: Option<&Loaded>, whole: u64, end: u64) -> std::io::Result<Loaded> {
    let mut f = File::open(file)?;
    let m = f.metadata()?;
    let version = (m.len(), index::modified_ms(&m));
    let size = version.0;
    let grown = was.filter(|w| w.file == file && w.end > 0 && w.end <= size && bytes_before(&mut f, w.end).is_ok_and(|b| b == w.before));
    let (mut at, mut rows, mut bytes) = match grown {
        Some(w) => (w.end, w.rows.clone(), w.bytes),
        None => (0, Vec::new(), 0),
    };
    let mut skip = false;
    if size - at > whole {
        // too much: what was read before goes too, or there would be a hole in the talk
        (at, rows, bytes, skip) = (size - end.min(whole), Vec::new(), 0, true);
    }
    f.seek(SeekFrom::Start(at))?;
    // only up to the size this version has: what is written meanwhile belongs to the next one
    let mut r = BufReader::with_capacity(256 * 1024, (&mut f).take(size - at));
    let (mut line, mut last) = (Vec::new(), None);
    loop {
        line.clear();
        let n = r.read_until(b'\n', &mut line)?;
        if n == 0 {
            break;
        }
        let row = if skip { None } else { Row::read(&line) };
        if line.last() != Some(&b'\n') {
            last = row.map(Arc::new);
            break;
        }
        skip = false;
        at += n as u64;
        if let Some(row) = row {
            bytes += row.json.len();
            rows.push(Arc::new(row));
        }
    }
    drop(r);
    if rows.is_empty() && last.is_none() && size > whole && end < whole {
        return read(file, None, whole, whole); // one message longer than the end that was read
    }
    let before = bytes_before(&mut f, at)?;
    Ok(Loaded { file: file.into(), version, end: at, before, rows, last, bytes })
}

type Slot = Arc<tokio::sync::Mutex<Option<Arc<Loaded>>>>;

/// The transcripts read last, the newest at the end.
#[derive(Default)]
pub struct Loads {
    kept: Mutex<VecDeque<(String, Slot, usize)>>,
}

impl Loads {
    fn slot(&self, id: &str) -> Slot {
        let mut k = self.kept.lock().unwrap_or_else(|p| p.into_inner());
        let had = k.iter().position(|(i, ..)| i == id).and_then(|n| k.remove(n));
        let one = had.unwrap_or_else(|| (id.into(), Slot::default(), 0));
        let slot = one.1.clone();
        k.push_back(one);
        while k.len() > KEEP {
            k.pop_front();
        }
        slot
    }
    // it is this big now: the oldest go until all fit
    fn weigh(&self, id: &str, bytes: usize) {
        let mut k = self.kept.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(one) = k.iter_mut().find(|(i, ..)| i == id) {
            one.2 = bytes;
        }
        while k.len() > 1 && k.iter().map(|x| x.2).sum::<usize>() > KEEP_BYTES {
            k.pop_front();
        }
    }
}

/// The answer to GET /api/sessions/{id}.
#[derive(Default)]
pub struct Answer {
    pub etag: Option<String>,
    /// `None`: the asker has this version already
    pub body: Option<Talk>,
}

fn etag(v: Version, recalls: usize) -> String {
    format!("\"{}-{}-r{recalls}\"", v.0, v.1)
}

pub async fn of(app: &Arc<App>, id: &str, if_none_match: Option<&str>) -> std::io::Result<Answer> {
    let sid = id.to_string();
    let now = index::off(app, move |app| {
        let t = index::transcript_of(app, &sid)?;
        let m = std::fs::metadata(&t.file).ok()?;
        Some((t.file.clone(), (m.len(), index::modified_ms(&m)), recalls(app, &sid)))
    });
    let Some((file, version, recalls)) = now.await else { return of_engine(app, id).await };
    let tag = etag(version, recalls.len());
    if if_none_match == Some(tag.as_str()) {
        return Ok(Answer { etag: Some(tag), body: None });
    }
    // everybody who asks for this session meanwhile waits for this one read
    let mut slot = app.sessions.history.slot(id).lock_owned().await;
    let had = slot.clone().filter(|l| l.version == version && l.file == file);
    let loaded = match had {
        Some(l) => l,
        None => {
            let (app, sid) = (app.clone(), id.to_string());
            // the lock goes along: when the asker goes away the read still runs, and the next one has to wait for it. Else
            // a page that comes and goes would start one read after the other, each with a whole transcript in memory
            let l = tokio::task::spawn_blocking(move || {
                let l = Arc::new(read(&file, slot.as_deref(), WHOLE, END)?);
                if l.version.0 > WHOLE && slot.is_none() {
                    app.log.add("transcript.tail", Some(&sid), json!({ "size": l.version.0, "read": END }));
                }
                *slot = Some(l.clone());
                app.sessions.history.weigh(&sid, l.bytes);
                std::io::Result::Ok(l)
            });
            l.await.map_err(std::io::Error::other)??
        }
    };
    let rows = loaded.rows.iter().chain(&loaded.last).cloned().collect();
    Ok(Answer { etag: Some(etag(loaded.version, recalls.len())), body: Some(Talk { rows, recalls, times: false }) })
}

// a talk we have no transcript of (it was started in a terminal): what its engine kept. Nobody knows it: no messages
async fn of_engine(app: &Arc<App>, id: &str) -> std::io::Result<Answer> {
    let mut silent = None;
    for e in app.engines.list() {
        match tokio::time::timeout(app.settings.limit(index::ENGINE_TIME), e.history(id)).await {
            Ok(None) => {}
            Ok(Some(all)) => {
                let sid = id.to_string();
                let talk = move |app: &App| Talk {
                    rows: all.iter().flat_map(rows_of).map(Arc::new).collect(),
                    recalls: recalls(app, &sid),
                    times: false,
                };
                return Ok(Answer { etag: None, body: Some(index::off(app, talk).await) });
            }
            Err(_) => silent = Some(e.label().to_string()),
        }
    }
    match silent {
        // an empty talk would be a lie: nobody could be asked
        Some(e) => Err(std::io::Error::other(format!("{e} does not answer, so this session cannot be read now"))),
        None => Ok(Answer { etag: None, body: Some(Talk::default()) }),
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::*;

    fn json_of(a: Answer) -> Value {
        a.body.unwrap().json()
    }

    #[test]
    fn blocks_as_the_page_draws_them() {
        let png = json!({ "type": "image", "source": { "type": "base64", "media_type": "image/png", "data": "QUJD" } });
        let got = blocks(json!([
            { "type": "text", "text": "hi", "more": 1 },
            { "type": "thinking", "thinking": "hm", "signature": "x" },
            { "type": "tool_use", "id": "t1", "name": "Bash", "input": { "command": "ls" } },
            { "type": "tool_result", "tool_use_id": "t1", "content": [{ "type": "text", "text": "a" }, png, { "type": "text", "text": "b" }] },
            { "type": "tool_result", "tool_use_id": "t2", "is_error": true, "content": "ก".repeat(5000) },
            { "type": "image", "source": { "type": "url" } },
            { "type": "later" },
        ]));
        assert_eq!(got[0], json!({ "type": "text", "text": "hi" }));
        assert_eq!(got[1], json!({ "type": "thinking", "text": "hm" }));
        assert_eq!(got[2]["input"]["command"], "ls");
        assert_eq!(
            got[3],
            json!({ "type": "tool_result", "toolUseId": "t1", "isError": false, "text": "a\n\nb", "images": [{ "type": "image", "src": "data:image/png;base64,QUJD" }] })
        );
        assert_eq!((got[4]["isError"].as_bool(), got[4]["text"].as_str().unwrap().chars().count()), (Some(true), 4000));
        assert_eq!((got[5]["note"].as_str(), &got[6]), (Some("image"), &json!({ "type": "later" })));
        assert_eq!(blocks(json!("plain")), [json!({ "type": "text", "text": "plain" })]);
    }

    #[tokio::test]
    async fn messages_a_version_and_a_304_that_reads_nothing() {
        let (app, _d) = App::for_test();
        let f = transcript(&app, &id(1), "/x", "thclaws", &[user("u1", "hello"), assistant("a1", "hi")]);
        let a = of(&app, &id(1), None).await.unwrap();
        let first = a.etag.clone();
        assert_eq!(
            json_of(a),
            json!([{ "role": "user", "uuid": "u1", "blocks": [{ "type": "text", "text": "hello" }] },
                   { "role": "assistant", "uuid": "a1", "model": "m/1", "blocks": [{ "type": "text", "text": "hi" }] }])
        );
        let same = of(&app, &id(1), first.as_deref()).await.unwrap();
        assert!(same.body.is_none() && same.etag == first);
        // it grew by a line and a half
        add(&f, &[user("u2", "more")]);
        std::io::Write::write_all(&mut std::fs::OpenOptions::new().append(true).open(&f).unwrap(), b"{\"type\":\"assis").unwrap();
        let b = of(&app, &id(1), first.as_deref()).await.unwrap();
        assert_ne!(b.etag, first);
        let b = json_of(b);
        assert_eq!((b[2]["uuid"].as_str(), b.as_array().unwrap().len()), (Some("u2"), 3));
        // another file under the same name
        transcript(&app, &id(1), "/x", "thclaws", &[user("n1", &"new ".repeat(200))]);
        assert_eq!(json_of(of(&app, &id(1), None).await.unwrap())[0]["uuid"], "n1");
        assert_eq!(json_of(of(&app, &id(8), None).await.unwrap()), json!([]));
    }

    #[tokio::test]
    async fn the_time_of_a_message_only_for_who_asks() {
        let (app, _d) = App::for_test();
        transcript(&app, &id(1), "/x", "thclaws", &[user("u1", "hello"), assistant("a1", "hi")]);
        let mut talk = of(&app, &id(1), None).await.unwrap().body.unwrap();
        talk.times = true;
        let all = talk.json();
        assert_eq!((&all[0]["at"], &all[1]["at"], &all[1]["uuid"]), (&json!(2), &json!(3), &json!("a1")));
        assert_eq!(json_of(of(&app, &id(1), None).await.unwrap())[0].get("at"), None);
    }

    #[test]
    fn a_grown_file_is_read_from_where_it_was_and_a_huge_one_from_its_end() {
        let (app, _d) = App::for_test();
        let many: Vec<Value> = (0..500).map(|n| user(&format!("u{n}"), "some words")).collect();
        let f = transcript(&app, &id(1), "/x", "thclaws", &many);
        let l = read(&f, None, WHOLE, END).unwrap();
        assert_eq!((l.rows.len(), l.end), (500, l.version.0));
        add(&f, &[user("last", "x")]);
        let l2 = read(&f, Some(&l), WHOLE, END).unwrap();
        assert_eq!(l2.rows.len(), 501);
        assert!(Arc::ptr_eq(&l.rows[7], &l2.rows[7]), "not parsed again");
        let end = read(&f, None, 2000, 1000).unwrap();
        assert!(end.rows.len() > 3 && end.rows.len() < 15);
        assert!(end.rows.last().unwrap().json.contains("\"last\""));
        assert!(Arc::ptr_eq(&end.rows[0], &read(&f, Some(&end), 2000, 1000).unwrap().rows[0]));
        add(&f, &[user("long", &"x".repeat(1500))]);
        let long = read(&f, None, 2000, 1000).unwrap();
        assert!(long.rows.last().unwrap().json.contains("\"long\""), "a message longer than the end is still shown");
    }

    #[tokio::test]
    async fn a_long_answer_comes_in_pieces_and_is_one_list() {
        let (app, _d) = App::for_test();
        let many: Vec<Value> = (0..400).map(|n| user(&format!("u{n}"), &"word ".repeat(100))).collect();
        transcript(&app, &id(1), "/x", "thclaws", &many);
        let talk = || async { of(&app, &id(1), None).await.unwrap().body.unwrap() };
        let pieces: Vec<Bytes> = talk().await.pieces().collect();
        assert!(pieces.len() > 2 && pieces.iter().all(|p| p.len() < PIECE + 1000));
        let all = talk().await.json();
        assert_eq!((all.as_array().unwrap().len(), all[399]["uuid"].as_str()), (400, Some("u399")));
    }

    #[tokio::test]
    async fn an_asker_who_goes_away_does_not_start_a_second_read() {
        let (app, _d) = App::for_test();
        let many: Vec<Value> = (0..3000).map(|n| user(&format!("u{n}"), &"word ".repeat(100))).collect();
        transcript(&app, &id(1), "/x", "thclaws", &many);
        let slot = app.sessions.history.slot(&id(1));
        // the first one leaves as soon as its read runs
        let gone = tokio::spawn({
            let app = app.clone();
            async move { of(&app, &id(1), None).await.map(|_| ()) }
        });
        while slot.try_lock().is_ok() {
            tokio::task::yield_now().await;
        }
        gone.abort();
        let _ = gone.await;
        // its read is finished for the next one, who waits for it
        assert_eq!(slot.lock().await.as_ref().map(|l| l.rows.len()), Some(3000));
    }

    #[tokio::test]
    async fn half_an_emoji_does_not_cost_a_message() {
        let (app, _d) = App::for_test();
        let f = transcript(&app, &id(1), "/x", "thclaws", &[]);
        // JavaScript cuts between the two halves of an emoji and writes what is left like this
        let line = r#"{"type":"user","uuid":"u1","message":{"role":"user","content":"a cat \ud83d"}}"#;
        std::io::Write::write_all(&mut std::fs::OpenOptions::new().append(true).open(&f).unwrap(), format!("{line}\n").as_bytes()).unwrap();
        assert_eq!(json_of(of(&app, &id(1), None).await.unwrap())[0]["blocks"][0]["text"], "a cat \u{fffd}");
        assert_eq!(index::get(&app, &id(1)).await.unwrap().title(), "a cat \u{fffd}");
    }

    #[tokio::test]
    async fn a_recall_stands_after_the_message_it_was_made_for() {
        let (app, _d) = App::for_test();
        transcript(&app, &id(1), "/x", "thclaws", &[user("u1", "hello"), assistant("a1", "hi"), user("u2", "where is it?")]);
        let file = app.settings.data("recall").join(format!("{}.jsonl", id(1)));
        crate::core::files::append_line(
            &file,
            &json!({ "at": 1, "prompt": "where is it?", "ms": 12, "hits": [{ "where": "a", "score": 0.5, "text": "b" }] }),
        )
        .unwrap();
        let a = of(&app, &id(1), None).await.unwrap();
        assert!(a.etag.as_ref().unwrap().ends_with("-r1\""));
        let v = json_of(a);
        assert_eq!(
            v[3],
            json!({ "role": "recall", "uuid": "recall-0", "blocks": [], "recall": { "ms": 12, "hits": [{ "where": "a", "score": 0.5, "text": "b" }] } })
        );
    }

    #[tokio::test]
    async fn an_engines_own_talk_is_shown_with_its_tools() {
        let (app, d) = App::for_test();
        let e = app.engines.get("fake").unwrap();
        let turn = purr_engine::Turn { cwd: d.path().into(), prompt: "write a.txt".into(), resume: Some(id(7)), ..Default::default() };
        futures::StreamExt::count(e.run(turn, Arc::new(purr_engine::AllowAll), Default::default())).await;
        let a = of(&app, &id(7), None).await.unwrap();
        let etag = a.etag.clone();
        let v = json_of(a);
        let roles: Vec<&str> = v.as_array().unwrap().iter().map(|m| m["role"].as_str().unwrap()).collect();
        assert_eq!((roles, etag), (vec!["user", "assistant", "user", "assistant"], None));
        assert_eq!(v[2]["blocks"][0]["toolUseId"], v[1]["blocks"][0]["id"]);
    }
}
