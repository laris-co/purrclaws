//! Sign-in plugins of kind "proxy" (plugin.json `"signin": { "kind": "proxy", "provider": "tailnet" }`).
//!
//! A sign-in plugin proves who somebody is in one of two ways:
//!   - redirect: the browser goes to the provider and comes back with a code (Google): a button on the sign-in page, and
//!     the plugin's process is asked (`routes::signin`);
//!   - proxy: a front proxy names the person on every request (`tailscale serve`'s Tailscale-User-Login): no button, no
//!     round trip, nothing to ask the plugin's process.
//!
//! Which header to trust, and only from which proxy, is this server's decision, so every proxy provider is code in this
//! file, never data in a plugin.json: a plugin.json can switch a provider on, not invent one. The owner's doors are not
//! here: turning the tailnet plugin off never locks the owner out.

use axum::http::HeaderMap;

use super::signin::{Way, way_of};
use super::users::{self, User};
use super::{Fail, How, Who, pair};
use crate::App;

pub struct ProxySignin {
    /// plugin.json's signin.provider
    pub provider: &'static str,
    /// the sign-in mode's way it is: a mode may close it
    pub way: Way,
    /// how the person came in, on their `Who`
    pub how: How,
    /// the login the proxy vouches for; `None`: it names nobody, or the request did not come through that proxy
    pub login: fn(&App, &HeaderMap, &str) -> Option<String>,
    /// that login's person, known or new and waiting; `None`: too many wait already
    pub user: fn(&App, &str) -> Result<Option<User>, Fail>,
}

const PROXIES: [ProxySignin; 1] =
    [ProxySignin { provider: "tailnet", way: Way::Tailnet, how: How::Tailnet, login: pair::tailnet_login, user: users::of_tailnet }];

pub fn of(provider: &str) -> Option<ProxySignin> {
    PROXIES.into_iter().find(|p| p.provider == provider)
}
/// The providers a plugin.json of kind "proxy" may name.
pub fn providers() -> Vec<&'static str> {
    PROXIES.iter().map(|p| p.provider).collect()
}

/// A proxy's way is a way in only while a sign-in plugin of its provider is on.
pub fn is_off(way: Way, on: &[String]) -> bool {
    PROXIES.iter().any(|p| p.way == way && !on.iter().any(|o| o == p.provider))
}

/// Switching a proxy sign-in off closes its way for everybody who came in by it. The caller too: refused to them, with
/// these words. The owner's doors may switch it off, they stay open either way.
pub fn off_refusal(provider: &str, name: &str, who: &Who) -> Option<String> {
    let p = of(provider).filter(|p| way_of(who) == Some(p.way))?;
    Some(format!(
        "turning off {name} closes {}, the way you came in: you would be locked out. Turn it off from this computer (purrbot plugins off), a paired device or the tailnet owner's login.",
        p.way.words()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tailnet_way_is_open_while_its_plugin_is_on() {
        assert!(is_off(Way::Tailnet, &[]) && !is_off(Way::Tailnet, &["tailnet".into()]) && !is_off(Way::Password, &[]));
        assert!(of("tailnet").is_some() && of("headers-i-made-up").is_none());
        assert_eq!(providers(), ["tailnet"]);
        assert_eq!(off_refusal("tailnet", "Tailnet sign-in", &Who::local()), None);
    }
}
