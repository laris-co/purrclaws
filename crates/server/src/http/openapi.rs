//! /openapi (the Scalar page) and /openapi/json (the OpenAPI 3.1 document).
//!
//! The document is the contract itself: `docs/contract/openapi.json`, recorded from the Bun server, which made it out of
//! its route schemas. What is ours is put on top when it is first asked for: title and version, the bodies the recording
//! left empty (from `schemas.json`, which the shell checks requests with), the 422 of a request that does not fit, the
//! 501 of a route that is not ported yet, and the words where the old ones speak of Claude Code.
//!
//! Admins only, and never a hosted site's page (`roles`, `shell`): it describes this machine.

use std::sync::{Arc, LazyLock};

use axum::body::Body;
use axum::extract::State;
use axum::http::{Method, Request, StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use bytes::Bytes;
use serde_json::{Map, Value, json};
use tokio::sync::OnceCell;
use tower::ServiceExt;

use super::schema;
use super::shell::colon;
use crate::{App, VERSION, routes};

const TITLE: &str = "purrclaws API";
const ABOUT: &str = "The HTTP API of one purrclaws server: the web page, the purrbot CLI, the SDK and the iOS app all use it. Requests and \
     answers are JSON; an error answer is `{ error }` with its status. A request that does not fit its schema is a 422 that \
     names the field (`{ error, on, property }`). A route marked 501 is not ported to the Rust server yet. A phone or another \
     computer must be paired first (`purrbot pair`).";

/// What an operation does here, where the recorded words are about Claude Code.
const WORDS: &[(&str, &str)] = &[
    (
        "GET /api/info",
        "Where this server listens, its machine name and version, the default engine (`claude`, the page's old name for it) and its version, the config file, the host its turns go to and its terminals. `purrbot status` / `doctor` and the tailnet probe of other servers read it.",
    ),
    (
        "GET /api/pool",
        "The engine of a turn that names none. `warm` is empty: thClaws runs inside the server and omp in one host for all sessions (GET /api/pool/omp), so no process is kept per session.",
    ),
    ("GET /api/pool/omp", "omp's host process, when it runs: whether it is busy and the sessions it holds."),
    (
        "POST /api/pool/release",
        "Lets every engine go of what it holds for these sessions, so a terminal outside the server is the only one that writes them. `released` names the ones an engine really held. A session with a turn running is left alone.",
    ),
    ("GET /api/config", "The settings on this machine (config.json): defaults, engine, providers, plugin switches."),
    (
        "PUT /api/config",
        "Replaces config.json with the known fields of the body; bad values are dropped, plugin switches kept. 400 when the body is not JSON or claudePath is not a file.",
    ),
    (
        "POST /api/reset",
        "Moves the server's own files (workspaces, prefs, uploads) to a dated backup folder. Sessions and repositories stay. Settings > Reset calls it.",
    ),
    (
        "GET /api/auth",
        "What a turn in this folder can run on: this server's GLM key, a key the folder's .envrc brings, and Settings' providers on Z.ai. Names and hosts only, never a value. `tokens` (Claude logins) is always empty: no engine here can use one.",
    ),
    ("GET /api/engines", "thClaws and omp, then every engine plugin, and whether each is ready. The default one comes first."),
    (
        "GET /api/engines/{id}/models",
        "The models this engine offers, as provider/id. 404 for a name that is no engine, 502 when the engine cannot say, 504 when it does not answer in 15 seconds.",
    ),
    (
        "GET /api/models",
        "The models of the default engine. 502 when the engine cannot say, or the credentials name a provider that is not in Settings.",
    ),
    ("GET /api/omp/models", "omp's own list, Z.ai's first. Empty when omp is not in this server."),
    (
        "GET /api/term",
        "The terminal's WebSocket: thClaws or omp in a folder or on a session, or a herdr pane attached. Refused before the upgrade with 404 (a session its engine does not have), 403 or 409 (somebody else writes it); the same address without a WebSocket answers with the reason.",
    ),
    (
        "GET /api/peers",
        "Asks tailscaled over its local socket which machines are online, tries each one's https address for a server, and says whether the asking page may use it. Kept 15 s per origin.",
    ),
    (
        "GET /api/repos",
        "Every repository under ghq's folder (GHQ_ROOT, else git's ghq.root, else ~/ghq), for New chat's picker. ghq itself need not be installed. Kept 5 minutes and refreshed behind the answer.",
    ),
    ("GET /api/where", "For each absolute folder asked: is it in git, its branch and its linked worktree, read from .git now."),
    (
        "POST /api/sessions/{id}/summon",
        "The SAME session moves to a herdr pane (thclaws or omp, resumed) and is kept awake as a long run. Live already: brought to the front. The Summon button, `purrbot summon` and !stay call it.",
    ),
    (
        "POST /api/sessions/{id}/fork-herdr",
        "Copies the session to a new id and resumes the copy in a new herdr workspace (the unnamed herdr session is started when none runs). The original stays here.",
    ),
    (
        "POST /api/proof/run",
        "One tiny turn on each engine that is ready, run by this server itself, and what came back. Called by the Proof page.",
    ),
];

/// The words the recording has in its fields and examples that are about Claude Code, and what is true here. In this order:
/// the last lines catch what the ones above do not name.
const SAID: &[(&str, &str)] = &[
    ("Claude Code session id", "session id"),
    ("Claude Code session", "session"),
    ("the Claude Code menu", "the menu"),
    ("until Claude Code answers it", "until the engine answers it"),
    ("warm Claude Code process", "warm engine process"),
    ("Claude Code's system prompt", "part of the engine's prompt"),
    ("extra Claude Code flags", "extra engine flags"),
    ("Claude Code arguments", "Engine arguments"),
    ("A model service Claude Code can talk to besides Claude itself", "A model service of your own"),
    ("for each Claude Code role", "for each role"),
    ("which Claude Code runs (empty = PURRBOT_CLAUDE, else claude on PATH)", "not used here: the engines come with the server"),
    ("Claude token names in pass (claude/token-<name>)", "always empty: no engine here uses a Claude login"),
    ("The Claude token NAME from its config.", "The login name in its config; not used here."),
    ("null = Claude itself", "null = the server's own"),
    ("first word of `claude --version`; null when claude is bundled", "the default engine's version"),
    ("whether those turns run in Claude Code's sandbox here", "whether those turns are fenced here"),
    (
        "users' turns run in Claude Code's sandbox on this machine (no network to this computer, writes in the bot's folder)",
        "users' turns are fenced on this machine: they write in the bot's own folder only",
    ),
    ("OTEL and claude --debug lines into /api/debug; the pool engine runs one-shot", "the engine's debug lines go to /api/debug"),
    ("Claude Code only", "not said by these engines"),
    ("on Claude Code rows", "on rows of thClaws"),
    ("an SDK app or claude -p", "another program"),
    ("the claude -p engine's permission prompt", "an outside permission prompt"),
    ("The claude -p engine's permission prompt (mcp/approve.ts)", "An outside permission prompt"),
    ("Claude Agent SDK · query() (warm pool)", "thClaws, inside the server"),
    ("claude --output-format stream-json --resume", "thclaws --resume"),
    ("it ran as claude -p", "it ran one headless turn"),
    ("api.anthropic.com (Claude, default)", "api.z.ai (Z.ai)"),
    ("Claude Code's transcripts", "the engines' transcripts"),
    ("the Claude Code transcripts", "the transcripts"),
    ("Claude Code", "thClaws/omp"),
    ("claude -p", "a headless turn"),
];

/// Routes the recording does not have: two the Bun server never put in its document (#92), and those that are new here.
fn unrecorded(paths: &mut Value) {
    let id = json!({ "name": "id", "in": "path", "required": true, "schema": { "type": "string" } });
    let last = json!({ "name": "last", "in": "query", "required": false, "schema": { "type": "number", "description": "how many of the newest messages; 25, at most 2000" } });
    let ok =
        |words: &str| json!({ "200": { "description": words, "content": { "application/json": { "schema": { "type": "object" } } } } });
    paths["/api/sessions/{id}/tail"]["get"] = json!({
        "tags": ["Sessions"], "summary": "The end of a session", "operationId": "getApiSessionsByIdTail",
        "description": "The newest messages, each with its time, and which engine and folder. Reads only the end of the transcript.",
        "parameters": [id, last], "responses": ok("The newest messages.")
    });
    let which = json!({ "name": "id", "in": "path", "required": true, "schema": { "type": "string" } });
    paths["/api/engines/{id}"]["put"] = json!({
        "tags": ["Settings"], "summary": "Switch an engine on or off", "operationId": "putApiEnginesById",
        "description": "{ on }: for thClaws, omp or an engine plugin. One that is off runs no new turn and opens no terminal (409); its chats stay readable, and what runs goes on to its end. 409 for the default engine: pick another one first.",
        "parameters": [which], "requestBody": { "content": { "application/json": { "schema": { "type": "object", "required": ["on"], "properties": { "on": { "type": "boolean" } } } } }, "required": true },
        "responses": ok("The engine as GET /api/engines shows it.")
    });
    let chat = |name: &str, must: bool, words: &str| json!({ "name": name, "in": "query", "required": must, "schema": { "type": "string", "description": words } });
    paths["/api/model-choice"]["get"] = json!({
        "tags": ["Settings"], "summary": "Which model answers in a chat", "operationId": "getApiModelChoice",
        "description": "What answers the next message in this chat (now), whether it was chosen for this bot, and every other model it could be.",
        "parameters": [chat("cwd", true, "the chat's folder"), chat("session", false, "the chat; without it a new one in that folder")],
        "responses": ok("The engine, the model and the choice.")
    });
    paths["/api/model-choice"]["put"] = json!({
        "tags": ["Settings"], "summary": "Choose the model of a bot", "operationId": "putApiModelChoice",
        "description": "{ cwd, session?, model? }: for all chats of the bot of this folder on this engine, from the next message on. Without model it is again what it would be by itself.",
        "requestBody": { "content": { "application/json": { "schema": { "type": "object", "required": ["cwd"], "properties": { "cwd": { "type": "string" }, "session": { "type": "string" }, "model": { "type": "string" } } } } }, "required": true },
        "responses": ok("The choice as GET /api/model-choice shows it.")
    });
    let services = "A model service is where models besides Z.ai's are asked: another maker's (Anthropic, OpenAI) or a server of your own (vLLM, llama.cpp, Ollama). Its models are named <service>/<model>.";
    paths["/api/model-services"]["get"] = json!({
        "tags": ["Settings"], "summary": "List the model services", "operationId": "getApiModelServices",
        "description": format!("{services} Each with its state, the models it offers, and the file its key belongs in; never a key. With ?again=1 every service is asked anew."),
        "parameters": [{ "name": "again", "in": "query", "required": false, "schema": { "type": "string" } }],
        "responses": ok("The services.")
    });
    let row = json!({ "type": "object", "required": ["name", "wire", "baseUrl"], "properties": {
        "name": { "type": "string" },
        "wire": { "type": "string", "enum": ["chat", "messages"], "description": "chat: as OpenAI, vLLM, llama.cpp and Ollama talk; messages: as Anthropic does" },
        "baseUrl": { "type": "string", "description": "https://, or http:// inside your own network" },
        "models": { "type": "array", "items": { "type": "string" }, "description": "the models to offer; none: all the service names itself" },
        "shared": { "type": "boolean", "description": "invited people may use it too" } } });
    paths["/api/model-services/{id}"]["put"] = json!({
        "tags": ["Settings"], "summary": "Add a model service, or change it", "operationId": "putApiModelServicesById",
        "description": format!("{services} The whole row is replaced. The key is not sent here: it is a file named by the address it belongs to, so it goes nowhere else."),
        "parameters": [which], "requestBody": { "content": { "application/json": { "schema": row } }, "required": true },
        "responses": ok("The service as GET /api/model-services shows it.")
    });
    paths["/api/model-services/{id}"]["delete"] = json!({
        "tags": ["Settings"], "summary": "Take a model service away", "operationId": "deleteApiModelServicesById",
        "description": "Its chats stay; the next message there names another model.",
        "parameters": [which], "responses": ok("{ ok: true }")
    });
    paths["/api/brain/build/stop"]["post"] = json!({
        "tags": ["Brain"], "summary": "Stop a brain build", "operationId": "postApiBrainBuildStop",
        "description": "Stops a running build of a folder's brain ({ cwd }). The brain from before stays.",
        "requestBody": { "content": {}, "required": true }, "responses": ok("{ stopped }: whether a build was running.")
    });
}

/// The same for the short title of an operation.
const TITLES: &[(&str, &str)] =
    &[("GET /api/engines/{id}/models", "List an engine's models"), ("GET /api/models", "List the default engine's models")];

/// The page's script: a pinned file of jsDelivr, checked by its hash, so nobody but this version runs on the page. (The
/// browser needs the internet once for it.) Its buttons that send the document to Scalar's own cloud (share, deploy, ask an
/// AI) and its telemetry are off: the document describes this machine and stays with it.
const SCALAR: &str = "https://cdn.jsdelivr.net/npm/@scalar/api-reference@1.88.0/dist/browser/standalone.js";
const SCALAR_HASH: &str = "sha384-EqxZbpc6fWzLoOtNJjm24j61zNQ6Rx5036TDFn84mI+ScgpUOYBghjuYMGddOviy";

static PAGE: LazyLock<String> = LazyLock::new(|| {
    let set = json!({ "url": "/openapi/json", "layout": "modern", "theme": "kepler", "hideClientButton": true, "defaultOpenAllTags": false, "showDeveloperTools": "never", "agent": { "disabled": true }, "mcp": { "disabled": true }, "telemetry": false, "metaData": { "title": TITLE } });
    let set = set.to_string().replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;");
    format!(
        r#"<!doctype html>
<html lang="en">
  <head>
    <title>{TITLE}</title>
    <meta charset="utf-8" />
    <meta name="viewport" content="width=device-width, initial-scale=1" />
    <style>body {{ margin: 0; }}</style>
  </head>
  <body>
    <script id="api-reference" data-configuration="{set}"></script>
    <script src="{SCALAR}" integrity="{SCALAR_HASH}" crossorigin="anonymous" referrerpolicy="no-referrer"></script>
  </body>
</html>
"#
    )
});

/// That one script, and nothing of the page goes anywhere else.
const PAGE_MAY: &str = "default-src 'none'; script-src https://cdn.jsdelivr.net/npm/@scalar/; style-src 'unsafe-inline'; font-src data:; \
     img-src 'self' data: blob:; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

pub async fn page() -> Response {
    ([(header::CONTENT_SECURITY_POLICY, PAGE_MAY)], Html(PAGE.as_str())).into_response()
}

/// The document. Made once: it does not change while the server runs.
pub async fn document(State(app): State<Arc<App>>) -> Response {
    static DOC: OnceCell<Bytes> = OnceCell::const_new();
    let doc = DOC.get_or_init(async || Bytes::from(build(&app).await.to_string())).await;
    ([(header::CONTENT_TYPE, "application/json")], doc.clone()).into_response()
}

async fn build(app: &Arc<App>) -> Value {
    let mut doc: Value =
        serde_json::from_str(include_str!("../../../../docs/contract/openapi.json")).expect("docs/contract/openapi.json is JSON");
    doc["info"] = json!({ "title": TITLE, "version": VERSION, "description": ABOUT });
    if let Some(tags) = doc["tags"].as_array_mut() {
        for t in tags {
            if t["name"] == "Sessions" {
                t["description"] = json!("Sessions of thClaws and omp: list, history, rename, fork, file, wake and sleep in herdr.");
            }
        }
    }
    let answer = |words: &str, shape: &str| json!({ "description": words, "content": { "application/json": { "schema": { "$ref": format!("#/components/schemas/{shape}") } } } });
    doc["components"]["responses"] = json!({
        "Invalid": answer("The request does not fit this route's schema: what is wrong, and in which field.", "ValidationBody"),
        "NotPorted": answer("Not ported to the Rust server yet.", "ErrorBody"),
    });
    let ported = Ported::new(app);
    unrecorded(&mut doc["paths"]);
    for (path, methods) in doc["paths"].as_object_mut().into_iter().flatten() {
        for (method, op) in methods.as_object_mut().into_iter().flatten() {
            let method = method.to_uppercase();
            let key = format!("{method} {path}");
            if let Some((_, words)) = WORDS.iter().find(|(k, _)| *k == key) {
                op["description"] = json!(words);
            }
            if let Some((_, title)) = TITLES.iter().find(|(k, _)| *k == key) {
                op["summary"] = json!(title);
            }
            let pattern = colon(path);
            let rules = schema::route(&method, &pattern).or_else(|| schema::route("*", &pattern));
            if let Some(body) = rules.and_then(|r| r.body.as_ref())
                && op["requestBody"]["content"].as_object().is_none_or(Map::is_empty)
            {
                op["requestBody"] = json!({ "required": true, "content": { "application/json": { "schema": body } } });
            }
            if rules.is_some_and(|r| r.body.is_some() || r.query.is_some() || r.params.is_some()) {
                op["responses"]["422"] = json!({ "$ref": "#/components/responses/Invalid" });
            }
            if !ported.has(&method, path).await {
                op["responses"]["501"] = json!({ "$ref": "#/components/responses/NotPorted" });
            }
        }
    }
    tidy(&mut doc);
    doc
}

// marks of the old server's schema library that mean nothing in a document, and its words about another engine
fn tidy(v: &mut Value) {
    match v {
        Value::Object(o) => {
            o.shift_remove("~elyTyp");
            o.values_mut().for_each(tidy);
        }
        Value::Array(a) => a.iter_mut().for_each(tidy),
        Value::String(s) if s.contains("laude") => *s = SAID.iter().fold(std::mem::take(s), |s, (old, new)| s.replace(old, new)),
        _ => {}
    }
}

/// Which routes this server has: the same router, with a layer that answers before any handler runs.
struct Ported(axum::Router);

impl Ported {
    fn new(app: &Arc<App>) -> Self {
        let here = axum::middleware::from_fn(async |_: axum::extract::Request, _: axum::middleware::Next| StatusCode::IM_A_TEAPOT);
        // a wrong method on a path that is there would pass that layer too: it gets an answer of its own
        Self(routes::all().route_layer(here).method_not_allowed_fallback(async || StatusCode::METHOD_NOT_ALLOWED).with_state(app.clone()))
    }
    async fn has(&self, method: &str, path: &str) -> bool {
        let path: Vec<&str> = path.split('/').map(|p| if p.starts_with('{') { "x" } else { p }).collect();
        let Ok(method) = Method::from_bytes(method.as_bytes()) else { return false };
        let Ok(r) = Request::builder().method(method).uri(path.join("/")).body(Body::empty()) else { return false };
        self.0.clone().oneshot(r).await.is_ok_and(|r| r.status() == StatusCode::IM_A_TEAPOT)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_document_is_ours_and_says_what_is_missing() {
        let (app, _d) = App::for_test();
        let d = build(&app).await;
        assert_eq!((d["info"]["title"].as_str(), d["info"]["version"].as_str()), (Some("purrclaws API"), Some(VERSION)));
        let op = |m: &str, p: &str| &d["paths"][p][m];
        // the body the recording left empty, and the answer to a wrong one
        assert_eq!(op("post", "/api/reset")["requestBody"]["content"]["application/json"]["schema"]["type"], "object");
        assert_eq!(op("post", "/api/reset")["responses"]["422"]["$ref"], "#/components/responses/Invalid");
        assert!(op("get", "/api/repos")["responses"].get("422").is_none(), "nothing to get wrong there");
        assert!(op("get", "/api/where")["responses"].get("501").is_none());
        // every sentence of ours stands on a route that is there
        for (key, words) in WORDS {
            let (m, p) = key.split_once(' ').unwrap();
            assert_eq!(op(&m.to_lowercase(), p)["description"], *words, "{key}");
        }
        // each reference leads somewhere
        let text = d.to_string();
        for name in text.split("\"$ref\":\"#/").skip(1).filter_map(|r| r.split('"').next()) {
            assert!(d.pointer(&format!("/{name}")).is_some(), "{name}");
        }
        assert!(!text.contains("~elyTyp"));
        for gone in ["Claude Code", "claude -p", "claude --", "Claude Agent", "anthropic.com"] {
            let at = text.find(gone).map(|i| text[..i].chars().rev().take(80).collect::<String>().chars().rev().collect::<String>());
            assert_eq!(at, None, "{gone}");
        }
        assert!(op("get", "/api/sessions/{id}/tail")["responses"].get("501").is_none());
        assert!(op("post", "/api/brain/build/stop")["responses"].get("501").is_none());
    }

    #[tokio::test]
    async fn a_missing_route_is_known_without_calling_any() {
        let (app, _d) = App::for_test();
        let p = Ported::new(&app);
        assert!(p.has("GET", "/api/config").await && p.has("PUT", "/api/config").await && p.has("GET", "/api/engines/{id}/models").await);
        assert!(!p.has("DELETE", "/api/config").await && !p.has("GET", "/api/nothing").await);
        assert!(!app.settings.data.join("config.json").exists());
    }

    #[test]
    fn the_page_shows_the_document() {
        assert!(PAGE.contains("<title>purrclaws API</title>") && PAGE.contains("&quot;url&quot;:&quot;/openapi/json&quot;"));
        assert!(PAGE.contains(SCALAR_HASH) && PAGE.contains("&quot;telemetry&quot;:false"));
    }
}
