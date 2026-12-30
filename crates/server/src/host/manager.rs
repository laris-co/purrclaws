//! Runs the plugins that are switched on and talks to them in JSON lines. Skeleton: issue #12.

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
