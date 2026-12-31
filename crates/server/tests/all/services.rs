//! Model services besides Z.ai, over real HTTP: thClaws as it is in the server, and a small service that writes down what it
//! was asked. What counts here: a key goes to its own address and nowhere else, and nobody spends the owner's by surprise.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use purr_engine::Engine;
use purrclaws::engines::{services, thclaws};
use purrclaws::testing::{until, until_so};
use reqwest::Method;
use serde_json::{Value, json};

use crate::common::{Server, error};
use crate::turns::{as_person, person};

const GLM: &str = "made-up-glm-key-of-the-server";
const OWN: &str = "made-up-key-of-the-box-upstairs";

/// What the service heard: the route, the header a key would be in, the body.
type Heard = Arc<Mutex<Vec<(String, String, Value)>>>;

struct Upstairs {
    base: String,
    heard: Heard,
}
impl Upstairs {
    /// `key`: it answers only to this one.
    async fn start(key: Option<&'static str>) -> Self {
        let heard: Heard = Arc::default();
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/v1", l.local_addr().unwrap());
        let app = axum::Router::new().fallback(answer).with_state((heard.clone(), key));
        tokio::spawn(async move { axum::serve(l, app).await });
        Self { base, heard }
    }
    fn heard(&self, route: &str) -> Vec<(String, String, Value)> {
        self.heard.lock().unwrap().iter().filter(|h| h.0 == route).cloned().collect()
    }
    fn port(&self) -> String {
        self.base.trim_end_matches("/v1").rsplit(':').next().unwrap().into()
    }
}

async fn answer(State((heard, key)): State<(Heard, Option<&'static str>)>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let said = |n: &str| parts.headers.get(n).and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
    let who = said("authorization") + &said("x-api-key");
    let body = axum::body::to_bytes(body, 1 << 24).await.unwrap();
    let body: Value = serde_json::from_slice(&body).unwrap_or_default();
    heard.lock().unwrap().push((parts.uri.path().into(), who.clone(), body.clone()));
    if key.is_some_and(|k| who != format!("Bearer {k}")) {
        return (StatusCode::UNAUTHORIZED, axum::Json(json!({ "error": { "message": format!("no: {who}") } }))).into_response();
    }
    match parts.uri.path() {
        "/v1/models" => axum::Json(json!({ "data": [{ "id": "tiny", "max_model_len": 32768 }, { "id": "large" }] })).into_response(),
        "/v1/chat/completions" => {
            let last = body["messages"].as_array().and_then(|m| m.last()).cloned().unwrap_or_default();
            let write = json!({ "path": "a.txt", "content": "from upstairs" }).to_string();
            let delta = match last["role"].as_str() {
                Some("tool") => json!({ "content": format!("The tool said {}", last["content"]) }),
                _ if last.to_string().contains("write") => {
                    json!({ "tool_calls": [{ "index": 0, "id": "c1", "type": "function", "function": { "name": "Write", "arguments": write } }] })
                }
                _ => json!({ "content": "hello from upstairs" }),
            };
            let end = if delta["tool_calls"].is_array() { "tool_calls" } else { "stop" };
            let one = json!({ "choices": [{ "index": 0, "delta": delta, "finish_reason": end }] });
            let sums = json!({ "choices": [], "usage": { "prompt_tokens": 10, "completion_tokens": 2 } });
            ([("content-type", "text/event-stream")], format!("data: {one}\n\ndata: {sums}\n\ndata: [DONE]\n\n")).into_response()
        }
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

struct Rig {
    s: Server,
    dir: PathBuf,
}
impl Rig {
    async fn start(glm: bool) -> Self {
        let s = Server::start().await;
        if glm {
            std::fs::write(&s.app.settings.glm_key_file, GLM).unwrap();
        }
        thclaws::install(&s.app);
        let dir = s.app.settings.home.join("project").canonicalize().unwrap_or_else(|_| s.app.settings.home.join("project"));
        std::fs::create_dir_all(&dir).unwrap();
        Self { s, dir }
    }
    async fn send(&self, m: Method, path: &str, body: Value) -> reqwest::Response {
        self.s.ask(m, path, &[("content-type", "application/json")], Some(&body.to_string())).await
    }
    async fn put(&self, id: &str, base: &str, shared: bool) -> Value {
        let row = json!({ "name": "The box upstairs", "wire": "chat", "baseUrl": base, "shared": shared });
        let r = self.send(Method::PUT, &format!("/api/model-services/{id}"), row).await;
        assert_eq!(r.status(), 200);
        r.json().await.unwrap()
    }
    async fn json(&self, path: &str) -> Value {
        self.s.get(path).await.json().await.unwrap()
    }
    fn key(&self, of: &Upstairs, key: &str) {
        let dir = self.s.app.settings.keys_dir();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("127.0.0.1_{}", of.port())), format!("{key}\n")).unwrap();
    }
    async fn turn(&self, body: Value) -> Vec<Value> {
        let mut body = body;
        body["cwd"] = json!(self.dir);
        body["engine"] = json!("thclaws");
        let r = self.send(Method::POST, "/api/turn", body).await;
        assert_eq!(r.status(), 200, "{}", r.text().await.unwrap());
        r.text().await.unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }
}
fn words(ev: &[Value]) -> String {
    ev.iter().filter(|e| e["type"] == "delta").filter_map(|e| e["text"].as_str()).collect()
}

#[tokio::test]
async fn a_service_is_added_gets_its_key_and_a_chat_runs_on_it() {
    let (r, up) = (Rig::start(true).await, Upstairs::start(Some(OWN)).await);
    // without its key it says so, and where the key belongs
    let v = r.put("own", &up.base, false).await;
    assert_eq!(
        (v["state"].as_str(), v["said"].as_str(), v["hasKey"].as_bool()),
        (Some("no-key"), Some("it asks for a key (401)"), Some(false))
    );
    let file = format!("keys/127.0.0.1_{}", up.port());
    assert!(v["keyFile"].as_str().unwrap().ends_with(&file) && v["keyHow"].as_str().unwrap().contains("umask 077"), "{v}");
    let models = r.json("/api/engines/thclaws/models").await.to_string();
    assert!(!models.contains("own/") && models.contains("zai/glm-5.4"), "{models}");

    r.key(&up, "made-up-wrong-key-1");
    let v = r.json("/api/model-services?again=1").await;
    assert_eq!((v[0]["state"].as_str(), v[0]["said"].as_str()), (Some("refused"), Some("it does not take the key (401)")));

    r.key(&up, OWN);
    let v = r.json("/api/model-services?again=1").await;
    assert_eq!((v[0]["state"].as_str(), v[0]["hasKey"].as_bool()), (Some("ready"), Some(true)));
    assert_eq!(v[0]["offers"], json!([{ "id": "tiny", "context": 32768 }, { "id": "large" }]));
    let models = r.json("/api/engines/thclaws/models").await;
    let of_own: Vec<_> = models.as_array().unwrap().iter().filter(|m| m["value"].as_str().unwrap().starts_with("own/")).collect();
    assert_eq!(
        of_own[0],
        &json!({ "value": "own/tiny", "displayName": "tiny", "description": "The box upstairs · 32k tokens of context" })
    );
    assert_eq!(of_own.len(), 2);

    // it asks before it writes, as on GLM
    let yes = async {
        let card = until("a card", async || r.s.app.chat.approvals.waiting(None).into_iter().next()).await;
        assert!(purrclaws::chat::approvals::answer(&r.s.app, &card.id, purr_engine::Answer::Allow));
        card.tool
    };
    let (ev, tool) = tokio::join!(r.turn(json!({ "prompt": "write a.txt", "model": "own/tiny" })), yes);
    assert_eq!(tool, "Write");
    assert_eq!(std::fs::read_to_string(r.dir.join("a.txt")).unwrap(), "from upstairs");
    assert_eq!(ev[0]["model"], "own/tiny");
    let end = ev.last().unwrap();
    assert_eq!(
        (end["type"].as_str(), end["isError"].as_bool(), end["costUsd"].as_f64()),
        (Some("result"), Some(false), Some(0.0)),
        "{end}"
    );

    // the service got its own key and its own name for the model
    let posts = up.heard("/v1/chat/completions");
    assert!(posts.len() == 2 && posts.iter().all(|p| p.1 == format!("Bearer {OWN}") && p.2["model"] == "tiny"), "{posts:?}");
    assert!(!format!("{:?}", up.heard.lock().unwrap()).contains(GLM), "the GLM key never leaves for another service");

    // the proof says where it went and which file the key was from
    let proof = r.json("/api/proof").await;
    let row = proof.as_array().or(proof["rows"].as_array()).unwrap()[0].clone();
    assert_eq!(row["dest"], format!("127.0.0.1:{} (The box upstairs)", up.port()));
    assert_eq!((&row["creds"], &row["provider"]), (&json!([file]), &json!("own")));

    // no key in the settings, in what the page gets, or in the log
    let app = &r.s.app;
    let config = std::fs::read_to_string(app.settings.home.join("data/config.json")).unwrap();
    let log: String = app.log.since(0, None).iter().map(|e| e.data.to_string()).collect();
    for said in [config, r.json("/api/model-services").await.to_string(), r.json("/api/config").await.to_string(), log, format!("{ev:?}")] {
        assert!(!said.contains(OWN) && !said.contains(GLM) && !said.contains("made-up-wrong-key-1"), "{said}");
    }
}

/// What the app asks and sets: one question, by the order a turn goes by.
#[tokio::test]
async fn the_app_asks_which_model_answers_and_chooses_another() {
    let (r, up) = (Rig::start(true).await, Upstairs::start(None).await);
    r.put("own", &up.base, false).await;
    let at = |session: &str| format!("/api/model-choice?cwd={}{session}", r.dir.display());
    let v = r.json(&at("")).await;
    assert_eq!((v["engine"].as_str(), v["now"].as_str(), v["isChosen"].as_bool()), (Some("thclaws"), Some("zai/glm-5.4"), Some(false)));
    let rows = v["rows"].as_array().unwrap();
    assert_eq!(rows[0], json!({ "value": "zai/glm-5.4", "name": "GLM-5.4", "service": "Z.ai", "context": 262144 }));
    let tiny = json!({ "value": "own/tiny", "name": "tiny", "service": "The box upstairs", "context": 32768 });
    assert!(rows.contains(&tiny), "{v}");

    let set = async |body: Value| r.send(Method::PUT, "/api/model-choice", body).await;
    let v: Value = set(json!({ "cwd": r.dir, "model": "own/tiny" })).await.json().await.unwrap();
    assert_eq!((v["now"].as_str(), v["isChosen"].as_bool()), (Some("own/tiny"), Some(true)));
    // a message that names no model runs on it, and its chat says so
    let ev = r.turn(json!({ "prompt": "hi" })).await;
    assert_eq!((ev[0]["model"].as_str(), words(&ev).as_str()), (Some("own/tiny"), "hello from upstairs"));
    let id = ev[0]["sessionId"].as_str().unwrap().to_string();
    let here = at(&format!("&session={id}"));
    assert_eq!(r.json(&here).await["now"], "own/tiny");
    // taken back: this chat goes on on what it answered on last, a new one on the engine's own
    let v: Value = set(json!({ "cwd": r.dir, "session": id })).await.json().await.unwrap();
    assert_eq!((v["now"].as_str(), v["isChosen"].as_bool()), (Some("own/tiny"), Some(false)));
    assert_eq!(r.json(&at("")).await["now"], "zai/glm-5.4");

    let (status, why) = error(set(json!({ "cwd": r.dir, "model": "own/none" })).await).await;
    assert_eq!((status, why.as_str()), (400, "thClaws does not offer \"own/none\" now"));
    assert_eq!(error(r.s.get(&at("&session=00000000-0000-4000-8000-000000000000")).await).await.0, 404);
    assert_eq!(error(r.s.get("/api/model-choice?cwd=here").await).await.0, 400);
}

#[tokio::test]
async fn a_key_goes_to_the_address_whose_name_is_on_it() {
    let (r, up, other) = (Rig::start(true).await, Upstairs::start(Some(OWN)).await, Upstairs::start(None).await);
    r.key(&up, OWN);
    assert_eq!(r.put("own", &up.base, false).await["state"], "ready");
    // the row points to another computer now: the key stays where it belongs
    let v = r.put("own", &other.base, false).await;
    assert_eq!((v["state"].as_str(), v["hasKey"].as_bool()), (Some("ready"), Some(false)));
    assert_eq!(words(&r.turn(json!({ "prompt": "hi", "model": "own/large" })).await), "hello from upstairs");
    let heard = format!("{:?}", other.heard.lock().unwrap());
    assert!(!heard.contains(OWN) && !heard.contains(GLM), "{heard}");
}

#[tokio::test]
async fn without_a_glm_key_it_runs_on_what_there_is() {
    let (r, up) = (Rig::start(false).await, Upstairs::start(None).await);
    let of = |v: Value| v.as_array().unwrap().iter().find(|e| e["id"] == "thclaws").cloned().unwrap();
    assert_eq!(of(r.json("/api/engines").await)["ready"], false);
    // a service that does not answer makes nothing ready
    r.put("gone", "http://127.0.0.1:9/v1", false).await;
    assert_eq!(of(r.json("/api/engines").await)["ready"], false);
    r.put("own", &up.base, false).await;
    let e = of(r.json("/api/engines").await);
    assert_eq!((e["ready"].as_bool(), e["status"].as_str()), (Some(true), Some("The box upstairs")));
    // GLM's models would answer nobody
    let models = r.json("/api/engines/thclaws/models").await;
    assert_eq!(models.as_array().unwrap().iter().map(|m| m["value"].as_str().unwrap()).collect::<Vec<_>>(), ["own/tiny", "own/large"]);
    let ev = r.turn(json!({ "prompt": "hi" })).await;
    assert_eq!((ev[0]["model"].as_str(), words(&ev).as_str()), (Some("own/tiny"), "hello from upstairs"));
    // a model of GLM still says what is missing
    let no = r.send(Method::POST, "/api/turn", json!({ "prompt": "hi", "model": "zai/glm-5.4", "cwd": r.dir, "engine": "thclaws" })).await;
    let (status, why) = error(no).await;
    assert!(status == 409 && why.contains("Z.ai (GLM) key"), "{status} {why}");
}

#[tokio::test]
async fn invited_people_get_it_only_when_the_owner_says_so() {
    let (r, up) = (Rig::start(true).await, Upstairs::start(None).await);
    let app = &r.s.app;
    let cwd = app.settings.home.join("bots/mew");
    std::fs::create_dir_all(&cwd).unwrap();
    let team = json!({ "id": "demo", "name": "Demo", "kind": "team", "source": { "type": "manual", "path": "" },
        "bots": [{ "id": "mew", "name": "Mew", "cwd": cwd, "engine": "thclaws", "model": "own/tiny" }] });
    purrclaws::workspaces::store::save(app, &serde_json::from_value(team).unwrap()).unwrap();
    let ask = json!({ "prompt": "hi", "workspace": "demo", "bot": "mew" });
    r.put("own", &up.base, false).await;
    let no = as_person(app, &person("kim"), ask.clone()).await.unwrap_err();
    assert!(no.status == 403 && no.message.starts_with("The box upstairs is for the admins of this server"), "{}", no.message);
    assert!(up.heard("/v1/chat/completions").is_empty());
    r.put("own", &up.base, true).await;
    let ev = as_person(app, &person("kim"), ask).await.unwrap();
    assert_eq!(words(&ev), "hello from upstairs");
}

#[tokio::test]
async fn who_cannot_talk_to_it_says_so() {
    let (r, up) = (Rig::start(true).await, Upstairs::start(None).await);
    let app = &r.s.app;
    r.put("own", &up.base, false).await;
    let thclaws = app.engines.get("thclaws").unwrap();
    // its own screen in a terminal knows GLM only
    let no = services::in_a_terminal(app, thclaws.as_ref(), Some("own/tiny")).unwrap_err();
    assert!(no.message.contains("answers on GLM only, not on The box upstairs"), "{}", no.message);
    assert!(services::in_a_terminal(app, thclaws.as_ref(), Some("zai/glm-5.4")).is_ok());
    // an engine that speaks to no other service; and one of a plugin, whose names for models are its own
    struct Deaf(&'static str);
    #[async_trait::async_trait]
    impl Engine for Deaf {
        fn id(&self) -> &'static str {
            self.0
        }
        fn label(&self) -> &'static str {
            self.0
        }
        fn note(&self) -> &'static str {
            ""
        }
        async fn status(&self) -> purr_engine::Status {
            purr_engine::Status { ready: true, text: "ready".into() }
        }
        async fn models(&self) -> purr_engine::Result<Vec<purr_engine::Model>> {
            Ok(vec![])
        }
        fn run(&self, _: purr_engine::Turn, _: Arc<dyn purr_engine::Approver>, _: purr_engine::CancellationToken) -> purr_engine::Events {
            Box::pin(futures::stream::empty())
        }
    }
    let no = services::for_turn(app, &Deaf("omp"), Some("own/tiny"), true).await.unwrap_err();
    assert_eq!(
        (no.status.as_u16(), no.message.as_str()),
        (409, "omp cannot use The box upstairs yet: pick thClaws for own/tiny, or a GLM model")
    );
    assert_eq!(services::for_turn(app, &Deaf("opencode"), Some("own/tiny"), true).await.unwrap(), None);
    assert!(services::models(app, &Deaf("omp")).await.is_empty());
    until_so("nothing was asked of it but its list", || up.heard("/v1/chat/completions").is_empty()).await;
}

#[tokio::test]
async fn a_service_that_went_away_leaves_the_picker_and_the_reason() {
    let r = Rig::start(true).await;
    let v = r.put("own", "http://127.0.0.1:9/v1", false).await;
    assert_eq!((v["state"].as_str(), v["said"].as_str()), (Some("away"), Some("it cannot be reached")));
    assert!(!r.json("/api/engines/thclaws/models").await.to_string().contains("own/"));
    let gone = r.s.ask(Method::DELETE, "/api/model-services/own", &[], None).await;
    assert_eq!(gone.status(), 200);
    assert_eq!(r.json("/api/model-services").await, json!([]));
    // a chat that ran on it says what is missing now
    let ev = r.turn(json!({ "prompt": "hi", "model": "own/tiny" })).await;
    let why = ev.iter().find(|e| e["type"] == "error").unwrap()["message"].as_str().unwrap();
    assert!(why.starts_with("there is no model service \"own\" here"), "{why}");
}
