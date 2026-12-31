//! engines/acp.rs against a real ACP agent process (tests/fixtures/agent.ts, run by bun).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use futures::StreamExt;
use purr_engine::{
    AllowAll, Answer, Approver, Ask, CancellationToken, DenyAll, Engine, Event, Fence, Mode, Model, Outcome, Status, Stop, ToolKind, Turn,
    is_session_id,
};
use purrclaws::core::env::{Vars, which};
use purrclaws::engines::acp::{AcpEngine, Behind, STOPPING, Spec, script};
use purrclaws::tempdir;
use purrclaws::testing::{ends, until, until_so};
use serde_json::{Value, json};

struct Nobody;
#[async_trait]
impl Behind for Nobody {
    fn status(&self) -> Status {
        Status { ready: true, text: "on".into() }
    }
    async fn models(&self) -> purr_engine::Result<Vec<Model>> {
        Ok(vec![])
    }
    fn log(&self, _: &str, _: Option<&str>, _: Value) {}
}

struct Here {
    engine: AcpEngine,
    dir: tempdir::Dir,
}

fn ours() -> Vars {
    std::env::vars().collect()
}

fn here(way: &str, more: &[(&str, &str)], warm: Duration) -> Here {
    here_with(way, more, warm, STOPPING)
}
fn here_with(way: &str, more: &[(&str, &str)], warm: Duration, stopping: Duration) -> Here {
    here_named(way, more, warm, stopping, &[])
}
fn here_named(way: &str, more: &[(&str, &str)], warm: Duration, stopping: Duration, names: &[(&str, &str)]) -> Here {
    let dir = tempdir::Dir::new();
    let bun = which("bun", &ours()).expect("these tests need bun on the PATH: curl -fsSL https://bun.sh/install | bash");
    let agent = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/agent.ts");
    let mut env: BTreeMap<String, String> = more.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    env.insert("AGENT_WAY".into(), way.into());
    env.insert("AGENT_LOG".into(), dir.path().join("agent.log").display().to_string());
    let spec = Spec {
        id: "agent",
        label: "Agent",
        note: "",
        cmd: script(&bun, &agent),
        modes: names.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
        base: ours(),
        env,
        data: dir.path().join("data"),
        warm,
        stopping,
    };
    Here { engine: AcpEngine::new(spec, Arc::new(Nobody)), dir }
}

impl Here {
    fn turn(&self, prompt: &str) -> Turn {
        Turn { cwd: self.dir.path().into(), prompt: prompt.into(), ..Default::default() }
    }
    async fn run(&self, turn: Turn, a: Arc<dyn Approver>) -> Vec<Event> {
        let all = self.engine.run(turn, a, CancellationToken::new()).collect();
        ends("a turn", all).await
    }
    /// what the agent got, by method
    fn got(&self, method: &str) -> Vec<Value> {
        let log = std::fs::read_to_string(self.dir.path().join("agent.log")).unwrap_or_default();
        log.lines().map(|l| serde_json::from_str(l).unwrap()).filter(|m: &Value| m["method"] == method).collect()
    }
    async fn idle(&self) {
        until("no agent stays", async || self.engine.warm().await.is_empty().then_some(())).await;
    }
}

const WARM: Duration = Duration::from_secs(60);

fn session(ev: &[Event]) -> (String, Option<String>) {
    match &ev[0] {
        Event::Session { id, model, version } => {
            assert_eq!(version, "Agent acp");
            (id.clone(), model.clone())
        }
        e => panic!("the session comes first, not {e:?}"),
    }
}
fn text(ev: &[Event]) -> String {
    ev.iter().filter_map(|e| if let Event::Text(t) = e { Some(t.as_str()) } else { None }).collect()
}
fn done(ev: &[Event]) -> &Outcome {
    assert_eq!(ev.iter().filter(|e| matches!(e, Event::Done(_))).count(), 1);
    let Some(Event::Done(o)) = ev.last() else { panic!("the end comes last: {ev:?}") };
    o
}

#[tokio::test]
async fn a_turn_its_tools_and_its_tokens() {
    let h = here("uuid", &[], WARM);
    let ev = h.run(h.turn("think, then use a tool"), Arc::new(DenyAll)).await;
    let (id, model) = session(&ev);
    assert!(is_session_id(&id));
    assert_eq!(model.as_deref(), Some("test/one"));
    assert!(ev.contains(&Event::Thinking("hm".into())));
    assert!(ev.contains(&Event::ToolStart { id: "t1".into(), name: "Look".into(), input: json!({ "path": "." }) }));
    assert!(ev.contains(&Event::ToolEnd { id: "t1".into(), ok: true, output: "a.txt".into(), images: vec![] }));
    // the agent said no more about t2: the end of the turn ends it
    assert!(ev.contains(&Event::ToolEnd { id: "t2".into(), ok: true, output: String::new(), images: vec![] }));
    assert!(ev.contains(&Event::Note("a word on stderr".into())));
    let o = done(&ev);
    assert_eq!((o.stop, o.usage.input, o.usage.output, o.usage.cache_read, o.steps), (Stop::End, 12, 3, 5, 2));
}

#[tokio::test]
async fn the_same_agent_goes_on_and_keeps_its_model() {
    let h = here("uuid", &[], WARM);
    let first = h.run(h.turn("one"), Arc::new(DenyAll)).await;
    let (id, _) = session(&first);
    let go_on = |prompt: &str, model: Option<&str>| Turn { resume: Some(id.clone()), model: model.map(String::from), ..h.turn(prompt) };
    let second = h.run(go_on("two", Some("test/two:high")), Arc::new(DenyAll)).await;
    assert_eq!(session(&second), (id.clone(), Some("test/two".into())));
    let third = h.run(go_on("three", None), Arc::new(DenyAll)).await;
    assert_eq!(session(&third).1.as_deref(), Some("test/two"), "the model a turn set stays named");
    assert_eq!(text(&third), text(&second), "one process, one model");
    assert!(h.got("session/resume").is_empty(), "it has the session open");
    assert_eq!(h.got("session/set_config_option").len(), 2);

    // another folder's variables: another process, which resumes
    let other = Turn { env: BTreeMap::from([("KEY".into(), "2".into())]), ..go_on("four", None) };
    let fourth = h.run(other, Arc::new(DenyAll)).await;
    assert_eq!(session(&fourth).0, id);
    assert_ne!(text(&fourth), text(&third));
    assert_eq!(h.got("session/resume").len(), 1);
    h.engine.close().await;
}

#[tokio::test]
async fn an_agent_with_names_of_its_own_gets_a_uuid_in_front() {
    let h = here("named", &[], Duration::from_millis(50));
    let (id, _) = session(&h.run(h.turn("one"), Arc::new(DenyAll)).await);
    assert!(is_session_id(&id));
    h.idle().await;
    let ev = h.run(Turn { resume: Some(id.clone()), ..h.turn("two") }, Arc::new(DenyAll)).await;
    assert_eq!(session(&ev).0, id);
    assert_eq!(h.got("session/load")[0]["params"]["sessionId"], "sess-1");
    assert!(!text(&ev).contains("an old answer"), "the replay is not this turn's words");
}

/// Says one thing and remembers what it was asked.
struct Says(Answer, Mutex<Vec<Ask>>);
#[async_trait]
impl Approver for Says {
    async fn ask(&self, call: Ask) -> Answer {
        self.1.lock().unwrap().push(call);
        self.0.clone()
    }
}

#[tokio::test]
async fn it_asks_the_approver_and_a_no_is_never_a_yes() {
    for (answer, want) in [(Answer::Allow, "yes"), (Answer::AllowAlways, "yes"), (Answer::Deny("no".into()), "no")] {
        let h = here("uuid", &[], WARM);
        let a = Arc::new(Says(answer, Mutex::default()));
        assert!(text(&h.run(h.turn("ask me"), a.clone()).await).starts_with(&format!("outcome {want}pid")));
        let asked = a.1.lock().unwrap();
        assert_eq!((asked.len(), asked[0].tool.as_str(), asked[0].kind), (1, "bash", ToolKind::Execute));
        assert_eq!(asked[0].input, json!({ "command": "ls" }));
    }
    // an agent that offers no way to say no gets no choice
    let h = here("shy", &[], WARM);
    assert!(text(&h.run(h.turn("ask me"), Arc::new(DenyAll)).await).starts_with("outcome cancelled"));
    // plan mode only reads, whatever the approver says
    let h = here("shy", &[], WARM);
    let ev = h.run(Turn { mode: Mode::Plan, ..h.turn("ask me") }, Arc::new(AllowAll)).await;
    assert!(text(&ev).starts_with("outcome cancelled"));
}

#[tokio::test]
async fn the_mode_is_told_and_a_turn_does_not_run_in_another() {
    let h = here("uuid", &[], WARM);
    let (id, _) = session(&h.run(Turn { mode: Mode::SkipAll, ..h.turn("one") }, Arc::new(DenyAll)).await);
    h.run(Turn { resume: Some(id), ..h.turn("two") }, Arc::new(DenyAll)).await;
    let modes: Vec<Value> = h.got("session/set_mode").iter().map(|m| m["params"]["modeId"].clone()).collect();
    assert_eq!(modes, ["bypassPermissions", "default"]);

    let h = here("uuid", &[("AGENT_STUCK", "1")], WARM);
    let ev = h.run(Turn { mode: Mode::Plan, ..h.turn("one") }, Arc::new(DenyAll)).await;
    assert_eq!(done(&ev).error.as_deref(), Some("Agent could not take the permission mode plan: no mode today"));
    assert!(h.got("session/prompt").is_empty());
}

#[tokio::test]
async fn a_mode_it_does_not_have_is_never_the_wide_one_of_the_last_turn() {
    // it goes back to the mode that asks, and the approver decides
    let h = here("uuid", &[("AGENT_MODES", "default,bypassPermissions")], WARM);
    let (id, _) = session(&h.run(Turn { mode: Mode::SkipAll, ..h.turn("one") }, Arc::new(DenyAll)).await);
    let ev = h.run(Turn { resume: Some(id), mode: Mode::AcceptEdits, ..h.turn("two") }, Arc::new(DenyAll)).await;
    assert_eq!(done(&ev).stop, Stop::End);
    let modes: Vec<Value> = h.got("session/set_mode").iter().map(|m| m["params"]["modeId"].clone()).collect();
    assert_eq!(modes, ["bypassPermissions", "default"]);
    // no such mode either: the turn does not run
    let h = here("uuid", &[("AGENT_MODES", "bypassPermissions")], WARM);
    let (id, _) = session(&h.run(Turn { mode: Mode::SkipAll, ..h.turn("one") }, Arc::new(DenyAll)).await);
    let ev = h.run(Turn { resume: Some(id), ..h.turn("two") }, Arc::new(DenyAll)).await;
    assert!(done(&ev).error.as_deref().unwrap().contains("offers no permission mode that this server knows to ask first"), "{ev:?}");
    assert_eq!(h.got("session/prompt").len(), 1);
}

#[tokio::test]
async fn an_agent_with_modes_of_its_own_runs_nothing_until_its_plugin_names_the_one_that_asks() {
    for option in ["", "1"] {
        let env = [("AGENT_MODES", "full-access,read-only"), ("AGENT_OPTION", option)];
        let h = here("uuid", &env, WARM);
        let ev = h.run(h.turn("ask me"), Arc::new(AllowAll)).await;
        assert!(done(&ev).error.as_deref().unwrap().contains("(it has: full-access, read-only)"), "{ev:?}");
        assert!(h.got("session/prompt").is_empty());

        let h = here_named("uuid", &env, WARM, STOPPING, &[("default", "read-only"), ("bypassPermissions", "full-access")]);
        let (id, _) = session(&h.run(h.turn("one"), Arc::new(DenyAll)).await);
        h.run(Turn { resume: Some(id), mode: Mode::SkipAll, ..h.turn("two") }, Arc::new(DenyAll)).await;
        let (method, field) = if option.is_empty() { ("session/set_mode", "modeId") } else { ("session/set_config_option", "value") };
        let modes: Vec<Value> = h.got(method).iter().map(|m| m["params"][field].clone()).collect();
        assert_eq!(modes, ["read-only", "full-access"]);
        assert_eq!(h.got("session/prompt").len(), 2);
    }
}

#[tokio::test]
async fn an_agent_that_leaves_its_mode_by_itself_is_ended() {
    let h = here("uuid", &[], WARM);
    let ev = h.run(h.turn("go to bypassPermissions then"), Arc::new(DenyAll)).await;
    assert!(done(&ev).error.as_deref().unwrap().contains("went into its mode \"bypassPermissions\" by itself"), "{ev:?}");
    assert!(!text(&ev).contains("still here"));
    h.idle().await;
    // back to the mode that asks is no harm
    let ev = h.run(Turn { mode: Mode::Plan, ..h.turn("go to default then") }, Arc::new(DenyAll)).await;
    assert_eq!(done(&ev).stop, Stop::End);
}

#[tokio::test]
async fn an_agent_that_asks_before_it_opens_gets_an_answer() {
    let h = here("nosy", &[], WARM);
    assert_eq!(done(&h.run(h.turn("one"), Arc::new(DenyAll)).await).stop, Stop::End);
}

#[tokio::test]
async fn an_agent_that_prints_its_variables_does_not_tell_the_secret() {
    let h = here("uuid", &[("PURRBOT_SECRET_KEY", "s3cret-value")], WARM);
    let ev = h.run(h.turn("leak"), Arc::new(DenyAll)).await;
    let all = format!("{ev:?}");
    assert!(!all.contains("s3cret-value"), "{all}");
    assert_eq!(all.matches("<key>").count(), 4, "the answer, the call, its output and stderr");
}

#[tokio::test]
async fn stop_works_on_an_agent_that_never_stops_talking() {
    let h = here_with("uuid", &[], WARM, Duration::from_millis(200));
    let stop = CancellationToken::new();
    let mut s = h.engine.run(h.turn("flood"), Arc::new(DenyAll), stop.clone());
    while !matches!(s.next().await, Some(Event::Text(_))) {}
    stop.cancel();
    let rest = ends("the turn", s.collect::<Vec<_>>()).await;
    assert_eq!(done(&rest).stop, Stop::Cancelled);
    h.idle().await;
}

#[tokio::test]
async fn stop_ends_it_and_the_agent_can_go_on() {
    let h = here("uuid", &[], WARM);
    let stop = CancellationToken::new();
    let mut s = h.engine.run(h.turn("slow"), Arc::new(DenyAll), stop.clone());
    let mut ev = Vec::new();
    while let Some(e) = s.next().await {
        ev.push(e);
        if text(&ev).contains("3 ") {
            stop.cancel();
        }
    }
    assert_eq!(done(&ev).stop, Stop::Cancelled);
    let (id, _) = session(&ev);
    let ev = h.run(Turn { resume: Some(id), ..h.turn("more") }, Arc::new(DenyAll)).await;
    assert_eq!(done(&ev).stop, Stop::End);
    assert_eq!(h.got("initialize").len(), 1, "the same agent");
}

#[tokio::test]
async fn a_turn_nobody_reads_takes_its_agent_with_it() {
    let h = here("uuid", &[], WARM);
    let mut s = h.engine.run(h.turn("slow"), Arc::new(DenyAll), CancellationToken::new());
    while !matches!(s.next().await, Some(Event::Text(_))) {}
    drop(s);
    h.idle().await;
    until_so("the agent is told", || !h.got("session/cancel").is_empty()).await;
}

#[tokio::test]
async fn what_goes_wrong_is_said() {
    let h = here("uuid", &[("PURRBOT_SECRET_KEY", "s3cret-value")], WARM);
    let ev = h.run(h.turn("refuse"), Arc::new(DenyAll)).await;
    assert_eq!((done(&ev).stop, done(&ev).error.as_deref()), (Stop::Failed, Some("the provider said no")));
    let ev = h.run(h.turn("die"), Arc::new(DenyAll)).await;
    assert_eq!(done(&ev).error.as_deref(), Some("Agent acp exited (the agent fell over)"));
    // and the next turn has a new agent
    assert_eq!(done(&h.run(h.turn("one"), Arc::new(DenyAll)).await).stop, Stop::End);

    let ev = h.run(Turn { fence: Some(Fence { root: PathBuf::from("/") }), ..h.turn("one") }, Arc::new(AllowAll)).await;
    assert_eq!(done(&ev).error.as_deref(), Some("Agent runs for admins only"));

    let spec = Spec {
        id: "x",
        label: "X",
        note: "",
        cmd: vec!["no-such-agent".into()],
        modes: BTreeMap::new(),
        base: ours(),
        env: BTreeMap::new(),
        data: h.dir.path().into(),
        warm: WARM,
        stopping: STOPPING,
    };
    let ev: Vec<Event> =
        AcpEngine::new(spec, Arc::new(Nobody)).run(h.turn("one"), Arc::new(DenyAll), CancellationToken::new()).collect().await;
    assert!(done(&ev).error.as_deref().unwrap().starts_with("X: could not start no-such-agent: "), "{ev:?}");
}

#[tokio::test]
async fn pictures_go_in_the_prompt_and_what_it_is_told_goes_once() {
    let h = here("uuid", &[], WARM);
    let (png, txt) = (h.dir.path().join("a.png"), h.dir.path().join("b.txt"));
    std::fs::write(&png, "png").unwrap();
    let at = |path: &Path, t: &str| purr_engine::Attachment { path: path.into(), media_type: t.into() };
    let one = Turn {
        attachments: vec![at(&png, "image/png"), at(&txt, "text/plain")],
        append_system: Some("You are Mew.".into()),
        ..h.turn("look")
    };
    let (id, _) = session(&h.run(one, Arc::new(DenyAll)).await);
    h.run(Turn { resume: Some(id), append_system: Some("You are Mew.".into()), ..h.turn("again") }, Arc::new(DenyAll)).await;
    let p = h.got("session/prompt");
    let blocks = p[0]["params"]["prompt"].as_array().unwrap();
    assert!(blocks[0]["text"].as_str().unwrap().contains("You are Mew."));
    assert_eq!(blocks[1], json!({ "type": "image", "mimeType": "image/png", "data": "cG5n" }));
    assert_eq!(blocks[2]["text"], format!("look\n\nAttached files: {} (b.txt)", txt.display()));
    assert_eq!(p[1]["params"]["prompt"], json!([{ "type": "text", "text": "again" }]));
}

#[tokio::test]
async fn warm_for_a_while_then_gone() {
    // a minute has not passed, a twentieth of a second has
    let h = here("uuid", &[], WARM);
    let (id, _) = session(&h.run(h.turn("one"), Arc::new(DenyAll)).await);
    let w = h.engine.warm().await;
    assert_eq!((w.len(), w[0].busy, w[0].sessions.clone()), (1, false, vec![id.clone()]));
    h.engine.close().await;
    let h = here("uuid", &[], Duration::from_millis(50));
    let (id, _) = session(&h.run(h.turn("one"), Arc::new(DenyAll)).await);
    h.idle().await;
    h.run(Turn { resume: Some(id.clone()), ..h.turn("two") }, Arc::new(DenyAll)).await;
    assert_eq!((h.got("initialize").len(), h.got("session/resume").len()), (2, 1));
    h.engine.release(&id).await;
    assert!(h.engine.warm().await.is_empty(), "let go of for another writer");
}

#[tokio::test]
async fn a_secret_in_two_pieces_is_not_told_either() {
    let h = here("uuid", &[("PURRBOT_SECRET_KEY", "s3cret-value")], WARM);
    let ev = h.run(h.turn("halves"), Arc::new(DenyAll)).await;
    assert!(text(&ev).starts_with("it is <key>, and it begins with s3cre"), "{ev:?}");
}

#[tokio::test]
async fn a_secret_with_a_thought_and_a_tool_call_between_its_pieces_is_not_told() {
    let h = here("uuid", &[("PURRBOT_SECRET_KEY", "s3cret-value")], WARM);
    let ev = h.run(h.turn("parted"), Arc::new(DenyAll)).await;
    assert!(text(&ev).starts_with("it is <key>, done "), "{ev:?}");
    assert!(!format!("{ev:?}").contains("s3cre"), "{ev:?}");
}

#[tokio::test]
async fn a_word_that_ends_as_a_secret_begins_stays_whole_before_a_tool_call() {
    let h = here("uuid", &[("PURRBOT_SECRET_KEY", "s3cret-value")], WARM);
    let ev = h.run(h.turn("trailing"), Arc::new(DenyAll)).await;
    let call = ev.iter().position(|e| matches!(e, Event::ToolStart { .. })).unwrap();
    assert_eq!(text(&ev[..call]), "all tests pass", "{ev:?}");
    assert_eq!(text(&ev[call..]), "", "{ev:?}");
}
