//! A whole server on a temporary folder, over real HTTP, with the scripted engine.
#![allow(dead_code)] // every test file uses its own part of this

pub mod term;

use std::net::SocketAddr;
use std::sync::Arc;

use purrclaws::{App, Settings, router, tempdir};
use reqwest::{Client, Method, Response, redirect};
use serde_json::Value;

pub struct Server {
    pub app: Arc<App>,
    pub base: String,
    pub http: Client,
    _dir: tempdir::Dir,
}

impl Server {
    pub async fn start() -> Self {
        Self::start_with(|_| {}).await
    }
    /// The same with other settings than a test usually has.
    pub async fn start_with(change: impl FnOnce(&mut Settings)) -> Self {
        let dir = tempdir::Dir::new();
        let mut settings = Settings::for_test(dir.path());
        change(&mut settings);
        let app = App::for_test_with(settings);
        std::fs::create_dir_all(app.settings.dist.join("assets")).unwrap();
        std::fs::write(app.settings.dist.join("index.html"), "<title>purrclaws</title>").unwrap();
        std::fs::write(app.settings.dist.join("assets/a-1.js"), "1").unwrap();
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let service = router(app.clone()).into_make_service_with_connect_info::<SocketAddr>();
        tokio::spawn(async move { axum::serve(l, service).await });
        Self { app, base, http: Client::builder().redirect(redirect::Policy::none()).build().unwrap(), _dir: dir }
    }
    pub async fn ask(&self, m: Method, path: &str, headers: &[(&str, &str)], body: Option<&str>) -> Response {
        let mut r = self.http.request(m, format!("{}{path}", self.base));
        for (k, v) in headers {
            r = r.header(*k, *v);
        }
        if let Some(b) = body {
            r = r.body(b.to_string());
        }
        r.send().await.unwrap()
    }
    pub async fn get(&self, path: &str) -> Response {
        self.ask(Method::GET, path, &[], None).await
    }
}

/// The status and the `error` of an answer.
pub async fn error(r: Response) -> (u16, String) {
    let status = r.status().as_u16();
    let v: Value = r.json().await.unwrap();
    (status, v["error"].as_str().unwrap_or_default().to_string())
}

/// Makes a request come from another computer: it has to say who it is.
pub const REMOTE: (&str, &str) = ("x-forwarded-for", "203.0.113.9");
