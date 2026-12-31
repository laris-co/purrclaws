//! Sign-in plugins (Google), the sign-in mode, and pairing. Two routes per sign-in plugin, both public:
//!
//!   - GET /api/auth/signin/<plugin>: this server makes the state, the nonce and the PKCE verifier, keeps them for 10
//!     minutes (the state in a cookie of this browser, too), asks the plugin for the provider's address (signin/start) and
//!     sends the browser there;
//!   - GET /api/auth/signin/<plugin>/callback: the provider sends the browser back. The state must be this browser's and
//!     is good once; the plugin turns the code into a checked identity (signin/finish); this server alone decides who that
//!     is here (`users::of_identity`).
//!
//! The plugin is never asked who may do what: it answers an account id and a verified e-mail, nothing more. The way back is
//! the address the browser used (the state cookie lives there). The provider only sends a code to an address that is
//! registered with it, so a made-up Host header gets nowhere. Settings > People > Sign-in lists the addresses to register.

use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use axum::Json;
use axum::extract::State;
use axum::http::header::{CACHE_CONTROL, LOCATION, SET_COOKIE};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use base64::Engine as _;
use regex::Regex;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::Routes;
use super::users::Ip;
use crate::App;
use crate::http::pages::{esc, page};
use crate::http::pair::{self, random, same};
use crate::http::signin::{self, Installed, Way, outside};
use crate::http::users::{self, Identity, Status};
use crate::http::who::{How, Role, SessionHow};
use crate::http::{B, Fail, P, Q, Who, audit, identity, signin_proxy, tailnet};

pub fn routes() -> Routes {
    Routes::new()
        .route("/api/auth/signin/{id}", get(start))
        .route("/api/auth/signin/{id}/callback", get(finish))
        .route("/api/users/signin", get(settings).put(set))
        .route("/api/pair", get(pair_link).post(pair_token))
}

type Server = State<Arc<App>>;

/// A sign-in that is on its way to the provider and back.
pub struct Flow {
    plugin: String,
    nonce: String,
    verifier: String,
    back: String,
    since: Instant,
    from: String,
}
const LIVES: Duration = Duration::from_secs(600);
/// Sign-ins one address may have open at once: a stranger cannot push everybody else's out. And all of them together.
const PER_ADDRESS: usize = 20;
const MAX: usize = 1000;
/// The cookie that ties a flow to this browser. As with the sign-in cookie (`users`), a name only this address can set: else
/// a neighbour of the same tailnet or domain could have somebody finish the neighbour's own sign-in.
fn cookie_name(h: &HeaderMap) -> &'static str {
    if pair::plain_loopback(h) { "purrbot_signin" } else { "__Host-purrbot_signin" }
}
fn flow_cookie(h: &HeaderMap, state: &str, seconds: u64) -> HeaderValue {
    HeaderValue::from_str(&pair::set_cookie(cookie_name(h), state, seconds, h)).unwrap_or(HeaderValue::from_static("purrbot_signin="))
}
const BACK: &str = r##"<p><a href="/" style="color:#e0a458">Back to sign-in</a></p>"##;

fn flows(app: &App) -> std::sync::MutexGuard<'_, indexmap::IndexMap<String, Flow>> {
    let mut f = app.people.signin.flows.lock().unwrap_or_else(|p| p.into_inner());
    f.retain(|_, f| f.since.elapsed() < LIVES);
    f
}
fn too_many(app: &App, from: &str) -> bool {
    flows(app).values().filter(|f| f.from == from).count() >= PER_ADDRESS
}
/// False: this address has too many sign-ins open already.
fn keep(app: &App, state: &str, f: Flow) -> bool {
    let mut all = flows(app);
    if all.values().filter(|x| x.from == f.from).count() >= PER_ADDRESS {
        return false;
    }
    if all.len() >= MAX {
        all.shift_remove_index(0);
    }
    all.insert(state.into(), f);
    true
}

fn callback(plugin: &str) -> String {
    format!("/api/auth/signin/{plugin}/callback")
}
/// A name a browser can come back to over https: a domain, not this computer and not a bare address.
fn is_public_host(host: &str) -> bool {
    static DOMAIN: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(r"^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?(\.[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?)+(:[0-9]{1,5})?$").ok());
    let name = host.split(':').next().unwrap_or_default();
    DOMAIN.as_ref().is_some_and(|d| d.is_match(host)) && name.parse::<std::net::Ipv4Addr>().is_err()
}
/// Where the provider sends the browser back: the address this browser used. On this computer http://localhost:<port>;
/// from anywhere else https://<the name it came by> (`tailscale serve` and cloudflared keep the Host header), else
/// `PURRBOT_PAIR_BASE`. Behind Cloudflare and a gateway that rewrites Host, the gateway passes on the name the visitor
/// typed in X-Original-Host: read only on a request that came through Cloudflare.
fn way_back(app: &App, h: &HeaderMap, ip: &str, plugin: &str) -> Option<String> {
    let said = |k: &str| h.get(k).and_then(|v| v.to_str().ok());
    let typed = if pair::via_cloudflare(h) { said("x-original-host") } else { None };
    let host = typed.or_else(|| said("x-forwarded-host")).or_else(|| said("host")).unwrap_or_default().trim().to_lowercase();
    if !pair::is_remote(h, ip) {
        let port = app.port();
        let here = host == format!("localhost:{port}") || host == format!("127.0.0.1:{port}");
        return here.then(|| format!("http://{host}{}", callback(plugin)));
    }
    if is_public_host(&host) {
        return Some(format!("https://{host}{}", callback(plugin)));
    }
    tailnet::given_base(app).map(|b| format!("{b}{}", callback(plugin)))
}
/// Every address worth registering at the provider: this browser's, the tailnet one, this computer's.
async fn ways_back(app: &App, h: &HeaderMap, ip: &str, plugin: &str) -> Vec<String> {
    let served = tailnet::served_base(app).await.map(|b| format!("{b}{}", callback(plugin)));
    let here = format!("http://localhost:{}{}", app.port(), callback(plugin));
    let mut all: Vec<String> = vec![];
    for a in [way_back(app, h, ip, plugin), served, Some(here)].into_iter().flatten() {
        if !all.contains(&a) {
            all.push(a);
        }
    }
    all
}

#[derive(Deserialize)]
struct Plugin {
    id: String,
}

fn sorry(status: u16, title: &str, words: &str) -> Response {
    page(status, title, &format!("<p>{words}</p>{BACK}"))
}
fn is_off(app: &App) -> Response {
    sorry(403, "Sign-in is off", &format!("{}.", esc(&signin::closed(app, Way::Signin))))
}
fn try_later() -> Response {
    sorry(429, "Try later", "Too many sign-ins were started from here. Try again in a few minutes.")
}

async fn start(State(app): Server, ip: Ip, h: HeaderMap, P(p): P<Plugin>) -> Response {
    let from = pair::client_ip(&app, &h, &ip.0);
    if !signin::open(&app, Way::Signin) {
        return is_off(&app);
    }
    if too_many(&app, &from) {
        return try_later();
    }
    let host = outside(&app);
    let Some(b) = host.buttons(&app).into_iter().find(|b| b.id == p.id) else {
        return sorry(404, "No such sign-in", &format!("No sign-in plugin <b>{}</b> is ready here.", esc(&p.id)));
    };
    let Some(back) = way_back(&app, &h, &ip.0, &b.id) else {
        let words = format!(
            "{} works at this purrclaws's https address (its tailnet or tunnel name) or on this computer at localhost.",
            esc(&b.label)
        );
        return sorry(400, "Open purrclaws at its address", &words);
    };
    let (state, nonce, verifier) = (random(24), random(24), random(48));
    let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let ask = json!({ "state": state, "nonce": nonce, "challenge": challenge, "redirectUri": back });
    let said = match host.call(&app, &b.id, "signin/start", ask, Duration::from_secs(10)).await {
        Ok(v) => v,
        Err(f) => return sorry(502, "Sign-in failed", &esc(&f.message)),
    };
    let to = said["redirect"].as_str().filter(|r| r.len() > 8 && r.starts_with("https://") && !r.contains(char::is_whitespace));
    let Some(to) = to.and_then(|t| HeaderValue::from_str(t).ok()) else {
        return sorry(502, "Sign-in failed", &format!("{} gave no https address to sign in at.", esc(&b.id)));
    };
    if !keep(&app, &state, Flow { plugin: b.id, nonce, verifier, back, since: Instant::now(), from }) {
        return try_later();
    }
    (StatusCode::FOUND, [(LOCATION, to), (SET_COOKIE, flow_cookie(&h, &state, 600)), (CACHE_CONTROL, HeaderValue::from_static("no-store"))])
        .into_response()
}

#[derive(Deserialize)]
struct Came {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
}

async fn finish(State(app): Server, ip: Ip, h: HeaderMap, P(p): P<Plugin>, Q(q): Q<Came>) -> Response {
    let from = pair::client_ip(&app, &h, &ip.0);
    let (mut r, who, how) = finished(&app, &h, &p.id, q).await;
    let status = r.status().as_u16();
    let result = how.unwrap_or_else(|| format!("refused ({status})"));
    audit::write_sign_in(&app, who.as_deref(), &from, &p.id, &result, status);
    r.headers_mut().append(SET_COOKIE, flow_cookie(&h, "", 0));
    r
}

/// The provider's reason for stopping, only when it is one of its short codes: never text from the address, shown back.
fn stop_words(e: &str) -> String {
    let code = !e.is_empty() && e.len() <= 40 && e.bytes().all(|b| b.is_ascii_lowercase() || b == b'_');
    match e {
        "access_denied" => "You stopped the sign-in.".into(),
        _ if code => format!("The sign-in stopped ({e})."),
        _ => "The sign-in stopped.".into(),
    }
}
/// The plugin's answer as this server takes it: an account id and a VERIFIED e-mail. The provider is the plugin.json's.
fn identity_of(v: &Value, provider: &str) -> Option<Identity> {
    let text = |k: &str| v[k].as_str().unwrap_or_default().trim().to_string();
    let (subject, email) = (text("subject"), text("email").to_lowercase());
    let good = !subject.is_empty() && subject.len() <= 200 && v["emailVerified"] == true && signin::is_email(&email);
    good.then(|| Identity { provider: provider.into(), subject, email, name: v["name"].as_str().map(|n| users::cut(n, 80)) })
}

// the answer, who it was and how it ended (for the audit log)
async fn finished(app: &Arc<App>, h: &HeaderMap, id: &str, q: Came) -> (Response, Option<String>, Option<String>) {
    let no = |r: Response| (r, None, None);
    let state = q.state.unwrap_or_default();
    let flow = flows(app).shift_remove(&state); // a state is good once, whatever comes with it
    if let Some(e) = q.error.filter(|e| !e.is_empty()) {
        return no(sorry(401, "Sign-in stopped", &esc(&stop_words(&e))));
    }
    let mine = same(&state, &identity::cookie(h, cookie_name(h)));
    let (Some(flow), Some(code)) = (flow.filter(|f| mine && f.plugin == id), q.code.filter(|c| !c.is_empty())) else {
        let words = "That sign-in is too old, was used already, or was started in another browser. Try again.";
        return no(sorry(400, "Sign-in expired", words));
    };
    if !signin::open(app, Way::Signin) {
        return no(is_off(app));
    }
    let host = outside(app);
    let Some(plugin) = host.installed(app).into_iter().find(|p| p.id == id && !p.proxy) else {
        return no(page(404, "No such sign-in", BACK));
    };
    let ask = json!({ "code": code, "verifier": flow.verifier, "nonce": flow.nonce, "redirectUri": flow.back });
    let said = match host.call(app, id, "signin/finish", ask, Duration::from_secs(20)).await {
        Ok(v) => v,
        Err(f) => return no(sorry(502, "Sign-in failed", &esc(&f.message))),
    };
    let Some(i) = identity_of(&said, &plugin.provider) else {
        return no(sorry(502, "Sign-in failed", &format!("{} did not say who you are: a verified e-mail is needed.", esc(&plugin.name))));
    };
    let u = match users::of_identity(app, &i, &signin::admins(app)) {
        Ok(u) => u,
        Err(f) => return (sorry(f.status.as_u16(), "Not signed in", &esc(&f.message)), Some(i.email), Some(f.message)),
    };
    let login = Some(u.login.clone());
    match u.status {
        Status::Blocked => {
            let words = format!("<p>{} may not use this purrclaws. Ask its admin.</p>", esc(&u.login));
            (page(403, "Not allowed", &words), login, Some("blocked".into()))
        }
        Status::Pending => {
            let words = format!(
                "<p>Hello <b>{}</b>. The admin of this purrclaws has been asked to let you in.</p><p>Sign in again once you are approved.</p>{BACK}",
                esc(&u.login)
            );
            (page(403, "Waiting for approval", &words), login, Some("waiting for approval".into()))
        }
        Status::Approved => match users::start_session(app, &u, SessionHow::Signin, Some(id), h) {
            Ok(set) => {
                let headers = [(LOCATION, "/".to_string()), (CACHE_CONTROL, "no-store".into()), (SET_COOKIE, set)];
                let role = if u.role == Role::Admin { "admin" } else { "user" };
                ((StatusCode::FOUND, headers).into_response(), login, Some(format!("signed in as {role}")))
            }
            Err(f) => (sorry(f.status.as_u16(), "Sign-in failed", &esc(&f.message)), login, None),
        },
    }
}

// ── the sign-in mode (admins) ──

async fn settings(State(app): Server, ip: Ip, h: HeaderMap) -> Json<Value> {
    let host = outside(&app);
    let ready: Vec<String> = host.buttons(&app).into_iter().map(|b| b.id).collect();
    let on = host.proxies(&app);
    let mut plugins = vec![];
    for Installed { id, name, label, proxy, on, .. } in host.installed(&app) {
        // a proxy sign-in (tailnet) has no button and no way back: its proxy names the person on every request
        let back = if proxy { vec![] } else { ways_back(&app, &h, &ip.0, &id).await };
        let (kind, ready) = if proxy { ("proxy", on) } else { ("redirect", ready.contains(&id)) };
        plugins.push(json!({ "id": id, "name": name, "label": label, "kind": kind, "on": on, "ready": ready, "waysBack": back }));
    }
    let mode = signin::mode(&app);
    let from = match (signin::env_mode(&app), signin::config_mode(&app)) {
        (Some(_), _) => "env",
        (_, Some(_)) => "config",
        _ => "default",
    };
    let ways: Vec<&str> = mode.ways().iter().filter(|w| !signin_proxy::is_off(**w, &on)).map(|w| w.name()).collect();
    Json(json!({ "mode": mode.name(), "from": from, "admins": signin::admins(&app), "ways": ways, "plugins": plugins }))
}

#[derive(Deserialize)]
struct Patch {
    mode: Option<String>,
    admins: Option<Vec<String>>,
}
async fn set(State(app): Server, who: Who, ip: Ip, h: HeaderMap, B(b): B<Patch>) -> Result<Json<Value>, Fail> {
    signin::set(&app, b.mode.as_deref(), b.admins.as_deref(), &who)?;
    Ok(settings(State(app), ip, h).await)
}

// ── pairing ──

/// The link a phone opens and its QR code. Only this computer, or somebody who is an admin already, gets here.
async fn pair_link(State(app): Server, ip: Ip, h: HeaderMap) -> Result<Json<Value>, Fail> {
    let link = pair::link(&app).await?;
    let qr = link.as_deref().and_then(pair::qr_svg);
    // the port on the computer itself: the page's `tailscale serve` command would put whatever runs on ours there on the
    // tailnet
    let port = app.settings.published_port.unwrap_or(app.port());
    let mut v = json!({ "link": link, "qr": qr, "port": port, "here": pair::is_at_the_computer(&app, &h, &ip.0) });
    if app.settings.container {
        v["container"] = json!(true); // the page asks for the address: nobody in here can look it up
    }
    Ok(Json(v))
}

#[derive(Deserialize)]
struct Pairing {
    renew: Option<bool>,
    base: Option<String>,
}
/// The pairing token itself, for `purrbot pair`; a new one, which unpairs every device; the address other devices use. From
/// this computer only.
async fn pair_token(State(app): Server, who: Who, ip: Ip, h: HeaderMap, B(b): B<Pairing>) -> Result<Response, Fail> {
    if !pair::is_at_the_computer(&app, &h, &ip.0) || !who.is_admin() {
        return Err(Fail::new(403, "only from the computer running purrclaws"));
    }
    if let Some(base) = &b.base {
        pair::save_base(&app, base)?;
    }
    let renew = b.renew == Some(true);
    let token = pair::token(&app, renew)?;
    if renew && app.settings.container {
        crate::owner::say_links(&app, &token);
    }
    let mut r = Json(json!({ "token": token, "port": app.port() })).into_response();
    // a new code unpairs the phones, not the browser that asked for it
    if renew
        && who.how == How::Pair
        && let Ok(v) = HeaderValue::from_str(&pair::set_cookie("purrbot_pair", &token, 365 * 86400, &h))
    {
        r.headers_mut().insert(SET_COOKIE, v);
    }
    Ok(r)
}
