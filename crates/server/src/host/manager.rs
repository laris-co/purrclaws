//! Runs the plugins that are switched on and talks to them in JSON lines. Skeleton: issue #12.

use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use crate::App;
use crate::http::{Fail, Who};

#[derive(Default)]
pub struct Plugins {}

/// A button of the sign-in page: a redirect sign-in plugin that is on and ready.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SigninButton {
    pub id: String,
    pub label: String,
    pub provider: String,
}

impl Plugins {
    pub fn signin_buttons(&self) -> Vec<SigninButton> {
        Vec::new()
    }
    /// The proxy sign-in providers that are on (`tailnet`), from memory: asked on every request.
    pub fn proxy_providers(&self) -> Vec<String> {
        Vec::new()
    }
}

/// A method of a running plugin (`signin/start`, `signin/finish`, `engine/models`), for a person or for nobody yet
/// (`None`: signing in). 404 without such a plugin, 409 when it is off, 504 when it does not answer in time, 502 with its
/// own words when it fails.
pub async fn call(_: &Arc<App>, id: &str, _method: &str, _params: Value, _who: Option<&Who>, _patience: Duration) -> Result<Value, Fail> {
    Err(Fail::not_found(format!("no plugin \"{id}\"")))
}
