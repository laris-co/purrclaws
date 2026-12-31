//! Every rule of the engine contract against a scripted host (`fake_host.py`): no omp, no model.

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use futures::StreamExt;
use omp_sdk::{Door, Omp, Pass, Patience};
use purr_engine::*;

const KEY: &str = "made-up-key-0123456789-abc";
/// So long may take what only has to happen: a busy machine stands still for seconds.
const LONG: Duration = Duration::from_secs(30);

struct Bed {
    omp: Omp,
    dir: tempfile::TempDir,
    key: Arc<Mutex<String>>,
}

fn bed_with(mode: &str, patience: Patience) -> Bed {
    let dir = tempfile::tempdir().unwrap();
    let key = Arc::new(Mutex::new(KEY.to_string()));
    let k = key.clone();
    let host = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fake_host.py");
    let omp = Omp::new(dir.path().join("omp"), move || Some(k.lock().unwrap().clone()))
        .sessions_in(dir.path().join("home/.omp/agent/sessions"))
        .patience(patience)
        .host_command(["python3", "-I", host, mode].iter().filter(|a| !a.is_empty()).map(Into::into).collect());
    Bed { omp, dir, key }
}
fn bed() -> Bed {
    bed_with("", Patience::default())
}

impl Bed {
    fn turn(&self, prompt: &str) -> Turn {
        Turn { cwd: self.dir.path().into(), prompt: prompt.into(), ..Default::default() }
    }
    fn start(&self, prompt: &str) -> Events {
        self.omp.run(self.turn(prompt), Arc::new(AllowAll), CancellationToken::new())
    }
    async fn all(&self, prompt: &str) -> Vec<Event> {
        told(ends(self.start(prompt).collect()).await)
    }
    async fn text(&self, prompt: &str) -> String {
        text(&self.all(prompt).await)
    }
    /// What reached the host so far, and its number.
    async fn told(&self) -> serde_json::Value {
        serde_json::from_str(&self.text("told").await).unwrap()
    }
    /// A host in the mode `slow` is loaded when this is there.
    fn let_it_load(&self) {
        std::fs::write(self.dir.path().join("omp/load"), "").unwrap();
    }
}

/// What holds for every turn: the session first and once, the end last and once, every call with its end.
fn told(ev: Vec<Event>) -> Vec<Event> {
    assert!(matches!(ev.first(), Some(Event::Session { .. })), "the session comes first: {ev:?}");
    assert!(matches!(ev.last(), Some(Event::Done(_))), "the end comes last: {ev:?}");
    let count = |f: fn(&Event) -> bool| ev.iter().filter(|e| f(e)).count();
    assert_eq!((count(|e| matches!(e, Event::Session { .. })), count(|e| matches!(e, Event::Done(_)))), (1, 1));
    let mut open = vec![];
    for e in &ev {
        match e {
            Event::ToolStart { id, .. } => open.push(id),
            Event::ToolEnd { id, .. } => {
                let n = open.iter().position(|o| *o == id).unwrap_or_else(|| panic!("{id} ended and never started: {ev:?}"));
                open.remove(n);
            }
            _ => {}
        }
    }
    assert!(open.is_empty(), "calls without an end: {open:?}");
    assert!(!format!("{ev:?}").contains(KEY), "a key in an event");
    ev
}
fn text(ev: &[Event]) -> String {
    ev.iter().filter_map(|e| if let Event::Text(t) = e { Some(t.as_str()) } else { None }).collect()
}
fn end(ev: &[Event]) -> &Outcome {
    let Some(Event::Done(o)) = ev.last() else { panic!("no end: {ev:?}") };
    o
}
fn result(ev: &[Event]) -> (bool, String) {
    ev.iter().find_map(|e| if let Event::ToolEnd { ok, output, .. } = e { Some((*ok, output.clone())) } else { None }).expect("a result")
}
/// A turn that never ends fails its test instead of stopping it.
async fn ends<T>(f: impl Future<Output = T>) -> T {
    tokio::time::timeout(LONG * 3, f).await.expect("it ends")
}
async fn until(what: &str, mut f: impl FnMut() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(t.elapsed() < LONG, "{what} did not happen");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}
/// The same for what the host says of itself.
async fn until_told(b: &Bed, what: &str, f: impl Fn(&serde_json::Value) -> bool) -> serde_json::Value {
    let t = Instant::now();
    loop {
        let v = b.told().await;
        if f(&v) {
            return v;
        }
        assert!(t.elapsed() < LONG, "{what} did not happen: {v}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}
fn running(pid: i64) -> bool {
    // a zombie waits only for its parent to look: it is gone
    std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| !s.contains(") Z "))
        || (!Path::new("/proc").exists()
            && std::process::Command::new("kill").args(["-0", &pid.to_string()]).status().is_ok_and(|s| s.success()))
}

/// Answers from a list, and remembers what it was asked.
#[derive(Default)]
struct Scripted {
    answers: Mutex<Vec<Answer>>,
    asked: Mutex<Vec<Ask>>,
}
#[async_trait]
impl Approver for Scripted {
    async fn ask(&self, call: Ask) -> Answer {
        self.asked.lock().unwrap().push(call);
        self.answers.lock().unwrap().remove(0)
    }
}
/// Nobody ever answers.
struct Silent(Arc<AtomicUsize>);
#[async_trait]
impl Approver for Silent {
    async fn ask(&self, _: Ask) -> Answer {
        self.0.fetch_add(1, Ordering::SeqCst);
        std::future::pending().await
    }
}
/// The channel to the person is broken.
struct Broken;
#[async_trait]
impl Approver for Broken {
    async fn ask(&self, _: Ask) -> Answer {
        panic!("(this panic belongs to the test)")
    }
}

#[tokio::test]
async fn a_turn_in_order_with_its_usage() {
    let b = bed();
    let ev = b.all("hello").await;
    let Event::Session { id, model, .. } = &ev[0] else { panic!() };
    assert!(is_session_id(id));
    assert_eq!(model.as_deref(), Some("zai/glm-5.4"));
    assert_eq!(ev[1], Event::Thinking("hm".into()));
    assert_eq!(text(&ev), "Hello there");
    let o = end(&ev);
    assert_eq!((o.stop, o.steps, o.cost_usd, o.api_ms), (Stop::End, 2, 0.5, Some(40)));
    assert_eq!(o.usage, Usage { input: 7, output: 3, cache_read: 2, cache_write: 1 });
}

#[tokio::test]
async fn everything_in_a_turn_reaches_the_host() {
    let b = bed();
    let id = new_session_id();
    let turn = Turn {
        resume: Some(id.clone()),
        model: Some("zai/glm-4.5:high".into()),
        mode: Mode::Plan,
        append_system: Some("be brief".into()),
        fence: Some(Fence { root: "/fenced".into() }),
        env: [("COLOR".to_string(), "blue".to_string())].into(),
        attachments: vec![Attachment { path: "/up/a.png".into(), media_type: "image/png".into() }],
        ..b.turn("order")
    };
    let ev = told(b.omp.run(turn, Arc::new(DenyAll), CancellationToken::new()).collect().await);
    assert!(matches!(&ev[0], Event::Session { id: i, model: Some(m), .. } if *i == id && m == "zai/glm-4.5"));
    let o: serde_json::Value = serde_json::from_str(&text(&ev)).unwrap();
    assert_eq!((o["session"].as_str(), o["resume"].as_bool(), o["plan"].as_bool()), (Some(id.as_str()), Some(true), Some(true)));
    assert_eq!(
        (o["model"].as_str(), o["append"].as_str(), o["fence"].as_str()),
        (Some("zai/glm-4.5:high"), Some("be brief"), Some("/fenced"))
    );
    assert_eq!((o["env"]["COLOR"].as_str(), o["attachments"][0]["mediaType"].as_str()), (Some("blue"), Some("image/png")));
    // a new session: its id is made here and told to the host
    let ev = b.all("order").await;
    let o: serde_json::Value = serde_json::from_str(&text(&ev)).unwrap();
    assert!(matches!(&ev[0], Event::Session { id, .. } if o["session"] == id.as_str() && o["resume"] == false));
    // a path is not an id: it never gets to a file name
    let ev = told(
        b.omp.run(Turn { resume: Some("../../x".into()), ..b.turn("hello") }, Arc::new(AllowAll), CancellationToken::new()).collect().await,
    );
    assert_eq!(end(&ev).stop, Stop::Failed);
}

#[tokio::test]
async fn it_asks_and_the_answer_counts() {
    let b = bed();
    let a = Arc::new(Scripted::default());
    *a.answers.lock().unwrap() = vec![Answer::Allow, Answer::AllowAlways, Answer::Deny("not on a Tuesday".into())];
    let mut said = vec![];
    for call in ["ask bash execute", "ask web_search fetch", "ask write edit"] {
        let ev = told(b.omp.run(b.turn(call), a.clone(), CancellationToken::new()).collect().await);
        assert!(matches!(&ev[1], Event::ToolStart { id, .. } if id == "call-1"), "told before it is asked: {ev:?}");
        said.push(result(&ev));
    }
    assert_eq!(said[0], (true, "it ran".to_string()));
    assert_eq!(said[1], (true, "it ran".to_string()), "always is a yes for this call; the server remembers it");
    assert_eq!(said[2], (false, "denied: not on a Tuesday".to_string()), "the reason goes along");
    let asked = a.asked.lock().unwrap();
    assert_eq!(asked.iter().map(|q| q.kind).collect::<Vec<_>>(), [ToolKind::Execute, ToolKind::Fetch, ToolKind::Edit]);
    assert_eq!(
        (asked[0].tool.as_str(), asked[0].tool_use_id.as_deref(), asked[0].input["path"].as_str()),
        ("bash", Some("call-1"), Some("x"))
    );
}

#[tokio::test]
async fn a_tool_that_does_more_than_its_name_says_asks_under_another_name() {
    let b = bed();
    let a = Arc::new(Scripted::default());
    *a.answers.lock().unwrap() = vec![Answer::AllowAlways];
    let ev = told(b.omp.run(b.turn("ask read fetch read (fetch)"), a.clone(), CancellationToken::new()).collect().await);
    assert!(matches!(&ev[1], Event::ToolStart { name, .. } if name == "read"), "the call keeps the tool's name: {ev:?}");
    assert_eq!(a.asked.lock().unwrap()[0].tool, "read (fetch)", "always is remembered by this name");
}

#[tokio::test]
async fn nobody_there_is_a_no() {
    let b = bed();
    let ev = told(b.omp.run(b.turn("ask bash execute"), Arc::new(Broken), CancellationToken::new()).collect().await);
    assert_eq!(result(&ev), (false, "denied: nobody could answer".to_string()));

    // stopped while the card waits
    let (asked, stop) = (Arc::new(AtomicUsize::new(0)), CancellationToken::new());
    let turn = tokio::spawn(b.omp.run(b.turn("ask bash execute"), Arc::new(Silent(asked.clone())), stop.clone()).collect::<Vec<_>>());
    until("the question", || asked.load(Ordering::SeqCst) == 1).await;
    stop.cancel();
    let ev = told(turn.await.unwrap());
    assert_eq!(end(&ev).stop, Stop::Cancelled);
    assert!(!result(&ev).0, "the call did not run");
}

#[tokio::test]
async fn many_turns_and_each_its_own_stop() {
    let b = bed();
    let stop = CancellationToken::new();
    let long = tokio::spawn(b.omp.run(b.turn("hang"), Arc::new(AllowAll), stop.clone()).collect::<Vec<_>>());
    let other = tokio::spawn(b.omp.run(b.turn("hang"), Arc::new(AllowAll), CancellationToken::new()).collect::<Vec<_>>());
    let many = futures::future::join_all((0..20).map(|_| b.text("hello"))).await;
    assert!(many.iter().all(|t| t == "Hello there"));
    stop.cancel();
    assert_eq!(end(&told(long.await.unwrap())).stop, Stop::Cancelled);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!other.is_finished(), "the other one goes on");
    other.abort();

    let done = CancellationToken::new();
    done.cancel();
    let ev = told(b.omp.run(b.turn("hello"), Arc::new(AllowAll), done).collect().await);
    assert_eq!((ev.len(), end(&ev).stop), (2, Stop::Cancelled), "stopped before it began: nothing runs");
}

#[tokio::test]
async fn a_turn_nobody_reads_is_stopped() {
    let b = bed();
    let mut s = b.start("hang");
    while !matches!(s.next().await, Some(Event::ToolStart { .. })) {}
    drop(s);
    until_told(&b, "the stop", |v| v["cancelled"].as_array().unwrap().len() == 1).await;
}

#[tokio::test]
async fn a_host_that_dies_fails_its_turns_and_the_next_one_starts_a_new_host() {
    let b = bed();
    let beside = tokio::spawn(b.start("hang").collect::<Vec<_>>());
    let first: serde_json::Value = serde_json::from_str(&b.text("told").await).unwrap();
    let ev = b.all("die").await;
    let o = end(&ev);
    assert_eq!((o.stop, text(&ev).as_str()), (Stop::Failed, "and then "));
    let why = o.error.clone().unwrap();
    assert!(why.contains("omp's host stopped") && why.contains("signal: 9") && why.contains("send the message again"), "{why}");
    assert!(why.contains("out of luck with <key>"), "its last words, without the key: {why}");
    assert_eq!(end(&told(beside.await.unwrap())).stop, Stop::Failed, "the turn beside it hears it too");

    let again: serde_json::Value = serde_json::from_str(&b.text("told").await).unwrap();
    assert_ne!(first["pid"], again["pid"]);
    assert_eq!(b.text("hello").await, "Hello there");
}

#[tokio::test]
async fn a_host_that_keeps_dying_is_not_started_for_ever() {
    let b = bed_with("", Patience { starts: 3, ..Default::default() });
    for _ in 0..3 {
        assert!(end(&b.all("die").await).error.as_ref().unwrap().contains("stopped"));
    }
    let ev = b.all("hello").await;
    let why = end(&ev).error.clone().unwrap();
    assert!(why.contains("stopped 3 times in a minute"), "{why}");
}

#[tokio::test]
async fn stop_while_omp_loads_does_not_stop_the_load() {
    let b = bed_with("slow", Patience { starts: 1, ..Default::default() });
    for _ in 0..5 {
        let stop = CancellationToken::new();
        let turn = b.omp.run(b.turn("hello"), Arc::new(AllowAll), stop.clone()).collect::<Vec<_>>();
        let (ev, ()) = tokio::join!(turn, async {
            tokio::time::sleep(Duration::from_millis(40)).await;
            stop.cancel();
        });
        assert_eq!(end(&told(ev)).stop, Stop::Cancelled);
    }
    b.let_it_load();
    assert_eq!(b.text("hello").await, "Hello there", "one start was enough for all of them");
    // the server goes down while omp loads: nobody waits for that
    let b = bed_with("slow", Patience::default());
    let turn = tokio::spawn(b.start("hello").collect::<Vec<_>>());
    tokio::time::sleep(Duration::from_millis(200)).await;
    // it never loads here: whoever waits for that waits for ever
    tokio::time::timeout(LONG, b.omp.close()).await.expect("it does not wait");
    assert!(end_error(&told(turn.await.unwrap())).contains("going down"));
}

#[tokio::test]
async fn a_host_that_says_a_lot_while_it_loads_still_loads() {
    let b = bed_with("chatty", Patience { start: LONG, ..Default::default() });
    assert_eq!(b.text("hello").await, "Hello there");
}

#[tokio::test]
async fn a_host_that_does_not_load_says_why() {
    for (mode, says) in [("never", "no SDK here"), ("broken", "bad key <key>")] {
        let b = bed_with(mode, Patience::default());
        let why = end(&b.all("hello").await).error.clone().unwrap();
        assert!(why.contains(says) && !why.contains(KEY), "{why}");
        assert!(b.omp.models().await.is_err());
    }
    // the whole bed stays: taken out of it alone, the client would write into a folder that is gone already, and leave it
    let nowhere = bed();
    let b = nowhere.omp.host_command(vec!["/nothing/here".into()]);
    let ev: Vec<_> = b.run(Turn::default(), Arc::new(AllowAll), CancellationToken::new()).collect().await;
    assert!(end(&told(ev)).error.as_ref().unwrap().contains("/nothing/here"));
}

#[tokio::test]
async fn a_turn_that_floods_ends_and_the_others_do_not_notice() {
    let b = bed();
    let mut flood = b.start("flood");
    // its reader looks once and goes to sleep
    while !matches!(flood.next().await, Some(Event::Text(_))) {}
    // however long 64 MB take on a busy machine: the host hears that this turn is stopped
    let t = Instant::now();
    loop {
        assert_eq!(b.text("hello").await, "Hello there");
        let v: serde_json::Value = serde_json::from_str(&b.text("told").await).unwrap();
        if v["cancelled"].as_array().unwrap().len() == 1 {
            break;
        }
        assert!(t.elapsed() < Duration::from_secs(60), "the flood was not stopped");
    }
    let mut got = 0;
    let end = loop {
        match flood.next().await.expect("an end") {
            Event::Text(t) => got += t.len(),
            Event::Done(o) => break o,
            e => panic!("{e:?}"),
        }
    };
    assert!(got <= 65 << 20, "{got} bytes were kept");
    assert_eq!(end.stop, Stop::Failed);
    assert!(end.error.unwrap().contains("more than could be shown"));
    assert_eq!(b.text("hello").await, "Hello there", "the same host goes on");
    // a line without an end is no reason to eat all memory: that host is stopped
    let ev = b.all("endless").await;
    assert!(end_error(&ev).contains("a line without an end"), "{}", end_error(&ev));
    assert_eq!(b.text("hello").await, "Hello there");
}
fn end_error(ev: &[Event]) -> String {
    end(ev).error.clone().unwrap_or_default()
}

#[tokio::test]
async fn a_host_that_stands_still_is_replaced() {
    let b = bed_with("", Patience { answer: Duration::from_millis(900), starts: 100, ..Default::default() });
    let first = b.told().await["pid"].clone();
    let ev = b.all("stuck").await;
    assert!(end_error(&ev).contains("did not answer"), "{}", end_error(&ev));
    // (a machine that stands still for 900 ms makes the next one look stuck as well)
    let t = Instant::now();
    while b.text("hello").await != "Hello there" {
        assert!(t.elapsed() < LONG, "no host takes its place");
    }
    assert_ne!(b.told().await["pid"], first);
}

/// Quiet is not stuck: a turn may think for as long as it likes when the host still answers.
#[tokio::test]
async fn a_host_that_answers_may_think_for_long() {
    for answer in [1, 2, 4, 8, 16] {
        let b = bed_with("", Patience { answer: Duration::from_secs(answer), ..Default::default() });
        let mut s = b.start("deaf");
        while !matches!(s.next().await, Some(Event::Text(_))) {}
        // five questions, a third of the patience apart at least: a host that says nothing meanwhile would be gone
        let pings = || std::fs::read(b.dir.path().join("omp/pings")).map_or(0, |p| p.len());
        let asked = async {
            while pings() < 5 {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        let first = async {
            tokio::select! {
                _ = s.next() => false,
                () = asked => true,
            }
        };
        // stopped: when the machine stood still for that long, more patience helps; when it is wrong, none does
        if ends(first).await {
            return;
        }
    }
    panic!("a host that answers is stopped however patient we are");
}

#[tokio::test]
async fn stop_ends_a_turn_that_does_not_listen() {
    // the patience set here is what is tested: a third of a second, not the eight that are usual. The quickest of some
    // tries counts, since a busy machine only makes some of them slower
    let mut quickest = Duration::MAX;
    for _ in 0..5 {
        let b = bed_with("", Patience { stop: Duration::from_millis(300), ..Default::default() });
        let stop = CancellationToken::new();
        let mut s = b.omp.run(b.turn("deaf"), Arc::new(AllowAll), stop.clone());
        while !matches!(s.next().await, Some(Event::Text(_))) {}
        let t = Instant::now();
        stop.cancel();
        let rest: Vec<_> = ends(s.collect()).await;
        assert_eq!(end(&rest).stop, Stop::Cancelled);
        quickest = quickest.min(t.elapsed());
        if quickest < Duration::from_secs(4) {
            return;
        }
    }
    panic!("it waited longer than the patience it was given: {quickest:?}");
}

#[tokio::test]
async fn a_turn_that_never_ends_does_not_keep_the_host_for_ever() {
    let b = bed_with("", Patience { stop: Duration::from_millis(300), ..Default::default() });
    let first = b.told().await["pid"].clone();
    let beside = tokio::spawn(b.start("hang").collect::<Vec<_>>());
    // its reader goes away, and it does not listen to the stop
    let mut deaf = b.start("deaf");
    while !matches!(deaf.next().await, Some(Event::Text(_))) {}
    drop(deaf);
    tokio::time::sleep(Duration::from_millis(400)).await;
    until_told(&b, "a new host for new turns", |v| v["pid"] != first).await;
    let second = b.told().await["pid"].clone();
    assert!(!beside.is_finished() && running(first.as_i64().unwrap()), "the other turn goes on in the old one");
    let warm = b.omp.warm().await;
    assert_eq!(warm.iter().map(|w| w.sessions.len()).collect::<Vec<_>>(), [0, 1]);
    beside.abort();
    let _ = beside.await;
    until("the end of the old host", || !running(first.as_i64().unwrap())).await;
    assert_eq!(b.told().await["pid"], second);
}

#[tokio::test]
async fn a_host_without_work_goes_and_comes_back() {
    let pid = |v: serde_json::Value| v["pid"].as_i64().unwrap();
    let b = bed_with("", Patience { idle: Duration::from_millis(400), ..Default::default() });
    let mut long = b.start("hang");
    while !matches!(long.next().await, Some(Event::ToolStart { .. })) {}
    let first = pid(b.told().await);
    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert!(running(first), "a turn runs in it");
    drop(long);
    until("the end of an idle host", || !running(first)).await;
    assert!(b.omp.warm().await.is_empty());
    assert_ne!(pid(b.told().await), first);
}

#[tokio::test]
async fn what_it_holds() {
    let b = bed();
    assert!(b.omp.warm().await.is_empty(), "nothing runs before the first turn");
    let mut s = b.start("hang");
    let Some(Event::Session { id, .. }) = s.next().await else { panic!() };
    while !matches!(s.next().await, Some(Event::ToolStart { .. })) {}
    assert_eq!(b.omp.warm().await, [Warm { key: "omp 0.0.1".into(), busy: true, sessions: vec![id] }]);
    drop(s);
    assert_eq!(b.omp.warm().await, [Warm { key: "omp 0.0.1".into(), busy: false, sessions: vec![] }]);
}

#[tokio::test]
async fn disorder_and_noise_come_out_in_order() {
    let b = bed();
    let ev = b.all("disorder").await;
    assert_eq!(ev.iter().filter(|e| matches!(e, Event::ToolStart { .. })).count(), 2);
    assert!(text(&ev).is_empty(), "nothing after the end");
    assert_eq!(text(&b.all("garbage").await), "fine");
    assert_eq!(end(&b.all("limit").await).stop, Stop::Limit);
}

#[tokio::test]
async fn the_key_goes_over_the_channel_only() {
    let b = bed();
    // SAFETY of the claim, not of memory: the host prints its whole environment and its arguments
    let env = b.text("env").await;
    assert!(env.contains("PATH=") && !env.contains(KEY) && !env.contains("API_KEY"), "{env}");
    assert!(env.contains("PI_CODING_AGENT_DIR=") && env.contains("/omp/agent"), "omp's settings are ours, not the person's");
    // the fake host says "401 for key <the key>": said in words, and the key in none of them
    let refused = end_error(&b.all("error").await);
    assert!(refused.starts_with("Z.ai refused the key (401)") && !refused.contains(KEY), "{refused}");
    let told = |s: String| serde_json::from_str::<serde_json::Value>(&s).unwrap();
    let v = told(b.text("told").await);
    assert_eq!((v["zai"].as_str(), v["keys_told"].as_u64()), (Some("abc"), Some(0)));
    *b.key.lock().unwrap() = "another-made-up-key-xyz".into();
    let v = told(b.text("told").await);
    assert_eq!((v["zai"].as_str(), v["keys_told"].as_u64()), (Some("xyz"), Some(1)), "a new key counts from the next turn on");
    b.text("hello").await;
    assert_eq!(told(b.text("told").await)["keys_told"], 1, "told once");
    // nothing of it on disk
    for f in walk(b.dir.path()) {
        let bytes = std::fs::read(&f).unwrap_or_default();
        assert!(!bytes.windows(12).any(|w| w == &KEY.as_bytes()[..12]), "{}", f.display());
    }
    *b.key.lock().unwrap() = " \n".into();
    assert!(end_error(&b.all("hello").await).contains("no GLM key"));
    let s = b.omp.status().await;
    assert!(!s.ready && s.text.contains("no GLM key"));
}

/// Takes note when it is dropped.
struct Ends(Arc<Mutex<Vec<String>>>, String);
impl Drop for Ends {
    fn drop(&mut self) {
        self.0.lock().unwrap().push(self.1.clone());
    }
}

#[tokio::test]
async fn with_a_door_the_host_gets_a_pass_and_never_the_key() {
    let b = bed();
    let (made, ended) = (Arc::new(AtomicUsize::new(0)), Arc::new(Mutex::new(Vec::new())));
    let (n, over) = (made.clone(), ended.clone());
    let pass = move |own: Option<&Key>| {
        let token = format!("pass-{}-{}", n.fetch_add(1, Ordering::SeqCst), own.map_or("server", |k| k.expose()));
        Some(Pass { hold: Box::new(Ends(over.clone(), token.clone())), token })
    };
    let omp = b.omp.clone().through(Door { address: Arc::new(|| "http://127.0.0.1:1/model".into()), pass: Arc::new(pass) });
    let told = async |key: Option<Key>| {
        let mut t = b.turn("told");
        t.key = key;
        let ev = told(omp.run(t, Arc::new(AllowAll), CancellationToken::new()).collect().await);
        serde_json::from_str::<serde_json::Value>(&text(&ev)).unwrap()
    };
    let v = told(None).await;
    assert_eq!(
        (v["zai_is"].as_str(), v["door"].as_str(), v["own"].as_str()),
        (Some("pass-0-server"), Some("http://127.0.0.1:1/model"), None)
    );
    // a key that was changed is nothing the host has to hear of
    *b.key.lock().unwrap() = "another-made-up-key-xyz".into();
    let v = told(None).await;
    assert_eq!((v["zai_is"].as_str(), v["keys_told"].as_u64()), (Some("pass-0-server"), Some(0)), "one pass for the host's life");
    assert!(ended.lock().unwrap().is_empty());

    // a turn with a key of its own brings a pass for that, which ends with it
    let v = told(Some(Key::new("of-ann\n"))).await;
    assert_eq!((v["zai_is"].as_str(), v["own"].as_str()), (Some("pass-0-server"), Some("<key>")), "and it is cut out as a key is");
    assert_eq!(*ended.lock().unwrap(), ["pass-1-of-ann"]);
    // also when the server has none itself
    *b.key.lock().unwrap() = String::new();
    assert_eq!(told(Some(Key::new("of-ann"))).await["own"], "<key>");
    assert_eq!(*ended.lock().unwrap(), ["pass-1-of-ann", "pass-2-of-ann"]);

    // omp's own screen: the address, and no pass (who opens it gives one)
    let t = omp.terminal(b.dir.path(), None, None).unwrap();
    let file = t.argv.iter().skip_while(|a| *a != "--extension").nth(1).expect("our extension");
    assert!(std::fs::read_to_string(file).unwrap().contains("ZAI_BASE_URL"));
    assert_eq!(t.env, [("ZAI_BASE_URL".to_string(), "http://127.0.0.1:1/model".to_string())].into());

    omp.close().await;
    assert!(ended.lock().unwrap().contains(&"pass-0-server".to_string()), "the host's pass ends with the host");
}
#[tokio::test]
async fn without_a_door_a_turn_brings_its_key_itself() {
    let b = bed();
    let mut t = b.turn("told");
    t.key = Some(Key::new("made-up-key-of-ann"));
    let ev = told(b.omp.run(t, Arc::new(AllowAll), CancellationToken::new()).collect().await);
    let said = text(&ev);
    assert!(said.contains(r#""own": "<key>""#) && said.contains(r#""zai": "abc""#), "{said}");
    assert!(b.omp.takes_key() && b.omp.terminal(b.dir.path(), None, None).unwrap().env.is_empty());
}
fn walk(dir: &Path) -> Vec<std::path::PathBuf> {
    let mut v = vec![];
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if e.file_type().is_ok_and(|t| t.is_dir()) { v.extend(walk(&e.path())) } else { v.push(e.path()) }
    }
    v
}

#[tokio::test]
async fn models_are_asked_once_and_ours_come_first() {
    let b = bed();
    for _ in 0..3 {
        let m = b.omp.models().await.unwrap();
        assert_eq!(m.iter().map(|m| m.value.as_str()).collect::<Vec<_>>(), ["zai/glm-5.4", "zai/glm-4.5", "openai/gpt"]);
    }
    let v: serde_json::Value = serde_json::from_str(&b.text("told").await).unwrap();
    assert_eq!(v["models"], 1);
}

#[tokio::test]
async fn sessions_history_and_fork() {
    let b = bed();
    let id = new_session_id();
    let dir = b.dir.path().join("home/.omp/agent/sessions/-x");
    std::fs::create_dir_all(&dir).unwrap();
    let lines = [
        format!(r#"{{"type":"session","version":3,"id":"{id}","timestamp":"2026-12-30T11:45:33.354Z","cwd":"/x"}}"#),
        r#"{"type":"message","id":"a","parentId":null,"timestamp":"2026-12-30T11:45:34.000Z","message":{"role":"user","content":"hi"}}"#
            .into(),
    ];
    std::fs::write(dir.join(format!("2026_{id}.jsonl")), lines.join("\n")).unwrap();
    assert_eq!(b.omp.sessions(Some(Path::new("/x")), 5).await[0].first_prompt, "hi");
    assert_eq!(b.omp.history(&id).await.unwrap().len(), 1);
    let new = b.omp.fork(&id).await.unwrap();
    assert!(is_session_id(&new) && new != id);
    assert_eq!(b.omp.fork(&new_session_id()).await.unwrap_err().to_string().split(':').next(), Some("no such session"));
    let t = b.omp.terminal(Path::new("/x"), Some(&id), Some("zai/glm-5.4")).unwrap();
    assert_eq!(t.argv, ["omp", "--resume", &id, "--model", "zai/glm-5.4"]);
    assert!(t.env.is_empty());
    let new = new_session_id();
    let t = b.omp.terminal_on_new(Path::new("/x"), &new, None).await.unwrap();
    assert_eq!(t.argv, ["omp", "--session-id", &new, "--model", "zai/glm-5.4"], "a new talk on the model of a chat turn");
}

#[tokio::test]
async fn a_session_goes_on_as_it_was() {
    let b = bed();
    let order = |t: Turn| async {
        let ev = told(b.omp.run(t, Arc::new(AllowAll), CancellationToken::new()).collect().await);
        serde_json::from_str::<serde_json::Value>(&text(&ev)).unwrap()
    };
    // stopped before omp had a file for it: the next message starts it under the same id
    let stop = CancellationToken::new();
    stop.cancel();
    let ev: Vec<_> = b.omp.run(b.turn("hello"), Arc::new(AllowAll), stop).collect().await;
    let Event::Session { id, .. } = &ev[0] else { panic!() };
    let o = order(Turn { resume: Some(id.clone()), ..b.turn("order") }).await;
    assert_eq!((o["session"].as_str(), o["resume"].as_bool()), (Some(id.as_str()), Some(false)));
    // one that was never ours is not made up
    assert_eq!(order(Turn { resume: Some(new_session_id()), ..b.turn("order") }).await["resume"], true);

    // no model chosen: the session's own, when there is a key for it
    let dir = b.dir.path().join("home/.omp/agent/sessions/-x");
    std::fs::create_dir_all(&dir).unwrap();
    for (provider, runs_on) in [("zai", "zai/glm-4.6"), ("elsewhere", "zai/glm-5.4")] {
        let id = new_session_id();
        let lines = format!(
            r#"{{"type":"session","version":3,"id":"{id}","cwd":"/x"}}
{{"type":"model_change","id":"a","parentId":null,"model":"zai/glm-4.5"}}
{{"type":"message","id":"b","parentId":"a","message":{{"role":"assistant","provider":"{provider}","model":"glm-4.6","content":[]}}}}
"#
        );
        std::fs::write(dir.join(format!("2026_{id}.jsonl")), lines).unwrap();
        assert_eq!(order(Turn { resume: Some(id.clone()), ..b.turn("order") }).await["model"], runs_on);
        let chosen = Turn { resume: Some(id), model: Some("zai/glm-4.5-air".into()), ..b.turn("order") };
        assert_eq!(order(chosen).await["model"], "zai/glm-4.5-air");
    }
}

#[tokio::test]
async fn nothing_is_left_running() {
    // a command of the agent, when the host dies and cannot stop it itself
    let b = bed();
    let pid: i64 = b.text("command").await.parse().unwrap();
    until("the end of the command", || !running(pid)).await;
    // the host, when the server closes the engine
    let v: serde_json::Value = serde_json::from_str(&b.text("told").await).unwrap();
    let host = v["pid"].as_i64().unwrap();
    assert!(running(host));
    let hanging = tokio::spawn(b.start("hang").collect::<Vec<_>>());
    tokio::time::sleep(Duration::from_millis(100)).await;
    b.omp.close().await;
    until("the end of the host", || !running(host)).await;
    assert_ne!(end(&told(hanging.await.unwrap())).stop, Stop::End);
    assert!(end_error(&b.all("hello").await).contains("going down"));
    // and when the engine is dropped: its stdin closes
    let b = bed();
    let v: serde_json::Value = serde_json::from_str(&b.text("told").await).unwrap();
    let host = v["pid"].as_i64().unwrap();
    assert!(running(host));
    drop(b);
    until("the end of the host", || !running(host)).await;
}
