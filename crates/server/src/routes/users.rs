//! People: signing in (name and password, an invite link, a passkey), what a person may do for themselves (/api/me: their
//! password, API tokens and passkeys), and the admin's People page (/api/users: approve, role, block, invite). Who may
//! call which is in `http::roles`; the store is `http::users`.

use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::http::header::SET_COOKIE;
use axum::response::{AppendHeaders, IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use serde::Deserialize;
use serde_json::{Value, json};

use super::Routes;
use crate::App;
use crate::core::debug::now_ms;
use crate::http::identity::cookie;
use crate::http::pair::{self, header};
use crate::http::passkeys::{self, Party};
use crate::http::signin::{self, Way};
use crate::http::users::{self, NO_SESSION_COOKIE, Passkey, Status, User};
use crate::http::who::SessionHow;
use crate::http::{B, Fail, How, P, Role, Who, tailnet};
use crate::workspaces::config;

pub fn routes() -> Routes {
    Routes::new()
        .route("/api/auth/login", post(login))
        .route("/api/auth/invite", post(accept_invite))
        .route("/api/auth/logout", post(logout))
        .route("/api/auth/passkey/options", post(passkey_options))
        .route("/api/auth/passkey/verify", post(passkey_verify))
        .route("/api/me", get(who_am_i))
        .route("/api/me/password", post(change_password))
        .route("/api/me/tokens", get(my_tokens).post(make_token))
        .route("/api/me/tokens/{id}", delete(revoke_token))
        .route("/api/me/passkeys", get(my_passkeys))
        .route("/api/me/passkeys/options", post(new_passkey_options))
        .route("/api/me/passkeys/verify", post(new_passkey_verify))
        .route("/api/me/passkeys/{id}", delete(remove_passkey))
        .route("/api/users", get(list))
        .route("/api/users/settings", get(settings).put(set_settings))
        .route("/api/users/invite", post(invite))
        .route("/api/users/{id}", put(change).delete(remove))
}

type Server = State<Arc<App>>;
type Answer = Result<Response, Fail>;

#[derive(Deserialize)]
struct Id {
    id: String,
}

/// Is this way open? Else 403 with the words.
fn open(app: &App, w: Way) -> Result<(), Fail> {
    if signin::open(app, w) { Ok(()) } else { Err(Fail::new(403, signin::closed(app, w))) }
}

// ── signing in ──

/// What a person is told of themselves. A sign-in answers it with the new cookie.
fn me(app: &App, who: &Who) -> Value {
    let u = who.user.as_ref().map(|u| users::by_id(app, &u.id).unwrap_or_else(|| u.clone()));
    let p = u.as_ref().map(users::public);
    let of = |k: &str, none: Value| p.as_ref().map(|p| p[k].clone()).unwrap_or(none);
    json!({
        "id": who.id,
        "login": who.login,
        "name": of("name", json!(who.name)),
        "role": of("role", json!(who.role)),
        "how": who.how,
        "status": of("status", json!(Status::Approved)),
        "person": p.is_some(),
        "hasPassword": of("hasPassword", json!(false)),
        "tokens": of("tokens", json!([])),
        "passkeys": of("passkeys", json!([])),
    })
}
fn signed_in(app: &App, u: &User, how: SessionHow) -> Answer {
    let sid = users::start_session(app, u, how, None)?;
    let body = me(app, &u.as_who(How::Session, Some(how)));
    Ok((AppendHeaders([(SET_COOKIE, users::session_cookie(&sid))]), Json(body)).into_response())
}

#[derive(Deserialize)]
struct Login {
    login: String,
    password: String,
}
async fn login(State(app): Server, ip: Ip, h: HeaderMap, B(b): B<Login>) -> Answer {
    open(&app, Way::Password)?;
    let u = users::sign_in(&app, &b.login, &b.password, &pair::client_ip(&app, &h, &ip.0)).await?;
    signed_in(&app, &u, SessionHow::Password)
}

#[derive(Deserialize)]
struct Accept {
    token: String,
    password: String,
}
async fn accept_invite(State(app): Server, B(b): B<Accept>) -> Answer {
    open(&app, Way::Invite)?;
    let u = users::accept_invite(&app, &b.token, &b.password).await?;
    signed_in(&app, &u, SessionHow::Invite)
}

async fn logout(State(app): Server, h: HeaderMap) -> Answer {
    let sid = cookie(&h, "purrbot_user");
    if !sid.is_empty() {
        users::end_session(&app, &sid)?;
    }
    Ok((AppendHeaders([(SET_COOKIE, NO_SESSION_COOKIE)]), Json(json!({ "ok": true }))).into_response())
}

/// The address passkeys are for: this server's own https one, never a Host header a client sends. Without one, only this
/// computer itself (http://localhost).
async fn party(app: &App, h: &HeaderMap) -> Option<Party> {
    let of = |u: url::Url| Some(Party { rp: u.host_str()?.into(), origin: u.origin().ascii_serialization() });
    if let Some(base) = tailnet::served_base(app).await {
        return of(url::Url::parse(&base).ok()?);
    }
    let u = url::Url::parse(header(h, "origin")).ok()?;
    (u.scheme() == "http" && u.host_str() == Some("localhost") && u.port_or_known_default() == Some(app.port())).then(|| of(u))?
}
const NO_PARTY: &str = "passkeys work on this purrclaws's https address (tailscale serve) or http://localhost";

async fn passkey_options(State(app): Server, h: HeaderMap) -> Result<Json<Value>, Fail> {
    open(&app, Way::Passkey)?;
    let party = party(&app, &h).await.ok_or_else(|| Fail::bad(NO_PARTY))?;
    let (challenge, options) = passkeys::sign_in_options(&party);
    app.people.challenges.keep(&challenge, None, &party);
    Ok(Json(options))
}

async fn passkey_verify(State(app): Server, h: HeaderMap, B(b): B<Value>) -> Answer {
    open(&app, Way::Passkey)?;
    let no = || Fail::new(401, "that passkey did not sign in");
    let challenge = passkeys::challenge_of(&b);
    let party = party(&app, &h).await.ok_or_else(no)?;
    // the challenge is used up by any answer, right or wrong
    if !app.people.challenges.take(&challenge, None, &party) {
        return Err(no());
    }
    let (u, p) = users::of_passkey(&app, b["id"].as_str().unwrap_or_default()).ok_or_else(no)?;
    let counter = passkeys::check_sign_in(&b, &challenge, &party, &u.id, &p.public_key, p.counter).map_err(|why| {
        app.log.add("passkey.refused", None, json!({ "login": u.login, "why": why }));
        no()
    })?;
    users::passkey_used(&app, &u.id, &p.id, counter)?;
    signed_in(&app, &u, SessionHow::Passkey)
}

// ── me ──

async fn who_am_i(State(app): Server, who: Who) -> Json<Value> {
    Json(me(&app, &who))
}

/// The person who asks, as they are in users.json now; an owner's door is nobody there.
fn person(app: &App, who: &Who) -> Option<User> {
    users::by_id(app, &who.user.as_ref()?.id)
}
const NOBODY: &str = "this sign-in is not a person: invite yourself (purrbot users invite <name> --role admin)";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NewPassword {
    current: Option<String>,
    password: String,
    #[serde(default)]
    revoke_tokens: Option<bool>,
}
async fn change_password(State(app): Server, who: Who, B(b): B<NewPassword>) -> Answer {
    let u = person(&app, &who).ok_or_else(|| Fail::bad(NOBODY))?;
    if !users::knows_password(&app, &u, b.current.as_deref().unwrap_or_default()).await? {
        return Err(Fail::new(401, "the current password is wrong"));
    }
    let u = users::set_password(&app, &u, &b.password, b.revoke_tokens == Some(true)).await?;
    let ok = Json(json!({ "ok": true }));
    if who.how != How::Session {
        return Ok(ok.into_response());
    }
    // every sign-in ended, this one goes on with a new cookie
    let sid = users::start_session(&app, &u, SessionHow::Password, None)?;
    Ok((AppendHeaders([(SET_COOKIE, users::session_cookie(&sid))]), ok).into_response())
}

async fn my_tokens(State(app): Server, who: Who) -> Json<Vec<Value>> {
    Json(person(&app, &who).map(|u| u.tokens.iter().map(users::token_view).collect()).unwrap_or_default())
}
#[derive(Deserialize)]
struct Name {
    name: String,
}
async fn make_token(State(app): Server, who: Who, B(b): B<Name>) -> Result<Json<Value>, Fail> {
    let u = who.user.as_ref().ok_or_else(|| Fail::bad(NOBODY))?;
    let (token, t) = users::make_token(&app, &u.id, &b.name)?;
    Ok(Json(json!({ "token": token, "meta": users::token_view(&t) })))
}
async fn revoke_token(State(app): Server, who: Who, P(p): P<Id>) -> Result<Json<Value>, Fail> {
    let u = who.user.as_ref().ok_or_else(|| Fail::not_found("no such token"))?;
    if users::revoke_token(&app, &u.id, &p.id)? { Ok(Json(json!({ "ok": true }))) } else { Err(Fail::not_found("no such token")) }
}

async fn my_passkeys(State(app): Server, who: Who) -> Json<Vec<Value>> {
    Json(person(&app, &who).map(|u| u.passkeys.iter().map(users::passkey_view).collect()).unwrap_or_default())
}
async fn new_passkey_options(State(app): Server, who: Who, h: HeaderMap) -> Result<Json<Value>, Fail> {
    let u = person(&app, &who).ok_or_else(|| Fail::bad("this sign-in is not a person: invite yourself first"))?;
    let party = party(&app, &h).await.ok_or_else(|| Fail::bad(NO_PARTY))?;
    let (challenge, options) = passkeys::new_options(&party, &u);
    app.people.challenges.keep(&challenge, Some(&u.id), &party);
    Ok(Json(options))
}
#[derive(Deserialize)]
struct NewPasskey {
    name: Option<String>,
    credential: Value,
}
async fn new_passkey_verify(State(app): Server, who: Who, h: HeaderMap, B(b): B<NewPasskey>) -> Result<Json<Value>, Fail> {
    let again = || Fail::bad("that passkey could not be added: try again");
    let u = person(&app, &who).ok_or_else(again)?;
    let challenge = passkeys::challenge_of(&b.credential);
    let party = party(&app, &h).await.ok_or_else(again)?;
    if !app.people.challenges.take(&challenge, Some(&u.id), &party) {
        return Err(again());
    }
    let new = passkeys::check_new(&b.credential, &challenge, &party)
        .map_err(|why| Fail::bad(format!("that passkey could not be added: {why}")))?;
    let name = users::cut(b.name.as_deref().unwrap_or_default().trim(), 60);
    let p = Passkey {
        id: new.id,
        public_key: new.public_key,
        counter: new.counter,
        transports: new.transports,
        name: if name.is_empty() { "passkey".into() } else { name },
        created_at: now_ms(),
        last_used: None,
    };
    let view = users::passkey_view(&p);
    users::add_passkey(&app, &u.id, p)?;
    Ok(Json(view))
}
async fn remove_passkey(State(app): Server, who: Who, P(p): P<Id>) -> Result<Json<Value>, Fail> {
    let gone = || Fail::not_found("no such passkey");
    let u = who.user.as_ref().ok_or_else(gone)?;
    if users::remove_passkey(&app, &u.id, &p.id)? { Ok(Json(json!({ "ok": true }))) } else { Err(gone()) }
}

// ── people (admins) ──

/// Everybody in users.json, the ones who wait for approval first.
async fn list(State(app): Server) -> Json<Vec<Value>> {
    let mut all = users::read(&app);
    all.sort_by(users::page_order);
    Json(all.iter().map(users::public).collect())
}

/// The permission mode of every turn a person with role user runs. Those turns are always fenced in (`purr_engine::Fence`):
/// the engine itself keeps them there, so it does not depend on what this machine has.
fn settings_view(app: &App) -> Value {
    let c = config::read(app);
    json!({
        "userPermission": config::user_permission(app),
        "set": c.user_permission.is_some(),
        "defaultPermission": c.default_permission.as_deref().unwrap_or("default"),
        "sandbox": true,
        "bypass": false,
    })
}
async fn settings(State(app): Server) -> Json<Value> {
    Json(settings_view(&app))
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UserMode {
    user_permission: Option<String>,
}
async fn set_settings(State(app): Server, B(b): B<UserMode>) -> Result<Json<Value>, Fail> {
    config::set_user_permission(&app, b.user_permission.as_deref())?;
    Ok(Json(settings_view(&app)))
}

#[derive(Deserialize)]
struct NewPerson {
    login: String,
    name: Option<String>,
    role: Option<Role>,
}
async fn invite(State(app): Server, who: Who, h: HeaderMap, B(b): B<NewPerson>) -> Result<Json<Value>, Fail> {
    if !signin::open(&app, Way::Invite) {
        let why = signin::closed(&app, Way::Invite);
        return Err(Fail::conflict(format!(
            "{why}: people sign in with a sign-in plugin (Google) or a tailnet login and wait for approval"
        )));
    }
    let (u, token) = users::invite(&app, &b.login, b.name.as_deref(), b.role, &who)?;
    // the address other devices use, else the one this page was opened on. Never a hosted page's own, and never another port
    // of this computer (any page of it may ask, `shell::same_origin`): the link goes here
    let page = header(&h, "origin");
    let here = |p: &str| ["//127.", "//localhost"].iter().any(|l| p.contains(l)) || app.settings.sites.iter().any(|s| s == p);
    let base = match tailnet::served_base(&app).await {
        Some(b) => b,
        None if page.starts_with("http") && !here(page) => page.into(),
        None => app.own_url(),
    };
    let link = format!("{base}/?invite={token}");
    Ok(Json(json!({ "user": users::public(&u), "qr": pair::qr_svg(&link), "link": link, "expiresAt": u.invite.map(|i| i.expires) })))
}

#[derive(Deserialize)]
struct Change {
    role: Option<Role>,
    status: Option<Status>,
    name: Option<String>,
}
async fn change(State(app): Server, who: Who, P(p): P<Id>, B(b): B<Change>) -> Result<Json<Value>, Fail> {
    let u = users::update(&app, |all| {
        let u = all.iter_mut().find(|u| u.id == p.id).ok_or_else(|| Fail::not_found("no such person"))?;
        u.role = b.role.unwrap_or(u.role);
        u.status = b.status.unwrap_or(u.status);
        if b.status == Some(Status::Blocked) {
            // their API tokens and passkeys go too: an unblock does not bring them back
            u.tokens.clear();
            u.passkeys.clear();
        }
        if let Some(n) = b.name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
            u.name = n.into();
        }
        let u = u.clone();
        users::last_admin(all, &who)?;
        Ok(u)
    })?;
    if !u.is_approved() {
        users::end_sessions(&app, &u.id)?;
    }
    Ok(Json(users::public(&u)))
}
async fn remove(State(app): Server, who: Who, P(p): P<Id>) -> Result<Json<Value>, Fail> {
    users::update(&app, |all| {
        let i = all.iter().position(|u| u.id == p.id).ok_or_else(|| Fail::not_found("no such person"))?;
        all.remove(i);
        users::last_admin(all, &who)
    })?;
    users::end_sessions(&app, &p.id)?;
    Ok(Json(json!({ "ok": true })))
}

/// The address of the connection itself (`pair::client_ip` says what it is worth).
pub struct Ip(pub String);
impl<S: Sync> axum::extract::FromRequestParts<S> for Ip {
    type Rejection = std::convert::Infallible;
    async fn from_request_parts(p: &mut axum::http::request::Parts, _: &S) -> Result<Self, Self::Rejection> {
        let at = p.extensions.get::<axum::extract::ConnectInfo<std::net::SocketAddr>>();
        Ok(Self(at.map(|c| c.0.ip().to_string()).unwrap_or_default()))
    }
}
