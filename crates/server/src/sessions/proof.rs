//! What each turn really ran on, for the Proof page: one line per turn in `proof-log.jsonl`, written when it starts. Names
//! only, never a value: the engine, where its model calls go, the name of the key it had, the model that answered.
//!
//! `process`, `viaP` and `sdkStdio` belong to the Bun server, which started a program per turn; here an engine is a library
//! in this server (thClaws) or one host for all turns (omp), so there is no process of a turn to show.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt;
use serde_json::{Value, json};

use super::{home, timings};
use crate::App;
use crate::chat::turn::{self, TurnEvent, TurnRequest};
use crate::core::bus::BusEvent;
use crate::core::debug::now_ms;
use crate::core::env::{self, Auth};
use crate::core::files;
use crate::engines::{self, services};
use crate::http::Who;
use crate::workspaces::config;

/// Where a model's calls go: the address of its service, as far as the model's name says.
pub fn dest(app: &App, model: &str, engine: &str) -> String {
    if let Some(s) = services::whose(app, model).filter(|_| engines::is_built_in(engine)) {
        return format!("{} ({})", env::host_of(&s.base_url).unwrap_or_default(), s.name);
    }
    match model.split_once('/').map(|(p, _)| p) {
        Some("zai") => format!("{} (Z.ai)", env::glm_host_of(app, engine)),
        Some("fake") => "nowhere (a script for tests)".into(),
        Some(p) => format!("{p} (the engine's own provider)"),
        None => "the engine's own provider".into(),
    }
}

/// Which key a turn runs on, by name.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct KeyName {
    /// the server's own, the variable the engines know another one by, or the file of a model service
    name: Option<String>,
    /// a provider from Settings, and the name of its `pass` entry
    provider: Option<String>,
    key_ref: Option<String>,
}

impl KeyName {
    /// `own`: the turn brings a key of its own.
    pub fn of(app: &App, auth: &Auth, own: bool) -> Self {
        let provider = if let Auth::Provider(id) = auth { config::provider(app, id) } else { None };
        Self {
            name: if own { Some(env::GLM_KEY.into()) } else { app.glm_key().map(|_| "glm_key".into()) },
            key_ref: provider.as_ref().map(|p| p.key_ref.clone()),
            provider: provider.map(|p| p.id),
        }
    }
    /// The turn asks this service, with its key or with none.
    pub fn of_service(s: &purr_engine::Service) -> Self {
        Self { name: s.key.as_ref().and_then(|_| services::key_file_of(&s.base_url)), provider: Some(s.id.clone()), key_ref: None }
    }
}

pub struct Started<'a> {
    pub engine: &'a str,
    pub label: &'a str,
    /// the engine's name and version
    pub version: &'a str,
    pub model: &'a str,
    pub session: &'a str,
    pub cwd: &'a str,
    /// the folder it was asked for, when it is not where it ran
    pub asked: Option<&'a str>,
    pub trace: &'a str,
    pub key: &'a KeyName,
}

/// Write a turn's start row, and say so in the log and on the bus.
pub fn log(app: &App, s: &Started<'_>) {
    let of_a_service = s.key.provider.as_ref().is_some_and(|p| s.model.strip_prefix(p.as_str()).is_some_and(|m| m.starts_with('/')));
    let creds: Vec<&str> = s.key.name.as_deref().into_iter().filter(|_| of_a_service || s.model.starts_with("zai/")).collect();
    let mut row = json!({
        "at": now_ms(), "engine": s.engine, "engineName": s.label, "process": null, "viaP": false, "sdkStdio": null, "dest": dest(app, s.model, s.engine),
        "creds": creds, "model": s.model, "claudeCode": s.version, "provider": s.key.provider, "keyRef": s.key.key_ref, "session": s.session, "cwd": s.cwd,
    });
    if let Some(a) = s.asked {
        row["asked"] = json!(a);
    }
    row["trace"] = json!(s.trace);
    app.log.add("turn.proof", Some(s.session), row.clone());
    if files::append_line(&timings::log_file(app), &row).is_ok() {
        app.bus.emit(BusEvent::Proof { ids: vec![s.session.into()] });
    }
}

/// The newest turns first, each with its end folded in. Reads twice the lines, so a turn whose end is among them finds its
/// start. Blocking.
pub fn read(app: &App, limit: usize) -> Vec<Value> {
    let mut rows = timings::fold_ends(timings::tail(app, limit.saturating_mul(2)));
    let mut rows = rows.split_off(rows.len().saturating_sub(limit));
    rows.reverse();
    rows
}

/// The sessions started for a folder they did not run in (a subfolder's new session runs at its repository's root). A
/// session belongs to the folder its FIRST turn was asked for. Reads the whole log: blocking.
pub fn started_for(app: &App, dir: &str) -> Vec<String> {
    use std::io::{BufRead, BufReader};
    let Ok(f) = files::open(&timings::log_file(app)) else { return vec![] };
    if dir.is_empty() {
        return vec![];
    }
    let want = home::real(Path::new(dir));
    let mut first: indexmap::IndexMap<String, Option<String>> = Default::default();
    for l in BufReader::new(f).split(b'\n').map_while(Result::ok) {
        let Ok(r) = serde_json::from_slice::<Value>(&l) else { continue };
        if let Some(s) = r["session"].as_str().filter(|_| !timings::is_end(&r)) {
            first.entry(s.into()).or_insert_with(|| r["asked"].as_str().map(String::from));
        }
    }
    // a few folders, each resolved once
    let mut same: HashMap<String, bool> = HashMap::new();
    first
        .into_iter()
        .filter(|(_, a)| a.as_ref().is_some_and(|a| *same.entry(a.clone()).or_insert_with(|| home::real(Path::new(a)) == want)))
        .map(|(s, _)| s)
        .collect()
}

/// How long an engine has for its one word.
const PATIENCE: Duration = Duration::from_secs(90);

/// The check behind the Proof page's button: one tiny turn on every engine that is ready, and what answered. It costs one
/// short model call per engine. True: every ready engine answered, and there is one.
pub async fn run(app: &Arc<App>) -> (bool, String) {
    // an engine works in it
    let dir = app.settings.open("proof");
    if let Err(e) = tokio::fs::create_dir_all(&dir).await {
        return (false, format!("could not make {}: {e}", dir.display()));
    }
    let mut out = vec!["One tiny turn on every engine of this server: \"Reply with exactly: PONG\".".to_string()];
    let (mut asked, mut answered) = (0, 0);
    for e in app.engines.list() {
        let s = e.status().await;
        if !s.ready {
            out.push(format!("- {} ({}): skipped, not ready: {}", e.label(), e.id(), s.text));
            continue;
        }
        asked += 1;
        let t = std::time::Instant::now();
        let id = purr_engine::new_session_id();
        let order = TurnRequest {
            prompt: Some("Reply with exactly: PONG".into()),
            cwd: Some(dir.to_string_lossy().into_owned()),
            engine: Some(e.id().into()),
            turn_id: Some(id.clone()),
            permission_mode: Some("default".into()),
            origin: Some("agent".into()),
            via: Some("proof".into()),
            ..Default::default()
        };
        let one = one_turn(app, order);
        let patience = app.settings.limit(PATIENCE);
        match tokio::time::timeout(patience, one).await {
            Ok(Ok((said, model, session))) => {
                let ok = said.contains("PONG");
                answered += usize::from(ok);
                out.push(format!(
                    "{} {} ({}): {} · model {model} · {} · {:.1} s · session {}",
                    if ok { "✓" } else { "✗" },
                    e.label(),
                    s.text,
                    if said.is_empty() { "no words" } else { said.trim() },
                    dest(app, &model, e.id()),
                    t.elapsed().as_secs_f64(),
                    session.get(..8).unwrap_or(&session)
                ));
            }
            Ok(Err(why)) => out.push(format!("✗ {} ({}): {why}", e.label(), s.text)),
            Err(_) => {
                app.chat.stop(Some(&id), None);
                out.push(format!("✗ {} ({}): no answer in {} s, stopped", e.label(), s.text, patience.as_secs()));
            }
        }
    }
    out.push(format!("{answered} of {asked} answered. Each turn is a row in the proof log below."));
    (asked > 0 && answered == asked, out.join("\n"))
}

async fn one_turn(app: &Arc<App>, order: TurnRequest) -> Result<(String, String, String), String> {
    let mut s = turn::start(app, order, &Who::local()).await.map_err(|f| f.message)?;
    let (mut said, mut model, mut session, mut failed) = (String::new(), String::new(), String::new(), None);
    while let Some(e) = s.next().await {
        match e {
            TurnEvent::Init { session_id, model: m, .. } => (session, model) = (session_id, m),
            TurnEvent::Delta { text } if said.len() < 200 => said.push_str(&text),
            TurnEvent::Error { message } => failed = Some(message),
            _ => {}
        }
    }
    match failed {
        Some(f) => Err(f),
        None => Ok((said.chars().take(200).collect(), model, session)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_belongs_to_the_folder_its_first_turn_was_asked_for() {
        let (app, d) = App::for_test();
        let (docs, other) = (d.path().join("repo/docs"), d.path().join("repo/other"));
        std::fs::create_dir_all(&docs).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let row = |s: &str, asked: Option<&Path>| {
            log(
                &app,
                &Started {
                    engine: "fake",
                    label: "Fake",
                    version: "1",
                    model: "fake/echo",
                    session: s,
                    cwd: "/repo",
                    asked: asked.map(|a| a.to_str().unwrap()),
                    trace: "t",
                    key: &KeyName::default(),
                },
            );
        };
        row("A", Some(&docs));
        row("R", None);
        row("A", Some(&docs));
        row("R", Some(&docs));
        row("B", Some(&other));
        #[cfg(unix)]
        {
            let link = d.path().join("link");
            std::os::unix::fs::symlink(&docs, &link).unwrap();
            row("L", Some(&link));
            assert_eq!(started_for(&app, link.to_str().unwrap()), ["A", "L"]);
        }
        assert_eq!(started_for(&app, other.to_str().unwrap()), ["B"]);
        assert!(started_for(&app, d.path().join("repo").to_str().unwrap()).is_empty() && started_for(&app, "").is_empty());
        let p = read(&app, 2);
        assert_eq!(p.len(), 2);
        assert_eq!((p[1]["session"].as_str(), p[1]["process"].is_null()), (Some("B"), true));
    }

    #[test]
    fn the_key_is_named_never_shown() {
        let (app, _d) = App::for_test();
        std::fs::write(&app.settings.glm_key_file, "abcdef0123456789\n").unwrap();
        let s = Started {
            engine: "thclaws",
            label: "thClaws",
            version: "thClaws 0.162.0",
            model: "zai/glm-5.4",
            session: "s",
            cwd: "/x",
            asked: None,
            trace: "t",
            key: &KeyName::of(&app, &Auth::Server, false),
        };
        log(&app, &s);
        let text = std::fs::read_to_string(timings::log_file(&app)).unwrap();
        assert!(text.contains(r#""creds":["glm_key"]"#) && text.contains("api.z.ai (Z.ai)") && !text.contains("abcdef"));
    }

    #[test]
    fn only_thclaws_is_logged_as_asking_another_address() {
        let d = crate::tempdir::Dir::new();
        let zai_base_url = Some("https://proxy.example:8443/api/coding/paas/v4".into());
        let app = App::for_test_with(crate::settings::Settings { zai_base_url, ..crate::settings::Settings::for_test(d.path()) });
        let key = KeyName::of(&app, &Auth::Server, false);
        for engine in ["thclaws", "omp"] {
            let s = Started {
                engine,
                label: engine,
                version: "1",
                model: "zai/glm-5.4",
                session: engine,
                cwd: "/x",
                asked: None,
                trace: "t",
                key: &key,
            };
            log(&app, &s);
        }
        let text = std::fs::read_to_string(timings::log_file(&app)).unwrap();
        let went: Vec<String> = text.lines().map(|l| serde_json::from_str::<Value>(l).unwrap()["dest"].as_str().unwrap().into()).collect();
        // omp does not read ZAI_BASE_URL: it went to Z.ai, and the log must not say otherwise
        assert_eq!(went, ["proxy.example:8443 (Z.ai)", "api.z.ai (Z.ai)"]);
    }

    /// An engine that never says its word is stopped after [`PATIENCE`], stretched by `Settings::limit` (8 times here).
    #[tokio::test(start_paused = true)]
    async fn an_engine_that_never_answers_is_stopped() {
        let (app, _d) = App::for_test();
        app.engines.add(Arc::new(crate::engines::mute::Mute::new("mute")));
        let waited = tokio::time::timeout(Duration::from_secs(3600), run(&app)).await;
        let (all_answered, report) = waited.expect("it waits for ever");
        assert!(!all_answered && report.contains("✗ Mute (here): no answer in 720 s, stopped"), "{report}");
    }
}
