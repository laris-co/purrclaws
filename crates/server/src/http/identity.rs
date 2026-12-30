//! The front door: who is this, or the page to show instead. The shell calls [`identify`] for every request.
//!
//!   1. a personal API token (`Bearer pbt_...`) or a sign-in cookie (`purrbot_user`): that person, also from this computer.
//!      A pass (`Bearer pbh_...`): something this server started, which may do very little (`pass`)
//!   2. a `?pair=<token>` link, the pair cookie or `Bearer <pair token>`: admin
//!   3. this computer (loopback, asked by its own name, no proxy headers): admin. Behind the fence (`core::den`: the
//!      container) the agents' commands ask from there too, so there it takes the owner's token (`Bearer pbo_...`), and who
//!      has none is nobody. The health check is answered to nobody as well, with nothing in it
//!   4. a tailnet login through `tailscale serve` (never through Cloudflare): the owner and `PURRBOT_TAILNET_USERS` are
//!      admin, in every mode. Any other login only while a proxy sign-in plugin vouches for it (`signin_proxy`): somebody
//!      of users.json is that person (waiting: the waiting page; blocked: refused), a new login waits for approval
//!   5. the sign-in routes answer anyone; an `?invite=` link shows the set-password page
//!   6. anything else: the sign-in page (HTML) or 401 `{ error }` (API)
//!
//! A wrong or revoked token is a 401 even from this computer: a client that sends one meant to be someone. So is a
//! sign-in cookie that is over: a person who must sign in again, never "this computer". The sign-in mode (`signin`) closes
//! ways 1, 4 and 5.

use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header::SET_COOKIE};
use axum::response::{IntoResponse, Response};
use serde_json::json;

use super::pair::{self, same};
use super::signin::{self, Way};
use super::users::{self, NO_SESSION_COOKIE, Status};
use super::who::{How, Role, Who};
use super::{Fail, pages, pass, signin_proxy};
use crate::App;

/// Come in (as somebody, or as nobody on a public route), or this answer instead.
pub enum Door {
    In(Option<Box<Who>>),
    Answer(Response),
}

/// The first cookie of that name with something in it, "" without one.
pub fn cookie(h: &HeaderMap, name: &str) -> String {
    for all in h.get_all("cookie") {
        // a cookie nobody can read is still one: it must not turn its sender into "this computer"
        let all = String::from_utf8_lossy(all.as_bytes());
        let hit = all.split(';').filter_map(|p| p.trim().split_once('=')).find(|(k, v)| *k == name && !v.is_empty());
        if let Some((_, v)) = hit {
            return percent_decode(v);
        }
    }
    String::new()
}

fn percent_decode(s: &str) -> String {
    let form = format!("v={}", s.replace('+', "%2B").replace('&', "%26"));
    url::form_urlencoded::parse(form.as_bytes()).next().map(|(_, v)| v.into_owned()).unwrap_or_default()
}

pub fn is_api(path: &str) -> bool {
    path.starts_with("/api/") || path.starts_with("/ws") || path == "/mcp" || path.starts_with("/openapi")
}

/// Answered for anybody, signed in or not: signing in itself.
pub fn is_public(method: &Method, path: &str) -> bool {
    match *method {
        Method::POST => {
            ["/api/auth/login", "/api/auth/invite", "/api/auth/logout", "/api/auth/passkey/options", "/api/auth/passkey/verify"]
                .contains(&path)
        }
        // a sign-in plugin's two routes: the way to its provider and the way back
        Method::GET | Method::HEAD => path.strip_prefix("/api/auth/signin/").is_some_and(|r| {
            let id = r.strip_suffix("/callback").unwrap_or(r);
            let ok = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
            id.len() <= 40 && id.bytes().next().is_some_and(ok) && id.bytes().all(|b| ok(b) || b == b'-')
        }),
        _ => false,
    }
}

/// What a login that waits for approval may still call.
fn while_waiting(method: &Method, path: &str) -> bool {
    match *method {
        Method::GET | Method::HEAD => path == "/api/me",
        Method::POST => path == "/api/auth/logout",
        _ => false,
    }
}

/// An owner's door: an admin who is nobody of users.json.
fn owner(id: &str, name: &str, how: How) -> Door {
    Door::In(Some(Box::new(Who {
        id: id.into(),
        login: id.into(),
        name: name.into(),
        role: Role::Admin,
        how,
        session: None,
        user: None,
        pass: None,
    })))
}
/// What the Authorization header holds, without its "Bearer"; "" when there is none. Two of them, or one that is no text,
/// are no key of anybody.
fn bearer(h: &HeaderMap) -> Result<String, ()> {
    let mut all = h.get_all("authorization").iter();
    let Some(first) = all.next() else { return Ok(String::new()) };
    if all.next().is_some() {
        return Err(());
    }
    let v = first.to_str().map_err(drop)?.trim();
    let key = match v.get(..6).filter(|w| w.eq_ignore_ascii_case("bearer")) {
        Some(_) => v[6..].strip_prefix(char::is_whitespace).unwrap_or_default().trim(),
        None => v,
    };
    if key.is_empty() && !v.is_empty() { Err(()) } else { Ok(key.into()) }
}

pub fn identify(app: &App, method: &Method, uri: &Uri, h: &HeaderMap, ip: &str) -> Door {
    let path = uri.path();
    // the same refusal for a program (JSON) and for a person (a page)
    let refuse = |f: Fail, page: &dyn Fn() -> Response| Door::Answer(if is_api(path) { f.into_response() } else { page() });
    let sign_in = || pages::page(401, "Sign in", &pages::sign_in(app));

    // 1. a person, by API token or by sign-in cookie
    let wrong = || Door::Answer(Fail::new(401, WRONG_KEY).into_response());
    let Ok(key) = bearer(h) else { return wrong() };
    if key.starts_with("pbt_") {
        if !signin::open(app, Way::Token) {
            let words = format!("{}: pair this device instead (purrbot pair)", signin::closed(app, Way::Token));
            return Door::Answer(Fail::new(401, words).into_response());
        }
        return match users::of_token(app, &key) {
            Some(u) => Door::In(Some(Box::new(u.as_who(How::Token, None)))),
            None => Door::Answer(Fail::new(401, "that API token is not valid (revoked, or its user is blocked)").into_response()),
        };
    }
    // both only from this computer itself: neither leaves it, so one that comes from elsewhere was stolen
    let here = !pair::is_remote(h, ip) && pair::is_own_name(h);
    if key.starts_with(pass::PREFIX) {
        return match app.passes.find(&key).filter(|_| here) {
            Some(p) => Door::In(Some(Box::new(p.as_who()))),
            None => {
                Door::Answer(Fail::new(401, "that pass is over: the turn, the terminal or the plugin it was for has ended").into_response())
            }
        };
    }
    if app.settings.fenced && here && !key.is_empty() && pair::is_owner(app, &key) {
        return Door::In(Some(Box::new(Who::local())));
    }
    let token = match pair::token(app, false) {
        Ok(t) => t,
        Err(e) => return Door::Answer(Fail::new(500, format!("could not keep the pairing token: {e}")).into_response()),
    };
    // any other Authorization is wrong, never "nobody, so this computer": a wrong Bearer beside a person's cookie, sent
    // again to 127.0.0.1, must not be an admin
    if !key.is_empty() && !same(&key, &token) {
        return wrong();
    }
    let sid = cookie(h, "purrbot_user");
    if !sid.is_empty() {
        // a cookie made a way the sign-in mode has closed since (a password, under "no password") is over too
        if let Some((u, how)) = users::of_session(app, &sid).filter(|(_, how)| signin::open(app, signin::of_session(*how))) {
            return Door::In(Some(Box::new(u.as_who(How::Session, Some(how)))));
        }
        if !is_public(method, path) {
            let Door::Answer(mut r) = refuse(Fail::new(401, "signed out: sign in again"), &sign_in) else { return wrong() };
            r.headers_mut().insert(SET_COOKIE, HeaderValue::from_static(NO_SESSION_COOKIE));
            return Door::Answer(r);
        }
    }

    // 2. the pairing token: the key to everything
    let query: Vec<(String, String)> = url::form_urlencoded::parse(uri.query().unwrap_or_default().as_bytes()).into_owned().collect();
    let asked = |k: &str| query.iter().find(|(x, _)| x == k).map(|(_, v)| v.as_str());
    if asked("pair").is_some_and(|q| same(q, &token)) {
        let set = format!("purrbot_pair={token}; Path=/; Max-Age=31536000; HttpOnly; Secure; SameSite=Lax");
        return Door::Answer((StatusCode::FOUND, [("location", without_pair(path, &query)), ("set-cookie", set)]).into_response());
    }
    if same(&key, &token) || same(&cookie(h, "purrbot_pair"), &token) {
        return owner("pair", "Paired device", How::Pair);
    }

    // 3. this computer
    if here && !app.settings.fenced {
        return Door::In(Some(Box::new(Who::local())));
    }
    if here && matches!(*method, Method::GET | Method::HEAD) && path == "/api/working" {
        return Door::Answer(axum::Json(json!([])).into_response());
    }

    // 4. the tailnet owner, in every mode, with the tailnet sign-in plugin on or off
    if let Some(login) = pair::tailnet_trusted(app, h, ip) {
        return owner(&login, &login, How::Tailnet);
    }
    //    then a login that a proxy sign-in which is on vouches for: that person, or the waiting page
    for proxy in signin::outside(app).proxies(app).iter().filter_map(|p| signin_proxy::of(p)) {
        let Some(login) = (proxy.login)(app, h, ip) else { continue };
        if !signin::open(app, proxy.way) {
            if is_public(method, path) {
                return Door::In(None);
            }
            return refuse(Fail::new(403, format!("{}: only its owner gets in", signin::closed(app, proxy.way))), &|| {
                let words = format!("<p>This purrclaws is for its owner only, and <b>{}</b> is not its owner.</p>", pages::esc(&login));
                pages::page(403, "Owner only", &words)
            });
        }
        let u = match (proxy.user)(app, &login) {
            Ok(Some(u)) => u,
            Ok(None) => {
                return refuse(Fail::new(429, "too many logins wait for approval: ask the admin"), &|| {
                    pages::page(429, "Try later", "<p>Too many people are waiting for approval here. Ask the admin.</p>")
                });
            }
            Err(f) => return Door::Answer(f.into_response()),
        };
        let may = u.status == Status::Approved || u.status == Status::Pending && while_waiting(method, path);
        if may {
            return Door::In(Some(Box::new(u.as_who(proxy.how, None))));
        }
        if is_public(method, path) {
            return Door::In(None);
        }
        let blocked = u.status == Status::Blocked;
        let words = if blocked { "blocked: ask the admin" } else { "waiting for approval" };
        return refuse(Fail::new(403, words).with("status", json!(u.status)), &|| {
            if blocked {
                let words = format!("<p>{} may not use this purrclaws. Ask its admin.</p>", pages::esc(&u.login));
                pages::page(403, "Not allowed", &words)
            } else {
                pages::page(403, "Waiting for approval", &pages::waiting(&u.login))
            }
        });
    }

    // 5. signing in
    if is_public(method, path) {
        return Door::In(None);
    }
    if let Some(inv) = asked("invite").filter(|i| !i.is_empty() && !is_api(path)) {
        if !signin::open(app, Way::Invite) {
            let words = format!("<p>{}. Ask the admin how to get in.</p>", pages::esc(&signin::closed(app, Way::Invite)));
            return Door::Answer(pages::page(403, "Invite links are off", &words));
        }
        return Door::Answer(match users::invited(app, inv) {
            Some(u) => pages::page(200, "Set your password", &pages::set_password(&u.name, &u.login)),
            None => pages::page(410, "Link not valid", "<p>This invite link is used or too old. Ask the admin for a new one.</p>"),
        });
    }

    // 6. nobody yet
    let words = if here {
        "this server takes no command for its owner (docs/security.md). Inside a chat `purrbot send` and the hub work; for the rest: docker compose exec purrclaws purrbot"
    } else {
        "not paired: run `purrbot pair` on the computer, or sign in"
    };
    refuse(Fail::new(401, words), &sign_in)
}

const WRONG_KEY: &str = "that Authorization is not valid: send a purrbot API token (Bearer pbt_...) or the pair token";

/// The same address without its pairing token. Never the start of another address: "//evil.example" is one.
fn without_pair(path: &str, query: &[(String, String)]) -> String {
    let rest = url::form_urlencoded::Serializer::new(String::new()).extend_pairs(query.iter().filter(|(k, _)| k != "pair")).finish();
    let path = format!("/{}", path.trim_start_matches(['/', '\\']));
    if rest.is_empty() { path } else { format!("{path}?{rest}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cookies() {
        let mut h = HeaderMap::new();
        h.insert("cookie", "a=1; purrbot_pair=x%2By+z&w; b=2; empty=; empty=later".parse().unwrap());
        assert_eq!(cookie(&h, "purrbot_pair"), "x+y+z&w");
        assert_eq!(cookie(&h, "pair"), "");
        assert_eq!(cookie(&h, "empty"), "later");
        h.append("cookie", HeaderValue::from_bytes(b"\xff=1; odd=\xff").unwrap());
        assert!(!cookie(&h, "odd").is_empty(), "a cookie that is no text is still there");
        h.insert("cookie", "purrbot_user=%zz".parse().unwrap());
        assert!(!cookie(&h, "purrbot_user").is_empty());
    }

    #[test]
    fn keys() {
        let b = |v: &str| bearer(&HeaderMap::from_iter([(axum::http::header::AUTHORIZATION, v.parse().unwrap())]));
        assert_eq!(b("Bearer abc"), Ok("abc".into()));
        assert_eq!(b("bearer \t abc "), Ok("abc".into()));
        assert_eq!(b("pbt_x"), Ok("pbt_x".into()));
        assert_eq!(b("Basic YTpi"), Ok("Basic YTpi".into()), "it matches no key");
        for bad in ["Bearer", "Bearer ", "Bearerabc"] {
            assert_eq!(b(bad), Err(()), "{bad}");
        }
        assert_eq!(bearer(&HeaderMap::new()), Ok(String::new()));
        let mut two = HeaderMap::new();
        two.append("authorization", "Bearer a".parse().unwrap());
        two.append("authorization", "Bearer b".parse().unwrap());
        assert_eq!(bearer(&two), Err(()));
        two.insert("authorization", HeaderValue::from_bytes(b"Bearer \xff").unwrap());
        assert_eq!(bearer(&two), Err(()));
    }

    #[test]
    fn only_signing_in_is_public() {
        assert!(is_public(&Method::POST, "/api/auth/login"));
        assert!(is_public(&Method::GET, "/api/auth/signin/google/callback"));
        for no in [
            "/api/auth/signin/../config",
            "/api/auth/signin/%2e%2e/config",
            "/api/auth/signin/-x",
            "/api/auth/signin/",
            "/api/auth/signin//callback",
            "/api/auth/signin/a/b",
            "/api/auth/login",
            "/api/config",
        ] {
            assert!(!is_public(&Method::GET, no), "{no}");
        }
        assert!(!is_public(&Method::PUT, "/api/auth/login") && !is_public(&Method::POST, "/api/auth/login/"));
    }

    #[test]
    fn a_paired_link_leads_nowhere_else() {
        let q = |s: &str| url::form_urlencoded::parse(s.as_bytes()).into_owned().collect::<Vec<_>>();
        assert_eq!(without_pair("/x", &q("a=1&pair=t&b=c%20d")), "/x?a=1&b=c+d");
        assert_eq!(without_pair("//evil.example/", &q("pair=t")), "/evil.example/");
        assert_eq!(without_pair("/\\evil.example/", &q("pair=t")), "/evil.example/");
    }
}
