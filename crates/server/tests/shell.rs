//! The whole server over real HTTP: who gets in, what is refused and in which words.

use std::net::SocketAddr;
use std::sync::Arc;

use purrclaws::{App, router, tempdir};
use reqwest::{Client, Method, Response, StatusCode, redirect};
use serde_json::{Value, json};

struct Server {
    app: Arc<App>,
    base: String,
    http: Client,
    _dir: tempdir::Dir,
}

impl Server {
    async fn start() -> Self {
        let (app, dir) = App::for_test();
        std::fs::create_dir_all(app.settings.dist.join("assets")).unwrap();
        std::fs::write(app.settings.dist.join("index.html"), "<title>purrclaws</title>").unwrap();
        std::fs::write(app.settings.dist.join("assets/a-1.js"), "1").unwrap();
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let service = router(app.clone()).into_make_service_with_connect_info::<SocketAddr>();
        tokio::spawn(async move { axum::serve(l, service).await });
        Self { app, base, http: Client::builder().redirect(redirect::Policy::none()).build().unwrap(), _dir: dir }
    }
    async fn ask(&self, m: Method, path: &str, headers: &[(&str, &str)], body: Option<&str>) -> Response {
        let mut r = self.http.request(m, format!("{}{path}", self.base));
        for (k, v) in headers {
            r = r.header(*k, *v);
        }
        if let Some(b) = body {
            r = r.body(b.to_string());
        }
        r.send().await.unwrap()
    }
    async fn get(&self, path: &str) -> Response {
        self.ask(Method::GET, path, &[], None).await
    }
}

async fn error(r: Response) -> (u16, String) {
    let status = r.status().as_u16();
    let v: Value = r.json().await.unwrap();
    (status, v["error"].as_str().unwrap_or_default().to_string())
}

const REMOTE: (&str, &str) = ("x-forwarded-for", "203.0.113.9");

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
    let log = std::fs::read_to_string(s.app.settings.data("audit.jsonl")).unwrap();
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
