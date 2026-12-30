//! A folder's brain: its notes (ψ/ and the text of the folder itself) made searchable, so a turn can start with what they
//! say about the message. All of it works here, inside the server: no model, no service, nothing leaves the machine.
//!
//! - [`notes`]: which files, and their text as passages
//! - [`words`], [`index`]: the words of a text (Thai too) and the BM25 index over them
//! - [`map`]: the nearest passages of each one, their places in space, the topics
//! - [`build`]: making it
//!
//! It lies in the folder's `.brain/`, in the files `maw brain` wrote for the Bun server, so a brain that was built before
//! still answers. `.brain/` tells git to leave it alone. Whether a bot uses its brain is in `.purrbot/bot.json`:
//! `{ "brain": false }` turns it off.

pub mod build;
pub mod index;
pub mod map;
pub mod notes;
pub mod words;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock, RwLockReadGuard};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::App;
use crate::core::debug::now_ms;
use crate::core::den::DenPath;
use crate::core::files;
use index::{Doc, Index};

/// weaker hits are noise
const MIN_SCORE: f32 = 0.25;
/// points in the picture of the map
const DRAWN: usize = 500;
/// brains kept in memory
const KEPT: usize = 8;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Hit {
    #[serde(rename = "where")]
    pub place: String,
    pub score: f64,
    pub text: String,
}

/// What the server keeps in memory about brains.
#[derive(Clone, Default)]
pub struct Brains(Arc<Inner>);
#[derive(Default)]
struct Inner {
    /// the brains asked lately, the newest last
    kept: Mutex<Vec<(PathBuf, Arc<One>)>>,
    /// builds that run: set the flag to end one
    building: Mutex<HashMap<PathBuf, Arc<AtomicBool>>>,
    pending: Mutex<HashMap<PathBuf, (Instant, String, Pending)>>,
}

/// One brain. Its locks are its own: a big one that is being read holds up nobody who asks another.
#[derive(Default)]
struct One {
    /// a finished build puts its files in place while nobody reads them
    files: RwLock<()>,
    /// its word index, once it was read
    loaded: Mutex<Option<Arc<Loaded>>>,
}
impl One {
    fn reading(&self) -> RwLockReadGuard<'_, ()> {
        self.files.read().unwrap_or_else(|p| p.into_inner())
    }
}

struct Loaded {
    stamp: Stamp,
    index: Index,
}
/// size and time of `meta.json`: another one is another build
type Stamp = (u64, Option<std::time::SystemTime>);

fn hold<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}
fn go_on(stop: &AtomicBool) -> anyhow::Result<()> {
    anyhow::ensure!(!stop.load(Ordering::Relaxed), "the build was stopped");
    Ok(())
}
fn dir(cwd: &Path) -> PathBuf {
    cwd.join(".brain")
}
fn object(path: &Path) -> Map<String, Value> {
    files::read_json::<Option<Map<String, Value>>>(path).unwrap_or_default()
}
/// The first `n` UTF-16 units, as JavaScript's `slice(0, n)` counts, without half a letter at the end.
fn cut(s: &str, n: usize) -> &str {
    let mut used = 0;
    let end = s.char_indices().find(|(_, c)| {
        used += c.len_utf16();
        used > n
    });
    &s[..end.map_or(s.len(), |(i, _)| i)]
}

// ── is it there, is it on ──

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub here: bool,
    pub project: bool,
    pub built: bool,
    pub on: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub points: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub built_at: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seconds: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<Value>,
}

pub fn status(cwd: &Path) -> Status {
    let brain: Option<Value> = files::read_json(&dir(cwd).join("brain.json"));
    let at = |p: &str| brain.as_ref().and_then(|b| b.pointer(p)).cloned();
    let points = at("/last_build/points");
    let built = points.as_ref().and_then(Value::as_f64).is_some_and(|n| n > 0.0);
    Status {
        here: cwd.exists(),
        project: brain.as_ref().is_some_and(|b| !b.is_null()),
        built,
        on: built && object(&bot_file(cwd)).get("brain") != Some(&Value::Bool(false)),
        built_at: at("/last_build/built"),
        seconds: at("/last_build/total_seconds"),
        port: at("/serve/port"),
        points,
    }
}

fn bot_file(cwd: &Path) -> PathBuf {
    cwd.join(".purrbot/bot.json")
}

/// Is recall switched on for this folder?
pub fn is_on(_app: &App, cwd: &Path) -> bool {
    status(cwd).on
}

/// Switch recall on or off for this folder.
pub fn set_on(cwd: &Path, on: bool) -> anyhow::Result<Status> {
    anyhow::ensure!(cwd.is_dir(), "no such folder: {}", cwd.display());
    let f = bot_file(cwd);
    let mut bot = object(&f);
    // a file somebody edited and broke is not ours to empty
    anyhow::ensure!(
        !bot.is_empty() || !f.exists() || files::read_json::<Value>(&f).is_object(),
        "{} is not JSON: repair it first",
        f.display()
    );
    bot.insert("brain".into(), Value::Bool(on));
    files::write_json(&f, &bot)?;
    Ok(status(cwd))
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Pending {
    pub pending: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub newest: Option<String>,
}

/// Notes written or changed since the last build: what a rebuild would add. `None`: it was never built. Counted at most
/// once a minute for a folder. Walks the notes: call it off the async threads.
pub fn pending(app: &App, cwd: &Path) -> Option<Pending> {
    let brain = object(&dir(cwd).join("brain.json"));
    let last = brain.get("last_build")?;
    let built = last["built"].as_str()?.to_string();
    if let Some((at, of, p)) = hold(&app.brains.0.pending).get(cwd)
        && *of == built
        && at.elapsed() < Duration::from_secs(60)
    {
        return Some(p.clone());
    }
    // our own builds say it to the millisecond; maw brain wrote only the second
    let since = last["read_ms"]
        .as_u64()
        .or_else(|| chrono::DateTime::parse_from_str(&built, "%Y-%m-%dT%H:%M:%S%z").ok().map(|d| d.timestamp_millis().max(0) as u64))?;
    let never = AtomicBool::new(false);
    let mut p = Pending::default();
    let mut newest = 0;
    for n in inputs(&brain).iter().flat_map(|i| notes::of_input(cwd, i, &never)).filter(|n| n.at > since) {
        p.pending += 1;
        if n.at > newest {
            (newest, p.newest) = (n.at, Some(n.place));
        }
    }
    hold(&app.brains.0.pending).insert(cwd.into(), (Instant::now(), built, p.clone()));
    Some(p)
}

fn inputs(brain: &Map<String, Value>) -> Vec<String> {
    let list: Vec<String> =
        brain.get("inputs").and_then(Value::as_array).into_iter().flatten().filter_map(|i| i.as_str().map(String::from)).collect();
    if list.is_empty() { vec![notes::PSI.into()] } else { list }
}

// ── searching ──

/// The notes nearest to this message, best first. Every chat turn asks: whatever is wrong with a brain, the turn goes on
/// without it.
pub async fn search(app: &App, cwd: &Path, text: &str, limit: usize) -> anyhow::Result<Vec<Hit>> {
    // the first question after a start reads the index from disk; a turn does not wait longer than this for it
    let found = tokio::time::timeout(app.settings.limit(Duration::from_secs(2)), find(app, cwd, text, limit)).await;
    Ok(match found {
        Ok(Ok(f)) => f.hits,
        Ok(Err(e)) => {
            app.log.add("app.brain.error", None, json!({ "folder": cwd, "error": format!("{e:#}") }));
            Vec::new()
        }
        Err(_) => {
            app.log.add("app.brain.error", None, json!({ "folder": cwd, "error": "the brain is still being read" }));
            Vec::new()
        }
    })
}

pub struct Found {
    /// the brain's name
    pub brain: String,
    pub hits: Vec<Hit>,
    pub ms: u64,
}

/// As [`search`], and says what went wrong.
pub async fn find(app: &App, cwd: &Path, text: &str, limit: usize) -> anyhow::Result<Found> {
    let (brains, cwd, text) = (app.brains.clone(), cwd.to_path_buf(), cut(text, 1000).to_string());
    tokio::task::spawn_blocking(move || {
        let t = Instant::now();
        // a folder below a brain's asks that brain
        let home = cwd.ancestors().find(|d| dir(d).join("meta.json").is_file());
        let home = home.ok_or_else(|| anyhow::anyhow!("no built brain to search in {}: build it first", cwd.display()))?;
        let one = brains.one(home);
        let _reading = one.reading();
        let x = one.index(home)?;
        let brain = object(&dir(home).join("brain.json"));
        let name = brain.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
        let mut shelf = Shelf::open(home)?;
        let mut hits: Vec<Hit> = Vec::new();
        // a few more than asked for: the same text often lies in two places
        for (i, score) in x.index.search(&text, limit.saturating_mul(2)) {
            if score < MIN_SCORE || hits.len() >= limit {
                break;
            }
            let Some(p) = shelf.passage(i as usize) else { continue };
            let text = p.text();
            if !hits.iter().any(|h| h.text == text) {
                hits.push(Hit {
                    place: p.place(&name, shelf.room(i as usize), i),
                    score: (f64::from(score) * 1000.0).round() / 1000.0,
                    text,
                });
            }
        }
        Ok(Found { brain: name, hits, ms: t.elapsed().as_millis() as u64 })
    })
    .await?
}

impl Brains {
    fn one(&self, home: &Path) -> Arc<One> {
        let key = std::fs::canonicalize(home).unwrap_or_else(|_| home.into());
        let mut kept = hold(&self.0.kept);
        let one = match kept.iter().position(|(p, _)| *p == key) {
            Some(i) => kept.remove(i).1,
            None => Default::default(),
        };
        // the oldest go, but never one that somebody holds: its locks would be two then
        while kept.len() >= KEPT
            && let Some(i) = kept.iter().position(|(_, o)| Arc::strong_count(o) == 1)
        {
            kept.remove(i);
        }
        kept.push((key, one.clone()));
        one
    }
}

impl One {
    /// The word index of the brain in `home`: from memory, from its file, or (a brain maw brain built) made from its texts.
    fn index(&self, home: &Path) -> anyhow::Result<Arc<Loaded>> {
        let m = std::fs::metadata(dir(home).join("meta.json"))?;
        let stamp = (m.len(), m.modified().ok());
        // held while reading: a second question waits for the first one's index instead of reading it again
        let mut loaded = hold(&self.loaded);
        if let Some(l) = loaded.as_ref().filter(|l| l.stamp == stamp) {
            return Ok(l.clone());
        }
        let built = object(&dir(home).join("meta.json")).get("read_ms").and_then(Value::as_u64);
        let file = built.and_then(|b| Index::from_bytes(&std::fs::read(dir(home).join("words.bin")).ok()?, b).ok());
        let index = match file {
            Some(x) => x,
            None => Shelf::open(home)?.reindex()?,
        };
        let l = Arc::new(Loaded { stamp, index });
        *loaded = Some(l.clone());
        Ok(l)
    }
}

/// `[start, end, place or thread, [[ms, title, text, bot], …]]`
#[derive(Clone, Deserialize)]
struct Kept(Value, serde::de::IgnoredAny, Option<String>, Vec<Value>);

impl Kept {
    fn text(&self) -> String {
        self.3.iter().filter_map(|l| l[2].as_str()).collect::<Vec<_>>().join("\n")
    }
    fn title(&self) -> Option<&str> {
        self.3.first().and_then(|l| l[1].as_str())
    }
    /// when it is from, ms
    fn at(&self) -> Option<i64> {
        self.0.as_f64().map(|n| n as i64).filter(|n| *n != 0)
    }
    fn day(&self) -> Option<String> {
        Some(chrono::DateTime::from_timestamp_millis(self.at()?)?.format("%Y-%m-%d").to_string())
    }
    /// Ours say the note and its section; of an old brain it is what maw brain printed.
    fn place(&self, brain: &str, room: Option<&str>, i: u32) -> String {
        match &self.2 {
            Some(p) if p.contains(['/', '.', '#']) => p.clone(),
            t => {
                let thread = t.as_ref().map(|t| format!(" › {t}")).unwrap_or_default();
                format!("{brain} · {}{thread} · {} · #{i}", room.unwrap_or_default(), self.day().unwrap_or_default())
            }
        }
    }
}

/// The texts of a brain, read a shard at a time.
struct Shelf {
    dir: PathBuf,
    meta: Map<String, Value>,
    shard: usize,
    groups: Vec<u32>,
    read: HashMap<usize, Vec<Kept>>,
}

/// A missing file in the words the Bun server answered with.
fn read(path: &Path) -> anyhow::Result<Vec<u8>> {
    std::fs::read(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => anyhow::anyhow!("ENOENT: no such file or directory, open '{}'", path.display()),
        _ => anyhow::anyhow!("{}: {e}", path.display()),
    })
}
fn numbers(bytes: &[u8]) -> Vec<u32> {
    bytes.as_chunks().0.iter().map(|c| u32::from_le_bytes(*c)).collect()
}

impl Shelf {
    fn open(home: &Path) -> anyhow::Result<Self> {
        let dir = dir(home);
        let meta: Map<String, Value> = serde_json::from_slice(&read(&dir.join("meta.json"))?)?;
        let shard = meta.get("shard").and_then(Value::as_u64).filter(|n| *n > 0).unwrap_or(64) as usize;
        let groups = std::fs::read(dir.join("grp.u32")).map(|b| numbers(&b)).unwrap_or_default();
        Ok(Self { dir, meta, shard, groups, read: HashMap::new() })
    }
    fn shard(&mut self, s: usize) -> anyhow::Result<&Vec<Kept>> {
        if !self.read.contains_key(&s) {
            let rows = serde_json::from_slice(&read(&self.dir.join(format!("p/{s}.json")))?)?;
            self.read.insert(s, rows);
        }
        Ok(&self.read[&s])
    }
    fn passage(&mut self, i: usize) -> Option<Kept> {
        let at = i % self.shard;
        self.shard(i / self.shard).ok()?.get(at).cloned()
    }
    fn rooms(&self) -> Vec<String> {
        let list = self.meta.get("groups").and_then(Value::as_array);
        list.into_iter().flatten().map(|g| g["title"].as_str().unwrap_or_default().to_string()).collect()
    }
    fn room(&self, i: usize) -> Option<&str> {
        self.meta.get("groups")?.get(*self.groups.get(i)? as usize)?["title"].as_str()
    }
    fn reindex(&mut self) -> anyhow::Result<Index> {
        let mut texts = Vec::new();
        for s in 0.. {
            if !self.dir.join(format!("p/{s}.json")).is_file() {
                break;
            }
            texts.extend(self.shard(s)?.iter().map(|p| (p.title().unwrap_or_default().to_string(), p.text())));
            self.read.clear();
        }
        anyhow::ensure!(!texts.is_empty(), "this brain holds no texts: build it again");
        let docs: Vec<Doc> = texts.iter().map(|(t, x)| Doc { title: t.as_str().into(), text: x.as_str().into() }).collect();
        Index::build(&docs, &AtomicBool::new(false))
    }
}

// ── looking inside ──

/// What the brain holds: counts, days, rooms, topics with their words. Empty when it was never built.
pub fn overview(app: &App, cwd: &Path) -> Map<String, Value> {
    let one = app.brains.one(cwd);
    let _reading = one.reading();
    let file = |f: &str| files::read_json::<Value>(&dir(cwd).join(f));
    let (inside, meta, brain) = (file("insight.json"), file("meta.json"), file("brain.json"));
    let o = &inside["overview"];
    let mut out = Map::new();
    if !o.is_object() {
        return out;
    }
    let first = |v: &Value, n: usize| Value::Array(v.as_array().into_iter().flatten().take(n).cloned().collect());
    out.insert("inputs".into(), brain.get("inputs").filter(|i| i.is_array()).cloned().unwrap_or_else(|| json!([notes::PSI])));
    let from = [
        ("model", meta.get("model")),
        ("counts", o.get("counts")),
        ("firstDay", o.get("first_day")),
        ("lastDay", o.get("last_day")),
        ("activeDays", o.get("active_days")),
        ("sameRoom", o.pointer("/stats/links_same_room")),
        ("randomSameRoom", o.pointer("/stats/random_same_room")),
    ];
    out.extend(from.into_iter().filter_map(|(k, v)| Some((k.to_string(), v?.clone()))));
    out.insert("rooms".into(), first(&o["top_rooms_by_chunks"], 6));
    let topics = inside["topics"].as_array().into_iter().flatten().take(5);
    out.insert(
        "topics".into(),
        topics.map(|t| json!({ "label": t["label"], "keywords": first(&t["keywords"], 6), "chunks": t["chunks"] })).collect(),
    );
    out.extend(o.get("noise_chunks").map(|n| ("noise".to_string(), n.clone())));
    out
}

#[derive(Debug, Serialize)]
pub struct Graph {
    pub n: usize,
    pub total: usize,
    pub points: Vec<[f64; 3]>,
    pub links: Vec<(usize, usize, f64)>,
    pub ids: Vec<usize>,
    pub grp: Vec<u32>,
    pub rooms: Vec<String>,
}

/// The brain's shape, for drawing it: an even sample of at most 500 points and the links between them.
pub fn graph(app: &App, cwd: &Path) -> anyhow::Result<Graph> {
    let one = app.brains.one(cwd);
    let _reading = one.reading();
    let d = dir(cwd);
    let xyz: Vec<f64> = numbers(&read(&d.join("xyz.f32"))?).into_iter().map(|b| f64::from(f32::from_bits(b))).collect();
    let total = xyz.len() / 3;
    let near = std::fs::read(d.join("knn.u32")).map(|b| numbers(&b)).unwrap_or_default();
    let like = std::fs::read(d.join("knn_cos.f16")).unwrap_or_default();
    let like: Vec<f64> = like.as_chunks().0.iter().map(|c| from_half(u16::from_le_bytes(*c))).collect();
    let k = near.len() / total.max(1);
    let step = if total > DRAWN { total as f64 / DRAWN as f64 } else { 1.0 };
    let ids: Vec<usize> = (0..total.min(DRAWN)).map(|i| (i as f64 * step) as usize).collect();
    let at: HashMap<usize, usize> = ids.iter().enumerate().map(|(i, p)| (*p, i)).collect();
    // each link once, whichever end it was found from (the Bun server lost those that only the later point had)
    let mut seen = HashSet::new();
    let mut links = Vec::new();
    for (a, i) in ids.iter().enumerate() {
        for j in i * k..(i + 1) * k {
            let Some(b) = near.get(j).and_then(|t| at.get(&(*t as usize))).copied() else { continue };
            if a != b && seen.insert((a.min(b), a.max(b))) {
                links.push((a.min(b), a.max(b), like.get(j).copied().unwrap_or(0.5)));
            }
        }
    }
    let (grp, rooms) = match Shelf::open(cwd) {
        Ok(s) => (ids.iter().map(|i| s.groups.get(*i).copied().unwrap_or(0)).collect(), s.rooms()),
        Err(_) => Default::default(),
    };
    Ok(Graph {
        n: ids.len(),
        total,
        points: ids.iter().map(|i| [xyz[i * 3], xyz[i * 3 + 1], xyz[i * 3 + 2]]).collect(),
        links,
        ids,
        grp,
        rooms,
    })
}

// half floats, as numpy wrote them into knn_cos.f16; every f16 is exact as an f64
fn from_half(v: u16) -> f64 {
    let (sign, e, m) = (if v & 0x8000 == 0 { 1.0 } else { -1.0 }, i32::from((v >> 10) & 0x1f), f64::from(v & 0x3ff) / 1024.0);
    match e {
        0 => sign * 2f64.powi(-14) * m,
        31 => 0.0,
        _ => sign * 2f64.powi(e - 15) * (1.0 + m),
    }
}
fn to_half(v: f32) -> u16 {
    let bits = v.clamp(0.0, 1.0).to_bits();
    let e = (bits >> 23) as i32 - 127 + 15;
    if e <= 0 { 0 } else { ((e as u16) << 10) | ((bits >> 13) & 0x3ff) as u16 }
}

#[derive(Debug, Serialize)]
pub struct Node {
    pub i: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub room: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
}

/// One passage of the map. `None`: past the end of its shard.
pub fn node(app: &App, cwd: &Path, i: f64) -> anyhow::Result<Option<Node>> {
    let one = app.brains.one(cwd);
    let _reading = one.reading();
    let mut s = Shelf::open(cwd)?;
    if i < 0.0 {
        read(&s.dir.join(format!("p/{}.json", (i / s.shard as f64).floor())))?;
    }
    if i < 0.0 || i.fract() != 0.0 {
        return Ok(None);
    }
    let i = i as usize;
    let at = i % s.shard;
    let Some(p) = s.shard(i / s.shard)?.get(at).cloned() else { return Ok(None) };
    let room = s.room(i).map(String::from);
    Ok(Some(Node { i, room, title: p.title().map(String::from), text: cut(&p.text(), 600).into(), at: p.day() }))
}

// ── what a turn was told ──

/// What goes to the engine with the turn: added to its system prompt.
pub fn recall_prompt(hits: &[Hit]) -> String {
    if hits.is_empty() {
        return String::new();
    }
    let mut out = vec![
        "## What you remember".to_string(),
        "These notes come from your own brain (your notes, searched for this message). Use them only where they help; quote numbers exactly."
            .to_string(),
    ];
    out.extend(hits.iter().map(|h| format!("### {} (score {:.2})\n{}", h.place, h.score, h.text)));
    out.join("\n\n")
}

/// What a session's bot remembered for one message.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Recalled {
    pub at: u64,
    /// the first 200 characters of the message
    pub prompt: String,
    pub ms: u64,
    pub hits: Vec<Hit>,
}

fn recall_file(app: &App, session: &str) -> DenPath {
    let id: String = session.chars().filter(|c| c.is_ascii_hexdigit() || *c == '-').collect();
    app.settings.data("recall").join(format!("{id}.jsonl"))
}

/// Kept with the session, so "Remembered N notes" is still there when the conversation is opened again. No hits: nothing to
/// keep. A line that cannot be written never ends a turn.
pub fn save_recall(app: &App, session: &str, prompt: &str, ms: u64, hits: &[Hit]) {
    if hits.is_empty() {
        return;
    }
    let hits = hits.iter().map(|h| Hit { text: cut(&h.text, 400).into(), ..h.clone() }).collect();
    let line = Recalled { at: now_ms(), prompt: cut(prompt, 200).into(), ms, hits };
    if let Err(e) = files::append_line(&recall_file(app, session), &line) {
        app.log.add("app.brain.error", Some(session), json!({ "error": e.to_string() }));
    }
}

/// The recalls of a session, in order.
pub fn load_recall(app: &App, session: &str) -> Vec<Recalled> {
    let text = files::read_text(&recall_file(app, session)).unwrap_or_default();
    text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seed(folder: &Path) -> build::Seed {
        build::Seed { name: "Mali".into(), folder: folder.into(), ..Default::default() }
    }
    fn write(folder: &Path, notes: &[(&str, &str)]) {
        for (p, t) in notes {
            files::write(&folder.join(p), t.as_bytes(), false).unwrap();
        }
    }
    const NOTES: [(&str, &str); 9] = [
        (
            "ψ/memory/deploy.md",
            "# Deploying the shop\nWe deploy the shop every Friday after the standup, from the release branch.\n\n## Rollback\nTo roll back a release, revert the merge commit and run the deploy again. It takes four minutes.",
        ),
        ("ψ/memory/bread.md", "# Sourdough\nFeed the starter twice a day. Bake at 230 degrees for forty minutes with steam in the oven."),
        ("ψ/memory/people.md", "# People\nAnn owns the bakery on River Street. Her brother Tom drives the delivery van on Tuesdays."),
        ("ψ/memory/rain.md", "# Rain gauge\nThe gauge on the roof reports every ten minutes. Battery changed in March."),
        ("ψ/th/แมว.md", "# แมวของร้าน\nแมวของร้านชื่อมะลิ ชอบนอนบนกล่องกระดาษหลังเคาน์เตอร์ และกินปลาทูตอนเช้า"),
        ("ψ/th/ราคา.md", "# ราคาขนมปัง\nขนมปังโฮลวีตก้อนละ 120 บาท ครัวซองต์ชิ้นละ 65 บาท ลูกค้าประจำลดสิบเปอร์เซ็นต์"),
        ("ψ/th/ย้อน.md", "# วิธีย้อนกลับเวอร์ชัน\nถ้าเว็บพังหลังอัปเดต ให้ย้อนกลับไปเวอร์ชันก่อนหน้า แล้วแจ้งทีมในห้องแชท"),
        ("ψ/th/น้ำท่วม.md", "# น้ำท่วมโกดัง\nเดือนตุลาคมน้ำท่วมโกดังสองครั้ง ย้ายแป้งและน้ำตาลขึ้นชั้นบนก่อนฝนมา"),
        ("README.md", "# Bakery bot\nThis folder holds the bot that answers the customers of the bakery on the web page."),
    ];

    #[tokio::test]
    async fn the_right_note_comes_first_in_english_and_thai() {
        let (app, d) = App::for_test();
        let f = d.path().join("mali");
        write(&f, &NOTES);
        let b = build::build(&app, seed(&f), |_| {}).await.unwrap();
        assert!(b.status.on && b.status.built, "{b:?}");
        assert_eq!(b.status.points, Some(json!(10)));
        for (q, want) in [
            ("How do we roll back a release?", "ψ/memory/deploy.md#rollback"),
            ("when do we deploy", "ψ/memory/deploy.md#deploying-the-shop"),
            ("What temperature do I bake the sourdough at?", "ψ/memory/bread.md#sourdough"),
            ("who drives the van", "ψ/memory/people.md#people"),
            ("which customers does the web page answer", "README.md#bakery-bot"),
            ("แมวชื่ออะไร", "ψ/th/แมว.md#แมวของร้าน"),
            ("ครัวซองต์ราคาเท่าไหร่", "ψ/th/ราคา.md#ราคาขนมปัง"),
            ("เว็บพังแล้วจะย้อนเวอร์ชันยังไงครับ", "ψ/th/ย้อน.md#วิธีย้อนกลับเวอร์ชัน"),
            ("น้ําท่วมเมื่อไหร่", "ψ/th/น้ำท่วม.md#น้ำท่วมโกดัง"),
            (
                "Hi! I was talking with a colleague this morning about the shop and she asked me whether there is some documented way to \
                 roll back a broken release quickly, because last week something went wrong and nobody knew which command to run",
                "ψ/memory/deploy.md#rollback",
            ),
        ] {
            let hits = search(&app, &f, q, 5).await.unwrap();
            let first = hits.first().unwrap_or_else(|| panic!("nothing for {q}"));
            assert_eq!(first.place, want, "{q}: {hits:?}");
            assert!(hits.iter().all(|h| h.score >= 0.25 && h.score <= 1.0) && hits.is_sorted_by(|a, b| a.score >= b.score), "{hits:?}");
        }
        for q in [
            "xyzzy plugh frobnicate",
            "กขฃคฅฆง ฮฬฟฝ",
            "ฟิสิกส์ควอนตัมของหลุมดำ",
            "quantum chromodynamics on a lattice",
            "ครับผม",
            "how are you today?",
            "?!",
            "",
        ] {
            assert_eq!(search(&app, &f, q, 5).await.unwrap(), [], "{q}");
        }
        // a folder below asks the same brain
        assert!(!search(&app, &f.join("ψ/memory"), "sourdough", 1).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_broken_brain_never_breaks_a_turn() {
        let (app, d) = App::for_test();
        let f = d.path().join("b");
        assert_eq!(search(&app, &f, "sourdough", 5).await.unwrap(), [], "no folder at all");
        write(&f, &NOTES);
        build::build(&app, seed(&f), |_| {}).await.unwrap();
        assert_eq!(search(&app, &f, "sourdough", 5).await.unwrap().len(), 1);
        for name in ["words.bin", "p/0.json", "grp.u32", "brain.json", "meta.json"] {
            std::fs::write(dir(&f).join(name), b"{ broken").unwrap();
            let fresh = App::new(app.settings.clone());
            for a in [&app, &fresh] {
                let hits = search(a, &f, "sourdough", 5).await.unwrap();
                assert!(hits.len() <= 1, "{name}");
                assert!(name != "words.bin" || hits.len() == 1, "the words are read from the texts again");
                let _ = (overview(a, &f), graph(a, &f), node(a, &f, 0.0), pending(a, &f), is_on(a, &f));
            }
        }
        assert!(!is_on(&app, &f));
    }

    #[test]
    fn a_slow_brain_holds_up_no_other() {
        let (app, d) = App::for_test();
        let run = tokio::runtime::Runtime::new().unwrap();
        let (a, b) = (d.path().join("a"), d.path().join("b"));
        for f in [&a, &b] {
            write(f, &NOTES);
            run.block_on(build::build(&app, seed(f), |_| {})).unwrap();
        }
        // `a` is being read or put in place, for as long as this lives
        let one = app.brains.one(&a);
        let (_files, _index) = (one.files.write().unwrap(), hold(&one.loaded));
        assert_eq!(run.block_on(search(&app, &b, "sourdough", 5)).unwrap().len(), 1);
        // more brains than are kept: the one in use stays the same one
        for i in 0..KEPT * 2 {
            app.brains.one(&d.path().join(i.to_string()));
        }
        assert!(Arc::ptr_eq(&one, &app.brains.one(&a)) && hold(&app.brains.0.kept).len() <= KEPT + 1);
    }

    #[tokio::test]
    async fn a_brain_maw_brain_built_still_answers() {
        let (app, d) = App::for_test();
        let f = d.path().join("old");
        let at = 1_767_312_000_000u64; // 2026-01-02
        write(
            &f,
            &[
                (".brain/brain.json", r#"{"name":"alpha","inputs":["ψ"],"last_build":{"built":"2026-01-03T09:30:00+0700","points":2}}"#),
                (".brain/meta.json", r##"{"n":2,"shard":64,"groups":[{"title":"#notes"}]}"##),
                (
                    ".brain/p/0.json",
                    &format!(
                        r#"[[{at},{at},null,[[{at},"rollback","How we roll back a release.",0]]],[{at},{at},null,[[{at},"cat","The cat is called Mali.",0]]]]"#
                    ),
                ),
                ("ψ/new.md", "written after the build"),
            ],
        );
        std::fs::write(dir(&f).join("grp.u32"), [0u8; 8]).unwrap();
        assert!(is_on(&app, &f));
        let hits = search(&app, &f, "how is the cat called?", 5).await.unwrap();
        assert_eq!((hits[0].place.as_str(), hits[0].text.as_str()), ("alpha · #notes · 2026-01-02 · #1", "The cat is called Mali."));
        assert_eq!(pending(&app, &f), Some(Pending { pending: 1, newest: Some("ψ/new.md".into()) }));
        let n = node(&app, &f, 0.0).unwrap().unwrap();
        assert_eq!((n.room.as_deref(), n.title.as_deref(), n.at.as_deref()), (Some("#notes"), Some("rollback"), Some("2026-01-02")));
        assert!(node(&app, &f, 5.0).unwrap().is_none());
    }

    #[tokio::test]
    async fn a_build_leaves_the_repository_alone_and_can_be_stopped() {
        let (app, d) = App::for_test();
        let f = d.path().join("repo");
        write(&f, &[("README.md", "# A tool\nIt counts the lines of a file and prints the number of them.")]);
        let b = build::build(&app, seed(&f), |_| {}).await.unwrap();
        let mut names: Vec<_> = std::fs::read_dir(&f).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        assert_eq!(names, [".brain", "README.md"], "no ψ/ was made in it");
        assert!(std::fs::read_to_string(f.join(".brain/.gitignore")).unwrap().contains("\n*\n"));
        assert!(b.status.points.unwrap().as_u64().unwrap() > 1, "where it comes from is its first memory");
        assert_eq!(pending(&app, &f).unwrap().pending, 0);
        assert!(!search(&app, &f, "what is my folder", 3).await.unwrap().is_empty());

        // what a build left that was killed goes with the next one
        let left = dir(&f).join("new-0123");
        std::fs::create_dir_all(left.join("p")).unwrap();
        build::build(&app, seed(&f), |_| {}).await.unwrap();
        assert!(!left.exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(dir(&f)).unwrap().permissions().mode() & 0o777, 0o700, "it holds the notes' text");
        }

        // a second build of the same folder is refused while one runs; a stopped one leaves the old brain as it was
        let (a2, f2) = (app.clone(), f.clone());
        let e = build::build(&app, seed(&f), move |l| {
            if l.starts_with("scan: ") {
                assert!(build::stop(&a2, &f2));
            }
        })
        .await
        .unwrap_err();
        assert_eq!(e.to_string(), "the build was stopped");
        assert!(!build::stop(&app, &f), "nothing runs now");
        assert!(is_on(&app, &f));
        assert!(std::fs::read_dir(dir(&f)).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().starts_with("new-")));

        let (go, wait) = std::sync::mpsc::channel::<()>();
        let (begun, started) = tokio::sync::oneshot::channel();
        let (a2, s2) = (app.clone(), seed(&f));
        let mut begun = Some(begun);
        let first = tokio::spawn(async move {
            build::build(&a2, s2, move |_| {
                if let Some(b) = begun.take() {
                    let _ = b.send(());
                    let _ = wait.recv();
                }
            })
            .await
        });
        started.await.unwrap();
        let e = build::build(&app, seed(&f), |_| {}).await.unwrap_err();
        assert!(e.to_string().contains("being built right now"), "{e}");
        go.send(()).unwrap();
        first.await.unwrap().unwrap();
    }

    #[test]
    fn on_and_off_keeps_the_rest_of_the_file() {
        let (app, d) = App::for_test();
        let f = d.path().join("x");
        assert!(set_on(&f, true).is_err() && !f.exists(), "a folder that is not there is not made");
        write(&f, &[(".purrbot/bot.json", r#"{"engine":"omp"}"#), (".brain/brain.json", r#"{"last_build":{"points":3}}"#)]);
        assert!(is_on(&app, &f));
        assert!(!set_on(&f, false).unwrap().on);
        assert_eq!(files::read_json::<Value>(&bot_file(&f)), json!({ "engine": "omp", "brain": false }));
        assert!(set_on(&f, true).unwrap().on);
        std::fs::write(bot_file(&f), "{ oops").unwrap();
        assert!(set_on(&f, true).is_err());
        assert_eq!(std::fs::read_to_string(bot_file(&f)).unwrap(), "{ oops");
    }

    #[test]
    fn recalls_are_kept_with_the_session() {
        let (app, _d) = App::for_test();
        let id = "11111111-2222-3333-4444-555555555555";
        let hit = Hit { place: "ψ/a.md".into(), score: 0.5, text: "ก".repeat(500) };
        save_recall(&app, id, "nothing", 3, &[]);
        assert!(load_recall(&app, id).is_empty());
        save_recall(&app, &format!("../{id}"), &"x".repeat(300), 12, &[hit]);
        let r = load_recall(&app, id);
        assert_eq!((r.len(), r[0].prompt.len(), r[0].ms, r[0].hits[0].text.chars().count()), (1, 200, 12, 400));
        assert!(recall_prompt(&r[0].hits).contains("### ψ/a.md (score 0.50)\nก"));
        assert_eq!(recall_prompt(&[]), "");
    }

    #[test]
    fn small_things() {
        assert_eq!((cut("abc", 2), cut("a😀b", 2), cut("a😀b", 3), cut("a", 9)), ("ab", "a", "a😀", "a"));
        for v in [0.0f32, 0.25, 0.5, 0.731, 1.0] {
            assert!((from_half(to_half(v)) - f64::from(v)).abs() < 0.001);
        }
    }

    /// How fast a search is: `cargo test -p purrclaws brain_speed -- --ignored --nocapture`
    #[tokio::test]
    #[ignore = "a measurement"]
    async fn brain_speed() {
        let (app, d) = App::for_test();
        let f = d.path().join("big");
        let words: Vec<String> = (0..20_000u32).map(|i| format!("w{}", i.wrapping_mul(2_654_435_761) % 1_000_003)).collect();
        let thai = ["ย้อนกลับ", "ขนมปัง", "แมว", "โกดัง", "น้ำท่วม", "ราคา", "ลูกค้า", "เวอร์ชัน", "ประชุม", "เซิร์ฟเวอร์"];
        let mut r = 7u64;
        let mut die = |n: usize| {
            r = r.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (r >> 33) as usize % n
        };
        for n in 0..400 {
            let mut t = String::new();
            for s in 0..50 {
                t += &format!("\n## Part {n} {s}\n");
                for _ in 0..80 {
                    // some words are everywhere, most are rare, as in real text
                    let (a, b) = (die(20_000), die(20_000));
                    t += &words[a * b / 20_000];
                    t.push(' ');
                }
                t += &(0..12).map(|_| thai[die(10)]).collect::<String>();
            }
            files::write(&f.join(format!("ψ/r{}/n{n}.md", n % 12)), t.as_bytes(), false).unwrap();
        }
        let t = Instant::now();
        let mut at = Instant::now();
        let b = build::build(&app, seed(&f), move |l| {
            if !l.starts_with("scan: ψ") {
                println!("{:6} ms  {l}", at.elapsed().as_millis());
                at = Instant::now();
            }
        })
        .await
        .unwrap();
        println!("built {} passages in {} ms", b.status.points.unwrap(), t.elapsed().as_millis());
        let app = App::new(app.settings.clone());
        let long = words[..150].join(" ");
        for q in ["w5 ราคาขนมปัง", &long, &long, "w5 ราคาขนมปัง", "น้ำท่วมโกดังเมื่อไหร่", "Part 77 12"]
        {
            let mut ms: Vec<u128> = Vec::new();
            for _ in 0..20 {
                let t = Instant::now();
                search(&app, &f, q, 5).await.unwrap();
                ms.push(t.elapsed().as_micros());
            }
            let first = ms[0];
            ms.sort_unstable();
            println!("{:>5} chars: first {first} µs, middle {} µs, slowest {} µs", q.chars().count(), ms[10], ms[19]);
        }
    }
}
