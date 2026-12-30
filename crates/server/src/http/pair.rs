//! Pairing: this server from a phone or another computer. It runs agents that change files, so every request that did not
//! come straight from this computer must say who it is: the pairing token (a cookie set once by `/?pair=<token>`, or
//! `Authorization: Bearer <token>`), a signed-in person, or a tailnet login that `tailscale serve` vouches for. The token
//! lives in `pair-token` of the data folder (0600); a new one unpairs every device.

use axum::http::HeaderMap;
use base64::Engine as _;
use rand::RngCore;
use subtle::ConstantTimeEq;

use crate::App;
use crate::core::files;

pub fn same(a: &str, b: &str) -> bool {
    !a.is_empty() && bool::from(a.as_bytes().ct_eq(b.as_bytes()))
}

/// The pairing token; made at its first use, or anew with `renew`.
pub fn token(app: &App, renew: bool) -> std::io::Result<String> {
    let file = app.settings.data("pair-token");
    if !renew
        && let Ok(t) = std::fs::read_to_string(&file)
        && !t.trim().is_empty()
    {
        app.log.hide(t.trim());
        return Ok(t.trim().into());
    }
    let mut b = [0u8; 24];
    rand::rng().fill_bytes(&mut b);
    let t = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b);
    app.log.hide(&t);
    files::write(&file, format!("{t}\n").as_bytes(), true)?;
    Ok(t)
}

pub fn header<'a>(h: &'a HeaderMap, name: &str) -> &'a str {
    h.get(name).and_then(|v| v.to_str().ok()).unwrap_or_default().trim()
}

/// A request that came through a Cloudflare tunnel: the edge always sets these, and a client cannot take them off.
/// cloudflared connects from this computer, so without this a visitor of a tunnel would look like its owner.
pub fn via_cloudflare(h: &HeaderMap) -> bool {
    h.contains_key("cf-ray") || h.contains_key("cf-connecting-ip") || header(h, "cdn-loop").to_lowercase().contains("cloudflare")
}

/// Did this request come from anywhere but this computer itself?
pub fn is_remote(h: &HeaderMap, ip: &str) -> bool {
    via_cloudflare(h)
        || !header(h, "x-forwarded-for").is_empty()
        || !header(h, "forwarded").is_empty()
        || h.keys().any(|k| k.as_str().starts_with("tailscale-"))
        || !matches!(ip, "127.0.0.1" | "::1" | "::ffff:127.0.0.1")
}

/// The tailnet login of an owner: `tailscale serve` sets the header and strips any value a client sends. The owner of this
/// machine's tailnet node (`http::tailnet`), and `PURRBOT_TAILNET_USERS` (a comma list).
pub fn tailnet_trusted(app: &App, h: &HeaderMap) -> Option<String> {
    let login = header(h, "tailscale-user-login").to_lowercase();
    if login.is_empty() {
        return None;
    }
    let extra = std::env::var("PURRBOT_TAILNET_USERS").unwrap_or_default().to_lowercase();
    let listed = extra.split(',').map(str::trim).any(|x| x == login);
    (listed || super::tailnet::owner(app).as_deref() == Some(login.as_str())).then_some(login)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(kv: &[(&'static str, &str)]) -> HeaderMap {
        kv.iter().map(|(k, v)| (axum::http::HeaderName::from_static(k), v.parse().unwrap())).collect()
    }

    #[test]
    fn only_a_plain_loopback_request_is_this_computer() {
        assert!(!is_remote(&h(&[]), "127.0.0.1"));
        assert!(is_remote(&h(&[]), "172.17.0.1"), "a published container port");
        for k in ["x-forwarded-for", "tailscale-user-login", "cf-ray", "forwarded"] {
            assert!(is_remote(&h(&[(k, "x")]), "127.0.0.1"), "{k}");
        }
    }

    #[test]
    fn an_empty_token_never_matches() {
        assert!(!same("", ""));
        assert!(same("abc", "abc") && !same("abc", "abd") && !same("abc", "ab"));
    }
}
