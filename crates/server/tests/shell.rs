//! The shell around every route: who gets in, what is refused and in which words.

mod common;

use common::{REMOTE, Server, error};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

#[tokio::test]
async fn this_computer_gets_in_and_anybody_else_pairs() {
    let s = Server::start().await;
    assert_eq!(s.get("/api/info").await.status(), 200);
    assert_eq!(
        error(s.ask(Method::GET, "/api/info", &[REMOTE], None).await).await,
        (401, "not paired: run `purrbot pair` on the computer, or sign in".into())
    );
    let token = purrclaws::http::pair::token(&s.app, false).unwrap();
    let r = s.ask(Method::GET, &format!("/x?a=1&pair={token}"), &[REMOTE], None).await;
    assert_eq!(r.status(), StatusCode::FOUND);
    assert_eq!(r.headers()["location"], "/x?a=1");
    let cookie = r.headers()["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_string();
    assert_eq!(s.ask(Method::GET, "/api/info", &[REMOTE, ("cookie", &cookie)], None).await.status(), 200);
    assert_eq!(s.ask(Method::GET, "/api/info", &[REMOTE, ("authorization", &format!("Bearer {token}"))], None).await.status(), 200);
    // a wrong token is refused from this computer too
    assert_eq!(s.ask(Method::GET, "/api/info", &[("authorization", "Bearer nope")], None).await.status(), 401);
    // the token is in no line of the audit log
    let log = std::fs::read_to_string(s.app.settings.data.join("audit.jsonl")).unwrap();
    assert!(log.contains("pair (accepted)") && !log.contains(&token), "{log}");
}

#[tokio::test]
async fn refusals_in_the_old_words() {
    let s = Server::start().await;
    assert_eq!(error(s.get("/api/nothing").await).await, (404, "not found".into()));
    assert_eq!(error(s.get("/api/info/").await).await, (404, "not found".into()));
    assert_eq!(error(s.ask(Method::DELETE, "/api/config", &[], None).await).await, (404, "not found".into()));
    let r = s.ask(Method::PUT, "/api/config", &[], Some(r#"{"orphanSeconds":"x"}"#)).await;
    assert_eq!(r.status(), 422);
    let v: Value = r.json().await.unwrap();
    assert_eq!(v, json!({ "error": "body.orphanSeconds: must be number", "on": "body", "property": "orphanSeconds" }));
    assert_eq!(s.ask(Method::PUT, "/api/config", &[], Some("not json")).await.status(), 400);
}

#[tokio::test]
async fn another_sites_page_may_not_drive_it() {
    let s = Server::start().await;
    let evil = ("origin", "https://evil.example");
    assert_eq!(error(s.ask(Method::PUT, "/api/config", &[evil], Some("{}")).await).await, (403, "origin not allowed".into()));
    let r = s.ask(Method::OPTIONS, "/api/config", &[evil], None).await;
    assert!(!r.headers().contains_key("access-control-allow-origin"));
    assert_eq!(s.ask(Method::GET, "/api/config", &[("origin", &s.base.replace("127.0.0.1", "localhost"))], None).await.status(), 200);
}

#[tokio::test]
async fn settings_are_saved_and_told() {
    let s = Server::start().await;
    let r = s.ask(Method::PUT, "/api/config", &[], Some(r#"{"engine":"fake","defaultModel":"x"}"#)).await;
    assert_eq!(r.json::<Value>().await.unwrap(), json!({ "defaultModel": "x", "engine": "fake" }));
    let e: Value = s.get("/api/engines").await.json().await.unwrap();
    assert_eq!((e[0]["id"].as_str(), e[0]["default"].as_bool()), (Some("fake"), Some(true)));
    let log: Value = s.get("/api/audit").await.json().await.unwrap();
    assert_eq!((log[0]["action"].as_str(), log[0]["who"].as_str()), (Some("PUT /api/config"), Some("this machine")));
}

#[tokio::test]
async fn the_page_and_its_files() {
    let s = Server::start().await;
    let r = s.get("/").await;
    assert_eq!((r.status(), r.headers()["cache-control"].to_str().unwrap()), (StatusCode::OK, "no-cache"));
    assert!(s.get("/any/path").await.text().await.unwrap().contains("purrclaws"));
    let r = s.get("/assets/a-1.js").await;
    assert_eq!(r.headers()["cache-control"], "public, max-age=31536000, immutable");
    assert_eq!(s.get("/assets/gone.js").await.status(), 404);
    for bad in ["/../data/pair-token", "/%2e%2e/data/pair-token", "/..%2fdata%2fpair-token"] {
        let t = s.get(bad).await.text().await.unwrap();
        assert!(t.contains("<title>purrclaws"), "{bad} must give the page, not a file outside it");
    }
}
