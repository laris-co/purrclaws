//! Rooms (group and one-to-one chats with bots), tasks (a job for one bot), and "your data".

use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde::Deserialize;
use serde_json::Value;

use super::Routes;
use crate::App;
use crate::http::{B, Fail, P, Q};
use crate::workspaces::data::{self, Added, Kept};
use crate::workspaces::rooms::{self, NewRoom, Room, RoomMsg, RoomPatch, RoomSummary, off};
use crate::workspaces::tasks::{self, NewTask, Task, TaskPatch, TaskStats};

pub fn routes() -> Routes {
    Routes::new()
        .route("/api/rooms", get(list_rooms).post(new_room))
        .route("/api/rooms/{id}", get(one_room).put(change_room))
        .route("/api/rooms/{id}/messages", post(say))
        .route("/api/tasks", get(list_tasks).post(new_task))
        .route("/api/tasks/stats", get(task_stats))
        .route("/api/tasks/{id}", get(one_task).put(change_task))
        .route("/api/tasks/{id}/run", post(run_task))
        .route("/api/data", get(data_map))
        .route("/api/data/import", post(import))
        .route("/api/data/export", get(export))
}

type Answer<T> = Result<Json<T>, Fail>;
type Server = State<Arc<App>>;

#[derive(Deserialize)]
struct ById {
    id: String,
}
impl ById {
    /// A path with an id that cannot be one was never this route.
    fn name(self) -> Result<String, Fail> {
        if rooms::is_id(&self.id) { Ok(self.id) } else { Err(Fail::not_found("not found")) }
    }
}
#[derive(Deserialize)]
struct Of {
    workspace: Option<String>,
}
impl Of {
    /// `?workspace=` names none: every one
    fn ws(&self) -> Option<&str> {
        self.workspace.as_deref().filter(|w| !w.is_empty())
    }
}

async fn list_rooms(State(app): Server, Q(q): Q<Of>) -> Answer<Vec<RoomSummary>> {
    off(&app, move |app| Ok(rooms::all(app, q.ws()).into_iter().map(Into::into).collect())).await.map(Json)
}
async fn new_room(State(app): Server, B(b): B<NewRoom>) -> Answer<Room> {
    off(&app, move |app| rooms::create(app, b)).await.map(Json)
}
async fn one_room(State(app): Server, P(p): P<ById>) -> Answer<Room> {
    let id = p.name()?;
    off(&app, move |app| rooms::get(app, &id).ok_or_else(|| Fail::not_found("no such room"))).await.map(Json)
}
async fn change_room(State(app): Server, P(p): P<ById>, B(b): B<RoomPatch>) -> Answer<Room> {
    let id = p.name()?;
    off(&app, move |app| rooms::update(app, &id, b)).await.map(Json)
}

#[derive(Deserialize)]
struct Words {
    text: Option<String>,
    from: Option<String>,
}
async fn say(State(app): Server, P(p): P<ById>, B(b): B<Words>) -> Answer<RoomMsg> {
    let id = p.name()?;
    off(&app, move |app| rooms::post(app, &id, b.from.as_deref(), b.text.as_deref().unwrap_or_default())).await.map(Json)
}

async fn list_tasks(State(app): Server, Q(q): Q<Of>) -> Answer<Vec<Task>> {
    off(&app, move |app| Ok(tasks::list(app, q.ws()))).await.map(Json)
}
async fn task_stats(State(app): Server, Q(q): Q<Of>) -> Answer<TaskStats> {
    off(&app, move |app| Ok(tasks::stats(app, q.ws()))).await.map(Json)
}

#[derive(Deserialize)]
struct Order {
    #[serde(flatten)]
    task: NewTask,
    run: Option<Value>,
}
/// Bots write this body with curl from a prompt: anything JavaScript calls true runs it.
fn truthy(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::String(s) => !s.is_empty(),
        Value::Number(n) => n.as_f64() != Some(0.0),
        _ => false,
    }
}
async fn new_task(State(app): Server, B(b): B<Order>) -> Answer<Task> {
    let now = b.run.as_ref().is_some_and(truthy);
    off(&app, move |app| {
        let t = tasks::create(app, b.task)?;
        if now { tasks::run(app, &t.id) } else { Ok(t) }
    })
    .await
    .map(Json)
}
async fn one_task(State(app): Server, P(p): P<ById>) -> Answer<Task> {
    let id = p.name()?;
    off(&app, move |app| tasks::get(app, &id).ok_or_else(|| Fail::not_found("no such task"))).await.map(Json)
}
async fn change_task(State(app): Server, P(p): P<ById>, B(b): B<TaskPatch>) -> Answer<Task> {
    let id = p.name()?;
    off(&app, move |app| tasks::update(app, &id, b)).await.map(Json)
}
async fn run_task(State(app): Server, P(p): P<ById>) -> Answer<Task> {
    let id = p.name()?;
    off(&app, move |app| tasks::run(app, &id)).await.map(Json)
}

async fn data_map(State(app): Server) -> Answer<Vec<Kept>> {
    off(&app, |app| Ok(data::map(app))).await.map(Json)
}
async fn import(State(app): Server, B(b): B<Value>) -> Answer<Added> {
    off(&app, move |app| data::import(app, &b)).await.map(Json)
}
/// A download.
async fn export(State(app): Server) -> Result<Response, Fail> {
    let text = off(&app, |app| Ok(serde_json::to_string_pretty(&data::export(app)).map_err(anyhow::Error::from)?)).await?;
    let name = format!("attachment; filename=\"purrbot-data-{}.json\"", chrono::Utc::now().format("%Y-%m-%d"));
    Ok(([(header::CONTENT_TYPE, "application/json".to_string()), (header::CONTENT_DISPOSITION, name)], text).into_response())
}
