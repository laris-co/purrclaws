//! The other purrclaws (and purrbot) servers of this machine's tailnet. tailscaled says over its local socket which
//! machines are online; every one of them is then asked at its https address (tailscale serve): this server's own
//! convention (port + 1), the default one, 443, and every address in `PURRBOT_PEERS`. This machine is tried too, for
//! another server on it; the address that leads back to this server is left out.
//!
//! The question carries the asking page's Origin, so each answer says whether that page may use the machine. Names and
//! ports of the tailnet reach the browser only here, at run time.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use futures::StreamExt;
use futures::future::join_all;
use http_body_util::{BodyExt, Empty, Limited};
use hyper_util::rt::TokioIo;
use indexmap::IndexMap;
use serde::Serialize;
use serde_json::Value;
use tokio::net::UnixStream;

use crate::App;

/// The port of a server nobody gave another one.
const DEFAULT_PORT: u16 = 4747;
const KEEP: Duration = Duration::from_secs(15);
const ASK_WAIT: Duration = Duration::from_millis(2500);
const STATUS_WAIT: Duration = Duration::from_secs(4);
const MAX_STATUS: usize = 32 * 1024 * 1024;
/// an answer to /api/info is a few hundred bytes; a machine that sends more is no peer
const MAX_INFO: usize = 256 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    /// usable from the asking page
    Ok,
    /// asks for pairing
    Pair,
    /// that page is not allowed there
    Site,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Peer {
    /// the tailnet's name for the machine
    pub name: String,
    /// the name that server gives itself
    pub machine: Option<String>,
    pub url: String,
    pub state: State,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Tailnet {
    pub online: usize,
    pub peers: Vec<Peer>,
}

/// The last answer, per asking page.
#[derive(Default)]
pub struct Peers {
    kept: Mutex<Option<(Instant, String, Tailnet)>>,
    /// one round of questions at a time: every machine is asked at three ports
    asking: tokio::sync::Mutex<()>,
}

impl Peers {
    fn kept(&self, page: &str) -> Option<Tailnet> {
        let kept = self.kept.lock().unwrap_or_else(|p| p.into_inner());
        kept.as_ref().filter(|(at, o, _)| o == page && at.elapsed() < KEEP).map(|(_, _, v)| v.clone())
    }
}

fn sockets(app: &App) -> Vec<PathBuf> {
    match app.env.var("TS_SOCKET") {
        Some(s) => vec![s.into()],
        None => vec!["/var/run/tailscale/tailscaled.sock".into(), "/var/run/tailscaled.socket".into()],
    }
}

/// GET a path of tailscaled's local API; `None` when nothing (sensible) answers.
async fn local(socket: &Path, path: &str) -> Option<Value> {
    let talk = async {
        let io = TokioIo::new(UnixStream::connect(socket).await.ok()?);
        let (mut to, connection) = hyper::client::conn::http1::handshake(io).await.ok()?;
        let connection = tokio::spawn(connection);
        let ask = hyper::Request::get(path).header("host", "local-tailscaled.sock").body(Empty::<bytes::Bytes>::new()).ok()?;
        let r = to.send_request(ask).await.ok()?;
        let ok = r.status().is_success();
        let body = Limited::new(r.into_body(), MAX_STATUS).collect().await.ok()?.to_bytes();
        connection.abort();
        ok.then(|| serde_json::from_slice(&body).ok()).flatten()
    };
    tokio::time::timeout(STATUS_WAIT, talk).await.ok().flatten()
}

/// What `tailscale status --json` prints; `None` without tailscale.
pub async fn status(app: &App) -> Option<Value> {
    for s in sockets(app) {
        if let Some(v) = local(&s, "/localapi/v0/status").await {
            return Some(v);
        }
    }
    None
}

/// The addresses in `PURRBOT_PEERS`, without the ones that are none.
pub fn listed(app: &App) -> Vec<String> {
    let all = app.env.var("PURRBOT_PEERS").unwrap_or_default();
    all.split(',').map(|u| u.trim().trim_end_matches('/').to_string()).filter(|u| url::Url::parse(u).is_ok_and(|u| u.has_host())).collect()
}

/// `https://box.example:4747` is `box`.
pub(crate) fn first_label(address: &str) -> String {
    let u = url::Url::parse(address).ok();
    u.as_ref().and_then(|u| u.host_str()).and_then(|h| h.split('.').next()).unwrap_or_default().to_lowercase()
}

/// The server in `PURRBOT_PEERS` that runs this machine's bots.
pub fn url_of(app: &App, machine: &str) -> Option<String> {
    listed(app).into_iter().find(|u| first_label(u) == machine)
}

struct Address {
    name: String,
    host: String,
    url: String,
}

fn addresses(status: &Value, own_port: u16, listed: &[String]) -> (usize, Option<String>, Vec<Address>) {
    let dns = |n: &Value| n["DNSName"].as_str().map(|d| d.trim_end_matches('.').to_string()).filter(|d| !d.is_empty());
    let mut ports = vec![own_port.saturating_add(1), DEFAULT_PORT + 1, 443];
    if ports[0] == ports[1] {
        ports.remove(0);
    }
    let online: Vec<&Value> =
        status["Peer"].as_object().into_iter().flat_map(|p| p.values()).filter(|p| p["Online"] == true && dns(p).is_some()).collect();
    let me = &status["Self"];
    let mut out = Vec::new();
    for n in std::iter::once(me).chain(online.iter().copied()) {
        let Some(host) = dns(n) else { continue };
        let name = n["HostName"].as_str().filter(|h| !h.is_empty()).or_else(|| host.split('.').next()).unwrap_or_default().to_string();
        out.extend(ports.iter().map(|&p| Address {
            name: name.clone(),
            host: host.clone(),
            url: if p == 443 { format!("https://{host}") } else { format!("https://{host}:{p}") },
        }));
    }
    for url in listed.iter().filter(|u| u.starts_with("https://")) {
        if out.iter().any(|a| a.url == *url) {
            continue;
        }
        let host = url::Url::parse(url).ok().and_then(|u| u.host_str().map(String::from)).unwrap_or_default();
        out.push(Address { name: first_label(url), host, url: url.clone() });
    }
    (online.len(), dns(me), out)
}

struct Found {
    machine: Option<String>,
    state: State,
    port: Option<u64>,
}

// what an answer to GET /api/info says; `None`: no such server there
fn judge(status: u16, allow_origin: Option<&str>, origin: Option<&str>, body: &Value) -> Option<Found> {
    let error = body["error"].as_str().unwrap_or_default();
    match status {
        401 if error.starts_with("not paired") => return Some(Found { machine: None, state: State::Pair, port: None }),
        403 if error == "origin not allowed" => return Some(Found { machine: None, state: State::Site, port: None }),
        200..=299 => {}
        _ => return None,
    }
    let port = body["port"].as_u64()?;
    body.get("claude")?;
    // an older server knows no hosted sites: it answers, but the page could not read the answer
    let allowed = origin.is_none() || allow_origin == origin;
    let state = if allowed { State::Ok } else { State::Site };
    Some(Found { machine: body["machine"].as_str().map(String::from), state, port: Some(port) })
}

async fn ask(url: &str, origin: Option<&str>) -> Option<Found> {
    static HTTP: OnceLock<Option<reqwest::Client>> = OnceLock::new();
    let http = HTTP
        .get_or_init(|| reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).timeout(ASK_WAIT).build().ok())
        .as_ref()?;
    let mut r = http.get(format!("{url}/api/info"));
    if let Some(o) = origin {
        r = r.header("origin", o);
    }
    let r = r.send().await.ok()?;
    let status = r.status().as_u16();
    let allow = r.headers().get("access-control-allow-origin").and_then(|v| v.to_str().ok()).map(String::from);
    let (mut bytes, mut s) = (Vec::new(), r.bytes_stream());
    while let Some(chunk) = s.next().await {
        bytes.extend_from_slice(&chunk.ok()?);
        if bytes.len() > MAX_INFO {
            return None;
        }
    }
    judge(status, allow.as_deref(), origin, &serde_json::from_slice(&bytes).ok()?)
}

/// One row per machine: its best answer, then the first port in the order asked. This server itself is no peer.
fn best(own: Option<&str>, own_port: u16, answers: Vec<(Address, Option<Found>)>) -> Vec<Peer> {
    let mut rows: IndexMap<String, Peer> = IndexMap::new();
    for (a, found) in answers {
        let Some(f) = found else { continue };
        if own == Some(a.host.as_str()) && f.port == Some(own_port.into()) {
            continue;
        }
        if rows.get(&a.host).is_none_or(|had| f.state < had.state) {
            rows.insert(a.host, Peer { name: a.name, machine: f.machine, url: a.url, state: f.state });
        }
    }
    let mut peers: Vec<Peer> = rows.into_values().collect();
    peers.sort_by_cached_key(|p| (p.state != State::Ok, p.name.to_lowercase()));
    peers
}

/// GET /api/peers. `None`: no tailscale on this machine, or it is stopped.
pub async fn tailnet(app: &App, origin: Option<&str>) -> Option<Tailnet> {
    let page = origin.unwrap_or_default();
    if let Some(v) = app.peers.kept(page) {
        return Some(v);
    }
    let _one = app.peers.asking.lock().await;
    if let Some(v) = app.peers.kept(page) {
        return Some(v);
    }
    let status = status(app).await?;
    if status["BackendState"].as_str().is_some_and(|s| !s.is_empty() && s != "Running") {
        return None;
    }
    let (online, own, all) = addresses(&status, app.port(), &listed(app));
    let answers = join_all(all.into_iter().map(async |a| {
        let f = ask(&a.url, origin).await;
        (a, f)
    }))
    .await;
    let v = Tailnet { online, peers: best(own.as_deref(), app.port(), answers) };
    *app.peers.kept.lock().unwrap_or_else(|p| p.into_inner()) = Some((Instant::now(), page.into(), v.clone()));
    Some(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn machines() -> Value {
        json!({
            "BackendState": "Running",
            "Self": { "DNSName": "alpha.net.example.", "HostName": "alpha", "Online": true },
            "Peer": {
                "k1": { "DNSName": "beta.net.example.", "HostName": "Beta", "Online": true },
                "k2": { "DNSName": "gamma.net.example.", "HostName": "gamma", "Online": false },
                "k3": { "DNSName": "", "HostName": "nameless", "Online": true }
            }
        })
    }

    #[test]
    fn every_online_machine_at_its_ports() {
        let listed = ["https://delta.net.example:9000", "http://plain.example", "https://beta.net.example"].map(String::from);
        let (online, own, a) = addresses(&machines(), 5000, &listed);
        assert_eq!((online, own.as_deref()), (1, Some("alpha.net.example")));
        let urls: Vec<_> = a.iter().map(|a| a.url.trim_start_matches("https://")).collect();
        assert_eq!(
            urls,
            [
                "alpha.net.example:5001",
                "alpha.net.example:4748",
                "alpha.net.example",
                "beta.net.example:5001",
                "beta.net.example:4748",
                "beta.net.example",
                "delta.net.example:9000"
            ]
        );
        assert_eq!(addresses(&machines(), 4747, &[]).2.len(), 4, "its own port is the default one");
    }

    #[test]
    fn what_an_answer_means() {
        let site = Some("https://site.example");
        let info = json!({ "port": 4747, "claude": "thclaws", "machine": "beta" });
        let state = |f: Option<Found>| f.map(|f| f.state);
        assert_eq!(state(judge(200, None, None, &info)), Some(State::Ok));
        assert_eq!(state(judge(200, site, site, &info)), Some(State::Ok));
        assert_eq!(state(judge(200, None, site, &info)), Some(State::Site));
        assert_eq!(state(judge(401, None, None, &json!({ "error": "not paired: run `purrbot pair`" }))), Some(State::Pair));
        assert_eq!(state(judge(403, None, site, &json!({ "error": "origin not allowed" }))), Some(State::Site));
        assert_eq!(state(judge(200, None, None, &json!({ "port": 80 }))), None, "some other program");
        assert_eq!(state(judge(502, None, None, &info)), None);
    }

    #[test]
    fn one_row_per_machine_and_never_this_server() {
        let a = |host: &str, url: &str| Address { name: host.into(), host: host.into(), url: url.into() };
        let f = |state, port| Some(Found { machine: None, state, port: Some(port) });
        let rows = best(
            Some("me"),
            4747,
            vec![
                (a("me", "https://me:4748"), f(State::Ok, 4747)),
                (a("me", "https://me"), f(State::Ok, 5000)),
                (a("zed", "https://zed:4748"), f(State::Pair, 4747)),
                (a("zed", "https://zed"), f(State::Ok, 4747)),
                (a("bob", "https://bob:4748"), f(State::Site, 4747)),
                (a("bob", "https://bob"), f(State::Site, 4747)),
                (a("cat", "https://cat"), None),
            ],
        );
        let rows: Vec<_> = rows.iter().map(|p| (p.url.as_str(), p.state)).collect();
        assert_eq!(rows, [("https://me", State::Ok), ("https://zed", State::Ok), ("https://bob:4748", State::Site)]);
    }

    // a tailscaled that answers one question per connection
    async fn tailscaled(at: &Path, status: Value) {
        let l = tokio::net::UnixListener::bind(at).unwrap();
        let body = status.to_string();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = l.accept().await {
                let mut b = [0; 2048];
                let n = s.read(&mut b).await.unwrap_or(0);
                assert!(String::from_utf8_lossy(&b[..n]).starts_with("GET /localapi/v0/status "));
                let _ = s.write_all(format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n{body}", body.len()).as_bytes()).await;
            }
        });
    }

    #[tokio::test]
    async fn tailscaled_is_asked_over_its_socket() {
        let (app, d) = App::for_test();
        let at = d.path().join("ts.sock");
        app.env.set("TS_SOCKET", at.to_str().unwrap());
        assert_eq!(tailnet(&app, None).await, None, "no tailscale here");
        tailscaled(&at, json!({ "BackendState": "Running", "Self": { "DNSName": "" }, "Peer": null })).await;
        assert_eq!(tailnet(&app, None).await, Some(Tailnet { online: 0, peers: vec![] }));
        let (app, d) = App::for_test();
        let at = d.path().join("ts.sock");
        app.env.set("TS_SOCKET", at.to_str().unwrap());
        tailscaled(&at, json!({ "BackendState": "Stopped" })).await;
        assert_eq!(tailnet(&app, None).await, None, "tailscale is there, but off");
    }

    #[test]
    fn a_machine_by_name() {
        let (app, _d) = App::for_test();
        app.env.set("PURRBOT_PEERS", "nonsense, https://Beta.net.example:4748/ ,https://gamma.net.example");
        assert_eq!(url_of(&app, "beta").as_deref(), Some("https://Beta.net.example:4748"));
        assert_eq!(url_of(&app, "delta"), None);
    }
}
