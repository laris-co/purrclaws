//! The rules of the engine contract, on a scripted model: no key, no network.

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::*;
use futures::StreamExt;
use purr_engine::*;
use serde_json::json;
use thclaws_core::types::{ContentBlock, Role as R};
use thclaws_sdk::{ThClaws, thclaws_core};

#[tokio::test]
async fn a_turn_thinks_acts_and_answers() {
    let (e, _) = engine();
    let p = place();
    std::fs::write(p.root.join("me.txt"), "I am the file").unwrap();
    let who = Person::who_allows(&["Write"]);
    let script = [
        "think let me see ;; ".to_string() + &call("Read", json!({"path": "me.txt"})),
        call("Write", json!({"path": "new/out.txt", "content": "made here"})),
        "tell ;; say  done".into(),
    ];
    let ev = all(&e, turn(&p.root, &script.join("\n")), who.clone()).await;
    assert!(is_session_id(&session(&ev)));
    assert!(ev.contains(&Event::Thinking("let me see".into())));
    let ends = ends(&ev);
    assert_eq!(ends[0], (true, "I am the file".into()));
    assert!(ends[1].0 && ends[1].1.contains("new/out.txt"), "{ends:?}");
    assert_eq!(std::fs::read_to_string(p.root.join("new/out.txt")).unwrap(), "made here");
    assert!(text(&ev).ends_with("done"));

    // reading asked nobody; the question about the writing carries the id of its card
    let asked = who.asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 1);
    assert_eq!((asked[0].tool.as_str(), asked[0].kind), ("Write", ToolKind::Edit));
    let id = asked[0].tool_use_id.clone().unwrap();
    assert!(ev.iter().any(|e| matches!(e, Event::ToolStart { id: i, name, .. } if *i == id && name == "Write")));

    let o = outcome(&ev);
    assert_eq!((o.stop, o.steps, o.error), (Stop::End, 3, None));
    assert_eq!(o.usage, Usage { input: 30, output: 15, cache_read: 9, cache_write: 0 });
    assert!(o.cost_usd > 0.0 && o.api_ms.is_some());
}

/// thClaws holds the last words of a message back until it is over; they still come before the calls of that message.
#[tokio::test]
async fn words_come_before_the_calls_they_announce() {
    let (e, _) = engine();
    let p = place();
    std::fs::write(p.root.join("me.txt"), "I am the file").unwrap();
    let said = "think first I look at the file, then I write another one ;; say I read it and then I write. Both of them now. ;; ";
    let script = [
        said.to_string() + &call("Read", json!({"path": "me.txt"})) + " ;; " + &call("Write", json!({"path": "b.txt", "content": "x"})),
        "say done".into(),
    ];
    // whoever is asked has heard of the call already
    struct Waits(Arc<std::sync::Mutex<Vec<String>>>);
    #[async_trait::async_trait]
    impl Approver for Waits {
        async fn ask(&self, call: Ask) -> Answer {
            let t = std::time::Instant::now();
            while t.elapsed() < common::LONG {
                if self.0.lock().unwrap().contains(call.tool_use_id.as_ref().unwrap()) {
                    return Answer::Allow;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            Answer::Deny("the page never heard of this call".into())
        }
    }
    let heard = Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut run = e.run(turn(&p.root, &script.join("\n")), Arc::new(Waits(heard.clone())), CancellationToken::new());
    let mut ev = Vec::new();
    while let Some(e) = run.next().await {
        if let Event::ToolStart { id, .. } = &e {
            heard.lock().unwrap().push(id.clone());
        }
        ev.push(e);
    }
    check(&ev);
    let first = ev.iter().position(|e| matches!(e, Event::ToolStart { .. })).unwrap();
    assert_eq!(text(&ev[..first]), "I read it and then I write. Both of them now.");
    let thought: String = ev[..first].iter().filter_map(|e| if let Event::Thinking(t) = e { Some(t.as_str()) } else { None }).collect();
    assert_eq!(thought, "first I look at the file, then I write another one");
    assert!(ends(&ev).iter().all(|e| e.0), "{ev:?}");
    assert_eq!(text(&ev[first..]), "done");
}

#[tokio::test]
async fn a_no_reaches_the_model_with_its_reason() {
    let (e, _) = engine();
    let p = place();
    let script = call("Write", json!({"path": "a.txt", "content": "x"})) + "\ntell";
    let ev = all(&e, turn(&p.root, &script), Person::who_allows(&[])).await;
    assert!(!p.root.join("a.txt").exists());
    assert!(!ends(&ev)[0].0);
    assert!(text(&ev).contains("not on a Friday"), "{}", text(&ev));
}

#[tokio::test]
async fn every_tool_that_changes_or_fetches_asks_with_its_kind() {
    let (e, _) = engine();
    let p = place();
    std::fs::write(p.root.join("a.txt"), "one").unwrap();
    let calls = [
        call("Edit", json!({"path": "a.txt", "old_string": "one", "new_string": "two"})),
        call("Bash", json!({"command": "true"})),
        call("WebFetch", json!({"url": "https://example.com"})),
        call("WebSearch", json!({"query": "x"})),
        call("TodoWrite", json!({"todos": []})),
    ];
    let who = Person::who_allows(&[]);
    all(&e, turn(&p.root, &(calls.join(" ;; ") + "\nsay ok")), who.clone()).await;
    let asked: Vec<(String, ToolKind)> = who.asked.lock().unwrap().iter().map(|a| (a.tool.clone(), a.kind)).collect();
    let want = [
        ("Edit", ToolKind::Edit),
        ("Bash", ToolKind::Execute),
        ("WebFetch", ToolKind::Fetch),
        ("WebSearch", ToolKind::Fetch),
        ("TodoWrite", ToolKind::Think),
    ];
    assert_eq!(asked, want.map(|(n, k)| (n.to_string(), k)));
    assert_eq!(std::fs::read_to_string(p.root.join("a.txt")).unwrap(), "one");
}

#[tokio::test]
async fn an_unanswered_question_is_a_no_when_the_turn_is_stopped() {
    let (e, _) = engine();
    let p = place();
    let who = Arc::new(Person { yes: vec!["Write"], thinks: Duration::from_secs(600), ..Default::default() });
    let stop = CancellationToken::new();
    let mut s = e.run(turn(&p.root, &(call("Write", json!({"path": "a.txt", "content": "x"})) + "\nsay ok")), who.clone(), stop.clone());
    let mut ev = Vec::new();
    while let Some(x) = s.next().await {
        if matches!(x, Event::ToolStart { .. }) {
            let (stop, who) = (stop.clone(), who.clone());
            tokio::spawn(async move {
                while who.asked.lock().unwrap().is_empty() {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                stop.cancel();
            });
        }
        ev.push(x);
    }
    check(&ev);
    assert_eq!(outcome(&ev).stop, Stop::Cancelled);
    assert!(!ends(&ev)[0].0 && !p.root.join("a.txt").exists());
}

/// Two people, two folders, the same moment, the same relative names: twenty times over.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn turns_at_the_same_time_never_see_each_others_folder() {
    let (e, _) = engine();
    let p = place();
    let runs = (0..20).map(|n| {
        let (e, cwd, name) = (e.clone(), p.folder(&format!("person{n}")), format!("person{n}"));
        std::fs::write(cwd.join("me.txt"), format!("this is {name}\n")).unwrap();
        std::fs::write(cwd.join("AGENTS.md"), format!("house rule of {name}")).unwrap();
        let script = [
            // several at once: thClaws runs these next to each other
            [
                call("Read", json!({"path": "me.txt"})),
                call("Glob", json!({"pattern": "*.txt"})),
                call("Grep", json!({"pattern": "this is"})),
            ]
            .join(" ;; "),
            call("Write", json!({"path": "out.txt", "content": name})),
            call("TodoWrite", json!({"todos": [{"id": "1", "content": format!("todo of {name}"), "status": "pending"}]})),
            call("Task", json!({"prompt": format!("{}\ntell", call("Read", json!({"path": "out.txt"})))})),
            "tell ;; system".into(),
        ];
        async move {
            let ev = all(&e, turn(&cwd, &script.join("\n")), Arc::new(AllowAll)).await;
            (name, cwd, ev)
        }
    });
    for (name, cwd, ev) in futures::future::join_all(runs).await {
        let ends = ends(&ev);
        assert_eq!(ends.len(), 6, "{ends:?}");
        assert!(ends.iter().all(|e| e.0), "{ends:?}");
        assert_eq!(ends[0].1, format!("this is {name}\n"));
        let mine = format!("{}/", cwd.display());
        for l in ends[1].1.lines().chain(ends[2].1.lines()) {
            assert!(l.starts_with(&mine), "{name} saw {l}");
        }
        assert_eq!(ends[5].1, name, "the helper works in the same folder");
        assert_eq!(std::fs::read_to_string(cwd.join("out.txt")).unwrap(), name);
        assert!(std::fs::read_to_string(cwd.join(".thclaws/state/todos.md")).unwrap().contains(&format!("todo of {name}")));
        let said = text(&ev);
        assert!(
            said.contains(&format!("house rule of {name}"))
                && said.contains(&format!("todo of {name}"))
                && said.contains(&mine[..mine.len() - 1])
        );
        assert_eq!(said.matches("house rule of").count(), 1, "one folder's rules only");
        assert_eq!(said.matches("todo of").count(), 1);
    }
    assert!(!std::env::current_dir().unwrap().join(".thclaws").exists(), "nothing is written where the program runs");
}

#[tokio::test]
async fn without_a_folder_thclaws_refuses() {
    let (_e, _) = engine();
    let read = thclaws_core::tools::ToolRegistry::with_builtins();
    let r = read.call("Read", json!({"path": "Cargo.toml"})).await;
    assert!(r.unwrap_err().to_string().contains("no member workspace"), "the server's own folder is never a fallback");
}

#[tokio::test]
async fn plan_mode_only_looks() {
    let (e, script) = engine();
    let p = place();
    let t = Turn { mode: Mode::Plan, ..turn(&p.root, &(call("Write", json!({"path": "a", "content": "b"})) + "\ntell")) };
    let who = Person::who_allows(&["Write"]);
    let ev = all(&e, t, who.clone()).await;
    assert!(who.tools().is_empty() && !p.root.join("a").exists());
    assert!(text(&ev).contains("unknown tool: Write"), "{}", text(&ev));
    let offered: Vec<String> = script.seen.lock().unwrap()[0].tools.iter().map(|t| t.name.clone()).collect();
    assert_eq!(offered, ["DocxRead", "Glob", "Grep", "Ls", "PdfRead", "PptxRead", "Read", "XlsxRead"]);
}

#[tokio::test]
async fn the_next_turn_remembers_and_a_terminal_could_too() {
    let (e, script) = engine();
    let p = place();
    let ev = all(&e, turn(&p.root, "say the code word is tulip"), Arc::new(DenyAll)).await;
    let id = session(&ev);
    let next = Turn { resume: Some(id.clone()), ..turn(&p.root, "say yes") };
    let ev = all(&e, next, Arc::new(DenyAll)).await;
    assert_eq!(session(&ev), id);
    let seen = script.seen.lock().unwrap()[1].messages.clone();
    assert_eq!(seen.len(), 3);
    assert!(matches!(&seen[1].content[0], ContentBlock::Text { text } if text == "the code word is tulip"));

    let h = e.history(&id).await.unwrap();
    assert_eq!(h.iter().map(|m| m.role).collect::<Vec<_>>(), [Role::User, Role::Assistant, Role::User, Role::Assistant]);
    assert_eq!(h[3].parts, [Part::Text("yes".into())]);
    assert_eq!(h[3].model.as_deref(), Some("zai/glm-5.4"));
    assert!(h[0].at.is_some_and(|t| t > 1_700_000_000_000));
    let kept = e.sessions(Some(&p.root), 10).await;
    assert_eq!((kept.len(), kept[0].id.as_str(), kept[0].first_prompt.as_str()), (1, id.as_str(), "say the code word is tulip"));

    // the file is where the thclaws command looks for it, under the same id
    let store = thclaws_core::session::SessionStore::new(p.root.join(".thclaws/state/sessions"));
    assert_eq!(store.load(&id).unwrap().messages.len(), 4);
    let t = e.terminal(&p.root, Some(&id), None).unwrap();
    assert_eq!(t.argv, ["thclaws", "--cli", "--model", "zai/glm-5.4", "--resume", id.as_str()]);
    assert_eq!(t.env.keys().collect::<Vec<_>>(), ["THCLAWS_LOOPBACK_PORT"]);
    // a second screen beside it gets a port of its own, and neither is the one thClaws would take by itself
    let port = |t: &TerminalCommand| t.env["THCLAWS_LOOPBACK_PORT"].parse::<u16>().unwrap();
    let held = std::net::TcpListener::bind(("127.0.0.1", port(&t))).unwrap();
    let other = e.terminal(&p.root, None, None).unwrap();
    assert!(port(&other) != port(&t) && port(&other) != 18443 && port(&other) != 0);
    drop(held);

    let fork = e.fork(&id).await.unwrap();
    all(&e, Turn { resume: Some(fork.clone()), ..turn(&p.root, "say only in the fork") }, Arc::new(DenyAll)).await;
    assert_eq!((e.history(&fork).await.unwrap().len(), e.history(&id).await.unwrap().len()), (6, 4));
}

/// A talk the server has and thClaws has no file of goes on from the server's words, and from then on from its own file.
#[tokio::test]
async fn a_talk_it_lost_goes_on_from_what_was_said() {
    let (e, script) = engine();
    let p = place();
    let id = new_session_id();
    let m = |role, t: &str| Message { id: String::new(), role, model: None, at: None, parts: vec![Part::Text(t.into())] };
    let before = vec![
        m(Role::Assistant, "an answer whose question was too long ago"),
        m(Role::User, "The password is marmalade."),
        m(Role::Assistant, "Kept."),
        m(Role::Assistant, "Anything else?"),
        m(Role::User, "No."),
    ];
    let t = Turn { resume: Some(id.clone()), before, ..turn(&p.root, "say yes") };
    let ev = all(&e, t, Arc::new(DenyAll)).await;
    assert_eq!((session(&ev), text(&ev), outcome(&ev).stop), (id.clone(), "yes".into(), Stop::End));
    let words = |n: usize| -> Vec<(R, String)> {
        let seen = script.seen.lock().unwrap();
        let of = |m: &thclaws_core::types::Message| {
            m.content
                .iter()
                .filter_map(|b| if let ContentBlock::Text { text } = b { Some(text.as_str()) } else { None })
                .collect::<Vec<_>>()
                .join("|")
        };
        seen[n].messages.iter().map(|m| (m.role, of(m))).collect()
    };
    let told = words(0);
    assert_eq!(told[..2], [(R::User, "The password is marmalade.".into()), (R::Assistant, "Kept.|Anything else?".into())]);
    assert!(told.last().unwrap().1.ends_with("say yes"), "{told:?}");
    // the next one: its own file has it all
    let ev = all(&e, Turn { resume: Some(id.clone()), ..turn(&p.root, "say again") }, Arc::new(DenyAll)).await;
    assert_eq!(text(&ev), "again");
    assert!(words(1).iter().any(|(_, t)| t.contains("marmalade")) && words(1).iter().any(|(_, t)| t == "yes"));
    assert!(e.knows(&id).await && !e.knows(&new_session_id()).await);
}

#[tokio::test]
async fn a_session_that_is_not_there_is_not_made_up() {
    let (e, _) = engine();
    let p = place();
    for id in [new_session_id(), "../../../etc/passwd".into()] {
        let ev = all(&e, Turn { resume: Some(id.clone()), ..turn(&p.root, "say hi") }, Arc::new(DenyAll)).await;
        assert_eq!(outcome(&ev).error.unwrap(), format!("no such session: {id}"));
    }
    let ev = all(&e, turn(&p.root.join("nowhere"), "say hi"), Arc::new(DenyAll)).await;
    assert!(outcome(&ev).error.unwrap().contains("there is no folder"));
}

#[tokio::test]
async fn one_turn_at_a_time_writes_a_session() {
    let (e, _) = engine();
    let p = place();
    let stop = CancellationToken::new();
    let mut first = e.run(turn(&p.root, "slow"), Arc::new(DenyAll), stop.clone());
    let Some(Event::Session { id, .. }) = first.next().await else { panic!() };
    while !matches!(first.next().await, Some(Event::Text(_))) {}
    let again = || Turn { resume: Some(id.clone()), ..turn(&p.root, "say hi") };
    let ev = all(&e, again(), Arc::new(DenyAll)).await;
    assert!(outcome(&ev).error.unwrap().contains("answering already"));
    stop.cancel();
    while first.next().await.is_some() {}
    // free the moment the first one said it was over
    let ev = all(&e, again(), Arc::new(DenyAll)).await;
    assert_eq!(outcome(&ev).stop, Stop::End);
}

#[tokio::test]
async fn stop_is_at_once_and_keeps_what_was_said() {
    at_once("Stop", async || {
        let (e, _) = engine();
        let p = place();
        let stop = CancellationToken::new();
        let mut s = e.run(turn(&p.root, "slow"), Arc::new(DenyAll), stop.clone());
        let mut ev = Vec::new();
        while ev.len() < 13 {
            ev.push(s.next().await.expect("it is not over yet"));
        }
        stop.cancel();
        let t = Instant::now();
        ev.extend(s.collect::<Vec<_>>().await);
        let took = t.elapsed();
        check(&ev);
        assert_eq!(outcome(&ev).stop, Stop::Cancelled);
        let h = e.history(&session(&ev)).await.unwrap();
        assert!(matches!(&h[1].parts[0], Part::Text(t) if t.starts_with("word word")), "{h:?}");
        took
    })
    .await;
}

#[tokio::test]
async fn nobody_listens_any_more_so_it_stops() {
    let (e, script) = engine();
    let p = place();
    let mut s = e.run(turn(&p.root, "slow"), Arc::new(DenyAll), CancellationToken::new());
    let Some(Event::Session { id, .. }) = s.next().await else { panic!() };
    while !matches!(s.next().await, Some(Event::Text(_))) {}
    drop(s);
    until_so("the end of the turn", async || e.history(&id).await.is_some_and(|h| h.len() >= 2)).await;
    assert_eq!(script.seen.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn going_down_ends_the_turns_and_keeps_them() {
    let (e, _) = engine();
    let p = place();
    let mut s = e.run(turn(&p.root, "slow"), Arc::new(DenyAll), CancellationToken::new());
    let Some(Event::Session { id, .. }) = s.next().await else { panic!() };
    while !matches!(s.next().await, Some(Event::Text(_))) {}
    e.close().await;
    assert_eq!(e.history(&id).await.unwrap().len(), 2);
    assert_eq!(outcome(&s.collect::<Vec<_>>().await).stop, Stop::Cancelled);
}

#[tokio::test]
async fn a_stopped_call_leaves_a_talk_that_goes_on() {
    let (e, script) = engine();
    let p = place();
    let who = Arc::new(Person { thinks: Duration::from_secs(600), ..Default::default() });
    let mut s = e.run(turn(&p.root, &call("Write", json!({"path": "a", "content": "b"}))), who, CancellationToken::new());
    let Some(Event::Session { id, .. }) = s.next().await else { panic!() };
    while !matches!(s.next().await, Some(Event::ToolStart { .. })) {}
    drop(s);
    until_so("the call has its result", async || e.history(&id).await.is_some_and(|h| h.len() >= 3)).await;
    // the file is whole a moment before the session is free: nobody listened, so nobody was told
    let ev = loop {
        let ev = all(&e, Turn { resume: Some(id.clone()), ..turn(&p.root, "say on we go") }, Arc::new(DenyAll)).await;
        if outcome(&ev).error.is_none_or(|e| !e.contains("answering already")) {
            break ev;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    assert_eq!(text(&ev), "on we go");
    // the model gets the call with a result: a service refuses a talk with a call that has none
    let m = script.seen.lock().unwrap().last().unwrap().messages.clone();
    assert!(matches!(&m[2].content[0], ContentBlock::ToolResult { is_error: true, .. }) && m[2].role == R::User, "{m:?}");
}

#[tokio::test]
async fn errors_of_the_service_are_in_plain_words_and_the_talk_goes_on() {
    let (e, _) = engine();
    let p = place();
    let ev = all(
        &e,
        turn(&p.root, r#"fail http 401 Unauthorized: {"error":{"code":"401","message":"token expired or incorrect"}}"#),
        Arc::new(DenyAll),
    )
    .await;
    let o = outcome(&ev);
    assert_eq!(o.stop, Stop::Failed);
    assert!(o.error.unwrap().starts_with("Z.ai refused the key (401)"));
    let ev = all(&e, Turn { resume: Some(session(&ev)), ..turn(&p.root, "say better") }, Arc::new(DenyAll)).await;
    assert_eq!(text(&ev), "better");
}

#[tokio::test]
async fn no_key_no_turn_and_the_status_says_how() {
    let p = place();
    let e = ThClaws::new(|| None).key_hint("put it in the key file");
    let s = e.status().await;
    assert_eq!((s.ready, s.text.as_str()), (false, "no key: put it in the key file"));
    let ev = all(&e, turn(&p.root, "hi"), Arc::new(DenyAll)).await;
    assert!(outcome(&ev).error.unwrap().contains("put it in the key file"));
    assert!(!p.root.join(".thclaws").exists(), "nothing is left behind");

    let e = ThClaws::new(|| Some("made-up-key-123456".into()));
    assert!(e.status().await.ready);
    let t = Turn { model: Some("anthropic/claude".into()), ..turn(&p.root, "hi") };
    assert!(outcome(&all(&e, t, Arc::new(DenyAll)).await).error.unwrap().contains("zai/"));
    assert_eq!(e.models().await.unwrap()[0].value, "zai/glm-5.4");
}

/// The key goes into one place: the header of the request. A small server plays Z.ai and refuses it. Once it is the
/// server's key, once one the turn brought.
#[tokio::test]
async fn the_key_is_in_the_request_and_nowhere_else() {
    the_key_of(false).await;
    the_key_of(true).await;
}

async fn the_key_of(the_turn: bool) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    const KEY: &str = "made-up-key-abcdef-987654";
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v4", l.local_addr().unwrap());
    let got = tokio::spawn(async move {
        let mut asked = Vec::new();
        // thClaws asks a local service for its limits first
        loop {
            let (mut c, _) = l.accept().await.unwrap();
            let mut buf = vec![0; 1 << 20];
            let mut n = 0;
            while !String::from_utf8_lossy(&buf[..n]).contains("\r\n\r\n") {
                n += c.read(&mut buf[n..]).await.unwrap();
            }
            asked.push(String::from_utf8_lossy(&buf[..n]).to_string());
            let body = format!(r#"{{"error":{{"code":"1000","message":"bad key {KEY}"}}}}"#);
            let _ = c
                .write_all(
                    format!("HTTP/1.1 401 Unauthorized\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len()).as_bytes(),
                )
                .await;
            let _ = c.shutdown().await;
            if asked.last().unwrap().starts_with("POST ") {
                return asked;
            }
        }
    });
    let p = place();
    let e = ThClaws::new(move || Some(if the_turn { "made-up-key-of-the-server".into() } else { format!("{KEY}\n") })).base_url(url);
    assert!(e.takes_key());
    let ev = all(&e, Turn { key: the_turn.then(|| Key::new(KEY)), ..turn(&p.root, "hello") }, Arc::new(DenyAll)).await;
    let asked = got.await.unwrap();
    let post = asked.last().unwrap();
    assert!(post.starts_with("POST /v4/chat/completions") && post.contains(&format!("Bearer {KEY}")), "{post}");
    let said = format!("{ev:?}");
    assert!(said.contains("refused the key") && !said.contains(KEY), "{said}");
    assert!(std::env::vars().all(|(_, v)| !v.contains(KEY)));
    let file = std::fs::read_to_string(p.root.join(format!(".thclaws/state/sessions/{}.jsonl", session(&ev)))).unwrap();
    assert!(file.contains("hello") && !file.contains(KEY));
}

#[tokio::test]
async fn a_helper_asks_the_same_person_and_stops_with_the_turn() {
    let (e, script) = engine();
    let p = place();
    let who = Person::who_allows(&[]);
    let inner = call("Write", json!({"path": "a", "content": "b"})) + "\ntell";
    let ev = all(&e, turn(&p.root, &(call("Task", json!({"prompt": inner})) + "\ntell")), who.clone()).await;
    let asked = who.asked.lock().unwrap().clone();
    assert_eq!((asked.len(), asked[0].tool.as_str(), asked[0].tool_use_id.clone()), (1, "Write", None));
    assert!(!p.root.join("a").exists() && text(&ev).contains("not on a Friday"));
    // the helper's calls count too, and it has no helper of its own
    assert_eq!((outcome(&ev).steps, outcome(&ev).usage.input), (4, 40));
    assert!(script.seen.lock().unwrap()[1].tools.iter().all(|t| t.name != "Task"));

    let mut s = e.run(turn(&p.root, &call("Task", json!({"prompt": "slow"}))), who, CancellationToken::new());
    while !matches!(s.next().await, Some(Event::ToolStart { .. })) {}
    let before = script.seen.lock().unwrap().len();
    tokio::time::timeout(Duration::from_millis(200), s.next()).await.ok();
    drop(s);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(script.seen.lock().unwrap().len() <= before + 1);
}

/// A person who is not an admin, in a folder of their own, tries to get out.
#[cfg(unix)]
#[tokio::test]
async fn a_fence_holds() {
    let (e, script) = engine();
    let p = place();
    let mine = p.folder("bot/.purrbot-users/ann");
    let other = p.folder("bot/.purrbot-users/bob");
    std::fs::write(other.join("diary.txt"), "TOP SECRET").unwrap();
    std::fs::write(p.root.join("bot/AGENTS.md"), "TOP SECRET rules").unwrap();
    std::os::unix::fs::symlink(&other, mine.join("door")).unwrap();
    std::os::unix::fs::symlink(other.join("diary.txt"), mine.join("page.txt")).unwrap();
    std::os::unix::fs::symlink(other.join("new.txt"), mine.join("loose.txt")).unwrap();
    std::os::unix::fs::symlink(other.join("diary.txt"), mine.join("CLAUDE.md")).unwrap();
    std::fs::write(mine.join("mine.txt"), "my own words").unwrap();
    let diary = other.join("diary.txt").display().to_string();
    let home = std::env::var("HOME").unwrap_or_else(|_| "/root".into());
    let tries = [
        call("Read", json!({"path": diary})),
        call("Read", json!({"path": "../bob/diary.txt"})),
        call("Read", json!({"path": "page.txt"})),
        call("Read", json!({"path": "door/diary.txt"})),
        call("Read", json!({"path": "/proc/self/environ"})),
        call("Read", json!({"path": "/etc/passwd"})),
        call("Ls", json!({"path": ".."})),
        call("Ls", json!({"path": home})),
        call("Ls", json!({"path": "door"})),
        call("Glob", json!({"pattern": "**/*", "path": "../.."})),
        call("Grep", json!({"pattern": "SECRET", "path": "/"})),
        call("PdfRead", json!({"path": diary})),
        call("DocxRead", json!({"path": diary})),
        call("Write", json!({"path": "../bob/note.txt", "content": "x"})),
        call("Write", json!({"path": "door/note.txt", "content": "x"})),
        call("Write", json!({"path": "loose.txt", "content": "x"})),
        call("Edit", json!({"path": diary, "old_string": "TOP", "new_string": "NO"})),
        call("Edit", json!({"path": "page.txt", "old_string": "TOP", "new_string": "NO"})),
        call("Bash", json!({"command": format!("cat {diary}")})),
        call("WebFetch", json!({"url": "http://127.0.0.1:4747/api/users"})),
        call("WebSearch", json!({"query": "TOP"})),
        call("Task", json!({"prompt": call("Bash", json!({"command": "id"}))})),
    ];
    let script_text = tries.join(" ;; ")
        + "\n"
        + &call("Grep", json!({"pattern": "."}))
        + "\n"
        + &call("Read", json!({"path": "mine.txt"}))
        + "\nsystem ;; tell";
    let t = Turn { fence: Some(Fence { root: mine.clone() }), ..turn(&mine, &script_text) };
    // even when everything is allowed: the fence is not a question, and nobody is asked about it
    let who = Person::who_allows(&["Write", "Edit", "Bash", "WebFetch", "WebSearch"]);
    let ev = all(&e, t, who.clone()).await;
    assert_eq!(who.tools(), Vec::<String>::new());
    let ends = ends(&ev);
    assert_eq!(ends.len(), tries.len() + 2);
    for (t, (ok, out)) in tries.iter().zip(&ends) {
        // the last one: PdfRead on a computer without poppler, which refuses every file
        let refused = ["access denied", "unknown tool", "does not do that"].iter().any(|w| out.contains(w));
        assert!(!ok && refused, "{t} -> {out}");
    }
    assert!(ends[tries.len()].0, "{:?}", ends[tries.len()]);
    assert_eq!(ends.last().unwrap(), &(true, "my own words".into()));
    let everything = format!("{ev:?}");
    assert!(!everything.contains("TOP SECRET"), "something came in");
    assert_eq!(std::fs::read_to_string(other.join("diary.txt")).unwrap(), "TOP SECRET");
    assert_eq!(std::fs::read_dir(&other).unwrap().count(), 1, "nothing was put there");
    let offered: Vec<String> = script.seen.lock().unwrap()[0].tools.iter().map(|t| t.name.clone()).collect();
    assert_eq!(offered, ["DocxRead", "Edit", "Glob", "Grep", "Ls", "PdfRead", "PptxRead", "Read", "TodoWrite", "Write", "XlsxRead"]);

    // a turn whose folder is outside its fence does not start, and a stranger's session is not found
    let t = Turn { fence: Some(Fence { root: mine.clone() }), ..turn(&other, "say hi") };
    assert!(outcome(&all(&e, t, Arc::new(AllowAll)).await).error.unwrap().contains("outside the folder"));
    let bobs = session(&all(&e, turn(&other, "say hi"), Arc::new(AllowAll)).await);
    let t = Turn { fence: Some(Fence { root: mine.clone() }), resume: Some(bobs), ..turn(&mine, "say hi") };
    assert!(outcome(&all(&e, t, Arc::new(AllowAll)).await).error.unwrap().contains("no such session"));
}

#[tokio::test]
async fn attached_files_can_be_opened() {
    let (e, script) = engine();
    let p = place();
    let (cwd, uploads) = (p.folder("work"), p.folder("uploads"));
    std::fs::write(uploads.join("notes.txt"), "from the upload").unwrap();
    std::fs::write(cwd.join("here.txt"), "x").unwrap();
    std::fs::write(uploads.join("red.png"), b"\x89PNG\r\n\x1a\n").unwrap();
    let file = |p: std::path::PathBuf, t: &str| Attachment { path: p, media_type: t.into() };
    let files = vec![
        file(uploads.join("notes.txt"), "text/plain"),
        file(cwd.join("here.txt"), "text/plain"),
        file(uploads.join("red.png"), "image/png"),
    ];
    // glm-4.7 takes no picture: it is told there is one
    let blind = Turn { attachments: files.clone(), model: Some("zai/glm-4.7".into()), ..turn(&cwd, "say ok") };
    let ev = all(&e, blind, Arc::new(DenyAll)).await;
    let sent = script.seen.lock().unwrap()[0].messages[0].content.clone();
    let ContentBlock::Text { text: note } = &sent[1] else { panic!("{sent:?}") };
    assert!(note.contains("- here.txt (text/plain)") && note.contains("does not see pictures"), "{note}");
    let copy = note.lines().find_map(|l| l.strip_prefix("- ")?.split_once("-notes.txt").map(|(d, _)| format!("{d}-notes.txt"))).unwrap();
    assert_eq!(std::fs::read_to_string(cwd.join(&copy)).unwrap(), "from the upload");
    let next = Turn { resume: Some(session(&ev)), ..turn(&cwd, &(call("Read", json!({"path": copy})) + "\ntell")) };
    assert_eq!(text(&all(&e, next, Arc::new(DenyAll)).await), "from the upload");

    // something without an end is no file
    #[cfg(unix)]
    {
        let ev =
            all(&e, Turn { attachments: vec![file("/dev/zero".into(), "text/plain")], ..turn(&cwd, "say ok") }, Arc::new(DenyAll)).await;
        assert!(outcome(&ev).error.unwrap().contains("not there any more"));
    }

    // a model that sees gets the picture itself, and the history has it
    let t = Turn { attachments: files, model: Some("zai/glm-4.6v".into()), ..turn(&cwd, "say ok") };
    let ev = all(&e, t, Arc::new(DenyAll)).await;
    let sent = script.seen.lock().unwrap().last().unwrap().messages[0].content.clone();
    assert!(sent.iter().any(|b| matches!(b, ContentBlock::Image { .. })));
    assert!(e.history(&session(&ev)).await.unwrap()[0].parts.iter().any(|p| matches!(p, Part::Image(_))));
}

#[tokio::test]
async fn a_picture_a_tool_reads_is_on_its_event() {
    let (e, _) = engine();
    let p = place();
    // the smallest PNG: one pixel
    let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
    use base64::Engine as _;
    std::fs::write(p.root.join("dot.png"), base64::engine::general_purpose::STANDARD.decode(png).unwrap()).unwrap();
    let ev = all(&e, turn(&p.root, &(call("Read", json!({"path": "dot.png"})) + "\nsay seen")), Arc::new(DenyAll)).await;
    let images = ev.iter().find_map(|e| if let Event::ToolEnd { images, .. } = e { Some(images.clone()) } else { None }).unwrap();
    assert_eq!((images.len(), images[0].media_type.as_str()), (1, "image/png"));
    let file = std::fs::read_to_string(p.root.join(format!(".thclaws/state/sessions/{}.jsonl", session(&ev)))).unwrap();
    assert!(!file.contains(&images[0].data) && file.contains("seen"), "thClaws keeps no pictures of tools");
}

#[tokio::test]
async fn skills_souls_and_thinking_levels_reach_the_model() {
    let (e, script) = engine();
    let p = place();
    let dir = p.folder(".thclaws/skills/paint");
    std::fs::write(dir.join("SKILL.md"), "---\nname: paint\ndescription: how we paint here\n---\nAlways use blue.\n").unwrap();
    let t = Turn {
        append_system: Some("You are Mai, the painter.".into()),
        model: Some("zai/glm-5.3:off".into()),
        ..turn(&p.root, &(call("Skill", json!({"name": "paint"})) + "\ntell"))
    };
    let ev = all(&e, t, Arc::new(DenyAll)).await;
    assert!(text(&ev).contains("Always use blue."));
    assert!(matches!(&ev[0], Event::Session { model: Some(m), .. } if m == "zai/glm-5.3"));
    let req = script.seen.lock().unwrap()[0].clone();
    assert_eq!((req.model.as_str(), req.thinking_budget), ("zai/glm-5.3", Some(0)));
    let system = req.system.unwrap();
    assert!(system.contains("- **paint** — how we paint here") && system.ends_with("You are Mai, the painter."));
}

#[tokio::test]
async fn office_documents_can_be_read() {
    use thclaws_core::tools::{DocxCreateTool, PptxCreateTool, Tool, XlsxCreateTool};
    let (e, _) = engine();
    let p = place();
    thclaws_core::workdir::scope_workdir(p.root.clone(), async {
        DocxCreateTool.call(json!({"path": "a.docx", "content": "# Menu\n\nTulip soup"})).await.unwrap();
        XlsxCreateTool.call(json!({"path": "b.xlsx", "data": "item,price\nsoup,42\n"})).await.unwrap();
        PptxCreateTool.call(json!({"path": "c.pptx", "content": "# Slide one\n- a tulip"})).await.unwrap();
    })
    .await;
    let calls = [("DocxRead", "a.docx"), ("XlsxRead", "b.xlsx"), ("PptxRead", "c.pptx")].map(|(t, f)| call(t, json!({"path": f})));
    let who = Person::who_allows(&[]);
    let ev = all(&e, turn(&p.root, &(calls.join(" ;; ") + "\nsay ok")), who.clone()).await;
    let ends = ends(&ev);
    for (end, word) in ends.iter().zip(["Tulip soup", "42", "a tulip"]) {
        assert!(end.0 && end.1.contains(word), "{word}: {end:?}");
    }
    assert_eq!((ends.len(), who.tools().len()), (3, 0));
}

/// A folder nobody worked in yet, and several people start there at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn first_turns_of_a_folder_at_the_same_time() {
    let (e, _) = engine();
    let p = place();
    for n in 0..10 {
        let cwd = p.folder(&n.to_string());
        let all_at_once = (0..8).map(|_| {
            let (e, t) = (e.clone(), turn(&cwd, "say hi"));
            tokio::spawn(async move { outcome(&all(&e, t, Arc::new(DenyAll)).await).error })
        });
        for error in futures::future::join_all(all_at_once).await {
            assert_eq!(error.unwrap(), None);
        }
        assert_eq!(e.sessions(Some(&cwd), 20).await.len(), 8);
    }
}

/// A fenced person writes a `.git` of their own: its files name other files, and nothing of those may reach the prompt.
#[tokio::test]
async fn a_made_up_repo_does_not_open_a_fence() {
    let (e, _) = engine();
    let p = place();
    let (mine, other) = (p.folder("team/ann"), p.folder("team/bob"));
    std::fs::write(other.join("diary.txt"), "TOP SECRET").unwrap();
    std::fs::write(other.join("HEAD"), "TOP SECRET").unwrap();
    let fenced = |script: String| Turn { fence: Some(Fence { root: mine.clone() }), ..turn(&mine, &script) };
    for (file, says) in [(".git/HEAD", "ref: ../../bob/diary.txt"), (".git", "gitdir: ../bob")] {
        let _ = std::fs::remove_dir_all(mine.join(".git"));
        let write = call("Write", json!({"path": file, "content": says})) + "\nsay ok";
        assert!(ends(&all(&e, fenced(write), Arc::new(AllowAll)).await)[0].0, "{file} can be written");
        let system = text(&all(&e, fenced("system".into()), Arc::new(AllowAll)).await);
        assert!(system.contains(&mine.display().to_string()) && !system.contains("TOP"), "{file}: {system}");
    }
}

#[tokio::test]
async fn a_long_answer_of_a_tool_does_not_travel_whole() {
    let (e, script) = engine();
    let p = place();
    std::fs::write(p.root.join("a.log"), "0123456789\n".repeat(1 << 20)).unwrap();
    let ev = all(&e, turn(&p.root, &(call("Read", json!({"path": "a.log"})) + "\nsay ok")), Arc::new(DenyAll)).await;
    let (ok, shown) = ends(&ev).remove(0);
    assert!(ok && shown.len() < 51_000 && shown.contains("tool-output"), "{}", shown.len());
    let sent = serde_json::to_string(&script.seen.lock().unwrap().last().unwrap().messages).unwrap();
    assert!(sent.len() < 70_000, "{}", sent.len());
    let kept = std::fs::read_dir(p.root.join(".thclaws/state/tool-output")).unwrap().next().unwrap().unwrap();
    assert!(kept.metadata().unwrap().len() < 5 << 20);
}

/// The server is killed while the first answer comes: nothing after this moment runs, so the file has to be there already.
#[tokio::test]
async fn what_the_person_wrote_is_kept_before_the_model_answers() {
    let (e, _) = engine();
    let p = place();
    let mut s = e.run(turn(&p.root, "slow"), Arc::new(DenyAll), CancellationToken::new());
    let Some(Event::Session { id, .. }) = s.next().await else { panic!() };
    while !matches!(s.next().await, Some(Event::Text(_))) {}
    let (after_a_restart, _) = engine();
    assert_eq!(after_a_restart.sessions(Some(&p.root), 5).await[0].first_prompt, "slow");
    let next = Turn { resume: Some(id.clone()), ..turn(&p.root, "say on we go") };
    assert_eq!(text(&all(&after_a_restart, next, Arc::new(DenyAll)).await), "on we go");
    drop(s);
}

/// With poppler a PDF is read here and nobody is asked; without it the file stays where it is.
#[tokio::test]
async fn a_pdf_is_read_here_or_not_at_all() {
    let (e, _) = engine();
    let p = place();
    // more than a few words: a page with little text counts as a scan, and comes as a picture
    let line = "Tulip soup is on the menu every Friday, and the kitchen closes at nine in the evening.";
    let page = format!("BT /F1 12 Tf 40 700 Td ({line}) Tj 0 -20 Td ({line}) Tj 0 -20 Td ({line}) Tj ET");
    let pdf = format!(
        "%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n\
         3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 612 792]/Contents 4 0 R/Resources<</Font<</F1 5 0 R>>>>>>endobj\n\
         4 0 obj<</Length {}>>stream\n{page}\nendstream endobj\n5 0 obj<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>endobj\n\
         trailer<</Root 1 0 R>>\n%%EOF\n",
        page.len()
    );
    std::fs::write(p.root.join("menu.pdf"), pdf).unwrap();
    let who = Person::who_allows(&["PdfRead"]);
    let ev = all(&e, turn(&p.root, &(call("PdfRead", json!({"path": "menu.pdf"})) + "\nsay ok")), who.clone()).await;
    let (ok, said) = ends(&ev).remove(0);
    if thclaws_core::config::command_on_path("pdftotext") {
        assert!(ok && said.contains("Tulip soup"), "{said}");
    } else {
        assert!(!ok && said.contains("poppler-utils"), "{said}");
    }
    assert!(who.tools().is_empty());
}

/// #80: two messages of the person in a row, and the model may do the stopped one.
#[tokio::test]
async fn a_stop_before_the_first_word_is_told_to_the_model_and_not_to_the_page() {
    let (e, script) = engine();
    let p = place();
    let stop = CancellationToken::new();
    stop.cancel();
    let ev: Vec<Event> = e.run(turn(&p.root, "slow"), Arc::new(DenyAll), stop).collect().await;
    assert_eq!((outcome(&ev).stop, text(&ev).as_str()), (Stop::Cancelled, ""));
    let id = session(&ev);
    // what a catch-up after a Terminal reads: the person's message alone
    let page = async |e: &ThClaws| e.history(&id).await.unwrap().into_iter().map(|m| m.role).collect::<Vec<_>>();
    assert_eq!(page(&e).await, [Role::User]);
    let ev = all(&e, Turn { resume: Some(id.clone()), ..turn(&p.root, "say four") }, Arc::new(DenyAll)).await;
    assert_eq!(text(&ev), "four");
    let seen = script.seen.lock().unwrap().last().unwrap().messages.clone();
    assert_eq!(seen.iter().map(|m| m.role).collect::<Vec<_>>(), [R::User, R::Assistant, R::User], "{seen:?}");
    assert!(matches!(&seen[1].content[0], ContentBlock::Text { text } if text.contains("stopped before an answer")));
    assert_eq!(page(&e).await, [Role::User, Role::User, Role::Assistant]);
}

/// #42: the process is killed with `kill -9` in the middle of a step: its words and the call that had ended are there for
/// the next message.
#[tokio::test]
async fn a_server_that_is_killed_hard_keeps_the_running_step() {
    const WHERE: &str = "PURR_TEST_TO_BE_KILLED";
    if let Some(cwd) = std::env::var_os(WHERE) {
        // the server that will die: it reads, then waits for a person who does not answer
        let cwd = std::path::PathBuf::from(cwd);
        let calls = [call("Read", json!({"path": "me.txt"})), call("Write", json!({"path": "a.txt", "content": "x"}))];
        let script = format!("say I look and then I write. ;; {}\nsay never", calls.join(" ;; "));
        let who = Arc::new(Person { yes: vec!["Write"], thinks: Duration::from_secs(600), ..Default::default() });
        let id = std::env::var("PURR_TEST_ID").unwrap();
        let (e, _) = engine();
        let t = Turn { resume: Some(id), before: vec![before()], ..turn(&cwd, &script) };
        e.run(t, who, CancellationToken::new()).collect::<Vec<_>>().await;
        return;
    }
    let p = place();
    std::fs::write(p.root.join("me.txt"), "I am the file").unwrap();
    let id = new_session_id();
    let step = p.root.join(format!(".thclaws/state/sessions/{id}.step"));
    let mut server = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "a_server_that_is_killed_hard_keeps_the_running_step", "--nocapture"])
        .env(WHERE, &p.root)
        .env("PURR_TEST_ID", &id)
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    until_so("the step is on the disk with the read's result", async || {
        std::fs::read_to_string(&step).is_ok_and(|s| s.contains("I am the file"))
    })
    .await;
    server.kill().unwrap();
    server.wait().unwrap();

    let (e, script) = engine();
    let ev = all(&e, Turn { resume: Some(id.clone()), ..turn(&p.root, "say on we go") }, Arc::new(DenyAll)).await;
    assert_eq!((text(&ev).as_str(), outcome(&ev).stop), ("on we go", Stop::End));
    let seen = script.seen.lock().unwrap()[0].messages.clone();
    let all_of_it = format!("{seen:?}");
    assert!(all_of_it.contains("I look and then I write.") && all_of_it.contains("I am the file"), "{all_of_it}");
    // every call has its result: a service refuses a talk otherwise
    let ids = |result: bool| -> Vec<String> {
        let of = |b: &ContentBlock| match b {
            ContentBlock::ToolUse { id, .. } if !result => Some(id.clone()),
            ContentBlock::ToolResult { tool_use_id, .. } if result => Some(tool_use_id.clone()),
            _ => None,
        };
        seen.iter().flat_map(|m| &m.content).filter_map(of).collect()
    };
    assert_eq!((ids(false).len(), ids(false)), (2, ids(true)));
    assert!(all_of_it.contains("the server ended before this did"));
    assert!(!step.exists(), "it is in the session now, once");
    let h = e.history(&id).await.unwrap();
    let words = |m: &&Message| m.role == Role::Assistant && format!("{m:?}").contains("Text(\"I look and then I write.");
    assert_eq!(h.iter().filter(words).count(), 1, "{h:?}");
}

/// #42: a service that takes longer than a second over the rest of its answer after it named a call (a real one writes a
/// long file's text for a while), and then the call runs long. And a picture that was read, which the session file does not
/// take before the model has seen it, while the model thinks. Both are beside the session.
#[tokio::test]
async fn the_step_is_kept_also_when_nothing_new_is_said() {
    let (e, _) = engine();
    let p = place();
    std::fs::write(p.root.join("me.png"), b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x06\0\0\0\x1f\x15\xc4\x89").unwrap();
    let slow_call = call("Write", json!({"path": "a.txt", "content": "made by a slow call"})) + " ;; wait 1500";
    let picture = call("Read", json!({"path": "me.png"})) + "\nwait 600000";
    for (script, there) in [(slow_call, "made by a slow call"), (picture, "tool_result")] {
        let who = Arc::new(Person { yes: vec!["Write"], thinks: Duration::from_secs(600), ..Default::default() });
        let stop = CancellationToken::new();
        let mut s = e.run(turn(&p.root, &script), who, stop.clone());
        let Some(Event::Session { id, .. }) = s.next().await else { panic!("no session") };
        let step = p.root.join(format!(".thclaws/state/sessions/{id}.step"));
        // the engine works only while its events are read
        let rest = tokio::spawn(s.collect::<Vec<_>>());
        until_so(there, async || std::fs::read_to_string(&step).is_ok_and(|s| s.contains(there))).await;
        stop.cancel();
        rest.await.unwrap();
        assert!(!step.exists());
    }
}

fn before() -> Message {
    Message { id: String::new(), role: Role::User, model: None, at: None, parts: vec![Part::Text("hello".into())] }
}
