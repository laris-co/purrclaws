//! The people of this server and how they sign in. Two files of the data folder, both readable by its user only, both as
//! the Bun server wrote them:
//!   - `users.json`: people, their password (an argon2id hash), API tokens and invite links (SHA-256 only), passkeys
//!   - `user-sessions.json`: the sign-in cookies (SHA-256 only), 30 days each
//!
//! What ends what:
//!   - a blocked person: every sign-in, API token and passkey; an unblock does not bring them back
//!   - an invite for somebody who exists (a password reset): the password and all of the above
//!   - a changed password: every other sign-in; the API tokens too when asked
//!   - a changed role: nothing ends, it counts from the next request on (nothing here remembers a role)
//!   - a removed person: everything; their sessions stay, for admins only
//!
//! What is open at that moment ends with it: event streams, the debug log, a terminal, the stream of a turn
//! ([`no_longer`], [`still_in`]). A turn itself ends too, but not when its person only signs out ([`may_go_on`]).

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::{Algorithm, Argon2, Params};
use axum::http::HeaderMap;
use indexmap::IndexMap;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::watch;

use super::identity::cookie;
use super::pair::{self, plain_loopback, random, same, set_cookie};
use super::who::{How, Role, SessionHow, Who};
use super::{Fail, passkeys, signin};
use crate::App;
use crate::core::debug::now_ms;
use crate::core::den::DenPath;
use crate::core::files;

pub const SESSION_DAYS: u64 = 30;
pub const INVITE_DAYS: u64 = 7;
const DAY: u64 = 86_400_000;
/// At most this many wait for approval at once: a stranger cannot fill users.json.
pub const MAX_PENDING: usize = 50;
/// API tokens of one person, and passkeys.
const MAX_KEYS: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Pending,
    Approved,
    Blocked,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiToken {
    pub id: String,
    pub name: String,
    pub hash: String,
    pub created_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Passkey {
    pub id: String,
    pub public_key: String,
    pub counter: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transports: Option<Vec<String>>,
    pub name: String,
    pub created_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Invite {
    pub hash: String,
    pub expires: u64,
}

/// An outside account that signs in as this person (a sign-in plugin: Google).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Link {
    pub provider: String,
    pub subject: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    pub at: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct User {
    pub id: String,
    /// the sign-in name (an invite) or the tailnet login (an e-mail); lower case, unique
    pub login: String,
    pub name: String,
    pub role: Role,
    pub status: Status,
    /// invite | tailnet | signin
    pub via: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invited_by: Option<String>,
    pub created_at: u64,
    /// an argon2id hash
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invite: Option<Invite>,
    #[serde(default)]
    pub tokens: Vec<ApiToken>,
    #[serde(default)]
    pub passkeys: Vec<Passkey>,
    #[serde(default)]
    pub links: Vec<Link>,
}

impl User {
    fn new(login: &str, name: String, via: &str) -> Self {
        Self {
            id: format!("u_{}", random(9)),
            login: login.into(),
            name,
            role: Role::User,
            status: Status::Pending,
            via: via.into(),
            invited_by: None,
            created_at: now_ms(),
            password: None,
            invite: None,
            tokens: vec![],
            passkeys: vec![],
            links: vec![],
        }
    }
    pub fn is_approved(&self) -> bool {
        self.status == Status::Approved
    }
    pub fn as_who(&self, how: How, session: Option<SessionHow>) -> Who {
        let (id, login, name) = (self.id.clone(), self.login.clone(), self.name.clone());
        Who { id, login, name, role: self.role, how, session, user: Some(self.clone()), key: None, pass: None }
    }
}

#[derive(Default, Serialize, Deserialize)]
struct UsersFile {
    #[serde(default)]
    users: Vec<User>,
}

/// A sign-in cookie, kept under its SHA-256.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Session {
    user: String,
    created: u64,
    expires: u64,
    #[serde(default = "by_password")]
    how: SessionHow,
    /// the sign-in plugin that made it
    #[serde(default, skip_serializing_if = "Option::is_none")]
    plugin: Option<String>,
    /// good only under a name that is ours alone ([`Shown`]). A cookie of an older server does not say so
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    ours: bool,
}
fn by_password() -> SessionHow {
    SessionHow::Password
}
type Sessions = IndexMap<String, Session>;

/// What signing in keeps in memory.
#[derive(Default)]
pub struct People {
    users: Cache<UsersFile>,
    sessions: Cache<Sessions>,
    /// one change of a file at a time: read, change, write
    writing: Mutex<()>,
    pub(super) pairing: Mutex<()>,
    tries: Mutex<Tries>,
    /// when an API token's last use was written down
    used: Mutex<HashMap<String, Instant>>,
    hashing: Hashing,
    pub challenges: passkeys::Challenges,
    pub signin: signin::State,
    /// says that one of the files changed, to everything that stays open
    changed: watch::Sender<()>,
    /// sign-ins that were ended for their person, by hash: what they began ends as well
    ended: Mutex<HashSet<String>>,
}
impl People {
    pub(super) fn say_changed(&self) {
        self.changed.send_replace(());
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

// ── the files ──

/// A file as it was last read. It is read again when it is another one: these files are asked for on every request.
struct Cache<T>(Mutex<Option<(Version, Arc<T>)>>);
type Version = (Option<SystemTime>, u64, u64);
impl<T> Default for Cache<T> {
    fn default() -> Self {
        Self(Mutex::new(None))
    }
}
impl<T: DeserializeOwned + Default> Cache<T> {
    /// The file's value; the empty one when there is no file; an error when it cannot be read or understood.
    fn load(&self, path: &DenPath) -> Result<Arc<T>, String> {
        let cannot = |e: &dyn std::fmt::Display| format!("{} cannot be read: {e}", path.display());
        let m = match files::metadata(path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Arc::default()),
            Err(e) => return Err(cannot(&e)),
        };
        #[cfg(unix)]
        let file = std::os::unix::fs::MetadataExt::ino(&m);
        #[cfg(not(unix))]
        let file = 0;
        let version = (m.modified().ok(), m.len(), file);
        let mut last = lock(&self.0);
        if let Some((v, value)) = last.as_ref()
            && *v == version
        {
            return Ok(value.clone());
        }
        let bytes = files::read(path).map_err(|e| cannot(&e))?;
        let value: Arc<T> = Arc::new(serde_json::from_slice(&bytes).map_err(|e| cannot(&e))?);
        *last = Some((version, value.clone()));
        Ok(value)
    }
    fn forget(&self) {
        *lock(&self.0) = None;
    }
}

fn users_file(app: &App) -> DenPath {
    app.settings.data("users.json")
}
fn sessions_file(app: &App) -> DenPath {
    app.settings.data("user-sessions.json")
}

/// A broken users.json lets nobody in, and says so in the log.
fn all(app: &App) -> Arc<UsersFile> {
    app.people.users.load(&users_file(app)).unwrap_or_else(|e| {
        app.log.add("users.error", None, json!({ "message": e }));
        Arc::default()
    })
}
pub fn read(app: &App) -> Vec<User> {
    all(app).users.clone()
}
pub fn by_id(app: &App, id: &str) -> Option<User> {
    all(app).users.iter().find(|u| u.id == id).cloned()
}
pub fn by_login(app: &App, login: &str) -> Option<User> {
    let login = login.trim().to_lowercase();
    all(app).users.iter().find(|u| u.login == login).cloned()
}

/// Read, change, write, one at a time. An error of `f` leaves the file as it is, and so does a file that cannot be read:
/// writing over it would remove everybody.
pub fn update<T>(app: &App, f: impl FnOnce(&mut Vec<User>) -> Result<T, Fail>) -> Result<T, Fail> {
    let _one = lock(&app.people.writing);
    let was = app.people.users.load(&users_file(app)).map_err(|e| Fail::new(500, e))?;
    let mut users = was.users.clone();
    let out = f(&mut users)?;
    if users != was.users {
        files::write_private_json(&users_file(app), &UsersFile { users })?;
        app.people.users.forget();
        app.people.say_changed();
    }
    Ok(out)
}

/// SHA-256 as hexadecimal text: how tokens and cookies are kept.
pub fn sha(s: &str) -> String {
    Sha256::digest(s.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}
/// At most `n` UTF-16 units, as JavaScript counts, but never half a character.
pub fn cut(s: &str, n: usize) -> String {
    let mut used = 0;
    s.chars()
        .take_while(|c| {
            used += c.len_utf16();
            used <= n
        })
        .collect()
}

/// A person as the page may see them: no hash, no key.
pub fn public(u: &User) -> Value {
    let mut v = json!({ "id": u.id, "login": u.login, "name": u.name, "role": u.role, "status": u.status, "via": u.via });
    if let Some(by) = &u.invited_by {
        v["invitedBy"] = json!(by);
    }
    v["createdAt"] = json!(u.created_at);
    v["links"] = u.links.iter().map(link_view).collect();
    v["hasPassword"] = json!(u.password.is_some());
    v["inviteOpen"] = json!(u.invite.as_ref().is_some_and(|i| i.expires > now_ms()));
    v["tokens"] = u.tokens.iter().map(token_view).collect();
    v["passkeys"] = u.passkeys.iter().map(passkey_view).collect();
    v
}
fn link_view(l: &Link) -> Value {
    match &l.email {
        Some(e) => json!({ "provider": l.provider, "email": e, "at": l.at }),
        None => json!({ "provider": l.provider, "at": l.at }),
    }
}
fn key_view(id: &str, name: &str, created_at: u64, last_used: Option<u64>) -> Value {
    let mut v = json!({ "id": id, "name": name, "createdAt": created_at });
    if let Some(at) = last_used {
        v["lastUsed"] = json!(at);
    }
    v
}
pub fn token_view(t: &ApiToken) -> Value {
    key_view(&t.id, &t.name, t.created_at, t.last_used)
}
pub fn passkey_view(p: &Passkey) -> Value {
    key_view(&p.id, &p.name, p.created_at, p.last_used)
}

/// The order of the People page: who waits first, then by name as `localeCompare` sorts one (`_ - . @ +`, digits,
/// letters).
pub fn page_order(a: &User, b: &User) -> Ordering {
    let rank = |c: char| match c {
        '_' | '-' | '.' | '@' | '+' => (0, "_-.@+".find(c).unwrap_or(0) as u32),
        '0'..='9' => (1, c as u32),
        c => (2, c as u32),
    };
    let pending = |u: &User| u.status == Status::Pending;
    pending(b).cmp(&pending(a)).then_with(|| a.login.chars().map(rank).cmp(b.login.chars().map(rank)))
}

pub fn is_login(s: &str) -> bool {
    let first = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    s.len() <= 80 && s.bytes().next().is_some_and(first) && s.bytes().all(|b| first(b) || b"._@+-".contains(&b))
}
const LOGIN_WORDS: &str = "a name is letters, digits and . _ @ + - (at most 80), starting with a letter or digit";

/// Would `users` leave this caller, who came in as an admin of this list, without any admin in it? The owner's doors
/// (this computer, a paired device, the tailnet owner) stay open whatever the list says, so they may do it.
pub fn last_admin(users: &[User], who: &Who) -> Result<(), Fail> {
    if who.user.is_none() || users.iter().any(|u| u.role == Role::Admin && u.is_approved()) {
        return Ok(());
    }
    Err(Fail::conflict(
        "you are the last admin here: make somebody else an admin first, or do it from this computer, a paired device or the tailnet owner's login",
    ))
}

// ── passwords ──

/// Hashing takes 64 MB and a tenth of a second on purpose, so only a few run at once and the rest wait their turn.
struct Hashing(tokio::sync::Semaphore);
impl Default for Hashing {
    fn default() -> Self {
        Self(tokio::sync::Semaphore::new(4))
    }
}
async fn hashing<T: Send + 'static>(app: &App, f: impl FnOnce() -> T + Send + 'static) -> Result<T, Fail> {
    let turn = tokio::time::timeout(Duration::from_secs(20), app.people.hashing.0.acquire()).await;
    let Ok(Ok(_turn)) = turn else { return Err(Fail::new(429, "too many people sign in right now: try again in a minute")) };
    tokio::task::spawn_blocking(f).await.map_err(|e| Fail::new(500, e.to_string()))
}

/// What Bun.password.hash uses, so both servers' hashes cost the same and read the same.
fn argon() -> Argon2<'static> {
    static PARAMS: LazyLock<Params> = LazyLock::new(|| Params::new(65536, 2, 1, Some(32)).unwrap_or_default());
    Argon2::new(Algorithm::Argon2id, argon2::Version::V0x13, PARAMS.clone())
}
fn hash(password: &str) -> Result<String, Fail> {
    let mut salt = [0u8; 32];
    rand::RngCore::fill_bytes(&mut rand::rng(), &mut salt);
    let bad = |e: argon2::password_hash::Error| Fail::new(500, format!("the password could not be hashed: {e}"));
    let salt = SaltString::encode_b64(&salt).map_err(bad)?;
    Ok(argon().hash_password(password.as_bytes(), &salt).map_err(bad)?.to_string())
}
fn verify(password: &str, hash: &str) -> bool {
    PasswordHash::new(hash).is_ok_and(|h| argon().verify_password(password.as_bytes(), &h).is_ok())
}
// what a sign-in is checked against when the name is unknown or has no password: a wrong name takes as long as a wrong
// password
static NOBODY: LazyLock<String> = LazyLock::new(|| hash(&random(9)).unwrap_or_default());

pub fn check_password(p: &str) -> Result<(), Fail> {
    match p.encode_utf16().count() {
        0..10 => Err(Fail::bad("a password needs at least 10 characters")),
        10..=200 => Ok(()),
        _ => Err(Fail::bad("a password has at most 200 characters")),
    }
}
async fn new_hash(app: &App, password: &str) -> Result<String, Fail> {
    check_password(password)?;
    let p = password.to_string();
    hashing(app, move || hash(&p)).await?
}

/// Is this the person's password now? One without a password has none to give. Somebody with a stolen cookie or API token
/// guesses here as others do on the sign-in page, so the same five misses count (apart from those: this never closes the
/// sign-in page to them).
pub async fn knows_password(app: &App, u: &User, password: &str) -> Result<bool, Fail> {
    let Some(h) = u.password.clone() else { return Ok(true) };
    let key = format!("me|{}", u.id);
    if !lock(&app.people.tries).begin(&key, &key) {
        return Err(too_many_tries());
    }
    let p = password.to_string();
    let good = hashing(app, move || verify(&p, &h)).await?;
    if good {
        lock(&app.people.tries).good(&key, &key);
    }
    Ok(good)
}
/// A new password for `was`, the person as they were when they showed the old one. When an admin blocked them or reset the
/// password since, that counts, not this. The person as they are now. `mine`: the key they came with ([`Who::key`]).
pub async fn set_password(app: &App, was: &User, password: &str, revoke_tokens: bool, mine: Option<&str>) -> Result<User, Fail> {
    let hash = new_hash(app, password).await?;
    let u = update(app, |users| {
        let u = find(users, &was.id)?;
        if !u.is_approved() || u.password != was.password {
            return Err(changed_since());
        }
        u.password = Some(hash);
        if revoke_tokens {
            u.tokens.clear();
        }
        Ok(u.clone())
    })?;
    end_sessions(app, &u.id, mine)?;
    Ok(u)
}
fn changed_since() -> Fail {
    Fail::new(401, "this account was changed a moment ago: sign in again")
}
fn too_many_tries() -> Fail {
    Fail::new(429, "too many tries: wait 15 minutes")
}
fn find<'a>(users: &'a mut [User], id: &str) -> Result<&'a mut User, Fail> {
    users.iter_mut().find(|u| u.id == id).ok_or_else(|| Fail::bad("no such user"))
}

// ── limits: 5 misses of one name from one address, and 20 of one name from anywhere, then 15 minutes ──

const WINDOW: Duration = Duration::from_secs(15 * 60);
const MAX_FAILS: u32 = 5;
const MAX_NAME_FAILS: u32 = 20;
#[derive(Default)]
struct Tries {
    pairs: Misses,
    names: Misses,
}
#[derive(Default)]
struct Misses(HashMap<String, (u32, Instant)>);
impl Misses {
    fn count(&self, key: &str) -> u32 {
        self.0.get(key).filter(|(_, first)| first.elapsed() <= WINDOW).map_or(0, |(n, _)| *n)
    }
    fn add(&mut self, key: &str) {
        let n = self.count(key);
        if n > 0
            && let Some(m) = self.0.get_mut(key)
        {
            m.0 = n + 1;
            return;
        }
        if self.0.len() >= 10_000 {
            // made-up names must not push out the one that is being guessed: the fewest misses go first
            self.0.retain(|_, (_, first)| first.elapsed() <= WINDOW);
            if self.0.len() >= 10_000
                && let Some(k) = self.0.iter().min_by_key(|(_, (n, first))| (*n, *first)).map(|(k, _)| k.clone())
            {
                self.0.remove(&k);
            }
        }
        self.0.insert(key.into(), (1, Instant::now()));
    }
}
impl Tries {
    // counted before the password is looked at: a hundred guesses sent at the same moment are a hundred tries
    fn begin(&mut self, pair: &str, name: &str) -> bool {
        if self.pairs.count(pair) >= MAX_FAILS || self.names.count(name) >= MAX_NAME_FAILS {
            return false;
        }
        self.pairs.add(pair);
        self.names.add(name);
        true
    }
    fn good(&mut self, pair: &str, name: &str) {
        self.pairs.0.remove(pair);
        self.names.0.remove(name);
    }
}

/// Name and password from an address (`pair::client_ip`). A wrong name, a wrong password, a blocked and a waiting person
/// all get the same answer, after the same time.
pub async fn sign_in(app: &App, login: &str, password: &str, ip: &str) -> Result<User, Fail> {
    let name = cut(&login.trim().to_lowercase(), 200);
    let pair = format!("{name}|{ip}");
    if !lock(&app.people.tries).begin(&pair, &name) {
        return Err(too_many_tries());
    }
    let u = by_login(app, login);
    let known = u.as_ref().and_then(|u| u.password.clone());
    let p = password.to_string();
    let good = hashing(app, move || {
        let nobody = &*NOBODY;
        verify(&p, known.as_deref().unwrap_or(nobody)) && known.is_some()
    })
    .await?;
    match u.filter(|u| good && u.is_approved()) {
        Some(u) => {
            lock(&app.people.tries).good(&pair, &name);
            Ok(u)
        }
        None => Err(Fail::new(401, "wrong name or password")),
    }
}

// ── invite links ──

/// A new person, or a password reset of one who is there, and the one-time link's token that sets the password.
pub fn invite(app: &App, login: &str, name: Option<&str>, role: Option<Role>, by: &Who) -> Result<(User, String), Fail> {
    let login = login.trim().to_lowercase();
    if !is_login(&login) {
        return Err(Fail::bad(LOGIN_WORDS));
    }
    let token = format!("pbi_{}", random(24));
    let inv = Invite { hash: sha(&token), expires: now_ms() + INVITE_DAYS * DAY };
    let user = update(app, |users| {
        let Some(i) = users.iter().position(|u| u.login == login) else {
            let given = cut(name.unwrap_or(&login).trim(), 80);
            let mut u = User::new(&login, if given.is_empty() { login.clone() } else { given }, "invite");
            u.role = role.unwrap_or(Role::User);
            u.status = Status::Approved;
            u.invited_by = Some(by.login.clone());
            u.invite = Some(inv);
            users.push(u.clone());
            return Ok(u);
        };
        // a reset: the old password, API tokens, passkeys and every sign-in end now
        let u = &mut users[i];
        u.invite = Some(inv);
        u.password = None;
        u.tokens.clear();
        u.passkeys.clear();
        u.role = role.unwrap_or(u.role);
        if u.status == Status::Pending {
            u.status = Status::Approved;
        }
        let u = u.clone();
        last_admin(users, by)?;
        Ok(u)
    })?;
    end_sessions(app, &user.id, None)?;
    Ok((user, token))
}
fn is_open(i: Option<&Invite>, hash: &str) -> bool {
    i.is_some_and(|i| i.expires > now_ms() && same(&i.hash, hash))
}
pub fn invited(app: &App, token: &str) -> Option<User> {
    let h = sha(token.strip_prefix("pbi_").map(|_| token)?);
    all(app).users.iter().find(|u| is_open(u.invite.as_ref(), &h)).cloned()
}
pub async fn accept_invite(app: &App, token: &str, password: &str) -> Result<User, Fail> {
    let gone = || Fail::bad("this invite link is not valid any more: ask for a new one");
    let u = invited(app, token).ok_or_else(gone)?;
    let password = new_hash(app, password).await?;
    let h = sha(token);
    update(app, |users| {
        // looked at again: of two who open the link at once, one sets the password
        let x = users.iter_mut().find(|x| x.id == u.id && is_open(x.invite.as_ref(), &h)).ok_or_else(gone)?;
        x.password = Some(password);
        x.invite = None;
        Ok(x.clone())
    })
}

// ── sign-in cookies ──

fn update_sessions<T>(app: &App, f: impl FnOnce(&mut Sessions) -> T) -> Result<T, Fail> {
    let _one = lock(&app.people.writing);
    // a broken file signs everybody out, nothing more: it is written anew
    let was = app.people.sessions.load(&sessions_file(app)).unwrap_or_default();
    let mut now = Sessions::clone(&was);
    let out = f(&mut now);
    if now != *was {
        files::write_private_json(&sessions_file(app), &now)?;
        app.people.sessions.forget();
        app.people.say_changed();
    }
    Ok(out)
}
/// The sign-in cookie. A browser takes a `__Host-` name only from this very address. Any other name also from a neighbour:
/// another machine of the same tailnet, another name of the same domain could put a sign-in of its own into this browser, and
/// the person would go on in somebody else's account without a sign of it. That name needs Secure, which Safari does not keep
/// over plain http from this computer itself: there the old name does it, and nobody but this computer can set it.
const COOKIE: &str = "purrbot_user";
const HOST_COOKIE: &str = "__Host-purrbot_user";

/// A sign-in cookie as a request brought it.
pub struct Shown {
    sid: String,
    /// under a name nobody else can set in this browser
    ours: bool,
}
impl Shown {
    pub fn of(h: &HeaderMap) -> Option<Self> {
        let of = |name, ours| Some(cookie(h, name)).filter(|c| !c.is_empty()).map(|sid| Self { sid, ours });
        of(HOST_COOKIE, true).or_else(|| of(COOKIE, plain_loopback(h)))
    }
}
/// `Set-Cookie` that takes the sign-in cookie away, under both its names.
pub fn no_session_cookie(h: &HeaderMap) -> Vec<String> {
    let safe = (!plain_loopback(h)).then_some(HOST_COOKIE);
    std::iter::once(COOKIE).chain(safe).map(|name| set_cookie(name, "", 0, h)).collect()
}

/// A new sign-in of `u`, the person as they were when they proved who they are: its `Set-Cookie` for the browser that sent
/// `h`. `plugin` is the sign-in plugin that made it. Checking a password takes a while, and longer in a queue: when it was reset, or the person blocked, in the
/// meantime, their sign-ins have ended already, and this one must not be the one that stays.
pub fn start_session(app: &App, u: &User, how: SessionHow, plugin: Option<&str>, h: &HeaderMap) -> Result<String, Fail> {
    let (sid, now) = (random(32), now_ms());
    let expires = now + SESSION_DAYS * DAY;
    let s = Session { user: u.id.clone(), created: now, expires, how, plugin: plugin.map(String::from), ours: true };
    let still = |x: &User| {
        x.is_approved()
            && match how {
                SessionHow::Password | SessionHow::Invite => x.password == u.password,
                SessionHow::Passkey => u.passkeys.iter().all(|p| x.passkeys.iter().any(|q| q.id == p.id)),
                SessionHow::Signin => true,
            }
    };
    // looked at while no file changes: a reset comes before this and is seen, or after it and ends it
    let started = update_sessions(app, |all| {
        let may = by_id(app, &u.id).is_some_and(|x| still(&x));
        if may {
            all.retain(|_, s| s.expires > now);
            all.insert(sha(&sid), s);
        }
        may
    })?;
    let name = if plain_loopback(h) { COOKIE } else { HOST_COOKIE };
    if started { Ok(set_cookie(name, &sid, SESSION_DAYS * 86400, h)) } else { Err(changed_since()) }
}
fn session(app: &App, hash: &str) -> Option<Session> {
    let all = app.people.sessions.load(&sessions_file(app)).ok()?;
    all.get(hash).filter(|s| s.expires >= now_ms()).cloned()
}
/// Who comes in with this sign-in cookie; `None`: unknown, over, not ours to believe, or a person who is not let in now.
pub fn of_session(app: &App, c: &Shown) -> Option<Who> {
    if c.sid.len() > 100 {
        return None;
    }
    let s = session(app, &sha(&c.sid)).filter(|s| c.ours || !s.ours)?;
    by_id(app, &s.user).filter(User::is_approved).map(|u| u.as_who(How::Session, Some(s.how)).by_key(&c.sid))
}
/// Signing out: this one sign-in, under whichever name it came.
pub fn end_session(app: &App, h: &HeaderMap) -> Result<(), Fail> {
    let all = [HOST_COOKIE, COOKIE].map(|name| sha(&cookie(h, name)));
    update_sessions(app, |sessions| all.iter().for_each(|k| drop(sessions.shift_remove(k))))
}
/// Every sign-in of this person ends, and what somebody began with one of them; but not what `mine` ([`Who::key`]) began:
/// who changes their own password works on.
pub fn end_sessions(app: &App, user: &str, mine: Option<&str>) -> Result<(), Fail> {
    let gone: Vec<String> = update_sessions(app, |all| {
        let gone = all.iter().filter(|(_, s)| s.user == user).map(|(k, _)| k.clone()).collect();
        all.retain(|_, s| s.user != user);
        gone
    })?;
    lock(&app.people.ended).extend(gone.into_iter().filter(|k| Some(k.as_str()) != mine));
    app.people.say_changed();
    Ok(())
}

// ── personal API tokens: "Authorization: Bearer pbt_..." is that person ──

pub fn make_token(app: &App, user: &str, name: &str) -> Result<(String, ApiToken), Fail> {
    let token = format!("pbt_{}", random(32));
    let name = match cut(name.trim(), 60) {
        n if n.is_empty() => "token".into(),
        n => n,
    };
    let t = ApiToken { id: format!("t_{}", random(6)), name, hash: sha(&token), created_at: now_ms(), last_used: None };
    update(app, |users| {
        let u = find(users, user)?;
        if u.tokens.len() >= MAX_KEYS {
            return Err(Fail::bad("20 tokens at most: revoke one first"));
        }
        u.tokens.push(t.clone());
        Ok(())
    })?;
    Ok((token, t))
}
/// False: they have no such token.
pub fn revoke_token(app: &App, user: &str, id: &str) -> Result<bool, Fail> {
    update(app, |users| {
        let Some(u) = users.iter_mut().find(|u| u.id == user) else { return Ok(false) };
        let had = u.tokens.len();
        u.tokens.retain(|t| t.id != id);
        Ok(u.tokens.len() < had)
    })
}
pub fn of_token(app: &App, token: &str) -> Option<User> {
    if !token.starts_with("pbt_") || token.len() > 100 {
        return None;
    }
    let h = sha(token);
    let file = all(app);
    let (u, t) = file.users.iter().find_map(|u| Some((u, u.tokens.iter().find(|t| same(&t.hash, &h))?)))?;
    if !u.is_approved() {
        return None;
    }
    // its last use is written down at most once a minute
    let due = {
        let mut used = lock(&app.people.used);
        let due = used.get(&t.id).is_none_or(|at| at.elapsed() > Duration::from_secs(60));
        if due {
            used.insert(t.id.clone(), Instant::now());
        }
        due
    };
    if due {
        let noted = update(app, |users| {
            let x = users.iter_mut().find(|x| x.id == u.id).and_then(|x| x.tokens.iter_mut().find(|x| x.id == t.id));
            if let Some(x) = x {
                x.last_used = Some(now_ms());
            }
            Ok(())
        });
        if let Err(e) = noted {
            app.log.add("users.error", None, json!({ "message": e.message }));
        }
    }
    Some(u.clone())
}

// ── passkeys ──

pub fn add_passkey(app: &App, user: &str, p: Passkey) -> Result<(), Fail> {
    update(app, |users| {
        // a passkey signs in by its id, so an id is one person's: nobody can take another's place, or their way in, with it
        if users.iter().any(|u| u.passkeys.iter().any(|x| x.id == p.id)) {
            return Err(Fail::bad("that passkey could not be added: it is in use here already"));
        }
        let u = find(users, user)?;
        if u.passkeys.len() >= MAX_KEYS {
            return Err(Fail::bad("20 passkeys at most: remove one first"));
        }
        u.passkeys.push(p);
        Ok(())
    })
}
pub fn remove_passkey(app: &App, user: &str, id: &str) -> Result<bool, Fail> {
    update(app, |users| {
        let Some(u) = users.iter_mut().find(|u| u.id == user) else { return Ok(false) };
        let had = u.passkeys.len();
        u.passkeys.retain(|p| p.id != id);
        Ok(u.passkeys.len() < had)
    })
}
/// The approved person who has this passkey.
pub fn of_passkey(app: &App, id: &str) -> Option<(User, Passkey)> {
    let file = all(app);
    let (u, p) = file.users.iter().find_map(|u| Some((u, u.passkeys.iter().find(|p| p.id == id)?)))?;
    u.is_approved().then(|| (u.clone(), p.clone()))
}
/// A passkey signed in: its new counter and when.
pub fn passkey_used(app: &App, user: &str, id: &str, counter: u64) -> Result<(), Fail> {
    update(app, |users| {
        if let Some(p) = users.iter_mut().find(|u| u.id == user).and_then(|u| u.passkeys.iter_mut().find(|p| p.id == id)) {
            p.counter = counter;
            p.last_used = Some(now_ms());
        }
        Ok(())
    })
}

// ── people who come by themselves ──

fn full(users: &[User]) -> bool {
    users.iter().filter(|u| u.status == Status::Pending).count() >= MAX_PENDING
}

/// A tailnet login that is no owner's: the person of that login, or a new one who waits for approval. `None`: too many
/// wait already.
pub fn of_tailnet(app: &App, login: &str) -> Result<Option<User>, Fail> {
    let login = cut(&login.trim().to_lowercase(), 200);
    if let Some(u) = by_login(app, &login) {
        return Ok(Some(u));
    }
    update(app, |users| {
        if let Some(u) = users.iter().find(|u| u.login == login) {
            return Ok(Some(u.clone()));
        }
        if full(users) {
            return Ok(None);
        }
        let u = User::new(&login, login.split('@').next().unwrap_or(&login).into(), "tailnet");
        users.push(u.clone());
        Ok(Some(u))
    })
}

/// What a sign-in plugin proved: this provider's account, with this verified e-mail.
#[derive(Debug, Clone, Default)]
pub struct Identity {
    pub provider: String,
    pub subject: String,
    pub email: String,
    pub name: Option<String>,
}

/// A sign-in plugin's answer becomes a person here; the plugin never says who may do what:
///   1. somebody linked to that account already: that person
///   2. somebody whose login is that e-mail: linked now, unless they are linked to ANOTHER account of the same provider
///   3. an e-mail on the sign-in admin list: a new admin
///   4. anybody else: a new person who waits for approval
///
/// The admin list also lets in (as admin) somebody who still waits; a blocked person stays blocked.
pub fn of_identity(app: &App, i: &Identity, admins: &[String]) -> Result<User, Fail> {
    let (provider, subject, email) = (i.provider.trim().to_lowercase(), i.subject.trim(), i.email.trim().to_lowercase());
    let on_list = admins.contains(&email);
    let promote = |u: &mut User| {
        if on_list && u.status == Status::Pending {
            u.status = Status::Approved;
            u.role = Role::Admin;
        }
    };
    let link = Link { provider: provider.clone(), subject: subject.into(), email: Some(email.clone()), at: now_ms() };
    update(app, |users| {
        let is = |l: &Link| l.provider == provider && l.subject == subject;
        if let Some(u) = users.iter_mut().find(|u| u.links.iter().any(is)) {
            if let Some(l) = u.links.iter_mut().find(|l| is(l)) {
                *l = link;
            }
            promote(u);
            return Ok(u.clone());
        }
        if let Some(u) = users.iter_mut().find(|u| u.login == email) {
            if u.links.iter().any(|l| l.provider == provider) {
                return Err(Fail::new(403, format!("{email} is linked to another {provider} account on this purrclaws: ask the admin")));
            }
            u.links.push(link);
            promote(u);
            return Ok(u.clone());
        }
        if !is_login(&email) {
            return Err(Fail::new(403, format!("{email} cannot be a sign-in name here")));
        }
        if !on_list && full(users) {
            return Err(Fail::new(429, "too many people wait for approval: ask the admin"));
        }
        let name = cut(i.name.as_deref().unwrap_or_default().trim(), 80);
        let name = if name.is_empty() { email.split('@').next().unwrap_or(&email).to_string() } else { name };
        let mut u = User::new(&email, name, "signin");
        u.links.push(link);
        promote(&mut u);
        users.push(u.clone());
        Ok(u)
    })
}

/// Is this person still let in, the way they came, with the role and the key they came with? For a connection that stays open
/// (a terminal, an event stream): a block, another role, signing out, a new password, another sign-in mode or a new pairing
/// token count there too, not only at the next request.
pub fn still_in(app: &App, who: &Who) -> bool {
    let key = who.key.as_deref();
    let Some(was) = &who.user else {
        return who.how != How::Pair || key.is_none_or(|k| pair::token(app, false).is_ok_and(|t| same(&sha(&t), k)));
    };
    let Some(u) = by_id(app, &was.id).filter(|u| u.is_approved() && u.role == who.role) else { return false };
    let key_counts = match who.how {
        How::Session => key.is_none_or(|k| session(app, k).is_some_and(|s| s.user == u.id)),
        How::Token => key.is_none_or(|k| u.tokens.iter().any(|t| same(&t.hash, k))),
        _ => true,
    };
    key_counts && signin::way_of(who).is_none_or(|w| signin::open(app, w))
}

/// May what this person began go on without them (a turn that runs)? Not after a block, a removal, a reset, with another role,
/// when the way they came by is closed, or when the key they began it with was taken from them. Signing out ends nothing here:
/// whoever closes the page finds the answer later, and so does whoever signs out.
pub fn may_go_on(app: &App, who: &Who) -> bool {
    let Some(was) = &who.user else { return true };
    let Some(u) = by_id(app, &was.id).filter(|u| u.is_approved() && u.role == who.role) else { return false };
    let taken = who.key.as_ref().is_some_and(|k| match who.how {
        How::Token => !u.tokens.iter().any(|t| same(&t.hash, k)),
        _ => lock(&app.people.ended).contains(k),
    });
    !taken && signin::way_of(who).is_none_or(|w| signin::open(app, w))
}

/// Returns when `counts` ([`still_in`], [`may_go_on`]) says no for the first time: at once when somebody's rights change here,
/// within `BEAT` when a file was changed by hand.
pub async fn no_longer(app: &App, who: &Who, counts: fn(&App, &Who) -> bool) {
    const BEAT: Duration = Duration::from_secs(5);
    let mut changed = app.people.changed.subscribe();
    while counts(app, who) {
        let _ = tokio::time::timeout(BEAT, changed.changed()).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn person(app: &App) -> User {
        let (_, token) = invite(app, "mai", None, None, &Who::local()).unwrap();
        accept_invite(app, &token, "correct horse battery").await.unwrap()
    }

    // the password is right, the check waits in the queue, and the admin resets it (somebody else knows it) or blocks the
    // person: what comes out of the queue is worth nothing
    #[tokio::test]
    async fn a_sign_in_that_was_under_way_does_not_outlive_a_reset_or_a_block() {
        for block in [false, true] {
            let (app, _d) = App::for_test();
            let mai = person(&app).await;
            let queue = app.people.hashing.0.acquire_many(4).await.unwrap();
            let a = app.clone();
            let late = tokio::spawn(async move { sign_in(&a, "mai", "correct horse battery", "198.51.100.9").await });
            let (a, was) = (app.clone(), mai.clone());
            let change = tokio::spawn(async move { set_password(&a, &was, "the thief's password", false, None).await });
            tokio::time::sleep(Duration::from_millis(50)).await;
            if block {
                update(&app, |all| {
                    all[0].status = Status::Blocked;
                    Ok(())
                })
                .unwrap();
            } else {
                invite(&app, "mai", None, None, &Who::local()).unwrap();
            }
            drop(queue);
            let u = late.await.unwrap().expect("the password was right when it was asked");
            assert_eq!(start_session(&app, &u, SessionHow::Password, None, &HeaderMap::new()).unwrap_err().status.as_u16(), 401);
            assert_eq!(change.await.unwrap().unwrap_err().status.as_u16(), 401);
            assert_eq!(by_id(&app, &mai.id).unwrap().password.is_some(), block, "the reset stands");
            assert!(app.people.sessions.load(&sessions_file(&app)).unwrap().is_empty());
        }
    }

    #[tokio::test]
    async fn a_passkey_that_was_taken_away_starts_nothing() {
        let (app, _d) = App::for_test();
        let mai = person(&app).await;
        let key = Passkey {
            id: "k".into(),
            public_key: "x".into(),
            counter: 0,
            transports: None,
            name: "k".into(),
            created_at: 1,
            last_used: None,
        };
        add_passkey(&app, &mai.id, key).unwrap();
        let mai = by_id(&app, &mai.id).unwrap();
        assert!(start_session(&app, &mai, SessionHow::Passkey, None, &HeaderMap::new()).is_ok());
        remove_passkey(&app, &mai.id, "k").unwrap();
        assert!(start_session(&app, &mai, SessionHow::Passkey, None, &HeaderMap::new()).is_err());
        assert!(start_session(&app, &mai, SessionHow::Password, None, &HeaderMap::new()).is_ok(), "the password is still theirs");
    }
}
