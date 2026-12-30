//! The front door: who is this, or the page to show instead. The shell calls [`identify`] for every request.
//!
//!   1. a personal API token (`Bearer pbt_...`) or a sign-in cookie (`purrbot_user`): that person, also from this computer
//!   2. a `?pair=<token>` link, the pair cookie or `Bearer <pair token>`: admin
//!   3. this computer (loopback, no proxy headers): admin
//!   4. a tailnet login through `tailscale serve` (never through Cloudflare): the owner is admin; any other login only
//!      while a proxy sign-in plugin vouches for it
//!   5. the sign-in routes answer anyone; an `?invite=` link shows the set-password page
//!   6. anything else: the sign-in page (HTML) or 401 `{ error }` (API)
//!
//! A wrong or revoked token is a 401 even from this computer: a client that sends one meant to be someone.

use axum::http::{HeaderMap, Method, Uri};
use axum::response::Response;

use super::Fail;
use super::pair::{self, header, same};
use super::who::{How, Role, Who};
use crate::App;

/// Come in (as somebody, or as nobody on a public route), or this answer instead.
pub enum Door {
    In(Option<Box<Who>>),
    Answer(Response),
}

pub fn cookie(h: &HeaderMap, name: &str) -> String {
    h.get_all("cookie")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|p| p.trim().split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| percent_decode(v))
        .unwrap_or_default()
}

fn percent_decode(s: &str) -> String {
    url::form_urlencoded::parse(format!("v={}", s.replace('+', "%2B")).as_bytes()).next().map(|(_, v)| v.into_owned()).unwrap_or_default()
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
        Method::GET | Method::HEAD => path.strip_prefix("/api/auth/signin/").is_some_and(|r| {
            let id = r.strip_suffix("/callback").unwrap_or(r);
            !id.is_empty() && id.len() <= 40 && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        }),
        _ => false,
    }
}

pub fn identify(app: &App, method: &Method, uri: &Uri, h: &HeaderMap, ip: &str) -> Door {
    use axum::response::IntoResponse;
    let refuse = |f: Fail| Door::Answer(f.into_response());
    let token = match pair::token(app, false) {
        Ok(t) => t,
        Err(e) => return refuse(Fail::new(500, format!("could not keep the pairing token: {e}"))),
    };
    // any Authorization that is not the pairing token is wrong, never "nobody, so this computer"
    let authz = header(h, "authorization");
    let bearer =
        if authz.len() > 7 && authz.is_char_boundary(7) && authz[..7].eq_ignore_ascii_case("bearer ") { authz[7..].trim() } else { "" };
    if !authz.is_empty() && !same(bearer, &token) {
        return refuse(Fail::new(401, "that Authorization is not valid: send a purrbot API token (Bearer pbt_...) or the pair token"));
    }
    let query: Vec<(String, String)> = url::form_urlencoded::parse(uri.query().unwrap_or_default().as_bytes()).into_owned().collect();
    if let Some((_, q)) = query.iter().find(|(k, _)| k == "pair")
        && same(q, &token)
    {
        let rest: String =
            url::form_urlencoded::Serializer::new(String::new()).extend_pairs(query.iter().filter(|(k, _)| k != "pair")).finish();
        let to = if rest.is_empty() { uri.path().to_string() } else { format!("{}?{rest}", uri.path()) };
        let set = format!("purrbot_pair={token}; Path=/; Max-Age=31536000; HttpOnly; Secure; SameSite=Lax");
        return Door::Answer((axum::http::StatusCode::FOUND, [("location", to), ("set-cookie", set)]).into_response());
    }
    if same(bearer, &token) || same(&cookie(h, "purrbot_pair"), &token) {
        return Door::In(Some(Box::new(Who {
            id: "pair".into(),
            login: "pair".into(),
            name: "Paired device".into(),
            role: Role::Admin,
            how: How::Pair,
            session: None,
            user: None,
        })));
    }
    if !pair::is_remote(h, ip) {
        return Door::In(Some(Box::new(Who::local())));
    }
    if !pair::via_cloudflare(h)
        && let Some(login) = pair::tailnet_trusted(app, h)
    {
        return Door::In(Some(Box::new(Who {
            id: login.clone(),
            login: login.clone(),
            name: login,
            role: Role::Admin,
            how: How::Tailnet,
            session: None,
            user: None,
        })));
    }
    if is_public(method, uri.path()) {
        return Door::In(None);
    }
    refuse(Fail::new(401, "not paired: run `purrbot pair` on the computer, or sign in"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cookies() {
        let mut h = HeaderMap::new();
        h.insert("cookie", "a=1; purrbot_pair=x%2By+z; b=2".parse().unwrap());
        assert_eq!(cookie(&h, "purrbot_pair"), "x+y+z");
        assert_eq!(cookie(&h, "pair"), "");
    }

    #[test]
    fn only_signing_in_is_public() {
        assert!(is_public(&Method::POST, "/api/auth/login"));
        assert!(is_public(&Method::GET, "/api/auth/signin/google/callback"));
        assert!(!is_public(&Method::GET, "/api/auth/signin/../config"));
        assert!(!is_public(&Method::GET, "/api/auth/login"));
        assert!(!is_public(&Method::GET, "/api/config"));
    }
}
