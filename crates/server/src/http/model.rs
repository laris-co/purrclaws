//! The way to the model for what runs outside this server and must not have its key: omp's host, and an engine's own screen
//! in a terminal or a herdr pane. They ask here as if this were Z.ai, with a ticket ([`crate::engines::tickets`]) where a
//! client puts its key; the ticket is taken off, the key is put on, and the answer goes back piece by piece as it comes.
//!
//! It is no proxy for anything else: Z.ai, or the address this server's environment names for an engine (`ZAI_BASE_URL`,
//! `PURRCLAWS_OMP_BASE_URL`; never one the asker names), the two chat routes our engines use, nothing followed, and only
//! for programs on this computer. It stands beside the shell (`http::shell`), not in it: who asks is no person, so there is nobody to
//! sign in, and a ticket is worth nothing at any other route.
//!
//! thClaws, inside this server, does not come through here. It is the program that has the key, and a call to itself would
//! only be one more thing that can break.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::any;
use axum::{Json, Router};
use bytes::Bytes;
use futures::StreamExt;
use serde_json::json;

use super::pair;
use crate::App;
use crate::core::secret::Secret;
use crate::engines::tickets::{Entry, No};

/// Where a client's base address ends here. Both of omp's two ways to talk to Z.ai start from one address.
pub const BASE: &str = "/api/model/zai";
/// The same for thClaws' own program: it goes where thClaws' chat goes, which is this server's `ZAI_BASE_URL` when it has
/// one. omp reads no such thing: its calls go to Z.ai, or to `PURRCLAWS_OMP_BASE_URL`.
pub const THCLAWS_BASE: &str = "/api/model/thclaws";
/// Z.ai's own.
pub const ZAI: &str = "https://api.z.ai";
/// What a client asks for behind [`BASE`], and where that is at Z.ai (the coding plan).
const ROUTES: [(&str, &str); 2] =
    [("/chat/completions", "/api/coding/paas/v4/chat/completions"), ("/v1/messages", "/api/anthropic/v1/messages")];

/// The largest request: a long conversation with pictures.
const MOST: u64 = 32 * 1024 * 1024;
const CONNECT: Duration = Duration::from_secs(15);
/// The model may think for minutes before its first word. A connection that is silent for longer is dead.
const SILENT: Duration = Duration::from_secs(600);

/// The address an engine outside this server is given instead of Z.ai's.
pub fn base(app: &App) -> String {
    format!("{}{BASE}", app.own_url())
}

/// The one thClaws' own program is given.
pub fn thclaws_base(app: &App) -> String {
    format!("{}{THCLAWS_BASE}", app.own_url())
}

pub fn routes(app: Arc<App>) -> Router {
    Router::new().route("/api/model/{*rest}", any(pass_on)).with_state(app)
}

/// An error in the form both kinds of client read (`error.message`).
fn no(status: StatusCode, kind: &str, message: impl Into<String>) -> Response {
    (status, Json(json!({ "type": "error", "error": { "type": kind, "code": kind, "message": message.into() } }))).into_response()
}

fn client() -> Option<&'static reqwest::Client> {
    static HTTP: OnceLock<Option<reqwest::Client>> = OnceLock::new();
    let make = || {
        let b = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none());
        b.connect_timeout(CONNECT).read_timeout(SILENT).tcp_keepalive(Duration::from_secs(30)).tcp_nodelay(true).build().ok()
    };
    HTTP.get_or_init(make).as_ref()
}

/// The ticket: in the header of an OpenAI client, of an Anthropic one, or in both.
fn ticket(h: &HeaderMap) -> Option<&str> {
    let one = |name: &str| {
        let mut all = h.get_all(name).iter();
        let first = all.next().map(|v| v.to_str().unwrap_or_default().trim());
        if all.next().is_some() { Some("") } else { first }
    };
    let bearer = one("authorization").map(|v| match v.get(..7) {
        Some(b) if b.eq_ignore_ascii_case("bearer ") => v[7..].trim(),
        _ => "",
    });
    match (bearer, one("x-api-key")) {
        (Some(a), Some(b)) => (a == b).then_some(a),
        (a, b) => a.or(b),
    }
    .filter(|t| !t.is_empty())
}

/// What a client says goes along, but for what belongs to the connection with this server, or says who asks here.
fn goes_along(h: &HeaderMap, key: &HeaderValue) -> HeaderMap {
    const STAYS: [&str; 18] = [
        "accept-encoding", // pieces come as they are, so the key can be looked for in them
        "connection",
        "content-length",
        "cookie",
        "expect",
        "forwarded",
        "host",
        "keep-alive",
        "origin",
        "proxy-authorization",
        "proxy-connection",
        "referer",
        "te",
        "trailer",
        "transfer-encoding",
        "upgrade",
        "via",
        "x-real-ip",
    ];
    let named: Vec<String> = h
        .get_all("connection")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .map(|n| n.trim().to_ascii_lowercase())
        .collect();
    let stays = |n: &str| STAYS.contains(&n) || n.starts_with("x-forwarded-") || named.iter().any(|x| x == n);
    let mut out: HeaderMap = h.iter().filter(|(n, _)| !stays(n.as_str())).map(|(n, v)| (n.clone(), v.clone())).collect();
    if out.contains_key(header::AUTHORIZATION) {
        let mut v = HeaderValue::from_bytes(&[b"Bearer ", key.as_bytes()].concat()).unwrap_or(HeaderValue::from_static(""));
        v.set_sensitive(true);
        out.insert(header::AUTHORIZATION, v);
    }
    if out.contains_key("x-api-key") {
        out.insert("x-api-key", key.clone());
    }
    out
}

/// What of the answer's headers the client gets.
fn comes_back(n: &HeaderName) -> bool {
    let n = n.as_str();
    ["content-type", "retry-after", "request-id", "x-request-id", "x-log-id"].contains(&n)
        || ["x-ratelimit-", "anthropic-ratelimit-", "ratelimit"].iter().any(|p| n.starts_with(p))
}

async fn pass_on(State(app): State<Arc<App>>, ConnectInfo(at): ConnectInfo<SocketAddr>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let h = &parts.headers;
    if pair::is_remote(h, &at.ip().to_string()) || !pair::is_own_name(h) {
        return no(StatusCode::FORBIDDEN, "permission_error", "the model is only for programs on this computer");
    }
    // a page in the browser of this computer is no engine
    if h.contains_key(header::ORIGIN) {
        return no(StatusCode::FORBIDDEN, "permission_error", "the model is not for web pages");
    }
    let path = parts.uri.path();
    let thclaws = path.strip_prefix(THCLAWS_BASE);
    let asked_for = match thclaws {
        Some(p) => ROUTES[..1].iter().find(|(r, _)| *r == p), // it only ever asks the first
        None => path.strip_prefix(BASE).and_then(|p| ROUTES.iter().find(|(r, _)| *r == p)),
    };
    let Some((name, there)) = asked_for else {
        return no(StatusCode::NOT_FOUND, "not_found_error", "only the model's chat is here");
    };
    if parts.method != Method::POST {
        let mut r = no(StatusCode::METHOD_NOT_ALLOWED, "invalid_request_error", "only POST");
        r.headers_mut().insert(header::ALLOW, HeaderValue::from_static("POST"));
        return r;
    }
    let refused = |no_: No| match no_ {
        No::Over => no(
            StatusCode::UNAUTHORIZED,
            "authentication_error",
            "this ticket for the model is over: the turn, the terminal or the pane it was made for has ended. Open it again from purrclaws",
        ),
        No::Unsure => {
            let mut r = no(StatusCode::SERVICE_UNAVAILABLE, "overloaded_error", "herdr does not say whether this pane is still open");
            r.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from_static("2"));
            r
        }
        No::NoKey => no(
            StatusCode::UNAUTHORIZED,
            "authentication_error",
            "purrclaws has no Z.ai (GLM) key for this: give it one, then send it again",
        ),
    };
    let Some(token) = ticket(h) else { return refused(No::Over) };
    let entry = match app.tickets.find(&app, token).await {
        Ok(e) => e,
        Err(why) => return refused(why),
    };
    let long: Option<u64> = h.get(header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()?.parse().ok());
    let too_large = || {
        let words = format!("the request is larger than {} MB", MOST >> 20);
        no(StatusCode::PAYLOAD_TOO_LARGE, "request_too_large", words)
    };
    if long.is_some_and(|n| n > MOST) {
        return too_large();
    }
    let Ok(permit) = entry.calls.clone().try_acquire_owned() else {
        let mut r = no(StatusCode::TOO_MANY_REQUESTS, "rate_limit_error", "too many calls at once on one ticket");
        r.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from_static("1"));
        return r;
    };
    let key = match entry.key(&app).await {
        Ok(k) => k,
        Err(why) => return refused(why),
    };
    let Some((http, mut sent)) = client().zip(HeaderValue::from_str(key.expose()).ok()) else {
        return refused(No::NoKey); // a key with a line end or a letter no header may have
    };
    sent.set_sensitive(true);
    let mut call = Call::new(app.clone(), entry.clone(), name);

    // the request goes on as it comes, counted: what does not say its size may still be too large
    let over = Arc::new(AtomicBool::new(false));
    let (mut n, flag) = (0u64, over.clone());
    let counted = body.into_data_stream().map(move |piece| {
        let piece = piece.map_err(std::io::Error::other)?;
        n += piece.len() as u64;
        if n > MOST {
            flag.store(true, Ordering::Relaxed);
            return Err(std::io::Error::other("too large"));
        }
        Ok(piece)
    });
    let mut headers = goes_along(h, &sent);
    if let Some(n) = long {
        headers.insert(header::CONTENT_LENGTH, n.into());
    }
    let query = parts.uri.query().map(|q| format!("?{q}")).unwrap_or_default();
    let operators = if thclaws.is_some() { &app.settings.zai_base_url } else { &app.settings.omp_base_url };
    let url = match operators {
        Some(theirs) => format!("{theirs}{name}{query}"),
        None => format!("{}{there}{query}", app.settings.model_host),
    };
    let asked = http.post(url).headers(headers).body(reqwest::Body::wrap_stream(counted)).send();
    // dropped with this handler when the client goes: the call to Z.ai ends with it
    let answer = tokio::select! {
        r = asked => r,
        _ = entry.over.cancelled() => {
            call.end = "its ticket ended";
            return refused(No::Over);
        }
    };
    let answer = match answer {
        _ if over.load(Ordering::Relaxed) => {
            (call.status, call.end) = (413, "too large");
            return too_large();
        }
        Ok(r) => r,
        Err(e) => {
            (call.status, call.end) = (502, "not reached");
            let why = if e.is_timeout() { "Z.ai did not answer in time" } else { "Z.ai cannot be reached from this computer" };
            return no(StatusCode::BAD_GATEWAY, "api_error", format!("{why}: try again in a moment"));
        }
    };
    let status = answer.status();
    call.status = status.as_u16();
    if status.is_redirection() || status.is_informational() {
        call.end = "not followed";
        return no(StatusCode::BAD_GATEWAY, "api_error", format!("Z.ai answered {status}, which is no answer to a chat"));
    }
    let back: HeaderMap = answer.headers().iter().filter(|(n, _)| comes_back(n)).map(|(n, v)| (n.clone(), v.clone())).collect();
    let mut r = Response::new(Body::from_stream(pieces(answer, Cut::new(&key), entry, call, permit)));
    *r.status_mut() = status;
    *r.headers_mut() = back;
    // a proxy in between must not collect the pieces
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

/// The answer as it comes, without the key should it be in there. An end that is not the answer's own is an error: half
/// an answer must not look like a whole one.
fn pieces(
    answer: reqwest::Response,
    mut cut: Cut,
    entry: Arc<Entry>,
    mut call: Call,
    permit: tokio::sync::OwnedSemaphorePermit,
) -> impl futures::Stream<Item = std::io::Result<Bytes>> + Send + 'static {
    async_stream::stream! {
        let _permit = permit;
        let mut from = answer.bytes_stream();
        loop {
            let piece = tokio::select! {
                p = from.next() => p,
                _ = entry.over.cancelled() => {
                    call.ended("its ticket ended");
                    yield Err(std::io::Error::other("the ticket is over"));
                    return;
                }
            };
            match piece {
                Some(Ok(b)) => {
                    call.count(b.len());
                    let b = cut.push(b);
                    if !b.is_empty() {
                        yield Ok(b);
                    }
                }
                Some(Err(_)) => {
                    call.ended("Z.ai broke off");
                    yield Err(std::io::Error::other("the model's answer broke off"));
                    return;
                }
                None => break,
            }
        }
        call.ended("whole");
        let last = cut.end();
        if !last.is_empty() {
            yield Ok(last);
        }
    }
}

/// One line in the log for every call: for whom, how it went, how long. No key, no ticket, no words.
struct Call {
    app: Arc<App>,
    entry: Arc<Entry>,
    route: &'static str,
    since: Instant,
    first: Option<Duration>,
    bytes: usize,
    status: u16,
    end: &'static str,
}
impl Call {
    fn new(app: Arc<App>, entry: Arc<Entry>, route: &'static str) -> Self {
        Self { app, entry, route, since: Instant::now(), first: None, bytes: 0, status: 0, end: "the asker went" }
    }
    fn ended(&mut self, how: &'static str) {
        self.end = how;
    }
    fn count(&mut self, n: usize) {
        self.first.get_or_insert_with(|| self.since.elapsed());
        self.bytes += n;
    }
}
impl Drop for Call {
    fn drop(&mut self) {
        let ms = |d: Duration| d.as_millis() as u64;
        self.app.log.add(
            "model.call",
            None,
            json!({
                "for": self.entry.what, "route": self.route, "status": self.status, "firstMs": self.first.map(ms),
                "ms": ms(self.since.elapsed()), "bytes": self.bytes, "end": self.end,
            }),
        );
    }
}

/// Takes a secret out of a stream, also one that lies across two pieces. It holds nothing back but the end of a piece that
/// could be the secret's beginning, so an answer is not slower for it.
struct Cut {
    secret: Vec<u8>,
    held: Vec<u8>,
}
const CUT: &[u8] = b"<key>";
impl Cut {
    fn new(secret: &Secret) -> Self {
        Self { secret: secret.expose().as_bytes().to_vec(), held: Vec::new() }
    }
    fn push(&mut self, piece: Bytes) -> Bytes {
        let s = &self.secret;
        // so short that it is in every text: no key
        if s.len() < 8 {
            return piece;
        }
        let begins = |b: &[u8]| (1..s.len().min(b.len() + 1)).rev().find(|n| b.ends_with(&s[..*n])).unwrap_or(0);
        let first = |b: &[u8]| b.windows(s.len()).position(|w| w == s);
        if self.held.is_empty() && first(&piece).is_none() {
            let n = begins(&piece);
            self.held = piece[piece.len() - n..].to_vec();
            return piece.slice(..piece.len() - n);
        }
        let all = [std::mem::take(&mut self.held), piece.to_vec()].concat();
        let (mut out, mut rest) = (Vec::with_capacity(all.len()), &all[..]);
        while let Some(at) = first(rest) {
            out.extend_from_slice(&rest[..at]);
            out.extend_from_slice(CUT);
            rest = &rest[at + s.len()..];
        }
        let n = begins(rest);
        out.extend_from_slice(&rest[..rest.len() - n]);
        self.held = rest[rest.len() - n..].to_vec();
        out.into()
    }
    fn end(&mut self) -> Bytes {
        std::mem::take(&mut self.held).into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_cut_out_wherever_the_pieces_break() {
        let key = "made-up-key-made-123456";
        let text = format!("a {key} b made-up-key-ma made-up-{key}{key} made");
        let whole = "a <key> b made-up-key-ma made-up-<key><key> made";
        for size in 1..text.len() + 1 {
            let mut c = Cut::new(&Secret::new(key));
            let mut out: Vec<u8> = text.as_bytes().chunks(size).flat_map(|p| c.push(Bytes::copy_from_slice(p))).collect();
            out.extend(c.end());
            assert_eq!(String::from_utf8_lossy(&out), whole, "pieces of {size}");
        }
    }

    #[test]
    fn nothing_waits_that_need_not() {
        let mut c = Cut::new(&Secret::new("made-up-key"));
        assert_eq!(c.push(Bytes::from_static(b"data: hello\n\n")), "data: hello\n\n");
        assert_eq!(c.push(Bytes::from_static(b"it is ma")), "it is ");
        assert_eq!(c.push(Bytes::from_static(b"y")), "may");
        assert_eq!(c.end(), "");
    }

    #[test]
    fn a_ticket_in_either_header_and_never_two() {
        let h = |kv: &[(&'static str, &str)]| -> HeaderMap {
            let mut h = HeaderMap::new();
            for (k, v) in kv {
                h.append(*k, v.parse().unwrap());
            }
            h
        };
        assert_eq!(ticket(&h(&[("authorization", "bearer pbm_a ")])), Some("pbm_a"));
        assert_eq!(ticket(&h(&[("x-api-key", "pbm_a")])), Some("pbm_a"));
        assert_eq!(ticket(&h(&[("authorization", "Bearer pbm_a"), ("x-api-key", "pbm_a")])), Some("pbm_a"));
        for bad in [
            &[("authorization", "Bearer pbm_a"), ("x-api-key", "pbm_b")][..],
            &[("authorization", "Basic pbm_a"), ("x-api-key", "pbm_a")],
            &[("authorization", "Bearer pbm_a"), ("authorization", "Bearer pbm_a")],
            &[("authorization", "Bearer ")],
            &[],
        ] {
            assert_eq!(ticket(&h(bad)), None, "{bad:?}");
        }
    }

    #[test]
    fn what_a_client_says_goes_along_without_what_is_ours() {
        let mut h = HeaderMap::new();
        for (k, v) in [
            ("authorization", "Bearer pbm_a"),
            ("anthropic-version", "2023-06-01"),
            ("user-agent", "omp"),
            ("cookie", "purrbot_pair=x"),
            ("x-forwarded-for", "1.2.3.4"),
            ("connection", "close, X-Mine"),
            ("x-mine", "1"),
            ("accept-encoding", "gzip"),
        ] {
            h.insert(k, v.parse().unwrap());
        }
        let out = goes_along(&h, &HeaderValue::from_static("the-key"));
        let mut names: Vec<_> = out.keys().map(|k| k.as_str()).collect();
        names.sort_unstable();
        assert_eq!(names, ["anthropic-version", "authorization", "user-agent"], "x-api-key was not asked for");
        assert_eq!(out["authorization"], "Bearer the-key");
        assert!(out["authorization"].is_sensitive());
    }
}
