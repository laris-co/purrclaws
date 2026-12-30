//! Who gets in, and as whom, over real HTTP: what the old server's tests held (roles.test.ts, pair.test.ts), and the
//! attacks somebody would try next. The requests come from 127.0.0.1, as a proxy's do: `x-forwarded-for` makes one a
//! visitor's.

use std::time::{Duration, Instant};

use crate::common::{Server, error};
use purrclaws::http::signin::Outside;
use purrclaws::http::{pair, users};
use reqwest::{Method, Response, StatusCode};
use serde_json::{Value, json};

const BASE: &str = "https://purr.example";
/// The name `tailscale serve` answers under.
const SERVED: &str = "box.example.ts.net";
const PASSWORD: &str = "correct horse battery";
type Headers = Vec<(&'static str, String)>;

fn from(ip: &str) -> Headers {
    vec![("x-forwarded-for", ip.into())]
}
fn phone() -> Headers {
    from("198.51.100.9")
}
fn with(mut h: Headers, more: &[(&'static str, &str)]) -> Headers {
    h.extend(more.iter().map(|(k, v)| (*k, v.to_string())));
    h
}
fn tailnet(login: &str) -> Headers {
    with(phone(), &[("tailscale-user-login", login), ("host", SERVED)])
}

struct Got {
    status: u16,
    cookies: Vec<String>,
    text: String,
    body: Value,
}
impl Got {
    async fn of(r: Response) -> Self {
        let status = r.status().as_u16();
        let cookies = r.headers().get_all("set-cookie").iter().map(|c| c.to_str().unwrap().to_string()).collect();
        let text = r.text().await.unwrap();
        Self { status, cookies, body: serde_json::from_str(&text).unwrap_or_default(), text }
    }
    fn error(&self) -> &str {
        self.body["error"].as_str().unwrap_or_default()
    }
    /// a phone with the sign-in cookie of this answer
    fn signed_in(&self) -> Headers {
        let c = self.cookies.iter().find(|c| c.starts_with("__Host-purrbot_user=")).expect("a sign-in cookie");
        with(phone(), &[("cookie", c.split(';').next().unwrap())])
    }
}

/// A server with an address for other devices, an owner on the tailnet and the tailnet sign-in plugin on.
struct Purr(Server);
impl Purr {
    async fn start() -> Self {
        let s = Server::start_with(|s| {
            s.pair_base = Some(BASE.into());
            s.tailnet_users = vec!["owner@example.com".into()];
        })
        .await;
        s.app.people.signin.stand_in(std::sync::Arc::new(OnlyTailnet));
        Self(s)
    }
    async fn call(&self, m: &str, path: &str, body: Value, h: &Headers) -> Got {
        let h: Vec<(&str, &str)> = h.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let body = (!body.is_null()).then(|| body.to_string());
        Got::of(self.0.ask(Method::from_bytes(m.as_bytes()).unwrap(), path, &h, body.as_deref()).await).await
    }
    async fn get(&self, path: &str, h: &Headers) -> Got {
        self.call("GET", path, Value::Null, h).await
    }
    async fn login(&self, login: &str, password: &str, h: &Headers) -> Got {
        self.call("POST", "/api/auth/login", json!({ "login": login, "password": password }), h).await
    }
    /// this computer invites somebody; the link's token
    async fn invite(&self, body: Value) -> String {
        let r = self.call("POST", "/api/users/invite", body, &vec![]).await;
        assert_eq!(r.status, 200, "{}", r.text);
        r.body["link"].as_str().unwrap().split("?invite=").nth(1).unwrap().to_string()
    }
    async fn accept(&self, token: &str, password: &str) -> Got {
        self.call("POST", "/api/auth/invite", json!({ "token": token, "password": password }), &phone()).await
    }
    /// somebody new with a password, signed in on a phone
    async fn person(&self, login: &str, role: &str) -> Headers {
        let t = self.invite(json!({ "login": login, "name": login.to_uppercase(), "role": role })).await;
        let r = self.accept(&t, PASSWORD).await;
        assert_eq!(r.status, 200, "{}", r.text);
        r.signed_in()
    }
    /// an API token of theirs, used from this computer
    async fn token(&self, h: &Headers) -> Headers {
        let r = self.call("POST", "/api/me/tokens", json!({ "name": "cli" }), h).await;
        let t = r.body["token"].as_str().unwrap_or_else(|| panic!("{}", r.text));
        assert!(t.starts_with("pbt_"));
        vec![("authorization", format!("Bearer {t}"))]
    }
    async fn people(&self) -> Vec<Value> {
        self.get("/api/users", &vec![]).await.body.as_array().unwrap().clone()
    }
    async fn id(&self, login: &str) -> String {
        self.people().await.iter().find(|u| u["login"] == login).unwrap_or_else(|| panic!("no {login}"))["id"].as_str().unwrap().into()
    }
    async fn put(&self, login: &str, change: Value) -> Got {
        let id = self.id(login).await;
        self.call("PUT", &format!("/api/users/{id}"), change, &vec![]).await
    }
    fn file(&self, name: &str) -> String {
        std::fs::read_to_string(self.0.app.settings.data.join(name)).unwrap_or_default()
    }
}

/// The tailnet sign-in as the plugin host has it: on, no button.
struct OnlyTailnet;
#[async_trait::async_trait]
impl Outside for OnlyTailnet {
    fn buttons(&self, _: &purrclaws::App) -> Vec<purrclaws::host::manager::SigninButton> {
        vec![]
    }
    fn installed(&self, _: &purrclaws::App) -> Vec<purrclaws::http::signin::Installed> {
        vec![]
    }
    fn proxies(&self, _: &purrclaws::App) -> Vec<String> {
        vec!["tailnet".into()]
    }
    async fn call(
        &self,
        _: &std::sync::Arc<purrclaws::App>,
        _: &str,
        _: &str,
        _: Value,
        _: Duration,
    ) -> Result<Value, purrclaws::http::Fail> {
        unreachable!()
    }
}

/// A person with role user looks at the team: who is in it, and neither its souls nor the names of its keys.
#[tokio::test]
async fn a_person_looks_at_the_team() {
    let p = Purr::start().await;
    let h = &p.0.app.settings.home;
    let charter = h.join("shipped");
    for (f, text) in [
        ("teams/cats.yaml", "name: New\nbodies: ~/team/{name}\nmembers:\n  - name: ada\n    role: Leads\n    machine: testbox\n"),
        ("oracles/ada/config.yaml", "engine: omp\nclaude_token: t3\ntoken_ref: pass discord/ada\nstate_dir: ~/state\nsoul: You are Ada.\n"),
    ] {
        std::fs::create_dir_all(charter.join(f).parent().unwrap()).unwrap();
        std::fs::write(charter.join(f), text).unwrap();
    }
    let app = p.0.app.clone();
    tokio::task::spawn_blocking(move || purrclaws::workspaces::charter_start::start(&app, charter.to_str(), None)).await.unwrap();
    let mai = p.person("mai", "user").await;
    let rows = p.get("/api/workspaces", &mai).await;
    assert_eq!((rows.status, &rows.body[1]["id"], &rows.body[1]["name"]), (200, &json!("new"), &json!("New")), "{}", rows.text);
    // a team called New has the address of the route that makes one
    let one = p.get("/api/workspaces/new", &mai).await;
    let ada = &one.body["bots"][0];
    assert_eq!((one.status, &ada["name"], &ada["title"]), (200, &json!("ada"), &json!("Leads")), "{}", one.text);
    for (what, text) in [("the list", &rows.text), ("the team", &one.text)] {
        for secret in ["t3", "discord/ada", "You are Ada"] {
            assert!(!text.contains(secret), "{what} says {secret}: {text}");
        }
    }
    for (m, path, body) in [
        ("GET", "/api/workspaces/new/charter", Value::Null),
        ("GET", "/api/teams", Value::Null),
        ("POST", "/api/workspaces/import", json!({ "type": "charter", "path": "~/charter", "workspace": "new", "save": true })),
        ("POST", "/api/workspaces/new/charter/members", json!({ "name": "mee" })),
        ("PUT", "/api/workspaces/new/bots/new-ada", json!({ "soul": "x" })),
        ("DELETE", "/api/workspaces/new", Value::Null),
    ] {
        assert_eq!(p.call(m, path, body, &mai).await.status, 403, "{m} {path}");
    }
    assert_eq!(p.get("/api/workspaces/new", &vec![]).await.body["bots"][0]["token"], "t3", "an admin sees all of it");
}

// ── who gets in ──

#[tokio::test]
async fn this_computer_the_owner_and_a_paired_phone_are_admins() {
    let p = Purr::start().await;
    let me = p.get("/api/me", &vec![]).await.body;
    assert_eq!(
        me,
        json!({ "id": "local", "login": "local", "name": "This computer", "role": "admin", "how": "local", "status": "approved", "person": false, "hasPassword": false, "tokens": [], "passkeys": [] })
    );
    let me = p.get("/api/me", &tailnet("Owner@Example.com")).await.body;
    assert_eq!((&me["login"], &me["role"], &me["how"]), (&json!("owner@example.com"), &json!("admin"), &json!("tailnet")));
    assert_eq!(p.get("/api/config", &tailnet("owner@example.com")).await.status, 200);
    let token = pair::token(&p.0.app, false).unwrap();
    for h in [
        ("cookie", format!("a=b; purrbot_pair={token}")),
        ("authorization", format!("Bearer {token}")),
        ("authorization", format!("bearer  {token}")),
    ] {
        let me = p.get("/api/me", &with(phone(), &[(h.0, &h.1)])).await.body;
        assert_eq!((&me["how"], &me["role"]), (&json!("pair"), &json!("admin")), "{h:?}");
    }
}

#[tokio::test]
async fn a_stranger_gets_the_sign_in_page_and_nothing_else() {
    let p = Purr::start().await;
    let page = p.get("/", &phone()).await;
    assert_eq!(page.status, 401);
    for part in ["<title>purrclaws · Sign in</title>", "autocomplete=current-password", "Sign in with a passkey", "Pair a phone"] {
        assert!(page.text.contains(part), "{part}");
    }
    assert!(!page.text.contains("<title>purrclaws</title>"), "the app itself is for people who are in");
    for path in ["/assets/a-1.js", "/team/x", "/index.html", "/%61pi/config", "/API/config", "//api/config"] {
        assert_eq!(p.get(path, &phone()).await.status, 401, "{path}");
    }
    for path in [
        "/api/me",
        "/api/config",
        "/api/nothing",
        "/openapi/json",
        "/ws",
        "/api/%63onfig",
        "/api/auth/signin/%2e%2e/%2e%2e/config",
        "/api/auth/login",
    ] {
        let r = p.get(path, &phone()).await;
        assert_eq!((r.status, r.error()), (401, "not paired: run `purrbot pair` on the computer, or sign in"), "{path}");
    }
    let r = p.call("POST", "/mcp", json!({}), &phone()).await;
    assert_eq!(r.status, 401);
}

#[tokio::test]
async fn a_tunnel_visitor_is_nobody_whatever_the_headers_say() {
    let p = Purr::start().await;
    let tunnel = |more: &[(&'static str, &str)]| with(vec![("cf-ray", "8f0-SIN".into()), ("cf-connecting-ip", "203.0.113.9".into())], more);
    for login in ["owner@example.com", "evil@example.com"] {
        for h in [tunnel(&[("tailscale-user-login", login), ("host", SERVED)]), with(tailnet(login), &[("cdn-loop", "cloudflare")])] {
            assert_eq!(p.get("/api/me", &h).await.status, 401, "{h:?}");
            assert_eq!(p.get("/api/config", &h).await.status, 401);
        }
    }
    assert!(p.people().await.is_empty(), "nor is a stranger written down");
    // a paired phone goes in through the tunnel too
    let t = pair::token(&p.0.app, false).unwrap();
    assert_eq!(p.get("/api/me", &tunnel(&[("cookie", &format!("purrbot_pair={t}"))])).await.status, 200);
    assert_eq!(p.get("/api/me", &tunnel(&[("authorization", "Bearer wrong")])).await.status, 401);
}

#[tokio::test]
async fn headers_never_make_somebody_this_computer() {
    let p = Purr::start().await;
    // bytes that are no text, and a header with nothing in it, are still a proxy's trace
    for (k, v) in [
        ("x-forwarded-for", &b"\xff"[..]),
        ("x-forwarded-for", b""),
        ("forwarded", b"\xfe"),
        ("cf-ray", b""),
        ("tailscale-user-name", b"\xff"),
        ("x-real-ip", b"127.0.0.1"),
    ] {
        let r =
            p.0.http
                .get(format!("{}/api/config", p.0.base))
                .header(k, reqwest::header::HeaderValue::from_bytes(v).unwrap())
                .send()
                .await
                .unwrap();
        assert_eq!(r.status(), 401, "{k}: {v:?}");
    }
    for v in ["127.0.0.1", "::1", "localhost", "127.0.0.1, 127.0.0.1"] {
        assert_eq!(p.get("/api/config", &from(v)).await.status, 401, "{v}");
    }
    // another site's name that points at 127.0.0.1 (DNS rebinding): origin and host agree there
    let evil = vec![("host", "evil.example:4747".to_string()), ("origin", "http://evil.example:4747".into())];
    assert_eq!(p.call("PUT", "/api/config", json!({}), &evil).await.status, 401);
    assert_eq!(p.get("/api/pair", &vec![("host", "evil.example".into())]).await.status, 401);
    assert_eq!(p.call("POST", "/api/pair", json!({}), &vec![("host", "evil.example".into())]).await.status, 401);
    // it may add any header, but it cannot take its own name off
    for more in ["owner@example.com", "somebody@example.com"] {
        let evil = with(evil.clone(), &[("tailscale-user-login", more), ("x-forwarded-for", "198.51.100.9")]);
        assert_eq!(p.get("/api/me", &evil).await.status, 401, "{more}");
        assert_eq!(p.call("POST", "/api/users/invite", json!({ "login": "thief", "role": "admin" }), &evil).await.status, 401);
    }
    assert!(p.people().await.is_empty());
    // two logins in one request are not from tailscale serve
    let r =
        p.0.http
            .get(format!("{}/api/me", p.0.base))
            .header("host", SERVED)
            .header("tailscale-user-login", "x@example.com")
            .header("tailscale-user-login", "owner@example.com");
    assert_eq!(r.send().await.unwrap().status(), 401);
}

#[tokio::test]
async fn a_key_that_is_wrong_is_a_401_from_this_computer_too() {
    let p = Purr::start().await;
    let mai = p.person("mai", "user").await;
    let cookie = mai[1].1.clone();
    for a in ["Bearer junk", "Basic YTpi", "Bearer", "Bearer pbt_junk", "pbt_", "Bearer pbt_", "junk"] {
        let h = vec![("authorization", a.to_string())];
        assert_eq!(p.get("/api/me", &h).await.status, 401, "{a}");
        // beside a person's cookie, sent again to 127.0.0.1
        assert_eq!(p.get("/api/me", &with(h, &[("cookie", &cookie)])).await.status, 401, "{a} and a cookie");
    }
    let good = format!("Bearer {}", pair::token(&p.0.app, false).unwrap());
    let r = p.0.http.get(format!("{}/api/me", p.0.base)).header("authorization", &good).header("authorization", "Bearer junk");
    assert_eq!(r.send().await.unwrap().status(), 401, "two keys are none");
    let r =
        p.0.http
            .get(format!("{}/api/me", p.0.base))
            .header("authorization", reqwest::header::HeaderValue::from_bytes(b"Bearer \xff").unwrap());
    assert_eq!(r.send().await.unwrap().status(), 401);
    // a sign-in cookie that is over is a person who must sign in again
    for c in ["purrbot_user=nope", "purrbot_user=%zz", "x=1; purrbot_user=a%00b"] {
        let r = p.get("/api/me", &vec![("cookie", c.into())]).await;
        assert_eq!((r.status, r.error()), (401, "signed out: sign in again"), "{c}");
        assert!(r.cookies[0].starts_with("purrbot_user=;") && r.cookies[0].contains("Max-Age=0"), "{:?}", r.cookies);
        assert!(p.get("/", &vec![("cookie", c.into())]).await.text.contains("Sign in"));
    }
    // the person's cookie beats the pairing cookie: they stay who they are
    let both = format!("{cookie}; purrbot_pair={}", pair::token(&p.0.app, false).unwrap());
    assert_eq!(p.get("/api/me", &vec![("cookie", both)]).await.body["login"], "mai");
}

#[tokio::test]
async fn a_key_in_the_address_opens_nothing_but_pairing() {
    let p = Purr::start().await;
    let mai = p.person("mai", "admin").await;
    let key = p.token(&mai).await[0].1[7..].to_string();
    let pairing = pair::token(&p.0.app, false).unwrap();
    for q in [
        format!("token={key}"),
        format!("access_token={key}"),
        format!("pair={key}"),
        format!("authorization=Bearer%20{pairing}"),
        format!("purrbot_pair={pairing}"),
        format!("pair={}", &pairing[..31]),
        "pair=".into(),
    ] {
        assert_eq!(p.get(&format!("/api/config?{q}"), &phone()).await.status, 401, "{q}");
    }
    // the right one only sets the cookie, and leads to no other site
    let r = p.0.ask(Method::GET, &format!("//evil.example/?pair={pairing}"), &[("x-forwarded-for", "203.0.113.9")], None).await;
    assert_eq!((r.status(), r.headers()["location"].to_str().unwrap()), (StatusCode::FOUND, "/evil.example/"));
    let log = p.file("audit.jsonl");
    assert!(!log.contains(&key) && !log.contains(&pairing), "no key is in the audit log");
}

// ── signing in ──

#[tokio::test]
async fn a_wrong_name_and_a_wrong_password_answer_the_same() {
    let p = Purr::start().await;
    p.person("mai", "user").await;
    p.person("kit", "user").await;
    p.put("kit", json!({ "status": "blocked" })).await;
    p.invite(json!({ "login": "fay" })).await; // has no password yet
    let mut all = vec![];
    for (login, password) in [("mai", "nope nope nope"), ("nobody", PASSWORD), ("kit", PASSWORD), ("fay", ""), ("fay", PASSWORD), ("", "")]
    {
        let r = p.login(login, password, &phone()).await;
        assert!(r.cookies.is_empty());
        all.push((r.status, r.error().to_string()));
    }
    assert!(all.iter().all(|a| *a == (401, "wrong name or password".into())), "{all:?}");
    let r = p.login("  MAI ", PASSWORD, &phone()).await;
    assert_eq!((r.status, r.body["login"].as_str(), r.body["how"].as_str()), (200, Some("mai"), Some("session")));
    let c = &r.cookies[0];
    assert!(c.starts_with("__Host-purrbot_user=") && c.ends_with("; Path=/; Max-Age=2592000; HttpOnly; Secure; SameSite=Lax"), "{c}");
}

// the server hashes for a name it does not know too, so the clock does not say who is here
#[tokio::test]
async fn a_name_that_is_not_here_takes_as_long() {
    let p = Purr::start().await;
    p.login("warm", "up up up up", &from("192.0.2.1")).await;
    // the quickest of each: a busy machine only makes some of them slower, so it may try until it had a quiet moment for
    // both. Without the hash an unknown name takes no time at all, however often it is tried
    let [mut known, mut unknown] = [f64::MAX; 2];
    for person in 0..4 {
        let (here, not) = (format!("mai{person}"), format!("nobody{person}"));
        p.person(&here, "user").await;
        // after 20 misses a name has to wait
        for i in 0..15 {
            for (quickest, name) in [(&mut known, &here), (&mut unknown, &not)] {
                let t = Instant::now();
                assert_eq!(p.login(name, "wrong wrong wrong", &from(&format!("192.0.{}.{i}", 2 + person))).await.status, 401);
                *quickest = quickest.min(t.elapsed().as_secs_f64());
            }
            if i >= 4 && unknown > known * 0.5 && known > unknown * 0.5 {
                return;
            }
        }
    }
    panic!("known {known:.4} s, unknown {unknown:.4} s");
}

#[tokio::test]
async fn five_misses_then_wait() {
    let p = Purr::start().await;
    p.person("mai", "user").await;
    let at = |ip: &str| with(vec![], &[("x-forwarded-for", ip)]);
    // tailscale serve adds the visitor at the end: the first hops are the client's own words
    for i in 0..5 {
        assert_eq!(p.login("mai", "wrong wrong wrong", &at(&format!("1.2.3.{i}, 198.51.100.50"))).await.status, 401);
    }
    let r = p.login("mai", PASSWORD, &at("9.9.9.9, 198.51.100.50")).await;
    assert_eq!((r.status, r.error()), (429, "too many tries: wait 15 minutes"));
    assert_eq!(p.login("mai", PASSWORD, &at("198.51.100.51")).await.status, 200, "another address may still");
    // from many addresses: the name itself waits after 20
    for i in 0..20 {
        assert_eq!(p.login("mai", "wrong wrong wrong", &at(&format!("198.51.101.{i}"))).await.status, 401, "{i}");
    }
    assert_eq!(p.login("mai", PASSWORD, &at("198.51.102.1")).await.status, 429);
}

#[tokio::test]
async fn guesses_sent_all_at_once_are_counted_too() {
    let p = Purr::start().await;
    p.person("mai", "user").await;
    let h = phone();
    let all = futures::future::join_all((0..40).map(|_| p.login("mai", "wrong wrong wrong", &h))).await;
    let looked_at = all.iter().filter(|r| r.status == 401).count();
    assert_eq!((looked_at, all.iter().filter(|r| r.status == 429).count()), (5, 35));
}

#[tokio::test]
async fn an_invite_link_works_once() {
    let p = Purr::start().await;
    let r = p.call("POST", "/api/users/invite", json!({ "login": " New.Person ", "name": "<b>New</b>" }), &vec![]).await.body;
    assert_eq!((&r["user"]["login"], &r["user"]["role"], &r["user"]["inviteOpen"]), (&json!("new.person"), &json!("user"), &json!(true)));
    assert!(r["qr"].as_str().unwrap().starts_with("<svg"));
    let link = r["link"].as_str().unwrap();
    assert!(link.starts_with("https://purr.example/?invite=pbi_"), "{link}");
    let token = link.split('=').nth(1).unwrap();
    let page = p.get(&format!("/?invite={token}"), &phone()).await;
    assert_eq!(page.status, 200);
    assert!(page.text.contains("Set your password") && page.text.contains("&#60;b&#62;New"), "{}", page.text);
    let r = p.accept(token, "short").await;
    assert_eq!((r.status, r.error()), (400, "a password needs at least 10 characters"));
    assert_eq!(p.accept(token, &"x".repeat(201)).await.error(), "a password has at most 200 characters");
    // two who open it at the same moment: one of them sets the password
    let (a, b) = tokio::join!(p.accept(token, "the first password"), p.accept(token, "the other password"));
    let mut both = [a.status, b.status];
    both.sort();
    assert_eq!(both, [200, 400]);
    let r = p.accept(token, PASSWORD).await;
    assert_eq!((r.status, r.error()), (400, "this invite link is not valid any more: ask for a new one"));
    assert_eq!(p.get(&format!("/?invite={token}"), &phone()).await.status, 410);
    // nor does its hash from users.json open anything
    p.invite(json!({ "login": "fay" })).await;
    let file: Value = serde_json::from_str(&p.file("users.json")).unwrap();
    let hash = file["users"][1]["invite"]["hash"].as_str().unwrap();
    assert_eq!(p.accept(hash, PASSWORD).await.status, 400);
    for (body, words) in [
        (json!({ "login": "no spaces please" }), "a name is letters, digits and . _ @ + - (at most 80), starting with a letter or digit"),
        (json!({ "login": "../x" }), "a name is letters, digits and . _ @ + - (at most 80), starting with a letter or digit"),
    ] {
        let r = p.call("POST", "/api/users/invite", body, &vec![]).await;
        assert_eq!((r.status, r.error()), (400, words));
    }
    assert_eq!(p.call("POST", "/api/users/invite", json!({ "login": "x", "role": "king" }), &vec![]).await.status, 422);
}

#[tokio::test]
async fn nothing_is_kept_in_clear() {
    let p = Purr::start().await;
    let mai = p.person("mai", "user").await;
    let key = p.token(&mai).await[0].1[7..].to_string();
    let link = p.invite(json!({ "login": "fay" })).await;
    let sid = mai[1].1.trim_start_matches("__Host-purrbot_user=").to_string();
    p.login("mai", "a wrong but telling password", &phone()).await;
    let all = [p.file("users.json"), p.file("user-sessions.json"), p.file("audit.jsonl")].concat();
    for secret in [PASSWORD, &key, &link, &sid, "telling"] {
        assert!(!all.contains(secret), "{secret} is in a file");
    }
    assert!(all.contains("$argon2id$v=19$m=65536,t=2,p=1$"));
    // no answer shows a hash either
    for path in ["/api/users", "/api/me"] {
        let t = p.get(path, &if path == "/api/me" { mai.clone() } else { vec![] }).await.text;
        assert!(!t.contains("hash") && !t.contains("argon2"), "{t}");
    }
    #[cfg(unix)]
    for f in ["users.json", "user-sessions.json", "pair-token"] {
        use std::os::unix::fs::PermissionsExt;
        pair::token(&p.0.app, false).unwrap();
        assert_eq!(std::fs::metadata(p.0.app.settings.data.join(f)).unwrap().permissions().mode() & 0o777, 0o600, "{f}");
    }
}

// made with: await Bun.password.hash("mật khẩu ภาษาไทย 🐱", { algorithm: "argon2id" })
const BY_BUN: &str =
    "$argon2id$v=19$m=65536,t=2,p=1$o5gnh1BYxVKVmbpKyra0p3Lwy830br+Qit63p+f3nR0$NntDPNWZyGesYTNsbD2BxGGNXTiBkqjbh1Pnrpq49uo";

#[tokio::test]
async fn the_bun_servers_own_file_is_read_and_kept() {
    let p = Purr::start().await;
    let users = json!({ "users": [
        { "id": "u_ada", "login": "ada", "name": "Ada", "role": "admin", "status": "approved", "via": "invite", "invitedBy": "local", "createdAt": 1, "password": BY_BUN,
          "tokens": [{ "id": "t_1", "name": "laptop", "hash": users::sha("pbt_made-up"), "createdAt": 2 }], "passkeys": [] },
        // before links, tokens and passkeys were there
        { "id": "u_old", "login": "old", "name": "Old", "role": "user", "status": "approved", "via": "tailnet", "createdAt": 3 },
    ] });
    let sessions = json!({ users::sha("made-up-cookie"): { "user": "u_old", "created": 1, "expires": 4_102_444_800_000u64 }, users::sha("over"): { "user": "u_old", "created": 1, "expires": 2, "how": "password" } });
    std::fs::create_dir_all(&p.0.app.settings.data).unwrap();
    std::fs::write(p.0.app.settings.data.join("users.json"), serde_json::to_vec_pretty(&users).unwrap()).unwrap();
    std::fs::write(p.0.app.settings.data.join("user-sessions.json"), sessions.to_string()).unwrap();
    let r = p.login("ada", "mật khẩu ภาษาไทย 🐱", &phone()).await;
    assert_eq!((r.status, r.body["role"].as_str()), (200, Some("admin")), "{}", r.text);
    assert_eq!(p.login("ada", "mật khẩu ภาษาไทย", &phone()).await.status, 401);
    assert_eq!(p.get("/api/me", &vec![("authorization", "Bearer pbt_made-up".into())]).await.body["login"], "ada");
    let old = |c: &str| with(phone(), &[("cookie", &format!("purrbot_user={c}"))]);
    assert_eq!(p.get("/api/me", &old("made-up-cookie")).await.body["login"], "old");
    assert_eq!(p.get("/api/me", &old("over")).await.status, 401);
    let now: Value = serde_json::from_str(&p.file("users.json")).unwrap();
    assert_eq!((&now["users"][0]["password"], &now["users"][0]["invitedBy"]), (&json!(BY_BUN), &json!("local")));
    assert!(now["users"][0]["tokens"][0]["lastUsed"].is_u64(), "the token's use is written down");
}

#[tokio::test]
async fn a_broken_users_file_lets_nobody_in_and_is_never_written_over() {
    let p = Purr::start().await;
    let mai = p.person("mai", "admin").await;
    let broken = p.file("users.json").replace("\"approved\"", "\"aproved\"");
    std::fs::write(p.0.app.settings.data.join("users.json"), &broken).unwrap();
    assert_eq!(p.get("/api/me", &mai).await.status, 401);
    // a new login would be written down as waiting: over everybody who was there
    let r = p.get("/api/me", &tailnet("new@example.com")).await;
    assert_eq!(r.status, 500, "{}", r.text);
    assert_eq!(p.call("POST", "/api/users/invite", json!({ "login": "x" }), &vec![]).await.status, 500);
    assert_eq!(p.file("users.json"), broken);
}

// ── what ends what ──

#[tokio::test]
async fn signing_out_ends_the_cookie() {
    let p = Purr::start().await;
    let mai = p.person("mai", "user").await;
    let other = p.login("mai", PASSWORD, &phone()).await.signed_in();
    let r = p.call("POST", "/api/auth/logout", Value::Null, &mai).await;
    assert_eq!((r.status, r.body), (200, json!({ "ok": true })));
    assert!(r.cookies[0].starts_with("purrbot_user=; Path=/; Max-Age=0"));
    assert_eq!(p.get("/api/me", &mai).await.status, 401);
    assert_eq!(p.get("/api/me", &other).await.status, 200, "the other device stays");
}

#[tokio::test]
async fn a_new_password_ends_the_other_sign_ins() {
    let p = Purr::start().await;
    let mai = p.person("mai", "user").await;
    let other = p.login("mai", PASSWORD, &phone()).await.signed_in();
    let key = p.token(&mai).await;
    let change = |current: &str, new: &str, more: Value| {
        let mut b = json!({ "current": current, "password": new });
        b.as_object_mut().unwrap().extend(more.as_object().cloned().unwrap_or_default());
        b
    };
    let r = p.call("POST", "/api/me/password", change("not it", "another password", json!({})), &mai).await;
    assert_eq!((r.status, r.error()), (401, "the current password is wrong"));
    let r = p.call("POST", "/api/me/password", change(PASSWORD, "another password", json!({})), &mai).await;
    assert_eq!(r.status, 200, "{}", r.text);
    let now = r.signed_in();
    assert_eq!(p.get("/api/me", &now).await.status, 200);
    for h in [&mai, &other] {
        assert_eq!(p.get("/api/me", h).await.status, 401);
    }
    assert_eq!(p.get("/api/me", &key).await.status, 200, "API tokens stay, unless asked");
    assert_eq!(p.login("mai", PASSWORD, &phone()).await.status, 401);
    let r = p.call("POST", "/api/me/password", change("another password", "a third password", json!({ "revokeTokens": true })), &now).await;
    assert_eq!(r.status, 200);
    assert_eq!(p.get("/api/me", &key).await.status, 401);
    // this computer is no person
    let r = p.call("POST", "/api/me/password", json!({ "password": "another password" }), &vec![]).await;
    assert_eq!((r.status, r.error()), (400, "this sign-in is not a person: invite yourself (purrbot users invite <name> --role admin)"));
}

#[tokio::test]
async fn a_reset_and_a_block_end_everything() {
    let p = Purr::start().await;
    let mai = p.person("mai", "user").await;
    let key = p.token(&mai).await;
    let link = p.invite(json!({ "login": "mai" })).await; // a reset
    for h in [&mai, &key] {
        assert_eq!(p.get("/api/me", h).await.status, 401);
    }
    assert_eq!(p.login("mai", PASSWORD, &phone()).await.status, 401);
    let mai = p.accept(&link, "a new password").await.signed_in();
    let key = p.token(&mai).await;
    assert_eq!(p.put("mai", json!({ "status": "blocked" })).await.body["status"], "blocked");
    for h in [&mai, &key] {
        assert_eq!(p.get("/api/me", h).await.status, 401);
    }
    assert_eq!(p.login("mai", "a new password", &phone()).await.status, 401);
    p.put("mai", json!({ "status": "approved" })).await;
    for h in [&mai, &key] {
        assert_eq!(p.get("/api/me", h).await.status, 401, "an unblock does not bring them back");
    }
    let mai = p.login("mai", "a new password", &phone()).await.signed_in();
    // removed: gone at once
    let id = p.id("mai").await;
    assert_eq!(p.call("DELETE", &format!("/api/users/{id}"), Value::Null, &vec![]).await.status, 200);
    assert_eq!(p.get("/api/me", &mai).await.status, 401);
    let r = p.call("DELETE", &format!("/api/users/{id}"), Value::Null, &vec![]).await;
    assert_eq!((r.status, r.error()), (404, "no such person"));
}

// the admin edits users.json by hand: nobody ends the sign-ins then, so the status itself has to count
#[tokio::test]
async fn a_block_in_the_file_counts_too() {
    let p = Purr::start().await;
    let mai = p.person("mai", "user").await;
    let key = p.token(&mai).await;
    let who = users::by_login(&p.0.app, "mai").unwrap().as_who(purrclaws::http::How::Session, None);
    assert!(users::still_in(&p.0.app, &who));
    for status in ["blocked", "pending"] {
        let file = p.file("users.json").replace("\"approved\"", &format!("\"{status}\""));
        assert!(file.contains(status));
        std::fs::write(p.0.app.settings.data.join("users.json"), file).unwrap();
        for h in [&mai, &key] {
            assert_eq!(p.get("/api/me", h).await.status, 401, "{status}");
        }
        assert!(!users::still_in(&p.0.app, &who), "{status}: nor does an open connection stay");
        let back = p.file("users.json").replace(&format!("\"{status}\""), "\"approved\"");
        std::fs::write(p.0.app.settings.data.join("users.json"), back).unwrap();
        assert_eq!(p.get("/api/me", &mai).await.status, 200);
    }
}

#[tokio::test]
async fn a_role_counts_from_the_next_request() {
    let p = Purr::start().await;
    let boss = p.person("boss", "admin").await;
    let key = p.token(&boss).await;
    assert_eq!(p.get("/api/config", &boss).await.status, 200);
    p.put("boss", json!({ "role": "user" })).await;
    for h in [&boss, &key] {
        let r = p.get("/api/config", h).await;
        assert_eq!((r.status, r.error()), (403, "admins only"));
    }
    assert_eq!(p.get("/api/me", &boss).await.body["role"], "user");
}

#[tokio::test]
async fn the_last_admin_stays() {
    let p = Purr::start().await;
    let ada = p.person("ada", "admin").await;
    let id = p.id("ada").await;
    let own = format!("/api/users/{id}");
    let words = "you are the last admin here: make somebody else an admin first, or do it from this computer, a paired device or the tailnet owner's login";
    for (m, path, body) in [
        ("PUT", own.as_str(), json!({ "role": "user" })),
        ("PUT", &own, json!({ "status": "blocked" })),
        ("PUT", &own, json!({ "status": "pending" })),
        ("DELETE", &own, Value::Null),
        ("POST", "/api/users/invite", json!({ "login": "ada", "role": "user" })),
    ] {
        let r = p.call(m, path, body.clone(), &ada).await;
        assert_eq!((r.status, r.error()), (409, words), "{m} {path} {body}");
    }
    assert_eq!(p.get("/api/config", &ada).await.status, 200, "and nothing of it was done");
    p.person("bob", "admin").await;
    assert_eq!(p.call("PUT", &own, json!({ "role": "user" }), &ada).await.status, 200, "with another admin she may");
    // the owner's doors stay open whatever users.json says
    let bob = p.id("bob").await;
    assert_eq!(p.call("DELETE", &format!("/api/users/{bob}"), Value::Null, &vec![]).await.status, 200);
}

// ── tailnet logins ──

#[tokio::test]
async fn a_new_tailnet_login_waits_for_approval() {
    let p = Purr::start().await;
    let new = tailnet("New@Example.com");
    let page = p.get("/", &new).await;
    assert_eq!(page.status, 403);
    assert!(page.text.contains("Waiting for approval") && page.text.contains("new@example.com"));
    assert_eq!(p.get("/assets/a-1.js", &new).await.status, 403, "no file of the page either");
    let me = p.get("/api/me", &new).await.body;
    assert_eq!((&me["status"], &me["role"], &me["how"]), (&json!("pending"), &json!("user"), &json!("tailnet")));
    for (m, path) in [
        ("GET", "/api/sessions"),
        ("GET", "/api/workspaces"),
        ("GET", "/api/info"),
        ("POST", "/api/turn"),
        ("GET", "/api/approvals"),
        ("GET", "/api/me/tokens"),
        ("POST", "/api/me"),
    ] {
        let r = p.call(m, path, if m == "POST" { json!({}) } else { Value::Null }, &new).await;
        assert_eq!((r.status, r.error(), &r.body["status"]), (403, "waiting for approval", &json!("pending")), "{m} {path}");
    }
    assert_eq!(p.call("POST", "/api/me/tokens", json!({ "name": "x" }), &new).await.status, 403);
    p.person("ann", "user").await;
    assert_eq!(p.people().await[0]["login"], "new@example.com", "who waits comes first");
    p.put("new@example.com", json!({ "status": "approved", "role": "user" })).await;
    assert_eq!(p.get("/api/info", &new).await.status, 200);
    assert_eq!(p.get("/api/config", &new).await.status, 403);
    p.put("new@example.com", json!({ "status": "blocked" })).await;
    let r = p.get("/api/info", &new).await;
    assert_eq!((r.status, r.error()), (403, "blocked: ask the admin"));
    assert!(p.get("/", &new).await.text.contains("may not use this purrclaws"));
}

#[tokio::test]
async fn one_login_at_the_same_moment_is_one_person_and_at_most_fifty_wait() {
    let p = Purr::start().await;
    let one = tailnet("twin@example.com");
    futures::future::join_all((0..12).map(|_| p.get("/api/me", &one))).await;
    assert_eq!(p.people().await.len(), 1);
    let all: Vec<Headers> = (0..70).map(|i| tailnet(&format!("crowd{i}@example.com"))).collect();
    futures::future::join_all(all.iter().map(|h| p.get("/api/me", h))).await;
    assert_eq!(p.people().await.iter().filter(|u| u["status"] == "pending").count(), 50);
    let r = p.get("/api/me", &tailnet("late@example.com")).await;
    assert_eq!((r.status, r.error()), (429, "too many logins wait for approval: ask the admin"));
    // a very long login is cut, not kept whole
    let long = format!("{}@example.com", "x".repeat(3000));
    p.put("twin@example.com", json!({ "status": "approved" })).await;
    p.get("/api/me", &tailnet(&long)).await;
    assert!(p.people().await.iter().all(|u| u["login"].as_str().unwrap().len() <= 200));
}

// with the plugin host itself and the plugin that ships: on until somebody turns it off
#[tokio::test]
async fn the_tailnet_way_is_a_plugin_and_goes_with_it() {
    let s = Server::start_with(|s| {
        s.tailnet_users = vec!["owner@example.com".into()];
        s.plugin_dirs = vec![std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins")];
    })
    .await;
    let p = Purr(s);
    let (visitor, owner) = (tailnet("later@example.com"), tailnet("owner@example.com"));
    let turn = async |on: bool, by: &Headers| p.call("PUT", "/api/plugin-library/signin-tailnet", json!({ "on": on }), by).await;
    let ways = async || p.get("/api/users/signin", &vec![]).await.body["ways"].as_array().unwrap().contains(&json!("tailnet"));
    let row = |v: &Value| v["plugins"].as_array().unwrap().iter().find(|p| p["id"] == "signin-tailnet").cloned().unwrap();
    let v = row(&p.get("/api/users/signin", &vec![]).await.body);
    assert_eq!(
        v,
        json!({ "id": "signin-tailnet", "name": "Tailnet sign-in", "label": "Tailnet login", "kind": "proxy", "on": true, "ready": true, "waysBack": [] })
    );
    assert!(ways().await);
    // off: no way in, nobody written down, and the owner stays
    assert_eq!(turn(false, &vec![]).await.status, 200);
    let page = p.get("/", &visitor).await;
    assert!(page.status == 401 && page.text.contains("Sign in") && !page.text.contains("Waiting for approval"));
    assert!(p.people().await.is_empty() && !ways().await);
    assert_eq!(p.get("/api/me", &owner).await.body["role"], "admin");
    // on again: the same login waits; as an admin they cannot close their own way
    assert_eq!(turn(true, &vec![]).await.status, 200);
    assert_eq!(p.get("/", &visitor).await.status, 403);
    p.put("later@example.com", json!({ "status": "approved", "role": "admin" })).await;
    let r = turn(false, &visitor).await;
    assert!(r.status == 409 && r.error().contains("the way you came in: you would be locked out"), "{}", r.text);
    assert_eq!(p.get("/api/me", &visitor).await.body["role"], "admin");
    assert_eq!(turn(false, &owner).await.status, 200);
    assert_eq!(p.get("/api/me", &visitor).await.status, 401);
    purrclaws::host::manager::stop_all(&p.0.app).await;
}

// ── modes ──

#[tokio::test]
async fn modes_close_ways_and_never_the_owners() {
    let p = Purr::start().await;
    let ada = p.person("ada", "admin").await;
    let key = p.token(&ada).await;
    let noi = tailnet("noi@example.com");
    p.get("/api/me", &noi).await;
    p.put("noi@example.com", json!({ "status": "approved" })).await;
    let set = |m: &str| json!({ "mode": m });
    let r = p.call("PUT", "/api/users/signin", set("owner"), &key).await;
    assert_eq!(
        (r.status, r.error()),
        (
            409,
            "owner only closes API tokens, the way you came in: you would be locked out. Switch it from this computer (purrbot signin mode owner), a paired device or the tailnet owner's login."
        )
    );
    let r = p.call("PUT", "/api/users/signin", set("nopassword"), &vec![]).await.body;
    assert_eq!(
        r,
        json!({ "mode": "nopassword", "from": "config", "admins": [], "ways": ["passkey", "signin", "tailnet", "token"], "plugins": [] })
    );
    let page = p.get("/", &phone()).await.text;
    assert!(!page.contains("autocomplete=current-password") && page.contains("Sign in with a passkey"));
    let r = p.login("ada", PASSWORD, &phone()).await;
    assert_eq!((r.status, r.error()), (403, "name and password: off on this purrclaws (sign-in: no password)"));
    assert_eq!(p.call("POST", "/api/users/invite", json!({ "login": "x" }), &vec![]).await.status, 409);
    assert_eq!(p.accept("pbi_x", PASSWORD).await.status, 403);
    assert_eq!(p.get("/?invite=pbi_x", &phone()).await.status, 403);
    assert_eq!(p.get("/api/me", &ada).await.status, 401, "a cookie made with a password");
    assert_eq!(p.get("/api/me", &key).await.status, 200);

    p.call("PUT", "/api/users/signin", set("owner"), &vec![]).await;
    let page = p.get("/", &phone()).await.text;
    assert!(page.contains("for its owner only") && !page.contains("passkey</button>"));
    assert_eq!(p.call("POST", "/api/auth/passkey/options", Value::Null, &phone()).await.status, 403);
    assert_eq!(
        p.get("/api/me", &key).await.error(),
        "API tokens: off on this purrclaws (sign-in: owner only): pair this device instead (purrbot pair)"
    );
    assert_eq!(p.get("/api/me", &noi).await.error(), "tailnet logins: off on this purrclaws (sign-in: owner only): only its owner gets in");
    assert!(p.get("/", &noi).await.text.contains("is not its owner"));
    let t = pair::token(&p.0.app, false).unwrap();
    for h in [vec![], tailnet("owner@example.com"), with(phone(), &[("cookie", &format!("purrbot_pair={t}"))])] {
        assert_eq!(p.get("/api/me", &h).await.body["role"], "admin", "{h:?}");
    }
    p.call("PUT", "/api/users/signin", set("everything"), &tailnet("owner@example.com")).await;
    assert_eq!(p.get("/api/me", &ada).await.status, 200, "and everybody is back");
}

// ── my own things ──

#[tokio::test]
async fn api_tokens_are_shown_once_and_end_at_once() {
    let p = Purr::start().await;
    let (mai, ben) = (p.person("mai", "user").await, p.person("ben", "user").await);
    let r = p.call("POST", "/api/me/tokens", json!({ "name": "  the laptop " }), &mai).await.body;
    assert_eq!(r["meta"]["name"], "the laptop");
    let key = vec![("authorization", format!("Bearer {}", r["token"].as_str().unwrap()))];
    let me = p.get("/api/me", &key).await.body;
    assert_eq!((&me["login"], &me["how"]), (&json!("mai"), &json!("token")), "from this computer she is still herself");
    let list = p.get("/api/me/tokens", &mai).await;
    assert!(!list.text.contains("pbt_") && list.body[0]["lastUsed"].is_u64(), "{}", list.text);
    let path = format!("/api/me/tokens/{}", r["meta"]["id"].as_str().unwrap());
    assert_eq!(p.call("DELETE", &path, Value::Null, &ben).await.status, 404, "somebody else's");
    assert_eq!(p.call("DELETE", &path, Value::Null, &mai).await.status, 200);
    assert_eq!(p.get("/api/me", &key).await.error(), "that API token is not valid (revoked, or its user is blocked)");
    for _ in 0..20 {
        p.token(&mai).await;
    }
    assert_eq!(p.call("POST", "/api/me/tokens", json!({ "name": "x" }), &mai).await.error(), "20 tokens at most: revoke one first");
    assert_eq!(p.get("/api/me/tokens", &vec![]).await.body, json!([]));
    assert_eq!(p.call("POST", "/api/me/tokens", json!({ "name": "x" }), &vec![]).await.status, 400);
}

#[tokio::test]
async fn very_long_input_is_refused_and_nothing_breaks() {
    let p = Purr::start().await;
    let mai = p.person("mai", "user").await;
    let long = "x".repeat(30_000);
    for (path, body) in [
        ("/api/auth/login", json!({ "login": long, "password": "x" })),
        ("/api/auth/login", json!({ "login": "mai", "password": long })),
        ("/api/auth/invite", json!({ "token": long, "password": "x" })),
        ("/api/auth/passkey/verify", json!({ "id": long, "response": { "clientDataJSON": "x" } })),
    ] {
        assert_eq!(p.call("POST", path, body, &phone()).await.status, 422, "{path}");
    }
    for (levels, status) in [(4_000, 400), (20_000, 413)] {
        let deep = format!("{}1{}", "[".repeat(levels), "]".repeat(levels));
        let r = p.0.ask(Method::POST, "/api/auth/login", &[("x-forwarded-for", "203.0.113.9")], Some(&deep)).await;
        assert_eq!(r.status(), status);
    }
    let sid = "s".repeat(20_000);
    for h in [
        ("cookie", format!("purrbot_user={sid}")),
        ("authorization", format!("Bearer pbt_{sid}")),
        ("authorization", format!("Bearer {sid}")),
    ] {
        assert_eq!(p.get("/api/me", &with(phone(), &[(h.0, &h.1)])).await.status, 401);
    }
    assert_eq!(p.call("POST", "/api/me/tokens", json!({ "name": "x".repeat(61) }), &mai).await.status, 422);
    assert_eq!(p.get("/api/me", &mai).await.status, 200, "still here");
}

// ── what a person with role user may not do ──

#[tokio::test]
async fn a_user_reaches_no_admin_route() {
    let p = Purr::start().await;
    let mai = p.person("mai", "user").await;
    let key = p.token(&mai).await;
    let id = p.id("mai").await;
    let own = format!("/api/users/{id}");
    for h in [&mai, &key] {
        for (m, path, body) in [
            ("GET", "/api/config", Value::Null),
            ("PUT", "/api/config", json!({})),
            ("GET", "/api/prefs", Value::Null),
            ("GET", "/api/pair", Value::Null),
            ("POST", "/api/pair", json!({ "renew": true })),
            ("GET", "/api/users", Value::Null),
            ("POST", "/api/users/invite", json!({ "login": "x", "role": "admin" })),
            ("PUT", own.as_str(), json!({ "role": "admin" })),
            ("DELETE", own.as_str(), Value::Null),
            ("GET", "/api/users/settings", Value::Null),
            ("PUT", "/api/users/settings", json!({ "userPermission": "acceptEdits" })),
            ("GET", "/api/users/signin", Value::Null),
            ("PUT", "/api/users/signin", json!({ "admins": ["mai@example.com"] })),
            ("GET", "/api/audit", Value::Null),
            ("GET", "/api/roles", Value::Null),
        ] {
            let r = p.call(m, path, body, h).await;
            assert_eq!((r.status, r.error()), (403, "admins only"), "{m} {path}");
        }
        let info = p.get("/api/info", h).await.body;
        assert_eq!(info["configFile"], "", "no path of this computer");
        assert_eq!(info["terminals"], json!([]), "a list, as the page reads it");
    }
    // another site's page with her cookie
    let h = with(mai.clone(), &[("origin", "https://evil.example")]);
    assert_eq!(p.call("POST", "/api/me/tokens", json!({ "name": "x" }), &h).await.error(), "origin not allowed");
    assert_eq!(
        p.call(
            "POST",
            "/api/auth/login",
            json!({ "login": "mai", "password": PASSWORD }),
            &with(phone(), &[("origin", "https://evil.example")])
        )
        .await
        .status,
        403
    );
}

#[tokio::test]
async fn the_users_mode_is_never_skip_all() {
    let p = Purr::start().await;
    p.call("PUT", "/api/config", json!({ "defaultPermission": "bypassPermissions" }), &vec![]).await;
    let r = p.get("/api/users/settings", &vec![]).await.body;
    assert_eq!(
        r,
        json!({ "userPermission": "default", "set": false, "defaultPermission": "bypassPermissions", "sandbox": true, "bypass": false })
    );
    assert_eq!(p.call("PUT", "/api/users/settings", json!({ "userPermission": "bypassPermissions" }), &vec![]).await.status, 422);
    let r = p.call("PUT", "/api/users/settings", json!({ "userPermission": "acceptEdits" }), &vec![]).await.body;
    assert_eq!((&r["userPermission"], &r["set"]), (&json!("acceptEdits"), &json!(true)));
    let r = p.call("PUT", "/api/users/settings", json!({ "userPermission": null }), &vec![]).await.body;
    assert_eq!((&r["userPermission"], &r["set"]), (&json!("default"), &json!(false)));
}

// ── pairing ──

#[tokio::test]
async fn the_pairing_link_and_its_qr_code() {
    let p = Purr::start().await;
    let token = pair::token(&p.0.app, false).unwrap();
    let r = p.get("/api/pair", &vec![]).await.body;
    assert_eq!((r["link"].as_str(), &r["here"]), (Some(format!("{BASE}/?pair={token}").as_str()), &json!(true)));
    assert!(r["qr"].as_str().unwrap().contains("<path fill=\"#1d1b2e\""));
    let paired = with(phone(), &[("cookie", &format!("purrbot_pair={token}"))]);
    assert_eq!(p.get("/api/pair", &paired).await.body["here"], false);
    // the token itself, and a new one, only on this computer
    let r = p.call("POST", "/api/pair", json!({ "renew": true }), &paired).await;
    assert_eq!((r.status, r.error()), (403, "only from the computer running purrclaws"));
    assert_eq!(p.call("POST", "/api/pair", json!({}), &vec![]).await.body["token"], json!(token));
    let new = p.call("POST", "/api/pair", json!({ "renew": true }), &vec![]).await.body;
    assert_ne!(new["token"], json!(token));
    assert_eq!(p.get("/api/me", &paired).await.status, 401, "a new token unpairs every device");
    // no address for other devices: no link
    let s = Server::start().await;
    let v: Value = s.get("/api/pair").await.json().await.unwrap();
    assert_eq!((&v["link"], &v["qr"]), (&Value::Null, &Value::Null));
}

#[tokio::test]
async fn otel_is_for_admins() {
    let p = Purr::start().await;
    let r = p.0.ask(Method::POST, "/otel/v1/logs", &[("x-forwarded-for", "203.0.113.9")], Some("{}")).await;
    assert_eq!(error_status(r).await, 401);
}
async fn error_status(r: Response) -> u16 {
    if r.headers().get("content-type").is_some_and(|t| t.to_str().unwrap().starts_with("application/json")) {
        error(r).await.0
    } else {
        r.status().as_u16()
    }
}

// a stolen cookie or API token is not the password: whoever has one may not try them all
#[tokio::test]
async fn the_current_password_is_not_guessed_either() {
    let p = Purr::start().await;
    let mai = p.person("mai", "user").await;
    let key = p.token(&mai).await;
    let guess = |current: &str| {
        let (key, body) = (key.clone(), json!({ "current": current, "password": "another password" }));
        let p = &p;
        async move { p.call("POST", "/api/me/password", body, &key).await }
    };
    let all = futures::future::join_all((0..12).map(|i| guess(["a wrong one", "wrong as well"][i % 2]))).await;
    let n = |status: u16| all.iter().filter(|r| r.status == status).count();
    assert_eq!((n(401), n(429)), (5, 7));
    assert_eq!(guess(PASSWORD).await.error(), "too many tries: wait 15 minutes");
    assert_eq!(p.login("mai", PASSWORD, &phone()).await.status, 200, "she still signs in");
}

#[tokio::test]
async fn an_invite_link_leads_to_this_server() {
    let s = Server::start().await;
    let ask = async |origin: &str| {
        let r = s.ask(Method::POST, "/api/users/invite", &[("origin", origin)], Some(r#"{"login":"mai"}"#)).await;
        let v: Value = r.json().await.unwrap();
        v["link"].as_str().unwrap().split("/?invite=").next().unwrap().to_string()
    };
    assert_eq!(ask(&s.base).await, s.app.own_url());
    for other in ["http://localhost:5173", "http://127.0.0.1:9999", "http://localhost"] {
        let r = s.ask(Method::POST, "/api/users/invite", &[("origin", other)], Some(r#"{"login":"mai"}"#)).await;
        assert_eq!(error(r).await, (403, "origin not allowed".into()), "{other} is another program of this computer");
    }
}

#[tokio::test]
async fn an_open_event_stream_ends_with_the_right_to_hear_it() {
    use futures::StreamExt;
    let p = Purr::start().await;
    for change in [json!({ "status": "blocked" }), json!({ "role": "user" })] {
        let ada = p.person("ada", "admin").await;
        let h: Vec<(&str, &str)> = ada.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let mut stream = p.0.ask(Method::GET, "/api/events", &h, None).await.bytes_stream();
        let hello = stream.next().await.unwrap().unwrap();
        assert!(String::from_utf8_lossy(&hello).contains("hello"));
        assert_eq!(p.put("ada", change.clone()).await.status, 200);
        // whatever happens next, she does not hear of it
        p.0.app.bus.emit(purrclaws::core::bus::BusEvent::Tasks);
        let rest = async {
            let mut all = vec![];
            while let Some(Ok(b)) = stream.next().await {
                all.extend(b);
            }
            String::from_utf8(all).unwrap()
        };
        let rest = purrclaws::testing::ends("the stream", rest).await;
        assert!(!rest.contains("tasks"), "{change}: {rest}");
        let id = p.id("ada").await;
        p.call("DELETE", &format!("/api/users/{id}"), Value::Null, &vec![]).await;
    }
}

#[tokio::test]
async fn the_pairing_token_is_in_no_log() {
    let p = Purr::start().await;
    let token = pair::token(&p.0.app, false).unwrap();
    let mai = p.person("mai", "user").await;
    // with a cookie of her own the token is not looked at, and the request goes on to its route
    assert_eq!(p.get(&format!("/api/me?pair={token}"), &mai).await.status, 200);
    p.get(&format!("/api/me?pair={token}"), &phone()).await;
    let log = p.0.app.settings.data.join("");
    let mut looked = 0;
    for f in std::fs::read_dir(log).unwrap().flatten().filter(|f| f.path().is_file() && f.file_name() != "pair-token") {
        looked += 1;
        assert!(!String::from_utf8_lossy(&std::fs::read(f.path()).unwrap()).contains(&token), "{:?}", f.path());
    }
    assert!(looked > 1);
    // and the one in memory, which every admin can read
    let (kept, _) = p.0.app.log.follow(None);
    let kept = serde_json::to_string(&kept).unwrap();
    assert!(kept.contains("/api/me") && !kept.contains(&token), "{kept}");
}

// read as JSON, 64 MB of it took 2 GB of memory: two strangers ended the server
#[tokio::test]
async fn a_stranger_sends_little() {
    let p = Purr::start().await;
    let mai = p.person("mai", "user").await;
    let large = |bytes: usize| json!({ "login": "mai", "password": "x", "more": "a".repeat(bytes) });
    for path in ["/api/auth/login", "/api/auth/invite", "/api/auth/passkey/verify"] {
        let r = p.call("POST", path, large(70_000), &phone()).await;
        assert_eq!((r.status, r.error()), (413, "the request is too large"), "{path}");
    }
    assert_ne!(p.call("POST", "/api/auth/login", large(50_000), &phone()).await.status, 413);
    assert_ne!(p.call("POST", "/api/me/tokens", large(3_000_000), &mai).await.status, 413);
    assert_eq!(p.call("POST", "/api/me/tokens", large(5_000_000), &mai).await.status, 413);
    assert_ne!(p.call("POST", "/api/users/invite", large(6_000_000), &vec![]).await.status, 413, "an admin imports data");
}
