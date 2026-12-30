//! The transcripts purrclaws keeps of every engine's sessions: `~/.purrbot/projects/<folder>/<session>.jsonl`, one JSON
//! value per line, the format the Bun server wrote for its engine plugins (so its files are read here too):
//!
//! ```text
//! {"type":"engine-session","engine":"thclaws","session":"…","cwd":"/home/ann/app","at":1767000000000}    first line
//! {"type":"user","uuid":"…","at":…,"message":{"role":"user","content":[{"type":"text","text":"hello"}]}}
//! {"type":"assistant","uuid":"…","at":…,"message":{"role":"assistant","model":"zai/glm-5.4","content":[…]}}
//! {"type":"title","title":"The login page","at":…}      a name a person gave it; the last one counts
//! {"type":"tag","tag":"purrbot:team:mali","at":…}       the team bot it belongs to
//! ```
//!
//! Content blocks are `text`, `thinking`, `tool_use`, `tool_result` and `image`, as the Messages API writes them
//! ([`crate::chat::blocks`] cuts them for the page). So the list, the history and "which engine is this session on" never
//! need the engine. A line is one write: two writers never mix, and a crash leaves at most half a line at the end, which
//! readers skip and the next writer closes.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use purr_engine::{Message, Part, Role};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::home;
use crate::App;
use crate::core::debug::now_ms;
use crate::core::den::Place;
use crate::core::files;

/// The first line of a transcript.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Header {
    /// always `engine-session`
    #[serde(rename = "type")]
    pub kind: String,
    pub engine: String,
    pub session: String,
    pub cwd: String,
    #[serde(default)]
    pub at: u64,
}

/// A session with a transcript of ours.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub engine: String,
    pub session: String,
    pub cwd: PathBuf,
    /// when it began, ms since epoch
    pub at: u64,
    pub file: PathBuf,
}

/// Where each session's file was last seen: a session never moves, so a known one is found with one look at the disk.
#[derive(Default)]
pub struct Transcripts {
    known: Mutex<HashMap<String, Entry>>,
}

impl Transcripts {
    fn known(&self) -> std::sync::MutexGuard<'_, HashMap<String, Entry>> {
        self.known.lock().unwrap_or_else(|p| p.into_inner())
    }
}

/// May this id name a file? (Older sessions had ids that are not UUIDs.)
fn names_a_file(id: &str) -> bool {
    (8..=100).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// The header of a transcript; `None` when the file is something else (an index, a file of omp's own).
pub fn header_of(file: &Path) -> Option<Header> {
    let mut line = String::new();
    BufReader::new(File::open(file).ok()?.take(64 * 1024)).read_line(&mut line).ok()?;
    serde_json::from_str::<Header>(&line).ok().filter(|h| h.kind == "engine-session")
}

// a link is omp's own file that the Bun server put here: not a transcript of ours
fn entry_at(file: &Path) -> Option<Entry> {
    if !std::fs::symlink_metadata(file).ok()?.is_file() {
        return None;
    }
    let h = header_of(file)?;
    (file.file_stem()?.to_str()? == h.session).then(|| Entry {
        engine: h.engine,
        session: h.session,
        cwd: h.cwd.into(),
        at: h.at,
        file: file.into(),
    })
}

fn project_dirs(app: &App) -> impl Iterator<Item = PathBuf> {
    std::fs::read_dir(app.settings.transcripts.join("projects")).into_iter().flatten().flatten().map(|e| e.path())
}

/// The session's transcript. Looks into every project folder when it is not known yet: call it off the async threads.
pub fn find(app: &App, id: &str) -> Option<Entry> {
    if !names_a_file(id) {
        return None;
    }
    if let Some(e) = app.transcripts.known().get(id).cloned()
        && e.file.is_file()
    {
        return Some(e);
    }
    let name = format!("{id}.jsonl");
    let e = project_dirs(app).find_map(|d| entry_at(&d.join(&name)))?;
    app.transcripts.known().insert(id.into(), e.clone());
    Some(e)
}

/// The last `max` lines of a file, oldest first, without reading what comes before them.
pub fn last_lines(file: &(impl Place + ?Sized), max: usize) -> Vec<Vec<u8>> {
    let Ok(mut f) = files::open(file) else { return vec![] };
    let mut at = f.metadata().map(|m| m.len()).unwrap_or(0);
    let mut tail: Vec<u8> = Vec::new();
    let mut step = 64 * 1024;
    // one more line end than lines: the first piece may begin in the middle of a line
    while at > 0 && tail.iter().filter(|b| **b == b'\n').count() <= max {
        let from = at.saturating_sub(step);
        let mut piece = vec![0; (at - from) as usize];
        if f.seek(SeekFrom::Start(from)).and_then(|_| f.read_exact(&mut piece)).is_err() {
            break;
        }
        piece.extend_from_slice(&tail);
        (tail, at, step) = (piece, from, step * 2);
    }
    let mut all: Vec<Vec<u8>> = tail.split(|b| *b == b'\n').filter(|l| !l.is_empty()).map(<[u8]>::to_vec).collect();
    if at > 0 && !all.is_empty() {
        all.remove(0);
    }
    all.split_off(all.len().saturating_sub(max))
}

/// What was said in a session, words only: for an engine that has no record of it (`Turn::before`). The newest of it, up to
/// about 100,000 tokens. Blocking.
pub fn said(file: &Path) -> Vec<Message> {
    const MOST: usize = 400_000;
    let (mut all, mut size) = (Vec::new(), 0);
    for l in last_lines(file, 5000).into_iter().rev().filter_map(|l| super::from_line::<Value>(&l)) {
        let role = match l["type"].as_str() {
            Some("user") => Role::User,
            // why a turn failed is our own line: nobody said it
            Some("assistant") if l["isApiErrorMessage"] != true => Role::Assistant,
            _ => continue,
        };
        // a message's content is a list of blocks, or (as other programs write it) just its words
        let content = &l["message"]["content"];
        let blocks = content.as_array().into_iter().flatten().filter(|b| b["type"] == "text").filter_map(|b| b["text"].as_str());
        let words: Vec<&str> = content.as_str().into_iter().chain(blocks).filter(|t| !t.trim().is_empty()).collect();
        if words.is_empty() {
            continue;
        }
        let text = words.join("\n\n");
        size += text.len();
        // the newest message is told however long it is: without any words there is no talk to go on with
        if size > MOST && !all.is_empty() {
            break;
        }
        all.push(Message { id: String::new(), role, model: None, at: l["at"].as_u64(), parts: vec![Part::Text(text)] });
    }
    all.reverse();
    all
}

/// The model of the session's last answer, read from the end of its file. Blocking.
pub fn last_model(file: &Path) -> Option<String> {
    // a line may be megabytes long (pictures): a few first, more only when none of them says it
    [3, 15, 60].into_iter().find_map(|n| {
        let mut last = last_lines(file, n).into_iter().rev().filter_map(|l| serde_json::from_slice::<Value>(&l).ok());
        last.find_map(|l| l["message"]["model"].as_str().filter(|m| m.contains('/')).map(String::from))
    })
}

/// Writes one session's transcript. Every call adds one line; the file is readable by its owner only.
pub struct Writer {
    out: File,
    pub entry: Entry,
}

impl Writer {
    /// Open the session's transcript to add to it, or begin one. True: it is new.
    pub fn open(app: &App, engine: &str, cwd: &Path, session: &str) -> std::io::Result<(Self, bool)> {
        if !names_a_file(session) {
            return Err(std::io::Error::other("not a session id"));
        }
        let had = find(app, session);
        let entry = had.clone().unwrap_or_else(|| Entry {
            engine: engine.into(),
            session: session.into(),
            cwd: cwd.into(),
            at: now_ms(),
            file: home::transcript(app, cwd, session),
        });
        if had.is_none() {
            if let Some(d) = entry.file.parent() {
                std::fs::create_dir_all(d)?;
            }
            // a link to omp's own file, or a file we cannot read a header from: set it aside, never write into it
            if std::fs::symlink_metadata(&entry.file).is_ok() {
                std::fs::rename(&entry.file, entry.file.with_extension(format!("jsonl.old-{}", entry.at)))?;
            }
        }
        let mut o = std::fs::OpenOptions::new();
        o.append(true).create(true).read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        let mut out = o.open(&entry.file)?;
        // a crash in the middle of a line: close it, or the next line would be lost with it
        if out.metadata()?.len() > 0 {
            let mut last = [0u8; 1];
            out.seek(SeekFrom::End(-1))?;
            out.read_exact(&mut last)?;
            if last[0] != b'\n' {
                out.write_all(b"\n")?;
            }
        }
        let mut w = Self { out, entry };
        if had.is_none() {
            let e = w.entry.clone();
            w.line(&json!({ "type": "engine-session", "engine": e.engine, "session": e.session, "cwd": e.cwd, "at": e.at }))?;
            app.transcripts.known().insert(session.into(), e);
        }
        Ok((w, had.is_none()))
    }
    /// One line, whole or not at all.
    pub fn line(&mut self, v: &Value) -> std::io::Result<()> {
        let mut b = serde_json::to_vec(v)?;
        b.push(b'\n');
        self.out.write_all(&b)
    }
    pub fn user(&mut self, content: Value, at: u64) -> std::io::Result<()> {
        self.line(
            &json!({ "type": "user", "uuid": purr_engine::new_session_id(), "at": at, "message": { "role": "user", "content": content } }),
        )
    }
    pub fn assistant(&mut self, content: Value, model: Option<&str>, at: u64) -> std::io::Result<()> {
        let mut message = json!({ "role": "assistant", "content": content });
        if let Some(m) = model {
            message["model"] = json!(m);
        }
        self.line(&json!({ "type": "assistant", "uuid": purr_engine::new_session_id(), "at": at, "message": message }))
    }
    /// The turn failed: its reason, marked as no answer of the model's (`answered.ts` looks for the mark).
    pub fn failed(&mut self, why: &str) -> std::io::Result<()> {
        let message = json!({ "role": "assistant", "content": [{ "type": "text", "text": why }] });
        self.line(&json!({ "type": "assistant", "uuid": purr_engine::new_session_id(), "at": now_ms(), "isApiErrorMessage": true, "message": message }))
    }
    pub fn tag(&mut self, tag: &str) -> std::io::Result<()> {
        self.line(&json!({ "type": "tag", "tag": tag, "at": now_ms() }))
    }
}

/// One line per turn of every engine in the folder's `index.jsonl`, as the Bun server kept it.
pub fn note_turn(e: &Entry, model: Option<&str>, dest: &str) {
    let mut row = json!({ "at": now_ms(), "engine": e.engine, "session": e.session });
    if let Some(m) = model {
        row["model"] = json!(m);
    }
    (row["dest"], row["cwd"], row["file"]) = (json!(dest), json!(e.cwd), json!(e.file));
    if let Some(d) = e.file.parent() {
        let _ = crate::core::files::append_line(&d.join("index.jsonl"), &row);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const A: &str = "11111111-2222-3333-4444-555555555555";

    /// the words of every line that can be read
    fn texts(file: &Path) -> Vec<String> {
        let text = std::fs::read_to_string(file).unwrap();
        let lines = text.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok());
        lines.filter_map(|l| l["message"]["content"][0]["text"].as_str().map(String::from)).collect()
    }

    #[test]
    fn what_was_said_is_read_in_both_shapes_and_the_newest_is_never_dropped() {
        let (app, d) = App::for_test();
        let (mut w, _) = Writer::open(&app, "fake", d.path(), A).unwrap();
        // words as a string, as Claude Code writes what a person typed; and as blocks
        w.user(json!("typed as a string"), 1).unwrap();
        w.assistant(json!([{ "type": "text", "text": "answered in a block" }]), None, 2).unwrap();
        w.user(json!([{ "type": "tool_result", "tool_use_id": "t", "content": "no words" }]), 3).unwrap();
        w.failed("our own line").unwrap();
        let file = find(&app, A).unwrap().file;
        let words = |m: &Message| match &m.parts[..] {
            [Part::Text(t)] => t.clone(),
            other => panic!("{other:?}"),
        };
        assert_eq!(said(&file).iter().map(words).collect::<Vec<_>>(), ["typed as a string", "answered in a block"]);
        w.user(json!("x".repeat(500_000)), 4).unwrap();
        assert_eq!(said(&file).iter().map(|m| words(m).len()).collect::<Vec<_>>(), [500_000]);
    }

    #[test]
    fn a_transcript_is_found_again_and_grows() {
        let (app, d) = App::for_test();
        assert!(find(&app, A).is_none() && find(&app, "../../etc/passwd").is_none());
        let (mut w, new) = Writer::open(&app, "fake", d.path(), A).unwrap();
        assert!(new);
        w.user(json!([{ "type": "text", "text": "hello" }]), 5).unwrap();
        w.assistant(json!([{ "type": "text", "text": "hi" }]), Some("zai/glm-5.4"), 6).unwrap();
        let (_, new) = Writer::open(&app, "omp", d.path(), A).unwrap();
        assert!(!new, "one file per session, on the engine it began with");
        app.transcripts.known().clear();
        let e = find(&app, A).unwrap();
        assert_eq!((e.engine.as_str(), e.cwd.as_path()), ("fake", d.path()));
        assert_eq!(last_model(&e.file).as_deref(), Some("zai/glm-5.4"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&e.file).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }

    #[test]
    fn half_a_line_costs_only_itself() {
        let (app, d) = App::for_test();
        let (mut w, _) = Writer::open(&app, "fake", d.path(), A).unwrap();
        w.user(json!([{ "type": "text", "text": "one" }]), 1).unwrap();
        w.out.write_all(br#"{"type":"assistant","mess"#).unwrap();
        let file = w.entry.file.clone();
        drop(w);
        assert_eq!(texts(&file), ["one"]);
        let (mut w, new) = Writer::open(&app, "fake", d.path(), A).unwrap();
        assert!(!new);
        w.user(json!([{ "type": "text", "text": "two" }]), 2).unwrap();
        assert_eq!(texts(&file), ["one", "two"]);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_another_programs_file_is_never_written_into() {
        let (app, d) = App::for_test();
        let own = d.path().join("omp.jsonl");
        std::fs::write(&own, "{\"type\":\"session\"}\n").unwrap();
        let at = home::transcript(&app, d.path(), A);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&own, &at).unwrap();
        assert!(find(&app, A).is_none());
        Writer::open(&app, "omp", d.path(), A).unwrap().0.tag("x").unwrap();
        assert_eq!(std::fs::read_to_string(&own).unwrap(), "{\"type\":\"session\"}\n");
        assert_eq!(find(&app, A).unwrap().file, at);
    }

    #[test]
    fn the_end_of_a_file_without_the_rest() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("x");
        std::fs::write(&f, (0..50_000).map(|n| format!("line {n}\n")).collect::<String>()).unwrap();
        let l = last_lines(&f, 3);
        assert_eq!(l, [b"line 49997".to_vec(), b"line 49998".to_vec(), b"line 49999".to_vec()]);
        assert_eq!(last_lines(&f, 100_000).len(), 50_000);
        assert!(last_lines(&d.path().join("none"), 3).is_empty());
    }
}
