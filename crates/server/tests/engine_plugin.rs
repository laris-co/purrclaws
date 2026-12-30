//! An engine plugin end to end: the repo's own thClaws plugin (plugins/thclaws) as an ACP agent, with a stand-in for the
//! thclaws program (test/fixtures/fake-thclaws.ts). On this server thClaws itself is built in, so the plugin goes by
//! another name here. Ported from test/server/http/engine-plugin-e2e.test.ts; what the turn loop, the session list and
//! the history add to it is tested where they are.

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use common::Server;
use futures::StreamExt;
use purr_engine::{CancellationToken, DenyAll, Event, Mode, Stop, Turn};
use purrclaws::engines;
use purrclaws::host::manager;
use reqwest::Method;
use serde_json::{Value, json};

fn repo(p: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(p).canonicalize().unwrap()
}

fn text(ev: &[Event]) -> String {
    ev.iter().filter_map(|e| if let Event::Text(t) = e { Some(t.as_str()) } else { None }).collect()
}

#[tokio::test]
async fn off_on_a_turn_and_off_again() {
    let s = Server::start().await;
    let lib = &s.app.settings.plugin_dirs[0];
    let dir = lib.join("cats");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(repo("plugins/sdk.ts"), lib.join("sdk.ts")).unwrap();
    for f in ["acp.ts", "index.ts", "thclaws.ts", "plugin.json"] {
        std::fs::copy(repo("plugins/thclaws").join(f), dir.join(f)).unwrap();
    }
    let mut m: Value = serde_json::from_slice(&std::fs::read(dir.join("plugin.json")).unwrap()).unwrap();
    // under its own name it is no plugin here
    assert!(manager::discover(&s.app).is_empty());
    (m["id"], m["engine"]["label"], m["defaultOn"]) = (json!("cats"), json!("Cats"), json!(false));
    std::fs::write(dir.join("plugin.json"), m.to_string()).unwrap();
    let log = s.app.settings.home.join("thclaws.log");
    s.app.env.set("THCLAWS_BIN", &repo("test/fixtures/fake-thclaws.ts").display().to_string());
    s.app.env.set("FAKE_THCLAWS_LOG", &log.display().to_string());

    let list = async || s.get("/api/engines").await.json::<Vec<Value>>().await.unwrap();
    let all = list().await;
    assert_eq!(all.iter().map(|e| e["id"].as_str().unwrap()).collect::<Vec<_>>(), ["fake", "cats"]);
    let row = &all[1];
    assert_eq!(
        (&row["label"], &row["kind"], &row["ready"], &row["on"], &row["ownModel"], &row["status"]),
        (&json!("Cats"), &json!("plugin"), &json!(false), &json!(false), &json!(true), &json!("off"))
    );
    let why = async || engines::pick(&s.app, "cats").await.err().map(|e| (e.status.as_u16(), e.message));
    let off = Some((409, "engine Cats is off: turn its plugin on in Settings → Plugins, or pick another engine".to_string()));
    assert_eq!(why().await, off);
    let models = async |id: &str| common::error(s.get(&format!("/api/engines/{id}/models")).await).await;
    assert_eq!(models("cats").await, (409, format!("{} is off", m["name"].as_str().unwrap())));
    assert_eq!(models("nope").await, (404, "no plugin \"nope\"".into()));

    let switch =
        async |on: bool| s.ask(Method::PUT, "/api/plugin-library/cats", &[], Some(&json!({ "on": on }).to_string())).await.status();
    // Settings > Plugins on another screen follows a switch made here
    let mut events = s.get("/api/events").await;
    assert!(String::from_utf8_lossy(&events.chunk().await.unwrap().unwrap()).contains("hello"));
    assert_eq!(switch(true).await, 200);
    let mut heard = String::new();
    while !heard.contains(r#"{"type":"plugins.changed"}"#) {
        let next = tokio::time::timeout(Duration::from_secs(20), events.chunk()).await;
        heard.push_str(&String::from_utf8_lossy(&next.unwrap_or_else(|_| panic!("only {heard:?}")).unwrap().unwrap()));
    }
    for _ in 0..200 {
        if list().await[1]["ready"] == true {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(list().await[1]["status"].as_str().unwrap().contains("thclaws 0.0.0-fake"));
    let engine = engines::pick(&s.app, "cats").await.unwrap();
    // no catalogue in this home: an empty list, not an error
    s.app.env.set("XDG_CONFIG_HOME", "/nowhere");
    assert!(engine.models().await.is_ok());
    assert_eq!(s.get("/api/engines/cats/models").await.status(), 200);

    let cwd = s.app.settings.home.join("work");
    std::fs::create_dir_all(&cwd).unwrap();
    let turn = |prompt: &str, resume: Option<String>| Turn {
        cwd: cwd.clone(),
        prompt: prompt.into(),
        resume,
        mode: Mode::AcceptEdits,
        ..Default::default()
    };
    let run = async |t: Turn| engine.run(t, Arc::new(DenyAll), CancellationToken::new()).collect::<Vec<_>>().await;
    let ev = run(turn("hello cats", None)).await;
    let Event::Session { id, model, version } = &ev[0] else { panic!("{ev:?}") };
    assert_eq!((version.as_str(), model.is_some(), purr_engine::is_session_id(id)), ("Cats acp", true, true));
    assert_eq!(text(&ev), "สวัสดี first: hello cats\n");
    assert!(ev.iter().any(|e| matches!(e, Event::ToolStart { name, .. } if name == "Ls")));
    assert!(matches!(ev.last(), Some(Event::Done(o)) if o.stop == Stop::End && o.usage.output == 40));
    let runs = || std::fs::read_to_string(&log).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect::<Vec<Value>>();
    let args =
        json!(["-p", "--prompt-file", "-", "--permission-mode", "auto", "--allowed-tools", "Read,Ls,Glob,Grep,TodoWrite,Write,Edit"]);
    assert_eq!((&runs()[0]["cwd"], runs()[0]["args"].as_array().unwrap().iter().rev().take(4).count()), (&json!(cwd), 4));
    let got: Vec<Value> =
        runs()[0]["args"].as_array().unwrap().iter().filter(|a| *a != "-m" && !a.as_str().unwrap().contains('/')).cloned().collect();
    assert_eq!(json!(got), args, "Accept edits: read and edit tools only");
    let again = run(turn("and again", Some(id.clone()))).await;
    assert!(text(&again).contains("again (sess-fake0001): and again"), "{again:?}");

    // the same as the page asks for it: a turn over HTTP, then its session in the list and its messages
    let order = json!({ "prompt": "hello over HTTP", "cwd": cwd, "engine": "cats", "permissionMode": "acceptEdits" }).to_string();
    let r = s.ask(Method::POST, "/api/turn", &[], Some(&order)).await;
    assert_eq!(r.status(), 200);
    let said: Vec<Value> = r.text().await.unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let one = |kind: &str| said.iter().find(|e| e["type"] == kind).unwrap_or_else(|| panic!("no {kind}: {said:?}"));
    assert_eq!((&one("init")["claudeCode"], &one("result")["isError"]), (&json!("Cats acp"), &json!(false)));
    let id = one("init")["sessionId"].as_str().unwrap();
    let rows: Vec<Value> = s.get("/api/sessions").await.json().await.unwrap();
    let row = rows.iter().find(|r| r["sessionId"] == id).unwrap_or_else(|| panic!("not in the list: {rows:?}"));
    assert_eq!((&row["engine"], &row["cwd"]), (&json!("cats"), &json!(cwd)));
    let talk = s.get(&format!("/api/sessions/{id}")).await.text().await.unwrap();
    assert!(talk.contains("hello over HTTP") && talk.contains("first: hello over HTTP"), "{talk}");

    assert_eq!(switch(false).await, 200);
    assert_eq!(why().await, off);
    assert!(s.app.engines.get("cats").is_none());
    assert_eq!(list().await[1]["on"], false);
    manager::stop_all(&s.app).await;
}
