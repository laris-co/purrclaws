//! /api/orchestra behind the real shell: what is refused and in which words (test/server/routes/orchestra.test.ts).

mod common;

use common::{Server, error};
use reqwest::Method;
use serde_json::{Value, json};

const ID: &str = "11111111-2222-3333-4444-555555555555";

async fn post(s: &Server, path: &str, body: Value) -> (u16, Value) {
    let r = s.ask(Method::POST, path, &[("content-type", "application/json")], Some(&body.to_string())).await;
    (r.status().as_u16(), r.json().await.unwrap())
}

fn team(s: &Server) -> String {
    use purrclaws::workspaces::store::{Workspace, WsBot, save};
    let home = s.app.settings.home.join("alpha").to_string_lossy().into_owned();
    std::fs::create_dir_all(&home).unwrap();
    let bot = WsBot { id: "alpha".into(), name: "Alpha".into(), cwd: home.clone(), ..Default::default() };
    save(&s.app, &Workspace { id: "demo-team".into(), name: "Demo".into(), bots: vec![bot], ..Default::default() }).unwrap();
    home
}

#[tokio::test]
async fn unknown_bots_and_wrong_requests() {
    let s = Server::start().await;
    team(&s);
    let nobody = json!({ "error": "no such bot in that workspace" });
    for ws in ["nope", "demo-team"] {
        assert_eq!(
            error(s.get(&format!("/api/orchestra/tree?ws={ws}&bot=beta")).await).await,
            (404, "no such bot in that workspace".into())
        );
        // null minutes: what the CLI's NaN becomes
        assert_eq!(post(&s, "/api/orchestra/sync", json!({ "ws": ws, "bot": "beta", "minutes": null })).await, (404, nobody.clone()));
        assert_eq!(post(&s, "/api/orchestra/send", json!({ "ws": ws, "bot": "beta", "text": "hi" })).await, (404, nobody.clone()));
    }
    assert_eq!(s.get("/api/orchestra/tree?bot=alpha").await.status(), 422);
    let (code, v) = post(&s, "/api/orchestra/sync", json!({ "ws": "demo-team", "bot": "alpha", "minutes": "6" })).await;
    assert_eq!((code, &v["on"], &v["property"]), (422, &json!("body"), &json!("minutes")));
    let missing = json!({ "error": "body.text: required", "on": "body", "property": "text" });
    assert_eq!(post(&s, "/api/orchestra/send", json!({ "ws": "nope", "bot": "alpha" })).await, (422, missing.clone()));
    assert_eq!(post(&s, "/api/orchestra/sync/zzzzzz/report", json!({ "session": "1111" })).await, (422, missing));

    let send = |more: Value| {
        let mut b = json!({ "ws": "demo-team", "bot": "alpha", "text": "hi" });
        b.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        post(&s, "/api/orchestra/send", b)
    };
    assert_eq!(send(json!({ "text": " " })).await, (400, json!({ "error": "empty" })));
    assert_eq!(send(json!({ "to": ID })).await, (400, json!({ "error": "no such session in this bot" })));
    let unknown = json!({ "error": "replyTo turn is not known (has that turn started?)" });
    assert_eq!(send(json!({ "replyTo": { "turn": "t1" }, "to": ID })).await, (400, unknown));
}

#[tokio::test]
async fn replies_syncs_and_reports() {
    let s = Server::start().await;
    let home = team(&s);
    for bad in [json!({ "session": "not-a-uuid", "text": "x" }), json!({ "session": ID, "text": " " })] {
        assert_eq!(post(&s, "/api/orchestra/reply", bad).await, (400, json!({ "error": "reply needs {session, text}" })));
    }
    assert_eq!(post(&s, "/api/orchestra/reply", json!({ "session": ID })).await.0, 422);
    assert_eq!(post(&s, "/api/orchestra/reply", json!({ "session": ID, "text": "x" })).await, (200, json!({ "ok": true, "queued": true })));

    assert_eq!(error(s.get("/api/orchestra/sync/zzzzzz").await).await, (404, "no such sync".into()));
    assert_eq!(error(s.get("/api/orchestra/sync/TOO-LONG").await).await, (404, "not found".into()));
    let gone = json!({ "error": "no such sync or session" });
    assert_eq!(post(&s, "/api/orchestra/sync/zzzzzz/report", json!({ "session": "1111", "text": "done" })).await, (404, gone));

    // a bot nobody has talked to yet
    let v: Value = s.get("/api/orchestra/tree?ws=demo-team&bot=Alpha").await.json().await.unwrap();
    assert_eq!((&v["bot"], &v["main"], &v["nodes"]), (&json!({ "id": "alpha", "name": "Alpha", "cwd": home }), &Value::Null, &json!([])));
    assert!(v["report"].as_str().unwrap().contains(" · 0 worktrees\n\nNo worktree sessions right now.\n\nYou are main"));
    let (code, v) = post(&s, "/api/orchestra/sync", json!({ "ws": "demo-team", "bot": "alpha" })).await;
    assert_eq!((code, &v["reports"], &v["mainCwd"]), (200, &json!([]), &json!(home)));
    let path = format!("/api/orchestra/sync/{}", v["id"].as_str().unwrap());
    for _ in 0..100 {
        let v: Value = s.get(&path).await.json().await.unwrap();
        if !v["delivered"].is_null() {
            return assert_eq!(v["delivered"], json!({ "error": "this bot has no main session yet" }));
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("the sync never ended");
}

/// One turn in a folder on the scripted engine; its session.
async fn talk(s: &Server, cwd: &str, words: &str) -> String {
    let body = json!({ "prompt": words, "cwd": cwd, "engine": "fake" }).to_string();
    let r = s.ask(Method::POST, "/api/turn", &[("content-type", "application/json")], Some(&body)).await;
    let text = r.text().await.unwrap();
    let init: Value =
        text.lines().map(|l| serde_json::from_str::<Value>(l).unwrap()).find(|e| e["type"] == "init").unwrap_or_else(|| panic!("{text}"));
    init["sessionId"].as_str().unwrap().into()
}
async fn wait_for(s: &Server, path: &str, ok: impl Fn(&Value) -> bool) -> Value {
    let mut v = Value::Null;
    for _ in 0..200 {
        v = s.get(path).await.json().await.unwrap();
        if ok(&v) {
            return v;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("{path} stayed {v:#}")
}

#[tokio::test]
async fn real_sessions_are_asked_and_answer() {
    let s = Server::start().await;
    let home = team(&s);
    if s.ask(Method::POST, "/api/turn", &[], Some(r#"{"prompt":"x"}"#)).await.status() == 501 {
        return eprintln!("not checked: this server has no chat turn yet (#7)");
    }
    let git = |args: &[&str]| {
        let who = ["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "init.defaultBranch=main", "-c", "commit.gpgsign=false"];
        assert!(std::process::Command::new("git").arg("-C").arg(&home).args(who).args(args).status().unwrap().success());
    };
    git(&["init", "-q"]);
    git(&["commit", "-q", "--allow-empty", "-m", "first"]);
    git(&["worktree", "add", "-q", "-b", "fix", "wt/fix"]);
    let (main, fix) = (talk(&s, &home, "I am main").await, talk(&s, &format!("{home}/wt/fix"), "I fix the button").await);

    let tree = "/api/orchestra/tree?ws=demo-team&bot=alpha";
    let v = wait_for(&s, tree, |v| v["nodes"].as_array().is_some_and(|n| n.len() == 2)).await;
    assert_eq!((&v["main"], &v["nodes"][1]["branch"], &v["nodes"][1]["sessions"][0]["id"]), (&json!(main), &json!("fix"), &json!(fix)));
    assert_eq!((&v["nodes"][1]["last"], &v["nodes"][1]["git"]["changed"]), (&json!("You said: I fix the button"), &json!(0)));

    let order =
        json!({ "ws": "demo-team", "bot": "alpha", "to": fix, "text": "Is it done?", "replyTo": { "session": main }, "from": "Beta" });
    let (_, v) = post(&s, "/api/orchestra/send", order).await;
    assert_eq!(v, json!({ "sent": [{ "session": fix, "branch": "fix", "how": "turn" }] }));
    let has = |words: &'static str| move |v: &Value| v.to_string().contains(words);
    wait_for(&s, &format!("/api/sessions/{main}"), has("[reply from Alpha] You said: [⌘J from Beta, session ")).await;

    let (_, v) = post(&s, "/api/orchestra/sync", json!({ "ws": "demo-team", "bot": "alpha", "ask": "What is left?" })).await;
    let v = wait_for(&s, &format!("/api/orchestra/sync/{}", v["id"].as_str().unwrap()), |v| !v["delivered"].is_null()).await;
    assert_eq!((&v["delivered"]["to"], &v["reports"][0]["via"]), (&json!("main (turn)"), &json!("turn")));
    wait_for(&s, &format!("/api/sessions/{main}"), has("1 worktree report for: \\\"What is left?\\\"")).await;
}
