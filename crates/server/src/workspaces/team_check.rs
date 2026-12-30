//! Before a dropped file becomes a workspace: what kind it is and what is wrong with it, the way a compiler says it.
//! Errors stop the import, warnings do not. Four shapes come in:
//!
//! - a team file (YAML: defaults, teams, bots)
//! - an OpenBot agent import (openbot-import.json, or a zip that holds it)
//! - a zip that holds ONE team file: it is unpacked next to the upload and checked as YAML
//! - a charter: a folder with `teams/<team>.yaml` and `oracles/<name>/config.yaml` (`teams`)

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::{Map, Value};

use super::member::{engine_problem, label};
use super::yaml::{self, js, len16, truthy};
use super::{store::SOUL_MAX, teams};
use crate::App;
use crate::core::files;
use crate::engines;
use crate::sessions::keep::{Sleep, quiet_of, sleep_of};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Line {
    /// error | warning
    pub level: &'static str,
    #[serde(rename = "where")]
    pub at: String,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Check {
    /// what to import it as (fleet, openbot, charter); none when nothing in it can be imported
    #[serde(rename = "type")]
    pub kind: Option<&'static str>,
    /// the file to import (for a zip with a team file in it: the unpacked YAML)
    pub path: String,
    /// the zip it came out of
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    pub bots: usize,
    pub teams: usize,
    pub lines: Vec<Line>,
    /// no errors
    pub ok: bool,
}

impl Check {
    fn err(&mut self, at: impl Into<String>, text: impl Into<String>) {
        self.lines.push(Line { level: "error", at: at.into(), text: text.into() });
    }
    fn warn(&mut self, at: impl Into<String>, text: impl Into<String>) {
        self.lines.push(Line { level: "warning", at: at.into(), text: text.into() });
    }
    /// The errors in one sentence, for a caller that cannot go on.
    pub fn errors(&self) -> Option<String> {
        self.say(|l| l.level == "error")
    }
    /// All of it in one sentence.
    pub fn words(&self) -> Option<String> {
        self.say(|_| true)
    }
    fn say(&self, which: impl Fn(&Line) -> bool) -> Option<String> {
        let all: Vec<String> = self.lines.iter().filter(|l| which(l)).map(|l| format!("{}: {}", l.at, l.text)).collect();
        (!all.is_empty()).then(|| all.join("; "))
    }
}

// the keys an import reads; anything else is ignored there, so it is a warning here
const BOT_KEYS: [&str; 12] = ["name", "title", "aliases", "team", "chief", "soul", "engine", "model", "cwd", "session", "sleep", "quiet"];
const TOP_KEYS: [&str; 4] = ["defaults", "teams", "bots", "version"];
const DEFAULT_KEYS: [&str; 6] = ["team", "session", "sleep", "quiet", "engine", "model"];
/// a zip may not unpack to more than a team file may be
const MAX: u64 = teams::FILE_MAX;

/// `path` with `~`; `team`: of a charter, only this one is checked.
pub fn check(app: &App, input: &str, team: Option<&str>) -> Check {
    let path = match input.strip_prefix('~') {
        Some(rest) => format!("{}{rest}", app.settings.home.display()),
        None => input.to_string(),
    };
    let mut out = Check { path: path.clone(), ..Default::default() };
    let file = Path::new(&path);
    match std::fs::metadata(file) {
        Err(_) => out.err("file", format!("not found: {path}")),
        Ok(m) if !m.is_dir() && !m.is_file() => out.err("file", format!("not a file: {path}")),
        Ok(m) if m.is_dir() => charter(app, &path, team, &mut out),
        Ok(m) if m.len() > 64 << 20 => out.err("file", "too large for a team file"),
        Ok(_) => one_file(app, file, &mut out),
    }
    out.ok = out.kind.is_some() && !out.lines.iter().any(|l| l.level == "error");
    out
}

fn base(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}
fn is_yaml(name: &str) -> bool {
    let n = name.to_lowercase();
    n.ends_with(".yaml") || n.ends_with(".yml")
}

fn one_file(app: &App, file: &Path, out: &mut Check) {
    let name = base(&out.path).to_string();
    let lower = name.to_lowercase();
    if lower.ends_with(".zip") {
        return zip_file(app, file, out);
    }
    if lower.ends_with(".json") || is_yaml(&lower) {
        return match files::read_small(file, MAX) {
            Err(e) => out.err("file", format!("could not be read: {e}")),
            Ok(b) if lower.ends_with(".json") => openbot(&b, out),
            Ok(b) => fleet(app, &String::from_utf8_lossy(&b), &name, out),
        };
    }
    out.err("file", "not a team file: drop a .yaml team file, an OpenBot .zip / .json, or a zip with one team file");
}

/// One file out of a zip; none when it is no zip or has no such file.
pub fn unzip(zip: &Path, name: &str) -> Option<Vec<u8>> {
    let mut z = zip::ZipArchive::new(std::fs::File::open(zip).ok()?).ok()?;
    let mut data = Vec::new();
    z.by_name(name).ok()?.take(MAX).read_to_end(&mut data).ok()?;
    Some(data)
}
fn unzip_list(zip: &Path) -> Vec<String> {
    let Some(z) = std::fs::File::open(zip).ok().and_then(|f| zip::ZipArchive::new(f).ok()) else { return vec![] };
    let mut names: Vec<(usize, String)> = z.file_names().filter_map(|n| Some((z.index_for_name(n)?, n.trim().to_string()))).collect();
    names.sort();
    let real = |n: &String| !n.is_empty() && !n.ends_with('/') && !n.starts_with("__MACOSX/") && !base(n).starts_with("._");
    names.into_iter().map(|(_, n)| n).filter(real).collect()
}

fn zip_file(app: &App, file: &Path, out: &mut Check) {
    let names = unzip_list(file);
    if names.is_empty() {
        return out.err("zip", "not a zip, or an empty one");
    }
    if names.iter().any(|n| n == "openbot-import.json") {
        return openbot(&unzip(file, "openbot-import.json").unwrap_or_default(), out);
    }
    let yamls: Vec<&String> = names.iter().filter(|n| is_yaml(n)).collect();
    if yamls.is_empty() {
        let more = if names.len() > 6 { " …" } else { "" };
        return out.err(
            "zip",
            format!("no openbot-import.json and no team file (.yaml) inside: {}{more}", names[..names.len().min(6)].join(", ")),
        );
    }
    // one team file per zip; with several, the one at the top (or named team.yaml) when that is clear
    let named = |n: &&&String| ["team.yaml", "team.yml"].contains(&base(n).to_lowercase().as_str());
    let top: Vec<&&String> = yamls.iter().filter(|n| !n.contains('/')).collect();
    let pick = match (yamls.as_slice(), yamls.iter().find(named), top.as_slice()) {
        ([one], _, _) => *one,
        (_, Some(n), _) => *n,
        (_, _, [one]) => **one,
        _ => {
            let all: Vec<&str> = yamls.iter().map(|s| s.as_str()).collect();
            return out.err("zip", format!("{} team files inside ({}); zip one, or name it team.yaml", all.len(), all.join(", ")));
        }
    };
    let data = unzip(file, pick).unwrap_or_default();
    let zip_name = base(&out.path);
    let dir = file.with_file_name(format!("{}-unzipped", &zip_name[..zip_name.len() - 4]));
    let to = dir.join(base(pick));
    if let Err(e) = files::write(&to, &data, false) {
        return out.err("zip", format!("could not unpack {pick}: {e}"));
    }
    out.from = Some(std::mem::replace(&mut out.path, to.to_string_lossy().into_owned()));
    if yamls.len() > 1 {
        out.warn("zip", format!("{} YAML files inside; checked {pick}", yamls.len()));
    }
    fleet(app, &String::from_utf8_lossy(&data), pick, out);
}

// what one place in a file says about how somebody runs (`at` names a key there): a word it cannot be is an error
fn words(app: &App, o: &Value, at: &dyn Fn(&str) -> String, out: &mut Check) {
    if let Some(e) = engine_problem(app, &o["engine"]) {
        out.err(at("engine"), e);
    }
    if let Some(s) = o.get("sleep").filter(|s| sleep_of(s).is_none()) {
        out.err(at("sleep"), format!("\"{}\" is not adhoc, short or longrun", js(s)));
    }
    if let Some(q) = o.get("quiet").filter(|q| quiet_of(q).is_none()) {
        out.err(at("quiet"), format!("\"{}\" is not minutes (240, \"90m\", \"4h\")", js(q)));
    }
}

// what a member ends up with, its team's defaults included: a model of another kind of engine, and a long run on an engine
// that has no terminal of its own, do not do what the file says
fn fit(app: &App, engine: &Value, model: Option<&str>, sleep: Option<Sleep>, at: &dyn Fn(&str) -> String, out: &mut Check) {
    if engine_problem(app, engine).is_some() {
        return;
    }
    let engine = engine.as_str().filter(|e| !e.is_empty());
    let on = label(app, engine);
    if let Some(m) = model.filter(|m| !m.is_empty() && (!m.contains('/') || m.starts_with("claude/") || m.starts_with("codex/"))) {
        out.warn(at("model"), format!("\"{m}\" is not a model of {on}, which takes provider/id (zai/glm-5.4); it runs on the default"));
    }
    let id = engine.map(String::from).unwrap_or_else(|| engines::default_id(app));
    let stays = app.engines.get(&id).is_none_or(|e| e.terminal(Path::new("/"), None, None).is_some());
    if sleep == Some(Sleep::Longrun) && !stays {
        out.warn(
            at("sleep"),
            format!("longrun keeps an engine open in a herdr pane; {on} has no terminal, so this member wakes for each message"),
        );
    }
}

fn too_long(soul: &str) -> Option<String> {
    let n = len16(soul);
    (n > SOUL_MAX).then(|| format!("{n} characters; cut to {SOUL_MAX}"))
}

enum Doc {
    Map(Value),
    Bad(String),
    /// a link to a file this machine does not have is no mistake of the charter
    Missing(&'static str),
}
// one file's YAML. A file with nothing in it yet, or with comments only, says nothing: every key of a member is optional
fn doc(path: PathBuf) -> Doc {
    match files::read_small(&path, MAX) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Doc::Missing("is a link to a file that is not on this machine"),
        Err(e) => Doc::Bad(format!("could not be read: {e}")),
        Ok(b) => match yaml::parse(&String::from_utf8_lossy(&b)) {
            Err(e) => Doc::Bad(format!("YAML does not parse: {e}")),
            Ok(Value::Null) => Doc::Map(Value::Object(Map::new())),
            Ok(v) if v.is_object() => Doc::Map(v),
            Ok(_) => Doc::Bad("is not a YAML map".into()),
        },
    }
}

// a list or a number where a text belongs is read as nothing: the member would lose its soul or its model without a word
fn texts(o: &Value, at: &dyn Fn(&str) -> String, out: &mut Check) {
    for k in ["soul", "model", "display", "body", "machine"] {
        if !o[k].is_null() && !o[k].is_string() {
            out.err(at(k), "must be text");
        }
    }
}

/// Who lives in a folder: a member's name and its team's file.
type Folders = HashMap<String, (String, String)>;

fn charter(app: &App, dir: &str, team: Option<&str>, out: &mut Check) {
    let root = Path::new(dir);
    if !root.join("teams").exists() {
        return out.err("folder", format!("not a charter: no teams/ in {dir}"));
    }
    out.kind = Some("charter");
    let read = teams::read(app, dir).teams;
    let mut folders = Folders::new(); // two members in one folder would share their sessions
    let mut called: HashMap<String, String> = HashMap::new(); // two teams of one name (a copied file) would be read as one
    let mut broken: Vec<(String, String)> = Vec::new();
    let mut nobody: Vec<(String, &str)> = Vec::new(); // a file that is no team, or a team with nobody in it yet
    let docs: Vec<(String, Doc)> = teams::files(root).into_iter().map(|f| (f.clone(), doc(root.join("teams").join(f)))).collect();
    let titles: Vec<(String, &str)> =
        docs.iter().filter_map(|(f, d)| if let Doc::Map(t) = d { Some((teams::title_of(t, f), f.as_str())) } else { None }).collect();
    let asked = team.map(|n| teams::pick(titles.iter().map(|(name, f)| (name.as_str(), *f)), n));
    drop(titles);
    for (f, d) in docs {
        let file = format!("teams/{f}");
        let t = match d {
            Doc::Map(t) => t,
            Doc::Missing(why) => {
                out.warn(file, why);
                continue;
            }
            Doc::Bad(why) => {
                broken.push((file, why));
                continue;
            }
        };
        if asked.as_ref().is_some_and(|a| !a.contains(&f)) {
            continue;
        }
        let Some(list) = t["members"].as_array().filter(|l| !l.is_empty()) else {
            let why = if t.get("members").is_none() { "no members: list" } else { "must be a list with somebody in it" };
            nobody.push((format!("{file} members"), why));
            continue;
        };
        out.teams += 1;
        let title = teams::title_of(&t, &f);
        match called.get(&title) {
            Some(first) => out.err(format!("{file} name"), format!("\"{title}\" is the name of {first} too: give one of them another")),
            None => drop(called.insert(title, file.clone())),
        }
        words(app, &t, &|k| format!("{file} {k}"), out);
        let whole = read.iter().find(|x| x.file == f);
        let mut names: HashSet<String> = HashSet::new();
        for (i, m) in list.iter().enumerate() {
            let name = teams::name_of(m);
            let line = format!("{file} members[{i}]{}{name}", if name.is_empty() { "" } else { " " });
            let wrong = if !m.is_object() {
                "must be a map (name:, role:, ...)"
            } else if name.is_empty() {
                "needs a name"
            } else if names.contains(&name) {
                "is in the list twice"
            } else if name.contains(['/', '\\']) || name.chars().all(|c| c == '.') {
                "a member's name is a folder's name too: no / in it, and not only dots"
            } else {
                names.insert(name.clone());
                out.bots += 1;
                let found = whole.and_then(|t| t.members.iter().find(|x| x.name == name));
                member(app, root, &t, m, found, (&name, &file, &line), &mut folders, out);
                continue;
            };
            out.err(line, wrong);
        }
        if truthy(&t["lead"]) && !names.contains(&js(&t["lead"])) {
            out.warn(format!("{file} lead"), format!("\"{}\" is not a member", js(&t["lead"])));
        }
    }
    // a file that cannot be read stops the import of the whole charter, or of a team that is nowhere else in it; one that
    // gives no team is a mistake only when it is the team somebody asked for, or when there is no other
    let none = out.teams == 0;
    let empty = none && broken.is_empty() && nobody.is_empty();
    for (file, why) in broken {
        if team.is_some() && !none { out.warn(file, why) } else { out.err(file, why) }
    }
    for (at, why) in nobody {
        if team.is_some() || none { out.err(at, why) } else { out.warn(at, why) }
    }
    if empty {
        out.err("teams/", team.map_or_else(|| "no team file (teams/<team>.yaml)".into(), |t| format!("no team \"{t}\" in {dir}")));
    }
}

// one member of a team: its line, its own config, and what it ends up with
#[allow(clippy::too_many_arguments)] // it is a part of `charter`, cut out to be read
fn member(
    app: &App,
    root: &Path,
    team: &Value,
    m: &Value,
    whole: Option<&teams::Member>,
    (name, file, line): (&str, &str, &str),
    folders: &mut Folders,
    out: &mut Check,
) {
    words(app, m, &|k| format!("{line} {k}"), out);
    texts(m, &|k| format!("{line} {k}"), out);
    let config = teams::config_path(app, root, team, name).and_then(|p| Some(p.strip_prefix(root).ok()?.to_string_lossy().into_owned()));
    let at = config.as_deref().unwrap_or(line);
    if let Some(c) = &config {
        match doc(root.join(c)) {
            Doc::Map(cfg) => {
                words(app, &cfg, &|k| format!("{at} {k}"), out);
                texts(&cfg, &|k| format!("{at} {k}"), out);
            }
            Doc::Bad(why) => return out.err(c, why),
            Doc::Missing(why) => return out.err(c, why),
        }
    }
    let Some(whole) = whole else { return };
    let engine = whole.engine.clone().map(Value::String).unwrap_or_default();
    fit(app, &engine, whole.model.as_deref(), whole.sleep, &|k| format!("{at} {k}"), out);
    if let Some(long) = whole.soul.as_deref().and_then(too_long) {
        out.warn(format!("{at} soul"), long);
    }
    let Some(body) = &whole.body else {
        return out.warn(line, "has no folder, so it is left out: give the team a rule (bodies: ~/team/{name}) or this member a body:");
    };
    if !body.starts_with('/') {
        return out.err(line, format!("its folder \"{body}\" is not an absolute path (/... or ~/...)"));
    }
    match folders.get(body) {
        None => drop(folders.insert(body.clone(), (name.into(), file.into()))),
        Some((other, there)) if there == file => out.err(line, format!("has the same folder as {other}: {body}")),
        Some((other, there)) if other != name => {
            out.warn(line, format!("has the same folder as {other} in {there}, so they share their chats: {body}"));
        }
        Some(_) => {} // the same name: one member of two teams
    }
}

fn fleet(app: &App, text: &str, name: &str, out: &mut Check) {
    let d = match yaml::parse(text) {
        Ok(d) => d,
        Err(e) => return out.err(name, format!("YAML does not parse: {e}")),
    };
    let Some(top) = d.as_object() else {
        return out.err(name, "the file is not a YAML map (expected defaults:, teams:, bots:)");
    };
    out.kind = Some("fleet");
    for k in top.keys().filter(|k| !TOP_KEYS.contains(&k.as_str())) {
        out.warn(name, format!("unknown key \"{k}\" (purrbot reads defaults, teams, bots; ignored)"));
    }
    let nothing = Value::Object(Map::new());
    let defaults = match &d["defaults"] {
        Value::Object(o) => {
            for k in o.keys().filter(|k| !DEFAULT_KEYS.contains(&k.as_str())) {
                out.warn("defaults", format!("unknown key \"{k}\" (ignored)"));
            }
            words(app, &d["defaults"], &|k| format!("defaults.{k}"), out);
            &d["defaults"]
        }
        Value::Null => &nothing,
        _ => {
            out.err("defaults", "must be a map");
            &nothing
        }
    };
    let teams = d["teams"].as_array();
    if d.get("teams").is_some() && teams.is_none() {
        out.err("teams", "must be a list");
    }
    let mut names_of_teams = HashSet::new();
    for (i, t) in teams.into_iter().flatten().enumerate() {
        if truthy(&t["name"]) {
            names_of_teams.insert(js(&t["name"]));
        } else {
            out.err(format!("teams[{i}]"), "a team needs a name");
        }
    }
    out.teams = names_of_teams.len();
    let Some(bots) = d["bots"].as_array() else {
        return out.err("bots", if d.get("bots").is_none() { "no bots: list (nothing to import)" } else { "must be a list" });
    };
    out.bots = bots.len();
    if bots.is_empty() {
        out.err("bots", "the list is empty");
    }
    let mut names: HashMap<String, usize> = HashMap::new();
    let mut folders: HashMap<String, usize> = HashMap::new();
    let or = |b: &Value, k: &str| if b[k].is_null() { defaults[k].clone() } else { b[k].clone() };
    for (i, b) in bots.iter().enumerate() {
        let at = if truthy(&b["name"]) { format!("bots[{i}] {}", js(&b["name"])) } else { format!("bots[{i}]") };
        let Some(keys) = b.as_object() else {
            out.err(at, "must be a map (name:, soul:, ...)");
            continue;
        };
        for k in keys.keys().filter(|k| !BOT_KEYS.contains(&k.as_str())) {
            out.warn(&at, format!("unknown key \"{k}\" (ignored)"));
        }
        let nm = yaml::word(&b["name"]).unwrap_or_default().trim().to_string();
        if nm.is_empty() {
            out.err(&at, "needs a name");
        } else if let Some(n) = names.get(&nm) {
            out.err(&at, format!("same name as bots[{n}]"));
        } else {
            names.insert(nm, i);
        }
        if let Some(c) = b.get("cwd") {
            let c = js(c);
            if let Some(n) = folders.get(&c) {
                out.err(&at, format!("same folder (cwd) as bots[{n}]: two bots would share one session folder"));
            } else {
                folders.insert(c.clone(), i);
            }
            if !c.starts_with(['/', '~']) {
                out.err(format!("{at}.cwd"), format!("\"{c}\" is not an absolute path (/... or ~/...)"));
            }
        }
        words(app, b, &|k| format!("{at}.{k}"), out);
        let engine = or(b, "engine");
        // the file's model is for the file's engine
        let model = if b["model"].is_null() && engine != defaults["engine"] { &Value::Null } else { &or(b, "model") };
        fit(app, &engine, model.as_str(), sleep_of(&or(b, "sleep")), &|k| format!("{at}.{k}"), out);
        let sleep = sleep_of(&b["sleep"]).or_else(|| sleep_of(&defaults["sleep"]));
        if b.get("quiet").is_some() && sleep != Some(Sleep::Longrun) {
            out.warn(format!("{at}.quiet"), "quiet only applies to a long-run member");
        }
        match b.get("soul") {
            Some(Value::String(s)) => {
                if let Some(long) = too_long(s) {
                    out.warn(format!("{at}.soul"), long);
                }
            }
            Some(_) => out.err(format!("{at}.soul"), "must be text"),
            None => {}
        }
        if !truthy(&b["soul"]) {
            out.warn(&at, "no soul: it answers as the plain engine");
        }
        let team = or(b, "team");
        if truthy(&team) && !names_of_teams.is_empty() && !names_of_teams.contains(&js(&team)) {
            out.warn(format!("{at}.team"), format!("team \"{}\" is not in teams:", js(&team)));
        }
        if truthy(&b["chief"]) && !truthy(&team) {
            out.warn(&at, "chief: true without a team");
        }
    }
}

fn openbot(text: &[u8], out: &mut Check) {
    const FILE: &str = "openbot-import.json";
    let m: Value = match serde_json::from_slice(text) {
        Ok(m) => m,
        Err(e) => return out.err(FILE, format!("JSON does not parse: {e}")),
    };
    let said = |v: &Value| if v.is_null() { "missing".into() } else { js(v) };
    if m["format"] != "openbot-agent-import" {
        return out.err(FILE, format!("format is {}, expected openbot-agent-import", said(&m["format"])));
    }
    out.kind = Some("openbot");
    if m["version"] != 1 {
        out.warn(FILE, format!("version {}; purrbot reads version 1", said(&m["version"])));
    }
    let none = Vec::new();
    let agents = m["agents"].as_array().unwrap_or(&none);
    let channels = m["channels"].as_array().unwrap_or(&none);
    (out.bots, out.teams) = (agents.len(), channels.len());
    if agents.is_empty() {
        out.err("agents", "no agents (nothing to import)");
    }
    let called = |what: &str, i: usize, v: &Value| {
        if truthy(&v["name"]) { format!("{what}[{i}] {}", js(&v["name"])) } else { format!("{what}[{i}]") }
    };
    let mut keys: HashMap<String, usize> = HashMap::new();
    for (i, a) in agents.iter().enumerate() {
        let at = called("agents", i, a);
        if !truthy(&a["key"]) {
            out.err(&at, "needs a key");
        } else if let Some(n) = keys.get(&js(&a["key"])) {
            out.err(&at, format!("same key as agents[{n}]"));
        } else {
            keys.insert(js(&a["key"]), i);
        }
        if !truthy(&a["name"]) {
            out.err(&at, "needs a name");
        }
        if let Some(long) = a["description"].as_str().and_then(too_long) {
            out.warn(format!("{at}.description"), long);
        }
    }
    for (i, c) in channels.iter().enumerate() {
        let at = called("channels", i, c);
        for k in c["members"].as_array().into_iter().flatten().map(js).filter(|k| !keys.contains_key(k)) {
            out.warn(&at, format!("member \"{k}\" is not an agent"));
        }
        if truthy(&c["lead"]) && !keys.contains_key(&js(&c["lead"])) {
            out.warn(&at, format!("lead \"{}\" is not an agent", js(&c["lead"])));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Files(std::sync::Arc<App>, crate::tempdir::Dir);
    impl Files {
        fn new() -> Self {
            let (app, d) = App::for_test();
            Self(app, d)
        }
        fn put(&self, name: &str, text: &[u8]) -> String {
            let f = self.1.path().join(name);
            std::fs::write(&f, text).unwrap();
            f.to_string_lossy().into()
        }
        fn check(&self, name: &str, text: &str) -> Check {
            check(&self.0, &self.put(name, text.as_bytes()), None)
        }
        fn zip(&self, name: &str, files: &[(&str, &str)]) -> String {
            use std::io::Write;
            let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
            for (n, t) in files {
                z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
                z.write_all(t.as_bytes()).unwrap();
            }
            self.put(name, &z.finish().unwrap().into_inner())
        }
    }
    fn said(c: &Check) -> Vec<String> {
        c.lines.iter().map(|l| format!("{} {}: {}", l.level, l.at, l.text)).collect()
    }

    #[test]
    fn a_clean_team_file_passes() {
        let r = Files::new().check("ok.yaml", "defaults: { sleep: adhoc }\nbots:\n  - { name: A, soul: hi, sleep: longrun, quiet: 4h }\n");
        assert_eq!((r.kind, r.ok, r.bots, said(&r)), (Some("fleet"), true, 1, vec![]));
    }

    #[test]
    fn errors_stop_it_warnings_do_not() {
        let r = Files::new().check(
            "bad.yaml",
            "extra: 1\ndefaults: { colour: red, sleep: sometimes }\nteams:\n  - { brief: x }\n  - { name: Day }\nbots:\n  - { name: One, cwd: relative/path, sleep: never, quiet: soon, soul: 5, model: other, team: Nowhere, shoe: 1 }\n  - { name: One, cwd: relative/path }\n  - {}\n  - text\n  - { name: Boss, chief: true, engine: gpt }\n",
        );
        assert_eq!((r.ok, r.bots, r.teams), (false, 5, 1));
        assert_eq!(
            said(&r),
            [
                "warning bad.yaml: unknown key \"extra\" (purrbot reads defaults, teams, bots; ignored)",
                "warning defaults: unknown key \"colour\" (ignored)",
                "error defaults.sleep: \"sometimes\" is not adhoc, short or longrun",
                "error teams[0]: a team needs a name",
                "warning bots[0] One: unknown key \"shoe\" (ignored)",
                "error bots[0] One.cwd: \"relative/path\" is not an absolute path (/... or ~/...)",
                "error bots[0] One.sleep: \"never\" is not adhoc, short or longrun",
                "error bots[0] One.quiet: \"soon\" is not minutes (240, \"90m\", \"4h\")",
                "warning bots[0] One.model: \"other\" is not a model of thClaws, which takes provider/id (zai/glm-5.4); it runs on the default",
                "warning bots[0] One.quiet: quiet only applies to a long-run member",
                "error bots[0] One.soul: must be text",
                "warning bots[0] One.team: team \"Nowhere\" is not in teams:",
                "error bots[1] One: same name as bots[0]",
                "error bots[1] One: same folder (cwd) as bots[0]: two bots would share one session folder",
                "error bots[1] One.cwd: \"relative/path\" is not an absolute path (/... or ~/...)",
                "warning bots[1] One: no soul: it answers as the plain engine",
                "error bots[2]: needs a name",
                "warning bots[2]: no soul: it answers as the plain engine",
                "error bots[3]: must be a map (name:, soul:, ...)",
                "error bots[4] Boss.engine: engine \"gpt\" is not one of: thclaws, omp, fake",
                "warning bots[4] Boss: no soul: it answers as the plain engine",
                "warning bots[4] Boss: chief: true without a team",
            ]
        );
    }

    #[test]
    fn what_is_no_team_file() {
        let f = Files::new();
        let r = f.check("broken.yaml", "bots: [ { name: A\n");
        assert!(!r.ok && r.lines[0].text.starts_with("YAML does not parse: "), "{r:?}");
        assert_eq!(
            said(&f.check("list.yaml", "- a\n")),
            ["error list.yaml: the file is not a YAML map (expected defaults:, teams:, bots:)"]
        );
        assert_eq!(
            said(&f.check("no-bots.yaml", "teams: 5\n")),
            ["error teams: must be a list", "error bots: no bots: list (nothing to import)"]
        );
        assert!(f.check("notes.txt", "hi").lines[0].text.starts_with("not a team file"));
        assert_eq!(said(&check(&f.0, "~/none.yaml", None)), [format!("error file: not found: {}/none.yaml", f.0.settings.home.display())]);
    }

    #[test]
    fn a_zip_with_one_team_file_is_unpacked_and_checked() {
        let f = Files::new();
        let ok = "bots:\n  - { name: A, soul: hi }\n";
        let z = f.zip("t.zip", &[("__MACOSX/._team.yaml", "x"), ("deep/team.yaml", ok)]);
        let r = check(&f.0, &z, None);
        assert_eq!((r.kind, r.ok, r.from.as_deref()), (Some("fleet"), true, Some(z.as_str())));
        assert!(r.path.ends_with("/t-unzipped/team.yaml") && std::fs::read_to_string(&r.path).unwrap() == ok);
        // two: the one at the top, else nobody can say which
        let r = check(&f.0, &f.zip("two.zip", &[("a.yaml", ok), ("x/b.yaml", ok)]), None);
        assert_eq!(said(&r), ["warning zip: 2 YAML files inside; checked a.yaml"]);
        let r = check(&f.0, &f.zip("which.zip", &[("a.yaml", ok), ("b.yml", ok)]), None);
        assert_eq!(said(&r), ["error zip: 2 team files inside (a.yaml, b.yml); zip one, or name it team.yaml"]);
        // a name that wants out of the folder stays in it
        let r = check(&f.0, &f.zip("evil.zip", &[("../../../evil.yaml", ok)]), None);
        assert!(r.path.ends_with("/evil-unzipped/evil.yaml"), "{}", r.path);
        assert_eq!(said(&check(&f.0, &f.put("no.zip", b"not a zip"), None)), ["error zip: not a zip, or an empty one"]);
        let r = check(&f.0, &f.zip("pictures.zip", &[("a.png", "x")]), None);
        assert_eq!(said(&r), ["error zip: no openbot-import.json and no team file (.yaml) inside: a.png"]);
    }

    #[test]
    fn an_openbot_import_is_recognised() {
        let f = Files::new();
        let doc = r#"{"format":"openbot-agent-import","version":1,"agents":[{"key":"a","name":"A"}],"channels":[{"name":"c","members":["a","zz"],"lead":"yy"}]}"#;
        let words = ["warning channels[0] c: member \"zz\" is not an agent", "warning channels[0] c: lead \"yy\" is not an agent"];
        let r = f.check("ob.json", doc);
        assert_eq!((r.kind, r.ok, r.bots, said(&r)), (Some("openbot"), true, 1, words.map(String::from).to_vec()));
        let r = check(&f.0, &f.zip("ob.zip", &[("openbot-import.json", doc)]), None);
        assert_eq!((r.kind, r.ok, r.from), (Some("openbot"), true, None));
        let r = f.check("other.json", r#"{"format":"x"}"#);
        assert_eq!(said(&r), ["error openbot-import.json: format is x, expected openbot-agent-import"]);
    }
}
