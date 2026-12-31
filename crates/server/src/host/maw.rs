//! maw plugins as this server's API (GET and POST /api/plugins): the plugin stays a plugin, and is called with the same
//! `handler({ source, args, writer })` that `maw <name> …` calls. Only the ones named in `PURRBOT_PLUGINS` (a comma list)
//! can be called: a plugin can run anything. Without maw, or without that list, there are none.
//!
//! Where one is found, first match wins: `node_modules/maw-<name>`, `node_modules/<name>`,
//! `node_modules/maw-<name>-plugin`, then `~/.maw/plugins/<name>`, where `maw plugin install` puts it. They are TypeScript,
//! so each call starts `bun` once: 60 seconds, its output captured.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncReadExt};

use super::manager::NO_BUN;
use super::manifest::text;
use super::program::code_of;
use crate::App;
use crate::core::env::{clean, which};

const PATIENCE: Duration = Duration::from_secs(60);
/// What is kept of its output, and of its errors.
const KEPT: usize = 8 * 1024 * 1024;
/// What bun runs: the plugin in a process of its own, so one that calls `process.exit` takes nothing with it.
const HOST: &str = include_str!("maw-host.ts");

/// One row of GET /api/plugins.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Info {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dir: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entry: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub help: Option<String>,
    /// package | maw
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub missing: Option<bool>,
}

/// What a call gave back. `code` is the exit code; 403 not allowed, 404 not found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Ran {
    pub ok: bool,
    pub code: i32,
    pub output: String,
    pub error: String,
}
impl Ran {
    fn no(code: i32, error: String) -> Self {
        Self { ok: false, code, output: String::new(), error }
    }
}

/// The plugins that may be called: `PURRBOT_PLUGINS`.
pub fn allowed(app: &App) -> Vec<String> {
    let list = app.env.var("PURRBOT_PLUGINS").unwrap_or_default();
    list.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()
}

fn find(root: &Path, home: &Path, name: &str) -> Option<Info> {
    let packages = root.join("node_modules");
    let places = [
        (packages.join(format!("maw-{name}")), "package"),
        (packages.join(name), "package"),
        (packages.join(format!("maw-{name}-plugin")), "package"),
        (home.join(".maw/plugins").join(name), "maw"),
    ];
    places.into_iter().find_map(|(dir, from)| {
        let m: Value = serde_json::from_slice(&std::fs::read(dir.join("plugin.json")).ok()?).ok()?;
        let entry = Path::new(m["entry"].as_str()?);
        let s = |v: &Value| text(v, 4000);
        Some(Info {
            name: name.into(),
            entry: Some(dir.join(entry.strip_prefix("./").unwrap_or(entry))),
            version: s(&m["version"]),
            description: s(&m["description"]),
            help: s(&m["cli"]["help"]),
            from: Some(from),
            missing: None,
            dir: Some(dir),
        })
    })
}

/// Every one of these names: found, or marked missing. Reads the disk, so not on the async threads.
async fn look(app: &App, names: Vec<String>) -> Vec<Info> {
    let (root, home) = (app.settings.root.clone(), app.settings.home.clone());
    let gone = |name: String| Info { name, missing: Some(true), ..Default::default() };
    let all = move || names.into_iter().map(|n| find(&root, &home, &n).unwrap_or_else(|| gone(n))).collect();
    tokio::task::spawn_blocking(all).await.unwrap_or_default()
}

pub async fn list(app: &App) -> Vec<Info> {
    look(app, allowed(app)).await
}

/// The first [`KEPT`] bytes a program says; the rest is read and thrown away.
async fn first(from: Option<impl AsyncRead + Unpin>, kept: &mut Vec<u8>) {
    let Some(mut from) = from else { return };
    let mut b = vec![0; 16 * 1024];
    while let Ok(n @ 1..) = from.read(&mut b).await {
        kept.extend_from_slice(&b[..n.min(KEPT - kept.len())]);
    }
}

/// Run what `maw <name> <args…>` runs.
pub async fn call(app: &App, name: &str, args: &[String]) -> Ran {
    if !allowed(app).iter().any(|a| a == name) {
        return Ran::no(403, format!("plugin \"{name}\" is not allowed (PURRBOT_PLUGINS)"));
    }
    let Some((dir, entry)) = look(app, vec![name.into()]).await.pop().and_then(|p| Some((p.dir?, p.entry?))) else {
        return Ran::no(404, format!("plugin \"{name}\" not found in node_modules or ~/.maw/plugins"));
    };
    let env = clean(app);
    let Some(bun) = which("bun", &env) else { return Ran::no(127, NO_BUN.into()) };
    let mut c = tokio::process::Command::new(bun);
    c.args(["-e", HOST, "--"]).arg(entry).args(args).current_dir(dir).env_clear().envs(&env);
    c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).process_group(0).kill_on_drop(true);
    let mut child = match c.spawn() {
        Ok(p) => p,
        Err(e) => return Ran::no(126, format!("could not start bun: {e}")),
    };
    let _watched = purr_guard::watch(child.id());
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
    let (mut output, mut error) = (Vec::new(), Vec::new());
    let all = async { tokio::join!(child.wait(), first(stdout, &mut output), first(stderr, &mut error)).0 };
    let patience = app.settings.limit(PATIENCE);
    let end = tokio::time::timeout(patience, all).await;
    let said = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    let (output, mut error) = (said(&output), said(&error));
    let code = match end {
        Ok(status) => status.map_or(-1, code_of),
        // what it said until then is still worth reading
        Err(_) => {
            error.push_str(&format!("plugin \"{name}\" did not end in {} s: stopped\n", patience.as_secs()));
            124
        }
    };
    Ran { ok: code == 0, code, output, error }
}

/// Any JSON value as a command line argument, as JavaScript's `String(x)` writes it.
pub fn argument(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(|x| if x.is_null() { String::new() } else { argument(x) }).collect::<Vec<_>>().join(","),
        Value::Object(_) => "[object Object]".into(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn arguments_like_javascript_writes_them() {
        let all = [json!("a b"), json!(5), json!(1.5), json!(true), json!(null), json!([1, null, "x"]), json!({ "a": 1 })];
        assert_eq!(all.iter().map(argument).collect::<Vec<_>>(), ["a b", "5", "1.5", "true", "null", "1,,x", "[object Object]"]);
    }

    /// A plugin that never ends is stopped after [`PATIENCE`], stretched by `Settings::limit` (8 times here). It starts
    /// `bun` (the plugin tests in `tests/all` do too); the minutes pass on tokio's paused clock.
    #[tokio::test(start_paused = true)]
    async fn a_plugin_that_never_ends_is_stopped() {
        let (app, _d) = App::for_test();
        app.env.set("PURRBOT_PLUGINS", "stuck");
        let dir = app.settings.home.join(".maw/plugins/stuck");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("plugin.json"), r#"{ "entry": "./index.ts" }"#).unwrap();
        std::fs::write(dir.join("index.ts"), "export default () => new Promise(() => setInterval(() => {}, 1000));").unwrap();
        let ran = tokio::time::timeout(Duration::from_secs(3600), call(&app, "stuck", &[])).await.expect("it waits for ever");
        assert_eq!((ran.code, ran.error.as_str()), (124, "plugin \"stuck\" did not end in 480 s: stopped\n"), "{ran:?}");
    }
}
