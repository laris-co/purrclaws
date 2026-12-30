//! The client against a herdr that replays what a real one said (herdr 0.9.5).

use std::time::Duration;

use futures::StreamExt;
use herdr_sdk::fake::{self, FakeHerdr};
use herdr_sdk::*;
use serde_json::json;

/// So long may take what only has to happen: a busy machine stands still for seconds.
const LONG: Duration = Duration::from_secs(30);
async fn until_so(what: &str, mut so: impl FnMut() -> bool) {
    let t = std::time::Instant::now();
    while !so() {
        assert!(t.elapsed() < LONG, "it never came: {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn demo() -> (tempfile::TempDir, FakeHerdr, Herdr) {
    let d = tempfile::tempdir().unwrap();
    let fake = FakeHerdr::start(d.path(), "demo");
    let herdr = Home::at(d.path()).session("demo").unwrap();
    (d, fake, herdr)
}

#[tokio::test]
async fn sessions_run_or_not() {
    let (d, _fake, _) = demo();
    std::fs::create_dir_all(d.path().join("sessions/asleep")).unwrap();
    std::fs::create_dir_all(d.path().join("sessions/not a name")).unwrap();
    std::fs::write(d.path().join("sessions/file"), "").unwrap();
    // a server that died leaves its socket: nobody listens there
    std::fs::create_dir_all(d.path().join("sessions/crashed")).unwrap();
    let socket = d.path().join("sessions/crashed/herdr.sock");
    drop(std::os::unix::net::UnixListener::bind(&socket).unwrap());
    // a program that another test starts at this moment has a copy of the listener until it runs
    until_so("nobody listens there", || std::os::unix::net::UnixStream::connect(&socket).is_err()).await;
    let home = Home::at(d.path());
    let seen: Vec<_> = home.sessions().await.into_iter().map(|s| (s.name, s.running)).collect();
    assert_eq!(seen, [("default".into(), false), ("asleep".into(), false), ("crashed".into(), false), ("demo".into(), true)]);

    let e = home.session("crashed").unwrap().agents().await.unwrap_err();
    assert!(e.is_not_running());
    assert_eq!(e.to_string(), "herdr session \"crashed\" is not running (start it: herdr --session crashed)");
    assert!(home.session("").unwrap().agents().await.unwrap_err().to_string().ends_with("(start it: herdr)"));
    assert!(matches!(home.session("../x"), Err(Error::Name(_))));
    // no herdr on this machine at all
    assert_eq!(Home::at("/nowhere").sessions().await.len(), 1);
}

/// Linux says "try again" when a socket's queue is full; macOS says "refused", as for a socket nobody listens at.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_busy_herdr_is_not_a_stopped_one() {
    use socket2::{Domain, SockAddr, Socket, Type};
    let d = tempfile::tempdir().unwrap();
    let addr = SockAddr::unix(d.path().join("herdr.sock")).unwrap();
    let new = || Socket::new(Domain::UNIX, Type::STREAM, None).unwrap();
    let listener = new();
    listener.bind(&addr).unwrap();
    listener.listen(0).unwrap();
    let callers: Vec<_> = (0..4).map(|_| new()).collect();
    let taken = callers.iter().filter(|c| c.set_nonblocking(true).is_ok() && c.connect(&addr).is_ok()).count();
    assert!(taken < callers.len(), "the queue is full");
    assert!(Home::at(d.path()).session("").unwrap().is_running().await);
}

#[tokio::test]
async fn what_is_there() {
    let (_d, fake, h) = demo();
    assert_eq!(h.hello().await.unwrap(), Hello { version: "0.9.5".into(), protocol: PROTOCOL });

    let agents = h.agents().await.unwrap();
    let a = &agents[0];
    assert_eq!((a.pane_id.as_str(), a.agent.as_deref(), a.status, a.title()), ("w2:p1", Some("omp"), Status::Idle, "π > web"));
    assert_eq!(a.cwd.as_deref(), Some("/home/purr/demo/web"));
    assert_eq!(a.session_id(), Some("01a2c6bc-624a-73cd-8a2f-eac5c1ac9bc0"), "omp names its file, the id is in it");

    let spaces = h.workspaces().await.unwrap();
    assert_eq!(spaces.iter().map(|w| w.label.as_str()).collect::<Vec<_>>(), ["api", "web"]);
    assert_eq!(h.tabs(Some("w1")).await.unwrap()[1].label, "logs");
    assert_eq!(fake.asked("tab.list"), [json!({ "workspace_id": "w1" })]);
    let panes = h.panes(None).await.unwrap();
    assert!(panes.iter().any(|p| p.pane_id == "w1:p1" && p.is_in("/home/purr/demo/api")));

    let s = h.snapshot().await.unwrap();
    assert_eq!((s.panes.len(), s.agents.len(), s.focused_pane_id.as_deref()), (4, 1, Some("w1:p2")));
    assert_eq!(s.rects()["w1:p2"], Rect { x: 60, y: 0, width: 60, height: 40 });

    let r = h.running("w1:p2").await.unwrap();
    assert_eq!((r.programs[0].name.as_str(), r.programs[0].argv.as_deref()), ("sh", Some(&["/bin/sh".to_string()][..])));
}

#[tokio::test]
async fn reading_and_typing() {
    let (_d, fake, h) = demo();
    let s = h.read("w1:p2", Read::unwrapped(20)).await.unwrap();
    assert!(s.text.ends_with("$ green\n$") && s.truncated);
    h.read("w1:p2", Read::visible().in_colour()).await.unwrap();
    let asked = fake.asked("pane.read");
    assert_eq!(asked[0], json!({ "pane_id": "w1:p2", "source": "recent_unwrapped", "lines": 20, "format": "text", "strip_ansi": true }));
    assert_eq!(asked[1], json!({ "pane_id": "w1:p2", "source": "visible", "lines": null, "format": "ansi", "strip_ansi": false }));

    h.send_text("w1:p2", "x").await.unwrap();
    h.run("w1:p2", "ls").await.unwrap();
    assert_eq!(fake.asked("pane.send_input"), [json!({ "pane_id": "w1:p2", "text": "ls", "keys": ["Enter"] })]);
    h.send_keys("w1:p2", &["ctrl+c", "Enter"]).await.unwrap();
    assert_eq!(fake.asked("pane.send_keys")[0]["keys"], json!(["ctrl+c", "Enter"]));

    assert_eq!(h.prompt("w2:p1", "hello").await.unwrap().pane_id, "w2:p1");
    h.prompt_and_wait("w2:p1", "hello", &[Status::Idle, Status::Done], Duration::from_secs(1)).await.unwrap();
    assert_eq!(fake.asked("agent.prompt")[1]["wait"], json!({ "until": ["idle", "done"], "timeout_ms": 1000 }));
}

#[tokio::test]
async fn herdr_says_no() {
    let (_d, fake, h) = demo();
    let said = |key: &str| {
        let v = fake::recorded()[key].clone();
        assert!(v["error"].is_object(), "{key} is recorded");
        move |_: &serde_json::Value| v.clone()
    };
    fake.on("agent.prompt", said("error agent.prompt"));
    let e = h.prompt("w2:p1", "hello").await.unwrap_err();
    assert!(matches!(&e, Error::Blocked(_)), "{e:?}");
    assert_eq!(e.to_string(), "agent w2:p1 is blocked and requires interactive input");
    fake.on("agent.prompt", said("error agent.prompt 2"));
    assert!(matches!(h.prompt("nobody", "hello").await, Err(Error::NotFound { code, .. }) if code == "agent_not_found"));
    fake.on("pane.close", said("error pane.close"));
    assert_eq!(h.close_pane("w1:p2").await.unwrap_err().to_string(), "pane w1:p2 not found");
    fake.on("pane.send_keys", said("error pane.send_keys"));
    assert!(matches!(h.send_keys("w1:p2", &["nokey"]).await, Err(Error::Refused { code, .. }) if code == "invalid_key"));
    assert!(matches!(h.send_text("w1:p2", &"x".repeat(2 << 20)).await, Err(Error::TooLong(_))));
}

#[tokio::test]
async fn new_spaces_and_panes() {
    let (_d, fake, h) = demo();
    let new = NewWorkspace { cwd: Some("/srv/x".into()), label: Some("x".into()), command: Some("omp".into()), focus: false };
    let made = h.create_workspace(new).await.unwrap();
    assert_eq!((made.workspace.unwrap().workspace_id.as_str(), made.pane.pane_id.as_str()), ("w3", "w3:p1"));
    assert_eq!(fake.asked("workspace.create"), [json!({ "cwd": "/srv/x", "label": "x", "focus": false })]);
    assert_eq!(fake.asked("pane.send_input")[0]["pane_id"], "w3:p1");

    let tab = h.create_tab(NewTab { workspace_id: "w1".into(), label: Some("logs".into()), ..Default::default() }).await.unwrap();
    assert_eq!((tab.tab.tab_id.as_str(), tab.workspace), ("w1:t2", None));
    let p = h.split("w1:p1", Split { cwd: Some("/home/purr/demo".into()), ..Default::default() }).await.unwrap();
    assert_eq!(p.pane_id, "w1:p2");
    let asked = &fake.asked("pane.split")[0];
    assert_eq!(asked, &json!({ "direction": "right", "cwd": "/home/purr/demo", "focus": false, "target_pane_id": "w1:p1" }));
    h.focus_pane("w1:p2").await.unwrap();
    h.rename_pane("w1:p2", Some("writer")).await.unwrap();
    h.rename_workspace("w2", "web2").await.unwrap();
    h.close_tab("w1:t2").await.unwrap();
}

#[tokio::test]
async fn another_version_degrades() {
    let (_d, fake, h) = demo();
    fake.on("ping", |_| fake::result(json!({ "type": "pong", "version": "1.2.0", "protocol": 31, "news": [1, 2] })));
    assert_eq!(h.hello().await.unwrap().protocol, 31);
    // more than we know, less than we know, a state we do not know, null where a value was
    fake.on("agent.list", |_| {
        fake::result(json!({ "agents": [
            { "pane_id": "w1:p1", "agent_status": "dreaming", "mood": { "a": 1 }, "agent": null },
            { "pane_id": "w1:p2", "agent_status": "working", "cwd": null, "agent_session": null, "tab_id": null, "focused": null },
        ] }))
    });
    let a = h.agents().await.unwrap();
    assert_eq!((a[0].status, a[1].status, a[1].session_id()), (Status::Unknown, Status::Working, None));
    // a call it does not have, and an answer of another shape: both versions are named
    let said = fake::recorded()["error pane.nope"].clone();
    fake.on("session.snapshot", move |_| said.clone());
    let e = h.snapshot().await.unwrap_err().to_string();
    assert!(e.starts_with("herdr 1.2.0 speaks protocol 31, this program was written for 22: session.snapshot does not work"), "{e}");
    assert!(!e.contains("expected one of"), "{e}");
    fake.on("tab.list", |_| fake::result(json!({ "tabs": { "w1": [] } })));
    assert!(matches!(h.tabs(None).await, Err(Error::Protocol { protocol: 31, .. })));
    // the same version: it is not the version's fault
    fake.on("ping", |_| fake::recorded()["ping"].clone());
    assert!(matches!(h.tabs(None).await, Err(Error::Answer { .. })));
}

#[tokio::test]
async fn a_herdr_that_hangs_or_goes() {
    let (_d, fake, h) = demo();
    fake.on("agent.list", |_| serde_json::Value::Null);
    let quick = h.clone().with_timeout(Duration::from_millis(80));
    let e = quick.agents().await.unwrap_err();
    assert_eq!(e.to_string(), "herdr session \"demo\" did not answer agent.list within 80 ms");
    // others are answered meanwhile
    let slow = tokio::spawn({
        let h = h.clone().with_timeout(LONG * 10);
        async move { h.agents().await }
    });
    until_so("it is asked", || fake.asked("agent.list").len() == 2).await;
    assert!(h.workspaces().await.is_ok() && !slow.is_finished());
    slow.abort();
    drop(fake);
    assert!(h.workspaces().await.unwrap_err().is_not_running());
}

#[tokio::test]
async fn events_arrive() {
    let (_d, fake, h) = demo();
    let mut all = h.everything().await.unwrap();
    let asked = &fake.asked("events.subscribe")[0]["subscriptions"];
    assert_eq!(asked[0], json!({ "type": "workspace.created" }));
    assert!(asked.as_array().unwrap().contains(&json!({ "type": "pane.agent_status_changed", "pane_id": "w2:p1" })));

    let events = fake::recorded()["events"].as_array().unwrap().clone();
    for e in &events {
        fake.tell(e.clone());
    }
    let mut got = vec![];
    for _ in &events {
        got.push(all.next().await.unwrap().unwrap());
    }
    let one = |kind: &str| got.iter().find(|e| e.kind == kind).unwrap_or_else(|| panic!("no {kind}"));
    let made = one("pane.created");
    assert_eq!((made.pane_id.as_deref(), made.workspace_id.as_deref()), (Some("w1:p2"), Some("w1")));
    assert_eq!(made.pane.as_ref().unwrap().cwd.as_deref(), Some("/home/purr/demo"));
    assert_eq!(one("workspace.created").workspace.as_ref().unwrap().label, "bad");
    assert_eq!(one("tab.closed").tab_id.as_deref(), Some("w1:t2"));
    let states: Vec<_> = got.iter().filter(|e| e.kind == "pane.agent_status_changed").filter_map(|e| e.status).collect();
    assert_eq!(states, [Status::Working, Status::Blocked, Status::Done]);

    // read too slowly: the stream says so and ends
    fake.tell(fake::error("events_lost", "subscription fell behind"));
    assert!(matches!(all.next().await, Some(Err(Error::EventsLost))));
    assert!(all.next().await.is_none());

    // a pane that is not there: refused as a whole
    fake.on("events.subscribe", |_| fake::error("pane_not_found", "pane w9:p9 not found"));
    assert!(matches!(h.events([Watch::Status("w9:p9".into())]).await, Err(Error::NotFound { .. })));
}

#[tokio::test]
async fn starting_a_session() {
    let d = tempfile::tempdir().unwrap();
    let home = Home::at(d.path());
    let env = [("PATH", "/usr/bin:/bin"), ("HERDR_PANE_ID", "w1:p1")];
    let e = home.ensure("demo", std::path::Path::new("/nowhere/herdr"), env).await.unwrap_err();
    assert!(e.to_string().starts_with("herdr session \"demo\" did not start: /nowhere/herdr"), "{e}");
    // a program that ends at once
    let e = home.ensure("demo", std::path::Path::new("/usr/bin/false"), env).await.unwrap_err();
    assert!(e.to_string().contains("ended (exit status: 1)"), "{e}");
    // one that runs is not started again
    let _fake = FakeHerdr::start(d.path(), "demo");
    assert_eq!(home.ensure("demo", std::path::Path::new("/nowhere/herdr"), env).await.unwrap().name(), "demo");
}
