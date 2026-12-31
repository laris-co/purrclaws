//! Settings and system routes over real HTTP.

use std::sync::Arc;
use std::time::Duration;

use crate::common::{REMOTE, Server, error};
use purr_engine::{Approver, CancellationToken, Engine, Events, Model, Status, Turn};
use purrclaws::{App, engines};
use reqwest::Method;
use serde_json::{Value, json};

async fn body(r: reqwest::Response) -> Value {
    assert_eq!(r.status(), 200, "{}", r.url());
    r.json().await.unwrap()
}

#[tokio::test]
async fn models_of_each_engine() {
    let s = Server::start().await;
    let echo = json!([{ "value": "fake/echo", "displayName": "Echo", "description": "says it back" }]);
    assert_eq!(body(s.get("/api/engines/fake/models").await).await, echo);
    assert_eq!(error(s.get("/api/engines/nosuch/models").await).await, (404, "no plugin \"nosuch\"".into()));
    // the default engine is thClaws until Settings say otherwise, and it is not in a test server
    assert_eq!(s.get("/api/models").await.status(), 404);
    s.ask(Method::PUT, "/api/config", &[], Some(r#"{"engine":"fake"}"#)).await;
    assert_eq!(body(s.get("/api/models?cwd=/tmp&auth=server").await).await, echo);
    assert_eq!(error(s.get("/api/models?auth=provider:nosuch").await).await, (502, "no provider \"nosuch\" in Settings → Engines".into()));
    assert_eq!(body(s.get("/api/omp/models").await).await, json!([]));
}

#[tokio::test]
async fn the_pool_and_letting_go() {
    let s = Server::start().await;
    assert_eq!(body(s.get("/api/pool").await).await, json!({ "engine": "thclaws", "warm": [] }));
    assert_eq!(body(s.get("/api/pool/omp").await).await, json!([]));
    let ask = async |b: &str| s.ask(Method::POST, "/api/pool/release", &[], Some(b)).await;
    assert_eq!(
        body(ask(r#"{"sessions":["11111111-2222-3333-4444-555555555555","not-an-id"]}"#).await).await,
        json!({ "released": [] }),
        "nothing was held"
    );
    assert_eq!(body(ask("").await).await, json!({ "released": [] }));
    assert_eq!(error(ask(r#"{"sessions":"all"}"#).await).await, (422, "body.sessions: must be array".into()));
}

#[tokio::test]
async fn folders_in_git_by_a_repeated_key() {
    let s = Server::start().await;
    let home = s.app.settings.home.clone();
    std::fs::create_dir_all(home.join("a,b/.git")).unwrap();
    std::fs::write(home.join("a,b/.git/HEAD"), "ref: refs/heads/main\n").unwrap();
    let (repo, plain) = (home.join("a,b").display().to_string(), home.display().to_string());
    let v = body(s.get(&format!("/api/where?cwd={repo}&cwd={plain}&cwd=relative")).await).await;
    let mut want = json!({});
    want[&repo] = json!({ "git": true, "branch": "main", "worktree": null });
    want[&plain] = json!({ "git": false, "branch": null, "worktree": null });
    assert_eq!(v, want);
    assert_eq!(body(s.get("/api/where").await).await, json!({}));
    assert_eq!(body(s.get("/api/where?cwd=").await).await, json!({}));
}

#[tokio::test]
async fn neighbours_and_repositories() {
    let s = Server::start().await;
    s.app.env.set("PURRBOT_PEERS", "https://beta.net.example:4748");
    s.app.env.set("TS_SOCKET", "/nowhere");
    s.app.env.set("GHQ_ROOT", s.app.settings.home.join("Code").to_str().unwrap());
    let here = json!({ "local": true, "host": "testbox" });
    assert_eq!(body(s.get("/api/peer").await).await, here);
    assert_eq!(body(s.get("/api/peer?machine=TestBox").await).await, here);
    let beta = json!({ "local": false, "machine": "beta", "url": "https://beta.net.example:4748" });
    assert_eq!(body(s.get("/api/peer?machine=Beta").await).await, beta);
    assert_eq!(body(s.get("/api/peer?machine=x").await).await["url"], Value::Null);
    assert_eq!(body(s.get("/api/peers").await).await, json!({ "tailnet": null }));
    assert_eq!(body(s.get("/api/repos").await).await["repos"], json!([]));
}

#[tokio::test]
async fn credentials_and_starting_over() {
    let s = Server::start().await;
    std::fs::write(&s.app.settings.glm_key_file, "made-up-server-key").unwrap();
    let v = body(s.get("/api/auth?cwd=~").await).await;
    assert_eq!(v["server"], json!({ "gateway": "api.z.ai" }));
    assert_eq!(v["folder"], json!({ "status": "none", "token": null, "hasClaudeAuth": false, "gateway": "api.z.ai" }));
    let info = body(s.get("/api/info").await).await;
    assert_eq!(info["gateway"], "api.z.ai");
    // a list, also with none open: the page fell over anything else when a session opened
    assert_eq!(info["terminals"], json!([]));
    // where the key is read from, never the key
    assert_eq!(info["glm"], json!({ "from": "file", "file": s.app.settings.glm_key_file }));

    s.ask(Method::PUT, "/api/prefs", &[], Some(r#"{"pinnedFolders":["/x"]}"#)).await;
    let reset = async |b: &str| s.ask(Method::POST, "/api/reset", &[], Some(b)).await;
    assert_eq!(body(reset("{}").await).await, json!({ "backup": null, "moved": [] }));
    assert_eq!(error(reset(r#"{"prefs":"yes"}"#).await).await, (422, "body.prefs: must be boolean".into()));
    let r = body(reset(r#"{"prefs":true}"#).await).await;
    assert_eq!(r["moved"], json!(["prefs.json"]));
    assert_eq!(body(s.get("/api/prefs").await).await["pinnedFolders"], json!([]));
    assert!(std::path::Path::new(r["backup"].as_str().unwrap()).join("prefs.json").is_file());
}

#[tokio::test]
async fn the_api_document() {
    let s = Server::start().await;
    let r = s.get("/openapi").await;
    assert_eq!(r.headers()["content-type"], "text/html; charset=utf-8");
    assert!(r.text().await.unwrap().contains("<title>purrclaws API</title>"));
    let d = body(s.get("/openapi/json").await).await;
    assert_eq!((d["info"]["version"].as_str(), d["openapi"].as_str()), (Some(purrclaws::VERSION), Some("3.1.2")));
    assert_eq!(s.ask(Method::GET, "/openapi/json", &[REMOTE], None).await.status(), 401);
}

#[tokio::test]
async fn an_engine_of_ours_has_a_switch() {
    let s = Server::start().await;
    let put = async |path: &str, b: &str| s.ask(Method::PUT, path, &[], Some(b)).await;
    let row = async || body(s.get("/api/engines").await).await[0].clone();
    assert!(row().await.get("on").is_none(), "on needs no word");
    let v = body(put("/api/engines/fake", r#"{"on":false}"#).await).await;
    assert_eq!((&v["id"], &v["on"], &v["ready"], &v["status"]), (&json!("fake"), &json!(false), &json!(false), &json!("off")));
    // no turn, no models, and it says where the switch is; saving the page does not undo it
    let says = "is off: turn it on in Settings → Engines, or pick another engine";
    let dir = s.app.settings.home.display().to_string();
    let turn = json!({ "prompt": "hi", "cwd": dir, "engine": "fake" }).to_string();
    let no = error(s.ask(Method::POST, "/api/turn", &[], Some(&turn)).await).await;
    assert!(no.0 == 409 && no.1.ends_with(says), "{no:?}");
    assert_eq!(s.get("/api/engines/fake/models").await.status(), 409);
    assert_eq!(put("/api/config", r#"{"engine":"fake"}"#).await.status(), 409, "off cannot be the default");
    assert_eq!(put("/api/config", "{}").await.status(), 200);
    assert_eq!(row().await["on"], false);
    // on again, and then the default: that one stays on
    assert!(body(put("/api/engines/fake", r#"{"on":true}"#).await).await.get("on").is_none());
    assert_eq!(s.get("/api/engines/fake/models").await.status(), 200);
    put("/api/config", r#"{"engine":"fake"}"#).await;
    assert!(error(put("/api/engines/fake", r#"{"on":false}"#).await).await.1.contains("pick another default first"));
    assert_eq!(put("/api/engines/nosuch", r#"{"on":false}"#).await.status(), 404);
    assert_eq!(put("/api/engines/fake", r#"{"on":"no"}"#).await.status(), 422);
}

/// An engine that takes its time over its list of models: longer than the 15 s an engine plugin has.
struct Slow;
#[async_trait::async_trait]
impl Engine for Slow {
    fn id(&self) -> &'static str {
        "slow"
    }
    fn label(&self) -> &'static str {
        "Slow"
    }
    fn note(&self) -> &'static str {
        "a test"
    }
    async fn status(&self) -> Status {
        Status { ready: true, text: "here".into() }
    }
    async fn models(&self) -> purr_engine::Result<Vec<Model>> {
        tokio::time::sleep(Duration::from_secs(20)).await;
        Ok(vec![])
    }
    fn run(&self, _: Turn, _: Arc<dyn Approver>, _: CancellationToken) -> Events {
        Box::pin(futures::stream::empty())
    }
}

/// On a machine that stands still an answer takes long and nothing is broken: a test stretches the limit (`Settings::limit`).
#[tokio::test(start_paused = true)]
async fn a_test_stretches_the_wait_for_a_list_of_models() {
    let (app, _dir) = App::for_test();
    app.engines.add(Arc::new(Slow));
    assert_eq!(engines::models(&app, "slow").await.map(|m| m.len()).map_err(|f| f.message), Ok(0));
}
