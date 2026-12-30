//! The plugin host, with real plugins: small ones made here on the repo's own plugins/sdk.ts, run by bun. Ported from
//! test/server/host/plugin-manager.test.ts.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use crate::common::{REMOTE, Server, error};
use purrclaws::App;
use purrclaws::host::manager::{self, View};
use purrclaws::http::Who;
use purrclaws::tempdir;
use purrclaws::testing;
use purrclaws::workspaces::config;
use reqwest::Method;
use serde_json::{Value, json};

fn repo(p: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(p).canonicalize().unwrap()
}

/// A plugin in a folder of plugins: its plugin.json and what `definePlugin` gets.
fn plugin(root: &Path, dir: &str, manifest: Value, program: &str) {
    let d = root.join(dir);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("plugin.json"), manifest.to_string()).unwrap();
    let sdk = json!(repo("plugins/sdk.ts"));
    std::fs::write(d.join("index.ts"), format!("import {{ definePlugin }} from {sdk};\ndefinePlugin({program});\n")).unwrap();
}

const FAKE: &str = r#"{
  start(ctx) {
    const k = ctx.secret("key");
    ctx.status({ state: "on", summary: "hello " + (ctx.settings.name ?? "nobody"), facts: [{ label: "key", value: k ? k.length + " chars" : "none" }, { label: "machine", value: ctx.machine }] });
    console.log("a plain line");
    console.error("\x1b[31mred\x1b[0m " + (k ?? ""));
  },
  actions: {
    echo: () => "echo from " + process.pid,
    crash: () => { setTimeout(() => process.exit(3), 20); return "bye"; },
    sleep: () => { console.log("asleep"); return new Promise(() => {}); },
    tell: (ctx) => "x".repeat(495) + ctx.secret("key"),
  },
}"#;

fn library(app: &App) {
    let lib = &app.settings.plugin_dirs[0];
    let fields = json!([{ "key": "name", "label": "Name" }, { "key": "key", "label": "Key", "type": "pass" }]);
    let actions = json!([{ "id": "echo", "label": "Echo" }, { "id": "crash", "label": "Crash" }, { "id": "sleep", "label": "Sleep" }, { "id": "tell", "label": "Tell" }]);
    plugin(lib, "fake", json!({ "id": "fake", "name": "Fake", "entry": "index.ts", "fields": fields, "actions": actions }), FAKE);
    plugin(
        lib,
        "signer",
        json!({ "id": "signer", "name": "Signer", "provides": ["signin", "nonsense"], "roles": ["admin", "user", "root"] }),
        r#"{ start(ctx) { ctx.status({ state: "on", summary: "ready" }); }, calls: { whoami: (params, who) => ({ params, who }), boom: () => { throw new Error("the provider said no"); }, never: () => new Promise(() => {}) } }"#,
    );
    let tailnet = json!({ "id": "tailnetish", "name": "Tailnetish", "provides": ["signin"], "defaultOn": true, "signin": { "kind": "proxy", "label": "Tailnet login", "provider": "tailnet" } });
    plugin(lib, "tailnetish", tailnet, r#"{ start(ctx) { ctx.status({ state: "on", summary: "proxy" }); } }"#);
    // a second plugin for the same proxy provider: never a plugin
    plugin(
        lib,
        "tailnetish2",
        json!({ "id": "tailnetish2", "provides": ["signin"], "signin": { "kind": "proxy", "provider": "tailnet" } }),
        "{}",
    );
    // not plugins: a folder without plugin.json, a broken one, one whose id breaks the rules, one with no program
    std::fs::create_dir_all(lib.join("notes")).unwrap();
    plugin(lib, "bad", json!({ "id": "Bad Id!" }), "{}");
    std::fs::create_dir_all(lib.join("empty")).unwrap();
    std::fs::write(lib.join("empty/plugin.json"), r#"{ "id": "empty" }"#).unwrap();
    std::fs::create_dir_all(lib.join("broken")).unwrap();
    std::fs::write(lib.join("broken/plugin.json"), "{ not json").unwrap();
    // thClaws is built in: a plugin of that name is not there, the shipped one silently, somebody's own with a word
    let engine = json!({ "id": "thclaws", "provides": ["engine"], "defaultOn": true, "engine": { "acp": "acp.ts" } });
    plugin(lib, "thclaws", engine.clone(), "{}");
    plugin(&app.settings.plugin_dirs[1], "thclaws", engine, "{}");
}

/// A stand-in for `pass` where only test/key exists, in front of the PATH.
fn with_pass(app: &App, dir: &Path) {
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let script = "#!/bin/sh\n[ \"$2\" = \"test/key\" ] && echo \"s3cret-value\" && exit 0\necho \"not in the store\" >&2\nexit 1\n";
    purrclaws::testing::program(&bin.join("pass"), script);
    app.env.set("PATH", &format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()));
}

fn app() -> (Arc<App>, tempdir::Dir) {
    let (app, d) = App::for_test();
    library(&app);
    with_pass(&app, d.path());
    (app, d)
}

async fn one(app: &Arc<App>, id: &str) -> View {
    manager::views(app).await.into_iter().find(|v| v.manifest.id == id).unwrap()
}
async fn until(app: &Arc<App>, id: &str, ok: impl Fn(&View) -> bool) -> View {
    testing::until(id, async || Some(one(app, id).await).filter(&ok)).await
}
async fn say(app: &Arc<App>, action: &str) -> Result<String, String> {
    manager::action(app, "fake", action).await.map(|s| s.message).map_err(|e| format!("{} {}", e.status.as_u16(), e.message))
}
async fn set(app: &Arc<App>, id: &str, body: Value) -> Result<View, (u16, String)> {
    manager::set(app, id, &body).await.map_err(|e| (e.status.as_u16(), e.message))
}

#[tokio::test]
async fn it_finds_plugin_folders_and_skips_what_is_not_one() {
    let (app, _d) = app();
    let all = manager::views(&app).await;
    assert_eq!(all.iter().map(|v| v.manifest.id.as_str()).collect::<Vec<_>>(), ["fake", "signer", "tailnetish"]);
    let v = serde_json::to_value(&all[0]).unwrap();
    assert_eq!(
        (&v["name"], &v["from"], &v["on"], &v["status"]),
        (&json!("Fake"), &json!("library"), &json!(false), &json!({ "state": "off" }))
    );
    assert_eq!((&v["since"], &v["log"], &v["provides"], v.get("entry")), (&json!(null), &json!([]), &json!(["service"]), None));
    // a config.json that has the old thClaws plugin switched on brings no "missing" row; another one does
    config::set_plugin(&app, "thclaws", config::PluginConfig { on: Some(true), settings: None }).unwrap();
    config::set_plugin(&app, "gone", config::PluginConfig { on: Some(true), settings: None }).unwrap();
    let all = manager::views(&app).await;
    assert_eq!((all.len(), all[3].manifest.id.as_str(), all[3].from), (4, "gone", "missing"));
    assert!(all[3].status.error.as_deref().unwrap().starts_with("no plugin \"gone\" in /"));
    let off = set(&app, "gone", json!({ "on": false })).await.unwrap();
    assert_eq!((off.on, off.from), (false, "missing"));
    assert_eq!(set(&app, "nope", json!({ "on": true })).await.unwrap_err(), (404, "no plugin \"nope\"".into()));
}

#[tokio::test]
async fn on_new_settings_a_crash_and_off() {
    let (app, d) = app();
    set(&app, "fake", json!({ "on": true, "settings": { "name": "Nat", "key": "test/key" } })).await.unwrap();
    let v = until(&app, "fake", |v| v.status.state == "on" && v.log.len() == 2).await;
    assert_eq!(v.status.summary.as_deref(), Some("hello Nat"));
    let facts: Vec<_> = v.status.facts.unwrap().into_iter().map(|f| f.value).collect();
    assert_eq!(facts, ["12 chars", "testbox"]);
    assert!(v.log.contains(&"a plain line".into()) && v.log.contains(&"red <key>".into()), "{:?}", v.log);
    assert!(v.since.is_some());
    // config.json has the entry's name, never the secret
    let saved = std::fs::read_to_string(d.path().join("data/config.json")).unwrap();
    assert!(saved.contains("test/key") && !saved.contains("s3cret-value"));

    let before = say(&app, "echo").await.unwrap();
    assert!(before.starts_with("echo from "));
    assert_eq!(say(&app, "tell").await.unwrap(), format!("{}<key>", "x".repeat(495)), "no part of the secret in an answer");
    assert_eq!(say(&app, "nope").await.unwrap_err(), "404 Fake has no action \"nope\"");
    // the same settings again: the same process. Others: a new one
    set(&app, "fake", json!({ "settings": { "key": "test/key", "name": " Nat " } })).await.unwrap();
    assert_eq!(say(&app, "echo").await.unwrap(), before);
    set(&app, "fake", json!({ "settings": { "name": "Mew", "key": "" } })).await.unwrap();
    until(&app, "fake", |v| v.status.summary.as_deref() == Some("hello Mew")).await;
    assert_ne!(say(&app, "echo").await.unwrap(), before);

    // a button that waits gets its answer when the plugin ends
    let (a, waiting) = (
        app.clone(),
        tokio::spawn({
            let app = app.clone();
            async move { say(&app, "sleep").await }
        }),
    );
    until(&app, "fake", |v| v.log.contains(&"asleep".into())).await;
    assert_eq!(say(&a, "crash").await.unwrap(), "bye");
    let v = until(&app, "fake", |v| v.status.state == "error").await;
    assert!(v.status.error.as_deref().unwrap().starts_with("stopped (exit 3): "), "{:?}", v.status);
    assert_eq!((v.status.actions, v.since), (Some(vec![]), None));
    assert_eq!(waiting.await.unwrap().unwrap(), "the plugin stopped");
    set(&app, "fake", json!({ "on": false })).await.unwrap();
    assert_eq!(one(&app, "fake").await.status.state, "off");
    assert_eq!(say(&app, "echo").await.unwrap_err(), "409 Fake is off");
}

#[tokio::test]
async fn settings_are_checked_against_plugin_json() {
    let (app, _d) = app();
    let no = |s: Value| {
        let app = app.clone();
        async move { set(&app, "fake", s).await.unwrap_err() }
    };
    assert_eq!(no(json!({ "settings": { "colour": "red" } })).await, (400, "Fake has no setting \"colour\"".into()));
    let (status, why) = no(json!({ "settings": { "key": "eyJ abc def" } })).await;
    assert_eq!((status, why.starts_with("Key is the NAME of a pass entry")), (400, true));
    set(&app, "fake", json!({ "on": true, "settings": { "key": "test/missing" } })).await.unwrap();
    assert_eq!(one(&app, "fake").await.status.error.as_deref(), Some("Key: could not read \"test/missing\" from pass"));
    set(&app, "fake", json!({ "on": false })).await.unwrap();
    assert_eq!(one(&app, "fake").await.status.state, "off");
}

#[tokio::test]
async fn without_bun_it_says_so() {
    let (app, d) = app();
    app.env.set("PATH", &d.path().join("bin").display().to_string());
    set(&app, "fake", json!({ "on": true })).await.unwrap();
    let why = one(&app, "fake").await.status.error.unwrap();
    assert!(why.starts_with("bun is not on the PATH") && why.contains("curl -fsSL https://bun.sh/install"), "{why}");
}

#[tokio::test]
async fn a_server_that_stops_does_not_wait_for_a_passphrase() {
    let (app, d) = app();
    // a `pass` that waits for somebody to type
    let asked = d.path().join("asked");
    testing::program(&d.path().join("bin/pass"), &format!("#!/bin/sh\ntouch {}\nexec sleep 600\n", asked.display()));
    let on = {
        let app = app.clone();
        tokio::spawn(async move { set(&app, "fake", json!({ "on": true, "settings": { "key": "test/key" } })).await })
    };
    testing::until_so("pass is asked", || asked.exists()).await;
    // the wait for `pass` itself is 30 s
    tokio::time::timeout(Duration::from_secs(20), manager::stop_all(&app)).await.expect("it stops at once");
    on.await.unwrap().unwrap();
    manager::apply(&app).await;
    assert_eq!(one(&app, "tailnetish").await.since, None, "nothing starts any more");
}

#[tokio::test]
async fn many_switches_at_once_end_with_one_process() {
    let (app, d) = app();
    let all = (0..12).map(|n| {
        let app = app.clone();
        tokio::spawn(async move { set(&app, "fake", json!({ "on": true, "settings": { "name": format!("n{n}") } })).await })
    });
    for r in futures::future::join_all(all).await {
        r.unwrap().unwrap();
    }
    let v = until(&app, "fake", |v| v.status.state == "on").await;
    assert_eq!(v.status.summary.unwrap(), format!("hello {}", v.settings["name"]), "it runs with what was saved last");
    let entry = d.path().join("root/plugins/fake/index.ts").display().to_string();
    let running = || {
        let ps = std::process::Command::new("ps").args(["-eo", "args"]).output().unwrap();
        String::from_utf8_lossy(&ps.stdout).lines().filter(|l| l.contains(&entry)).count()
    };
    // the ones before it may still be on their way out
    testing::until_so("one process is left", || running() <= 1).await;
    assert_eq!(running(), 1);
    manager::stop_all(&app).await;
}

#[tokio::test]
async fn one_that_ran_a_while_starts_again_one_that_dies_at_once_does_not() {
    let (app, _d) = app();
    app.plugins.set_pace(Duration::from_millis(200), Duration::from_millis(50));
    set(&app, "fake", json!({ "on": true })).await.unwrap();
    until(&app, "fake", |v| v.status.state == "on").await;
    let before = say(&app, "echo").await.unwrap();
    tokio::time::sleep(Duration::from_millis(250)).await;
    let restarts = || app.log.since(0, None).iter().filter(|e| e.kind == "plugin.restart").count();
    say(&app, "crash").await.unwrap();
    // its error shows for a twentieth of a second only, too short to be sure to see it
    testing::until_so("it is started again", || restarts() == 1).await;
    until(&app, "fake", |v| v.status.state == "on").await;
    assert_ne!(say(&app, "echo").await.unwrap(), before);

    app.plugins.set_pace(Duration::from_secs(60), Duration::from_millis(50));
    say(&app, "crash").await.unwrap();
    until(&app, "fake", |v| v.status.state == "error").await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!((one(&app, "fake").await.status.state.as_str(), restarts()), ("error", 1));
}

#[tokio::test]
async fn a_proxy_sign_in_that_ships_on_switches_its_provider() {
    let (app, _d) = app();
    manager::apply(&app).await;
    let v = until(&app, "tailnetish", |v| v.status.state == "on").await;
    assert!(v.on);
    assert_eq!(app.plugins.proxy_providers(), ["tailnet"]);
    assert!(app.plugins.signin_buttons().is_empty(), "a proxy has no button");
    // saving without a switch leaves it unsaid: on by default, not by a saved true
    set(&app, "tailnetish", json!({ "settings": {} })).await.unwrap();
    set(&app, "tailnetish", json!({})).await.unwrap();
    assert_eq!(config::read(&app).plugins.unwrap()["tailnetish"].on, None);
    assert!(one(&app, "tailnetish").await.on);
    let v = set(&app, "tailnetish", json!({ "on": false })).await.unwrap();
    assert_eq!((v.on, v.status.state.as_str()), (false, "off"));
    assert!(app.plugins.proxy_providers().is_empty());
    // the same manifest in the data folder never starts itself
    let mut found = manager::discover(&app).into_iter().find(|f| f.manifest.id == "tailnetish").unwrap();
    assert!(manager::is_on(&found, None));
    found.library = false;
    assert!(!manager::is_on(&found, None));
}

#[tokio::test]
async fn a_call_carries_the_person_and_never_their_record() {
    let (app, _d) = app();
    let call = |method: &'static str, who: Option<Who>, ms: u64| {
        let app = app.clone();
        async move {
            let r = manager::call(&app, "signer", method, json!({ "x": 1 }), who.as_ref(), Duration::from_millis(ms)).await;
            r.map_err(|e| (e.status.as_u16(), e.message))
        }
    };
    assert_eq!(call("whoami", None, 30_000).await.unwrap_err(), (409, "Signer is off".into()));
    set(&app, "signer", json!({ "on": true })).await.unwrap();
    until(&app, "signer", |v| v.status.state == "on").await;
    let b = app.plugins.signin_buttons();
    assert_eq!(serde_json::to_value(&b).unwrap(), json!([{ "id": "signer", "label": "Sign in with Signer", "provider": "signer" }]));
    let who = json!({ "id": "local", "login": "local", "name": "This computer", "role": "admin", "how": "local" });
    assert_eq!(call("whoami", Some(Who::local()), 30_000).await.unwrap(), json!({ "params": { "x": 1 }, "who": who }));
    assert_eq!(call("whoami", None, 30_000).await.unwrap()["who"], json!(null));
    assert_eq!(call("nope", None, 30_000).await.unwrap_err(), (502, "this plugin has no method \"nope\"".into()));
    assert_eq!(call("boom", None, 30_000).await.unwrap_err(), (502, "the provider said no".into()));
    assert_eq!(call("never", None, 1000).await.unwrap_err(), (504, "Signer did not answer in 1 s".into()));
    assert!(manager::signin_plugin(&app, "signer").await.is_some() && manager::signin_plugin(&app, "tailnetish").await.is_none());
    manager::stop_all(&app).await;
    assert!(app.plugins.signin_buttons().is_empty());
}

#[tokio::test]
async fn the_routes() {
    let s = Server::start().await;
    library(&s.app);
    let v: Value = s.get("/api/plugin-library").await.json().await.unwrap();
    assert_eq!(
        (v["machine"].as_str(), v["plugins"].as_array().unwrap().len(), v["dirs"].as_array().unwrap().len()),
        (Some("testbox"), 3, 2)
    );
    let put = async |id: &str, body: &str| s.ask(Method::PUT, &format!("/api/plugin-library/{id}"), &[], Some(body)).await;
    let r: Value = put("fake", r#"{"on":true}"#).await.json().await.unwrap();
    assert_eq!((r["on"].as_bool(), r["id"].as_str()), (Some(true), Some("fake")));
    assert_eq!(error(put("Fake", "{}").await).await, (404, "not found".into()));
    assert_eq!(error(put("nope", "{}").await).await, (404, "no plugin \"nope\"".into()));
    assert_eq!(put("fake", r#"{"on":"yes"}"#).await.status(), 422);
    until(&s.app, "fake", |v| v.status.state == "on").await;
    let r: Value = s.ask(Method::POST, "/api/plugin-library/fake/action/echo", &[], None).await.json().await.unwrap();
    assert_eq!(r["ok"], true);
    assert_eq!(s.ask(Method::POST, "/api/plugin-library/fake/action/echo", &[REMOTE], None).await.status(), 401);
    assert_eq!(s.ask(Method::POST, "/api/plugin-library/fake/action/x_y", &[], None).await.status(), 404);
    manager::stop_all(&s.app).await;
}

#[tokio::test]
async fn maw_plugins_only_the_allowed_ones() {
    let s = Server::start().await;
    let call = async |name: &str, body: &str| {
        let r = s.ask(Method::POST, &format!("/api/plugins/{name}"), &[], Some(body)).await;
        (r.status().as_u16(), r.json::<Value>().await.unwrap())
    };
    assert_eq!(s.get("/api/plugins").await.json::<Value>().await.unwrap(), json!([]), "no maw: none");
    assert_eq!(
        call("demo", "{}").await,
        (403, json!({ "ok": false, "code": 403, "output": "", "error": "plugin \"demo\" is not allowed (PURRBOT_PLUGINS)" }))
    );

    s.app.env.set("PURRBOT_PLUGINS", "demo, gone");
    let dir = s.app.settings.home.join(".maw/plugins/demo");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("plugin.json"),
        r#"{ "name": "demo", "version": "1.2.0", "entry": "./index.ts", "cli": { "help": "maw demo" } }"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("index.ts"),
        r#"export default async ({ source, args, writer }) => { writer("hi", source, args); return args[0] === "fail" ? { ok: false, error: "no", exitCode: 7 } : { ok: true, output: "done" }; };"#,
    )
    .unwrap();
    let list: Value = s.get("/api/plugins").await.json().await.unwrap();
    assert_eq!(
        list[0],
        json!({ "name": "demo", "dir": dir, "entry": dir.join("index.ts"), "version": "1.2.0", "help": "maw demo", "from": "maw" })
    );
    assert_eq!(list[1], json!({ "name": "gone", "missing": true }));
    let (status, r) = call("demo", r#"{"args":["--version",5]}"#).await;
    assert_eq!(
        (status, r["ok"].as_bool(), r["output"].as_str()),
        (200, Some(true), Some("hi cli [ \"--version\", \"5\" ]\ndone\n")),
        "{r}"
    );
    let (_, r) = call("demo", r#"{"args":["fail"]}"#).await;
    assert_eq!((r["ok"].as_bool(), r["code"].as_i64(), r["error"].as_str()), (Some(false), Some(7), Some("no\n")));
    assert_eq!(call("gone", "").await.0, 404);
}

#[tokio::test(flavor = "multi_thread")]
async fn behind_the_fence_a_plugin_reads_the_states_and_no_more() {
    let s = Server::start_with(|s| s.fenced = true).await;
    let sdk = json!(repo("plugins/sdk.ts"));
    // this server's port is not in its settings here, so the plugin is told where it is
    let program = format!(
        r#"{{ async start(ctx) {{
            const {{ contextFromEnv }} = await import({sdk});
            const c = contextFromEnv({{ ...process.env, PURRBOT_URL: ctx.settings.at }});
            const states = await c.api("/api/session-states");
            const no = await c.api("/api/config").catch((e) => e.message);
            const bare = (await fetch(ctx.settings.at + "/api/session-states")).status;
            ctx.status({{ state: "on", summary: JSON.stringify([states, no, bare]) }});
        }} }}"#
    );
    let fields = json!([{ "key": "at", "label": "At" }]);
    plugin(
        &s.app.settings.plugin_dirs[0],
        "asker",
        json!({ "id": "asker", "name": "Asker", "entry": "index.ts", "fields": fields }),
        &program,
    );
    let config = json!({ "plugins": { "asker": { "on": true, "settings": { "at": s.base } } } });
    std::fs::create_dir_all(&s.app.settings.data).unwrap();
    std::fs::write(s.app.settings.data.join("config.json"), config.to_string()).unwrap();
    manager::apply(&s.app).await;
    let said = until(&s.app, "asker", |v| v.status.state != "starting").await.status;
    assert_eq!(said.summary.as_deref(), Some(r#"[[],"a plugin may only ask for the state of the sessions",401]"#), "{said:?}");
    manager::stop_all(&s.app).await;
}
