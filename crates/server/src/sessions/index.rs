//! The session list, kept between calls: it is asked for all the time, with thousands of sessions.
//!
//! - **Ours**: the transcripts in `~/.purrbot/projects/<folder>/<session>.jsonl`. The first line names the engine
//!   (`{"type":"engine-session","engine":…,"session":…,"cwd":…,"at":…}`), then one line per user and assistant message,
//!   and a line for each name or tag it is given ([`super::names`]). A transcript only grows, so of one that was read
//!   before only what is new is read.
//! - **The engines' own** ([`purr_engine::Engine::sessions`]): talks started in a terminal. Ours win by id.
//!
//! [`list`] answers from memory at once and reads again behind the answer when that is old; one read at a time, shared by
//! everybody who waits for it. [`super::watch`] says which transcripts were written ([`touch`]), so a full read is only a
//! safety net then. What was read is saved (`sessions-list.json`): a new server answers at once, too.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use purr_engine::{Kept, is_session_id};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::watch;

use super::{cut, from_line, home, names};
use crate::App;
use crate::core::debug::now_ms;
use crate::core::den::DenPath;
use crate::core::files;

/// A list older than this is read again behind its answer…
const STALE: u64 = 30_000;
/// …and so much later while the watcher says what changes (what an engine keeps itself is not watched).
const STALE_WATCHED: u64 = 5 * 60_000;
/// Sessions asked of one engine, and how long it may take: a list never waits for an engine that hangs.
const KEPT_ROWS: usize = 3000;
pub(super) const ENGINE_TIME: Duration = Duration::from_secs(10);
/// How long "its folder is gone" is believed.
const GONE_FOR: Duration = Duration::from_secs(5);

/// One session, as GET /api/sessions lists it (who started it and `gone` are added when it is asked for).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub session_id: String,
    /// its title, else its first prompt
    pub summary: String,
    /// ms since epoch
    pub last_modified: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom_title: Option<String>,
    pub first_prompt: String,
    pub cwd: String,
    /// `purrbot:<workspace>:<bot>`: filed under a team's bot
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    pub created_at: u64,
    pub engine: String,
}

impl Row {
    pub fn title(&self) -> &str {
        [self.custom_title.as_deref().unwrap_or_default(), &self.summary, &self.first_prompt]
            .into_iter()
            .find(|s| !s.is_empty())
            .unwrap_or_default()
    }
}

/// What was read of one transcript.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Transcript {
    pub file: PathBuf,
    pub engine: String,
    pub cwd: String,
    pub at: u64,
    pub size: u64,
    /// ms since epoch
    pub modified: u64,
    /// everything before this was read: the end of the last whole line
    read_to: u64,
    /// the first prompt, short; none: nobody asked yet
    asked: Option<String>,
    title: Option<String>,
    tag: Option<String>,
}

#[derive(Deserialize)]
struct Header {
    #[serde(rename = "type")]
    kind: String,
    engine: String,
    session: String,
    #[serde(default)]
    cwd: String,
    #[serde(default)]
    at: f64,
    title: Option<String>,
}

pub(super) fn modified_ms(m: &std::fs::Metadata) -> u64 {
    m.modified().ok().and_then(|t: SystemTime| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// The words of a message, as the list shows a prompt.
pub(super) fn words(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(a) => {
            a.iter().map(|b| if b["type"] == "text" { b["text"].as_str().unwrap_or_default() } else { "" }).collect::<Vec<_>>().join(" ")
        }
        _ => String::new(),
    }
}

impl Transcript {
    /// Read a session's file; of one that only grew since `known`, what is new. `None`: it is no transcript of ours.
    pub(super) fn read(file: &Path, known: Option<&Self>) -> Option<Self> {
        let id = file.file_stem().and_then(OsStr::to_str).filter(|id| is_session_id(id))?;
        let f = File::open(file).ok()?;
        let m = f.metadata().ok()?;
        let (size, modified) = (m.len(), modified_ms(&m));
        if let Some(k) = known.filter(|k| k.file == file && k.size == size && k.modified == modified) {
            return Some(k.clone());
        }
        let mut r = BufReader::with_capacity(64 * 1024, f);
        let mut line = Vec::new();
        r.by_ref().take(64 * 1024).read_until(b'\n', &mut line).ok()?;
        let h: Header = serde_json::from_slice(&line).ok()?;
        if h.kind != "engine-session" || h.session != id {
            return None;
        }
        let at = h.at as u64;
        let mut t = match known.filter(|k| k.file == file && k.at == at && k.size < size && k.read_to > 0) {
            Some(k) => k.clone(),
            None => Self {
                file: file.into(),
                engine: h.engine,
                cwd: h.cwd,
                at,
                size,
                modified,
                read_to: line.len() as u64,
                asked: None,
                title: h.title,
                tag: None,
            },
        };
        (t.size, t.modified) = (size, modified);
        r.seek(SeekFrom::Start(t.read_to)).ok()?;
        loop {
            line.clear();
            let n = r.read_until(b'\n', &mut line).ok()?;
            if n == 0 {
                break;
            }
            t.line(&line);
            if line.last() != Some(&b'\n') {
                break; // still being written: it is read again next time
            }
            t.read_to += n as u64;
        }
        Some(t)
    }

    // a transcript may hold hundreds of MB: only the lines that say something about the list are parsed
    fn line(&mut self, line: &[u8]) {
        let head = &line[..line.len().min(80)];
        let is = |what: &str| head.windows(what.len()).any(|w| w == what.as_bytes());
        let parse = || from_line::<Value>(line).unwrap_or_default();
        if is(r#""type":"title""#) {
            if let Some(s) = parse()["title"].as_str() {
                self.title = Some(s.into());
            }
        } else if is(r#""type":"tag""#) {
            if let Some(s) = parse()["tag"].as_str() {
                self.tag = Some(s.into()).filter(|s: &String| !s.is_empty());
            }
        } else if self.asked.is_none() && is(r#""type":"user""#) {
            let v = parse();
            if v["type"] == "user" {
                self.asked = Some(cut(words(&v["message"]["content"]).trim(), 200).into());
            }
        }
    }

    fn row(&self, id: &str, name: Option<&names::Name>, engines: Option<&Kept>) -> Row {
        let title = self.title.clone().or_else(|| name?.title.clone()).or_else(|| engines?.title.clone()).filter(|t| !t.is_empty());
        let asked = self.asked.clone().unwrap_or_default();
        let summary = title.clone().unwrap_or_else(|| summary(&asked, &self.engine));
        Row {
            session_id: id.into(),
            summary,
            last_modified: self.modified,
            custom_title: title,
            first_prompt: asked,
            cwd: self.cwd.clone(),
            tag: self.tag.clone().or_else(|| name?.tag.clone()),
            created_at: self.at,
            engine: self.engine.clone(),
        }
    }
}

fn summary(asked: &str, engine: &str) -> String {
    if asked.is_empty() { format!("{engine} session") } else { cut(subject(asked), 120).into() }
}

/// What a session that a task or a room began is about. Their first words are the brief for the bot
/// (`workspaces/tasks.rs`, `rooms.rs`): in a list of chats a person wants the task's title and the room's name.
fn subject(asked: &str) -> &str {
    let task = || asked.strip_prefix("Task from ")?.split_once(" (purrbot task ")?.1.split_once("): ").map(|(_, t)| t);
    let room =
        || asked.strip_prefix("You are ")?.split_once(" in the purrbot room \"")?.1.split_once("\". People in the room").map(|(n, _)| n);
    task().or_else(room).and_then(|t| t.lines().next()).map(str::trim).filter(|t| !t.is_empty()).unwrap_or(asked)
}

fn row_of_kept(k: &Kept, engine: &str, name: Option<&names::Name>) -> Row {
    let title = name.and_then(|n| n.title.clone()).or_else(|| k.title.clone()).filter(|t| !t.is_empty());
    // an engine cuts long ones itself, maybe behind a space, which stays as in every other row
    let asked = k.first_prompt.trim_start().trim_end_matches('\n');
    Row {
        session_id: k.id.clone(),
        summary: title.clone().unwrap_or_else(|| summary(asked, engine)),
        last_modified: k.modified_at,
        custom_title: title,
        first_prompt: cut(asked, 200).into(),
        cwd: k.cwd.to_string_lossy().into_owned(),
        tag: name.and_then(|n| n.tag.clone()),
        created_at: k.created_at,
        engine: engine.into(),
    }
}

type Ours = HashMap<String, Arc<Transcript>>;
type Rows = Arc<Vec<Arc<Row>>>;

#[derive(Default)]
struct State {
    /// the saved list was looked for
    loaded: bool,
    built_at: Option<u64>,
    build_ms: u64,
    ours: Ours,
    /// engine -> its own
    kept: HashMap<String, Vec<Kept>>,
    /// both, newest first
    rows: Rows,
    /// not saved yet
    unsaved: bool,
}

#[derive(Default)]
pub struct Index {
    state: RwLock<State>,
    /// one reader of the transcripts at a time
    reading: Arc<tokio::sync::Mutex<()>>,
    /// the full read that runs now: it closes when that one is over
    building: Mutex<Option<watch::Receiver<()>>>,
    watched: AtomicBool,
    gone: Mutex<HashMap<String, (bool, Instant)>>,
}

/// The list and how old it is.
pub struct List {
    pub built_at: u64,
    pub build_ms: u64,
    /// it is being read again right now
    pub refreshing: bool,
    pub rows: Rows,
}

impl Index {
    fn read(&self) -> RwLockReadGuard<'_, State> {
        self.state.read().unwrap_or_else(|p| p.into_inner())
    }
    fn write(&self) -> RwLockWriteGuard<'_, State> {
        self.state.write().unwrap_or_else(|p| p.into_inner())
    }
    /// the watcher tells what changes (or does not any more)
    pub fn set_watched(&self, on: bool) {
        self.watched.store(on, Ordering::Relaxed);
    }
    fn running(&self) -> Option<watch::Receiver<()>> {
        let b = self.building.lock().unwrap_or_else(|p| p.into_inner());
        b.clone().filter(|rx| rx.has_changed().is_ok())
    }

    /// Is this folder no longer on the disk (a worktree that was removed after its merge)? One look per folder and 5 s.
    pub fn is_gone(&self, cwd: &str) -> bool {
        if cwd.is_empty() {
            return false;
        }
        let lock = || self.gone.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((gone, at)) = lock().get(cwd)
            && at.elapsed() < GONE_FOR
        {
            return *gone;
        }
        let gone = !Path::new(cwd).exists();
        lock().insert(cwd.into(), (gone, Instant::now()));
        gone
    }
}

pub(super) fn root(app: &App) -> PathBuf {
    app.settings.transcripts.join("projects")
}

// the transcripts of one project folder; omp's own files are links there (the Bun server made them): not ours
fn files_in(dir: &Path) -> Vec<PathBuf> {
    let Ok(d) = std::fs::read_dir(dir) else { return Vec::new() };
    d.flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "jsonl") && p.file_stem().and_then(OsStr::to_str).is_some_and(is_session_id))
        .collect()
}
fn folders(app: &App) -> Vec<PathBuf> {
    std::fs::read_dir(root(app)).into_iter().flatten().flatten().map(|e| e.path()).collect()
}

// a session copied by hand into a second folder is one session: where it was known, else the first by name
fn one_each(files: impl Iterator<Item = PathBuf>, known: &Ours) -> Vec<PathBuf> {
    let mut by_id: HashMap<String, PathBuf> = HashMap::new();
    for f in files {
        let Some(id) = f.file_stem().and_then(OsStr::to_str).map(String::from) else { continue };
        let at = known.get(&id).map(|t| &t.file);
        match by_id.get(&id) {
            Some(had) if at == Some(had) || (at != Some(&f) && *had < f) => {}
            _ => drop(by_id.insert(id, f)),
        }
    }
    by_id.into_values().collect()
}

fn read_all(files: &[PathBuf], known: &Ours) -> Vec<(String, Arc<Transcript>)> {
    let one = |f: &PathBuf| {
        let id = f.file_stem()?.to_str()?;
        let k = known.get(id);
        let t = Transcript::read(f, k.map(Arc::as_ref))?;
        Some((id.to_string(), k.filter(|k| ***k == t).cloned().unwrap_or_else(|| Arc::new(t))))
    };
    // the first read opens every file: a few threads make thousands of them quick
    let threads = if files.len() < 200 { 1 } else { std::thread::available_parallelism().map_or(2, |n| n.get().clamp(2, 8)) };
    if threads == 1 {
        return files.iter().filter_map(one).collect();
    }
    std::thread::scope(|s| {
        let parts: Vec<_> =
            files.chunks(files.len().div_ceil(threads)).map(|c| s.spawn(move || c.iter().filter_map(one).collect::<Vec<_>>())).collect();
        parts.into_iter().flat_map(|p| p.join().unwrap_or_default()).collect()
    })
}

/// Which transcripts to look at.
enum Look {
    All,
    Folder(PathBuf),
    Sessions(Vec<String>),
}

// look at the transcripts and put what changed into the list; the ids that changed
fn look(app: &App, what: Look) -> Vec<String> {
    let ix = &app.sessions.index;
    load(app);
    let known = ix.read().ours.clone();
    let (files, asked): (Vec<PathBuf>, HashSet<String>) = match &what {
        Look::All => (one_each(folders(app).iter().flat_map(|d| files_in(d)), &known), known.keys().cloned().collect()),
        Look::Folder(d) => (files_in(d), known.iter().filter(|(_, t)| t.file.parent() == Some(d)).map(|(id, _)| id.clone()).collect()),
        Look::Sessions(ids) => (ids.iter().filter_map(|id| find(app, &known, id)).collect(), ids.iter().cloned().collect()),
    };
    let now: Ours = read_all(&files, &known).into_iter().collect();
    let mut changed: Vec<String> =
        now.iter().filter(|(id, t)| known.get(*id).is_none_or(|k| !Arc::ptr_eq(k, t))).map(|(id, _)| id.clone()).collect();
    changed.extend(asked.into_iter().filter(|id| known.contains_key(id) && !now.contains_key(id)));
    if !changed.is_empty() {
        let mut s = ix.write();
        for id in &changed {
            match now.get(id) {
                Some(t) => drop(s.ours.insert(id.clone(), t.clone())),
                None => drop(s.ours.remove(id)),
            }
        }
        arrange(app, &mut s);
    }
    changed.sort();
    changed
}

// where a session's transcript is: where it was, else in one of the folders
fn find(app: &App, known: &Ours, id: &str) -> Option<PathBuf> {
    if let Some(t) = known.get(id)
        && t.file.is_file()
    {
        return Some(t.file.clone());
    }
    let name = format!("{id}.jsonl");
    folders(app).into_iter().map(|d| d.join(&name)).find(|f| f.symlink_metadata().is_ok_and(|m| m.is_file()))
}

// the rows out of what is known, newest first; ours win by id
fn arrange(app: &App, s: &mut State) {
    let named = names::all(app);
    let engines: HashMap<&str, &Kept> = s.kept.values().flatten().map(|k| (k.id.as_str(), k)).collect();
    let mut rows: Vec<Arc<Row>> =
        s.ours.iter().map(|(id, t)| Arc::new(t.row(id, named.get(id), engines.get(id.as_str()).copied()))).collect();
    let mut seen: HashSet<&str> = s.ours.keys().map(String::as_str).collect();
    for (engine, all) in &s.kept {
        rows.extend(all.iter().filter(|k| seen.insert(&k.id)).map(|k| Arc::new(row_of_kept(k, engine, named.get(&k.id)))));
    }
    sort(&mut rows);
    s.rows = Arc::new(rows);
    s.unsaved = true;
}
fn sort(rows: &mut [Arc<Row>]) {
    rows.sort_by(|a, b| b.last_modified.cmp(&a.last_modified).then_with(|| a.session_id.cmp(&b.session_id)));
}

#[derive(Serialize, Deserialize)]
struct Saved {
    version: u32,
    built_at: u64,
    build_ms: u64,
    ours: Ours,
    kept: HashMap<String, Vec<SavedKept>>,
}
#[derive(Serialize, Deserialize)]
struct SavedKept {
    id: String,
    cwd: PathBuf,
    title: Option<String>,
    first_prompt: String,
    created_at: u64,
    modified_at: u64,
}
const SAVED: u32 = 1;
fn saved_file(app: &App) -> DenPath {
    app.settings.data("sessions-list.json")
}

// the list the last server left, once
fn load(app: &App) {
    if app.sessions.index.read().loaded {
        return;
    }
    let saved = files::read(&saved_file(app)).ok().and_then(|b| serde_json::from_slice::<Saved>(&b).ok()).filter(|s| s.version == SAVED);
    let mut s = app.sessions.index.write();
    if std::mem::replace(&mut s.loaded, true) {
        return;
    }
    if let Some(v) = saved {
        let kept = |k: SavedKept| Kept {
            id: k.id,
            cwd: k.cwd,
            title: k.title,
            first_prompt: k.first_prompt,
            created_at: k.created_at,
            modified_at: k.modified_at,
        };
        (s.built_at, s.build_ms, s.ours) = (Some(v.built_at), v.build_ms, v.ours);
        s.kept = v.kept.into_iter().map(|(e, all)| (e, all.into_iter().map(kept).collect())).collect();
        arrange(app, &mut s);
        s.unsaved = false;
    }
}
/// Save the list, when it is another one than was saved: also what the watcher read since.
pub fn save(app: &App) {
    let v = {
        let mut s = app.sessions.index.write();
        // a list that was never read whole would hide the rest from the next server
        if s.built_at.is_none() || !std::mem::take(&mut s.unsaved) {
            return;
        }
        let kept = |k: &Kept| SavedKept {
            id: k.id.clone(),
            cwd: k.cwd.clone(),
            title: k.title.clone(),
            first_prompt: cut(&k.first_prompt, 400).into(),
            created_at: k.created_at,
            modified_at: k.modified_at,
        };
        Saved {
            version: SAVED,
            built_at: s.built_at.unwrap_or_default(),
            build_ms: s.build_ms,
            ours: s.ours.clone(),
            kept: s.kept.iter().map(|(e, all)| (e.clone(), all.iter().map(kept).collect())).collect(),
        }
    };
    // prompts are in it: for this user only
    let done = serde_json::to_vec(&v).map_err(std::io::Error::other).and_then(|b| files::write(&saved_file(app), &b, true));
    if let Err(e) = done {
        app.log.add("sessions.save-failed", None, json!({ "message": e.to_string() }));
    }
}

/// Run slow file work off the async threads. A panic in it is an empty answer, not a crash of the request.
pub(super) async fn off<T: Default + Send + 'static>(app: &Arc<App>, f: impl FnOnce(&App) -> T + Send + 'static) -> T {
    let app = app.clone();
    tokio::task::spawn_blocking(move || f(&app)).await.unwrap_or_default()
}
async fn look_at(app: &Arc<App>, what: Look) -> Vec<String> {
    let one = app.sessions.index.reading.clone().lock_owned().await;
    // the lock goes along: an asker who goes away does not stop the look, and an older one must not end after a newer
    off(app, move |app| {
        let _one = one;
        look(app, what)
    })
    .await
}

async fn build(app: &Arc<App>) {
    let t0 = Instant::now();
    let engines = app.engines.list();
    let ask =
        futures::future::join_all(engines.iter().map(|e| async move {
            (e.id(), tokio::time::timeout(app.settings.limit(ENGINE_TIME), e.sessions(None, KEPT_ROWS)).await.ok())
        }));
    let (changed, kept) = tokio::join!(look_at(app, Look::All), ask);
    let ms = t0.elapsed().as_millis() as u64;
    off(app, move |app| {
        let mut s = app.sessions.index.write();
        let had = std::mem::take(&mut s.kept);
        // an engine that did not answer in time keeps the rows it had
        s.kept = kept.into_iter().filter_map(|(e, all)| Some((e.to_string(), all.or_else(|| had.get(e).cloned())?))).collect();
        let first = s.built_at.replace(now_ms()).is_none();
        s.build_ms = ms;
        let news = s.kept != had;
        if first || news {
            arrange(app, &mut s);
        }
        let rows = s.rows.len();
        drop(s);
        save(app);
        app.log.add("sessions.read", None, json!({ "ms": ms, "rows": rows, "changed": changed.len() }));
    })
    .await;
}

/// Read the whole list again, or wait for the read that runs already.
pub async fn rebuild(app: &Arc<App>) {
    let mut rx = {
        let mut b = app.sessions.index.building.lock().unwrap_or_else(|p| p.into_inner());
        match b.clone().filter(|rx| rx.has_changed().is_ok()) {
            Some(rx) => rx,
            None => {
                let (tx, rx) = watch::channel(());
                *b = Some(rx.clone());
                let app = app.clone();
                // on its own: it goes on when the one who asked goes away
                tokio::spawn(async move {
                    build(&app).await;
                    drop(tx);
                });
                rx
            }
        }
    };
    while rx.changed().await.is_ok() {}
}

/// Every session, newest first: at once when there is a list, read again behind it when that is old. `refresh` waits for
/// a new read.
pub async fn list(app: &Arc<App>, refresh: bool) -> List {
    let ix = &app.sessions.index;
    if !ix.read().loaded {
        off(app, load).await;
    }
    let built_at = ix.read().built_at;
    let mut stale = false;
    match built_at {
        Some(at) if !refresh => {
            let old = if ix.watched.load(Ordering::Relaxed) { STALE_WATCHED } else { STALE };
            if now_ms().saturating_sub(at) > old {
                stale = true;
                let app = app.clone();
                tokio::spawn(async move { rebuild(&app).await });
            }
        }
        _ => rebuild(app).await,
    }
    let running = ix.running().is_some();
    let s = ix.read();
    List { built_at: s.built_at.unwrap_or_default(), build_ms: s.build_ms, refreshing: stale || running, rows: s.rows.clone() }
}

/// One folder's sessions, newest first, as they are now.
pub async fn list_dir(app: &Arc<App>, dir: &Path, limit: usize) -> Vec<Arc<Row>> {
    let place = home::project_dir(app, dir);
    let engines = app.engines.list();
    let ask =
        futures::future::join_all(engines.iter().map(|e| async move {
            (e.id(), tokio::time::timeout(app.settings.limit(ENGINE_TIME), e.sessions(Some(dir), limit)).await.ok())
        }));
    let (_, kept) = tokio::join!(look_at(app, Look::Folder(place.clone())), ask);
    let (dir, real) = (dir.to_path_buf(), home::real(dir));
    off(app, move |app| {
        let named = names::all(app);
        let s = app.sessions.index.read();
        let here = |r: &&Arc<Row>| match s.ours.get(&r.session_id) {
            Some(t) => t.file.parent() == Some(&place),
            // known from an engine that did not answer now
            None => kept.iter().any(|(e, all)| all.is_none() && *e == r.engine) && [&dir, &real].contains(&&PathBuf::from(&r.cwd)),
        };
        let mut rows: Vec<Arc<Row>> = s.rows.iter().filter(here).cloned().collect();
        for (e, all) in &kept {
            let theirs = all.iter().flatten().filter(|k| !s.ours.contains_key(&k.id));
            rows.extend(theirs.map(|k| Arc::new(row_of_kept(k, e, named.get(&k.id)))));
        }
        sort(&mut rows);
        rows.truncate(limit);
        rows
    })
    .await
}

fn row(app: &App, id: &str) -> Option<Arc<Row>> {
    app.sessions.index.read().rows.iter().find(|r| r.session_id == id).cloned()
}

/// One session, as it is now.
pub async fn get(app: &Arc<App>, id: &str) -> Option<Arc<Row>> {
    if !is_session_id(id) {
        return None;
    }
    look_at(app, Look::Sessions(vec![id.into()])).await;
    if let Some(r) = row(app, id) {
        return Some(r);
    }
    // an engine may have it since the last look; somebody who asks for nothing again and again reads nothing again
    let at = app.sessions.index.read().built_at;
    if at.is_none_or(|at| now_ms().saturating_sub(at) > 5_000) {
        rebuild(app).await;
    }
    row(app, id)
}

/// The session whose id starts with this (the short ids people type), of those known.
pub fn by_prefix(app: &App, prefix: &str) -> Option<Arc<Row>> {
    app.sessions.index.read().rows.iter().find(|r| r.session_id.starts_with(prefix)).cloned()
}

/// These sessions' transcripts were written (or are gone): read them again. The ones that did change.
pub async fn touch(app: &Arc<App>, ids: Vec<String>) -> Vec<String> {
    look_at(app, Look::Sessions(ids.into_iter().filter(|id| is_session_id(id)).collect())).await
}
/// Look at every transcript (where nothing tells what changes): the ones that did.
pub async fn look_everywhere(app: &Arc<App>) -> Vec<String> {
    look_at(app, Look::All).await
}

/// The sessions last seen in this folder of the transcripts.
pub(super) fn known_in(app: &App, folder: &OsStr) -> Vec<String> {
    let s = app.sessions.index.read();
    let here = |t: &Transcript| t.file.parent().and_then(Path::file_name) == Some(folder);
    s.ours.iter().filter(|(_, t)| here(t)).map(|(id, _)| id.clone()).collect()
}

/// The transcript we keep of a session, when we keep one.
pub(super) fn transcript_of(app: &App, id: &str) -> Option<Arc<Transcript>> {
    let known = app.sessions.index.read().ours.get(id).cloned();
    if let Some(t) = known
        && t.file.is_file()
    {
        return Some(t);
    }
    let file = find(app, &Ours::new(), id)?;
    Transcript::read(&file, None).map(Arc::new)
}

/// An engine made this session just now (a fork): in the list before the engine is asked again.
pub(super) fn add_kept(app: &App, engine: &str, k: Kept) {
    let mut s = app.sessions.index.write();
    let all = s.kept.entry(engine.into()).or_default();
    all.retain(|x| x.id != k.id);
    all.push(k);
    arrange(app, &mut s);
}
/// A name was given to a session that has no transcript of ours.
pub(super) fn renamed(app: &App) {
    arrange(app, &mut app.sessions.index.write());
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::*;

    fn ids(rows: &[Arc<Row>]) -> Vec<&str> {
        rows.iter().map(|r| r.session_id.as_str()).collect()
    }

    #[tokio::test]
    async fn the_first_list_reads_the_next_is_the_same_and_refresh_reads_again() {
        let (app, _d) = App::for_test();
        let (a, b) = (id(1), id(2));
        let fa = transcript(&app, &a, "/x/demo", "thclaws", &[user("u", "  make\nit "), assistant("a", "done")]);
        age(&fa, 5_000);
        std::fs::write(fa.with_file_name("notes.jsonl"), "{}\n").unwrap();
        std::fs::write(fa.with_file_name(format!("{}.jsonl", id(9))), "{\"type\":\"other\"}\n").unwrap();
        let l = list(&app, false).await;
        assert!(!l.refreshing && l.built_at > 0);
        let want = Row {
            session_id: a.clone(),
            summary: "make\nit".into(),
            last_modified: 5_000,
            first_prompt: "make\nit".into(),
            cwd: "/x/demo".into(),
            created_at: 1000,
            engine: "thclaws".into(),
            ..Default::default()
        };
        assert_eq!(l.rows.iter().map(|r| (**r).clone()).collect::<Vec<_>>(), [want]);
        let fb = transcript(&app, &b, "/x/demo", "omp", &[]);
        age(&fb, 9_000);
        assert_eq!(list(&app, false).await.rows.len(), 1, "as it was read");
        let l = list(&app, true).await;
        assert_eq!(ids(&l.rows), [&b, &a]);
        assert_eq!(l.rows[0].summary, "omp session");
        // a folder's own list and one session are read when they are asked for
        std::fs::remove_file(&fb).unwrap();
        assert_eq!(ids(&list_dir(&app, Path::new("/x/demo"), 10).await), [&a]);
        assert!(list_dir(&app, Path::new("/x"), 10).await.is_empty());
        assert!(get(&app, &b).await.is_none());
        transcript(&app, &b, "/x/other", "omp", &[user("u", "hi")]);
        assert_eq!(get(&app, &b).await.unwrap().title(), "hi");
        assert_eq!(by_prefix(&app, &a[..36]).unwrap().session_id, a);
    }

    #[test]
    fn a_tasks_session_is_called_like_the_task_and_a_rooms_like_the_room() {
        let task = "Task from you (purrbot task a681ecd8): Add up what one of each costs\n\nFrom prices.txt.\n\nDo the task.";
        assert_eq!(summary(task, "omp"), "Add up what one of each costs");
        let room =
            "You are Siam in the purrbot room \"Moving \"day\"\". People in the room: you (Siam), the human (named \"you\"), @Konja.\n";
        assert_eq!(summary(room, "omp"), "Moving \"day\"");
        for plain in ["Task from you: buy tea", "You are in the purrbot room \"x", "Task from you (purrbot task 1): \n\nx"] {
            assert_eq!(summary(plain, "omp"), plain);
        }
    }

    #[tokio::test]
    async fn a_new_server_starts_with_the_saved_list() {
        let (app, d) = App::for_test();
        let f = transcript(&app, &id(1), "/x", "thclaws", &[user("u", "one")]);
        list(&app, false).await;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(saved_file(&app)).unwrap().permissions().mode() & 0o777, 0o600);
        }
        std::fs::remove_file(f).unwrap();
        let again = App::new(crate::Settings::for_test(d.path()));
        assert_eq!(list(&again, false).await.rows.len(), 1, "answered from the disk");
        assert_eq!(list(&again, true).await.rows.len(), 0);
        std::fs::write(saved_file(&app), "{ broken").unwrap();
        assert_eq!(list(&App::new(crate::Settings::for_test(d.path())), false).await.rows.len(), 0);
    }

    #[tokio::test]
    async fn what_was_read_since_is_saved_too() {
        let (app, d) = App::for_test();
        list(&app, false).await;
        transcript(&app, &id(1), "/x", "thclaws", &[user("u", "one")]);
        assert_eq!(touch(&app, vec![id(1)]).await, [id(1)]);
        save(&app);
        assert_eq!(list(&App::new(crate::Settings::for_test(d.path())), false).await.rows.len(), 1);
    }

    #[tokio::test]
    async fn only_what_is_new_is_read_and_half_a_line_waits() {
        let (app, _d) = App::for_test();
        let f = transcript(&app, &id(1), "/x", "thclaws", &[user("u", "first")]);
        let t = Transcript::read(&f, None).unwrap();
        assert_eq!(t.read_to, t.size);
        let half = r#"{"type":"title","ti"#;
        std::fs::write(&f, format!("{}{half}", std::fs::read_to_string(&f).unwrap())).unwrap();
        let t2 = Transcript::read(&f, Some(&t)).unwrap();
        assert_eq!((t2.read_to, t2.title.as_deref()), (t.read_to, None));
        std::fs::write(&f, format!("{}tle\":\"Named\"}}\n", std::fs::read_to_string(&f).unwrap())).unwrap();
        let t3 = Transcript::read(&f, Some(&t2)).unwrap();
        assert_eq!((t3.title.as_deref(), t3.asked.as_deref(), t3.read_to), (Some("Named"), Some("first"), t3.size));
        // written anew and shorter: read from the start
        transcript(&app, &id(1), "/x", "thclaws", &[]);
        assert_eq!(Transcript::read(&f, Some(&t3)).unwrap().title, None);
    }

    #[tokio::test]
    async fn what_an_engine_keeps_is_listed_and_ours_win() {
        let (app, d) = App::for_test();
        let e = app.engines.get("fake").unwrap();
        let turn = purr_engine::Turn { cwd: d.path().into(), prompt: "from a terminal".into(), resume: Some(id(7)), ..Default::default() };
        futures::StreamExt::count(e.run(turn, Arc::new(purr_engine::DenyAll), Default::default())).await;
        let rows = list(&app, false).await.rows;
        assert_eq!((rows[0].title(), rows[0].engine.as_str()), ("from a terminal", "fake"));
        assert_eq!(list_dir(&app, d.path(), 5).await.len(), 1);
        transcript(&app, &id(7), &d.path().to_string_lossy(), "fake", &[user("u", "ours")]);
        assert_eq!(touch(&app, vec![id(7), "../x".into()]).await, [id(7)]);
        let rows = list_dir(&app, d.path(), 5).await;
        assert_eq!((rows.len(), rows[0].title()), (1, "ours"));
        assert_eq!(list(&app, false).await.rows.len(), 1);
    }

    #[tokio::test]
    async fn many_ask_at_once_and_one_reads() {
        let (app, _d) = App::for_test();
        for n in 0..300 {
            transcript(&app, &id(n), "/x", "thclaws", &[user("u", "one")]);
        }
        let all = futures::future::join_all((0..50).map(|_| list(&app, false))).await;
        assert!(all.iter().all(|l| l.rows.len() == 300));
        assert_eq!(app.log.follow(None).0.iter().filter(|e| e.kind == "sessions.read").count(), 1);
    }
}
