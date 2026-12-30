//! Building a brain: read the notes, cut them, index the words, find the links, lay out the map, then put all files in
//! place at once. Synchronous on purpose: it runs on a thread of its own and says each step as a line, in the words the
//! page's build scene listens for (`scan: …`, `N chunks from`, `words:`, `layout:`, `links:`).

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use serde::Serialize;
use serde_json::{Map, Value, json};

use super::index::{Doc, Index};
use super::notes::{self, Note, PSI, Passage};
use super::{Brains, Status, dir, go_on, hold, map, object, status, to_half};
use crate::App;
use crate::core::debug::now_ms;
use crate::core::files;

const SHARD: usize = 64;
/// Text read into one brain. All of it is in memory while the brain is built (measured: 460 MB at the most), beside the turns.
const MOST: u64 = 96 << 20;
/// the folder a build writes into until it is finished
const UNFINISHED: &str = "new-";

/// What a build is told about the bot and its team.
#[derive(Debug, Clone, Default)]
pub struct Seed {
    pub name: String,
    pub title: Option<String>,
    pub folder: PathBuf,
    pub model: Option<String>,
    pub team: Option<String>,
    /// name and title
    pub mates: Vec<(String, Option<String>)>,
}

#[derive(Debug, Serialize)]
pub struct Built {
    #[serde(flatten)]
    pub status: Status,
    pub log: Vec<String>,
}

/// One build of a folder at a time; the place is free again when this is dropped.
struct Turnstile {
    brains: Brains,
    key: PathBuf,
    stop: Arc<AtomicBool>,
}
impl Turnstile {
    fn enter(brains: &Brains, folder: &Path) -> anyhow::Result<Self> {
        let key = std::fs::canonicalize(folder).unwrap_or_else(|_| folder.into());
        let mut b = hold(&brains.0.building);
        anyhow::ensure!(!b.contains_key(&key), "this brain is being built right now: wait for it, or stop it first");
        let stop = Arc::new(AtomicBool::new(false));
        b.insert(key.clone(), stop.clone());
        drop(b);
        Ok(Self { brains: brains.clone(), key, stop })
    }
}
impl Drop for Turnstile {
    fn drop(&mut self) {
        hold(&self.brains.0.building).remove(&self.key);
    }
}

/// End the build of this folder, if one runs. What was built before stays as it was.
pub fn stop(app: &App, folder: &Path) -> bool {
    let key = std::fs::canonicalize(folder).unwrap_or_else(|_| folder.into());
    hold(&app.brains.0.building).get(&key).map(|s| s.store(true, Ordering::Relaxed)).is_some()
}

/// End every build: the server is going down, and it would wait for them.
pub fn stop_all(app: &App) {
    hold(&app.brains.0.building).values().for_each(|s| s.store(true, Ordering::Relaxed));
}

/// Build on a thread that may take its time. `say` gets every line as it happens.
pub async fn build(app: &Arc<App>, seed: Seed, say: impl FnMut(&str) + Send + 'static) -> anyhow::Result<Built> {
    let app = app.clone();
    let repos = crate::workspaces::repos::list(&app).await;
    tokio::task::spawn_blocking(move || {
        let t = Instant::now();
        let folder = seed.folder.clone();
        let done = now(&app, &seed, &repos.repos, say);
        let mut row = json!({ "folder": folder, "code": i32::from(done.is_err()), "ms": t.elapsed().as_millis() as u64 });
        if let Err(e) = &done {
            row["error"] = json!(e.to_string());
        }
        app.log.add("app.brain.build", None, row);
        done
    })
    .await
    .map_err(|_| anyhow::anyhow!("the build broke off: see the server's log"))?
}

fn now(app: &App, seed: &Seed, repos: &[String], mut say: impl FnMut(&str)) -> anyhow::Result<Built> {
    let folder = &seed.folder;
    anyhow::ensure!(folder.is_dir(), "this bot's folder is not on this machine: {}", folder.display());
    let turn = Turnstile::enter(&app.brains, folder)?;
    let stop = &*turn.stop;
    let t = Instant::now();
    let mut log: Vec<String> = Vec::new();

    // where the notes are
    let sources = notes::sources(repos, folder, &seed.name, stop);
    for (i, s) in sources.iter().enumerate() {
        say(&format!("source {} {}  ({} notes, {})", if i == 0 { "✓" } else { "·" }, s.path.display(), commas(s.notes), human(s.bytes)));
    }
    let elsewhere = sources.first().filter(|s| s.notes > 3 && s.repo != *folder);
    let mut inputs: Vec<String> = match elsewhere {
        Some(s) => vec![s.path.to_string_lossy().into_owned()],
        None if folder.join(PSI).is_dir() => vec![PSI.into()],
        None => vec![],
    };
    inputs.push(".".into());
    if elsewhere.is_none() {
        inputs.extend(write_origin(seed, stop)?);
    }
    say(&match elsewhere {
        Some(s) => format!("reading the real notes at {}", s.path.display()),
        None => format!("reading {}", folder.display()),
    });

    let read_ms = now_ms();
    let mut found: Vec<Note> = inputs.iter().flat_map(|i| notes::of_input(folder, i, stop)).collect();
    let mut seen = BTreeSet::new();
    found.retain(|n| seen.insert(n.path.clone()));
    let left_out = notes::newest(&mut found, MOST);
    if left_out > 0 {
        let line = format!(
            "more than {}: the newest {} notes are read, {} older ones are left out",
            human(MOST),
            commas(found.len()),
            commas(left_out)
        );
        say(&line);
        log.push(line);
    }
    for (i, n) in found.iter().enumerate().filter(|(i, _)| *i < 400 || (i + 1) % 100 == 0) {
        go_on(stop)?;
        say(&format!("scan: {}", if i < 400 { n.place.clone() } else { format!("{} … {}", i + 1, n.place) }));
    }
    say(&format!("scan: {} markdown files and texts", found.len()));

    // cut into passages; the rooms are the folders
    let (mut rooms, mut room_ids): (Vec<String>, HashMap<String, u32>) = Default::default();
    let mut all: Vec<(Passage, u64, u32)> = Vec::new();
    for n in &found {
        go_on(stop)?;
        let Some(text) = notes::text_of(n) else { continue };
        let day = notes::day_of(n, &text);
        for p in notes::passages(n, &text) {
            let room = *room_ids.entry(n.room.clone()).or_insert_with(|| {
                rooms.push(format!("#{}", n.room));
                rooms.len() as u32 - 1
            });
            all.push((p, day, room));
        }
    }
    anyhow::ensure!(!all.is_empty(), "only 0 chunks: this bot has almost no notes yet. Talk to it, or awaken it, and build again.");
    let line = format!("{}: {} chunks from {} notes", seed.name, all.len(), found.len());
    say(&line);
    log.push(line);

    let docs: Vec<Doc> = all.iter().map(|(p, ..)| Doc { title: title_of(p).into(), text: p.text.as_str().into() }).collect();
    let index = Index::build(&docs, stop)?;
    say(&format!("words: {} different ones indexed", commas(index.word_count())));
    let near = map::near(&index, stop)?;
    say(&format!("layout: placing {} memories in space", commas(all.len())));
    let room: Vec<u32> = all.iter().map(|a| a.2).collect();
    let places = map::places(&near, &room, rooms.len(), stop)?;
    let topics = map::topics(&index, &near);

    // links and how much they stay inside a room
    let mut unique = BTreeSet::new();
    let (mut links, mut inside) = (0usize, 0usize);
    for (a, list) in near.iter().enumerate() {
        for (b, _) in list.iter().take(map::LINKS) {
            links += 1;
            inside += usize::from(room[a] == room[*b as usize]);
            unique.insert((a.min(*b as usize), a.max(*b as usize)));
        }
    }
    let mut in_room = vec![0usize; rooms.len()];
    room.iter().for_each(|r| in_room[*r as usize] += 1);
    let share = |n: f64| (n * 1000.0).round() / 1000.0;
    let same = share(inside as f64 / links.max(1) as f64);
    let random = share(in_room.iter().map(|n| (*n as f64 / all.len() as f64).powi(2)).sum());
    say(&format!("links: {} by shared words, same room {same} (random {random})", commas(unique.len())));
    let line = format!("insight: {} topics, {} chunks in no topic", topics.count, topics.alone);
    say(&line);
    log.push(line);

    let days: BTreeSet<String> =
        all.iter().filter_map(|a| Some(chrono::DateTime::from_timestamp_millis(a.1 as i64)?.format("%Y-%m-%d").to_string())).collect();
    let mut top: Vec<(&String, usize)> = rooms.iter().zip(in_room.iter().copied()).collect();
    top.sort_by_key(|r| std::cmp::Reverse(r.1));
    let counts = json!({
        "points": all.len(), "rooms": rooms.len(), "messages": found.len(), "links_unique": unique.len(),
        "total_seconds": (t.elapsed().as_secs_f64() * 10.0).ceil() / 10.0,
    });
    let built = chrono::Local::now().format("%Y-%m-%dT%H:%M:%S%z").to_string();
    let stats = json!({ "links_same_room": same, "random_same_room": random });
    let meta = json!({
        "n": all.len(), "k": map::LINKS, "shard": SHARD, "counts": counts, "stats": stats, "model": "word index (BM25)",
        "groups": rooms.iter().zip(&in_room).map(|(t, n)| json!({ "title": t, "points": n })).collect::<Vec<_>>(),
        "built": built, "read_ms": read_ms,
    });
    let insight = json!({
        "overview": {
            "built": built, "counts": counts, "stats": stats, "first_day": days.first(), "last_day": days.last(), "active_days": days.len(),
            "top_rooms_by_chunks": top.iter().take(10).collect::<Vec<_>>(), "topics": topics.count, "noise_chunks": topics.alone,
        },
        "topics": topics.top.iter().enumerate().map(|(i, t)| json!({
            "id": i, "label": t.words.iter().take(3).cloned().collect::<Vec<_>>().join(" · "), "keywords": t.words, "chunks": t.passages,
        })).collect::<Vec<_>>(),
    });

    // everything beside the old files first; then it takes their place while nobody reads
    let home = dir(folder);
    make_home(&home)?;
    let new = home.join(format!("{UNFINISHED}{}", uuid::Uuid::new_v4().simple()));
    let sweep = Sweep(&new);
    std::fs::create_dir_all(new.join("p"))?;
    for (s, part) in all.chunks(SHARD).enumerate() {
        go_on(stop)?;
        let rows: Vec<Value> = part.iter().map(|(p, at, _)| json!([at, at, p.place, [[at, p.title, p.text, 0]]])).collect();
        std::fs::write(new.join(format!("p/{s}.json")), serde_json::to_vec(&rows)?)?;
    }
    let floats: Vec<u8> = places.iter().flatten().flat_map(|c| c.to_le_bytes()).collect();
    // a passage with fewer neighbours points at itself: no line is drawn for that
    let link = |a: usize, j: usize| near[a].get(j).copied().unwrap_or((a as u32, 0.0));
    let pairs = || (0..all.len()).flat_map(|a| (0..map::LINKS).map(move |j| (a, j)));
    std::fs::write(new.join("xyz.f32"), floats)?;
    std::fs::write(new.join("grp.u32"), room.iter().flat_map(|r| r.to_le_bytes()).collect::<Vec<u8>>())?;
    std::fs::write(new.join("knn.u32"), pairs().flat_map(|(a, j)| link(a, j).0.to_le_bytes()).collect::<Vec<u8>>())?;
    std::fs::write(new.join("knn_cos.f16"), pairs().flat_map(|(a, j)| to_half(link(a, j).1).to_le_bytes()).collect::<Vec<u8>>())?;
    std::fs::write(new.join("words.bin"), index.to_bytes(read_ms))?;
    std::fs::write(new.join("insight.json"), serde_json::to_vec(&insight)?)?;
    std::fs::write(new.join("meta.json"), serde_json::to_vec(&meta)?)?;
    let mut brain: Map<String, Value> = object(&home.join("brain.json"));
    brain.insert("name".into(), json!(seed.name));
    if !brain.contains_key("created") {
        brain.insert("created".into(), json!(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)));
    }
    brain.insert("inputs".into(), json!(inputs));
    let mut last = Map::from_iter([("built".to_string(), json!(built)), ("read_ms".to_string(), json!(read_ms))]);
    last.extend(counts.as_object().cloned().unwrap_or_default());
    brain.insert("last_build".into(), Value::Object(last));
    go_on(stop)?;
    {
        let one = app.brains.one(folder);
        let _alone = one.files.write().unwrap_or_else(|p| p.into_inner());
        // what only maw brain writes belongs to the old map
        for old in ["vec.i8", "sep.f32", "sep.json", "topic.u16", "src.u8", "gld.u8", "mon.u16", "t0.u32"] {
            let _ = std::fs::remove_file(home.join(old));
        }
        if home.join("p").exists() {
            std::fs::rename(home.join("p"), new.join("old"))?;
        }
        for f in ["p", "xyz.f32", "grp.u32", "knn.u32", "knn_cos.f16", "words.bin", "insight.json", "meta.json"] {
            std::fs::rename(new.join(f), home.join(f))?;
        }
        files::write_json(&home.join("brain.json"), &brain)?;
    }
    drop(sweep);
    hold(&app.brains.0.pending).remove(folder);
    let line = format!("brain -> {}", home.display());
    say(&line);
    log.push(line);
    Ok(Built { status: status(folder), log })
}

/// The brain's own folder: it holds the notes' text, so nobody else reads it and git leaves all of it alone. What a build
/// left there that was cut off by a kill or a power cut goes: only one build of a folder runs at a time, and it is this one.
fn make_home(home: &Path) -> anyhow::Result<()> {
    if !home.exists() {
        std::fs::create_dir_all(home).map_err(|e| anyhow::anyhow!("cannot make {}: {e}", home.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(home, std::fs::Permissions::from_mode(0o700))?;
        }
    }
    for e in std::fs::read_dir(home)?.flatten().filter(|e| e.file_name().to_string_lossy().starts_with(UNFINISHED)) {
        let _ = std::fs::remove_dir_all(e.path());
    }
    if !home.join(".gitignore").exists() {
        files::write(&home.join(".gitignore"), b"# a built brain holds your notes' text: it is not for git\n*\n", false)?;
    }
    Ok(())
}

/// Takes the unfinished files away, however the build ends.
struct Sweep<'a>(&'a Path);
impl Drop for Sweep<'_> {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.0);
    }
}

/// A passage's name for the index: its heading and the words of its path.
fn title_of(p: &Passage) -> String {
    let file = p.place.split('#').next().unwrap_or_default();
    let stem = file.rsplit('/').next().unwrap_or(file);
    let stem = stem.rsplit_once('.').map_or(stem, |s| s.0);
    if p.title == stem { stem.to_string() } else { format!("{} {stem}", p.title) }
}

/// A newborn has hardly a note, so where it comes from is its first memory: a section for each fact and each teammate.
/// Only when there are at most three notes, never over a file that is there, and only in the bot's own folder: in its ψ/, or
/// in `.brain/` when it has none (a repository gets no new file nobody asked for). Answers the input to read, if it is an
/// extra one.
fn write_origin(seed: &Seed, stop: &AtomicBool) -> anyhow::Result<Option<String>> {
    let aside = ".brain/origin.md";
    let own = seed.folder.join(PSI);
    let has_psi = own.is_dir();
    let file = if has_psi { own.join("memory/origin.md") } else { seed.folder.join(aside) };
    let extra = || (!has_psi).then(|| aside.to_string());
    if file.exists() {
        return Ok(extra());
    }
    let notes = [PSI, "."].iter().map(|i| notes::of_input(&seed.folder, i, stop).len()).sum::<usize>();
    if notes > 3 {
        return Ok(None);
    }
    if !has_psi {
        make_home(&dir(&seed.folder))?;
    }
    let Seed { name, title, folder, model, team, mates } = seed;
    let mut l = vec![
        format!("# Where {name} comes from"),
        "## Made by purrclaws".into(),
        format!("purrclaws created {name} on {} and ran its awakening in this folder.", chrono::Utc::now().format("%Y-%m-%d")),
        "## My folder".into(),
        format!("I live in {}. My sessions start here, and my memory is the ψ folder here.", folder.display()),
        "## My job".into(),
        title.as_ref().map_or("My job is written in my soul (ψ/memory/resonance).".into(), |t| format!("My title is {t}.")),
        "## My model".into(),
        format!("I run on {}.", model.as_ref().map_or("the default model chosen in purrclaws".into(), |m| format!("the {m} model"))),
        "## My brain".into(),
        "My notes are searchable. Before a chat turn purrclaws looks up what I already know and gives it to me.".into(),
    ];
    if let Some(t) = team {
        l.extend(["## My team".into(), format!("I am part of {t}.")]);
    }
    for (m, title) in mates {
        l.extend([
            format!("## Teammate: {m}"),
            format!("{m} {}.", title.as_ref().map_or("is on my team".into(), |t| format!("works as {t}"))),
        ]);
    }
    files::write(&file, (l.join("\n") + "\n").as_bytes(), false)?;
    Ok(extra())
}

fn commas(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}
fn human(b: u64) -> String {
    match b as f64 {
        b if b > 1e9 => format!("{:.1} GB", b / 1e9),
        b if b > 1e6 => format!("{:.1} MB", b / 1e6),
        b => format!("{} KB", (b / 1e3).round()),
    }
}
