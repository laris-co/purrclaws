//! Tasks: a job for one bot. It is typed into the talk the bot has open in a pane, else it runs as one turn in a fresh
//! session; its report and the session are kept. Bots make tasks for
//! each other too (every turn has `PURRBOT_URL` in its environment). All of them are one file, `tasks.json`.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::rooms::{bot_turn, cut, ms, new_id, off};
use super::store;
use crate::App;
use crate::core::bus::BusEvent;
use crate::core::debug::now_ms;
use crate::core::den::DenPath;
use crate::core::files;
use crate::herdr::team_control::talk_in_pane;
use crate::http::Fail;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", from = "String")]
pub enum Status {
    #[default]
    Todo,
    Doing,
    Done,
    Failed,
}
// an older server saved any word a caller sent: a task nobody can place waits to be done
impl From<String> for Status {
    fn from(s: String) -> Self {
        match s.as_str() {
            "doing" => Self::Doing,
            "done" => Self::Done,
            "failed" => Self::Failed,
            _ => Self::Todo,
        }
    }
}

fn some_ms<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    Ok(Option::<f64>::deserialize(d)?.map(|n| n.max(0.0) as u64))
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Task {
    pub id: String,
    pub title: String,
    pub detail: String,
    pub workspace: String,
    /// its id
    pub bot: String,
    /// `you`, or the bot that made it
    pub by: String,
    pub status: Status,
    #[serde(deserialize_with = "ms")]
    pub created_at: u64,
    #[serde(deserialize_with = "some_ms", skip_serializing_if = "Option::is_none")]
    pub started_at: Option<u64>,
    #[serde(deserialize_with = "some_ms", skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<u64>,
    /// the bot's report, or the error
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct TaskStats {
    pub todo: usize,
    pub doing: usize,
    pub done: usize,
    pub failed: usize,
}

pub(super) fn file(app: &App) -> DenPath {
    app.settings.data("tasks.json")
}

/// The tasks as they are in the file, to look at: what cannot be read is left out.
pub(super) fn read(app: &App) -> Vec<Task> {
    let raw: Vec<Value> = files::read_json(&file(app));
    raw.into_iter().filter_map(|t| serde_json::from_value(t).ok()).collect()
}

/// The same to change them: a file that cannot be read whole is an error, or the next write would throw away every task a
/// slip of an editor made unreadable.
pub(super) fn read_all(app: &App) -> Result<Vec<Task>, Fail> {
    let f = file(app);
    let bytes = match files::read(&f) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(e.into()),
    };
    serde_json::from_slice(&bytes).map_err(|e| {
        let f = f.display();
        Fail::new(
            500,
            format!("the task file is broken ({e}), so nothing was changed. Repair it, or start a new one:\n  mv '{f}' '{f}.broken'"),
        )
    })
}

pub(super) fn write(app: &App, t: &[Task]) -> Result<(), Fail> {
    files::write_json(&file(app), t)?;
    app.bus.emit(BusEvent::Tasks);
    Ok(())
}

// read, change one, write: one at a time
fn change<T>(app: &App, id: &str, f: impl FnOnce(&mut Task) -> Result<T, Fail>) -> Result<T, Fail> {
    let _one = app.rooms.lock();
    let mut all = read_all(app)?;
    let t = all.iter_mut().find(|t| t.id == id).ok_or_else(|| Fail::bad("no such task"))?;
    let out = f(t)?;
    write(app, &all)?;
    Ok(out)
}

/// Every task (or one workspace's), the newest first.
pub fn list(app: &App, ws: Option<&str>) -> Vec<Task> {
    let mut all = read(app);
    all.retain(|t| ws.is_none_or(|w| t.workspace == w));
    all.sort_by_key(|t| std::cmp::Reverse(t.created_at));
    all
}

pub fn stats(app: &App, ws: Option<&str>) -> TaskStats {
    let mut n = TaskStats::default();
    for t in list(app, ws) {
        *match t.status {
            Status::Todo => &mut n.todo,
            Status::Doing => &mut n.doing,
            Status::Done => &mut n.done,
            Status::Failed => &mut n.failed,
        } += 1;
    }
    n
}

pub fn get(app: &App, id: &str) -> Option<Task> {
    read(app).into_iter().find(|t| t.id == id)
}

#[derive(Debug, Default, Deserialize)]
pub struct NewTask {
    pub title: Option<String>,
    pub detail: Option<String>,
    pub workspace: Option<String>,
    /// its id or its name
    pub bot: Option<String>,
    pub by: Option<String>,
}

pub fn create(app: &App, b: NewTask) -> Result<Task, Fail> {
    let ws = b.workspace.filter(|w| !w.is_empty()).and_then(|w| store::get(app, &w)).ok_or_else(|| Fail::bad("no such workspace"))?;
    let asked = b.bot.unwrap_or_default();
    let bot = ws.bots.iter().find(|x| x.id == asked || x.name == asked).ok_or_else(|| Fail::bad("no such bot in this workspace"))?;
    let title = b.title.as_deref().unwrap_or_default().trim();
    if title.is_empty() {
        return Err(Fail::bad("a task needs a title"));
    }
    let t = Task {
        id: new_id(),
        title: cut(title, 200).into(),
        detail: b.detail.unwrap_or_default().trim().into(),
        bot: bot.id.clone(),
        workspace: ws.id,
        by: cut(b.by.as_deref().unwrap_or("you"), 60).into(),
        created_at: now_ms(),
        ..Default::default()
    };
    let _one = app.rooms.lock();
    let mut all = read_all(app)?;
    all.push(t.clone());
    write(app, &all)?;
    Ok(t)
}

#[derive(Debug, Default, Deserialize)]
pub struct TaskPatch {
    pub title: Option<String>,
    pub detail: Option<String>,
    pub bot: Option<String>,
    pub status: Option<Status>,
}

pub fn update(app: &App, id: &str, p: TaskPatch) -> Result<Task, Fail> {
    change(app, id, |t| {
        if t.status == Status::Doing {
            return Err(Fail::bad("the task is running"));
        }
        if let Some(title) = p.title.as_deref().map(str::trim).filter(|x| !x.is_empty()) {
            t.title = title.into();
        }
        if let Some(d) = p.detail {
            t.detail = d;
        }
        if let Some(b) = p.bot.and_then(|b| store::bot(app, &t.workspace, &b)) {
            t.bot = b.id;
        }
        // only a run sets "doing"
        if let Some(s) = p.status.filter(|s| *s != Status::Doing) {
            t.status = s;
        }
        Ok(t.clone())
    })
}

/// Start the task's bot on it, in the background. The answer is the task, `doing` by now.
pub fn run(app: &Arc<App>, id: &str) -> Result<Task, Fail> {
    let (t, bot) = change(app, id, |t| {
        if t.status == Status::Doing {
            return Err(Fail::bad("already running"));
        }
        let bot = store::bot(app, &t.workspace, &t.bot).ok_or_else(|| Fail::bad("the bot of this task is gone"))?;
        (t.status, t.started_at, t.finished_at, t.result) = (Status::Doing, Some(now_ms()), None, None);
        Ok((t.clone(), bot))
    })?;
    // The first words are how the native apps tell a task's session from a bot's own chat.
    let prompt = format!(
        "Task from {} (purrclaws task {}): {}\n\n{}\n\nDo the task. When done, end with a short report: what you did, what came out (files, links, numbers), and anything left open.",
        t.by,
        t.id,
        t.title,
        if t.detail.is_empty() { "(no more detail)" } else { &t.detail }
    );
    let (app, id, ws) = (app.clone(), t.id.clone(), t.workspace.clone());
    tokio::spawn(async move {
        let talk = talk_in_pane(&app, &ws, &bot).await;
        let said = bot_turn(&app, ws, bot, prompt, talk).await;
        let kept = off(&app, move |app| {
            change(app, &id, |t| {
                t.finished_at = Some(now_ms());
                match said {
                    Ok(s) => {
                        t.status = Status::Done;
                        t.result = Some(if s.text.is_empty() { "(no answer)".into() } else { s.text });
                        t.session_id = s.session;
                    }
                    Err(e) => (t.status, t.result) = (Status::Failed, Some(e.message)),
                }
                Ok(())
            })
        });
        if let Err(e) = kept.await {
            app.log.add("tasks.error", None, json!({ "message": e.message }));
        }
    });
    Ok(t)
}

/// A stopped server ended the turns that ran: their tasks say so, and can be run again.
pub fn settle(app: &App) {
    let _one = app.rooms.lock();
    let done = read_all(app).and_then(|mut all| {
        let mut n = 0;
        for t in all.iter_mut().filter(|t| t.status == Status::Doing) {
            (t.status, t.result, t.finished_at) = (Status::Failed, Some("purrbot restarted while this ran".into()), Some(now_ms()));
            n += 1;
        }
        if n > 0 { write(app, &all) } else { Ok(()) }
    });
    if let Err(e) = done {
        app.log.add("tasks.error", None, json!({ "message": e.message }));
    }
}
