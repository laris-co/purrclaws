//! What happens around every route, in this order:
//!
//!   1. an allowed site's CORS preflight
//!   2. who is this ([`super::identity`]): somebody, nobody on a public route, or an answer instead (sign in, pair)
//!   3. the request fits its route's schema ([`super::schema`]), else 422
//!   4. the role table ([`super::roles`]): may they, then the route's guard for a person with role user
//!   5. the page that asks is one of ours (same origin or an allowed site), or no page at all ([`super::browser`])
//!   6. the handler
//!   7. a person's filter on the answer, Server-Timing, the log, the audit line, CORS, what the browser may do with it

use std::collections::{HashMap, VecDeque};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use axum::body::{Body, to_bytes};
use axum::extract::{ConnectInfo, MatchedPath, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

use super::error::Words;
use super::identity::{Door, identify};
use super::input::Input;
use super::schema::{self, Parse};
use super::who::Who;
use super::{Fail, audit, browser, crowd, pair, pass, roles, tailnet};
use crate::App;
use crate::core::debug::{ms1, num};

/// The largest JSON body (a data import); an upload reads its own body with its own limit.
const MAX_JSON: usize = 64 * 1024 * 1024;
/// Of a person with role user: words for a bot; their files are uploads.
const MAX_JSON_USER: usize = 4 * 1024 * 1024;
/// Of somebody who is not in yet: a password, a passkey's answer. JSON takes up to forty times its size in memory, so one
/// stranger with a large body could end the server.
const MAX_JSON_STRANGER: usize = 64 * 1024;

/// An allowed site's origin, when this request comes from its page.
fn site_of(app: &App, h: &HeaderMap) -> Option<HeaderValue> {
    let o = h.get(header::ORIGIN)?;
    let s = o.to_str().ok()?;
    app.settings.sites.iter().any(|x| x == s).then(|| o.clone())
}

/// CORS for an allowed site: no cookies (credentials stay off), so it still pairs like any device.
fn with_cors(mut r: Response, site: Option<&HeaderValue>) -> Response {
    if let Some(s) = site {
        r.headers_mut().insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, s.clone());
        r.headers_mut().append(header::VARY, HeaderValue::from_static("Origin"));
    }
    r
}

fn preflight(h: &HeaderMap, site: &HeaderValue) -> Response {
    let ask = h.get(header::ACCESS_CONTROL_REQUEST_HEADERS).cloned().unwrap_or(HeaderValue::from_static("content-type"));
    let mut r = StatusCode::NO_CONTENT.into_response();
    let o = r.headers_mut();
    o.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, site.clone());
    o.insert(header::ACCESS_CONTROL_ALLOW_METHODS, HeaderValue::from_static("GET, POST, PUT, PATCH, DELETE, OPTIONS"));
    o.insert(header::ACCESS_CONTROL_ALLOW_HEADERS, ask);
    // Chrome's Private Network Access: a public site that asks a loopback or tailnet address
    o.insert("access-control-allow-private-network", HeaderValue::from_static("true"));
    o.insert(header::ACCESS_CONTROL_MAX_AGE, HeaderValue::from_static("600"));
    o.insert(header::VARY, HeaderValue::from_static("Origin"));
    r
}

type Times = Mutex<HashMap<String, VecDeque<f64>>>;

/// A row of its own for so many routes; a path is what the client says, so the others share one.
const ROWS: usize = 1000;

/// Times since the start, the newest 500 of each.
#[derive(Default)]
pub struct Stats {
    /// whole requests by path (ids become `:id`)
    routes: Times,
    /// the handlers alone, by the route's pattern
    handlers: Times,
}
impl Stats {
    fn add(times: &Times, route: String, ms: f64) {
        let mut m = times.lock().unwrap_or_else(|p| p.into_inner());
        let route = if m.len() < ROWS || m.contains_key(&route) { route } else { "(other)".into() };
        let v = m.entry(route).or_default();
        v.push_back(ms);
        if v.len() > 500 {
            v.pop_front();
        }
    }
    /// GET /api/debug/routes, the slowest first.
    pub fn view(&self) -> Vec<Value> {
        Self::rows(&self.routes, true)
    }
    /// GET /api/debug/handlers, the slowest first.
    pub fn handlers(&self) -> Vec<Value> {
        Self::rows(&self.handlers, false)
    }
    fn rows(times: &Times, total: bool) -> Vec<Value> {
        // copied, then sorted: every request writes here and must not wait for that
        let copy = times.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let mut rows: Vec<(f64, Value)> = copy
            .into_iter()
            .map(|(route, xs)| {
                let mut s = Vec::from(xs);
                s.sort_by(f64::total_cmp);
                let q = |p: f64| s[((p * s.len() as f64) as usize).min(s.len() - 1)];
                let mut row =
                    json!({ "route": route, "count": s.len(), "p50": ms1(q(0.5)), "p95": ms1(q(0.95)), "max": ms1(s[s.len() - 1]) });
                if total {
                    row["totalMs"] = num(s.iter().sum::<f64>().round());
                }
                (q(0.95), row)
            })
            .collect();
        rows.sort_by(|a, b| b.0.total_cmp(&a.0));
        rows.into_iter().map(|r| r.1).collect()
    }
}

/// `/api/sessions/{id}` as the old server and the role table write it: `/api/sessions/:id`.
pub fn colon(pattern: &str) -> String {
    pattern.replace("{*", "*").replace('{', ":").replace('}', "")
}

pub async fn shell(State(app): State<Arc<App>>, req: Request, next: Next) -> Response {
    let r = answered(&app, req, next).await;
    browser::with_headers(&app, r)
}

async fn answered(app: &Arc<App>, req: Request, next: Next) -> Response {
    let t0 = Instant::now();
    let site = site_of(app, req.headers());
    if let Some(s) = &site
        && req.method() == Method::OPTIONS
        && req.uri().path().starts_with("/api/")
    {
        return preflight(req.headers(), s);
    }
    let ip = req.extensions().get::<ConnectInfo<SocketAddr>>().map(|c| c.0.ip().to_string()).unwrap_or_default();
    let (method, uri, headers) = (req.method().clone(), req.uri().clone(), req.headers().clone());
    let line = |action: String, who: Option<&Who>, body: Option<Value>, status: u16, ms: Option<u64>| {
        audit::write(app, audit::Line { action, uri: &uri, headers: &headers, ip: &ip, who, body, status, ms });
    };
    let act = audit::is_action(&method, &uri);
    let path: String = uri.path().chars().take(200).collect();
    // a tailnet login counts when it is the owner's: know who that is before the door asks
    if pair::tailnet_login(app, &headers, &ip).is_some() {
        tailnet::refresh(app).await;
    }
    let who = match identify(app, &method, &uri, &headers, &ip) {
        Door::In(w) => w.map(|w| *w),
        Door::Answer(r) => {
            // pairing and refused actions are written down too
            if audit::has_pair(&uri) {
                line(
                    if r.status() == StatusCode::FOUND { "pair (accepted)".into() } else { "pair (refused)".into() },
                    None,
                    None,
                    r.status().as_u16(),
                    None,
                );
            } else if act {
                let why = if r.status() == StatusCode::UNAUTHORIZED { "refused: not paired" } else { "refused" };
                line(format!("{method} {path} ({why})"), None, None, r.status().as_u16(), None);
            }
            return with_cors(r, site.as_ref());
        }
    };
    if let Some(p) = who.as_ref().and_then(|w| w.pass.as_ref())
        && !pass::is_alive(app, p).await
    {
        return pass::over().into_response();
    }
    let mut body_seen = None;
    let traced = uri.path().starts_with("/api/") && !["/api/debug", "/api/debug/client"].contains(&uri.path());
    // the way back from a sign-in provider carries its one-time code: no query of a sign-in route is written down
    let query = uri.query().filter(|q| !q.is_empty() && !uri.path().starts_with("/api/auth/")).map(|q| format!("?{q}")).unwrap_or_default();
    let pattern = req.extensions().get::<MatchedPath>().map(|m| colon(m.as_str()));
    let mut handled = None;
    let mut r = match checked(app, req, who.as_ref(), crowd::who_counts(app, who.as_ref(), &headers, &ip), act, &mut body_seen).await {
        Ok((req, rule, asked)) => {
            let work = async {
                let t1 = Instant::now();
                let r = next.run(req).await;
                handled = Some(t1.elapsed().as_secs_f64() * 1000.0);
                match (&who, rule) {
                    (Some(w), Some(rule)) if !w.is_admin() && w.pass.is_none() && rule.filter != roles::Filter::None => {
                        filtered(app, rule.filter, w, asked, r).await
                    }
                    _ => r,
                }
            };
            if traced {
                // what the handler calls nests under its request in the debug panel
                let (name, session) = span_of(&uri);
                let query: String = query.chars().take(200).collect();
                let span = app.log.open(&format!("{method} {name}"), json!({ "query": query }), session.as_deref());
                let r = span.here().within(work).await;
                span.end(r.extensions().get::<Words>().map(|w| w.0.clone()));
                r
            } else {
                work.await
            }
        }
        Err(f) => f.into_response(),
    };
    if let Some(ms) = handled {
        let route = pattern.as_deref().unwrap_or(if uri.path().starts_with("/api/") { "/api/*" } else { "/*" });
        Stats::add(&app.stats.handlers, format!("{method} {route}"), ms);
    }
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    let status = r.status().as_u16();
    if traced {
        let query = Some(&query).filter(|q| q.len() < 200).map(String::as_str).unwrap_or_default();
        app.log.add(
            "app.http",
            None,
            json!({ "method": method.as_str(), "path": format!("{}{query}", uri.path()), "status": status, "ms": num(ms.round()) }),
        );
        Stats::add(&app.stats.routes, format!("{method} {}", route_key(uri.path())), ms);
        let handler = handled.map(|h| format!(", handle;dur={h:.1}")).unwrap_or_default();
        if status != 101
            && let Ok(v) = HeaderValue::from_str(&format!("app;dur={ms:.1}{handler}"))
        {
            r.headers_mut().insert("server-timing", v);
        }
    }
    if act {
        line(format!("{method} {path}"), who.as_ref(), body_seen, status, Some(ms.round() as u64));
    }
    with_cors(r, site.as_ref())
}

fn ours(app: &App, h: &HeaderMap) -> bool {
    browser::same_origin(app, h) && !browser::other_page(app, h)
}

// steps 3 to 5: read the request, check it, and put what the handler takes into its extensions
async fn checked(
    app: &Arc<App>,
    req: Request,
    who: Option<&Who>,
    crowd: Option<String>,
    act: bool,
    seen: &mut Option<Value>,
) -> Result<(Request, Option<roles::Rule>, Option<usize>), Fail> {
    let (mut parts, mut body) = req.into_parts();
    let method = parts.method.as_str().to_string();
    let path = parts.uri.path().to_string();
    let Some(pattern) = parts.extensions.get::<MatchedPath>().map(|m| colon(m.as_str())) else {
        // the web page, or an API path nothing answers: for anybody who got in
        return if let Some(p) = who.and_then(|w| w.pass.as_ref()) {
            Err(Fail::new(403, p.refusal()))
        } else if path.starts_with("/api/") && !ours(app, &parts.headers) {
            Err(Fail::new(403, "origin not allowed"))
        } else if path.starts_with("/otel/") && !who.is_some_and(Who::is_admin) {
            Err(Fail::new(403, "admins only"))
        } else {
            Ok((Request::from_parts(parts, body), None, None))
        };
    };
    // before a word of the request is read
    if let Some(p) = who.and_then(|w| w.pass.as_ref()).filter(|p| !p.opens(&method, &pattern)) {
        return Err(Fail::new(403, p.refusal()));
    }
    let route = schema::route(&method, &pattern);
    let mut input = Input::default();
    let given: Vec<(String, String)> = url::form_urlencoded::parse(parts.uri.query().unwrap_or_default().as_bytes()).into_owned().collect();
    let names = pattern.split('/').zip(path.split('/')).filter_map(|(p, v)| p.strip_prefix(':').map(|n| (n.to_string(), decode(v))));
    input.params = schema::read_text("params", route.and_then(|r| r.params.as_ref()), names)?;
    input.query = schema::read_text("query", route.and_then(|r| r.query.as_ref()), given)?;
    let parse = route.map(|r| r.parse).unwrap_or_default();
    if parse != Parse::None {
        let most = match who {
            Some(w) if w.is_admin() => MAX_JSON,
            Some(_) => MAX_JSON_USER,
            None => MAX_JSON_STRANGER,
        };
        // a stranger's body is small, and they wait for nobody: they all come from one address behind a container's
        // published port or an office's router, and who sends slowly there would hold up every sign-in
        let place = app.crowd.place(who.and(crowd.as_deref())).await;
        let bytes = to_bytes(body, most).await.map_err(|_| Fail::new(413, "the request is too large"))?;
        if crowd.is_some() && crowd::too_many_values(&bytes, crowd::MOST_VALUES) {
            return Err(Fail::new(413, "the request is too large"));
        }
        input.body = match serde_json::from_slice::<Value>(&bytes) {
            Ok(v) => v,
            Err(_) if parse == Parse::Lenient => json!({}),
            Err(_) if bytes.iter().all(u8::is_ascii_whitespace) => return Err(Fail::bad("Unexpected end of JSON input")),
            Err(e) => return Err(Fail::bad(format!("JSON Parse error: {e}"))),
        };
        if act {
            *seen = Some(audit::body(&input.body, route.and_then(|r| r.body.as_ref())));
        }
        if let Some(s) = route.and_then(|r| r.body.as_ref()) {
            schema::check("body", s, &input.body)?;
        }
        body = Body::from(bytes);
        drop(place);
    }
    let rule = roles::rule_for(&method, &pattern);
    // what holds a pass was checked above: none of its few routes has a rule for a person
    if who.is_none_or(|w| w.pass.is_none()) {
        roles::allowed(who, rule)?;
    }
    let asked = input.query.get("limit").and_then(Value::as_u64).map(|n| n as usize);
    if let (Some(w), Some(rule)) = (who, rule)
        && !w.is_admin()
        && w.pass.is_none()
    {
        roles::guard(app, rule.guard, w, &mut input)?;
    }
    // the API document describes this machine: a hosted site's page may not read it
    if site_of(app, &parts.headers).is_some() && pattern.starts_with("/openapi") {
        return Err(Fail::new(403, "origin not allowed"));
    }
    if !ours(app, &parts.headers) {
        return Err(Fail::new(403, "origin not allowed"));
    }
    if browser::sent_by_a_form(&parts.method, &parts.headers, parse != Parse::None) {
        return Err(Fail::new(415, "a form cannot do this: send JSON, with content-type: application/json"));
    }
    parts.extensions.insert(input);
    if let Some(w) = who {
        parts.extensions.insert(w.clone());
    }
    Ok((Request::from_parts(parts, body), rule, asked))
}

// a person's list carries only their own rows; a refusal, or an answer that is not JSON, passes as it is
async fn filtered(app: &Arc<App>, f: roles::Filter, who: &Who, asked: Option<usize>, r: Response) -> Response {
    let json = r.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).is_some_and(|t| t.starts_with("application/json"));
    if !r.status().is_success() || !json {
        return r;
    }
    let (mut parts, body) = r.into_parts();
    let Some(v) = to_bytes(body, 256 * 1024 * 1024).await.ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) else {
        // never send what could not be filtered
        return Fail::new(500, "the answer could not be read").into_response();
    };
    let bytes = serde_json::to_vec(&roles::filter(app, f, who, v, asked)).unwrap_or_default();
    parts.headers.remove(header::CONTENT_LENGTH);
    Response::from_parts(parts, Body::from(bytes))
}

fn decode(s: &str) -> String {
    url::form_urlencoded::parse(format!("v={}", s.replace('+', "%2B").replace('&', "%26")).as_bytes())
        .next()
        .map(|(_, v)| v.into_owned())
        .unwrap_or_default()
}

// a request in the call tree: its path with the session's id as ":id", and that session (else the query's)
fn span_of(uri: &Uri) -> (String, Option<String>) {
    let path = uri.path();
    match path.split('/').find(|p| purr_engine::is_session_id(p)) {
        Some(id) => (path.replacen(id, ":id", 1), Some(id.into())),
        None => {
            let mut q = url::form_urlencoded::parse(uri.query().unwrap_or_default().as_bytes());
            (path.into(), q.find(|(k, v)| k == "session" && !v.is_empty()).map(|(_, v)| v.into_owned()))
        }
    }
}

// ids become ":id" and numbers ":n", so one route is one row
fn route_key(path: &str) -> String {
    path.split('/')
        .map(|p| {
            if purr_engine::is_session_id(p) {
                ":id"
            } else if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) {
                ":n"
            } else {
                p
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn made_up_paths_do_not_fill_the_time_tables() {
        let s = Stats::default();
        for n in 0..ROWS + 50 {
            Stats::add(&s.routes, format!("GET /api/x{n}"), 1.0);
        }
        Stats::add(&s.routes, "GET /api/x1".into(), 1.0);
        let rows = s.view();
        let count = |r: &str| rows.iter().find(|x| x["route"] == r).map(|x| x["count"].clone());
        assert_eq!((rows.len(), count("(other)"), count("GET /api/x1")), (ROWS + 1, Some(json!(50)), Some(json!(2))));
    }

    #[test]
    fn patterns_and_route_keys() {
        assert_eq!(colon("/api/workspaces/{ws}/bots/{bot}"), "/api/workspaces/:ws/bots/:bot");
        assert_eq!(route_key("/api/sessions/11111111-2222-3333-4444-555555555555/health"), "/api/sessions/:id/health");
        assert_eq!(route_key("/api/x/12"), "/api/x/:n");
        let id = "11111111-2222-3333-4444-555555555555";
        assert_eq!(
            span_of(&format!("/api/sessions/{id}/health?session=x").parse().unwrap()),
            ("/api/sessions/:id/health".into(), Some(id.into()))
        );
        assert_eq!(span_of(&"/api/timings?a=1&session=x".parse().unwrap()), ("/api/timings".into(), Some("x".into())));
    }
}
