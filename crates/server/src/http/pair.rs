//! Pairing: this server from a phone or another computer. It runs agents that change files, so every request that did not
//! come straight from this computer must say who it is: the pairing token (a cookie set once by `/?pair=<token>`, or
//! `Authorization: Bearer <token>`), a signed-in person, or a tailnet login that `tailscale serve` vouches for. The token
//! lives in `pair-token` of the data folder (0600); a new one unpairs every device.
//!
//! Here is also what a request's headers are worth. A header is a client's own word unless a proxy of ours set it, so:
//!   - any sign of a proxy makes a request remote, a header with nothing or nonsense in it too;
//!   - what a proxy says about the visitor counts only when the connection comes from where our proxies are.

use axum::http::HeaderMap;
use base64::Engine as _;
use qrcode::{Color, EcLevel, QrCode};
use rand::RngCore;
use subtle::ConstantTimeEq;

use super::Fail;
use crate::App;
use crate::core::files;

pub fn same(a: &str, b: &str) -> bool {
    !a.is_empty() && bool::from(a.as_bytes().ct_eq(b.as_bytes()))
}

/// `n` random bytes as text for an address or a header: a token, an id, a state.
pub fn random(n: usize) -> String {
    let mut b = vec![0u8; n];
    rand::rng().fill_bytes(&mut b);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b)
}

/// The pairing token; made at its first use, or anew with `renew`.
pub fn token(app: &App, renew: bool) -> std::io::Result<String> {
    let file = app.settings.data("pair-token");
    let read = || match files::read_text(&file) {
        Ok(t) if !t.trim().is_empty() => {
            app.log.hide(t.trim());
            Ok(Some(t.trim().to_string()))
        }
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(None),
    };
    // a file that cannot be read is an error, never a reason for a new token: that would unpair every device
    if !renew && let Some(t) = read()? {
        return Ok(t);
    }
    // two first requests at once must end with one token
    let _one = app.people.pairing.lock().unwrap_or_else(|p| p.into_inner());
    if !renew && let Some(t) = read()? {
        return Ok(t);
    }
    let t = random(24);
    app.log.hide(&t);
    files::write(&file, format!("{t}\n").as_bytes(), true)?;
    app.people.say_changed();
    Ok(t)
}

/// The owner's token: behind the fence it stands for "this computer". `docker compose exec purrclaws purrbot …` begins as
/// root, reads it and sends it along (`crate::owner`); nobody else inside can open the file. Made at the first start.
pub fn owner_token(app: &App) -> std::io::Result<String> {
    let file = app.settings.data(OWNER_TOKEN);
    match files::read_text(&file) {
        Ok(t) if !t.trim().is_empty() => return Ok(t.trim().into()),
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let t = format!("pbo_{}", random(32));
    files::write(&file, format!("{t}\n").as_bytes(), true)?;
    Ok(t)
}
pub const OWNER_TOKEN: &str = "owner-token";
/// Is this the owner's token? Without a file there is none.
pub(super) fn is_owner(app: &App, key: &str) -> bool {
    files::read_text(&app.settings.data(OWNER_TOKEN)).is_ok_and(|t| same(key, t.trim()))
}

/// The address other devices use, as somebody gave it on the page: `pair-base` of the data folder. For a server that cannot
/// see the `tailscale` of its computer.
pub fn saved_base(app: &App) -> Option<String> {
    files::read_text(&app.settings.data("pair-base")).ok().map(|b| b.trim().to_string()).filter(|b| !b.is_empty())
}
pub fn save_base(app: &App, base: &str) -> Result<(), Fail> {
    if app.settings.pair_base.is_some() {
        return Err(Fail::conflict("PURRBOT_PAIR_BASE says the address already: change it in .env, then docker compose up -d"));
    }
    let base = as_base(base).ok_or_else(|| Fail::bad("that is no address: it looks like https://<machine>.<tailnet>.ts.net"))?;
    Ok(files::write(&app.settings.data("pair-base"), format!("{base}\n").as_bytes(), true)?)
}
/// An https address as people copy it, without its path. A phone needs https: without it the cookie is not kept.
fn as_base(typed: &str) -> Option<String> {
    let t = typed.trim();
    let u = url::Url::parse(&if t.contains("://") { t.to_string() } else { format!("https://{t}") }).ok()?;
    let plain = u.scheme() == "https" && u.username().is_empty() && u.password().is_none();
    // no longer than DNS allows: a longer one fits in no QR code, and the page would have nothing to show
    let named = u.host_str().is_some_and(|h| h.len() <= 253 && (h.contains('.') || h.contains(':')));
    (plain && named).then(|| u.origin().ascii_serialization())
}

/// The link a phone opens to pair; `None`: this server has no address for other devices yet.
pub async fn link(app: &App) -> Result<Option<String>, std::io::Error> {
    Ok(match super::tailnet::served_base(app).await {
        Some(base) => Some(format!("{base}/?pair={}", token(app, false)?)),
        None => None,
    })
}

/// The QR code of a link as an SVG document: dark modules on white, a quiet border so any camera finds it.
pub fn qr_svg(link: &str) -> Option<String> {
    const BORDER: usize = 2;
    const PIXEL: usize = 8;
    let code = QrCode::with_error_correction_level(link, EcLevel::M).ok()?;
    let side = (code.width() + 2 * BORDER) * PIXEL;
    let dark: String = code
        .to_colors()
        .iter()
        .enumerate()
        .filter(|(_, c)| **c == Color::Dark)
        .map(|(i, _)| ((i % code.width() + BORDER) * PIXEL, (i / code.width() + BORDER) * PIXEL))
        .map(|(x, y)| format!("M{x},{y}h{PIXEL}v{PIXEL}h-{PIXEL}z"))
        .collect();
    Some(format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {side} {side}\"><rect fill=\"#ffffff\" width=\"{side}\" height=\"{side}\"/><path fill=\"#1d1b2e\" d=\"{dark}\"/></svg>"
    ))
}

/// The header's text, "" when it is not there or no text.
pub fn header<'a>(h: &'a HeaderMap, name: &str) -> &'a str {
    h.get(name).and_then(|v| v.to_str().ok()).unwrap_or_default().trim()
}

/// A request that came through a Cloudflare tunnel: the edge always sets these, and a client cannot take them off.
/// cloudflared connects from this computer, so without this a visitor of a tunnel would look like its owner.
pub fn via_cloudflare(h: &HeaderMap) -> bool {
    let cdn = |v: &axum::http::HeaderValue| String::from_utf8_lossy(v.as_bytes()).to_lowercase().contains("cloudflare");
    h.contains_key("cf-ray") || h.contains_key("cf-connecting-ip") || h.get_all("cdn-loop").iter().any(cdn)
}

fn is_loopback(ip: &str) -> bool {
    matches!(ip, "127.0.0.1" | "::1" | "::ffff:127.0.0.1")
}

const PROXY: [&str; 4] = ["x-forwarded-for", "forwarded", "x-real-ip", "via"];

/// Any sign of a proxy. A header counts by being there: one that holds no readable text was still set by somebody.
fn proxied(h: &HeaderMap) -> bool {
    via_cloudflare(h) || PROXY.iter().any(|k| h.contains_key(*k)) || h.keys().any(|k| k.as_str().starts_with("tailscale-"))
}

/// The headers that tell how a request came here: for one this server makes on behalf of another (`/mcp`), so the second is
/// from where the first was.
pub fn way_here(h: &HeaderMap) -> HeaderMap {
    let tells = |k: &str| {
        PROXY.contains(&k)
            || ["host", "x-forwarded-host", "cf-ray", "cf-connecting-ip", "cdn-loop"].contains(&k)
            || k.starts_with("tailscale-")
    };
    h.iter().filter(|(k, _)| tells(k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect()
}
/// Did this request come from anywhere but this computer itself?
pub fn is_remote(h: &HeaderMap, ip: &str) -> bool {
    proxied(h) || !is_loopback(ip)
}

/// May this admin's request do what only the computer itself may (a new pairing token, the address for phones)? In a
/// container that is the browser at the published port, which is on 127.0.0.1 of the computer.
pub fn is_at_the_computer(app: &App, h: &HeaderMap, ip: &str) -> bool {
    is_own_name(h) && !is_remote(h, ip) || app.settings.container && plain_loopback(h)
}

/// A browser that opened http://127.0.0.1:<port> itself: this computer, although through a container's published port its
/// connection comes from another address (`is_remote` says true, so it pairs). Worth nothing as a proof of who asks.
pub fn plain_loopback(h: &HeaderMap) -> bool {
    !proxied(h) && h.contains_key("host") && is_own_name(h)
}
/// A cookie of ours. Secure, but not over plain http from this computer itself: Safari keeps none there (Chrome and Firefox
/// do), so its pairing link ended at the sign-in page. That cookie never touches a network.
pub fn set_cookie(name: &str, value: &str, seconds: u64, h: &HeaderMap) -> String {
    let secure = if plain_loopback(h) { "" } else { " Secure;" };
    format!("{name}={value}; Path=/; Max-Age={seconds}; HttpOnly;{secure} SameSite=Lax")
}

/// Was this server asked by a name of this computer? A page on another site can point its own name at 127.0.0.1 (DNS
/// rebinding): its requests then come from this computer, with an origin that matches the host, and carry that name here.
pub fn is_own_name(h: &HeaderMap) -> bool {
    let Some(host) = h.get("host") else { return true }; // no browser: they always send it
    let host = String::from_utf8_lossy(host.as_bytes()).trim().to_lowercase();
    let name = match host.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or_default(),
        None => host.split(':').next().unwrap_or_default().trim_end_matches('.'),
    };
    name == "localhost" || name.ends_with(".localhost") || name.parse::<std::net::IpAddr>().is_ok_and(|a| a.is_loopback())
}

/// Does this connection come from where our own proxies are (`tailscale serve`, cloudflared)? On a computer that is the
/// computer itself. Anybody else who can reach the port (a container's published one) could write any header, and behind the
/// fence so could every command of an agent: there loopback counts only when `PURRCLAWS_PROXIES` names it.
pub(super) fn from_our_proxy(app: &App, ip: &str) -> bool {
    is_loopback(ip) && !app.settings.fenced || app.settings.proxies.iter().any(|p| p == ip)
}

/// The address that asked, for limits: from a hop the client cannot write. A Cloudflare tunnel's `Cf-Connecting-Ip`;
/// `tailscale serve` adds the visitor at the end of `X-Forwarded-For`, so its last hop; else the connection's own.
pub fn client_ip(app: &App, h: &HeaderMap, ip: &str) -> String {
    let or = |s: &str, other: &str| if s.is_empty() { other.to_string() } else { s.chars().take(60).collect() };
    if !from_our_proxy(app, ip) {
        return or(ip, "?");
    }
    if via_cloudflare(h) {
        return or(header(h, "cf-connecting-ip"), "cloudflare");
    }
    let last = h.get_all("x-forwarded-for").iter().next_back().and_then(|v| v.to_str().ok()).unwrap_or_default();
    or(last.split(',').map(str::trim).rfind(|x| !x.is_empty()).unwrap_or(ip), "?")
}

/// Was this server asked by a name of a tailnet? `tailscale serve` answers under no other, and keeps the Host. A web page
/// whose own name was made to point at this computer (DNS rebinding) comes from loopback too, a container's published port
/// makes it the gateway, and it may send any header; but the Host it comes with is its own. The name in
/// `PURRBOT_PAIR_BASE` does not count: when it is no tailnet name, another proxy answers there and passes on whatever login a
/// visitor claims.
fn is_tailnet_name(h: &HeaderMap) -> bool {
    let mut all = h.get_all("host").iter();
    let host = all.next().and_then(|v| v.to_str().ok()).unwrap_or_default().trim().to_lowercase();
    let name = host.rsplit_once(':').map_or(host.as_str(), |(name, _)| name);
    all.next().is_none() && !name.contains(':') && name.trim_end_matches('.').ends_with(".ts.net")
}

/// The tailnet login `tailscale serve` names: it sets the header itself and strips any value a client sends. A Cloudflare
/// tunnel passes on whatever a visitor sends, and so does a client that connects by itself: there it counts for nothing.
pub fn tailnet_login(app: &App, h: &HeaderMap, ip: &str) -> Option<String> {
    let mut all = h.get_all("tailscale-user-login").iter();
    let login = all.next()?.to_str().ok()?.trim().to_lowercase();
    // serve sends one: two are not from it
    let serve = !via_cloudflare(h) && from_our_proxy(app, ip) && is_tailnet_name(h);
    (all.next().is_none() && !login.is_empty() && serve).then_some(login)
}

/// The tailnet login of an owner: the owner of this machine's tailnet node (`http::tailnet`) and `PURRBOT_TAILNET_USERS`.
pub fn tailnet_trusted(app: &App, h: &HeaderMap, ip: &str) -> Option<String> {
    let login = tailnet_login(app, h, ip)?;
    (app.settings.tailnet_users.contains(&login) || super::tailnet::owner(app).as_ref() == Some(&login)).then_some(login)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn h(kv: &[(&'static str, &str)]) -> HeaderMap {
        kv.iter().map(|(k, v)| (axum::http::HeaderName::from_static(k), v.parse().unwrap())).collect()
    }

    #[test]
    fn only_a_plain_loopback_request_is_this_computer() {
        assert!(!is_remote(&h(&[]), "127.0.0.1"));
        assert!(is_remote(&h(&[]), "172.17.0.1"), "a published container port");
        assert!(is_remote(&h(&[]), ""), "an address nobody knows");
        for k in ["x-forwarded-for", "tailscale-user-login", "cf-ray", "forwarded", "x-real-ip", "via"] {
            assert!(is_remote(&h(&[(k, "x")]), "127.0.0.1"), "{k}");
            assert!(is_remote(&h(&[(k, "")]), "127.0.0.1"), "{k}, empty");
            let mut odd = HeaderMap::new();
            odd.insert(k, HeaderValue::from_bytes(b"\xff\xfe").unwrap());
            assert!(is_remote(&odd, "127.0.0.1"), "{k}, no text");
        }
        assert!(via_cloudflare(&h(&[("cdn-loop", "Cloudflare; loops=1")])));
    }

    #[test]
    fn a_name_that_is_not_this_computers_is_a_stranger() {
        for ok in ["localhost:4747", "127.0.0.1:4747", "127.0.0.1", "[::1]:4747", "LOCALHOST", "purr.localhost:4747", "localhost.:80"] {
            assert!(is_own_name(&h(&[("host", ok)])), "{ok}");
        }
        for no in ["evil.example:4747", "evil.example", "localhost.evil.example", "127.0.0.1.evil.example", "10.0.0.7:4747", "", "[::2]:1"]
        {
            assert!(!is_own_name(&h(&[("host", no)])), "{no}");
        }
        assert!(is_own_name(&h(&[])));
    }

    #[test]
    fn what_a_proxy_says_counts_only_from_our_proxy() {
        let d = crate::tempdir::Dir::new();
        let mut s = crate::Settings::for_test(d.path());
        s.tailnet_users = vec!["owner@example.com".into()];
        s.proxies = vec!["172.19.0.1".into()];
        let app = App::for_test_with(s);
        let login =
            h(&[("tailscale-user-login", " Owner@Example.com "), ("x-forwarded-for", "198.51.100.5"), ("host", "Box.example.ts.net:8443")]);
        assert_eq!(tailnet_trusted(&app, &login, "127.0.0.1").as_deref(), Some("owner@example.com"));
        assert_eq!(tailnet_trusted(&app, &login, "172.19.0.1").as_deref(), Some("owner@example.com"));
        assert_eq!(tailnet_trusted(&app, &login, "172.19.0.7"), None, "another container writes any header it likes");
        let mut tunnel = login.clone();
        tunnel.insert("cf-ray", "8f0-SIN".parse().unwrap());
        assert_eq!(tailnet_login(&app, &tunnel, "127.0.0.1"), None);
        // a page that points its own name at this computer sends the header, but not the name
        for own in ["evil.example:4747", "ts.net", "box.example.ts.net.evil.example", "evil.example:4747.ts.net:1", "127.0.0.1:4747", ""] {
            let mut page = login.clone();
            page.insert("host", own.parse().unwrap());
            assert_eq!(tailnet_login(&app, &page, "127.0.0.1"), None, "{own}");
        }
        let mut two = login.clone();
        two.append("host", "evil.example".parse().unwrap());
        assert_eq!(tailnet_login(&app, &two, "127.0.0.1"), None);
        let mut twice = login.clone();
        twice.append("tailscale-user-login", "x@example.com".parse().unwrap());
        assert_eq!(tailnet_login(&app, &twice, "127.0.0.1"), None);
        // the address that asked
        let ip = |kv: &[(&'static str, &str)], ip: &str| client_ip(&app, &h(kv), ip);
        assert_eq!(ip(&[("x-forwarded-for", "6.6.6.6, 198.51.100.9")], "127.0.0.1"), "198.51.100.9");
        assert_eq!(ip(&[("cf-ray", "1"), ("cf-connecting-ip", "203.0.113.5"), ("x-forwarded-for", "6.6.6.6")], "127.0.0.1"), "203.0.113.5");
        assert_eq!(ip(&[("x-forwarded-for", "6.6.6.6")], "192.0.2.4"), "192.0.2.4", "a client's own word");
        assert_eq!(ip(&[], "127.0.0.1"), "127.0.0.1");
    }

    #[test]
    fn an_empty_token_never_matches() {
        assert!(!same("", ""));
        assert!(same("abc", "abc") && !same("abc", "abd") && !same("abc", "ab"));
    }

    #[test]
    fn one_token_for_all_who_ask_first_and_an_unreadable_one_is_not_replaced() {
        let (app, _d) = App::for_test();
        let all: Vec<String> = std::thread::scope(|s| {
            let t: Vec<_> = (0..8).map(|_| s.spawn(|| token(&app, false).unwrap())).collect();
            t.into_iter().map(|t| t.join().unwrap()).collect()
        });
        assert!(all.iter().all(|t| *t == all[0] && t.len() == 32), "{all:?}");
        assert_ne!(token(&app, true).unwrap(), all[0]);
        let f = app.settings.data("pair-token");
        std::fs::remove_file(&f).unwrap();
        std::fs::create_dir(&f).unwrap();
        assert!(token(&app, false).is_err());
    }

    #[test]
    fn a_qr_code_is_a_small_svg() {
        let s = qr_svg("https://box.example.net/?pair=abc").unwrap();
        assert!(s.starts_with("<svg xmlns=") && s.ends_with("</svg>") && s.contains("#1d1b2e"), "{}", &s[..80]);
        // the finder pattern's first dark module sits right after the border
        assert!(s.contains("M16,16h8v8h-8z"));
    }
}
