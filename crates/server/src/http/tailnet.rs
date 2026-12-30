//! This machine on its tailnet, asked over tailscaled's local socket (no `tailscale` program is started). Skeleton: issue #6
//! (the owner) and issue #11 (the peers).

use crate::App;

/// The login that owns this machine's tailnet node, lower case; `None` without tailscale.
pub fn owner(_app: &App) -> Option<String> {
    None
}
