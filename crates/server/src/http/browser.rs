//! What a browser may do here. The person in front of it is let in by their computer, their tailnet or a cookie, and a
//! browser brings those along for whatever page asks. So every request that comes from a page has to come from ours:
//!
//!   - its `Origin` is this address, or a site the owner allows (`PURRBOT_SITES`): [`same_origin`];
//!   - a request without one (a picture, a script, a frame) says by `Sec-Fetch-Site` that another page asked: [`other_page`];
//!   - no form sends an action, not even one on our own page: it could stand in a message somebody wrote ([`sent_by_a_form`]).
//!
//! And what our pages may load, run and be put into: [`with_headers`].

use axum::http::header::{
    CONTENT_SECURITY_POLICY, CONTENT_TYPE, HOST, HeaderName, ORIGIN, REFERER, REFERRER_POLICY, X_CONTENT_TYPE_OPTIONS, X_FRAME_OPTIONS,
};
use axum::http::{HeaderMap, HeaderValue, Method};
use axum::response::Response;

use super::pair::header;
use crate::App;

fn loopback(host: Option<&str>) -> bool {
    matches!(host, Some("127.0.0.1" | "localhost" | "[::1]"))
}

/// Is this page's address the one that was asked? Its names on this computer (`localhost`, `127.0.0.1`) are one, but another
/// port there is another program: its page, or what it shows of somebody else's, drives nothing here.
fn is_our_address(page: &url::Url, h: &HeaderMap) -> bool {
    [HOST.as_str(), "x-forwarded-host"].iter().map(|k| header(h, k)).filter(|a| !a.is_empty()).any(|asked| {
        let Ok(asked) = url::Url::parse(&format!("{}://{asked}", page.scheme())) else { return false };
        let same = asked.host_str() == page.host_str() || loopback(asked.host_str()) && loopback(page.host_str());
        same && asked.port_or_known_default() == page.port_or_known_default()
    })
}

/// Only pages served from this address (or an allowed site) may drive the API. A WebSocket has no CORS, so without this
/// any website open in the browser could type into a terminal.
pub fn same_origin(app: &App, h: &HeaderMap) -> bool {
    let mut all = h.get_all(ORIGIN).iter();
    let Some(origin) = all.next() else { return true }; // curl and other programs
    let (Ok(origin), None) = (origin.to_str(), all.next()) else { return false };
    app.settings.sites.iter().any(|s| s == origin) || url::Url::parse(origin).is_ok_and(|page| is_our_address(&page, h))
}

/// Does a page that is not ours ask, without saying so in an `Origin`? A picture, a script or a frame of any website is
/// fetched with this computer's rights: that page sees whether it is there, and how large. A link that somebody follows is no
/// such thing (the page they come from never sees the answer), and a provider's way back is one.
pub fn other_page(app: &App, h: &HeaderMap) -> bool {
    if h.contains_key(ORIGIN) || !matches!(header(h, "sec-fetch-site"), "cross-site" | "same-site") {
        return false;
    }
    let from_site =
        || url::Url::parse(header(h, REFERER.as_str())).is_ok_and(|p| app.settings.sites.contains(&p.origin().ascii_serialization()));
    header(h, "sec-fetch-dest") != "document" && !from_site()
}

/// Is this action a form's, and not a script's? No page of ours sends one: they all ask with fetch(). `json`: the route takes
/// JSON, which a form can imitate only as one of its own kinds (a browser that says no `Sec-Fetch-Mode` is known by that).
pub fn sent_by_a_form(method: &Method, h: &HeaderMap, json: bool) -> bool {
    const KINDS: [&str; 3] = ["application/x-www-form-urlencoded", "multipart/form-data", "text/plain"];
    let kind = header(h, CONTENT_TYPE.as_str()).split(';').next().unwrap_or_default().trim().to_lowercase();
    !matches!(*method, Method::GET | Method::HEAD)
        && (header(h, "sec-fetch-mode") == "navigate" || json && h.contains_key(ORIGIN) && KINDS.contains(&kind.as_str()))
}

/// The app: its own files and nothing else. Pictures also from memory (a paste, a QR code), styles also in the page (React
/// writes them), WebAssembly for the terminal's screen. No form is ever sent, nobody frames it.
const APP: &str = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; \
     font-src 'self' data:; connect-src 'self' data:; worker-src 'self' blob:; object-src 'none'; base-uri 'none'; form-action 'none'; \
     frame-ancestors 'none'";

/// What every answer says to the browser that gets it. A route that has a stricter word of its own (a picture) keeps it.
pub fn with_headers(app: &App, mut r: Response) -> Response {
    let page = r.headers().get(CONTENT_TYPE).is_some_and(|t| t.as_bytes().starts_with(b"text/html"));
    let h = r.headers_mut();
    let mut say = |name: HeaderName, value: &'static str| {
        if !h.contains_key(&name) {
            h.insert(name, HeaderValue::from_static(value));
        }
    };
    say(X_CONTENT_TYPE_OPTIONS, "nosniff"); // a file is what we say it is
    say(REFERRER_POLICY, "same-origin"); // a chat's address, or an invite's, is not told to the site a link leads to
    // a site the owner allows shows pictures of this server
    if app.settings.sites.is_empty() {
        say(HeaderName::from_static("cross-origin-resource-policy"), "same-origin");
    }
    if page {
        say(CONTENT_SECURITY_POLICY, APP);
        say(X_FRAME_OPTIONS, "DENY");
        say(HeaderName::from_static("cross-origin-opener-policy"), "same-origin");
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(kv: &[(&'static str, &str)]) -> HeaderMap {
        kv.iter().map(|(k, v)| (HeaderName::from_static(k), v.parse().unwrap())).collect()
    }

    #[test]
    fn whose_page_asks() {
        let d = crate::tempdir::Dir::new();
        let mut s = crate::Settings::for_test(d.path());
        s.sites = vec!["https://site.example".into()];
        let app = App::for_test_with(s);
        let ok = |origin: &str, host: &str| same_origin(&app, &h(&[("origin", origin), ("host", host)]));
        assert!(same_origin(&app, &h(&[("host", "x")])), "a program");
        for (origin, host) in [
            ("http://127.0.0.1:4747", "127.0.0.1:4747"),
            ("http://localhost:4747", "127.0.0.1:4747"),
            ("http://[::1]:4747", "localhost:4747"),
            ("http://localhost", "localhost"),
            ("https://box.example.ts.net", "box.example.ts.net"),
            ("https://box.example.ts.net", "box.example.ts.net:443"),
            ("https://box.example.ts.net:8443", "Box.example.ts.net:8443"),
            ("https://site.example", "127.0.0.1:4747"),
        ] {
            assert!(ok(origin, host), "{origin} asks {host}");
        }
        for (origin, host) in [
            ("http://localhost:3000", "localhost:4747"),
            ("http://127.0.0.1", "127.0.0.1:4747"),
            ("http://localhost:4747", "box.example.ts.net"),
            ("https://other.example.ts.net", "box.example.ts.net"),
            ("https://box.example.ts.net:8443", "box.example.ts.net"),
            ("https://site.example.evil.example", "127.0.0.1:4747"),
            ("https://site.example:8443", "127.0.0.1:4747"),
            ("null", "127.0.0.1:4747"),
            ("", ""),
            ("file://", "127.0.0.1:4747"),
        ] {
            assert!(!ok(origin, host), "{origin} asks {host}");
        }
        let forwarded = h(&[("origin", "https://purr.example"), ("host", "127.0.0.1:4747"), ("x-forwarded-host", "purr.example")]);
        assert!(same_origin(&app, &forwarded));
        let mut two = h(&[("origin", "http://localhost:4747"), ("host", "localhost:4747")]);
        two.append("origin", "https://evil.example".parse().unwrap());
        assert!(!same_origin(&app, &two));
    }

    #[test]
    fn a_page_that_does_not_say_who_it_is() {
        let d = crate::tempdir::Dir::new();
        let mut s = crate::Settings::for_test(d.path());
        s.sites = vec!["https://site.example".into()];
        let app = App::for_test_with(s);
        let other = |kv: &[(&'static str, &str)]| other_page(&app, &h(kv));
        assert!(other(&[("sec-fetch-site", "cross-site"), ("sec-fetch-dest", "image")]));
        assert!(other(&[("sec-fetch-site", "same-site"), ("sec-fetch-dest", "iframe"), ("referer", "https://site.example.evil.example/")]));
        assert!(!other(&[("sec-fetch-site", "cross-site"), ("sec-fetch-dest", "document")]), "a link");
        assert!(!other(&[("sec-fetch-site", "cross-site"), ("sec-fetch-dest", "image"), ("referer", "https://site.example/")]));
        assert!(!other(&[("sec-fetch-site", "same-origin"), ("sec-fetch-dest", "image")]) && !other(&[]));
        assert!(!other(&[("sec-fetch-site", "cross-site"), ("origin", "https://site.example")]), "its Origin decides");
    }

    #[test]
    fn a_form_is_no_script() {
        let form = |m: &Method, kv: &[(&'static str, &str)], json| sent_by_a_form(m, &h(kv), json);
        let page = ("origin", "http://localhost:4747");
        assert!(form(&Method::POST, &[page, ("content-type", "text/plain")], true));
        assert!(form(&Method::POST, &[page, ("content-type", "Multipart/Form-Data; boundary=x")], true));
        assert!(form(&Method::POST, &[("sec-fetch-mode", "navigate")], false), "an upload too");
        assert!(!form(&Method::POST, &[page, ("content-type", "text/plain"), ("sec-fetch-mode", "cors")], false), "a text file");
        assert!(!form(&Method::POST, &[page, ("content-type", "application/json;charset=utf-8")], true));
        assert!(!form(&Method::POST, &[page], true), "no body");
        assert!(!form(&Method::POST, &[("content-type", "application/x-www-form-urlencoded")], true), "curl -d");
        assert!(!form(&Method::GET, &[("sec-fetch-mode", "navigate")], true));
    }
}
