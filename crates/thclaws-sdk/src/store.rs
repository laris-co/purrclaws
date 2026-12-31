//! Sessions, in thClaws' own files: `<folder>/.thclaws/state/sessions/<id>.jsonl`, one line per event. `thclaws --resume
//! <id>` in that folder goes on with the same talk. Our ids are UUIDs; a session a terminal started has another kind of
//! id (`sess-…`), which the page cannot carry, so those are not listed.

use std::collections::{BTreeSet, HashMap};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use purr_engine::{EngineError, Image, Kept, Message, Part, Result, Role, is_session_id, new_session_id};
use serde_json::{Value, json};
use thclaws_core::session::Session;
use thclaws_core::types::{self, ContentBlock, ImageSource, ToolResultBlock, ToolResultContent};

use crate::lock;
use crate::walls::{self, Reach};

const DIR: &str = ".thclaws/state/sessions";
/// Rows remembered at most.
const ROWS: usize = 20_000;

/// The folders that have sessions, and the files in them.
#[derive(Clone, Default)]
pub struct Store {
    file: Option<PathBuf>,
    folders: Arc<Mutex<Option<BTreeSet<PathBuf>>>>,
    /// what a list said of a file, while its time and size are the same: a server lists thousands of them again and again
    read: Arc<Mutex<HashMap<PathBuf, (u64, Kept)>>>,
}

fn failed(e: impl std::fmt::Display) -> EngineError {
    EngineError::Failed(e.to_string())
}

/// `rel` below `cwd`, made when it is not there. A link on the way is refused: a folder that came with somebody's repo
/// could lead what is written here to another place.
pub fn own_dir(cwd: &Path, rel: &str) -> Result<PathBuf> {
    let mut dir = cwd.to_path_buf();
    for part in rel.split('/') {
        dir.push(part);
        match std::fs::create_dir(&dir) {
            Ok(()) => {}
            // it was there, or another turn of this folder made it just now
            Err(_) if std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                return Err(EngineError::Failed(format!("{} is not a real folder: thClaws keeps its sessions there", dir.display())));
            }
            Err(e) => return Err(EngineError::Failed(format!("cannot make {}: {e}", dir.display()))),
        }
    }
    // never committed with the repo, as thClaws does it itself
    let ignore = cwd.join(".thclaws/state/.gitignore");
    if std::fs::symlink_metadata(&ignore).is_err() {
        let _ = std::fs::write(&ignore, "*\n");
    }
    Ok(dir)
}

const LONG: &str = ".thclaws/state/tool-output";

/// A tool's answer that is too long for the model goes into a file here: its path.
pub fn keep_output(cwd: &Path, text: &str) -> std::result::Result<String, String> {
    walls::run(&Reach::writing(cwd), || {
        let file = own_dir(cwd, LONG).map_err(|e| e.to_string())?.join(format!("tool-{}.txt", uuid::Uuid::new_v4().simple()));
        // new: nothing that lies there is written over, and no link is followed
        let mut to = std::fs::OpenOptions::new().write(true).create_new(true).open(&file).map_err(|e| e.to_string())?;
        to.write_all(thclaws_core::cloudgate::for_file(text).as_bytes()).map_err(|e| e.to_string())?;
        Ok(file.display().to_string())
    })?
}

/// Nobody clears that folder in a program like ours: the newest 20 files stay, as in thClaws' own.
pub fn tidy(cwd: &Path) -> Result<()> {
    let clear = || {
        if std::fs::symlink_metadata(cwd.join(LONG)).is_ok() {
            // refuses a link: this would delete somewhere else
            own_dir(cwd, LONG)?;
            thclaws_core::agent::prune_tool_output_dir(&cwd.join(".thclaws"));
        }
        Ok(())
    };
    walls::run(&Reach::writing(cwd), clear).map_err(failed)?
}

/// The folder of the sessions, unless a link on the way leads it out of `cwd`.
fn sessions_in(cwd: &Path) -> Option<PathBuf> {
    let dir = cwd.join(DIR);
    dir.canonicalize().ok()?.starts_with(cwd.canonicalize().ok()?).then_some(dir)
}

/// The session file, when it is a file of its own (no link).
fn file_in(cwd: &Path, id: &str) -> Option<PathBuf> {
    let f = sessions_in(cwd)?.join(format!("{id}.jsonl"));
    std::fs::symlink_metadata(&f).ok().filter(|m| m.is_file()).map(|_| f)
}

fn ms(t: std::io::Result<SystemTime>) -> u64 {
    t.ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// A session a turn writes.
pub struct Open {
    pub session: Session,
    pub path: PathBuf,
    /// the folder it lies in. A command of the turn may put a link in place of the file, or of a folder above it, at any
    /// time: what is written is written behind the walls of this folder
    pub home: PathBuf,
}

impl Store {
    pub fn at(file: PathBuf) -> Self {
        Self { file: Some(file), ..Self::default() }
    }

    fn folders(&self) -> Vec<PathBuf> {
        let mut known = lock(&self.folders);
        let set = known.get_or_insert_with(|| {
            let text = self.file.as_ref().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
            text.lines().filter(|l| !l.is_empty()).map(PathBuf::from).collect()
        });
        set.iter().cloned().collect()
    }

    fn remember(&self, cwd: &Path) {
        if self.folders().iter().any(|f| f == cwd) {
            return;
        }
        if let Some(set) = lock(&self.folders).as_mut() {
            set.insert(cwd.into());
        }
        // one line, added at the end; without the file the folder is known until the program ends
        if let Some(f) = &self.file {
            let _ = f.parent().map(std::fs::create_dir_all);
            let _ = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(f)
                .and_then(|mut o| o.write_all(format!("{}\n", cwd.display()).as_bytes()));
        }
    }

    pub fn find(&self, id: &str) -> Option<PathBuf> {
        if !is_session_id(id) {
            return None;
        }
        self.folders().iter().find_map(|d| file_in(d, id))
    }

    /// A new session in `cwd`. Its file is written with the first message.
    pub fn create(&self, cwd: &Path, id: &str, model: &str) -> Result<Open> {
        let dir = walls::run(&Reach::writing(cwd), || own_dir(cwd, DIR)).map_err(failed)??;
        let path = dir.join(format!("{id}.jsonl"));
        self.remember(cwd);
        let now = now_secs();
        // field by field and not `Session::new`: that one gives an id of its own and writes it into a slot of the process
        let session = Session {
            id: id.into(),
            created_at: now,
            updated_at: now,
            model: model.into(),
            cwd: cwd.to_string_lossy().into_owned(),
            messages: vec![],
            title: None,
            last_saved_count: 0,
            plan: None,
            goal: None,
            provider_session_id: None,
            shell: None,
            turn_usage: vec![],
        };
        Ok(Open { session, path, home: cwd.into() })
    }

    /// A session thClaws has no file of, begun with what was said in it so far. Who speaks takes turns in there, the person
    /// first: a model refuses anything else.
    pub fn retell(&self, cwd: &Path, id: &str, model: &str, before: &[Message]) -> Result<Open> {
        let mut said: Vec<types::Message> = Vec::new();
        for m in before {
            let words: Vec<&str> = m.parts.iter().filter_map(|p| if let Part::Text(t) = p { Some(t.trim()) } else { None }).collect();
            let words = words.join("\n\n");
            let role = if m.role == Role::User { types::Role::User } else { types::Role::Assistant };
            if words.is_empty() || said.is_empty() && role != types::Role::User {
                continue;
            }
            match said.last_mut().filter(|l| l.role == role) {
                Some(l) => l.content.push(ContentBlock::text(words)),
                None => said.push(types::Message { role, content: vec![ContentBlock::text(words)] }),
            }
        }
        let mut open = self.create(cwd, id, model)?;
        open.save(said).map_err(failed)?;
        Ok(open)
    }

    /// The session `id`, to go on with in `cwd`. Its file stays where it is. A fenced turn finds only what is in its own
    /// folder.
    pub fn open(&self, cwd: &Path, id: &str, fenced: bool) -> Result<Open> {
        let here = if is_session_id(id) { file_in(cwd, id) } else { None };
        let path = here.or_else(|| if fenced { None } else { self.find(id) }).ok_or_else(|| EngineError::NoSession(id.into()))?;
        self.remember(cwd);
        let home = home_of(&path).ok_or_else(|| EngineError::NoSession(id.into()))?;
        let mut session = walls::run(&Reach::reading(&home), || Session::load_from(&path)).map_err(failed)?.map_err(failed)?;
        session.id = id.into();
        let mut open = Open { session, path, home };
        open.recover().map_err(failed)?;
        Ok(open)
    }

    /// A new session with nothing said yet, on the disk: `thclaws --resume <id>` in `cwd` begins it. Without the file thClaws
    /// would start another one, with an id of its own.
    pub fn begin(&self, cwd: &Path, id: &str, model: &str) -> Result<()> {
        if !is_session_id(id) {
            return Err(failed(format!("not a session id: {id}")));
        }
        let o = self.create(cwd, id, model)?;
        o.session.write_header_if_missing(&o.path).map_err(failed)
    }

    /// When the file of a session was written last.
    pub fn changed_at(&self, id: &str) -> Option<u64> {
        let m = std::fs::metadata(self.find(id)?).ok()?;
        Some(ms(m.modified()))
    }

    pub fn list(&self, dir: Option<&Path>, limit: usize) -> Vec<Kept> {
        let dirs = match dir {
            Some(d) => vec![d.canonicalize().unwrap_or_else(|_| d.into())],
            None => self.folders(),
        };
        let mut found: Vec<(u64, PathBuf, String, PathBuf, u64)> = Vec::new();
        for d in dirs {
            let before = found.len();
            for e in sessions_in(&d).and_then(|s| std::fs::read_dir(s).ok()).into_iter().flatten().flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                let Some(id) = name.strip_suffix(".jsonl").filter(|i| is_session_id(i)) else { continue };
                let Ok(m) = e.metadata() else { continue };
                if m.is_file() {
                    found.push((ms(m.modified()), e.path(), id.to_string(), d.clone(), m.len()));
                }
            }
            // what a list shows can be opened by its id alone, also in a folder no turn of this server ran in
            if found.len() > before {
                self.remember(&d);
            }
        }
        found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.2.cmp(&b.2)));
        found.truncate(limit);
        let known =
            |path: &Path, at, len| lock(&self.read).get(path).filter(|(l, k)| *l == len && k.modified_at == at).map(|(_, k)| k.clone());
        let row = |(at, path, id, cwd, len): (u64, PathBuf, String, PathBuf, u64)| {
            known(&path, at, len).or_else(|| {
                let kept = summary(&path, id, cwd, at)?;
                let mut read = lock(&self.read);
                if read.len() >= ROWS {
                    read.clear();
                }
                read.insert(path, (len, kept.clone()));
                Some(kept)
            })
        };
        found.into_iter().filter_map(row).collect()
    }

    pub fn history(&self, id: &str) -> Option<Vec<Message>> {
        let file = std::fs::File::open(self.find(id)?).ok()?;
        let lines = BufReader::new(file).lines().map_while(std::io::Result::ok);
        Some(lines.enumerate().filter_map(|(n, l)| message(id, n, &l)).collect())
    }

    /// The same talk under a new id.
    pub fn fork(&self, id: &str) -> Result<String> {
        let from = self.find(id).ok_or_else(|| EngineError::NoSession(id.into()))?;
        let new = new_session_id();
        self.copy(&from, &new)?;
        Ok(new)
    }

    /// A talk that a `thclaws` program began in `cwd` under an id of its own (`sess-…`), from now on also under `id`. False:
    /// `id` is there already, or that talk is not.
    pub fn adopt(&self, cwd: &Path, theirs: &str, id: &str) -> Result<bool> {
        let plain = theirs.starts_with("sess-") && theirs.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
        let Some(from) = file_in(cwd, theirs).filter(|_| plain && is_session_id(id) && file_in(cwd, id).is_none()) else {
            return Ok(false);
        };
        self.copy(&from, id)?;
        self.remember(cwd);
        Ok(true)
    }

    /// A session's file beside itself as `new`: every line as it is, but the id in the first.
    fn copy(&self, from: &Path, new: &str) -> Result<()> {
        let to = from.with_file_name(format!("{new}.jsonl"));
        let part = to.with_extension("part");
        // left by a program that was killed in the middle of this copy: it would stand in the way for ever
        let _ = std::fs::remove_file(&part);
        let copy = || -> std::io::Result<()> {
            let mut out = std::io::BufWriter::new(std::fs::OpenOptions::new().write(true).create_new(true).open(&part)?);
            for line in BufReader::new(std::fs::File::open(from)?).lines() {
                let line = line?;
                match serde_json::from_str::<Value>(&line) {
                    Ok(mut v) if v["type"] == "header" => {
                        v["id"] = new.into();
                        writeln!(out, "{v}")?;
                    }
                    _ => writeln!(out, "{line}")?,
                }
            }
            out.flush()?;
            std::fs::rename(&part, &to)
        };
        copy().map_err(|e| {
            let _ = std::fs::remove_file(&part);
            EngineError::Failed(format!("the session could not be copied: {e}"))
        })
    }
}

/// The folder a session file belongs to, without links in it: `<folder>/.thclaws/state/sessions/<id>.jsonl`.
fn home_of(file: &Path) -> Option<PathBuf> {
    file.ancestors().nth(4)?.canonicalize().ok()
}

impl Open {
    /// One change of the file, which has to be a file: on a Mac this look is all that keeps a link away.
    fn write(&mut self, change: impl FnOnce(&mut Session, &Path) -> thclaws_core::Result<()> + Send) -> Result<()> {
        let (session, path) = (&mut self.session, &self.path);
        walls::run(&Reach::writing(&self.home), || {
            let plain = std::fs::symlink_metadata(path).map_or(true, |m| m.is_file());
            let here = path.parent().and_then(|p| p.canonicalize().ok()).is_none_or(|p| p.starts_with(&self.home));
            if !plain || !here {
                return Err(EngineError::Failed(format!("{} leads somewhere else now", path.display())));
            }
            change(session, path).map_err(failed)
        })
        .map_err(failed)?
    }

    /// Write what is new. A last message whose pictures the model has not seen yet waits: thClaws takes pictures out of
    /// the history once they were seen, and they are megabytes.
    pub fn save(&mut self, mut messages: Vec<types::Message>) -> Result<()> {
        if messages.last().is_some_and(has_pictures) {
            messages.pop();
        }
        self.session.sync(messages);
        self.write(|s, path| s.append_to(path))?;
        // the file has it all now
        let _ = std::fs::remove_file(self.step_file());
        Ok(())
    }

    /// Beside the session: what the running step has and the file has not. The file only grows, and a message that is
    /// half said cannot be written into it twice.
    fn step_file(&self) -> PathBuf {
        self.path.with_extension("step")
    }

    /// `messages`: the whole talk as it is right now. Only what comes after the saved ones is written.
    pub fn save_step(&self, mut messages: Vec<types::Message>) -> Result<()> {
        let after = self.session.messages.len();
        if messages.len() <= after {
            return Ok(());
        }
        let mut new = messages.split_off(after);
        // pictures are megabytes: their words are enough
        for b in new.iter_mut().flat_map(|m| &mut m.content) {
            if let ContentBlock::ToolResult { content, .. } = b {
                *content = ToolResultContent::Text(content.to_text());
            }
        }
        let text = serde_json::to_vec(&json!({ "after": after, "messages": new })).map_err(failed)?;
        let file = self.step_file();
        let part = file.with_extension("step-part");
        walls::run(&Reach::writing(&self.home), || {
            let here = file.parent().and_then(|p| p.canonicalize().ok()).is_some_and(|p| p.starts_with(&self.home));
            if !here {
                return Err(failed(format!("{} leads somewhere else now", file.display())));
            }
            // new, so no link is followed
            let _ = std::fs::remove_file(&part);
            let mut to = std::fs::OpenOptions::new().write(true).create_new(true).open(&part).map_err(failed)?;
            to.write_all(&text).map_err(failed)?;
            std::fs::rename(&part, &file).map_err(failed)
        })
        .map_err(failed)?
    }

    /// A server that was killed in the middle of a step left it beside the session: it goes into the session, if that
    /// has not moved on since (a terminal may have gone on with it).
    fn recover(&mut self) -> Result<()> {
        let file = self.step_file();
        if !std::fs::symlink_metadata(&file).is_ok_and(|m| m.is_file()) {
            return Ok(());
        }
        let text = walls::run(&Reach::reading(&self.home), || std::fs::read(&file)).map_err(failed)?.map_err(failed)?;
        let mut step: Value = serde_json::from_slice(&text).unwrap_or_default();
        let fits = step["after"].as_u64() == Some(self.session.messages.len() as u64);
        match serde_json::from_value::<Vec<types::Message>>(step["messages"].take()) {
            Ok(new) if fits => {
                let mut all = self.session.messages.clone();
                all.extend(new);
                self.save(all)
            }
            _ => {
                let _ = std::fs::remove_file(&file);
                Ok(())
            }
        }
    }

    /// The model of this turn, when the session had another one.
    pub fn set_model(&mut self, model: &str) -> Result<()> {
        if self.session.messages.is_empty() {
            self.session.model = model.into();
            return Ok(());
        }
        self.write(|s, path| s.record_model_to(path, model))
    }

    /// thClaws' rule for long talks: over 80 % of what the model can hold, the oldest messages go until half is free. They
    /// stay in the file (and on the page); the model does not get them any more. The number of messages that went.
    pub fn compact(&mut self, budget: usize) -> Result<usize> {
        let all = &self.session.messages;
        if thclaws_core::compaction::estimate_messages_tokens(all) <= budget / 5 * 4 {
            return Ok(0);
        }
        let short = thclaws_core::compaction::compact(all, budget / 2);
        let gone = all.len().saturating_sub(short.len());
        if gone > 0 {
            self.write(|s, path| s.append_compaction_to(path, &short))?;
        }
        Ok(gone)
    }
}

pub fn has_pictures(m: &types::Message) -> bool {
    m.content.iter().any(|b| {
        matches!(b, ContentBlock::ToolResult { content: ToolResultContent::Blocks(b), .. }
            if b.iter().any(|b| matches!(b, ToolResultBlock::Image { .. })))
    })
}

/// What a list shows of a session: read line by line, and only the lines that matter are parsed. `None`: nothing was said in
/// it (a terminal that was opened and closed again leaves such a file).
fn summary(path: &Path, id: String, cwd: PathBuf, modified_at: u64) -> Option<Kept> {
    let (mut created_at, mut title, mut first, mut said) = (0, None, None, false);
    for line in BufReader::new(std::fs::File::open(path).ok()?).split(b'\n').map_while(std::io::Result::ok) {
        let starts = |s: &str| line.starts_with(s.as_bytes());
        let wanted = starts(r#"{"type":"header""#) || starts(r#"{"type":"rename""#) || (first.is_none() && starts(r#"{"type":"user""#));
        if !wanted {
            continue;
        }
        let Ok(v) = serde_json::from_slice::<Value>(&line) else { continue };
        match v["type"].as_str() {
            Some("header") => created_at = v["created_at"].as_u64().unwrap_or(0) * 1000,
            Some("rename") => title = v["title"].as_str().map(str::trim).filter(|t| !t.is_empty()).map(str::to_string),
            _ => {
                said = true;
                first = v["content"].as_array().and_then(|c| c.iter().find_map(|b| b["text"].as_str())).map(str::to_string);
            }
        }
    }
    if !said {
        return None;
    }
    let created_at = if created_at == 0 { modified_at } else { created_at };
    Some(Kept { id, cwd, title, first_prompt: first.unwrap_or_default(), created_at, modified_at })
}

/// One line of the file as the page draws it; `None` for the lines that are not messages.
fn message(session: &str, n: usize, line: &str) -> Option<Message> {
    let mut v: Value = serde_json::from_str(line).ok()?;
    let role = match v["type"].as_str()? {
        "user" => Role::User,
        "assistant" => Role::Assistant,
        _ => return None,
    };
    let content: Vec<ContentBlock> = serde_json::from_value(v["content"].take()).ok()?;
    // ours, for the model only: nobody said it
    if role == Role::Assistant && matches!(&content[..], [ContentBlock::Text { text }] if text == crate::turn::STOPPED) {
        return None;
    }
    Some(Message {
        id: format!("{session}:{n}"),
        role,
        model: v["model"].as_str().map(str::to_string),
        at: v["timestamp"].as_u64().map(|s| s * 1000),
        parts: content.into_iter().map(part).collect(),
    })
}

fn image(s: ImageSource) -> Image {
    let ImageSource::Base64 { media_type, data } = s;
    Image { media_type, data }
}

/// A tool's result as text and pictures.
pub fn split(content: ToolResultContent) -> (String, Vec<Image>) {
    let text = content.to_text();
    let images = match content {
        ToolResultContent::Text(_) => vec![],
        ToolResultContent::Blocks(b) => b
            .into_iter()
            .filter_map(|b| match b {
                ToolResultBlock::Image { source } => Some(image(source)),
                ToolResultBlock::Text { .. } => None,
            })
            .collect(),
    };
    (text, images)
}

fn part(b: ContentBlock) -> Part {
    match b {
        ContentBlock::Text { text } => Part::Text(text),
        ContentBlock::Thinking { content, .. } => Part::Thinking(content),
        ContentBlock::ToolUse { id, name, input, .. } => Part::ToolUse { id, name, input },
        ContentBlock::ToolResult { tool_use_id, content, is_error } => {
            let (output, images) = split(content);
            Part::ToolResult { id: tool_use_id, ok: !is_error, output, images }
        }
        ContentBlock::Image { source } => Part::Image(image(source)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir() -> (tempfile::TempDir, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().canonicalize().unwrap();
        (d, p)
    }

    fn talk(store: &Store, cwd: &Path, first: &str) -> String {
        let id = new_session_id();
        let mut o = store.create(cwd, &id, "zai/glm-5.4").unwrap();
        o.save(vec![types::Message::user(first), types::Message::assistant("hello")]).unwrap();
        id
    }

    #[test]
    fn a_session_is_found_again_by_its_id_after_a_restart() {
        let (_d, root) = dir();
        let (a, b) = (root.join("a"), root.join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let s = Store::at(root.join("known/folders"));
        let one = talk(&s, &a, "first in a");
        let two = talk(&s, &b, "first in b");
        let again = Store::at(root.join("known/folders"));
        assert_eq!(again.history(&one).unwrap()[0].parts, vec![Part::Text("first in a".into())]);
        assert_eq!(again.list(None, 10).len(), 2);
        let only = again.list(Some(&b), 10);
        assert_eq!((only.len(), only[0].id.as_str(), only[0].first_prompt.as_str(), &only[0].cwd), (1, two.as_str(), "first in b", &b));
        assert!(only[0].created_at > 1_700_000_000_000 && only[0].modified_at > 1_700_000_000_000);
        assert_eq!(again.list(None, 1).len(), 1);
        assert!(again.history("../../etc/passwd").is_none());
        // thClaws' own store reads it too
        let t = thclaws_core::session::SessionStore::new(a.join(DIR)).load(&one).unwrap();
        assert_eq!((t.id.as_str(), t.messages.len()), (one.as_str(), 2));
    }

    #[test]
    fn a_session_begun_for_a_terminal() {
        let (_d, cwd) = dir();
        let s = Store::default();
        let id = new_session_id();
        s.begin(&cwd, &id, "zai/glm-5.4").unwrap();
        // thClaws finds it by its id, and goes on in that file with one header
        let own = thclaws_core::session::SessionStore::new(cwd.join(DIR));
        let mut t = own.load(&id).unwrap();
        assert_eq!((t.id.as_str(), t.messages.len()), (id.as_str(), 0));
        assert_eq!((s.list(None, 10).len(), s.history(&id).unwrap().len()), (0, 0), "nothing was said yet: not in the list");
        t.sync(vec![types::Message::user("hi"), types::Message::assistant("hello")]);
        own.save(&mut t).unwrap();
        let text = std::fs::read_to_string(cwd.join(DIR).join(format!("{id}.jsonl"))).unwrap();
        assert_eq!(text.matches(r#""type":"header""#).count(), 1);
        assert_eq!((s.list(None, 10)[0].id.as_str(), s.history(&id).unwrap().len()), (id.as_str(), 2));
        assert_eq!(s.changed_at(&id), Some(s.list(None, 10)[0].modified_at));
        assert!(s.changed_at(&new_session_id()).is_none() && s.begin(&cwd, "../x", "m").is_err());
    }

    #[test]
    fn a_list_is_read_once_and_still_right() {
        let (_d, cwd) = dir();
        let s = Store::default();
        let id = talk(&s, &cwd, "hi");
        let of = || s.list(None, 10).remove(0);
        assert_eq!((of().title, lock(&s.read).len()), (None, 1));
        let file = cwd.join(DIR).join(format!("{id}.jsonl"));
        let mut f = std::fs::OpenOptions::new().append(true).open(&file).unwrap();
        writeln!(f, r#"{{"type":"rename","title":"The door"}}"#).unwrap();
        assert_eq!(of().title.as_deref(), Some("The door"));
        std::fs::remove_file(&file).unwrap();
        assert!(s.list(None, 10).is_empty());
    }

    #[test]
    fn a_fork_goes_its_own_way() {
        let (_d, cwd) = dir();
        let s = Store::default();
        let id = talk(&s, &cwd, "hi");
        let new = s.fork(&id).unwrap();
        assert!(is_session_id(&new) && new != id);
        let mut o = s.open(&cwd, &new, false).unwrap();
        assert_eq!(o.session.id, new);
        let mut m = o.session.messages.clone();
        m.push(types::Message::user("only here"));
        o.save(m).unwrap();
        assert_eq!((s.history(&id).unwrap().len(), s.history(&new).unwrap().len()), (2, 3));
        assert_eq!(s.fork(&new_session_id()).unwrap_err().to_string().split(':').next(), Some("no such session"));
    }

    #[test]
    fn a_long_talk_gets_shorter_for_the_model_and_stays_whole_for_the_person() {
        let (_d, cwd) = dir();
        let s = Store::default();
        let id = new_session_id();
        let mut o = s.create(&cwd, &id, "m").unwrap();
        let many: Vec<_> = (0..40).map(|n| types::Message::user(format!("{n} {}", "word ".repeat(200)))).collect();
        o.save(many).unwrap();
        assert_eq!(o.compact(1_000_000).unwrap(), 0);
        let gone = o.compact(6000).unwrap();
        assert!(gone > 10, "{gone}");
        assert_eq!(s.open(&cwd, &id, false).unwrap().session.messages.len(), 40 - gone);
        assert_eq!(s.history(&id).unwrap().len(), 40);
    }

    #[cfg(unix)]
    #[test]
    fn links_are_refused() {
        let (_d, root) = dir();
        let (cwd, out) = (root.join("repo"), root.join("out"));
        std::fs::create_dir_all(&cwd).unwrap();
        std::fs::create_dir_all(&out).unwrap();
        std::os::unix::fs::symlink(&out, cwd.join(".thclaws")).unwrap();
        assert!(Store::default().create(&cwd, &new_session_id(), "m").is_err());
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 0);

        // nor is a session read through one
        let s = Store::default();
        let id = talk(&s, &out, "secret plans");
        let new = Store::default();
        assert!(matches!(new.open(&cwd, &id, true), Err(EngineError::NoSession(_))));
        assert!(new.list(Some(&cwd), 10).is_empty());
        // and long answers of tools are not kept, or cleared, behind one
        let kept = root.join("kept");
        std::fs::create_dir_all(cwd.join("x/.thclaws/state")).unwrap();
        std::fs::create_dir_all(&kept).unwrap();
        for n in 0..30 {
            std::fs::write(kept.join(format!("{n}.txt")), "mine").unwrap();
        }
        let link = cwd.join("x/.thclaws/state/tool-output");
        std::os::unix::fs::symlink(&kept, &link).unwrap();
        assert!(tidy(&cwd.join("x")).is_err());
        assert_eq!(std::fs::read_dir(&kept).unwrap().count(), 30);
        std::fs::remove_file(&link).unwrap();
        std::fs::rename(&kept, &link).unwrap();
        tidy(&cwd.join("x")).unwrap();
        assert_eq!(std::fs::read_dir(&link).unwrap().count(), 20);
    }

    #[test]
    fn what_a_list_shows_can_be_opened() {
        let (_d, cwd) = dir();
        let id = talk(&Store::default(), &cwd, "hi");
        let new = Store::default();
        assert!(new.history(&id).is_none(), "it cannot know the folder");
        assert_eq!(new.list(Some(&cwd), 10).len(), 1);
        assert_eq!(new.history(&id).unwrap().len(), 2);
    }

    #[test]
    fn a_fence_hides_the_sessions_of_other_folders() {
        let (_d, root) = dir();
        let (a, b) = (root.join("a"), root.join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let s = Store::default();
        let id = talk(&s, &a, "secret plans");
        assert!(s.open(&b, &id, false).is_ok());
        assert!(matches!(s.open(&b, &id, true), Err(EngineError::NoSession(_))));
    }
}
