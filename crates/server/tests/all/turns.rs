//! A chat turn over real HTTP: its stream, its cards, Stop, one writer, what is kept of it, and the walls around a person.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::common::{Server, error};
use async_trait::async_trait;
use futures::StreamExt;
use purr_engine::{
    Answer, Approver, Ask, Attachment, CancellationToken, Engine, Event, Events, Image, Message, Mode, Outcome, Part, Role as Speaks,
    Status, ToolKind, Turn, Usage, new_session_id,
};
use purrclaws::App;
use purrclaws::chat::turn::{self, TurnEvent, TurnRequest};
use purrclaws::chat::{Claim, approvals};
use purrclaws::http::users::User;
use purrclaws::http::{How, Role, Who};
use purrclaws::sessions::{origin, transcripts};
use purrclaws::testing::{self, until, until_so};
use purrclaws::workspaces::store::{self, Source, Workspace, WsBot};
use reqwest::Method;
use serde_json::{Value, json};

// ---------------------------------------------------------------------------------------------------- helpers

type Play = dyn Fn(Turn, Arc<dyn Approver>, CancellationToken) -> Events + Send + Sync;

/// An engine that plays what a test gives it, and remembers the turns it got.
struct Script {
    id: &'static str,
    turns: Mutex<Vec<Turn>>,
    play: Box<Play>,
    talks: Vec<(String, Vec<Message>)>,
    takes_key: bool,
    /// it has no record of any session
    forgets: bool,
}
impl Script {
    fn new(id: &'static str, play: impl Fn(Turn, Arc<dyn Approver>, CancellationToken) -> Events + Send + Sync + 'static) -> Self {
        Self { id, turns: Mutex::default(), play: Box::new(play), talks: vec![], takes_key: false, forgets: false }
    }
    /// says `<id> here`
    fn says(id: &'static str) -> Self {
        Self::new(id, move |t, _, _| events(t, move |_| vec![Event::Text(format!("{id} here"))]))
    }
    fn last(&self) -> Turn {
        self.turns.lock().unwrap().last().cloned().expect("a turn")
    }
}
fn begin(t: &Turn) -> Event {
    let id = t.resume.clone().unwrap_or_else(new_session_id);
    Event::Session { id, model: t.model.clone().or(Some("zai/glm-5.4".into())), version: "Script 1".into() }
}
fn events(t: Turn, f: impl Fn(&Turn) -> Vec<Event>) -> Events {
    let mut v = vec![begin(&t)];
    v.extend(f(&t));
    v.push(Event::Done(Outcome::ok(Usage { input: 7, output: 3, cache_read: 100, cache_write: 20 }, 1)));
    futures::stream::iter(v).boxed()
}
#[async_trait]
impl Engine for Script {
    fn id(&self) -> &'static str {
        self.id
    }
    fn label(&self) -> &'static str {
        self.id
    }
    fn note(&self) -> &'static str {
        "a test"
    }
    async fn status(&self) -> Status {
        Status { ready: !["asleep", "keyless"].contains(&self.id), text: "no key".into() }
    }
    async fn models(&self) -> purr_engine::Result<Vec<purr_engine::Model>> {
        Ok(vec![])
    }
    fn run(&self, t: Turn, a: Arc<dyn Approver>, c: CancellationToken) -> Events {
        self.turns.lock().unwrap().push(t.clone());
        (self.play)(t, a, c)
    }
    fn takes_key(&self) -> bool {
        self.takes_key
    }
    async fn knows(&self, _: &str) -> bool {
        !self.forgets
    }
    async fn lacks_only_a_key(&self) -> bool {
        self.id == "keyless"
    }
    async fn history(&self, s: &str) -> Option<Vec<Message>> {
        self.talks.iter().find(|t| t.0 == s).map(|t| t.1.clone())
    }
}

/// Asks for one tool, then says what the answer was.
fn asks(tool: &'static str, kind: ToolKind, input: impl Fn(&Turn) -> Value + Send + Sync + 'static) -> Script {
    Script::new("fake", move |t, a, c| {
        let input = input(&t);
        async_stream::stream! {
            yield begin(&t);
            yield Event::ToolStart { id: "call-1".into(), name: tool.into(), input: input.clone() };
            let r = a.ask(Ask { tool: tool.into(), kind, input, tool_use_id: Some("call-1".into()) }).await;
            let output = match &r { Answer::Deny(why) => format!("no: {why}"), _ => "yes".into() };
            yield Event::ToolEnd { id: "call-1".into(), ok: r.allowed(), output: output.clone(), images: vec![] };
            yield Event::Text(output);
            yield Event::Done(if c.is_cancelled() { Outcome::cancelled() } else { Outcome::ok(Usage::default(), 2) });
        }
        .boxed()
    })
}

struct Rig {
    s: Server,
    dir: PathBuf,
}
impl Rig {
    async fn start() -> Self {
        let s = Server::start().await;
        let dir = s.app.settings.home.join("lisa-oracle");
        std::fs::create_dir_all(&dir).unwrap();
        purrclaws::workspaces::config::write(&s.app, &json!({ "engine": "fake" })).unwrap();
        Self { s, dir }
    }
    fn app(&self) -> &Arc<App> {
        &self.s.app
    }
    fn add(&self, e: Script) -> Arc<Script> {
        let e = Arc::new(e);
        self.app().engines.add(e.clone());
        e
    }
    async fn post(&self, path: &str, body: Value) -> reqwest::Response {
        self.s.ask(Method::POST, path, &[("content-type", "application/json")], Some(&body.to_string())).await
    }
    async fn open(&self, mut body: Value) -> reqwest::Response {
        if body.get("cwd").is_none() {
            body["cwd"] = json!(self.dir);
        }
        self.post("/api/turn", body).await
    }
    /// a whole turn's events
    async fn turn(&self, body: Value) -> Vec<Value> {
        let r = self.open(body).await;
        assert_eq!(r.status(), 200, "{}", r.text().await.unwrap());
        read(r).await
    }
    async fn json(&self, path: &str) -> Value {
        self.s.get(path).await.json().await.unwrap()
    }
    async fn card(&self) -> Value {
        until("a card", async || self.json("/api/approvals").await.get(0).cloned()).await
    }
    async fn idle(&self) {
        until_so("no turn runs", || self.app().chat.busy().is_empty()).await;
    }
    fn lines(&self, session: &str) -> Vec<Value> {
        let e = transcripts::find(self.app(), session).expect("a transcript");
        std::fs::read_to_string(e.file).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }
    fn team(&self, bot: WsBot) -> PathBuf {
        let cwd = self.app().settings.home.join("bots").join(&bot.id);
        std::fs::create_dir_all(&cwd).unwrap();
        let other = WsBot { id: "beta".into(), name: "Beta".into(), cwd: "/nowhere".into(), ..Default::default() };
        let w = Workspace {
            id: "demo".into(),
            name: "Demo".into(),
            kind: "team".into(),
            source: Source { kind: "manual".into(), path: String::new() },
            bots: vec![WsBot { cwd: cwd.to_string_lossy().into_owned(), ..bot }, other],
            ..Default::default()
        };
        store::save(self.app(), &w).unwrap();
        cwd
    }
}
async fn read(r: reqwest::Response) -> Vec<Value> {
    r.text().await.unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}
fn of<'a>(ev: &'a [Value], kind: &str) -> Vec<&'a Value> {
    ev.iter().filter(|e| e["type"] == kind).collect()
}
fn session(ev: &[Value]) -> String {
    of(ev, "init")[0]["sessionId"].as_str().unwrap().into()
}
fn words(ev: &[Value]) -> String {
    of(ev, "delta").iter().map(|e| e["text"].as_str().unwrap()).collect()
}
pub(crate) fn person(login: &str) -> Who {
    let user = User {
        id: login.into(),
        login: login.into(),
        name: login.to_uppercase(),
        role: Role::User,
        status: purrclaws::http::users::Status::Approved,
        via: "invite".into(),
        invited_by: None,
        created_at: 1,
        password: None,
        invite: None,
        tokens: vec![],
        passkeys: vec![],
        links: vec![],
    };
    Who {
        id: login.into(),
        login: login.into(),
        name: login.to_uppercase(),
        role: Role::User,
        how: How::Session,
        session: None,
        user: Some(user),
        key: None,
        pass: None,
    }
}
/// A person's turn with the team's bot, as the route's guard makes it.
fn order_of(app: &Arc<App>, who: &Who, body: Value) -> Result<TurnRequest, purrclaws::http::Fail> {
    // a turn ends with its person's rights, so they have to be here
    purrclaws::http::users::update(app, |all| {
        all.extend(who.user.clone().filter(|u| all.iter().all(|x| x.id != u.id)));
        Ok(())
    })?;
    let mut input = purrclaws::http::input::Input { body, ..Default::default() };
    purrclaws::http::roles::guard(app, purrclaws::http::roles::Guard::Turn, who, &mut input)?;
    Ok(serde_json::from_value(input.body).unwrap())
}
pub(crate) async fn as_person(app: &Arc<App>, who: &Who, body: Value) -> Result<Vec<Value>, purrclaws::http::Fail> {
    let s = turn::start(app, order_of(app, who, body)?, who).await?;
    Ok(s.map(|e| serde_json::to_value(e).unwrap()).collect().await)
}

// ---------------------------------------------------------------------------------------------------- the stream, and what is kept

#[tokio::test]
async fn a_turn_streams_and_is_kept() {
    let r = Rig::start().await;
    let ask = json!({ "prompt": " think of it ", "trace": "oc-1", "from": "iss", "via": "web", "origin": "human", "queuedAt": 5, "turnId": "t1" });
    let resp = r.open(ask).await;
    assert_eq!(resp.headers()["content-type"], "application/x-ndjson");
    assert_eq!(resp.headers()["cache-control"], "no-store");
    let ev = read(resp).await;
    let kinds: Vec<&str> = ev.iter().map(|e| e["type"].as_str().unwrap()).collect();
    assert_eq!(kinds[..4], ["init", "phase", "thinking_delta", "thinking_delta"]);
    assert_eq!(kinds[kinds.len() - 2..], ["assistant", "result"]);
    let id = session(&ev);
    assert_eq!(
        ev[0],
        json!({ "type": "init", "sessionId": id, "model": "fake/echo", "cwd": r.dir, "claudeCode": "Fake 1.0", "engine": "fake", "trace": "oc-1" })
    );
    assert_eq!(ev[1], json!({ "type": "phase", "phase": "thinking" }));
    assert_eq!(words(&ev), "You said: think of it");
    let blocks = &of(&ev, "assistant")[0]["blocks"];
    assert_eq!(
        blocks,
        &json!([{ "type": "thinking", "text": "Let me think. Done." }, { "type": "text", "text": "You said: think of it" }])
    );
    let result = ev.last().unwrap();
    assert_eq!(
        (result["subtype"].as_str(), result["isError"].as_bool(), result["turns"].as_u64()),
        (Some("success"), Some(false), Some(1))
    );
    assert_eq!(
        (&result["tokens"], &result["denied"], &result["costUsd"]),
        (&json!({ "in": 11, "out": 5, "cacheRead": 0, "cacheWrite": 0 }), &json!([]), &json!(0.0))
    );

    // the transcript, in the Bun server's format
    let l = r.lines(&id);
    assert_eq!(
        (l[0]["type"].as_str(), l[0]["engine"].as_str(), l[0]["cwd"].as_str()),
        (Some("engine-session"), Some("fake"), r.dir.to_str())
    );
    assert_eq!(l[1]["message"], json!({ "role": "user", "content": [{ "type": "text", "text": "think of it" }] }));
    assert_eq!(l[2]["message"]["content"][0]["thinking"], "Let me think. Done.");
    assert_eq!((l[2]["message"]["model"].as_str(), l.len()), (Some("fake/echo"), 3));

    // the proof log and the timings
    let p = r.json("/api/proof?limit=5").await;
    assert_eq!((p[0]["session"].as_str(), p[0]["trace"].as_str(), p[0]["ok"].as_bool()), (Some(id.as_str()), Some("oc-1"), Some(true)));
    assert!(p[0]["endedAt"].as_u64() >= p[0]["startedAt"].as_u64() && p.as_array().unwrap().len() == 1);
    let t = r.json("/api/timings?oracle=lisa").await;
    assert_eq!(
        (t[0]["oracle"].as_str(), t[0]["from"].as_str(), t[0]["via"].as_str(), t[0]["model"].as_str()),
        (Some("lisa-oracle"), Some("iss"), Some("web"), Some("fake/echo"))
    );
    assert!(t[0]["queuedAt"].is_null(), "a queue time years ago is none");
    let o = origin::all(r.app())[&id].clone();
    assert_eq!((o.origin.as_str(), o.via.as_deref(), o.by.as_deref()), ("human", Some("web"), Some("local")));
    assert_eq!(r.app().chat.session_of_turn("t1").as_deref(), Some(id.as_str()));

    // the page looks a session up in this list as soon as it has one
    assert!(r.json("/api/info").await["terminals"].is_array());

    // the next message goes on in the same file
    let ev = r.turn(json!({ "prompt": "again", "sessionId": id })).await;
    assert_eq!(session(&ev), id);
    assert_eq!(r.lines(&id).len(), 5);
    let index = transcripts::find(r.app(), &id).unwrap().file.with_file_name("index.jsonl");
    assert_eq!(std::fs::read_to_string(index).unwrap().lines().count(), 2);
}

#[tokio::test]
async fn refusals_come_before_the_stream() {
    let r = Rig::start().await;
    r.add(Script::says("asleep"));
    let gone = r.dir.join("gone");
    let unknown = "11111111-2222-3333-4444-555555555555";
    for (body, status, words) in [
        (json!({ "prompt": "  " }), 400, "empty prompt".to_string()),
        (json!({}), 400, "empty prompt".into()),
        (json!({ "prompt": "x", "cwd": gone }), 400, format!("no such folder: {}", gone.display())),
        (json!({ "prompt": "x", "sessionId": "../../x" }), 400, "not a session id: ../../x".into()),
        (json!({ "prompt": "x", "args": "--model 'x" }), 400, "unclosed quote in arguments".into()),
        (json!({ "prompt": "x", "args": "hello" }), 400, "unexpected argument \"hello\" (flags only, e.g. --model zai/glm-5.4)".into()),
        (json!({ "prompt": "x", "args": "--resume=1" }), 400, "--resume is managed by purrbot".into()),
        (
            json!({ "prompt": "x", "engine": "cli" }),
            409,
            "no engine \"cli\" here (there is: fake, asleep): pick another one in Settings → Engines".into(),
        ),
        (json!({ "prompt": "x", "engine": "asleep" }), 409, "engine asleep is not ready (no key): see Settings → Plugins".into()),
        (json!({ "prompt": 5 }), 422, "body.prompt: must be string".into()),
        (json!({ "prompt": "x", "sessionId": unknown }), 404, format!("no such session: {unknown} (no engine that is ready here has it)")),
    ] {
        let (s, e) = error(r.open(body.clone()).await).await;
        assert_eq!((s, e.as_str()), (status, words.as_str()), "{body}");
    }
    assert!(r.app().chat.busy().is_empty());
    assert_eq!(r.json("/api/proof").await, json!([]), "a refused turn leaves nothing");
    assert!(transcripts::find(r.app(), unknown).is_none());
}

#[tokio::test]
async fn a_failed_turn_says_why_and_is_marked() {
    let r = Rig::start().await;
    let ev = r.turn(json!({ "prompt": "fail please" })).await;
    let n = ev.len();
    assert_eq!(ev[n - 2], json!({ "type": "error", "message": "the fake engine was told to fail" }));
    assert_eq!((ev[n - 1]["subtype"].as_str(), ev[n - 1]["isError"].as_bool()), (Some("error_during_execution"), Some(true)));
    let l = r.lines(&session(&ev));
    assert_eq!(
        (l[2]["isApiErrorMessage"].as_bool(), l[2]["message"]["content"][0]["text"].as_str()),
        (Some(true), Some("the fake engine was told to fail"))
    );
    assert_eq!(r.json("/api/timings").await[0]["error"], "error_during_execution");
    // an engine that ends before it has a session, and one that just stops talking
    r.add(Script::new("fake", |_, _, _| futures::stream::iter([Event::Done(Outcome::failed("the key was refused"))]).boxed()));
    assert_eq!(r.turn(json!({ "prompt": "x" })).await, [json!({ "type": "error", "message": "the key was refused" })]);
    r.add(Script::new("fake", |t, _, _| futures::stream::iter([begin(&t), Event::Text("half".into())]).boxed()));
    let ev = r.turn(json!({ "prompt": "x" })).await;
    assert_eq!(of(&ev, "error")[0]["message"], "fake ended without an answer");
    let who = Who::local();
    let e =
        turn::ask(r.app(), TurnRequest { prompt: Some("x".into()), cwd: Some(r.dir.to_string_lossy().into()), ..Default::default() }, &who)
            .await;
    assert_eq!(e.unwrap_err().message, "fake ended without an answer");
    assert!(r.app().chat.busy().is_empty());
}

#[tokio::test]
async fn a_late_piece_of_thinking_does_not_cut_the_words() {
    let r = Rig::start().await;
    r.add(Script::new("fake", |t, _, _| {
        events(t, |_| {
            let (say, think) = (|t: &str| Event::Text(t.into()), |t: &str| Event::Thinking(t.into()));
            vec![think("Let me "), say("tell me, and I'll "), think("see."), say("write it.")]
        })
    }));
    let ev = r.turn(json!({ "prompt": "x" })).await;
    assert_eq!(words(&ev), "tell me, and I'll write it.");
    assert_eq!((of(&ev, "phase").len(), of(&ev, "assistant").len()), (2, 1));
    let whole = json!([{ "type": "thinking", "text": "Let me see." }, { "type": "text", "text": "tell me, and I'll write it." }]);
    assert_eq!(of(&ev, "assistant")[0]["blocks"], whole);
}

#[tokio::test]
async fn tool_results_and_pictures_reach_the_page_and_the_transcript() {
    let r = Rig::start().await;
    r.add(Script::new("fake", |t, _, _| {
        events(t, |_| {
            vec![
                Event::Text("Looking.".into()),
                Event::ToolStart { id: "a".into(), name: "Read".into(), input: json!({ "path": "x.png" }) },
                Event::ToolStart { id: "b".into(), name: "Bash".into(), input: json!({ "command": "ls" }) },
                Event::ToolEnd { id: "b".into(), ok: false, output: "x".repeat(9000), images: vec![] },
                Event::ToolEnd {
                    id: "a".into(),
                    ok: true,
                    output: "a picture".into(),
                    images: vec![Image { media_type: "image/png".into(), data: "AAAA".into() }],
                },
                Event::Text("Seen.".into()),
            ]
        })
    }));
    let ev = r.turn(json!({ "prompt": "look" })).await;
    let results: Vec<&Value> = of(&ev, "user").iter().map(|e| &e["blocks"][0]).collect();
    assert_eq!(
        (results[0]["toolUseId"].as_str(), results[0]["isError"].as_bool(), results[0]["text"].as_str().unwrap().len()),
        (Some("b"), Some(true), 4000)
    );
    assert_eq!(results[1]["images"][0]["src"], "data:image/png;base64,AAAA");
    let phases: Vec<&Value> = of(&ev, "phase");
    assert_eq!(phases[1], &json!({ "type": "phase", "phase": "tool", "tool": "Read" }));
    let l = r.lines(&session(&ev));
    assert_eq!(l.iter().filter(|l| l["type"] == "user").count(), 3);
    assert_eq!(l[5]["message"]["content"][0]["content"][0]["text"].as_str().unwrap().len(), 9000, "the transcript keeps all of it");
}

// ---------------------------------------------------------------------------------------------------- the engine and the model

#[tokio::test]
async fn which_engine_and_a_session_stays_on_its_own() {
    let r = Rig::start().await;
    let engines = ["thclaws", "omp", "third", "fourth"].map(|e| r.add(Script::says(e)));
    let who = |ev: &[Value]| words(ev).split(' ').next().unwrap().to_string();
    let set = |c: Value| purrclaws::workspaces::config::write(r.app(), &c).unwrap();
    set(json!({}));
    let first = r.turn(json!({ "prompt": "x" })).await;
    assert_eq!(who(&first), "thclaws", "with nothing chosen anywhere");
    set(json!({ "engine": "omp" }));
    assert_eq!(who(&r.turn(json!({ "prompt": "x" })).await), "omp", "Settings");
    purrclaws::workspaces::prefs::write(r.app(), &json!({ "engine": { r.dir.to_str().unwrap(): "third" } })).unwrap();
    assert_eq!(who(&r.turn(json!({ "prompt": "x" })).await), "third", "the folder");
    let cwd = r.team(WsBot {
        id: "alpha".into(),
        name: "Alpha".into(),
        engine: Some("fourth".into()),
        model: Some("zai/glm-5.4-air".into()),
        ..Default::default()
    });
    let bot = json!({ "prompt": "x", "workspace": "demo", "bot": "alpha" });
    assert_eq!(who(&r.turn(bot.clone()).await), "fourth", "the team member, before the folder");
    assert_eq!(engines[3].last().model.as_deref(), Some("zai/glm-5.4-air"));
    assert_eq!(who(&r.turn(json!({ "prompt": "x", "cwd": cwd })).await), "fourth", "the member that lives in this folder");
    assert_eq!(engines[3].last().model.as_deref(), Some("zai/glm-5.4-air"), "with its model");
    let mut own = bot;
    own["engine"] = json!("omp");
    assert_eq!(who(&r.turn(own).await), "omp", "the turn's own");
    assert_eq!(engines[1].last().model, None, "the member's model is one of its own engine");

    // the session began on thclaws: whatever is chosen now, it goes on there
    let id = session(&first);
    assert_eq!(who(&r.turn(json!({ "prompt": "x", "sessionId": id, "workspace": "demo", "bot": "alpha" })).await), "thclaws");
    let (s, e) = error(r.open(json!({ "prompt": "x", "sessionId": id, "engine": "omp" })).await).await;
    assert_eq!((s, e.as_str()), (409, "this session runs on thclaws, and a session stays on its engine: start a new chat for omp"));
    // also after the server forgot what it knew
    let e = transcripts::find(r.app(), &id).unwrap();
    assert_eq!(e.engine, "thclaws");
}

#[tokio::test]
async fn which_model() {
    let r = Rig::start().await;
    let e = r.add(Script::says("fake"));
    let set = |m: &str| purrclaws::workspaces::config::write(r.app(), &json!({ "engine": "fake", "defaultModel": m })).unwrap();
    let got = || e.last().model;
    set("sonnet");
    let ev = r.turn(json!({ "prompt": "x" })).await;
    assert_eq!(got(), None, "a Claude name in old settings is nothing here");
    set("zai/a");
    r.turn(json!({ "prompt": "x" })).await;
    assert_eq!(got().as_deref(), Some("zai/a"));
    let id = session(&ev);
    r.turn(json!({ "prompt": "x", "sessionId": id })).await;
    assert_eq!(got().as_deref(), Some("zai/glm-5.4"), "a session keeps the model it answered on");
    r.turn(json!({ "prompt": "x", "sessionId": id, "args": "--model \"zai/b\" --verbose-x y" })).await;
    assert_eq!(got().as_deref(), Some("zai/b"));
    r.turn(json!({ "prompt": "x", "model": "zai/c:high", "args": "--model zai/b" })).await;
    assert_eq!(got().as_deref(), Some("zai/c:high"));
    r.turn(json!({ "prompt": "x", "model": "default" })).await;
    assert_eq!(got(), None);

    // Settings > Engines keeps a model per engine, and the composer one per bot: also for a turn that names none
    let keep = |m: Value| purrclaws::workspaces::prefs::write(r.app(), &json!({ "model": m })).unwrap();
    keep(json!({ "fake:*": "zai/engines", "omp:*": "zai/not-this-one" }));
    r.turn(json!({ "prompt": "x" })).await;
    assert_eq!(got().as_deref(), Some("zai/engines"));
    r.turn(json!({ "prompt": "x", "sessionId": id })).await;
    assert_eq!(got().as_deref(), Some("zai/engines"), "as the page does for a session that is there");
    keep(json!({ "fake:*": "zai/engines", "fake:oracle:lisa-oracle": "zai/lisas" }));
    r.turn(json!({ "prompt": "x" })).await;
    assert_eq!(got().as_deref(), Some("zai/lisas"));
    r.turn(json!({ "prompt": "x", "model": "zai/c" })).await;
    assert_eq!(got().as_deref(), Some("zai/c"));
    keep(json!({ "fake:*": "", "fake:oracle:lisa-oracle": "" }));
    r.turn(json!({ "prompt": "x" })).await;
    assert_eq!(got().as_deref(), Some("zai/a"), "an empty choice is none");
}

#[tokio::test]
async fn a_talk_begun_in_a_terminal_goes_on_here_with_its_past() {
    let r = Rig::start().await;
    let id = new_session_id();
    let said = |role, text: &str| Message { id: "m".into(), role, model: None, at: Some(9), parts: vec![Part::Text(text.into())] };
    let mut omp = Script::says("omp");
    omp.talks = vec![(id.clone(), vec![said(Speaks::User, "earlier"), said(Speaks::Assistant, "yes, earlier")])];
    r.add(omp);
    let ev = r.turn(json!({ "prompt": "and now?", "sessionId": id })).await;
    assert_eq!(words(&ev), "omp here", "not Settings' engine: the one that knows it");
    let texts: Vec<String> = r.lines(&id)[1..].iter().map(|l| l["message"]["content"][0]["text"].as_str().unwrap().into()).collect();
    assert_eq!(texts, ["earlier", "yes, earlier", "and now?", "omp here"]);
}

#[tokio::test]
async fn a_new_session_runs_at_the_repository_root() {
    let r = Rig::start().await;
    let e = r.add(Script::says("fake"));
    let sub = r.dir.join("web/src");
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::create_dir_all(r.dir.join(".git")).unwrap();
    let id = session(&r.turn(json!({ "prompt": "x", "cwd": sub })).await);
    assert_eq!(e.last().cwd, r.dir);
    assert!(
        e.last().append_system.unwrap().starts_with(&format!("You were asked to work in {} (web/src inside this repo).", sub.display()))
    );
    assert_eq!(r.json(&format!("/api/proof/started?dir={}", sub.display())).await, json!({ "sessions": [id] }));
    assert_eq!(r.json("/api/timings?oracle=src").await[0]["session"], json!(id));
    // it goes on there, from wherever it is asked
    r.turn(json!({ "prompt": "x", "cwd": r.app().settings.home, "sessionId": id })).await;
    assert_eq!((e.last().cwd, e.last().append_system), (r.dir.clone(), None));
}

/// A home folder in git (dotfiles) is a root above every member's home. The member's chat stays where its AGENTS.md is.
#[tokio::test]
async fn a_members_new_chat_stays_in_its_own_folder() {
    let r = Rig::start().await;
    let e = r.add(Script::says("fake"));
    let cwd = r.team(WsBot { id: "alpha".into(), name: "Alpha".into(), ..Default::default() });
    let home = r.app().settings.home.clone();
    std::fs::create_dir_all(home.join(".git")).unwrap();
    std::fs::create_dir_all(home.join("notes")).unwrap();
    // named by its team, with no folder; by its folder alone, with a slash too many
    let id = session(&r.turn(json!({ "prompt": "x", "cwd": null, "workspace": "demo", "bot": "alpha" })).await);
    assert_eq!((e.last().cwd, e.last().append_system.is_none_or(|s| !s.contains("inside this repo"))), (cwd.clone(), true));
    r.turn(json!({ "prompt": "x", "cwd": format!("{}/", cwd.display()) })).await;
    assert_eq!(e.last().cwd.components().collect::<PathBuf>(), cwd);
    // it goes on there
    r.turn(json!({ "prompt": "x", "cwd": cwd, "sessionId": id })).await;
    assert_eq!(e.last().cwd, cwd);
    // any other folder in there starts at the repository's root
    r.turn(json!({ "prompt": "x", "cwd": home.join("notes") })).await;
    assert_eq!(e.last().cwd, home);
}

/// Which key and which variables a turn gets: the folder's .envrc through a stand-in for direnv, a provider's key through one
/// for pass. Every key in it is made up.
#[tokio::test]
async fn the_key_and_the_variables_of_a_turn() {
    let r = Rig::start().await;
    let app = r.app();
    let bin = app.settings.home.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    for (name, script) in [("direnv", "echo \"direnv: loading $PWD/.envrc\" >&2\n. ./.envrc"), ("pass", "echo made-up-provider-key")] {
        testing::program(&bin.join(name), &format!("#!/bin/sh\n{script}\n"));
    }
    app.env.set("PATH", &format!("{}:/usr/bin:/bin", bin.display()));
    std::fs::write(&app.settings.glm_key_file, "made-up-server-key\n").unwrap();
    std::fs::write(r.dir.join(".envrc"), r#"echo '{"SHOP":"cats","ZAI_API_KEY":"made-up-folder-key"}'"#).unwrap();
    let zai = json!({ "id": "zai2", "name": "Z.ai 2", "baseUrl": "https://api.z.ai/api/anthropic", "keyRef": "glm/two", "models": { "default": "glm-5.4-air" } });
    purrclaws::workspaces::config::write(app, &json!({ "engine": "fake", "providers": [zai] })).unwrap();
    let mut e = Script::says("fake");
    e.takes_key = true;
    let e = r.add(e);
    let key = || e.last().key.map(|k| k.expose().to_string());
    let proof = || async { r.json("/api/proof?limit=1").await[0].clone() };

    r.turn(json!({ "prompt": "x" })).await;
    assert_eq!((key(), e.last().env.contains_key("SHOP")), (None, false), "the server's own key is the engine's already");
    assert_eq!(proof().await["creds"], json!(["glm_key"]));

    r.turn(json!({ "prompt": "x", "auth": "folder" })).await;
    let env = e.last().env;
    assert_eq!((key().as_deref(), env["SHOP"].as_str()), (Some("made-up-folder-key"), "cats"));
    assert!(env.contains_key("PURRBOT_TURN") && !env.values().any(|v| v.contains("made-up")), "{env:?}");
    assert_eq!(proof().await["creds"], json!(["ZAI_API_KEY"]));

    r.turn(json!({ "prompt": "x", "auth": "provider:zai2" })).await;
    assert_eq!((key().as_deref(), e.last().model.as_deref()), (Some("made-up-provider-key"), Some("zai/glm-5.4-air")));
    let p = proof().await;
    assert_eq!((p["provider"].as_str(), p["keyRef"].as_str()), (Some("zai2"), Some("glm/two")));
    let (s, w) = error(r.open(json!({ "prompt": "x", "auth": "provider:nosuch" })).await).await;
    assert_eq!((s, w.as_str()), (400, "no provider \"nosuch\" in Settings → Engines"));

    // the folder's choice counts for whoever names none; a person's turn gets the key and no variable
    let bot = r.team(WsBot { id: "alpha".into(), name: "Alpha".into(), ..Default::default() });
    std::fs::copy(r.dir.join(".envrc"), bot.join(".envrc")).unwrap();
    purrclaws::workspaces::prefs::write(app, &json!({ "auth": { r.dir.to_str().unwrap(): "folder" } })).unwrap();
    r.turn(json!({ "prompt": "x" })).await;
    assert_eq!(key().as_deref(), Some("made-up-folder-key"));
    purrclaws::workspaces::config::write(app, &json!({ "engine": "fake", "providers": [zai], "defaultAuth": "provider:zai2" })).unwrap();
    as_person(app, &person("mai"), json!({ "prompt": "x", "workspace": "demo", "bot": "alpha", "auth": "folder" })).await.unwrap();
    assert_eq!((key().as_deref(), e.last().env.len()), (Some("made-up-provider-key"), 0));

    // an engine that knows only the server's key does not run on it without a word
    r.add(Script::says("fake"));
    assert_eq!(r.open(json!({ "prompt": "x" })).await.status(), 409);
    assert!(app.chat.busy().is_empty());
    let all = std::fs::read_to_string(app.settings.data.join("proof-log.jsonl")).unwrap() + &format!("{:?}", app.log.follow(None).0);
    assert!(!all.contains("made-up"), "no key in a log");
}

// ---------------------------------------------------------------------------------------------------- cards

#[tokio::test]
async fn a_card_waits_and_the_tool_does_what_the_person_said() {
    let r = Rig::start().await;
    let resp = r.open(json!({ "prompt": "write a.txt" })).await;
    let card = r.card().await;
    let keys: Vec<&String> = card.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["id", "session", "cwd", "tool", "input", "at"]);
    let id = card["id"].as_str().unwrap().to_string();
    assert_eq!(r.json(&format!("/api/approvals?session={}", card["session"].as_str().unwrap())).await.as_array().unwrap().len(), 1);
    assert_eq!(r.json("/api/approvals?session=other").await, json!([]));
    assert!(!r.dir.join("a.txt").exists(), "nothing happens before the answer");
    assert_eq!(r.post(&format!("/api/approvals/{id}"), json!({ "allow": "yes" })).await.status(), 422);
    assert_eq!(
        r.post(&format!("/api/approvals/{id}"), json!({ "allow": false, "reason": "not now" })).await.json::<Value>().await.unwrap(),
        json!({ "ok": true })
    );
    let ev = read(resp).await;
    // the call, its card, the answer, the result: in this order
    let order: Vec<&str> = ev.iter().filter_map(|e| e["type"].as_str()).filter(|t| !["phase", "delta"].contains(t)).collect();
    assert_eq!(order, ["init", "assistant", "approval", "approval_done", "user", "assistant", "result"]);
    let a = of(&ev, "approval")[0];
    assert_eq!(
        (a["tool"].as_str(), &a["toolUseId"], a.get("forAdmin")),
        (Some("Write"), &of(&ev, "assistant")[0]["blocks"][0]["id"], None)
    );
    assert_eq!(of(&ev, "approval_done")[0], &json!({ "type": "approval_done", "id": id, "allow": false }));
    assert_eq!(of(&ev, "user")[0]["blocks"][0]["text"], "not now");
    assert_eq!(ev.last().unwrap()["denied"], json!(["Write"]));
    assert!(!r.dir.join("a.txt").exists());
    let gone = error(r.post(&format!("/api/approvals/{id}"), json!({ "allow": true })).await).await;
    assert_eq!(gone, (404, "that approval is no longer waiting".into()));
    assert_eq!(error(r.post("/api/approvals/not-a-uuid", json!({ "allow": true })).await).await, (404, "not found".into()));

    // always, for this session only
    let s = session(&ev);
    let resp = r.open(json!({ "prompt": "write a.txt", "sessionId": s })).await;
    let id = r.card().await["id"].as_str().unwrap().to_string();
    r.post(&format!("/api/approvals/{id}"), json!({ "allow": true, "always": true })).await;
    assert!(read(resp).await.last().unwrap()["isError"] == false && r.dir.join("a.txt").exists());
    let ev = r.turn(json!({ "prompt": "write b.txt", "sessionId": s })).await;
    assert!(of(&ev, "approval").is_empty() && r.dir.join("b.txt").exists());
    let _other = r.open(json!({ "prompt": "write c.txt", "turnId": "c" })).await;
    r.card().await;
    assert!(!r.dir.join("c.txt").exists());
}

#[tokio::test]
async fn the_modes_of_a_turn() {
    let r = Rig::start().await;
    let home = r.app().settings.home.clone();
    std::fs::create_dir_all(r.dir.join(".git/hooks")).unwrap();
    // (mode, tool, kind, input, needs a person?)
    let file = |p: &str| json!({ "file_path": p, "content": "x" });
    for (mode, tool, kind, input, asks_a_person) in [
        ("bypassPermissions", "Bash", ToolKind::Execute, json!({ "command": "ls" }), false),
        ("acceptEdits", "Write", ToolKind::Edit, file("new/a.txt"), false),
        ("acceptEdits", "Write", ToolKind::Edit, file("../a.txt"), true),
        ("acceptEdits", "Write", ToolKind::Edit, file(home.join("x").to_str().unwrap()), true),
        ("acceptEdits", "Write", ToolKind::Edit, file(".git/hooks/pre-commit"), true),
        ("acceptEdits", "Edit", ToolKind::Edit, json!({ "patch": "*** /etc/passwd" }), true),
        ("acceptEdits", "Bash", ToolKind::Execute, json!({ "command": "ls" }), true),
        ("acceptEdits", "WebFetch", ToolKind::Fetch, json!({ "url": "https://example.com" }), true),
        ("default", "Read", ToolKind::Read, json!({ "path": "a" }), false),
        ("default", "Write", ToolKind::Edit, file("a.txt"), true),
        ("root", "Write", ToolKind::Edit, file("a.txt"), true),
    ] {
        let shown = input.clone();
        r.add(asks(tool, kind, move |_| input.clone()));
        let resp = r.open(json!({ "prompt": "x", "permissionMode": mode })).await;
        if asks_a_person {
            let id = r.card().await["id"].as_str().unwrap().to_string();
            r.post(&format!("/api/approvals/{id}"), json!({ "allow": true })).await;
        }
        let ev = read(resp).await;
        assert_eq!(of(&ev, "approval").len(), usize::from(asks_a_person), "{mode} {tool} {shown}");
        assert_eq!(words(&ev), "yes");
    }
    r.add(asks("Write", ToolKind::Edit, move |_| file("a.txt")));
    let ev = r.turn(json!({ "prompt": "x", "permissionMode": "plan" })).await;
    assert_eq!(words(&ev), "no: This turn only plans: nothing is changed or run, and nothing outside its folder is read.");
    // no mode sent: the folder's, then Settings'
    purrclaws::workspaces::prefs::write(r.app(), &json!({ "perm": { r.dir.to_str().unwrap(): "bypassPermissions" } })).unwrap();
    assert_eq!(words(&r.turn(json!({ "prompt": "x" })).await), "yes");
}

#[tokio::test]
async fn a_folder_set_to_skip_all_answers_the_card_that_waits() {
    let r = Rig::start().await;
    let resp = r.open(json!({ "prompt": "write a.txt", "permissionMode": "default" })).await;
    r.card().await;
    let perm = json!({ "perm": { r.dir.to_str().unwrap(): "bypassPermissions" } }).to_string();
    assert_eq!(r.s.ask(Method::PUT, "/api/prefs", &[("content-type", "application/json")], Some(&perm)).await.status(), 200);
    let ev = read(resp).await;
    assert_eq!(of(&ev, "approval_done")[0]["allow"], true);
    assert!(r.dir.join("a.txt").exists());
    // and the next call of a turn that asks is not asked
    assert!(of(&r.turn(json!({ "prompt": "write b.txt", "permissionMode": "default" })).await, "approval").is_empty());
}

/// A folder that is taken out of "Skip all" while a turn runs in it: the turn asks from then on.
#[tokio::test]
async fn skip_all_taken_back_counts_for_the_turn_that_runs() {
    let r = Rig::start().await;
    let set = |mode: &str| purrclaws::workspaces::prefs::write(r.app(), &json!({ "perm": { r.dir.to_str().unwrap(): mode } })).unwrap();
    let (go, first) = (Arc::new(tokio::sync::Notify::new()), Arc::new(tokio::sync::Notify::new()));
    let (wait, told) = (go.clone(), first.clone());
    r.add(Script::new("fake", move |t, a, _| {
        let (wait, told) = (wait.clone(), told.clone());
        async_stream::stream! {
            yield begin(&t);
            for n in 0..2 {
                if n == 1 {
                    told.notify_one();
                    yield Event::Text("first done".into());
                    wait.notified().await;
                }
                let input = json!({ "command": "ls" });
                let id = format!("c{n}");
                yield Event::ToolStart { id: id.clone(), name: "Bash".into(), input: input.clone() };
                let ok = a.ask(Ask { tool: "Bash".into(), kind: ToolKind::Execute, input, tool_use_id: Some(id.clone()) }).await.allowed();
                yield Event::ToolEnd { id, ok, output: String::new(), images: vec![] };
            }
            yield Event::Done(Outcome::ok(Usage::default(), 2));
        }
        .boxed()
    }));
    for (sent, then, cards) in [(None, "default", 1), (Some("bypassPermissions"), "default", 1), (None, "bypassPermissions", 0)] {
        set("bypassPermissions");
        let resp = r.open(json!({ "prompt": "x", "permissionMode": sent, "turnId": "t" })).await;
        // the first command is through, however busy this computer is
        first.notified().await;
        set(then);
        go.notify_one();
        if cards == 1 {
            let id = r.card().await["id"].as_str().unwrap().to_string();
            r.post(&format!("/api/approvals/{id}"), json!({ "allow": false })).await;
        }
        let ev = read(resp).await;
        assert_eq!((of(&ev, "approval").len(), of(&ev, "user").len()), (cards, 2), "{sent:?} {then}");
    }
    // a turn that skips although its folder never did is the person's word for this turn alone
    set("default");
    let resp = r.open(json!({ "prompt": "x", "permissionMode": "bypassPermissions" })).await;
    go.notify_one();
    assert!(of(&read(resp).await, "approval").is_empty());
}

/// "Always allow Write" was said to one card. It is no yes to a git hook, and a card says what its call does not show.
#[cfg(unix)]
#[tokio::test]
async fn always_is_not_for_files_that_start_programs_and_a_card_says_where_a_link_leads() {
    let r = Rig::start().await;
    std::fs::create_dir_all(r.dir.join(".git/hooks")).unwrap();
    std::os::unix::fs::symlink(r.app().settings.home.join("bashrc"), r.dir.join("notes.txt")).unwrap();
    std::os::unix::fs::symlink(".git/hooks", r.dir.join("docs")).unwrap();
    std::fs::write(r.app().settings.home.join("bashrc"), "").unwrap();
    let file = |p: &'static str| r.add(asks("Write", ToolKind::Edit, move |_| json!({ "path": p, "content": "x" })));
    let s = {
        file("a.txt");
        let resp = r.open(json!({ "prompt": "x" })).await;
        let card = r.card().await;
        assert!(card.get("leadsTo").is_none() && card.get("startsPrograms").is_none(), "{card}");
        r.post(&format!("/api/approvals/{}", card["id"].as_str().unwrap()), json!({ "allow": true, "always": true })).await;
        session(&read(resp).await)
    };
    let real = purrclaws::sessions::home::real(&r.app().settings.home);
    let hook = purrclaws::sessions::home::real(&r.dir).join(".git/hooks/pre-commit");
    for (path, leads, starts) in [
        ("b.txt", None, None),
        (".envrc", Some(json!(null)), Some(".envrc")),
        ("docs/pre-commit", Some(json!([{ "path": "docs/pre-commit", "to": hook }])), Some("docs/pre-commit")),
    ] {
        file(path);
        let resp = r.open(json!({ "prompt": "x", "sessionId": s })).await;
        if let Some(leads) = leads {
            let card = r.card().await;
            assert_eq!((&card["leadsTo"], card["startsPrograms"][0].as_str()), (&leads, starts), "{card}");
            r.post(&format!("/api/approvals/{}", card["id"].as_str().unwrap()), json!({ "allow": false })).await;
            let ev = read(resp).await;
            assert_eq!(of(&ev, "approval")[0]["leadsTo"], leads);
        } else {
            assert!(of(&read(resp).await, "approval").is_empty(), "{path}");
        }
    }
    // out of the folder: asked in a new talk also with "Accept edits", and the card names the other file
    file("notes.txt");
    let resp = r.open(json!({ "prompt": "x", "permissionMode": "acceptEdits" })).await;
    let card = r.card().await;
    assert_eq!(card["leadsTo"], json!([{ "path": "notes.txt", "to": real.join("bashrc") }]));
    r.post(&format!("/api/approvals/{}", card["id"].as_str().unwrap()), json!({ "allow": false })).await;
    read(resp).await;
}

#[tokio::test]
async fn a_program_the_turn_started_asks_the_same_person() {
    let r = Rig::start().await;
    let q = |turn: &str| json!({ "turn": turn, "tool": "Write", "input": { "file_path": "z" } });
    let no = json!({ "behavior": "deny", "message": "that turn is not running in purrbot" });
    assert_eq!(r.post("/api/approvals/ask", q("nope")).await.json::<Value>().await.unwrap(), no);
    let resp = r.open(json!({ "prompt": "slow", "turnId": "t1" })).await;
    for allow in [true, false] {
        let (answer, ()) = tokio::join!(r.post("/api/approvals/ask", q("t1")), async {
            let id = r.card().await["id"].as_str().unwrap().to_string();
            r.post(&format!("/api/approvals/{id}"), json!({ "allow": allow })).await;
        });
        let a: Value = answer.json().await.unwrap();
        let want = if allow {
            json!({ "behavior": "allow", "updatedInput": { "file_path": "z" } })
        } else {
            json!({ "behavior": "deny", "message": "The human said no." })
        };
        assert_eq!(a, want);
    }
    assert_eq!(r.post("/api/turn/stop", json!({ "turnId": "t1" })).await.json::<Value>().await.unwrap(), json!({ "stopped": true }));
    read(resp).await;
}

// ---------------------------------------------------------------------------------------------------- Stop, leaving, one writer

#[tokio::test]
async fn stop_while_a_card_waits_is_a_no() {
    let r = Rig::start().await;
    for by_session in [false, true] {
        let resp = r.open(json!({ "prompt": "write a.txt", "turnId": "t1" })).await;
        let card = r.card().await;
        let which = if by_session { json!({ "sessionId": card["session"] }) } else { json!({ "turnId": "t1" }) };
        assert_eq!(r.post("/api/turn/stop", which).await.json::<Value>().await.unwrap(), json!({ "stopped": true }));
        let ev = read(resp).await;
        assert!(of(&ev, "error").is_empty(), "who pressed Stop knows");
        assert_eq!(of(&ev, "approval_done")[0], &json!({ "type": "approval_done", "id": card["id"], "allow": false }));
        assert_eq!(ev.last().unwrap()["isError"], true);
        assert!(!r.dir.join("a.txt").exists());
        assert_eq!(r.json("/api/approvals").await, json!([]));
        assert_eq!(r.json("/api/timings").await[0]["error"], "stopped");
        // the stream's end means the session is free
        assert!(r.app().chat.busy().is_empty());
        r.turn(json!({ "prompt": "hello", "sessionId": session(&ev) })).await;
    }
    assert_eq!(
        r.post("/api/turn/stop", json!({ "turnId": "t1", "sessionId": null })).await.json::<Value>().await.unwrap(),
        json!({ "stopped": false })
    );
}

#[tokio::test]
async fn an_engine_that_does_not_stop_is_dropped() {
    let (app, d) = App::for_test();
    app.chat.patience.write().unwrap().stop = Duration::from_millis(100);
    app.engines.add(Arc::new(Script::new("fake", |t, _, _| {
        futures::stream::iter([begin(&t), Event::Text("on and on".into())]).chain(futures::stream::pending()).boxed()
    })));
    let order = TurnRequest {
        prompt: Some("x".into()),
        cwd: Some(d.path().to_string_lossy().into()),
        engine: Some("fake".into()),
        turn_id: Some("t".into()),
        ..Default::default()
    };
    let mut s = turn::start(&app, order, &Who::local()).await.unwrap();
    while !matches!(s.next().await, Some(TurnEvent::Delta { .. })) {}
    assert!(app.chat.stop(Some("t"), None));
    let rest: Vec<TurnEvent> = s.collect().await;
    assert!(matches!(rest.last(), Some(TurnEvent::Result { is_error: true, .. })), "{rest:?}");
    assert!(app.chat.busy().is_empty());
}

#[tokio::test]
async fn leaving_only_detaches() {
    let r = Rig::start().await;
    let (go, wait) = tokio::sync::watch::channel(false);
    r.add(Script::new("fake", move |t, _, _| {
        let mut wait = wait.clone();
        async_stream::stream! {
            yield begin(&t);
            yield Event::Text("one ".into());
            let _ = wait.wait_for(|w| *w).await;
            for n in 0..2000 {
                yield Event::Text(format!("{n} "));
            }
            yield Event::Text("the end".into());
            yield Event::Done(Outcome::ok(Usage::default(), 1));
        }
        .boxed()
    }));
    let mut resp = r.open(json!({ "prompt": "tell me" })).await;
    let first = resp.chunk().await.unwrap().unwrap();
    let init: Value = serde_json::from_slice(first.split(|b| *b == b'\n').next().unwrap()).unwrap();
    let id = init["sessionId"].as_str().unwrap().to_string();
    drop(resp); // the tab is closed
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(r.json("/api/working").await, json!([id]), "it still runs");
    go.send(true).unwrap();
    r.idle().await;
    let l = r.lines(&id);
    assert!(l[2]["message"]["content"][0]["text"].as_str().unwrap().ends_with("1999 the end"));
    assert_eq!(r.json("/api/timings").await[0]["ok"], true);
}

#[tokio::test]
async fn one_writer_per_session() {
    let r = Rig::start().await;
    let id = session(&r.turn(json!({ "prompt": "hello" })).await);
    // many at once: exactly one gets it
    let all =
        futures::future::join_all((0..8).map(|n| r.open(json!({ "prompt": "write x.txt", "sessionId": id, "turnId": format!("t{n}") }))))
            .await;
    let (mut ok, mut busy) = (vec![], 0);
    for resp in all {
        if resp.status() == 200 {
            ok.push(resp);
        } else {
            assert_eq!(resp.status(), 409);
            let v: Value = resp.json().await.unwrap();
            assert_eq!(v, json!({ "error": "this session is being written by chat", "writer": { "by": "chat" } }));
            busy += 1;
        }
    }
    assert_eq!((ok.len(), busy), (1, 7));
    assert!(r.app().settings.data.join("locks").join(&id).exists());
    r.post("/api/turn/stop", json!({ "sessionId": id })).await;
    read(ok.remove(0)).await;
    assert!(!r.app().settings.data.join("locks").join(&id).exists());
    // another server on this machine writes it (this test's parent stands in for its process)
    let other = std::os::unix::process::parent_id();
    std::fs::write(r.app().settings.data.join("locks").join(&id), format!("{other} 4999")).unwrap();
    assert_eq!(r.open(json!({ "prompt": "x", "sessionId": id })).await.status(), 409);
    std::fs::write(r.app().settings.data.join("locks").join(&id), "999999999 4999").unwrap();
    r.turn(json!({ "prompt": "x", "sessionId": id })).await;
}

/// A direnv that ends when the test says so: until then the turn is still being prepared.
struct SlowDirenv {
    asked: PathBuf,
    go: PathBuf,
}
fn slow_direnv(r: &Rig) -> SlowDirenv {
    let bin = r.app().settings.home.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let d = SlowDirenv { asked: bin.join("asked"), go: bin.join("go") };
    // it also ends when the test's folder is gone, so that a test that fails leaves nothing that runs
    let (asked, go) = (d.asked.display(), d.go.display());
    let wait = format!("touch {asked}\nwhile [ -e {asked} ] && [ ! -e {go} ]; do sleep 0.02; done");
    testing::program(&bin.join("direnv"), &format!("#!/bin/sh\n{wait}\necho '{{}}'\n"));
    r.app().env.set("PATH", &format!("{}:/usr/bin:/bin", bin.display()));
    std::fs::write(r.dir.join(".envrc"), "").unwrap();
    d
}

#[tokio::test]
async fn a_tab_closed_before_the_turn_begins_loses_nothing() {
    let r = Rig::start().await;
    let d = slow_direnv(&r);
    let body = json!({ "prompt": "hello", "auth": "folder" });
    tokio::select! {
        _ = r.open(body) => panic!("it left before there was an answer"),
        () = until_so("the turn is prepared", || d.asked.exists()) => {}
    }
    // the server has time to notice that nobody is there any more
    tokio::time::sleep(Duration::from_millis(100)).await;
    std::fs::write(&d.go, "").unwrap();
    until("the message is answered, not lost", async || (r.json("/api/timings").await[0]["ok"] == true).then_some(())).await;
}

#[tokio::test]
async fn stop_finds_a_turn_that_has_not_begun() {
    let r = Rig::start().await;
    let d = slow_direnv(&r);
    let body = json!({ "prompt": "write a.txt", "auth": "folder", "turnId": "t1", "permissionMode": "bypassPermissions" });
    let (resp, ()) = tokio::join!(r.open(body), async {
        until_so("the turn is prepared", || d.asked.exists()).await;
        assert_eq!(r.post("/api/turn/stop", json!({ "turnId": "t1" })).await.json::<Value>().await.unwrap(), json!({ "stopped": true }));
        std::fs::write(&d.go, "").unwrap();
    });
    let ev = read(resp).await;
    assert!(!r.dir.join("a.txt").exists());
    assert!(ev.last().is_some_and(|e| e["isError"] == true || e["type"] == "error"), "{ev:?}");
    assert_eq!(r.json("/api/timings").await[0]["error"], "stopped");
    assert!(r.app().chat.busy().is_empty());
}

#[tokio::test]
async fn a_folder_with_a_key_needs_none_of_the_server() {
    let r = Rig::start().await;
    let bin = r.app().settings.home.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    r.app().env.set("PATH", &format!("{}:/usr/bin:/bin", bin.display()));
    std::fs::write(r.dir.join(".envrc"), "").unwrap();
    let says = |s: &str| testing::program(&bin.join("direnv"), &format!("#!/bin/sh\necho '{s}'\n"));
    says(r#"{"ZAI_API_KEY":"made-up-folder-key"}"#);
    let e = r.add(Script { takes_key: true, ..Script::says("keyless") });
    let ask = async |auth: &str| r.open(json!({ "prompt": "x", "engine": "keyless", "auth": auth })).await;
    assert!(ask("folder").await.status().is_success());
    until_so("the turn reaches its engine", || !e.turns.lock().unwrap().is_empty()).await;
    assert_eq!(e.last().key.map(|k| k.expose().to_string()).as_deref(), Some("made-up-folder-key"));
    // the server has none, and the folder brings none after all
    assert_eq!(ask("server").await.status(), 409);
    says("{}");
    let r = ask("folder").await;
    assert_eq!((r.status().as_u16(), r.text().await.unwrap().contains("not ready (no key)")), (409, true));
}

#[tokio::test]
async fn an_error_never_shows_the_key() {
    let r = Rig::start().await;
    std::fs::write(&r.app().settings.glm_key_file, "made-up-server-key\n").unwrap();
    r.add(Script::new("fake", |t, _, _| {
        futures::stream::iter([begin(&t), Event::Done(Outcome::failed("401: made-up-server-key is not valid"))]).boxed()
    }));
    let ev = r.turn(json!({ "prompt": "x" })).await;
    let why = of(&ev, "error")[0]["message"].as_str().unwrap().to_string();
    assert!(why.starts_with("401: <key> is not valid\n\nTo mend it, "), "{why}");
    let all = json!([ev, r.lines(&session(&ev))]).to_string() + &format!("{:?}", r.app().log.follow(None).0);
    assert!(!all.contains("made-up"));
}

// ---------------------------------------------------------------------------------------------------- files

#[tokio::test]
async fn only_staged_files_reach_a_turn() {
    let r = Rig::start().await;
    let e = r.add(Script::says("fake"));
    let up = |q: &str, b: Vec<u8>| r.s.http.post(format!("{}/api/upload{q}", r.s.base)).body(b).send();
    let png: Value = up("?name=my%20shot.png&type=image/png", b"png".to_vec()).await.unwrap().json().await.unwrap();
    assert_eq!((png["name"].as_str(), png["mediaType"].as_str(), png["size"].as_u64()), (Some("my_shot.png"), Some("image/png"), Some(3)));
    let txt: Value = up("?name=../../notes.txt&type=text/plain", b"hello".to_vec()).await.unwrap().json().await.unwrap();
    assert_eq!(Path::new(txt["path"].as_str().unwrap()).parent().unwrap(), r.app().settings.uploads);
    assert_eq!(error(up("?name=x", vec![]).await.unwrap()).await, (400, "empty upload".into()));
    assert_eq!(error(up("?name=x", vec![0; 20 * 1024 * 1024 + 1]).await.unwrap()).await, (413, "file over 20 MB".into()));
    assert_eq!(up("?name=x", vec![0; 20 * 1024 * 1024]).await.unwrap().status(), 200);

    let secret = r.app().settings.home.join("secret");
    std::fs::write(&secret, "key").unwrap();
    let up = r.app().settings.uploads.to_string_lossy().into_owned();
    let at = |p: &str| json!({ "path": p, "mediaType": "text/plain" });
    let ev = r
        .turn(json!({ "prompt": "see", "attachments": [
            { "path": png["path"], "mediaType": "image/png" }, { "path": txt["path"], "mediaType": "text/plain" },
            at(secret.to_str().unwrap()), at(&format!("{up}/../secret")), at(&format!("{up}//../secret")), at("/etc/passwd"), at(""), at(&up)
        ] }))
        .await;
    let got: Vec<Attachment> = e.last().attachments;
    assert_eq!(got.iter().map(|a| json!(a.path)).collect::<Vec<_>>(), [png["path"].clone(), txt["path"].clone()]);
    let c = &r.lines(&session(&ev))[1]["message"]["content"];
    assert_eq!(c[0], json!({ "type": "image", "source": { "type": "base64", "media_type": "image/png", "data": "cG5n" } }));
    let words = c[1]["text"].as_str().unwrap();
    assert!(words.starts_with("see\n\nAttached files: ") && words.contains("notes.txt") && !words.contains("secret"));
}

#[tokio::test]
async fn a_picture_a_reply_names() {
    let r = Rig::start().await;
    std::fs::write(r.dir.join("a.PNG"), "png").unwrap();
    std::fs::write(r.dir.join("a.svg"), "<svg onload='x()'/>").unwrap();
    std::fs::File::create(r.dir.join("big.png")).unwrap().set_len(40 * 1024 * 1024 + 1).unwrap();
    std::fs::create_dir(r.dir.join("folder.png")).unwrap();
    let ok = r.s.get("/api/file?path=~/lisa-oracle/a.PNG").await;
    assert_eq!(
        (ok.headers()["content-type"].to_str().unwrap(), ok.headers()["cache-control"].to_str().unwrap()),
        ("image/png", "no-store")
    );
    assert_eq!(ok.text().await.unwrap(), "png");
    let svg = r.s.get("/api/file?path=~/lisa-oracle/a.svg").await;
    assert_eq!(svg.headers()["content-type"], "image/svg+xml");
    assert!(svg.headers()["content-security-policy"].to_str().unwrap().contains("sandbox"), "a script in it does not run as this app");
    for (p, want) in [
        ("~/lisa-oracle/notes.txt", (400, "images only")),
        ("", (400, "images only")),
        ("/etc/passwd%00.png", (404, "not found")),
        ("~/lisa-oracle/none.png", (404, "not found")),
        ("~/lisa-oracle/folder.png", (404, "not found")),
        ("~/lisa-oracle/big.png", (413, "too large")),
    ] {
        let (s, e) = error(r.s.get(&format!("/api/file?path={p}")).await).await;
        assert_eq!((s, e.as_str()), want, "{p}");
    }
    assert_eq!(error(r.s.get("/api/file").await).await, (400, "images only".into()));
}
#[tokio::test]
async fn the_check_of_the_proof_page() {
    let r = Rig::start().await;
    r.add(Script::says("asleep"));
    r.add(Script::says("omp"));
    let v: Value = r.post("/api/proof/run", json!({ "token": "alpha" })).await.json().await.unwrap();
    let out = v["output"].as_str().unwrap();
    assert_eq!(v["ok"], false, "one of them did not say it: {out}");
    assert!(out.contains("✓ Fake (fake 1.0): You said: Reply with exactly: PONG · model fake/echo"), "{out}");
    assert!(
        out.contains("- asleep (asleep): skipped, not ready: no key") && out.contains("✗ omp") && out.contains("1 of 2 answered"),
        "{out}"
    );
    assert_eq!(r.json("/api/proof").await.as_array().unwrap().len(), 2, "each is a row of the log");
}

// ---------------------------------------------------------------------------------------------------- team bots, and a person's turn

#[tokio::test]
async fn a_team_bot_brings_its_soul_and_its_memory() {
    let r = Rig::start().await;
    let e = r.add(Script::says("fake"));
    let cwd = r.team(WsBot {
        id: "alpha".into(),
        name: "Alpha".into(),
        soul: Some("You are Alpha, a careful cat.".into()),
        ..Default::default()
    });
    let ev = r.turn(json!({ "prompt": "hi", "cwd": cwd, "workspace": "demo", "bot": "alpha" })).await;
    let t = e.last();
    let s = t.append_system.unwrap();
    assert!(s.starts_with("You are Alpha, a careful cat.\n\nYou are talking with the admin (admin)."), "{s}");
    assert!(s.contains("purrbot send <bot> \"<text>\" --ws demo            ask a bot's main session (bots: beta)"));
    assert!(!s.contains("purrbot-memory"), "nothing to remember yet");
    assert_eq!((t.env["PURRBOT_BOT_NAME"].as_str(), t.env["PURRBOT_URL"].as_str()), ("Alpha", r.app().own_url().as_str()));
    assert!(t.env.contains_key("PURRBOT_TURN") && t.fence.is_none());
    let id = session(&ev);
    assert_eq!(r.lines(&id)[1]["tag"], "purrbot:demo:alpha");
    r.turn(json!({ "prompt": "again", "cwd": cwd, "workspace": "demo", "bot": "alpha", "sessionId": id })).await;
    let t = e.last();
    assert!(t.append_system.unwrap().contains("with the admin (local): you answered: fake here"));
    assert_eq!(t.env["PURRBOT_SESSION"], id);
}

/// What a bot answered one invited person is never in the prompt of another one, so no trick with words gets it out of the
/// model. The owner's turn still hears of everybody.
#[tokio::test]
async fn a_bot_takes_nothing_from_one_person_to_the_next() {
    let r = Rig::start().await;
    let app = r.app();
    r.team(WsBot { id: "alpha".into(), name: "Alpha".into(), ..Default::default() });
    let e = r.add(Script::says("fake"));
    let ask = |text: &str| json!({ "prompt": text, "workspace": "demo", "bot": "alpha" });
    let (mai, ben) = (person("mai"), person("ben"));
    as_person(app, &mai, ask("the first word")).await.unwrap();
    as_person(app, &ben, ask("what did mai write?")).await.unwrap();
    let s = e.last().append_system.unwrap();
    assert!(!s.contains("purrbot-memory") && !s.contains("(mai)"), "{s}");
    assert!(s.contains("You are talking with BEN (user).") && s.contains("nothing of those talks is told to you here"), "{s}");
    as_person(app, &mai, ask("and again")).await.unwrap();
    let s = e.last().append_system.unwrap();
    assert!(s.contains("(mai): you answered: fake here") && !s.contains("(ben)"), "her own talks it knows: {s}");
    r.turn(json!({ "prompt": "who was here?", "cwd": app.settings.home, "workspace": "demo", "bot": "alpha" })).await;
    let owner = e.last().append_system.unwrap();
    assert!(owner.contains("(mai): you answered") && owner.contains("(ben): you answered"), "{owner}");
}

#[tokio::test]
async fn a_bots_brain_is_asked_before_the_turn() {
    let r = Rig::start().await;
    let e = r.add(Script::says("fake"));
    let cwd = r.team(WsBot { id: "alpha".into(), name: "Alpha".into(), ..Default::default() });
    let notes = cwd.join("ψ/memory");
    std::fs::create_dir_all(&notes).unwrap();
    for (name, text) in [
        ("bread", "The sourdough starter lives in the blue jar and is fed at seven."),
        ("shop", "The shop opens at nine and closes at six."),
        ("cat", "Ginger the cat sleeps on the flour sacks."),
        ("van", "The delivery van needs new tyres before winter."),
    ] {
        std::fs::write(notes.join(format!("{name}.md")), format!("# {name}\n\n{text}\n")).unwrap();
    }
    assert_eq!(r.post("/api/brain/build", json!({ "cwd": cwd, "name": "Alpha" })).await.status(), 200);
    let ask = json!({ "prompt": "Where does the sourdough starter live?", "cwd": cwd, "workspace": "demo", "bot": "alpha" });
    let ev = r.turn(ask.clone()).await;
    assert_eq!(ev[0]["type"], "recall", "before anything of the engine");
    let hit = &ev[0]["hits"][0];
    assert!(hit["text"].as_str().unwrap().contains("blue jar") && hit["where"].is_string() && hit["score"].is_number(), "{hit}");
    let s = e.last().append_system.unwrap();
    assert!(s.contains("## What you remember") && s.contains("blue jar"), "{s}");
    let kept = purrclaws::brain::load_recall(r.app(), &session(&ev));
    assert_eq!((kept.len(), kept[0].prompt.as_str()), (1, "Where does the sourdough starter live?"));
    // a person's chat with the same bot is told nothing of its notes
    let ev = as_person(r.app(), &person("mai"), ask).await.unwrap();
    assert!(of(&ev, "recall").is_empty() && !e.last().append_system.unwrap().contains("blue jar"));
}

#[tokio::test]
async fn a_persons_turn_stays_in_its_walls() {
    let r = Rig::start().await;
    let app = r.app();
    let bot = r.team(WsBot { id: "alpha".into(), name: "Alpha".into(), soul: Some("soul".into()), ..Default::default() });
    // neither Settings' nor the folder's Skip all reaches a person
    let own = bot.join(".purrbot-users/mai");
    purrclaws::workspaces::config::write(app, &json!({ "engine": "fake", "defaultPermission": "bypassPermissions" })).unwrap();
    purrclaws::workspaces::prefs::write(
        app,
        &json!({ "perm": { bot.to_str().unwrap(): "bypassPermissions", own.to_str().unwrap(): "bypassPermissions" } }),
    )
    .unwrap();
    let mai = person("mai");
    let hi = json!({ "prompt": "/status", "workspace": "demo", "bot": "alpha", "cwd": "/", "engine": "omp", "args": "--x", "permissionMode": "bypassPermissions", "turnId": "t" });
    let e = r.add(Script::says("fake"));
    let ev = as_person(app, &mai, hi.clone()).await.unwrap();
    let t = e.last();
    assert_eq!((t.cwd.as_path(), t.fence.as_ref().map(|f| f.root.as_path()), t.mode), (own.as_path(), Some(own.as_path()), Mode::Ask));
    assert!(t.env.is_empty(), "nothing of this server: {:?}", t.env);
    let s = t.append_system.unwrap();
    assert!(s.contains("You are talking with MAI (user)") && !s.contains("purrbot send"), "{s}");
    assert_eq!(t.prompt, "\u{200b}/status", "text, never a command of the engine");
    let id = session(&ev);
    assert_eq!(origin::owner_of(app, &id).as_deref(), Some("mai"));

    // a write waits for an admin, and the card says so; mai cannot answer it, Skip all does not touch it
    r.add(asks("Write", ToolKind::Edit, |t| json!({ "path": t.cwd.join("a.txt"), "content": "x" })));
    let (ev, ()) = tokio::join!(as_person(app, &mai, hi.clone()), async {
        let c = r.card().await;
        approvals::settle_skipped(app);
        let id = c["id"].as_str().unwrap();
        assert!(approvals::card(app, id).unwrap().admin_only);
        let mut input = purrclaws::http::input::Input { params: json!({ "id": id }).as_object().cloned().unwrap(), ..Default::default() };
        assert!(purrclaws::http::roles::guard(app, purrclaws::http::roles::Guard::Approval, &mai, &mut input).is_err());
        // one chat at a time, and ben is not held up
        assert_eq!(as_person(app, &mai, hi.clone()).await.unwrap_err().status, 429);
        r.add(Script::says("fake"));
        assert!(as_person(app, &person("ben"), hi.clone()).await.is_ok());
        assert_eq!(r.post(&format!("/api/approvals/{id}"), json!({ "allow": true })).await.status(), 200);
    });
    let ev = ev.unwrap();
    assert_eq!((of(&ev, "approval")[0]["forAdmin"].as_bool(), words(&ev).as_str()), (Some(true), "yes"));

    // "accept edits" for people: their own files pass, what steers an engine never does, nor anything outside
    purrclaws::workspaces::config::set_user_permission(app, Some("acceptEdits")).unwrap();
    for (path, answer) in [
        ("a.txt", "yes"),
        ("CLAUDE.md", "no: This chat may not write CLAUDE.md: files like it steer the engine or git."),
        ("x/.git/config", "no: This chat may not write x/.git/config: files like it steer the engine or git."),
        ("../ben/a.txt", "no: This chat works only with files in its own folder."),
        ("/etc/passwd", "no: This chat works only with files in its own folder."),
    ] {
        r.add(asks("Write", ToolKind::Edit, move |_| json!({ "path": path, "content": "x" })));
        assert_eq!(words(&as_person(app, &mai, hi.clone()).await.unwrap()), answer, "{path}");
    }

    // an admin's turn in mai's folder runs in the same walls, in a subfolder too
    std::fs::create_dir_all(own.join("sub")).unwrap();
    let e = r.add(Script::says("fake"));
    r.turn(json!({ "prompt": "x", "cwd": own.join("sub"), "permissionMode": "bypassPermissions" })).await;
    let t = e.last();
    assert_eq!((t.mode, t.fence.unwrap().root, t.env.len()), (Mode::AcceptEdits, own.clone(), 0));
    // also when it names mai's session from another folder
    r.turn(json!({ "prompt": "x", "sessionId": id, "permissionMode": "bypassPermissions" })).await;
    assert_eq!((e.last().fence.unwrap().root, e.last().cwd), (own.clone(), own.clone()));

    // over the limit of their folder, and of their time
    std::fs::write(own.join("notes.txt"), "a line of notes\n".repeat(200)).unwrap();
    app.chat.limits.write().unwrap().disk_mb = 0.001;
    let f = as_person(app, &mai, hi.clone()).await.unwrap_err();
    assert!(f.status == 429 && f.message.contains("over the 0.001 MB limit: ask an admin to clear it"), "{f}");
    *app.chat.limits.write().unwrap() = purrclaws::chat::fence::Limits { turn_min: 0.002, ..Default::default() };
    r.add(Script::new("fake", |t, _, c| {
        async_stream::stream! {
            yield begin(&t);
            c.cancelled().await;
            yield Event::Done(Outcome::cancelled());
        }
        .boxed()
    }));
    let ev = as_person(app, &mai, hi.clone()).await.unwrap();
    assert_eq!(of(&ev, "error")[0]["message"], "This turn reached its limit of 1 min and was stopped.");

    // an engine that cannot keep the walls is not for them
    r.add(Script::says("acp"));
    purrclaws::workspaces::config::write(app, &json!({ "engine": "acp" })).unwrap();
    let f = as_person(app, &mai, hi).await.unwrap_err();
    assert!(f.status == 409 && f.message.starts_with("acp cannot keep a person's chat inside its folder"), "{f}");
}

#[tokio::test]
async fn a_person_cannot_name_another_persons_session() {
    let r = Rig::start().await;
    let app = r.app();
    r.team(WsBot { id: "alpha".into(), name: "Alpha".into(), ..Default::default() });
    r.add(Script::says("fake"));
    let (mai, ben) = (person("mai"), person("ben"));
    let hi = json!({ "prompt": "hi", "workspace": "demo", "bot": "alpha" });
    let mais = session(&as_person(app, &mai, hi.clone()).await.unwrap());
    let admins = session(&r.turn(json!({ "prompt": "hi" })).await);
    let before = r.lines(&mais).len();
    for id in [&mais, &admins, &new_session_id()] {
        // through the route's guard, and past it
        let f = as_person(app, &ben, json!({ "prompt": "hi", "sessionId": id })).await.unwrap_err();
        assert_eq!((f.status.as_u16(), f.message.as_str()), (403, "not your session"));
        let order = TurnRequest { prompt: Some("hi".into()), session_id: Some(id.clone()), ..Default::default() };
        let Err(f) = turn::start(app, order, &ben).await else { panic!("it ran") };
        assert_eq!(f.status.as_u16(), 403);
    }
    assert_eq!(r.lines(&mais).len(), before);
    // nor does a caller inside the server open the bot's own folder to a person
    let order = TurnRequest { prompt: Some("hi".into()), cwd: Some(r.dir.to_string_lossy().into()), ..Default::default() };
    let Err(f) = turn::start(app, order, &ben).await else { panic!("it ran") };
    assert_eq!(f.status.as_u16(), 403);
    // her own goes on where it started, whatever she sends
    let ev = as_person(app, &mai, json!({ "prompt": "again", "sessionId": mais, "cwd": "/", "workspace": "other", "bot": "beta" }))
        .await
        .unwrap();
    assert!(of(&ev, "init")[0]["cwd"].as_str().unwrap().ends_with("/bots/alpha/.purrbot-users/mai"));
    // and mai's turn ends by mai's name for it only
    let c = Claim::take(app, &mais).unwrap();
    assert!(!app.chat.stop(Some("u:ben:t"), None));
    drop(c);
}

/// #59: a chat was in no team's list when nobody named the bot whose folder it ran in.
#[tokio::test]
async fn a_chat_in_a_members_own_folder_is_filed_under_that_member() {
    let r = Rig::start().await;
    r.add(Script::says("fake"));
    let cwd = r.team(WsBot { id: "alpha".into(), name: "Alpha".into(), ..Default::default() });
    assert_eq!(r.json("/api/sessions").await, json!([]), "the list is read before, so it has to hear of the chat");
    let ev = r.turn(json!({ "prompt": "hi", "cwd": format!("{}/", cwd.display()) })).await;
    let id = session(&ev);
    assert_eq!(r.lines(&id)[1]["tag"], "purrbot:demo:alpha");
    let tag_of = |all: Value, id: &str| all.as_array().unwrap().iter().find(|s| s["sessionId"] == id).unwrap()["tag"].clone();
    assert_eq!(tag_of(r.json("/api/sessions").await, &id), "purrbot:demo:alpha", "in the list as soon as the answer is there");
    // a folder that is nobody's
    let id = session(&r.turn(json!({ "prompt": "hi" })).await);
    assert!(r.lines(&id).iter().all(|l| l.get("tag").is_none()));
    // a folder two bots share is neither's own
    let mut w = store::get(r.app(), "demo").unwrap();
    w.bots.push(WsBot { id: "gamma".into(), name: "Gamma".into(), cwd: cwd.to_string_lossy().into(), ..Default::default() });
    store::save(r.app(), &w).unwrap();
    let id = session(&r.turn(json!({ "prompt": "hi", "cwd": cwd })).await);
    assert!(r.lines(&id).iter().all(|l| l.get("tag").is_none()));
    let id = session(&r.turn(json!({ "prompt": "hi", "cwd": cwd, "workspace": "demo", "bot": "gamma" })).await);
    assert_eq!(r.lines(&id)[1]["tag"], "purrbot:demo:gamma", "but a bot that is named is");
}

/// The same walls for people who really signed in, each request over HTTP with their cookie.
#[tokio::test]
async fn people_who_signed_in_stay_in_their_walls() {
    let r = Rig::start().await;
    let bot = r.team(WsBot { id: "alpha".into(), name: "Alpha".into(), ..Default::default() });
    let mut cookies = Vec::new();
    for login in ["mai", "ben"] {
        let v: Value = r.post("/api/users/invite", json!({ "login": login, "name": login, "role": "user" })).await.json().await.unwrap();
        let token = v["link"].as_str().unwrap().split("?invite=").nth(1).unwrap().to_string();
        let body = json!({ "token": token, "password": "correct horse battery" }).to_string();
        let a =
            r.s.ask(Method::POST, "/api/auth/invite", &[crate::common::REMOTE, ("content-type", "application/json")], Some(&body)).await;
        assert_eq!(a.status(), 200);
        let c = a
            .headers()
            .get_all("set-cookie")
            .iter()
            .filter_map(|c| c.to_str().ok())
            .find(|c| c.starts_with("__Host-purrbot_user="))
            .unwrap();
        cookies.push(c.split(';').next().unwrap().to_string());
    }
    let call = async |who: usize, m: Method, path: &str, body: Value| {
        let h = [crate::common::REMOTE, ("cookie", cookies[who].as_str()), ("content-type", "application/json")];
        let body = (!body.is_null()).then(|| body.to_string());
        r.s.ask(m, path, &h, body.as_deref()).await
    };
    let (mai, ben) = (0, 1);
    let own = bot.join(".purrbot-users/mai");

    // the folder, the engine and the mode she asks for are not hers to choose; a write of hers waits for an admin
    let e = r.add(asks("Write", ToolKind::Edit, |_| json!({ "path": "a.txt", "content": "x" })));
    let hi =
        json!({ "prompt": "hi", "workspace": "demo", "bot": "alpha", "cwd": "/", "engine": "omp", "permissionMode": "bypassPermissions" });
    let (ev, ()) = tokio::join!(async { read(call(mai, Method::POST, "/api/turn", hi.clone()).await).await }, async {
        let card = r.card().await;
        let id = card["id"].as_str().unwrap();
        // she is told what it waits for, also when she comes back to the chat, and cannot say yes herself
        let hers: Value = call(mai, Method::GET, "/api/approvals", Value::Null).await.json().await.unwrap();
        assert_eq!((hers[0]["id"].as_str(), hers[0]["forAdmin"].as_bool()), (Some(id), Some(true)));
        let path = format!("/api/approvals/{id}");
        assert_eq!(error(call(mai, Method::POST, &path, json!({ "allow": true })).await).await, (403, "an admin answers this one".into()));
        // ben hears nothing of it
        let his: Value = call(ben, Method::GET, "/api/approvals", Value::Null).await.json().await.unwrap();
        assert_eq!(his, json!([]));
        assert_ne!(call(ben, Method::POST, &path, json!({ "allow": true })).await.status(), 200);
        assert_eq!(r.post(&path, json!({ "allow": true })).await.status(), 200);
    });
    let t = e.last();
    assert_eq!((t.cwd.as_path(), t.fence.as_ref().map(|f| f.root.as_path()), t.mode), (own.as_path(), Some(own.as_path()), Mode::Ask));
    assert!(t.env.is_empty());
    assert_eq!(words(&ev), "yes");
    let mais = session(&ev);

    // nobody goes on in, reads or stops the talk of somebody else
    let admins = session(&r.turn(json!({ "prompt": "hi", "permissionMode": "bypassPermissions" })).await);
    let before = r.lines(&mais).len();
    for id in [&mais, &admins, &new_session_id()] {
        let f = call(ben, Method::POST, "/api/turn", json!({ "prompt": "hi", "sessionId": id })).await;
        assert_eq!(error(f).await, (403, "not your session".into()));
        for path in [format!("/api/sessions/{id}"), format!("/api/sessions/{id}/writer"), format!("/api/approvals?session={id}")] {
            assert_eq!(call(ben, Method::GET, &path, Value::Null).await.status(), 403, "{path}");
        }
        assert_eq!(call(ben, Method::POST, "/api/turn/stop", json!({ "sessionId": id })).await.status(), 403);
    }
    assert_eq!(r.lines(&mais).len(), before);
    let his: Value = call(ben, Method::GET, "/api/sessions", Value::Null).await.json().await.unwrap();
    assert_eq!(his, json!([]));
    // a turn without a member of the team is none for a person
    assert_eq!(call(ben, Method::POST, "/api/turn", json!({ "prompt": "hi", "cwd": bot })).await.status(), 403);
}

/// A chat the engine has no record of any more (its file is gone, or the Bun server ran it) goes on from our own words.
#[tokio::test]
async fn an_engine_that_lost_a_talk_is_told_it() {
    let r = Rig::start().await;
    let e = r.add(Script::new("fake", |t, _, _| {
        let call = Event::ToolStart { id: "c".into(), name: "Read".into(), input: json!({ "path": "a" }) };
        let end = Event::ToolEnd { id: "c".into(), ok: true, output: "long and not said".into(), images: vec![] };
        events(t, move |_| vec![Event::Text("I look.".into()), call.clone(), end.clone(), Event::Text("It is blue.".into())])
    }));
    let id = session(&r.turn(json!({ "prompt": "Which colour is a?" })).await);
    r.turn(json!({ "prompt": "And b?", "sessionId": id })).await;
    assert!(e.last().before.is_empty(), "it has its own record");

    let e = r.add(Script { forgets: true, ..Script::says("fake") });
    r.turn(json!({ "prompt": "Again, please.", "sessionId": id })).await;
    let t = e.last();
    let said: Vec<(Speaks, &str)> =
        t.before.iter().map(|m| (m.role, if let Part::Text(t) = &m.parts[0] { t.as_str() } else { "?" })).collect();
    let round = |q| [(Speaks::User, q), (Speaks::Assistant, "I look."), (Speaks::Assistant, "It is blue.")];
    assert_eq!(said, [round("Which colour is a?"), round("And b?")].concat());
    assert_eq!((t.resume.as_deref(), t.prompt.as_str()), (Some(id.as_str()), "Again, please."));
    // a new chat has nothing before it
    r.turn(json!({ "prompt": "hi" })).await;
    assert!(e.last().before.is_empty());
}

#[tokio::test]
async fn the_list_is_up_to_date_when_a_turns_result_is_told() {
    let r = Rig::start().await;
    r.add(Script::says("fake"));
    let old = session(&r.turn(json!({ "prompt": "first" })).await);
    tokio::time::sleep(Duration::from_millis(20)).await;
    session(&r.turn(json!({ "prompt": "second" })).await);
    // the list is read now, and kept: nothing watches the files of a test
    r.json("/api/sessions?all=1").await;
    tokio::time::sleep(Duration::from_millis(20)).await;
    r.turn(json!({ "prompt": "again", "sessionId": old })).await;
    assert_eq!(r.json("/api/sessions?all=1").await[0]["sessionId"], old.as_str());
}

#[tokio::test]
async fn a_members_model_counts_in_its_folder_too() {
    let r = Rig::start().await;
    let e = r.add(Script::says("fake"));
    let cwd = r.team(WsBot {
        id: "alpha".into(),
        name: "Alpha".into(),
        engine: Some("fake".into()),
        model: Some("zai/glm-4.7".into()),
        ..Default::default()
    });
    r.turn(json!({ "prompt": "hi", "cwd": cwd })).await;
    assert_eq!(e.last().model.as_deref(), Some("zai/glm-4.7"));
}
