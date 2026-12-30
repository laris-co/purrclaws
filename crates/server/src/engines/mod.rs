//! The engines a turn can run on: thClaws (first), omp, engine plugins, and the scripted one for tests.

pub mod omp;
pub mod thclaws;

use std::sync::{Arc, RwLock};

use purr_engine::Engine;
use serde::Serialize;

use crate::App;
use crate::http::Fail;
use crate::workspaces::config;

/// The engine of a turn that names none, unless Settings or `PURRBOT_ENGINE` say otherwise.
pub const FIRST: &str = "thclaws";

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
    pub fn list(&self) -> Vec<Arc<dyn Engine>> {
        self.all.read().unwrap_or_else(|p| p.into_inner()).clone()
    }
    pub fn get(&self, id: &str) -> Option<Arc<dyn Engine>> {
        self.list().into_iter().find(|e| e.id() == id)
    }
}

/// Put this server's engines in the list, in the order of the pickers.
pub fn install(app: &App) {
    if app.settings.real_engines {
        thclaws::install(app);
        omp::install(app);
    }
    if app.settings.fake_engine {
        app.engines.add(Arc::new(purr_engine::fake::FakeEngine::default()));
    }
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

pub async fn views(app: &App) -> Vec<EngineView> {
    let first = default_id(app);
    let mut out = Vec::new();
    for e in app.engines.list() {
        let s = e.status().await;
        out.push(EngineView {
            id: e.id().into(),
            label: e.label().into(),
            kind: "builtin",
            ready: s.ready,
            own_model: true,
            note: Some(e.note().into()),
            on: None,
            status: Some(s.text),
            default: (e.id() == first).then_some(true),
        });
    }
    out.sort_by_key(|e| e.default.is_none());
    out
}

/// The engine a turn runs on, from the name the turn, its session, its bot, its folder or Settings chose. One that is not
/// here or not ready refuses (409), so a folder set to an engine never quietly answers on another.
pub async fn pick(app: &App, name: &str) -> Result<Arc<dyn Engine>, Fail> {
    let Some(e) = app.engines.get(name) else {
        let known: Vec<_> = app.engines.list().iter().map(|e| e.id().to_string()).collect();
        return Err(Fail::conflict(format!(
            "no engine \"{name}\" here (there is: {}): pick another one in Settings → Engine",
            known.join(", ")
        )));
    };
    let s = e.status().await;
    if s.ready { Ok(e) } else { Err(Fail::conflict(format!("engine {} is not ready ({})", e.label(), s.text))) }
}
