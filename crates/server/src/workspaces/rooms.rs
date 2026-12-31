//! Rooms: a chat between you and one or more bots of a workspace, one JSON file each in `rooms/` of the data folder.
//!
//! Each bot keeps a session of its own per room, so it remembers the room, and on its turn it is sent everything said since
//! its last one. A bot with a talk open in a pane is asked in that one, which is the room's from then on. Who answers:
//!
//! - the bots @mentioned in the message, else every member in order
//! - a bot that @mentions another member hands the word to it (at most [`HANDOFFS`] times after one message of yours)
//!
//! One bot answers at a time. The queue of a room is its *chain*: it lives while bots still have to answer, and a message
//! that arrives meanwhile adds to it. [`Rooms`] has one lock for the files and the chains, so no message is lost between
//! "read the file" and "write the file", and none slips past a chain that is just ending.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, RwLock};

use indexmap::IndexMap;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::json;

use super::bot_turn::{BotTurn, HereOrPeer};
use super::store::{self, WsBot};
use crate::App;
use crate::chat::turn::Said;
use crate::core::bus::BusEvent;
use crate::core::debug::now_ms;
use crate::core::den::DenPath;
use crate::core::files;
use crate::herdr::team_control::talk_in_pane;
use crate::http::Fail;

/// bot-to-bot hand-offs after one message of yours
const HANDOFFS: usize = 6;
/// how much of a room is sent in one turn, in UTF-16 units (JavaScript's characters)
const CONTEXT_MAX: usize = 12_000;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RoomMsg {
    pub id: String,
    #[serde(deserialize_with = "ms")]
    pub at: u64,
    /// `you`, or the id of the bot that wrote it
    pub from: String,
    pub name: String,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<bool>,
    /// the machine whose bot wrote it
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on: Option<String>,
    /// the engine it answered on: the page shows it beside the name
    #[serde(skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Room {
    pub id: String,
    pub name: String,
    pub workspace: String,
    /// bot ids
    pub members: Vec<String>,
    pub messages: Vec<RoomMsg>,
    /// bot id -> its session in this room
    pub sessions: IndexMap<String, String>,
    /// bot id -> how many messages it has been sent
    pub seen: IndexMap<String, usize>,
    /// the bot answering now
    pub busy: Option<String>,
    #[serde(deserialize_with = "ms")]
    pub created_at: u64,
}

/// A row of GET /api/rooms: no messages, only how many and the last one.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomSummary {
    pub id: String,
    pub name: String,
    pub workspace: String,
    pub members: Vec<String>,
    pub sessions: IndexMap<String, String>,
    pub seen: IndexMap<String, usize>,
    pub busy: Option<String>,
    pub created_at: u64,
    pub count: usize,
    pub last: Option<RoomMsg>,
}

impl From<Room> for RoomSummary {
    fn from(r: Room) -> Self {
        Self {
            id: r.id,
            name: r.name,
            workspace: r.workspace,
            members: r.members,
            sessions: r.sessions,
            seen: r.seen,
            busy: r.busy,
            created_at: r.created_at,
            count: r.messages.len(),
            last: r.messages.into_iter().next_back(),
        }
    }
}

/// ms since epoch as JavaScript may have written it (a number with a fraction, too)
pub(super) fn ms<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    Ok(f64::deserialize(d)?.max(0.0) as u64)
}

/// The bots of a room that still have to answer.
#[derive(Default)]
pub(super) struct Chain {
    queue: VecDeque<String>,
    handoffs: usize,
}

/// What rooms and tasks share in memory. The lock is held while their files are read, changed and written.
pub struct Rooms {
    chains: Mutex<HashMap<String, Chain>>,
    turns: RwLock<Arc<dyn BotTurn>>,
    /// the rows of [`list`] by file name, with the version of the file each was made of
    rows: Mutex<HashMap<String, (files::Version, Arc<RoomSummary>)>>,
}
impl Default for Rooms {
    fn default() -> Self {
        Self { chains: Default::default(), turns: RwLock::new(Arc::new(HereOrPeer::default())), rows: Default::default() }
    }
}
impl Rooms {
    /// One change to the files of rooms and tasks at a time.
    pub(super) fn lock(&self) -> MutexGuard<'_, HashMap<String, Chain>> {
        self.chains.lock().unwrap_or_else(|p| p.into_inner())
    }
    /// Who runs a bot's turn from now on (a test puts its own in).
    pub fn answer_with(&self, t: Arc<dyn BotTurn>) {
        *self.turns.write().unwrap_or_else(|p| p.into_inner()) = t;
    }
}

/// One turn of a workspace's bot. A turn that breaks (panics) is a failed one: its room or task must not wait for ever.
pub(super) async fn bot_turn(app: &Arc<App>, ws: String, bot: WsBot, prompt: String, session: Option<String>) -> Result<Said, Fail> {
    let turns = app.rooms.turns.read().unwrap_or_else(|p| p.into_inner()).clone();
    let app = app.clone();
    tokio::spawn(async move { turns.turn(&app, &ws, &bot, prompt, session).await })
        .await
        .unwrap_or_else(|e| Err(Fail::new(500, format!("the turn broke: {e}"))))
}

/// File work, off the async threads.
pub async fn off<T: Send + 'static>(app: &Arc<App>, f: impl FnOnce(&Arc<App>) -> Result<T, Fail> + Send + 'static) -> Result<T, Fail> {
    let app = app.clone();
    tokio::task::spawn_blocking(move || f(&app)).await.map_err(|e| Fail::new(500, e.to_string()))?
}

/// Eight hex characters.
pub(super) fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..8].into()
}

/// An id that is only a name: letters, digits, `_`, `-`. Everything that becomes a file name passes here.
pub fn is_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 100 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// The first `n` characters as JavaScript counts them (UTF-16 units), never half of one.
pub(super) fn cut(s: &str, n: usize) -> &str {
    let mut left = n;
    let end = s.char_indices().find(|(_, c)| left.checked_sub(c.len_utf16()).map(|l| left = l).is_none());
    end.map_or(s, |(i, _)| &s[..i])
}
fn tail(s: &str, n: usize) -> &str {
    let mut left = n;
    let start = s.char_indices().rev().find(|(_, c)| left.checked_sub(c.len_utf16()).map(|l| left = l).is_none());
    start.map_or(s, |(i, c)| &s[i + c.len_utf8()..])
}

pub(super) fn dir(app: &App) -> DenPath {
    app.settings.data("rooms")
}
pub(super) fn file(app: &App, id: &str) -> Option<DenPath> {
    is_id(id).then(|| dir(app).join(format!("{id}.json")))
}

pub(super) fn save(app: &App, r: &Room) -> Result<(), Fail> {
    let f = file(app, &r.id).ok_or_else(|| Fail::bad("no such room"))?;
    files::write_json(&f, r)?;
    // the pages that show rooms fetch again
    app.bus.emit(BusEvent::Rooms { room: Some(r.id.clone()) });
    Ok(())
}

pub fn get(app: &App, id: &str) -> Option<Room> {
    serde_json::from_slice(&files::read(&file(app, id)?).ok()?).ok()
}
fn must(app: &App, id: &str) -> Result<Room, Fail> {
    get(app, id).ok_or_else(|| Fail::bad("no such room"))
}

/// The rows of [`all`]. Every open page asks for them again after each word in a room, so a file is read only when it is
/// another one than last time.
pub fn list(app: &App, ws: Option<&str>) -> Vec<Arc<RoomSummary>> {
    let names = dir(app).list().into_iter().filter_map(|p| p.file_name()?.to_str().map(String::from));
    let mut names: Vec<_> = names.filter(|n| n.ends_with(".json")).collect();
    names.sort();
    let had = app.rooms.rows.lock().unwrap_or_else(|p| p.into_inner()).clone();
    let mut read = false;
    let mut now = HashMap::new();
    let mut rows = Vec::new();
    for n in names {
        // looked at before it is read: a change in between is seen the next time
        let Some(v) = files::version(&dir(app).join(&n)) else { continue };
        let kept = had.get(&n).filter(|(of, _)| *of == v).map(|(_, r)| r.clone());
        read |= kept.is_none();
        let row = kept.or_else(|| get(app, n.strip_suffix(".json")?).map(|r| Arc::new(r.into())));
        if let Some(r) = row {
            now.insert(n, (v, r.clone()));
            rows.push(r);
        }
    }
    if read || now.len() != had.len() {
        *app.rooms.rows.lock().unwrap_or_else(|p| p.into_inner()) = now;
    }
    rows.retain(|r| ws.is_none_or(|w| r.workspace == w));
    rows.sort_by_key(|r| std::cmp::Reverse(r.last.as_ref().map_or(r.created_at, |m| m.at)));
    rows
}

/// Every room (or one workspace's), the newest activity first. A file that is not a room is left out.
pub fn all(app: &App, ws: Option<&str>) -> Vec<Room> {
    let mut names: Vec<_> = dir(app).list().iter().filter_map(|p| p.file_name()?.to_str().map(String::from)).collect();
    names.sort();
    let mut rooms: Vec<Room> = names.iter().filter_map(|n| get(app, n.strip_suffix(".json")?)).collect();
    rooms.retain(|r| ws.is_none_or(|w| r.workspace == w));
    rooms.sort_by_key(|r| std::cmp::Reverse(r.messages.last().map_or(r.created_at, |m| m.at)));
    rooms
}

// every id once, in the order given, and only bots of this workspace
fn members(bots: &[WsBot], asked: Vec<String>) -> Vec<String> {
    let mut had = HashSet::new();
    asked.into_iter().filter(|m| bots.iter().any(|b| b.id == *m) && had.insert(m.clone())).collect()
}
fn bots_of(app: &App, r: &Room) -> Vec<WsBot> {
    let mut bots = store::get(app, &r.workspace).map(|w| w.bots).unwrap_or_default();
    bots.retain(|b| r.members.contains(&b.id));
    bots
}

#[derive(Debug, Default, Deserialize)]
pub struct NewRoom {
    pub name: Option<String>,
    pub workspace: Option<String>,
    pub members: Option<Vec<String>>,
}

pub fn create(app: &App, b: NewRoom) -> Result<Room, Fail> {
    let ws = b.workspace.filter(|w| !w.is_empty()).and_then(|w| store::get(app, &w)).ok_or_else(|| Fail::bad("no such workspace"))?;
    let members = members(&ws.bots, b.members.unwrap_or_default());
    if members.is_empty() {
        return Err(Fail::bad("pick at least one bot of this workspace"));
    }
    let given = b.name.as_deref().unwrap_or_default().trim();
    let name = if given.is_empty() {
        let names: Vec<_> = members.iter().filter_map(|m| ws.bots.iter().find(|b| b.id == *m)).map(|b| b.name.as_str()).collect();
        names.join(", ")
    } else {
        given.into()
    };
    let room = Room { id: new_id(), name, workspace: ws.id, members, created_at: now_ms(), ..Default::default() };
    let _one = app.rooms.lock();
    save(app, &room)?;
    Ok(room)
}

#[derive(Debug, Default, Deserialize)]
pub struct RoomPatch {
    pub name: Option<String>,
    pub members: Option<Vec<String>>,
}

pub fn update(app: &App, id: &str, p: RoomPatch) -> Result<Room, Fail> {
    let _one = app.rooms.lock();
    let mut r = must(app, id)?;
    if let Some(n) = p.name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
        r.name = n.into();
    }
    if let Some(m) = p.members {
        let m = members(&store::get(app, &r.workspace).map(|w| w.bots).unwrap_or_default(), m);
        if !m.is_empty() {
            r.members = m;
        }
    }
    save(app, &r)?;
    Ok(r)
}

/// The bots named with @name, @id or @alias, in the order they appear. Where two names fit (`@Neo Two` is also `@Neo`),
/// the longer one is meant. No word end is asked for: Thai has no spaces between words.
pub fn mentions(text: &str, bots: &[WsBot]) -> Vec<String> {
    let low = text.to_lowercase();
    let names: Vec<(String, &str)> = bots
        .iter()
        .flat_map(|b| [&b.id, &b.name].into_iter().chain(b.aliases.iter().flatten()).map(|n| (n.to_lowercase(), b.id.as_str())))
        .filter(|(n, _)| !n.is_empty())
        .collect();
    let mut out: Vec<String> = Vec::new();
    for (at, _) in low.match_indices('@') {
        let fits: Vec<_> = names.iter().filter(|(n, _)| low[at + 1..].starts_with(n.as_str())).collect();
        let longest = fits.iter().map(|(n, _)| n.len()).max().unwrap_or(0);
        for (_, id) in fits.iter().filter(|(n, _)| n.len() == longest) {
            if !out.iter().any(|o| o == id) {
                out.push(id.to_string());
            }
        }
    }
    out
}

/// Say something in a room: as you, or as the bot of its workspace that `from` names (a bot posts with curl). The bots it
/// is for answer in the background.
pub fn post(app: &Arc<App>, id: &str, from: Option<&str>, text: &str) -> Result<RoomMsg, Fail> {
    let mut chains = app.rooms.lock();
    let mut r = must(app, id)?;
    let all = store::get(app, &r.workspace).map(|w| w.bots).unwrap_or_default();
    let speaker = from.filter(|f| !f.is_empty()).and_then(|f| all.iter().find(|b| b.id == f || b.name == f));
    let text = text.trim();
    if text.is_empty() {
        return Err(Fail::bad("empty message"));
    }
    let (from, name) = speaker.map_or(("you", "you"), |b| (&b.id, &b.name));
    let msg = RoomMsg { id: new_id(), at: now_ms(), from: from.into(), name: name.into(), text: text.into(), ..Default::default() };
    r.messages.push(msg.clone());
    save(app, &r)?;

    let mut next = mentions(text, &bots_of(app, &r));
    next.retain(|b| b != from);
    // a bot's words hand the word on only to those it names
    if next.is_empty() && speaker.is_none() {
        next = r.members.clone();
    }
    if let Some(c) = chains.get_mut(id) {
        if speaker.is_none() {
            c.handoffs = 0;
        }
        for b in next {
            // a bot that posts during a chain hands on as one that answers does: two of them must not go on for ever
            if !c.queue.contains(&b) && (speaker.is_none() || c.handoffs < HANDOFFS) {
                c.queue.push_back(b);
                c.handoffs += usize::from(speaker.is_some());
            }
        }
    } else if !next.is_empty() {
        chains.insert(id.into(), Chain { queue: next.into(), handoffs: 0 });
        // what the first bot is asked is taken now, as the old server did: taken by the task, a second message could get
        // in first on a busy machine, and both would be answered as one
        // nobody to ask (they left the team): begin has put the chain away, and no task may look for it, or it would find
        // the next message's chain and run it beside that one's own task
        if let Some(first) = begin(app, &mut chains, id) {
            tokio::spawn(run_chain(app.clone(), id.to_string(), first));
        }
    }
    Ok(msg)
}

async fn run_chain(app: Arc<App>, room: String, first: Turn) {
    let mut first = Some(first);
    loop {
        let id = room.clone();
        let next = match first.take() {
            Some(t) => Ok(Some(t)),
            None => off(&app, move |app| Ok(begin(app, &mut app.rooms.lock(), &id))).await,
        };
        let mut turn = match next {
            Ok(Some(t)) => t,
            Ok(None) => return,
            Err(e) => {
                // a chain that stays in the map with nobody running it would swallow every later message
                app.rooms.lock().remove(&room);
                return app.log.add("rooms.error", None, json!({ "room": room, "message": e.message }));
            }
        };
        if let Some(talk) = talk_in_pane(&app, &turn.workspace, &turn.bot).await {
            let id = room.clone();
            match off(&app, move |app| Ok(in_pane(app, &id, turn, talk))).await {
                Ok(t) => turn = t,
                Err(e) => {
                    app.rooms.lock().remove(&room);
                    return app.log.add("rooms.error", None, json!({ "room": room, "message": e.message }));
                }
            }
        }
        let said = bot_turn(&app, turn.workspace.clone(), turn.bot.clone(), turn.prompt.clone(), turn.session.clone()).await;
        let id = room.clone();
        if let Err(e) = off(&app, move |app| finish(app, &id, &turn, said)).await {
            app.log.add("rooms.error", None, json!({ "room": room, "message": e.message }));
        }
    }
}

struct Turn {
    workspace: String,
    bot: WsBot,
    prompt: String,
    session: Option<String>,
    /// the messages the room had when it was asked
    sent: HashSet<String>,
}

/// The next bot of the chain, marked as answering. `None`: nobody is left, and the chain is over.
fn begin(app: &App, chains: &mut HashMap<String, Chain>, id: &str) -> Option<Turn> {
    loop {
        let Some(who) = chains.get_mut(id).and_then(|c| c.queue.pop_front()) else {
            chains.remove(id);
            // an answer that could not be written (a full disk) left its bot "answering"
            if let Some(mut r) = get(app, id)
                && r.busy.take().is_some()
                && let Err(e) = save(app, &r)
            {
                app.log.add("rooms.error", None, json!({ "room": id, "message": e.message }));
            }
            return None;
        };
        // the members may have changed since it was put in the queue
        let Some(mut r) = get(app, id) else { continue };
        let bots = bots_of(app, &r);
        let Some(bot) = bots.iter().find(|b| b.id == who) else { continue };
        r.busy = Some(who);
        if let Err(e) = save(app, &r) {
            app.log.add("rooms.error", None, json!({ "room": id, "message": e.message }));
            continue;
        }
        let session = r.sessions.get(&bot.id).cloned();
        let mut said = prompt(&r, bot, &bots, &app.settings.machine);
        // a talk it got from a pane may be other rooms' too, after the pane closed as well
        if let Some(s) = &session
            && all(app, None).iter().any(|o| o.id != r.id && o.sessions.values().any(|v| v == s))
        {
            said = headed(&r, &said);
        }
        return Some(Turn {
            prompt: said,
            session,
            sent: r.messages.iter().map(|m| m.id.clone()).collect(),
            bot: bot.clone(),
            workspace: r.workspace,
        });
    }
}

/// The same turn, asked in the talk the bot has open in a pane. One that is not the room's talk has not heard the room, so it
/// is sent all of it. One that is may be other rooms' too: it is told which room speaks.
fn in_pane(app: &App, id: &str, mut t: Turn, talk: String) -> Turn {
    let _one = app.rooms.lock();
    let Some(mut r) = get(app, id) else { return t };
    let bots = bots_of(app, &r);
    let known = r.sessions.get(&t.bot.id) == Some(&talk);
    if !known {
        r.sessions.shift_remove(&t.bot.id);
        r.seen.shift_remove(&t.bot.id);
    }
    let said = prompt(&r, &t.bot, &bots, &app.settings.machine);
    t.prompt = if known { headed(&r, &said) } else { said };
    t.sent = r.messages.iter().map(|m| m.id.clone()).collect();
    t.session = Some(talk);
    t
}

/// Which room speaks, for a talk that more than one asks in.
fn headed(r: &Room, said: &str) -> String {
    format!("In the purrclaws room \"{}\".\n\n{said}", r.name)
}

/// Write down what the bot said (or why it could not), and hand the word on to the ones it names.
fn finish(app: &App, id: &str, t: &Turn, said: Result<Said, Fail>) -> Result<(), Fail> {
    let mut chains = app.rooms.lock();
    // as the room is now: it may have a new name, members and messages since the turn began
    let mut r = must(app, id)?;
    let who = &t.bot.id;
    let mut reply = RoomMsg { id: new_id(), at: now_ms(), from: who.clone(), name: t.bot.name.clone(), ..Default::default() };
    match said {
        Ok(s) => {
            reply.text = if s.text.is_empty() { "(no answer)".into() } else { s.text };
            reply.on = Some(app.settings.machine.clone());
            reply.engine = s.engine;
            if let Some(s) = s.session {
                r.sessions.insert(who.clone(), s);
            }
        }
        Err(e) => {
            reply.text = format!("could not answer: {}", e.message);
            reply.error = Some(true);
        }
    }
    // it has read what it was sent; anything said during its turn goes in the next one
    r.seen.insert(who.clone(), r.messages.iter().take_while(|m| t.sent.contains(&m.id)).count());
    r.busy = None;
    let next = if reply.error.is_some() { vec![] } else { mentions(&reply.text, &bots_of(app, &r)) };
    r.messages.push(reply);
    save(app, &r)?;
    if let Some(c) = chains.get_mut(id) {
        for b in next.into_iter().filter(|b| b != who) {
            if !c.queue.contains(&b) && c.handoffs < HANDOFFS {
                c.queue.push_back(b);
                c.handoffs += 1;
            }
        }
    }
    Ok(())
}

// The first words ("You are … in the purrclaws room …") are how the native apps tell a room's session from a bot's own chat.
fn prompt(r: &Room, bot: &WsBot, bots: &[WsBot], here: &str) -> String {
    let first = !r.sessions.contains_key(&bot.id);
    // A bot with no session here (a new member, or a room from another machine) gets the whole room, its own earlier
    // answers included. Later turns skip its own answers, except those its twin wrote on another machine.
    let from = r.seen.get(&bot.id).copied().unwrap_or(0).min(r.messages.len());
    let fresh: Vec<_> =
        r.messages[from..].iter().filter(|m| first || m.from != bot.id || m.on.as_deref().is_some_and(|on| on != here)).collect();
    let mut lines = fresh.iter().map(|m| format!("[{}]: {}", m.name, m.text)).collect::<Vec<_>>().join("\n\n");
    let end = tail(&lines, CONTEXT_MAX);
    if end.len() < lines.len() {
        lines = format!("…{end}");
    }
    let mut intro = String::new();
    if first {
        let others: String = bots
            .iter()
            .filter(|b| b.id != bot.id)
            .map(|b| match b.title.as_deref().filter(|t| !t.is_empty()) {
                Some(t) => format!(", @{} ({t})", b.name),
                None => format!(", @{}", b.name),
            })
            .collect();
        let ids: Vec<_> = bots.iter().map(|b| format!("{}={}", b.name, b.id)).collect();
        intro = format!(
            "You are {name} in the purrclaws room \"{room}\". People in the room: you ({name}), the human (named \"you\"){others}.\n\
             Answer as {name}, short and to the point, in the language of the room. To hand work to another bot, write its @name in your answer and say what you want from it. \
             Every @name wakes that bot for an answer: when you only talk about it, write its name without the @. \
             To give a bot a task that runs on its own, POST to $PURRBOT_URL/api/tasks with JSON {{\"workspace\":\"{ws}\",\"bot\":\"<bot id>\",\"title\":\"...\",\"detail\":\"...\",\"by\":\"{name}\",\"run\":true}}. \
             Bot ids: {ids}.\n\n",
            name = bot.name,
            room = r.name,
            ws = r.workspace,
            ids = ids.join(", ")
        );
    }
    let head = if first && fresh.len() > 1 { "The room so far" } else { "New in the room since your last turn" };
    format!("{intro}{head}:\n\n{lines}")
}

/// After a start nobody is answering any more: a stopped server ended the turns that ran.
pub fn settle(app: &App) {
    let _one = app.rooms.lock();
    for mut r in all(app, None) {
        if r.busy.take().is_some()
            && let Err(e) = save(app, &r)
        {
            app.log.add("rooms.error", None, json!({ "room": r.id, "message": e.message }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bot(id: &str, name: &str) -> WsBot {
        WsBot { id: id.into(), name: name.into(), ..Default::default() }
    }

    #[test]
    fn who_is_named_and_in_which_order() {
        let mut bots = vec![bot("neo", "Neo"), bot("neo-two", "Neo Two"), bot("mali", "Mali")];
        bots[2].aliases = Some(vec!["มะลิ".into(), "".into()]);
        assert_eq!(mentions("@mali, then @NEO", &bots), ["mali", "neo"]);
        assert_eq!(mentions("@Neo Two please", &bots), ["neo-two"], "the longer name is meant");
        assert_eq!(mentions("@Neo Two, and you too @neo, and @neo two", &bots), ["neo-two", "neo"]);
        assert_eq!(mentions("ถาม@มะลิช่วยดูที", &bots), ["mali"]);
        assert!(mentions("neo, mali: hello @ all", &bots).is_empty());
    }

    #[test]
    fn the_list_follows_the_files() {
        let (app, _d) = App::for_test();
        let msg = |at, text: &str| RoomMsg { at, text: text.into(), ..Default::default() };
        let room = |id: &str, ws: &str, m: Vec<RoomMsg>| Room { id: id.into(), workspace: ws.into(), messages: m, ..Default::default() };
        save(&app, &room("a", "one", vec![msg(1, "hi")])).unwrap();
        save(&app, &room("b", "one", vec![msg(2, "ho")])).unwrap();
        save(&app, &room("c", "two", vec![])).unwrap();
        let told = |ws| list(&app, ws).iter().map(|r| (r.id.clone(), r.last.as_ref().map(|m| m.text.clone()))).collect::<Vec<_>>();
        let row = |id: &str, t: &str| (id.to_string(), Some(t.to_string()));
        assert_eq!(told(Some("one")), [row("b", "ho"), row("a", "hi")]);
        assert_eq!(told(None).len(), 3);
        // the same size, a moment later
        save(&app, &room("a", "one", vec![msg(3, "ha")])).unwrap();
        assert_eq!(told(Some("one")), [row("a", "ha"), row("b", "ho")]);
        files::write(&file(&app, "b").unwrap(), b"{ broken", false).unwrap();
        files::remove(&file(&app, "c").unwrap()).unwrap();
        assert_eq!(told(None), [row("a", "ha")]);
    }

    #[tokio::test]
    async fn a_chain_that_ends_leaves_nobody_answering() {
        let (app, _d) = App::for_test();
        // as after an answer that could not be written
        save(&app, &Room { id: "r1".into(), busy: Some("a".into()), ..Default::default() }).unwrap();
        app.rooms.lock().insert("r1".into(), Chain::default());
        assert!(begin(&app, &mut app.rooms.lock(), "r1").is_none());
        assert_eq!(get(&app, "r1").unwrap().busy, None);
        assert!(app.rooms.lock().is_empty());
    }

    #[test]
    fn a_text_is_cut_at_whole_characters() {
        assert_eq!((cut("abc", 2), cut("abc", 9), cut("a😺b", 2), cut("a😺b", 3)), ("ab", "abc", "a", "a😺"));
        assert_eq!((tail("abc", 2), tail("abc", 9), tail("a😺b", 2), tail("แมว", 1)), ("bc", "abc", "b", "ว"));
    }

    #[test]
    fn an_id_is_only_a_name() {
        assert!(is_id("a1b2c3d4") && is_id("A_b-9"));
        for bad in ["", "..", "a/b", "a.b", "a\0", "แมว", &"x".repeat(101)] {
            assert!(!is_id(bad), "{bad:?}");
        }
    }

    #[test]
    fn a_bot_is_sent_what_it_has_not_read() {
        let bots = [bot("a", "Ann"), WsBot { title: Some("counts".into()), ..bot("b", "Bo") }];
        let say = |from: &str, text: &str, on: Option<&str>| RoomMsg {
            id: new_id(),
            from: from.into(),
            name: from.to_uppercase(),
            text: text.into(),
            on: on.map(Into::into),
            ..Default::default()
        };
        let mut r = Room {
            name: "Desk".into(),
            workspace: "w".into(),
            messages: vec![
                say("you", "one", None),
                say("a", "two", Some("here")),
                say("a", "three", Some("there")),
                say("b", "four", None),
            ],
            ..Default::default()
        };
        let p = prompt(&r, &bots[0], &bots, "here");
        assert!(p.starts_with("You are Ann in the purrclaws room \"Desk\". People in the room: you (Ann), the human (named \"you\"), @Bo (counts).\nAnswer as Ann"));
        assert!(p.ends_with("Bot ids: Ann=a, Bo=b.\n\nThe room so far:\n\n[YOU]: one\n\n[A]: two\n\n[A]: three\n\n[B]: four"), "{p}");
        r.sessions.insert("a".into(), "s".into());
        r.seen.insert("a".into(), 1);
        assert_eq!(
            prompt(&r, &bots[0], &bots, "here"),
            "New in the room since your last turn:\n\n[A]: three\n\n[B]: four",
            "its twin's words, not its own"
        );
        r.messages = vec![say("you", &"ก".repeat(CONTEXT_MAX * 2), None)];
        r.seen.insert("a".into(), 7); // more than there are: a file somebody edited
        assert!(prompt(&r, &bots[0], &bots, "here").ends_with(":\n\n"));
        r.seen.clear();
        assert_eq!(prompt(&r, &bots[0], &bots, "here").matches('ก').count(), CONTEXT_MAX);
    }
}
