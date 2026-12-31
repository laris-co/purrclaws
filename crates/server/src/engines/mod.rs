//! The engines a turn can run on: thClaws (first), omp, engine plugins, and the scripted one for tests.

pub mod acp;
pub mod omp;
pub mod services;
pub mod thclaws;
pub mod tickets;

use std::sync::{Arc, RwLock};
use std::time::Duration;

use purr_engine::{Engine, Key, Model, Status};
use serde::Serialize;
use serde_json::json;

use crate::core::env::Auth;
use crate::host::manager;
use crate::http::Fail;
use crate::workspaces::config;
use crate::{App, Settings};

/// The engine of a turn that names none, unless Settings or `PURRBOT_ENGINE` say otherwise.
pub const FIRST: &str = "thclaws";

/// Names no plugin may take: the engines inside this server, the scripted one, and the Bun server's three on Claude Code
/// (a folder's settings may still hold them).
pub fn is_built_in(id: &str) -> bool {
    ["thclaws", "omp", "fake", "cli", "pool", "oneshot"].contains(&id)
}

/// The engines this server has, in the order of the pickers.
#[derive(Default)]
pub struct Engines {
    all: RwLock<Vec<Arc<dyn Engine>>>,
}

impl Engines {
    pub fn add(&self, e: Arc<dyn Engine>) {
        let mut a = self.all.write().unwrap_or_else(|p| p.into_inner());
        a.retain(|x| x.id() != e.id());
        a.push(e);
    }
    /// An engine plugin was switched off.
    pub fn remove(&self, id: &str) {
        self.all.write().unwrap_or_else(|p| p.into_inner()).retain(|x| x.id() != id);
    }
    pub fn list(&self) -> Vec<Arc<dyn Engine>> {
        self.all.read().unwrap_or_else(|p| p.into_inner()).clone()
    }
    pub fn get(&self, id: &str) -> Option<Arc<dyn Engine>> {
        self.list().into_iter().find(|e| e.id() == id)
    }
}

/// Put this server's engines in the list, in the order of the pickers.
pub fn install(app: &Arc<App>) {
    if app.settings.real_engines {
        thclaws::install(app);
        omp::install(app);
    }
    if app.settings.fake_engine {
        app.engines.add(Arc::new(purr_engine::fake::FakeEngine::default()));
    }
}

/// How the GLM key gets here, for a server that has none or a wrong one. In a container only the computer around it can
/// change the file, and `compose.yaml` says where it is there.
pub fn key_hint(s: &Settings) -> String {
    match &s.glm_key_on_host {
        None if s.key_on_stdin() => "nothing came on standard input: start the server with the key there".into(),
        Some(there) => format!(
            "put the Z.ai (GLM) key in its file. On the computer that runs purrclaws, in its folder:\n\n    (umask 077; cat > {there})    # paste the key, press Enter, then Ctrl-D\n    docker compose restart"
        ),
        None => format!(
            "put the Z.ai (GLM) key in its file, and the next message works:\n\n    (umask 077; cat > '{}')    # paste the key, press Enter, then Ctrl-D",
            s.glm_key_file.display()
        ),
    }
}

/// Why a turn failed, in the engine's words, and with them what to do when Z.ai refused this server's key.
pub fn with_key_hint(s: &Settings, why: String) -> String {
    let refused = why.contains("refused the key") || why.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| w == "401");
    if refused { format!("{why}\n\nTo mend it, {}", key_hint(s)) } else { why }
}

/// One row of GET /api/engines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineView {
    pub id: String,
    pub label: String,
    /// builtin | plugin
    pub kind: &'static str,
    pub ready: bool,
    pub own_model: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<bool>,
}

/// The engine of a turn that names none: Settings' choice, else `PURRBOT_ENGINE`, else thClaws.
pub fn default_id(app: &App) -> String {
    config::read(app)
        .engine
        .or_else(|| std::env::var("PURRBOT_ENGINE").ok().filter(|e| config::is_engine_name(e)))
        .unwrap_or_else(|| FIRST.into())
}

/// Is this engine of ours switched off? Its chats stay readable, and a turn that runs goes on to its end.
pub fn is_off(app: &App, id: &str) -> bool {
    config::read(app).engines_off.iter().any(|e| e == id)
}
fn off(label: &str) -> Fail {
    Fail::conflict(format!("engine {label} is off: turn it on in Settings → Engines, or pick another engine"))
}

/// Switch an engine on or off, one of ours or a plugin's.
pub async fn switch(app: &Arc<App>, id: &str, on: bool) -> Result<EngineView, Fail> {
    let ours = app.engines.get(id).filter(|_| is_built_in(id));
    if !on && default_id(app) == id {
        let label = app.engines.get(id).map_or_else(|| id.to_string(), |e| e.label().to_string());
        return Err(Fail::conflict(format!("{label} is the default engine: pick another default first, then turn it off")));
    }
    if ours.is_some() {
        let (app, id) = (app.clone(), id.to_string());
        let write = move || config::set_engine(&app, &id, on).map(|_| ());
        tokio::task::spawn_blocking(write).await.unwrap_or_else(|e| Err(anyhow::Error::from(e).into()))?;
    } else if manager::engine_library(app).await.iter().any(|(p, _)| p.manifest.id == id) {
        manager::set(app, id, &json!({ "on": on })).await?;
    } else {
        return Err(Fail::not_found(format!("no engine \"{id}\"")));
    }
    app.log.add("engine.switch", None, json!({ "engine": id, "on": on }));
    app.bus.emit(crate::core::bus::BusEvent::Plugins);
    views(app).await.into_iter().find(|v| v.id == id).ok_or_else(|| Fail::not_found(format!("no engine \"{id}\"")))
}

pub async fn views(app: &App) -> Vec<EngineView> {
    let first = default_id(app);
    let off = config::read(app).engines_off;
    let mut out = Vec::new();
    for e in app.engines.list().into_iter().filter(|e| is_built_in(e.id())) {
        let is_off = off.iter().any(|o| o == e.id());
        let mut s = if is_off { Status { ready: false, text: "off".into() } } else { e.status().await };
        // without a GLM key it still answers on another service, when one of them does
        if !is_off && !s.ready && e.lacks_only_a_key().await {
            let there = services::ready_for(app, e.as_ref()).await;
            if !there.is_empty() {
                s = Status { ready: true, text: there.join(", ") };
            }
        }
        out.push(EngineView {
            id: e.id().into(),
            label: e.label().into(),
            kind: "builtin",
            ready: s.ready,
            own_model: true,
            note: Some(e.note().into()),
            on: is_off.then_some(false),
            status: Some(s.text),
            default: (e.id() == first).then_some(true),
        });
    }
    // then every engine plugin found, on or off
    for (p, on) in manager::engine_library(app).await {
        let (id, Some(e)) = (p.manifest.id, p.manifest.engine) else { continue };
        let s = match app.engines.get(&id) {
            Some(e) => e.status().await,
            None => Status { ready: false, text: "off".into() },
        };
        out.push(EngineView {
            default: (id == first).then_some(true),
            id,
            label: e.label,
            kind: "plugin",
            ready: s.ready,
            own_model: e.own_model,
            note: e.note,
            on: Some(on),
            status: Some(s.text),
        });
    }
    out.sort_by_key(|e| e.default.is_none());
    out
}

/// How long an engine plugin may take to list its models.
const MODELS_WAIT: Duration = Duration::from_secs(15);
/// Our own engines know it themselves. The first question starts omp's host, which has a minute for that.
const OWN_MODELS_WAIT: Duration = Duration::from_secs(90);

/// The models an engine offers. An engine plugin is in the list of engines while it is on: one
/// that is off is a 409, any other name a 404, in the words the page knows.
pub async fn models(app: &App, id: &str) -> Result<Vec<Model>, Fail> {
    let Some(e) = app.engines.get(id) else {
        // the plugin host knows why: no such plugin, off, or one that brings no engine
        let none = || Fail::not_found(format!("no plugin \"{id}\""));
        return manager::call(app, id, "engine/models", json!({}), None, app.settings.limit(MODELS_WAIT)).await.and(Err(none()));
    };
    if is_off(app, id) {
        return Err(off(e.label()));
    }
    let wait = app.settings.limit(if is_built_in(id) { OWN_MODELS_WAIT } else { MODELS_WAIT });
    match tokio::time::timeout(wait, e.models()).await {
        Ok(Ok(own)) => {
            let others = services::models(app, e.as_ref()).await;
            // without a GLM key GLM's models answer nobody
            let no_glm = !others.is_empty() && e.lacks_only_a_key().await;
            Ok(if no_glm { others } else { [own, others].concat() })
        }
        Ok(Err(why)) => {
            let key = app.glm_key();
            let key = key.as_ref().map(|k| k.expose()).unwrap_or_default();
            Err(Fail::new(502, purr_engine::without_secrets(&why.to_string(), &[key])))
        }
        Err(_) => Err(Fail::new(504, format!("{} did not answer in {} s", e.label(), wait.as_secs()))),
    }
}

/// [`pick`] for work whose folder or provider may bring a key of its own, or that may run on another service: an engine
/// that lacks nothing but a key passes. When the key is known ([`env::for_turn`]), [`has_a_key`] says whether that was right.
pub async fn pick_for(app: &App, name: &str, auth: &Auth) -> Result<Arc<dyn Engine>, Fail> {
    if let Some(e) = app.engines.get(name).filter(|_| is_off(app, name)) {
        return Err(off(e.label()));
    }
    if let Some(e) = app.engines.get(name).filter(|e| e.takes_key() && (*auth != Auth::Server || services::any_for(app, e.as_ref())))
        && e.lacks_only_a_key().await
    {
        return Ok(e);
    }
    pick(app, name).await
}
/// The engine that [`pick_for`] let pass runs on this key, or on the server's; without either it is refused after all.
pub async fn has_a_key(app: &App, name: &str, own: Option<&Key>) -> Result<(), Fail> {
    if own.is_none() {
        pick(app, name).await?;
    }
    Ok(())
}

/// The engine a turn runs on, from the name the turn, its session, its bot, its folder or Settings chose. One that is not
/// here or not ready refuses (409), so a folder set to an engine never quietly answers on another.
pub async fn pick(app: &App, name: &str) -> Result<Arc<dyn Engine>, Fail> {
    let Some(e) = app.engines.get(name) else {
        if let Some((p, on)) = manager::engine_library(app).await.into_iter().find(|(p, _)| p.manifest.id == name) {
            let label = p.manifest.engine.map(|e| e.label).unwrap_or_default();
            return Err(Fail::conflict(if on {
                format!("engine {label} is not ready (its plugin does not run): see Settings → Plugins")
            } else {
                format!("engine {label} is off: turn its plugin on in Settings → Plugins, or pick another engine")
            }));
        }
        let known: Vec<_> = app.engines.list().iter().map(|e| e.id().to_string()).collect();
        return Err(Fail::conflict(format!(
            "no engine \"{name}\" here (there is: {}): pick another one in Settings → Engines",
            known.join(", ")
        )));
    };
    if is_off(app, name) {
        return Err(off(e.label()));
    }
    let s = e.status().await;
    if s.ready {
        return Ok(e);
    }
    let see = if is_built_in(name) { "" } else { ": see Settings → Plugins" };
    // commands to copy stand on lines of their own: no bracket behind the last one
    let why = if s.text.contains('\n') { format!(": {}", s.text) } else { format!(" ({}){see}", s.text) };
    Err(Fail::conflict(format!("engine {} is not ready{why}", e.label())))
}

/// For the tests of the waits: an engine that says it is ready and then never answers. A test of a wait runs on tokio's
/// paused clock (`start_paused`), where the minutes pass at once, and stands a longer wait of its own around the one it
/// tests: without that wait the test ends red, not never.
#[cfg(test)]
pub(crate) mod mute {
    use std::sync::{Arc, Mutex};

    use futures::StreamExt;
    use purr_engine::{Approver, CancellationToken, Engine, Events, Message, Model, Result, Status, Turn};
    use tokio::time::Instant;

    pub struct Mute {
        pub id: &'static str,
        /// when its history was asked for
        pub asked: Arc<Mutex<Option<Instant>>>,
    }

    impl Mute {
        pub fn new(id: &'static str) -> Self {
            Self { id, asked: Arc::default() }
        }
    }

    #[async_trait::async_trait]
    impl Engine for Mute {
        fn id(&self) -> &'static str {
            self.id
        }
        fn label(&self) -> &'static str {
            "Mute"
        }
        fn note(&self) -> &'static str {
            "a test"
        }
        async fn status(&self) -> Status {
            Status { ready: true, text: "here".into() }
        }
        async fn models(&self) -> Result<Vec<Model>> {
            std::future::pending().await
        }
        fn run(&self, _: Turn, _: Arc<dyn Approver>, _: CancellationToken) -> Events {
            futures::stream::pending().boxed()
        }
        async fn history(&self, _: &str) -> Option<Vec<Message>> {
            *self.asked.lock().unwrap() = Some(Instant::now());
            std::future::pending().await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The wait for a list of models ends: [`MODELS_WAIT`] for an engine plugin, [`OWN_MODELS_WAIT`] for an engine of our
    /// own, each stretched by [`Settings::limit`](crate::Settings::limit) (8 times in a test).
    #[tokio::test(start_paused = true)]
    async fn an_engine_that_never_lists_its_models_is_given_up() {
        let (app, _d) = App::for_test();
        for (id, seconds) in [("mute", 120), ("omp", 720)] {
            app.engines.add(Arc::new(mute::Mute::new(id)));
            let said = tokio::time::timeout(Duration::from_secs(3600), models(&app, id)).await.expect("it waits for ever");
            assert_eq!(said.err().map(|f| f.message), Some(format!("Mute did not answer in {seconds} s")));
        }
    }
}
