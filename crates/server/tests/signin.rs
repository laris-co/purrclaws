//! Sign-in plugins over real HTTP, with a stand-in for the plugin (as signin-e2e.test.ts had one): the browser goes out with
//! a state, comes back with it, and the server alone decides who that is. And the tailnet: a stand-in for tailscaled.

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::Server;
use purrclaws::App;
use purrclaws::host::manager::SigninButton;
use purrclaws::http::Fail;
use purrclaws::http::signin::{Installed, Outside};
use reqwest::{Method, Response};
use serde_json::{Value, json};

/// The code IS the person: "mai" is mai@example.com; "unverified" has no verified e-mail.
#[derive(Default)]
struct FakeId {
    asked: Mutex<Vec<(String, Value)>>,
}
#[async_trait::async_trait]
impl Outside for FakeId {
    fn buttons(&self, _: &App) -> Vec<SigninButton> {
        vec![SigninButton { id: "fake-signin".into(), label: "Sign in with <Fake> ID".into(), provider: "fakeid".into() }]
    }
    fn installed(&self, _: &App) -> Vec<Installed> {
        let one = |id: &str, name: &str, label: &str, provider: &str, proxy| Installed {
            id: id.into(),
            name: name.into(),
            label: label.into(),
            provider: provider.into(),
            proxy,
            on: true,
        };
        vec![
            one("fake-signin", "Fake ID", "Sign in with Fake ID", "fakeid", false),
            one("signin-tailnet", "Tailnet sign-in", "Tailnet login", "tailnet", true),
        ]
    }
    fn proxies(&self, _: &App) -> Vec<String> {
        vec!["tailnet".into()]
    }
    async fn call(&self, _: &Arc<App>, id: &str, method: &str, p: Value, _: Duration) -> Result<Value, Fail> {
        assert_eq!(id, "fake-signin");
        self.asked.lock().unwrap().push((method.into(), p.clone()));
        if method == "signin/start" {
            let q = url::form_urlencoded::Serializer::new(String::new())
                .append_pair("state", p["state"].as_str().unwrap())
                .append_pair("back", p["redirectUri"].as_str().unwrap())
                .finish();
            return Ok(json!({ "redirect": format!("https://id.example/auth?{q}") }));
        }
        match p["code"].as_str().unwrap() {
            "breaks" => Err(Fail::new(502, "the provider said <no>")),
            code => Ok(
                json!({ "subject": format!("sub-{code}"), "email": format!("{code}@Example.com"), "emailVerified": code != "unverified", "name": code, "role": "admin", "admin": true }),
            ),
        }
    }
}

const PHONE: (&str, &str) = ("x-forwarded-for", "198.51.100.9");
const ORIGIN: &str = "https://purr.example";

struct Purr {
    s: Server,
    fake: Arc<FakeId>,
}
struct Out {
    state: String,
    back: String,
    cookie: String,
}
impl Purr {
    async fn start() -> Self {
        let s = Server::start_with(|s| {
            s.pair_base = Some(ORIGIN.into());
            s.tailnet_users = vec!["owner@example.com".into()];
        })
        .await;
        let fake = Arc::new(FakeId::default());
        s.app.people.signin.stand_in(fake.clone());
        Self { s, fake }
    }
    async fn go(&self, h: &[(&str, &str)]) -> Response {
        self.s.ask(Method::GET, "/api/auth/signin/fake-signin", h, None).await
    }
    async fn out(&self) -> Out {
        let r = self.go(&[PHONE]).await;
        assert_eq!((r.status().as_u16(), r.headers()["cache-control"].to_str().unwrap()), (302, "no-store"));
        let to = url::Url::parse(r.headers()["location"].to_str().unwrap()).unwrap();
        let q = |k: &str| to.query_pairs().find(|(x, _)| x == k).unwrap().1.into_owned();
        let c = r.headers()["set-cookie"].to_str().unwrap();
        assert!(c.ends_with("; Path=/; Max-Age=600; HttpOnly; Secure; SameSite=Lax"), "{c}");
        Out { state: q("state"), back: q("back"), cookie: c.split(';').next().unwrap().into() }
    }
    async fn back(&self, query: &str, cookie: &str) -> (u16, String, Vec<String>) {
        let r =
            self.s.ask(Method::GET, &format!("/api/auth/signin/fake-signin/callback?{query}"), &[PHONE, ("cookie", cookie)], None).await;
        let set = r.headers().get_all("set-cookie").iter().map(|c| c.to_str().unwrap().to_string()).collect();
        (r.status().as_u16(), r.text().await.unwrap(), set)
    }
    async fn json(&self, m: Method, path: &str, h: &[(&str, &str)], body: Option<Value>) -> (u16, Value) {
        let r = self.s.ask(m, path, h, body.map(|b| b.to_string()).as_deref()).await;
        (r.status().as_u16(), r.json().await.unwrap_or_default())
    }
    fn audit(&self) -> Vec<Value> {
        let t = std::fs::read_to_string(self.s.app.settings.data.join("audit.jsonl")).unwrap();
        t.lines().map(|l| serde_json::from_str(l).unwrap()).filter(|l: &Value| l["action"] == "sign in with fake-signin").collect()
    }
}

#[tokio::test]
async fn the_button_and_what_settings_says() {
    let p = Purr::start().await;
    let page = p.s.ask(Method::GET, "/", &[PHONE], None).await.text().await.unwrap();
    assert!(page.contains("<a class=b href=\"/api/auth/signin/fake-signin\">Sign in with &#60;Fake&#62; ID</a>"), "{page}");
    let (_, v) = p
        .json(
            Method::GET,
            "/api/users/signin",
            &[PHONE, ("tailscale-user-login", "owner@example.com"), ("host", "chat.example.ts.net")],
            None,
        )
        .await;
    assert_eq!(
        v,
        json!({ "mode": "everything", "from": "default", "admins": [], "ways": ["password", "invite", "passkey", "signin", "tailnet", "token"], "plugins": [
            { "id": "fake-signin", "name": "Fake ID", "label": "Sign in with Fake ID", "kind": "redirect", "on": true, "ready": true, "waysBack": [
                "https://chat.example.ts.net/api/auth/signin/fake-signin/callback",
                "https://purr.example/api/auth/signin/fake-signin/callback",
                "http://localhost:0/api/auth/signin/fake-signin/callback"] },
            { "id": "signin-tailnet", "name": "Tailnet sign-in", "label": "Tailnet login", "kind": "proxy", "on": true, "ready": true, "waysBack": [] },
        ] })
    );
}

#[tokio::test]
async fn the_way_back_is_the_address_the_browser_came_by() {
    let p = Purr::start().await;
    let via = async |h: &[(&str, &str)]| -> String {
        let r = p.go(h).await;
        if r.status() != 302 {
            return r.status().as_u16().to_string();
        }
        let to = url::Url::parse(r.headers()["location"].to_str().unwrap()).unwrap();
        to.query_pairs().find(|(k, _)| k == "back").unwrap().1.trim_end_matches("/api/auth/signin/fake-signin/callback").into()
    };
    assert_eq!(p.out().await.back, "https://purr.example/api/auth/signin/fake-signin/callback");
    assert_eq!(via(&[PHONE, ("x-forwarded-host", "Purr.example.org")]).await, "https://purr.example.org");
    assert_eq!(via(&[PHONE, ("host", "box.example.net:8443")]).await, "https://box.example.net:8443");
    // a bare address or this computer's name from outside is no way back: PURRBOT_PAIR_BASE is
    for odd in ["198.51.100.4", "10.0.0.7:4747", "localhost:4747", "a b", "x.example/evil", "x.example@evil"] {
        assert_eq!(via(&[PHONE, ("x-forwarded-host", odd)]).await, ORIGIN, "{odd}");
    }
    // behind Cloudflare a gateway passes on the name the visitor typed; nobody else may say it
    let typed = [PHONE, ("x-forwarded-host", "purr.gateway.example"), ("x-original-host", "chat.example.com"), ("cf-ray", "1-BKK")];
    assert_eq!(via(&typed).await, "https://chat.example.com");
    assert_eq!(via(&typed[..3]).await, "https://purr.gateway.example");
    // this computer at another port than ours is another page
    assert_eq!(via(&[("host", "localhost:9")]).await, "400");
}

#[tokio::test]
async fn somebody_new_waits_and_the_admin_list_lets_in() {
    let p = Purr::start().await;
    let out = p.out().await;
    assert_eq!(out.cookie, format!("__Host-purrbot_signin={}", out.state));
    let (status, page, set) = p.back(&format!("code=mai&state={}", out.state), &out.cookie).await;
    assert_eq!(status, 403);
    assert!(page.contains("Waiting for approval") && page.contains("mai@example.com"));
    assert!(set.iter().all(|c| !c.contains("purrbot_user=")) && set[0].starts_with("__Host-purrbot_signin=; "), "{set:?}");
    // the plugin got the verifier, the nonce and the way back that went out, and the challenge fits
    {
        let asked = p.fake.asked.lock().unwrap();
        let (start, finish) = (&asked[0].1, &asked[1].1);
        use base64::Engine as _;
        let hash = <sha2::Sha256 as sha2::Digest>::digest(finish["verifier"].as_str().unwrap());
        assert_eq!(start["challenge"], base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(hash));
        assert_eq!((&start["nonce"], &start["redirectUri"]), (&finish["nonce"], &finish["redirectUri"]));
        assert!(start.get("verifier").is_none(), "the verifier never leaves with the browser");
    }
    let (status, _) = p.json(Method::PUT, "/api/users/signin", &[], Some(json!({ "admins": ["nat@example.com"] }))).await;
    assert_eq!(status, 200);
    let out = p.out().await;
    let (status, _, set) = p.back(&format!("code=nat&state={}", out.state), &out.cookie).await;
    assert_eq!(status, 302);
    let cookie = set.iter().find(|c| c.starts_with("__Host-purrbot_user=")).unwrap().split(';').next().unwrap();
    let (_, me) = p.json(Method::GET, "/api/me", &[PHONE, ("cookie", cookie)], None).await;
    assert_eq!((&me["login"], &me["role"], &me["how"]), (&json!("nat@example.com"), &json!("admin"), &json!("session")));
    let (_, people) = p.json(Method::GET, "/api/users", &[], None).await;
    assert_eq!(
        (&people[0]["login"], &people[0]["role"]),
        (&json!("mai@example.com"), &json!("user")),
        "the plugin's own \"role\" is nobody's"
    );
    assert_eq!((&people[1]["via"], &people[1]["links"][0]["provider"]), (&json!("signin"), &json!("fakeid")));
    // who, from where, and how it ended
    let log = p.audit();
    assert_eq!(
        (&log[0]["who"], &log[0]["result"], &log[0]["status"]),
        (&json!("mai@example.com"), &json!("waiting for approval"), &json!(403))
    );
    assert_eq!(
        (&log[1]["who"], &log[1]["result"], &log[1]["from"]),
        (&json!("nat@example.com"), &json!("signed in as admin"), &json!("198.51.100.9"))
    );
    // the one-time code is in no log
    let seen = serde_json::to_string(&p.s.app.log.follow(None).0).unwrap();
    assert!(seen.contains("/api/auth/signin/fake-signin/callback") && !seen.contains("code=nat"), "{seen}");
}

#[tokio::test]
async fn a_state_is_good_once_and_in_one_browser() {
    let p = Purr::start().await;
    let out = p.out().await;
    let q = format!("code=mai&state={}", out.state);
    assert_eq!(p.back(&q, "").await.0, 400, "another browser");
    assert_eq!(p.back(&q, &out.cookie).await.0, 400, "used up by that try");
    let (a, b) = (p.out().await, p.out().await);
    assert_eq!(p.back(&format!("code=mai&state={}", a.state), &b.cookie).await.0, 400, "somebody else's sign-in");
    assert_eq!(p.back("code=mai&state=", "__Host-purrbot_signin=").await.0, 400);
    assert_eq!(p.back(&format!("state={}", b.state), &b.cookie).await.0, 400, "no code");
    // the state of one plugin at another's address
    let c = p.out().await;
    let r =
        p.s.ask(Method::GET, &format!("/api/auth/signin/other/callback?code=mai&state={}", c.state), &[PHONE, ("cookie", &c.cookie)], None)
            .await;
    assert_eq!(r.status(), 400);
    assert!(p.fake.asked.lock().unwrap().iter().all(|(m, _)| m == "signin/start"), "the plugin was never asked about any of them");
}

#[tokio::test]
async fn words_from_the_address_are_never_shown_back() {
    let p = Purr::start().await;
    let out = p.out().await;
    let (status, page, _) = p.back(&format!("state={}&error=Call+555+to+unlock+%3Cb%3Enow", out.state), &out.cookie).await;
    assert_eq!(status, 401);
    assert!(page.contains("The sign-in stopped.") && !page.contains("555"));
    let out = p.out().await;
    let (_, page, _) = p.back(&format!("state={}&error=access_denied", out.state), &out.cookie).await;
    assert!(page.contains("You stopped the sign-in."));
    assert_eq!(p.back(&format!("code=mai&state={}", out.state), &out.cookie).await.0, 400, "the state went with it");
    for (code, words) in [("breaks", "the provider said &#60;no&#62;"), ("unverified", "a verified e-mail is needed")] {
        let out = p.out().await;
        let (status, page, _) = p.back(&format!("code={code}&state={}", out.state), &out.cookie).await;
        assert!(status == 502 && page.contains(words), "{status} {page}");
    }
    let r = p.s.ask(Method::GET, "/api/auth/signin/no-such", &[PHONE], None).await;
    assert_eq!(r.status(), 404);
}

#[tokio::test]
async fn one_address_has_twenty_open_and_pushes_nobody_out() {
    let p = Purr::start().await;
    let first = p.out().await;
    let from = [("x-forwarded-for", "9.9.9.9, 198.51.100.77")];
    for i in 0..20 {
        assert_eq!(p.go(&from).await.status(), 302, "{i}");
    }
    assert_eq!(p.go(&from).await.status(), 429);
    assert_eq!(p.go(&[("x-forwarded-for", "8.8.8.8, 198.51.100.77")]).await.status(), 429, "the first hop is the client's own word");
    assert_eq!(p.back(&format!("code=mai&state={}", first.state), &first.cookie).await.0, 403, "mine is still there (I wait for approval)");
}

#[tokio::test]
async fn owner_only_closes_the_plugins_way() {
    let p = Purr::start().await;
    let out = p.out().await;
    p.json(Method::PUT, "/api/users/signin", &[], Some(json!({ "mode": "owner" }))).await;
    assert_eq!(p.go(&[PHONE]).await.status(), 403);
    let (status, page, _) = p.back(&format!("code=mai&state={}", out.state), &out.cookie).await;
    assert!(status == 403 && page.contains("Sign-in is off"), "one that was on its way too");
    let page = p.s.ask(Method::GET, "/", &[PHONE], None).await.text().await.unwrap();
    assert!(!page.contains("Fake"));
}

// ── tailscaled's own socket ──

#[cfg(unix)]
#[tokio::test]
async fn the_owner_of_this_node_and_the_address_come_from_tailscaled() {
    use axum::routing::get;
    let s = Server::start_with(|_| {}).await;
    let owner = [("x-forwarded-for", "198.51.100.9"), ("tailscale-user-login", "Ann@example.com"), ("host", "box.example.ts.net")];
    assert_eq!(s.ask(Method::GET, "/api/me", &owner, None).await.status(), 401, "no socket: nobody owns anything");

    let asked: &'static AtomicUsize = Box::leak(Box::default());
    let down: &'static std::sync::atomic::AtomicBool = Box::leak(Box::default());
    let status = move || async move {
        if down.load(Ordering::Relaxed) {
            return Err(axum::http::StatusCode::SERVICE_UNAVAILABLE);
        }
        asked.fetch_add(1, Ordering::Relaxed);
        Ok(axum::Json(json!({ "BackendState": "Running", "Self": { "UserID": 77 }, "User": { "77": { "LoginName": "ann@example.com" } } })))
    };
    let serve =
        || async { axum::Json(json!({ "Web": { "box.example.net:443": { "Handlers": { "/": { "Proxy": "http://127.0.0.1:0" } } } } })) };
    let tailscaled = axum::Router::new().route("/localapi/v0/status", get(status)).route("/localapi/v0/serve-config", get(serve));
    let s = Server::start_with(|_| {}).await;
    let l = tokio::net::UnixListener::bind(s.app.env.var("TS_SOCKET").unwrap()).unwrap();
    tokio::spawn(async move { axum::serve(l, tailscaled).await });
    let all = futures::future::join_all((0..10).map(|_| s.ask(Method::GET, "/api/me", &owner, None))).await;
    for r in all {
        let me: Value = r.json().await.unwrap();
        assert_eq!((&me["login"], &me["role"], &me["how"]), (&json!("ann@example.com"), &json!("admin"), &json!("tailnet")));
    }
    assert_eq!(asked.load(Ordering::Relaxed), 1, "asked once for all of them");
    // a minute later tailscaled does not answer: she is still its owner, no stranger who waits
    down.store(true, Ordering::Relaxed);
    s.app.tailnet.ask_again();
    assert_eq!(s.ask(Method::GET, "/api/me", &owner, None).await.status(), 200);
    let bob = [("x-forwarded-for", "198.51.100.9"), ("tailscale-user-login", "bob@example.com"), ("host", "box.example.ts.net")];
    assert_eq!(s.ask(Method::GET, "/api/me", &bob, None).await.status(), 401);
    let v: Value = s.get("/api/pair").await.json().await.unwrap();
    assert!(v["link"].as_str().unwrap().starts_with("https://box.example.net/?pair="), "{v}");
    let v: Value = s.ask(Method::POST, "/api/auth/passkey/options", &[], None).await.json().await.unwrap();
    assert_eq!(v["rpId"], "box.example.net");
}
