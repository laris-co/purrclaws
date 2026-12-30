//! omp's session files, read without a host: the sidebar asks for them all the time.
//!
//! `~/.omp/agent/sessions/<folder>/<time>_<id>.jsonl`: a slot with the title, a header (id, folder, time), then one entry
//! per line. Entries form a tree (`parentId`): a conversation that was rewound has branches, and the last entry says which
//! one counts.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use purr_engine::{Image, Kept, Message, Part, Role, is_session_id};
use serde_json::Value;

use crate::host::lock;

/// The title and the first prompt are in here.
const HEAD: u64 = 128 * 1024;
/// A longer session is read from its end.
const MOST: u64 = 64 << 20;

pub struct Store {
    sessions: PathBuf,
    seen: Mutex<Seen>,
}
/// Where the last word about a session's model is.
const TAIL: u64 = 1 << 20;
/// What is known of a file, as long as it has the same time and size.
type Seen = HashMap<PathBuf, (u64, u64, Option<Kept>)>;

fn ms(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}
fn when(v: &Value) -> Option<u64> {
    match v {
        Value::Number(n) => n.as_f64().map(|n| n as u64),
        Value::String(s) => chrono::DateTime::parse_from_rfc3339(s).ok().and_then(|t| u64::try_from(t.timestamp_millis()).ok()),
        _ => None,
    }
}
fn cut(s: &str, n: usize) -> String {
    s.trim().chars().take(n).collect()
}

/// The words of a message's content: a string, or the text blocks.
fn words(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().filter(|b| b["type"] == "text").filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join(" "),
        _ => String::new(),
    }
}

impl Store {
    pub fn new(sessions: PathBuf) -> Self {
        Self { sessions, seen: Mutex::default() }
    }

    fn files(&self) -> Vec<PathBuf> {
        let dirs = std::fs::read_dir(&self.sessions).into_iter().flatten().flatten().map(|d| d.path());
        dirs.flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten().map(|f| f.path()))
            .filter(|f| f.extension().is_some_and(|e| e == "jsonl"))
            .collect()
    }

    /// The sessions of one folder, or all, newest first.
    pub fn list(&self, dir: Option<&Path>, limit: usize) -> Vec<Kept> {
        // omp writes down the real place of a folder; people also come to it over a link
        let real = dir.and_then(|d| d.canonicalize().ok());
        let mut seen = lock(&self.seen);
        let mut old = std::mem::take(&mut *seen);
        let mut all = Vec::new();
        for f in self.files() {
            let Ok(m) = f.metadata() else { continue };
            let (at, size) = (m.modified().map(ms).unwrap_or(0), m.len());
            let kept = match old.remove(&f) {
                Some((a, s, k)) if (a, s) == (at, size) => k,
                _ => about(&f, at),
            };
            if let Some(k) = &kept
                && dir.is_none_or(|d| k.cwd == d || Some(&k.cwd) == real.as_ref())
            {
                all.push(k.clone());
            }
            seen.insert(f, (at, size, kept));
        }
        all.sort_by_key(|k| std::cmp::Reverse(k.modified_at));
        all.truncate(limit);
        all
    }

    pub fn find(&self, id: &str) -> Option<PathBuf> {
        if !is_session_id(id) {
            return None;
        }
        let end = format!("_{id}.jsonl");
        self.files().into_iter().find(|f| f.file_name().is_some_and(|n| n.to_string_lossy().ends_with(&end)))
    }

    /// When the file of a session was written last.
    pub fn changed_at(&self, id: &str) -> Option<u64> {
        std::fs::metadata(self.find(id)?).ok()?.modified().ok().map(ms)
    }

    /// The model a session ran on last, `provider/id`. The outer `None`: there is no such session.
    pub fn last_model(&self, id: &str) -> Option<Option<String>> {
        let tail = read(&self.find(id)?, TAIL).unwrap_or_default();
        Some(tail.iter().rev().find_map(|e| match e["type"].as_str()? {
            "model_change" if matches!(e["role"].as_str(), None | Some("default")) => e["model"].as_str().map(Into::into),
            "message" if e["message"]["role"] == "assistant" => {
                Some(format!("{}/{}", e["message"]["provider"].as_str()?, e["message"]["model"].as_str()?))
            }
            _ => None,
        }))
    }

    pub fn history(&self, id: &str) -> Option<Vec<Message>> {
        let entries = read(&self.find(id)?, MOST).ok()?;
        let pictures = self.sessions.parent().map(|p| p.join("blobs")).unwrap_or_default();
        Some(branch(&entries).into_iter().filter_map(|e| message(e, &pictures)).collect())
    }
}

/// What the list shows of a file, from its head. `None`: not a session.
fn about(file: &Path, modified_at: u64) -> Option<Kept> {
    let mut head = Vec::new();
    std::fs::File::open(file).ok()?.take(HEAD).read_to_end(&mut head).ok()?;
    let mut kept: Option<Kept> = None;
    let mut title = String::new();
    for line in String::from_utf8_lossy(&head).lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        match v["type"].as_str() {
            Some("title" | "title_change") => title = v["title"].as_str().unwrap_or_default().trim().into(),
            Some("session") => {
                let id = v["id"].as_str().filter(|i| is_session_id(i))?;
                kept = Some(Kept {
                    id: id.into(),
                    cwd: v["cwd"].as_str().unwrap_or_default().into(),
                    title: None,
                    first_prompt: String::new(),
                    created_at: when(&v["timestamp"]).unwrap_or(modified_at),
                    modified_at,
                });
            }
            Some("message") if v["message"]["role"] == "user" => {
                if let Some(k) = &mut kept {
                    k.first_prompt = cut(&words(&v["message"]["content"]), 200);
                }
                break;
            }
            _ => {}
        }
    }
    let mut k = kept?;
    k.title = Some(title).filter(|t| !t.is_empty());
    Some(k)
}

/// The entries in the last `most` bytes of a file.
fn read(file: &Path, most: u64) -> std::io::Result<Vec<Value>> {
    let mut f = std::fs::File::open(file)?;
    let size = f.metadata()?.len();
    let from = size.saturating_sub(most);
    f.seek(SeekFrom::Start(from))?;
    let mut b = Vec::with_capacity((size - from) as usize);
    f.take(most).read_to_end(&mut b)?;
    let text = String::from_utf8_lossy(&b);
    // read from the middle: the first line is only the rest of one
    Ok(text.lines().skip(usize::from(from > 0)).filter_map(|l| serde_json::from_str(l).ok()).collect())
}

/// The entries of the conversation as it stands: from the one the file ends with, back over its parents. Files of an old
/// omp have no parents: then every entry counts.
fn branch(all: &[Value]) -> Vec<&Value> {
    let entries: Vec<&Value> = all.iter().filter(|e| !matches!(e["type"].as_str(), Some("title" | "session") | None)).collect();
    let by_id: HashMap<&str, &Value> = entries.iter().filter_map(|e| Some((e["id"].as_str()?, *e))).collect();
    if by_id.len() < entries.len() || entries.iter().all(|e| e["parentId"].is_null()) {
        return entries;
    }
    // an entry written beside the conversation names the one that was active (`activeLeafId`; null: nothing is)
    let itself = |e: &&&Value| e.get("activeLeafId").is_none_or(|l| l == &e["id"]);
    let last = entries.last().copied();
    let mut at = match last.and_then(|e| e.get("activeLeafId")) {
        None => last,
        Some(Value::String(id)) => by_id.get(id.as_str()).copied().or_else(|| entries.iter().rev().find(itself).copied()),
        Some(_) => None,
    };
    let mut path = Vec::new();
    while let Some(e) = at {
        path.push(e);
        if path.len() > entries.len() {
            break; // a circle: a broken file
        }
        at = e["parentId"].as_str().and_then(|p| by_id.get(p)).copied();
    }
    path.reverse();
    path
}

fn picture(b: &Value, pictures: &Path) -> Option<Image> {
    let data = b["data"].as_str()?;
    // big pictures lie beside the sessions, by their checksum
    let data = match data.strip_prefix("blob:sha256:") {
        None => data.to_string(),
        Some(hash) if hash.len() == 64 && hash.bytes().all(|c| c.is_ascii_hexdigit()) => {
            base64::engine::general_purpose::STANDARD.encode(std::fs::read(pictures.join(hash)).ok()?)
        }
        Some(_) => return None,
    };
    Some(Image { media_type: b["mimeType"].as_str().unwrap_or("image/png").into(), data })
}

fn text_and_pictures(content: &Value, pictures: &Path) -> Vec<Part> {
    match content {
        Value::String(s) if !s.is_empty() => vec![Part::Text(s.clone())],
        Value::Array(a) => a
            .iter()
            .filter_map(|b| match b["type"].as_str()? {
                "text" => b["text"].as_str().filter(|t| !t.is_empty()).map(|t| Part::Text(t.into())),
                "image" => picture(b, pictures).map(Part::Image),
                _ => None,
            })
            .collect(),
        _ => vec![],
    }
}

fn result(id: &str, ok: bool, content: &Value, pictures: &Path) -> Part {
    let (mut output, mut images) = (Vec::new(), Vec::new());
    for p in text_and_pictures(content, pictures) {
        match p {
            Part::Text(t) => output.push(t),
            Part::Image(i) => images.push(i),
            _ => {}
        }
    }
    Part::ToolResult { id: id.into(), ok, output: output.join("\n"), images }
}

/// One entry as the page draws it. What omp only tells the model (summaries, reminders, files it read for an @name) is
/// not part of the conversation people had, and is left out.
fn message(e: &Value, pictures: &Path) -> Option<Message> {
    let id = e["id"].as_str().unwrap_or_default().to_string();
    let m = &e["message"];
    let at = when(&m["timestamp"]).or_else(|| when(&e["timestamp"]));
    let make = |role, model, parts: Vec<Part>| (!parts.is_empty()).then_some(Message { id: id.clone(), role, model, at, parts });
    match e["type"].as_str()? {
        "custom_message" if e["display"] == true => make(Role::User, None, text_and_pictures(&e["content"], pictures)),
        "message" => match m["role"].as_str()? {
            "user" => make(Role::User, None, text_and_pictures(&m["content"], pictures)),
            "assistant" => {
                let parts = m["content"].as_array().into_iter().flatten().filter_map(|b| match b["type"].as_str()? {
                    "text" => b["text"].as_str().filter(|t| !t.is_empty()).map(|t| Part::Text(t.into())),
                    "thinking" => b["thinking"].as_str().filter(|t| !t.is_empty()).map(|t| Part::Thinking(t.into())),
                    "toolCall" => Some(Part::ToolUse {
                        id: b["id"].as_str().unwrap_or_default().into(),
                        name: b["name"].as_str().unwrap_or_default().into(),
                        input: b["arguments"].clone(),
                    }),
                    "image" => picture(b, pictures).map(Part::Image),
                    _ => None,
                });
                let mut parts: Vec<Part> = parts.collect();
                if let (true, Some(why)) = (parts.is_empty(), m["errorMessage"].as_str()) {
                    parts.push(Part::Text(why.into()));
                }
                let model = m["model"].as_str().map(|n| m["provider"].as_str().map_or(n.to_string(), |p| format!("{p}/{n}")));
                make(Role::Assistant, model, parts)
            }
            "toolResult" => {
                let call = m["toolCallId"].as_str().unwrap_or_default();
                make(Role::User, None, vec![result(call, m["isError"] != true, &m["content"], pictures)])
            }
            // `!command` and `$code` typed in a terminal: a call and its result
            kind @ ("bashExecution" | "pythonExecution") => {
                let (name, key, text) =
                    if kind == "bashExecution" { ("bash", "command", &m["command"]) } else { ("python", "code", &m["code"]) };
                let ok = m["cancelled"] != true && m["exitCode"].as_i64().unwrap_or(0) == 0;
                make(
                    Role::User,
                    None,
                    vec![
                        Part::ToolUse { id: id.clone(), name: name.into(), input: serde_json::json!({ key: text }) },
                        result(&id, ok, &m["output"], pictures),
                    ],
                )
            }
            "custom" | "hookMessage" if m["display"] == true => make(Role::User, None, text_and_pictures(&m["content"], pictures)),
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ID: &str = "01a2c6c5-0c36-75e6-8a23-bd784679825f";

    fn store(lines: &[Value]) -> (tempfile::TempDir, Store) {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("sessions/-a");
        std::fs::create_dir_all(&dir).unwrap();
        let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
        std::fs::write(dir.join(format!("2026-12-30T11-45-33-354Z_{ID}.jsonl")), text).unwrap();
        let s = Store::new(d.path().join("sessions"));
        (d, s)
    }
    fn head() -> Vec<Value> {
        vec![
            json!({ "type": "title", "v": 1, "title": " Counting ", "updatedAt": "", "pad": "   " }),
            json!({ "type": "session", "version": 3, "id": ID, "timestamp": "2026-12-30T11:45:33.354Z", "cwd": "/home/ann/a" }),
        ]
    }
    fn msg(id: &str, parent: Option<&str>, m: Value) -> Value {
        json!({ "type": "message", "id": id, "parentId": parent, "timestamp": "2026-12-30T11:45:34.000Z", "message": m })
    }

    #[test]
    fn the_list_has_title_folder_and_first_prompt() {
        let mut l = head();
        l.push(msg("a", None, json!({ "role": "user", "content": [{ "type": "text", "text": " count to three " }] })));
        let (d, s) = store(&l);
        let all = s.list(None, 10);
        assert_eq!((all[0].id.as_str(), all[0].title.as_deref(), all[0].first_prompt.as_str()), (ID, Some("Counting"), "count to three"));
        assert_eq!(all[0].created_at, 1_798_631_133_354);
        assert_eq!(s.list(Some(Path::new("/home/ann/a")), 10).len(), 1);
        assert_eq!((s.changed_at(ID), s.changed_at("x")), (Some(all[0].modified_at), None));
        assert!(s.list(Some(Path::new("/home/ann")), 10).is_empty() && s.list(None, 0).is_empty());
        std::fs::write(d.path().join("sessions/-a/other.jsonl"), "not json\n").unwrap();
        assert_eq!(s.list(None, 10).len(), 1, "a file that is no session is not listed");
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_reached_over_a_link_has_its_sessions() {
        let home = tempfile::tempdir().unwrap();
        let real = home.path().canonicalize().unwrap().join("real");
        std::fs::create_dir(&real).unwrap();
        let link = home.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let (_d, s) = store(&[json!({ "type": "session", "id": ID, "cwd": real })]);
        assert_eq!((s.list(Some(&real), 10).len(), s.list(Some(&link), 10).len(), s.list(Some(home.path()), 10).len()), (1, 1, 0));
    }

    #[test]
    fn every_kind_of_message() {
        let (d, s) = {
            let mut l = head();
            let hash = "ab".repeat(32);
            l.extend([
                msg("a", None, json!({ "role": "user", "timestamp": 5, "content": [{ "type": "text", "text": "look" }, { "type": "image", "mimeType": "image/png", "data": format!("blob:sha256:{hash}") }] })),
                msg("b", Some("a"), json!({ "role": "assistant", "provider": "zai", "model": "glm-5.4", "content": [{ "type": "thinking", "thinking": "hm" }, { "type": "text", "text": "I run it" }, { "type": "toolCall", "id": "c1", "name": "bash", "arguments": { "command": "ls" } }] })),
                msg("c", Some("b"), json!({ "role": "toolResult", "toolCallId": "c1", "isError": true, "content": [{ "type": "text", "text": "no" }, { "type": "image", "mimeType": "image/png", "data": "AAAA" }] })),
                msg("d", Some("c"), json!({ "role": "bashExecution", "command": "pwd", "output": "/a", "exitCode": 0, "cancelled": false })),
                msg("e", Some("d"), json!({ "role": "compactionSummary", "summary": "…" })),
                json!({ "type": "custom_message", "id": "f", "parentId": "e", "customType": "x", "display": false, "content": "hidden" }),
                msg("g", Some("f"), json!({ "role": "assistant", "content": [], "stopReason": "error", "errorMessage": "429" })),
            ]);
            let (d, s) = store(&l);
            std::fs::create_dir_all(d.path().join("blobs")).unwrap();
            std::fs::write(d.path().join("blobs").join(hash), [1, 2, 3]).unwrap();
            (d, s)
        };
        let h = s.history(ID).unwrap();
        assert_eq!(h.len(), 5);
        assert_eq!((h[0].at, h[0].role), (Some(5), Role::User));
        assert_eq!(h[0].parts[1], Part::Image(Image { media_type: "image/png".into(), data: "AQID".into() }));
        assert_eq!(h[1].model.as_deref(), Some("zai/glm-5.4"));
        assert_eq!(h[1].parts[0], Part::Thinking("hm".into()));
        assert_eq!(h[1].parts[2], Part::ToolUse { id: "c1".into(), name: "bash".into(), input: json!({ "command": "ls" }) });
        assert!(matches!(&h[2].parts[0], Part::ToolResult { ok: false, output, images, .. } if output == "no" && images.len() == 1));
        assert!(matches!(&h[3].parts[1], Part::ToolResult { ok: true, output, .. } if output == "/a"));
        assert_eq!(h[4].parts, vec![Part::Text("429".into())]);
        assert!(s.history("../../../etc/passwd").is_none() && s.history("00000000-0000-4000-8000-000000000000").is_none());
        drop(d);
    }

    #[test]
    fn a_rewound_conversation_shows_the_branch_that_counts() {
        let u = |t: &str| json!({ "role": "user", "content": t });
        let mut l = head();
        l.extend([msg("a", None, u("one")), msg("b", Some("a"), u("two")), msg("c", Some("a"), u("instead"))]);
        let text = |s: &Store| {
            s.history(ID)
                .unwrap()
                .iter()
                .map(|m| if let Part::Text(t) = &m.parts[0] { t.clone() } else { "?".into() })
                .collect::<Vec<_>>()
                .join(",")
        };
        assert_eq!(text(&store(&l).1), "one,instead");
        // written beside the conversation: the one before stays active
        let mut late = msg("d", Some("b"), u("late"));
        late["activeLeafId"] = json!("c");
        l.push(late);
        assert_eq!(text(&store(&l).1), "one,instead");
        // an old file without parents
        let mut old = head();
        old.extend([json!({ "type": "message", "message": u("one") }), json!({ "type": "message", "message": u("two") })]);
        assert_eq!(text(&store(&old).1), "one,two");
    }
}
