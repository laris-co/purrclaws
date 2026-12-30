//! This machine on its tailnet, asked over tailscaled's local API: its socket, no `tailscale` program. Who owns this node,
//! and at which https address `tailscale serve` hands requests to this server. No socket: no tailnet. The Tailscale app of
//! a Mac has no socket; it answers the same questions on a port ([`APP`]).
//!
//! Answers are kept for a moment. [`owner`] is read on every request, so it only looks at what is known; the shell calls
//! [`refresh`] first when a request brings a tailnet login.

use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::body::{Body, to_bytes};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use hyper_util::rt::TokioIo;
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWrite};

use crate::App;

/// How long the owner counts once known. "None" is asked again soon: tailscale may just be starting, and a new
/// `tailscale serve` should show at once.
const KEEP: Duration = Duration::from_secs(60);
const SOON: Duration = Duration::from_secs(5);
/// The largest answer that is read: a status names every machine of the tailnet.
const MAX: usize = 32 * 1024 * 1024;
const WAIT: Duration = Duration::from_secs(4);

/// An answer and until when it is good.
#[derive(Default)]
struct Kept(Mutex<Option<(Instant, Option<String>)>>);
impl Kept {
    fn last(&self) -> Option<(Instant, Option<String>)> {
        self.0.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }
    fn good(&self) -> Option<Option<String>> {
        self.last().filter(|(until, _)| Instant::now() < *until).map(|(_, v)| v)
    }
    fn set(&self, v: Option<String>, good: Duration) {
        *self.0.lock().unwrap_or_else(|p| p.into_inner()) = Some((Instant::now() + good, v));
    }
}

#[derive(Default)]
pub struct Tailnet {
    owner: Kept,
    served: Kept,
    /// one question at a time: the others wait for its answer
    asking: tokio::sync::Mutex<()>,
}

impl Tailnet {
    /// What was asked is old from now on.
    pub fn ask_again(&self) {
        for k in [&self.owner, &self.served] {
            if let Some((_, v)) = k.last() {
                k.set(v, Duration::ZERO);
            }
        }
    }
}

/// Where the Tailscale app of a Mac says how to ask it (the one from tailscale.com; the App Store's keeps that to itself).
const APP: &str = "/Library/Tailscale";

/// One GET of tailscaled's local API, `/localapi/v0/<path>`. `None`: no socket, no answer in time, or a refusal.
pub async fn local_api(app: &App, path: &str) -> Option<Value> {
    let sockets = match app.env.var("TS_SOCKET") {
        Some(s) => vec![s],
        // Linux; the open source tailscaled on macOS
        None => vec!["/var/run/tailscale/tailscaled.sock".into(), "/var/run/tailscaled.socket".into()],
    };
    for s in sockets {
        if let Ok(io) = tokio::net::UnixStream::connect(&s).await {
            return tokio::time::timeout(app.settings.limit(WAIT), ask(io, path, None)).await.ok()?;
        }
    }
    if app.env.var("TS_SOCKET").is_some() {
        return None;
    }
    tokio::time::timeout(app.settings.limit(WAIT), ask_the_app(Path::new(APP), path)).await.ok()?
}
/// `ipnport` is a link whose target is the port; the password lies beside it. The one for reading is enough here, and
/// every user of the Mac may read it.
async fn ask_the_app(dir: &Path, path: &str) -> Option<Value> {
    let port: u16 = tokio::fs::read_link(dir.join("ipnport")).await.ok()?.to_str()?.parse().ok()?;
    let word = match tokio::fs::read_to_string(dir.join(format!("sameuserproof-ro-{port}"))).await {
        Ok(w) => w,
        // an older app has one password for everything, for admins of the Mac
        Err(_) => tokio::fs::read_to_string(dir.join(format!("sameuserproof-{port}"))).await.ok()?,
    };
    let io = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.ok()?;
    ask(io, path, Some(format!("Basic {}", STANDARD.encode(format!(":{}", word.trim()))))).await
}
async fn ask(io: impl AsyncRead + AsyncWrite + Unpin + Send + 'static, path: &str, login: Option<String>) -> Option<Value> {
    let (mut send, connection) = hyper::client::conn::http1::handshake(TokioIo::new(io)).await.ok()?;
    let connection = tokio::spawn(connection);
    let mut r =
        hyper::Request::get(format!("/localapi/v0/{path}")).header("host", "local-tailscaled.sock").header("sec-tailscale", "localapi");
    if let Some(l) = login {
        r = r.header("authorization", l);
    }
    let r = r.body(Body::empty()).ok()?;
    let bytes = match send.send_request(r).await {
        Ok(r) if r.status().is_success() => to_bytes(Body::new(r.into_body()), MAX).await.ok(),
        _ => None,
    };
    connection.abort();
    serde_json::from_slice(&bytes?).ok()
}

/// The login that owns this machine's tailnet node, lower case; `None` without tailscale. From memory: [`refresh`] asks.
pub fn owner(app: &App) -> Option<String> {
    app.tailnet.owner.last().and_then(|(_, o)| o)
}

/// Ask who owns this node, unless that was asked a moment ago. When tailscaled does not answer, what it said last holds:
/// one slow answer must not turn the owner into a stranger who waits for approval.
pub async fn refresh(app: &App) {
    let t = &app.tailnet;
    if t.owner.good().is_some() {
        return;
    }
    let _one = t.asking.lock().await;
    if t.owner.good().is_none() {
        let (o, good) = match local_api(app, "status?peers=false").await.map(|s| owner_in(&s)) {
            Some(Some(o)) => (Some(o), KEEP),
            Some(None) => (None, SOON),
            None => (owner(app), SOON),
        };
        t.owner.set(o, good);
    }
}
fn owner_in(status: &Value) -> Option<String> {
    let id = match &status["Self"]["UserID"] {
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        _ => return None,
    };
    status["User"][&id]["LoginName"].as_str().map(|l| l.trim().to_lowercase()).filter(|l| !l.is_empty())
}

/// The https address other devices reach this server at: `PURRBOT_PAIR_BASE`, else the one given on the page, else the `tailscale serve` entry that hands
/// its requests to this port. `None`: not served on the tailnet yet.
pub async fn served_base(app: &App) -> Option<String> {
    if let Some(b) = given_base(app) {
        return Some(b);
    }
    let t = &app.tailnet;
    if let Some(b) = t.served.good() {
        return b;
    }
    let _one = t.asking.lock().await;
    if let Some(b) = t.served.good() {
        return b;
    }
    let b = local_api(app, "serve-config").await.and_then(|c| base_in(&c, app.port()));
    t.served.set(b.clone(), SOON);
    b
}
/// The one a person gave, in `.env` or on the page.
pub fn given_base(app: &App) -> Option<String> {
    app.settings.pair_base.clone().or_else(|| super::pair::saved_base(app))
}
fn base_in(config: &Value, port: u16) -> Option<String> {
    let ours = [format!("http://127.0.0.1:{port}"), format!("http://localhost:{port}")];
    config["Web"].as_object()?.iter().find_map(|(at, web)| {
        let hit = web["Handlers"].as_object()?.values().any(|h| h["Proxy"].as_str().is_some_and(|p| ours.iter().any(|o| o == p)));
        hit.then(|| format!("https://{}", at.strip_suffix(":443").unwrap_or(at)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_owner_is_the_login_of_this_node() {
        let s = json!({ "Self": { "UserID": 42 }, "User": { "42": { "ID": 42, "LoginName": "Ann@Example.com" }, "7": { "LoginName": "bob@example.com" } } });
        assert_eq!(owner_in(&s).as_deref(), Some("ann@example.com"));
        for none in [
            json!({}),
            json!({ "Self": { "UserID": 8 }, "User": {} }),
            json!({ "Self": { "UserID": 7 }, "User": { "7": { "LoginName": " " } } }),
        ] {
            assert_eq!(owner_in(&none), None);
        }
    }

    #[tokio::test]
    async fn the_app_of_a_mac_is_asked_on_its_port() {
        use axum::http::{HeaderMap, StatusCode};
        let answer = |h: HeaderMap| async move {
            // ":word for reading"
            let ok = h.get("authorization").is_some_and(|a| a == "Basic OndvcmQgZm9yIHJlYWRpbmc=") && h.contains_key("sec-tailscale");
            if ok { Ok(axum::Json(json!({ "BackendState": "Running" }))) } else { Err(StatusCode::FORBIDDEN) }
        };
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(l, axum::Router::new().route("/localapi/v0/status", axum::routing::get(answer))).await });
        let d = crate::tempdir::Dir::new();
        assert_eq!(ask_the_app(d.path(), "status").await, None, "no app");
        std::os::unix::fs::symlink(port.to_string(), d.path().join("ipnport")).unwrap();
        std::fs::write(d.path().join(format!("sameuserproof-{port}")), "another word\n").unwrap();
        assert_eq!(ask_the_app(d.path(), "status").await, None, "refused");
        std::fs::write(d.path().join(format!("sameuserproof-ro-{port}")), "word for reading\n").unwrap();
        assert_eq!(ask_the_app(d.path(), "status").await.unwrap()["BackendState"], "Running");
    }

    #[test]
    fn the_served_address_is_the_one_that_ends_at_this_port() {
        let c = json!({ "TCP": { "443": { "HTTPS": true } }, "Web": {
            "box.example.net:8443": { "Handlers": { "/": { "Proxy": "http://127.0.0.1:4747" } } },
            "box.example.net:443": { "Handlers": { "/": { "Path": "/srv" }, "/x": { "Proxy": "http://localhost:4000" } } },
        } });
        assert_eq!(base_in(&c, 4747).as_deref(), Some("https://box.example.net:8443"));
        assert_eq!(base_in(&c, 4000).as_deref(), Some("https://box.example.net"));
        assert_eq!(base_in(&c, 474), None);
        assert_eq!(base_in(&json!({}), 4747), None);
    }
}
