//! Rooms, tasks and "your data" over real HTTP. A bot's turn is played by [`Script`]; the last tests run the real one.

use std::sync::{Arc, Mutex};

use crate::common::{Server, error};
use async_trait::async_trait;
use purrclaws::App;
use purrclaws::chat::turn::Said;
use purrclaws::core::bus::BusEvent;
use purrclaws::http::Fail;
use purrclaws::testing;
use purrclaws::workspaces::bot_turn::{BotTurn, HereOrPeer};
use purrclaws::workspaces::store::{self, Source, Workspace, WsBot};
use purrclaws::workspaces::{rooms, tasks};
use reqwest::{Method, Response};
use serde_json::{Value, json};
use tokio::sync::Semaphore;

type Answer = Box<dyn Fn(&str, &str) -> Result<String, String> + Send + Sync>;

/// Says what the test wants (from the bot's id and its prompt) and keeps what it was asked.
struct Script {
    answer: Answer,
    asked: Mutex<Vec<(String, String, Option<String>)>>,
    /// one permit is one turn that may end
    go: Semaphore,
}
#[async_trait]
impl BotTurn for Script {
    async fn turn(&self, _: &Arc<App>, _: &str, bot: &WsBot, prompt: String, session: Option<String>) -> Result<Said, Fail> {
        self.asked.lock().unwrap().push((bot.id.clone(), prompt.clone(), session.clone()));
        self.go.acquire().await.unwrap().forget();
        let text = (self.answer)(&bot.id, &prompt).map_err(|e| Fail::new(502, e))?;
        Ok(Said { text, session: Some(session.unwrap_or_else(|| format!("s-{}", bot.id))), engine: Some("fake".into()) })
    }
}
impl Script {
    fn who(&self) -> Vec<String> {
        self.asked.lock().unwrap().iter().map(|a| a.0.clone()).collect()
    }
    fn prompt(&self, n: usize) -> String {
        self.asked.lock().unwrap()[n].1.clone()
    }
}

struct Desk {
    s: Server,
    script: Arc<Script>,
}

/// A server with the team `demo-team` (alpha, beta, gamma). `turns`: how many may end before the test lets more go.
async fn desk(turns: usize, answer: impl Fn(&str, &str) -> Result<String, String> + Send + Sync + 'static) -> Desk {
    let s = Server::start().await;
    team(&s.app);
    let script = Arc::new(Script { answer: Box::new(answer), asked: Default::default(), go: Semaphore::new(turns) });
    s.app.rooms.answer_with(script.clone());
    Desk { s, script }
}
fn team(app: &App) {
    let bot = |id: &str, name: &str| {
        let cwd = app.settings.home.join(id);
        std::fs::create_dir_all(&cwd).unwrap();
        WsBot { id: id.into(), name: name.into(), cwd: cwd.to_string_lossy().into_owned(), ..Default::default() }
    };
    let w = Workspace {
        id: "demo-team".into(),
        name: "Demo team".into(),
        kind: "team".into(),
        source: Source { kind: "fleet".into(), path: "/home/you/Code/demo-app/team.yaml".into() },
        bots: vec![bot("alpha", "Alpha"), bot("beta", "Beta"), bot("gamma", "Gamma")],
        ..Default::default()
    };
    store::save(app, &w).unwrap();
}

async fn send(s: &Server, m: Method, path: &str, body: Value) -> Response {
    s.ask(m, path, &[], Some(&body.to_string())).await
}
async fn ok(r: Response) -> Value {
    let (status, text) = (r.status(), r.text().await.unwrap());
    assert_eq!(status, 200, "{text}");
    serde_json::from_str(&text).unwrap()
}
async fn post(s: &Server, path: &str, body: Value) -> Value {
    ok(send(s, Method::POST, path, body).await).await
}
async fn get(s: &Server, path: &str) -> Value {
    ok(s.get(path).await).await
}
async fn room(s: &Server, members: &[&str]) -> String {
    let r = post(s, "/api/rooms", json!({ "workspace": "demo-team", "members": members, "name": "Release room" })).await;
    r["id"].as_str().unwrap().into()
}
/// Look until it is so.
async fn until(s: &Server, path: &str, so: impl Fn(&Value) -> bool) -> Value {
    testing::until(path, async || Some(get(s, path).await).filter(&so)).await
}
async fn quiet(s: &Server, id: &str, messages: usize) -> Value {
    until(s, &format!("/api/rooms/{id}"), |r| r["busy"].is_null() && r["messages"].as_array().unwrap().len() >= messages).await
}
fn texts(room: &Value) -> Vec<String> {
    let m = room["messages"].as_array().unwrap().iter();
    m.map(|m| format!("{}: {}", m["from"].as_str().unwrap(), m["text"].as_str().unwrap())).collect()
}

// ── rooms ──

#[tokio::test]
async fn a_room_is_made_read_back_whole_and_listed_as_a_summary() {
    let d = desk(0, |_, _| Ok("ok".into())).await;
    let made =
        post(&d.s, "/api/rooms", json!({ "workspace": "demo-team", "members": ["alpha", "nobody", "alpha"], "name": " Release room " }))
            .await;
    let id = made["id"].as_str().unwrap();
    assert_eq!(id.len(), 8);
    let want = json!({ "id": id, "name": "Release room", "workspace": "demo-team", "members": ["alpha"], "messages": [], "sessions": {}, "seen": {}, "busy": null, "createdAt": made["createdAt"] });
    assert_eq!(made, want);
    assert_eq!(get(&d.s, &format!("/api/rooms/{id}")).await, made);
    let mut row = made.clone();
    row.as_object_mut().unwrap().remove("messages");
    (row["count"], row["last"]) = (json!(0), Value::Null);
    assert_eq!(get(&d.s, "/api/rooms?workspace=demo-team").await, json!([row]));
    assert_eq!(get(&d.s, "/api/rooms?workspace=other").await, json!([]));
    let unnamed = post(&d.s, "/api/rooms", json!({ "workspace": "demo-team", "members": ["beta", "alpha"] })).await;
    assert_eq!(unnamed["name"], "Beta, Alpha");
}

// (one thread, and no await between the two posts: the chain's task cannot run in between, as on a busy machine)
#[tokio::test]
async fn a_second_message_does_not_get_into_the_first_turn() {
    let d = desk(2, |_, _| Ok("ok".into())).await;
    let id = room(&d.s, &["alpha"]).await;
    rooms::post(&d.s.app, &id, None, "the first words").unwrap();
    rooms::post(&d.s.app, &id, None, "the second words").unwrap();
    quiet(&d.s, &id, 4).await;
    assert_eq!(d.script.who(), ["alpha", "alpha"]);
    assert!(d.script.prompt(0).contains("the first words") && !d.script.prompt(0).contains("the second words"), "{}", d.script.prompt(0));
    assert!(d.script.prompt(1).contains("the second words"), "{}", d.script.prompt(1));
}

#[tokio::test]
async fn what_a_room_refuses() {
    let d = desk(0, |_, _| Ok("ok".into())).await;
    let id = room(&d.s, &["alpha"]).await;
    let say = format!("/api/rooms/{id}/messages");
    let e = async |m, path: &str, body: Value| error(send(&d.s, m, path, body).await).await;
    assert_eq!(e(Method::POST, "/api/rooms", json!({ "members": ["alpha"] })).await, (400, "no such workspace".into()));
    let none = json!({ "workspace": "demo-team", "members": ["x"] });
    assert_eq!(e(Method::POST, "/api/rooms", none).await, (400, "pick at least one bot of this workspace".into()));
    let text = json!({ "workspace": "demo-team", "members": "alpha" });
    assert_eq!(e(Method::POST, "/api/rooms", text).await, (422, "body.members: must be array".into()));
    assert_eq!(e(Method::POST, &say, json!({ "text": 5 })).await.0, 422);
    assert_eq!(e(Method::POST, &say, json!({ "text": "  " })).await, (400, "empty message".into()));
    assert_eq!(e(Method::POST, "/api/rooms/zzzzzzzz/messages", json!({ "text": "x" })).await, (400, "no such room".into()));
    assert_eq!(e(Method::PUT, "/api/rooms/zzzzzzzz", json!({ "name": "x" })).await, (400, "no such room".into()));
    assert_eq!(error(d.s.get("/api/rooms/zzzzzzzz").await).await, (404, "no such room".into()));
    for bad in ["/api/rooms/a.b", "/api/rooms/..%2Ftasks", "/api/tasks/a.b"] {
        assert_eq!(error(d.s.get(bad).await).await, (404, "not found".into()), "{bad}");
    }
}

#[tokio::test]
async fn everybody_answers_in_order_and_each_is_sent_what_is_new() {
    let d = desk(99, |who, _| Ok(format!("{who} here"))).await;
    let id = room(&d.s, &["beta", "alpha"]).await;
    let m = post(&d.s, &format!("/api/rooms/{id}/messages"), json!({ "text": " Hello all " })).await;
    assert_eq!((&m["from"], &m["name"], &m["text"]), (&json!("you"), &json!("you"), &json!("Hello all")));
    let r = quiet(&d.s, &id, 3).await;
    assert_eq!(texts(&r), ["you: Hello all", "beta: beta here", "alpha: alpha here"]);
    assert_eq!(r["sessions"], json!({ "beta": "s-beta", "alpha": "s-alpha" }));
    assert_eq!(r["seen"], json!({ "beta": 1, "alpha": 2 }));
    assert_eq!((&r["messages"][1]["on"], &r["messages"][1]["engine"]), (&json!("testbox"), &json!("fake")));
    // the native apps know a room's session by these words
    assert!(d.script.prompt(0).starts_with("You are Beta in the purrclaws room \"Release room\"."));
    post(&d.s, &format!("/api/rooms/{id}/messages"), json!({ "text": "@Beta and now?" })).await;
    let r = quiet(&d.s, &id, 5).await;
    assert_eq!(r["seen"]["beta"], 4);
    assert_eq!(d.script.who(), ["beta", "alpha", "beta"]);
    assert_eq!(d.script.prompt(2), "New in the room since your last turn:\n\n[Alpha]: alpha here\n\n[you]: @Beta and now?");
    assert_eq!(d.script.asked.lock().unwrap()[2].2.as_deref(), Some("s-beta"), "its own session goes on");
}

#[tokio::test]
async fn a_bot_hands_the_word_on_but_not_for_ever() {
    let words = |who: &str| ["@Beta you", "no, @Alpha you", "fine"][["alpha", "beta", "gamma"].iter().position(|b| *b == who).unwrap()];
    let d = desk(99, move |who, _| Ok(words(who).into())).await;
    let id = room(&d.s, &["alpha", "beta", "gamma"]).await;
    post(&d.s, &format!("/api/rooms/{id}/messages"), json!({ "text": "@alpha start" })).await;
    quiet(&d.s, &id, 8).await;
    // one bot answers at a time: a hand-off too many would come before gamma
    post(&d.s, &format!("/api/rooms/{id}/messages"), json!({ "text": "@gamma and you?" })).await;
    until(&d.s, &format!("/api/rooms/{id}"), |r| texts(r).last().unwrap().starts_with("gamma")).await;
    assert_eq!(d.script.who(), ["alpha", "beta", "alpha", "beta", "alpha", "beta", "alpha", "gamma"], "one turn and six hand-offs");
}

#[tokio::test]
async fn one_that_fails_says_why_and_the_next_one_answers() {
    let d = desk(99, |who, _| if who == "alpha" { Err("the engine was away, ask @Gamma".into()) } else { Ok("fine".into()) }).await;
    let id = room(&d.s, &["alpha", "beta", "gamma"]).await;
    post(&d.s, &format!("/api/rooms/{id}/messages"), json!({ "text": "@alpha @beta?" })).await;
    let r = quiet(&d.s, &id, 3).await;
    assert_eq!(texts(&r)[1..], ["alpha: could not answer: the engine was away, ask @Gamma", "beta: fine"]);
    assert_eq!((&r["messages"][1]["error"], &r["messages"][1]["on"]), (&json!(true), &Value::Null));
    assert_eq!(r["sessions"], json!({ "beta": "s-beta" }), "a failed turn leaves no session");
    assert_eq!(d.script.who(), ["alpha", "beta"], "an error text hands nothing on");
}

#[tokio::test]
async fn a_turn_that_breaks_does_not_leave_the_room_or_the_task_waiting() {
    let d = desk(99, |_, p| if p.contains("boom") { panic!("a bug in the engine") } else { Ok("fine".into()) }).await;
    let id = room(&d.s, &["alpha"]).await;
    let say = format!("/api/rooms/{id}/messages");
    post(&d.s, &say, json!({ "text": "boom" })).await;
    let r = quiet(&d.s, &id, 2).await;
    assert!(texts(&r)[1].contains("could not answer: the turn broke"), "{r}");
    let t = post(&d.s, "/api/tasks", json!({ "workspace": "demo-team", "bot": "alpha", "title": "boom", "run": 1 })).await;
    until(&d.s, &format!("/api/tasks/{}", t["id"].as_str().unwrap()), |t| t["status"] == "failed").await;
}

#[tokio::test]
async fn what_is_said_during_a_turn_is_kept_and_answered_after_it() {
    let d = desk(0, |who, _| Ok(format!("{who} done"))).await;
    let id = room(&d.s, &["alpha", "beta"]).await;
    let (path, say) = (format!("/api/rooms/{id}"), format!("/api/rooms/{id}/messages"));
    post(&d.s, &say, json!({ "text": "@alpha one" })).await;
    until(&d.s, &path, |r| r["busy"] == "alpha").await;
    post(&d.s, &say, json!({ "text": "@alpha two" })).await;
    // a new name and another member while a bot answers: both stay
    ok(send(&d.s, Method::PUT, &path, json!({ "name": "New name", "members": ["alpha", "gamma"] })).await).await;
    d.script.go.add_permits(99);
    let r = quiet(&d.s, &id, 4).await;
    assert_eq!(texts(&r), ["you: @alpha one", "you: @alpha two", "alpha: alpha done", "alpha: alpha done"]);
    assert_eq!((&r["name"], &r["members"], &r["seen"]["alpha"]), (&json!("New name"), &json!(["alpha", "gamma"]), &json!(3)));
    assert_eq!(d.script.prompt(1), "New in the room since your last turn:\n\n[you]: @alpha two");
}

#[tokio::test]
async fn messages_at_the_same_moment_are_all_kept() {
    let d = desk(999, |_, _| Ok("ok".into())).await;
    let id = room(&d.s, &["alpha"]).await;
    let say = format!("/api/rooms/{id}/messages");
    let sent = (0..40).map(|n| post(&d.s, &say, json!({ "text": format!("message {n}") })));
    futures::future::join_all(sent).await;
    let r = quiet(&d.s, &id, 41).await;
    let mut mine: Vec<_> = texts(&r).into_iter().filter(|t| t.starts_with("you")).collect();
    mine.sort();
    mine.dedup();
    assert_eq!(mine.len(), 40);
    let made = (0..40).map(|n| post(&d.s, "/api/tasks", json!({ "workspace": "demo-team", "bot": "beta", "title": format!("job {n}") })));
    futures::future::join_all(made).await;
    assert_eq!(get(&d.s, "/api/tasks/stats").await["todo"], 40);
    let left: Vec<_> = std::fs::read_dir(d.s.app.settings.data.join("rooms")).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(left.len(), 1, "no half-written file stays: {left:?}");
}

#[tokio::test]
async fn a_bot_that_posts_itself_is_answered_only_by_whom_it_names() {
    let d = desk(99, |_, _| Ok("ok".into())).await;
    let id = room(&d.s, &["alpha", "beta"]).await;
    let say = format!("/api/rooms/{id}/messages");
    let m = post(&d.s, &say, json!({ "text": "I am done, says @alpha", "from": "Alpha" })).await;
    assert_eq!((&m["from"], &m["name"]), (&json!("alpha"), &json!("Alpha")));
    post(&d.s, &say, json!({ "text": "@beta your turn", "from": "alpha" })).await;
    until(&d.s, &format!("/api/rooms/{id}"), |r| texts(r).last().unwrap().starts_with("beta")).await;
    assert_eq!(d.script.who(), ["beta"], "one bot answers at a time: whoever the first message called would be before beta");
    assert_eq!(post(&d.s, &say, json!({ "text": "@beta hi", "from": "a stranger" })).await["from"], "you");
}

#[tokio::test]
async fn the_page_is_told() {
    let d = desk(99, |_, _| Ok("ok".into())).await;
    let mut rx = d.s.app.bus.subscribe();
    let mut next = async || loop {
        match rx.recv().await.unwrap() {
            BusEvent::Audit => {}
            e => return serde_json::to_value(e).unwrap(),
        }
    };
    let id = room(&d.s, &["alpha"]).await;
    assert_eq!(next().await, json!({ "type": "rooms.changed", "room": id }));
    post(&d.s, "/api/tasks", json!({ "workspace": "demo-team", "bot": "alpha", "title": "x" })).await;
    assert_eq!(next().await, json!({ "type": "tasks.changed" }));
}

// ── tasks ──

#[tokio::test]
async fn a_task_is_made_changed_and_counted() {
    let d = desk(0, |_, _| Ok("ok".into())).await;
    let made = post(&d.s, "/api/tasks", json!({ "workspace": "demo-team", "bot": "Alpha", "title": " Write the release notes ", "detail": "since the last tag", "by": "beta", "extra": 1 })).await;
    let id = made["id"].as_str().unwrap();
    let want = json!({ "id": id, "title": "Write the release notes", "detail": "since the last tag", "workspace": "demo-team", "bot": "alpha", "by": "beta", "status": "todo", "createdAt": made["createdAt"] });
    assert_eq!(made, want);
    let path = format!("/api/tasks/{id}");
    assert_eq!(get(&d.s, &path).await, made);
    assert_eq!(get(&d.s, "/api/tasks/stats?workspace=demo-team").await, json!({ "todo": 1, "doing": 0, "done": 0, "failed": 0 }));
    let put = async |b: Value| send(&d.s, Method::PUT, &path, b).await;
    let t = ok(put(json!({ "status": "done", "bot": "beta", "title": " ", "detail": "" })).await).await;
    assert_eq!((&t["status"], &t["bot"], &t["title"], &t["detail"]), (&json!("done"), &json!("beta"), &made["title"], &json!("")));
    assert_eq!(ok(put(json!({ "status": "doing", "bot": "nobody" })).await).await, t, "only a run sets doing; an unknown bot is no bot");
    let r = put(json!({ "status": "later" })).await;
    assert_eq!(r.status(), 422);
    assert_eq!(r.json::<Value>().await.unwrap()["property"], "status");
    let long =
        post(&d.s, "/api/tasks", json!({ "workspace": "demo-team", "bot": "alpha", "title": "ก".repeat(300), "by": "b".repeat(90) })).await;
    assert_eq!((long["title"].as_str().unwrap().chars().count(), long["by"].as_str().unwrap().len()), (200, 60));
    assert_eq!(get(&d.s, "/api/tasks").await[0]["id"], long["id"], "the newest first");
}

#[tokio::test]
async fn what_a_task_refuses() {
    let d = desk(0, |_, _| Ok("ok".into())).await;
    let e = async |body: &str| error(d.s.ask(Method::POST, "/api/tasks", &[], Some(body)).await).await;
    assert_eq!(e(r#"{"workspace":"demo-team","bot":"alpha","title":7}"#).await.0, 422);
    assert_eq!(e(r#"{"workspace":"demo-team","bot":"alpha","title":" "}"#).await, (400, "a task needs a title".into()));
    assert_eq!(e(r#"{"workspace":"demo-team","bot":"x","title":"y"}"#).await, (400, "no such bot in this workspace".into()));
    assert_eq!(e(r#"{"bot":"alpha","title":"y"}"#).await, (400, "no such workspace".into()));
    assert_eq!(e("{nope").await.0, 400);
    assert_eq!(error(d.s.get("/api/tasks/ffffffff").await).await, (404, "no such task".into()));
    for (m, path) in [(Method::PUT, "/api/tasks/ffffffff"), (Method::POST, "/api/tasks/ffffffff/run")] {
        assert_eq!(error(send(&d.s, m, path, json!({})).await).await, (400, "no such task".into()));
    }
}

#[tokio::test]
async fn a_task_runs_once_and_its_report_is_kept() {
    let d = desk(0, |_, p| if p.contains("SLOW") { Err("no more tokens".into()) } else { Ok("Done: 3 files.".into()) }).await;
    let t = post(
        &d.s,
        "/api/tasks",
        json!({ "workspace": "demo-team", "bot": "alpha", "title": "Write the notes", "by": "beta", "run": "yes" }),
    )
    .await;
    let id = t["id"].as_str().unwrap();
    let path = format!("/api/tasks/{id}");
    assert_eq!((&t["status"], t["startedAt"].is_u64(), &t["result"]), (&json!("doing"), true, &Value::Null));
    assert_eq!(error(send(&d.s, Method::POST, &format!("{path}/run"), json!({})).await).await, (400, "already running".into()));
    assert_eq!(error(send(&d.s, Method::PUT, &path, json!({ "title": "x" })).await).await, (400, "the task is running".into()));
    d.script.go.add_permits(99);
    let t = until(&d.s, &path, |t| t["status"] != "doing").await;
    assert_eq!((&t["status"], &t["result"], &t["sessionId"]), (&json!("done"), &json!("Done: 3 files."), &json!("s-alpha")));
    // the native apps know a task's session by these words
    assert!(
        d.script
            .prompt(0)
            .starts_with(&format!("Task from beta (purrclaws task {id}): Write the notes\n\n(no more detail)\n\nDo the task."))
    );
    ok(send(&d.s, Method::PUT, &path, json!({ "title": "SLOW work" })).await).await;
    let again = post(&d.s, &format!("{path}/run"), json!({})).await;
    assert_eq!((&again["result"], &again["finishedAt"]), (&Value::Null, &Value::Null), "the old report goes when it runs again");
    let t = until(&d.s, &path, |t| t["status"] != "doing").await;
    assert_eq!((&t["status"], &t["result"]), (&json!("failed"), &json!("no more tokens")));
    assert_eq!(d.script.asked.lock().unwrap()[1].2, None, "every run is a fresh session");
}

#[tokio::test]
async fn what_ran_when_the_server_stopped_has_failed_and_says_so() {
    let d = desk(0, |_, _| Ok("ok".into())).await;
    let id = room(&d.s, &["alpha"]).await;
    post(&d.s, &format!("/api/rooms/{id}/messages"), json!({ "text": "hi" })).await;
    let t = post(&d.s, "/api/tasks", json!({ "workspace": "demo-team", "bot": "alpha", "title": "x", "run": true })).await;
    until(&d.s, &format!("/api/rooms/{id}"), |r| r["busy"] == "alpha").await;
    // another server on the same files, as after a restart
    let next = App::new(d.s.app.settings.clone());
    rooms::settle(&next);
    tasks::settle(&next);
    let t = tasks::get(&next, t["id"].as_str().unwrap()).unwrap();
    assert_eq!((t.status, t.result.as_deref()), (tasks::Status::Failed, Some("purrbot restarted while this ran")));
    assert!(t.finished_at.is_some());
    assert_eq!(rooms::get(&next, &id).unwrap().busy, None);
}

#[tokio::test]
async fn a_broken_task_file_is_never_written_over() {
    let d = desk(0, |_, _| Ok("ok".into())).await;
    let f = d.s.app.settings.data.join("tasks.json");
    let half = r#"[{"id":"a","title":"keep me""#;
    std::fs::write(&f, half).unwrap();
    assert_eq!(get(&d.s, "/api/tasks").await, json!([]));
    for (path, b) in [
        ("/api/tasks", json!({ "workspace": "demo-team", "bot": "alpha", "title": "x" })),
        ("/api/data/import", json!({ "tasks": [{ "id": "b", "title": "x", "workspace": "w", "bot": "b" }] })),
    ] {
        let (status, words) = error(send(&d.s, Method::POST, path, b).await).await;
        assert!(status == 500 && words.contains("nothing was changed") && words.contains("mv '"), "{status} {words}");
    }
    assert_eq!(std::fs::read_to_string(&f).unwrap(), half);
    // a word of an older server for a state is no reason to lose the task
    std::fs::write(&f, r#"[{"id":"a","title":"old","workspace":"w","bot":"b","status":"later","createdAt":1.5}]"#).unwrap();
    assert_eq!(get(&d.s, "/api/tasks").await[0]["status"], "todo");
}

// ── your data ──

#[tokio::test]
async fn the_map_says_what_is_where() {
    let d = desk(0, |_, _| Ok("ok".into())).await;
    room(&d.s, &["alpha"]).await;
    let kept = d.s.app.settings.transcripts.join("projects/-home-x");
    std::fs::create_dir_all(&kept).unwrap();
    std::fs::write(kept.join("a.jsonl"), "12345").unwrap();
    std::fs::write(kept.join("b.jsonl"), "123").unwrap();
    let m = get(&d.s, "/api/data").await;
    let rows: Vec<_> = m.as_array().unwrap().iter().map(|r| r["files"].as_u64().unwrap()).collect();
    assert_eq!(rows, [1, 1, 0, 0, 2]);
    assert_eq!((&m[4]["bytes"], &m[2]["bytes"]), (&json!(8), &json!(0)));
    assert_eq!(m[2]["path"], json!(d.s.app.settings.data.join("tasks.json")));
}

#[tokio::test]
async fn an_export_is_a_download_with_no_secret_in_it() {
    let d = desk(0, |_, _| Ok("ok".into())).await;
    room(&d.s, &["alpha"]).await;
    post(&d.s, "/api/tasks", json!({ "workspace": "demo-team", "bot": "alpha", "title": "x" })).await;
    let app = &d.s.app;
    let pair = purrclaws::http::pair::token(app, false).unwrap();
    std::fs::write(app.settings.data.join("users.json"), r#"[{"id":"u1","login":"ann","password":"SECRET-hash"}]"#).unwrap();
    std::fs::write(app.settings.data.join("workspaces/broken.json"), "{ not JSON SECRET").unwrap();
    std::fs::write(&app.settings.glm_key_file, "SECRET-key").unwrap();
    let r = d.s.get("/api/data/export").await;
    assert_eq!(r.headers()["content-type"], "application/json");
    let name = r.headers()["content-disposition"].to_str().unwrap().to_string();
    assert!(name.starts_with("attachment; filename=\"purrbot-data-20") && name.ends_with(".json\""), "{name}");
    let text = r.text().await.unwrap();
    assert!(!text.contains("SECRET") && !text.contains(&pair), "{text}");
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!((&v["workspaces"][0]["id"], v["rooms"].as_array().unwrap().len()), (&json!("demo-team"), 1));
    assert_eq!(v["tasks"][0]["title"], "x");
}

#[tokio::test]
async fn an_export_comes_back_on_another_machine() {
    let d = desk(99, |who, _| Ok(format!("{who} here"))).await;
    let id = room(&d.s, &["alpha"]).await;
    let say = format!("/api/rooms/{id}/messages");
    post(&d.s, &say, json!({ "text": "hello" })).await;
    quiet(&d.s, &id, 2).await;
    post(&d.s, "/api/tasks", json!({ "workspace": "demo-team", "bot": "alpha", "title": "x" })).await;
    let mut all = get(&d.s, "/api/data/export").await;
    all["tasks"][0]["status"] = json!("doing");
    assert_eq!(
        post(&d.s, "/api/data/import", all.clone()).await,
        json!({ "workspaces": 0, "rooms": 0, "messages": 0, "tasks": 0, "kept": 3 })
    );

    let there = Server::start().await;
    assert_eq!(
        post(&there, "/api/data/import", all.clone()).await,
        json!({ "workspaces": 1, "rooms": 1, "messages": 0, "tasks": 1, "kept": 0 })
    );
    let r = get(&there, &format!("/api/rooms/{id}")).await;
    assert_eq!((&r["sessions"], &r["seen"], &r["busy"], texts(&r).len()), (&json!({}), &json!({}), &Value::Null, 2));
    let t = &get(&there, "/api/tasks").await[0];
    assert_eq!((&t["status"], &t["result"]), (&json!("failed"), &json!("imported while it was running")));

    // both go on with the room; a message from the other machine is added in its time, and the bot reads it next
    let first = all["rooms"][0]["messages"][0]["at"].as_u64().unwrap();
    let theirs = all["rooms"][0]["messages"].as_array_mut().unwrap();
    theirs.push(json!({ "id": "00000009", "at": first - 1, "from": "you", "name": "you", "text": "from there", "on": "other" }));
    let added = post(&d.s, "/api/data/import", json!({ "rooms": all["rooms"], "tasks": [null, { "id": "x" }] })).await;
    assert_eq!(added, json!({ "workspaces": 0, "rooms": 0, "messages": 1, "tasks": 0, "kept": 2 }));
    post(&d.s, &say, json!({ "text": "again" })).await;
    let r = quiet(&d.s, &id, 5).await;
    assert_eq!(texts(&r)[..2], ["you: from there", "you: hello"]);
    assert!(d.script.prompt(1).contains("[you]: from there"), "{}", d.script.prompt(1));
}

#[tokio::test]
async fn a_hostile_file_writes_nothing_outside_the_data_folder() {
    let d = desk(0, |_, _| Ok("ok".into())).await;
    let home = d.s.app.settings.home.clone();
    let files = || {
        let mut v: Vec<_> = walk(&home).into_iter().filter(|p| !p.ends_with("audit.jsonl")).collect();
        v.sort();
        v
    };
    get(&d.s, "/api/data").await; // the first request makes the pairing token
    let before = files();
    let bot = json!({ "id": "b", "name": "B", "cwd": "/tmp" });
    let mut ws: Vec<Value> = ["../evil", "/tmp/evil", "..", "a/b", "", "a\0b", "..\\evil"]
        .iter()
        .map(|id| json!({ "id": id, "name": "x", "bots": [bot] }))
        .collect();
    ws.extend([
        json!({ "id": "no-bots" }),
        json!({ "id": "bad-bots", "bots": [5] }),
        json!({ "id": "bad-bot", "bots": [{ "id": "../../x", "name": "x", "cwd": "/tmp" }] }),
        Value::Null,
    ]);
    let mut rs: Vec<Value> =
        ["../evil", "../../evil", "/tmp/evil", "a/b", ""].iter().map(|id| json!({ "id": id, "messages": [] })).collect();
    rs.extend([json!({ "id": "x", "messages": "no" }), json!({ "id": "y", "messages": [], "members": 5 }), json!(5)]);
    let ts = json!([{ "id": "../x", "title": "t", "workspace": "w", "bot": "b" }, { "id": "ok" }, 7]);
    let added = post(&d.s, "/api/data/import", json!({ "workspaces": ws, "rooms": rs, "tasks": ts })).await;
    assert_eq!(added, json!({ "workspaces": 0, "rooms": 0, "messages": 0, "tasks": 0, "kept": 3 }));
    assert_eq!(files(), before);
    let (log, _) = d.s.app.log.follow(None);
    let left = log.iter().find(|e| e.kind == "data.import").expect("the log says what was left out");
    assert_eq!(left.data["leftOut"].as_array().unwrap().len(), 19, "{}", left.data);
    // of a room that is one, only messages that are some, each once
    let m = json!({ "id": "1", "at": 5, "from": "you", "name": "you", "text": "hi" });
    let room = json!({ "id": "mixed", "name": "n", "workspace": "demo-team", "members": ["alpha"], "busy": "alpha", "messages": [m, m, 7, { "id": "2" }, { "text": "no id" }] });
    assert_eq!(post(&d.s, "/api/data/import", json!({ "rooms": [room, room] })).await["rooms"], 1);
    assert_eq!(texts(&get(&d.s, "/api/rooms/mixed").await), ["you: hi"]);
    assert_eq!(error(send(&d.s, Method::POST, "/api/data/import", json!({ "tasks": "all" })).await).await.0, 422);
}
fn walk(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .flat_map(|e| if e.path().is_dir() { walk(&e.path()) } else { vec![e.path()] })
        .collect()
}

// ── the real turn ──

#[tokio::test]
async fn a_bot_of_another_machine_answers_through_its_purrbot() {
    use axum::routing::post as route;
    let seen: Arc<Mutex<Vec<Value>>> = Default::default();
    let kept = seen.clone();
    let turn = async move |axum::Json(b): axum::Json<Value>| {
        kept.lock().unwrap().push(b.clone());
        if b["prompt"] == "refuse" {
            return Err((axum::http::StatusCode::CONFLICT, r#"{"error":"busy"}"#));
        }
        if b["prompt"] == "sign in" {
            return Ok(axum::body::Body::from("<html>\n<title>Sign in</title>\n</html>"));
        }
        // cut in the middle of a line and of a character, as a network does
        let all = "{\"type\":\"init\",\"sessionId\":\"far-1\"}\n{\"type\":\"delta\",\"text\":\"สวัสดี\"}\n{\"type\":\"result\",\"subtype\":\"success\",\"sessionId\":\"far-1\"}".as_bytes();
        let parts: Vec<_> = all.chunks(7).map(|c| Ok::<_, std::io::Error>(c.to_vec())).collect();
        Ok(axum::body::Body::from_stream(futures::stream::iter(parts)))
    };
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(l, axum::Router::new().route("/api/turn", route(turn))).await });

    let (first, _dir) = App::for_test();
    let mut settings = first.settings.clone();
    settings.peers = vec![format!("http://localhost:{port}")];
    let app = App::new(settings);
    let bot = WsBot {
        id: "far".into(),
        name: "Far".into(),
        cwd: "/srv/far".into(),
        machine: Some("LOCALHOST".into()),
        token: Some("far-token".into()),
        ..Default::default()
    };
    let t = HereOrPeer::default();
    let said = t.turn(&app, "w", &bot, "hello".into(), Some("old".into())).await.unwrap();
    assert_eq!(said, Said { text: "สวัสดี".into(), session: Some("far-1".into()), engine: None });
    let want = json!({ "prompt": "hello", "cwd": "/srv/far", "permissionMode": "default", "sessionId": "old", "auth": "token:far-token" });
    assert_eq!(seen.lock().unwrap()[0], want);
    let e = t.turn(&app, "w", &bot, "refuse".into(), None).await.unwrap_err();
    assert_eq!(e.message, r#"turn failed: HTTP 409 {"error":"busy"}"#);
    let e = t.turn(&app, "w", &bot, "sign in".into(), None).await.unwrap_err();
    assert_eq!(e.message, "the purrbot on LOCALHOST sent no answer that can be read");
    // nobody listens there: the error is kept in the room, so it says nothing of the address (a password may be in it)
    let mut settings = first.settings.clone();
    settings.peers = vec!["http://ann:SECRET@localhost:1".into()];
    let e = t.turn(&App::new(settings), "w", &bot, "x".into(), None).await.unwrap_err();
    assert!(e.message.starts_with("the purrbot on LOCALHOST did not answer: ") && !e.message.contains("SECRET"), "{}", e.message);
    let lost = WsBot { machine: Some("elsewhere".into()), ..bot };
    let e = t.turn(&app, "w", &lost, "x".into(), None).await.unwrap_err();
    assert_eq!(e.message, "Far lives on elsewhere, and no purrbot peer is set for it (PURRBOT_PEERS)");
}

/// The whole way with the scripted engine. While turns are not ported, the room and the task say so; when they are, the
/// engine's words come back: this test holds for both.
#[tokio::test]
async fn a_bot_answers_through_a_real_turn() {
    let s = Server::start().await;
    team(&s.app);
    ok(send(&s, Method::PUT, "/api/config", json!({ "engine": "fake" })).await).await;
    let ported = s.ask(Method::POST, "/api/turn", &[], Some("{}")).await.status() != 501;
    let id = room(&s, &["alpha", "beta"]).await;
    post(&s, &format!("/api/rooms/{id}/messages"), json!({ "text": "good morning" })).await;
    let r = quiet(&s, &id, 3).await;
    let t = post(&s, "/api/tasks", json!({ "workspace": "demo-team", "bot": "alpha", "title": "count", "run": true })).await;
    let t = until(&s, &format!("/api/tasks/{}", t["id"].as_str().unwrap()), |t| t["status"] != "doing").await;
    if ported {
        assert!(texts(&r)[1].starts_with("alpha: You said: You are Alpha in the purrclaws room"), "{r:#}");
        assert_eq!(r["sessions"].as_object().unwrap().len(), 2);
        assert!(t["status"] == "done" && t["sessionId"].is_string(), "{t:#}");
    } else {
        assert!(texts(&r)[1..].iter().all(|m| m.contains("could not answer: not ported")), "{r:#}");
        assert_eq!(t["status"], "failed");
    }
}
