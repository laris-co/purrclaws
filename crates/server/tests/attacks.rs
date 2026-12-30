//! Attacks over real HTTP, each one a thing that worked once (docs/security.md has the list, `scripts/proof/attacks.mjs`
//! does them against a running server, in a real browser). As in tests/people.rs, `x-forwarded-for` makes a request a
//! visitor's.

mod common;

use std::time::Duration;

use common::{Server, error};
use futures::StreamExt;
use purrclaws::http::pair;
use purrclaws::workspaces::store;
use reqwest::{Method, Response};
use serde_json::{Value, json};

const PASSWORD: &str = "correct horse battery";
const PHONE: (&str, &str) = ("x-forwarded-for", "198.51.100.9");

fn cookies(r: &Response) -> Vec<String> {
    r.headers().get_all("set-cookie").iter().map(|c| c.to_str().unwrap().to_string()).collect()
}
/// The sign-in cookie of an answer, as the browser sends it back.
fn sign_in(r: &Response) -> String {
    let all = cookies(r);
    all.iter()
        .find(|c| c.contains("purrbot_user=") && !c.contains("Max-Age=0"))
        .unwrap_or_else(|| panic!("{all:?}"))
        .split(';')
        .next()
        .unwrap()
        .into()
}

struct Purr(Server);
impl Purr {
    async fn start() -> Self {
        Self(Server::start_with(|s| s.pair_base = Some("https://purr.example".into())).await)
    }
    async fn json(&self, m: Method, path: &str, h: &[(&str, &str)], body: Value) -> Response {
        let h = [&[("content-type", "application/json")], h].concat();
        self.0.ask(m, path, &h, Some(&body.to_string())).await
    }
    async fn post(&self, path: &str, h: &[(&str, &str)], body: Value) -> Response {
        self.json(Method::POST, path, h, body).await
    }
    async fn status(&self, path: &str, h: &[(&str, &str)]) -> u16 {
        self.0.ask(Method::GET, path, h, None).await.status().as_u16()
    }
    /// Somebody new, by an invite of this computer; their cookie on a phone.
    async fn person(&self, login: &str, role: &str) -> String {
        let v: Value = self.post("/api/users/invite", &[], json!({ "login": login, "role": role })).await.json().await.unwrap();
        let token = v["link"].as_str().unwrap().split("?invite=").nth(1).unwrap();
        sign_in(&self.post("/api/auth/invite", &[PHONE], json!({ "token": token, "password": PASSWORD })).await)
    }
    async fn login(&self, login: &str) -> String {
        sign_in(&self.post("/api/auth/login", &[PHONE], json!({ "login": login, "password": PASSWORD })).await)
    }
    async fn id(&self, login: &str) -> String {
        let all: Value = self.0.get("/api/users").await.json().await.unwrap();
        all.as_array().unwrap().iter().find(|u| u["login"] == login).unwrap()["id"].as_str().unwrap().into()
    }
    async fn change(&self, login: &str, change: Value) {
        let id = self.id(login).await;
        assert_eq!(self.json(Method::PUT, &format!("/api/users/{id}"), &[], change).await.status(), 200);
    }
    /// An API token of theirs, as the header that sends it.
    async fn token(&self, cookie: &str) -> (String, String) {
        let v: Value = self.post("/api/me/tokens", &[PHONE, ("cookie", cookie)], json!({ "name": "cli" })).await.json().await.unwrap();
        (v["meta"]["id"].as_str().unwrap().into(), format!("Bearer {}", v["token"].as_str().unwrap()))
    }
    /// The team "lab" with the bot "alpha", on the scripted engine.
    fn team(&self) {
        let cwd = self.0.app.settings.home.join("alpha");
        std::fs::create_dir_all(&cwd).unwrap();
        let team = json!({ "id": "lab", "name": "Lab", "kind": "team", "bots": [{ "id": "alpha", "name": "Alpha", "cwd": cwd, "engine": "fake" }] });
        store::save(&self.0.app, &serde_json::from_value(team).unwrap()).unwrap();
    }
    fn audit(&self) -> Vec<Value> {
        let text = std::fs::read_to_string(self.0.app.settings.data.join("audit.jsonl")).unwrap_or_default();
        text.lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }
    /// A slow turn of this person that is under way: its answer, which nobody has read to the end.
    async fn slow_turn(&self, h: &[(&str, &str)]) -> Response {
        let r = self.post("/api/turn", h, json!({ "prompt": "slow", "workspace": "lab", "bot": "alpha" })).await;
        assert_eq!(r.status(), 200);
        self.until(true).await;
        r
    }
    /// Waits until a turn runs, or none does.
    async fn until(&self, running: bool) {
        for _ in 0..200 {
            if self.0.app.chat.busy().is_empty() != running {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("still {}", if running { "no turn" } else { "a turn that runs" });
    }
}
async fn ends(r: Response, what: &str) {
    let mut s = r.bytes_stream();
    let all = async { while s.next().await.is_some_and(|b| b.is_ok()) {} };
    tokio::time::timeout(Duration::from_secs(4), all).await.unwrap_or_else(|_| panic!("{what}: still open"));
}

// ── a website its owner visits ──

#[tokio::test]
async fn the_page_of_another_program_on_this_computer_drives_nothing() {
    let p = Purr::start().await;
    let own = p.0.base.clone();
    for (origin, status) in [("http://localhost:3000", 403), ("http://127.0.0.1", 403), ("null", 403), (own.as_str(), 200)] {
        let r = p.post("/api/workspaces/new", &[("origin", origin)], json!({ "name": "Lab" })).await;
        assert_eq!(r.status(), status, "{origin}");
    }
}

#[tokio::test]
async fn another_page_does_not_see_whether_a_picture_is_there() {
    let p = Purr::start().await;
    let file = p.0.app.settings.home.join("a.png");
    std::fs::write(&file, "x").unwrap();
    let path = format!("/api/file?path={}", file.display());
    for site in ["cross-site", "same-site"] {
        for dest in ["image", "iframe", "script", "empty"] {
            assert_eq!(p.status(&path, &[("sec-fetch-site", site), ("sec-fetch-dest", dest)]).await, 403, "{site} {dest}");
        }
    }
    for ours in [
        vec![],
        vec![("sec-fetch-site", "same-origin"), ("sec-fetch-dest", "image")],
        vec![("sec-fetch-site", "cross-site"), ("sec-fetch-dest", "document")],
    ] {
        assert_eq!(p.status(&path, &ours).await, 200, "{ours:?}");
    }
    // a site the owner allows has no Origin on its pictures, only the page they are on
    let s = Server::start_with(|s| s.sites = vec!["https://site.example".into()]).await;
    let img = |from: &'static str| [("sec-fetch-site", "cross-site"), ("sec-fetch-dest", "image"), ("referer", from)];
    assert_eq!(s.ask(Method::GET, "/api/info", &img("https://site.example/"), None).await.status(), 200);
    assert_eq!(s.ask(Method::GET, "/api/info", &img("https://evil.example/"), None).await.status(), 403);
}

// a form in somebody's message, on our own page: its Origin is ours, and text/plain can be made to read as JSON
#[tokio::test]
async fn a_form_in_a_message_does_not_act_as_its_reader() {
    let p = Purr::start().await;
    let own = p.0.base.clone();
    let body = r#"{"name":"pwned","x":"="}"#;
    let form = [("origin", own.as_str()), ("content-type", "text/plain")];
    assert_eq!(p.0.ask(Method::POST, "/api/workspaces/new", &form, Some(body)).await.status(), 415);
    let navigates = [("sec-fetch-mode", "navigate"), ("content-type", "multipart/form-data; boundary=x")];
    assert_eq!(p.0.ask(Method::POST, "/api/upload?name=x", &navigates, Some("x")).await.status(), 415);
    // a text file from our page, and curl -d
    assert_eq!(p.0.ask(Method::POST, "/api/upload?name=x.txt", &form, Some("x")).await.status(), 200);
    let curl = [("content-type", "application/x-www-form-urlencoded")];
    assert_eq!(p.0.ask(Method::POST, "/api/workspaces/new", &curl, Some(r#"{"name":"Lab"}"#)).await.status(), 200);
}

#[tokio::test]
async fn what_the_browser_is_told() {
    let p = Purr::start().await;
    let of = |r: &Response, k: &str| r.headers().get(k).map(|v| v.to_str().unwrap().to_string()).unwrap_or_default();
    let app = p.0.get("/").await;
    assert!(of(&app, "content-security-policy").contains("frame-ancestors 'none'") && of(&app, "x-frame-options") == "DENY");
    let sign_in = p.0.ask(Method::GET, "/", &[PHONE], None).await;
    let csp = of(&sign_in, "content-security-policy");
    let word = csp.split("'nonce-").nth(1).unwrap().split('\'').next().unwrap().to_string();
    let page = sign_in.text().await.unwrap();
    assert!(page.contains(&format!("<script nonce=\"{word}\">")) && !page.contains("<script>") && csp.contains("frame-ancestors 'none'"));
    let api = p.0.get("/api/info").await;
    assert_eq!((of(&api, "x-content-type-options"), of(&api, "referrer-policy")), ("nosniff".into(), "same-origin".into()));
    assert_eq!(of(&api, "cross-origin-resource-policy"), "same-origin");
    assert_eq!(of(&p.0.ask(Method::GET, "/api/info", &[PHONE], None).await, "x-content-type-options"), "nosniff", "a refusal too");
    // a drawing keeps its own, stricter one
    let svg = p.0.app.settings.home.join("a.svg");
    std::fs::write(&svg, "<svg/>").unwrap();
    assert!(of(&p.0.get(&format!("/api/file?path={}", svg.display())).await, "content-security-policy").ends_with("sandbox"));
}

// ── a key that is over ──

#[tokio::test]
async fn what_is_open_ends_with_its_key() {
    let p = Purr::start().await;
    let ada = p.person("ada", "admin").await;
    let events = async |h: &[(&str, &str)]| {
        let r = p.0.ask(Method::GET, "/api/events", h, None).await;
        assert_eq!(r.status(), 200);
        r
    };
    // signing out: that cookie's stream, and no other
    let (one, two) = (p.login("ada").await, p.login("ada").await);
    let (a, b) = (events(&[PHONE, ("cookie", &one)]).await, events(&[PHONE, ("cookie", &two)]).await);
    assert_eq!(p.post("/api/auth/logout", &[PHONE, ("cookie", &one)], json!({})).await.status(), 200);
    ends(a, "signed out").await;
    assert!(tokio::time::timeout(Duration::from_millis(300), ends(b, "the other one")).await.is_err());
    // a new password: every other sign-in
    let (a, debug) = (events(&[PHONE, ("cookie", &two)]).await, p.0.ask(Method::GET, "/api/debug", &[PHONE, ("cookie", &two)], None).await);
    let new = json!({ "current": PASSWORD, "password": "another one, longer" });
    assert_eq!(p.post("/api/me/password", &[PHONE, ("cookie", &ada)], new).await.status(), 200);
    ends(a, "a new password").await;
    ends(debug, "the debug log").await;
    // an API token that is taken back
    let ben = p.person("ben", "admin").await;
    let (id, bearer) = p.token(&ben).await;
    let a = events(&[("authorization", &bearer)]).await;
    assert_eq!(p.0.ask(Method::DELETE, &format!("/api/me/tokens/{id}"), &[PHONE, ("cookie", &ben)], None).await.status(), 200);
    ends(a, "a revoked token").await;
    // a new pairing token unpairs every device
    let cookie = format!("purrbot_pair={}", pair::token(&p.0.app, false).unwrap());
    let a = events(&[PHONE, ("cookie", &cookie)]).await;
    assert_eq!(p.post("/api/pair", &[], json!({ "renew": true })).await.status(), 200);
    ends(a, "a new pairing token").await;
}

#[tokio::test]
async fn a_turn_ends_with_its_persons_rights_but_not_with_their_sign_in() {
    let p = Purr::start().await;
    p.team();
    let mai = p.person("mai", "user").await;
    let me = |c: &str| [PHONE, ("cookie", c)].map(|(k, v)| (k.to_string(), v.to_string()));
    let slow = async |c: &str| {
        let h = me(c);
        p.slow_turn(&h.each_ref().map(|(k, v)| (k.as_str(), v.as_str()))).await
    };
    // signing out ends what she hears of it, and the turn goes on
    let one = p.login("mai").await;
    let r = slow(&one).await;
    p.post("/api/auth/logout", &[PHONE, ("cookie", &one)], json!({})).await;
    ends(r, "the answer of somebody who signed out").await;
    assert_eq!(p.0.app.chat.busy().len(), 1);
    assert!(p.0.app.chat.stop(None, p.0.app.chat.busy().first().map(String::as_str)));
    p.until(false).await;
    // her new password: what somebody else began as her is over, her own is not
    let thief = p.login("mai").await;
    let r = slow(&thief).await;
    let again = p.post("/api/me/password", &[PHONE, ("cookie", &mai)], json!({ "current": PASSWORD, "password": PASSWORD })).await;
    p.until(false).await;
    drop(r);
    let mai = sign_in(&again);
    let _r = slow(&mai).await;
    let again = p.post("/api/me/password", &[PHONE, ("cookie", &mai)], json!({ "current": PASSWORD, "password": PASSWORD })).await;
    assert_eq!(again.status(), 200);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(p.0.app.chat.busy().len(), 1, "her own work goes on");
    // blocked: nothing of hers runs
    p.change("mai", json!({ "status": "blocked" })).await;
    p.until(false).await;
    // an admin who is one no more: their turn had no walls
    let ada = p.person("ada", "admin").await;
    let _r = slow(&ada).await;
    p.change("ada", json!({ "role": "user" })).await;
    p.until(false).await;
}

// another machine of the same tailnet, or another name of the same domain, may set a cookie for all of it
#[tokio::test]
async fn a_neighbour_cannot_put_its_own_sign_in_into_a_browser() {
    let p = Purr::start().await;
    let mai = p.person("mai", "user").await;
    assert!(mai.starts_with("__Host-purrbot_user="), "{mai}");
    assert_eq!(p.status("/api/me", &[PHONE, ("cookie", &mai)]).await, 200);
    let planted = mai.replace("__Host-", "");
    assert_eq!(p.status("/api/me", &[PHONE, ("cookie", &planted)]).await, 401);
    assert_eq!(p.status("/api/me", &[PHONE, ("cookie", &format!("{planted}x; {mai}"))]).await, 200, "hers counts, not the planted one");
    // on this computer itself, over plain http: no Secure, which Safari would not keep there
    let r = p.post("/api/auth/login", &[], json!({ "login": "mai", "password": PASSWORD })).await;
    let (set, here) = (cookies(&r)[0].clone(), sign_in(&r));
    assert!(here.starts_with("purrbot_user=") && !set.contains("Secure"), "{set}");
    assert_eq!(p.status("/api/me", &[("cookie", &here)]).await, 200);
    assert_eq!(p.status("/api/me", &[PHONE, ("cookie", &here)]).await, 401, "good only there");
    let r = p.0.ask(Method::GET, &format!("/?pair={}", pair::token(&p.0.app, false).unwrap()), &[], None).await;
    assert!(!cookies(&r)[0].contains("Secure"), "{:?}", cookies(&r));
}

// ── the audit log ──

#[tokio::test]
async fn no_way_past_the_audit_log() {
    let p = Purr::start().await;
    // pairing, written another way
    let token = pair::token(&p.0.app, false).unwrap();
    assert_eq!(p.status(&format!("/?%70air={token}"), &[PHONE]).await, 302);
    assert!(p.audit().iter().any(|l| l["action"] == "pair (accepted)"));
    // through /mcp: from where it really came
    let ada = p.person("ada", "admin").await;
    let (_, bearer) = p.token(&ada).await;
    let mcp = [PHONE, ("authorization", bearer.as_str()), ("accept", "application/json, text/event-stream")];
    let call = |path: &str, body: Value| json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "api_call", "arguments": { "method": "POST", "path": path, "body": body } } });
    p.post("/mcp", &mcp, call("/api/workspaces/new", json!({ "name": "Lab" }))).await;
    let line = p.audit().into_iter().find(|l| l["action"] == "POST /api/workspaces/new").unwrap();
    assert_eq!((line["who"].as_str(), line["from"].as_str()), (Some("user:ada (admin)"), Some(PHONE.1)));
    // ... so what only this computer may do is refused there
    let said = p.post("/mcp", &mcp, call("/api/pair", json!({ "renew": true }))).await.text().await.unwrap();
    assert!(said.contains("only from the computer running purrclaws"), "{said}");
    assert_eq!(pair::token(&p.0.app, false).unwrap(), token);
    // made-up fields in front, a body without an end
    let mut body: Value = (0..40).map(|n| (format!("a{n}"), json!("x".repeat(150)))).collect::<serde_json::Map<_, _>>().into();
    body["prompt"] = json!("the words");
    p.post("/api/turn", &[], body).await;
    let line = p.audit().pop().unwrap();
    assert_eq!((line["action"].as_str(), line["body"]["prompt"].as_str()), (Some("POST /api/turn"), Some("the words")));
    let wide = |v: Value| (0..30).map(|n| (format!("{n}{}", "k".repeat(500)), v.clone())).collect::<serde_json::Map<_, _>>().into();
    let huge: Value = wide(wide(wide(json!("x".repeat(100)))));
    p.post("/api/turn", &[], json!({ "prompt": "the words", "more": huge })).await;
    let line = p.audit().pop().unwrap();
    assert!(line["body"]["prompt"] == "the words" && line.to_string().len() < 12_000, "{}", line.to_string().len());
    // a stranger with a made-up cookie is no paired device, and the first address of a list is their own word
    p.post("/api/turn", &[("x-forwarded-for", "10.0.0.1, 203.0.113.7"), ("cookie", "purrbot_pair=guess")], json!({})).await;
    let line = p.audit().pop().unwrap();
    assert_eq!((line["who"].as_str(), line["from"].as_str()), (Some("tailnet (unpaired)"), Some("203.0.113.7")));
}

#[tokio::test]
async fn strangers_do_not_push_the_lines_out_of_sight() {
    let p = Purr::start().await;
    p.post("/api/workspaces/new", &[], json!({ "name": "Lab" })).await;
    let long = "x".repeat(5000);
    for n in 0..60 {
        p.post(&format!("/api/{long}{n}"), &[PHONE], json!({})).await;
    }
    let all = p.audit();
    assert_eq!(all.len(), 1 + 20, "so many of one address");
    assert!(all[20]["action"].as_str().unwrap().ends_with("not written down for 10 minutes)"));
    assert!(all.iter().all(|l| l.to_string().len() < 700));
    p.post("/api/x", &[("x-forwarded-for", "203.0.113.8")], json!({})).await;
    p.post("/api/workspaces/new", &[], json!({ "name": "Lab two" })).await;
    assert_eq!(p.audit().len(), all.len() + 2, "another address, and everything somebody really did");
}

// what a stranger may do without a key writes no line without an end either
#[tokio::test]
async fn nor_with_what_a_stranger_may_do() {
    let p = Purr::start().await;
    let long = "x".repeat(5000);
    for n in 0..30 {
        p.post(&format!("/api/auth/logout?pair={n}"), &[PHONE], json!({})).await;
        p.post("/api/auth/passkey/options", &[PHONE], json!({})).await;
        p.status(&format!("/api/auth/signin/{long}/callback?error={n}"), &[PHONE]).await;
    }
    let all = p.audit();
    assert_eq!(all.len(), 20, "so many of one address, whatever they are answered");
    assert!(all.iter().all(|l| l.to_string().len() < 700));
    // a website the owner visits asks from this computer: its refused requests are nobody's work here
    let big = json!({ "name": "x", "more": (0..30).map(|_| "y".repeat(150)).collect::<Vec<_>>() });
    for _ in 0..60 {
        assert_eq!(p.post("/api/workspaces/new", &[("origin", "https://evil.example")], big.clone()).await.status(), 403);
    }
    assert_eq!(p.audit().len(), 40, "and so many of other pages");
    // who gets in is written down all the same, from that very address
    p.person("mai", "user").await;
    p.login("mai").await;
    p.status(&format!("/?pair={}", pair::token(&p.0.app, false).unwrap()), &[PHONE]).await;
    let last: Vec<String> = p.audit()[40..].iter().map(|l| l["action"].as_str().unwrap().into()).collect();
    assert_eq!(last, ["POST /api/users/invite", "POST /api/auth/invite", "POST /api/auth/login", "pair (accepted)"]);
}

// a sign-in plugin's way back is a GET that anybody may call: it wrote a line each time, without an end
#[tokio::test]
async fn nor_through_the_way_back_from_a_sign_in() {
    let p = Purr::start().await;
    for n in 0..40 {
        p.status(&format!("/api/auth/signin/google/callback?error={n}"), &[PHONE]).await;
    }
    assert_eq!(p.audit().len(), 20);
}

// somebody with role user is known by name, and could still bury the lines under what they are refused
#[tokio::test]
async fn nor_by_a_person_who_is_refused_again_and_again() {
    let p = Purr::start().await;
    let mai = p.person("mai", "user").await;
    let before = p.audit().len();
    for _ in 0..40 {
        assert_eq!(p.post("/api/workspaces/new", &[PHONE, ("cookie", &mai)], json!({ "name": "x" })).await.status(), 403);
    }
    assert_eq!(p.audit().len() - before, 20);
}

// /mcp reads its body itself: the share of a person with role user holds there too
#[tokio::test]
async fn mcp_is_no_way_around_the_share_of_a_person() {
    let p = Purr::start().await;
    let mai = p.person("mai", "user").await;
    let (_, token) = p.token(&mai).await;
    let h = [PHONE, ("authorization", token.as_str()), ("accept", "application/json, text/event-stream")];
    let ping = |n: usize| json!({ "jsonrpc": "2.0", "id": 1, "method": "ping", "params": { "pad": vec![0; n] } });
    assert_eq!(p.post("/mcp", &h, ping(10)).await.status(), 200);
    assert_eq!(p.post("/mcp", &h, ping(6000)).await.status(), 413);
    assert_eq!(p.post("/mcp", &[("authorization", token.as_str()), h[2]], ping(10)).await.status(), 200);
}

// ── the hub, newly landed (#47): admins only, deny by default ──

// The hub drives other bots' sessions, so every route is admin-only in the role table. A stranger (no key) is turned
// away at the door (401), a signed-in person at the role check (403); only an admin — here, this computer — gets in.
#[tokio::test]
async fn the_hub_is_for_admins_only() {
    let p = Purr::start().await;
    let mai = p.person("mai", "user").await;
    // schema-valid requests, so a user is stopped by the role check (403), not the schema (422) which runs first
    let uuid = "11111111-2222-3333-4444-555555555555";
    let routes = [
        (Method::GET, "/api/orchestra/tree?ws=t&bot=t".to_string(), json!({})),
        (Method::POST, "/api/orchestra/send".to_string(), json!({ "ws": "t", "bot": "t", "text": "hi" })),
        (Method::POST, "/api/orchestra/reply".to_string(), json!({ "session": uuid, "text": "hi" })),
        (Method::POST, "/api/orchestra/sync".to_string(), json!({ "ws": "t", "bot": "t" })),
        (Method::GET, "/api/orchestra/sync/k3x9qa".to_string(), json!({})),
        (Method::POST, "/api/orchestra/sync/k3x9qa/report".to_string(), json!({ "session": uuid, "text": "hi" })),
    ];
    for (method, path, body) in &routes {
        let b = Some(body.to_string());
        let stranger = p.0.ask(method.clone(), path, &[PHONE, ("content-type", "application/json")], b.as_deref()).await;
        assert_eq!(stranger.status(), 401, "stranger {method} {path}");
        let user = [PHONE, ("cookie", &mai), ("content-type", "application/json")];
        let signed_in = p.0.ask(method.clone(), path, &user, b.as_deref()).await;
        assert_eq!(signed_in.status(), 403, "user {method} {path}");
    }
    // this computer is an admin: it passes the door and the role check, and reaches the handler (an unknown team is a 404)
    let admin = p.post("/api/orchestra/send", &[], json!({ "ws": "t", "bot": "t", "text": "hi" })).await;
    assert!(![401, 403].contains(&admin.status().as_u16()), "admin reaches the handler, got {}", admin.status());
}

// The terminal "runs anything", so it is admin-only too (#57), and herdr, the keeper and other machines with it (#49, #51).
// The terminal's own WebSocket, opened cross-site or by a stranger, is refused in a real browser too (scripts/proof/attacks.mjs).
#[tokio::test]
async fn the_terminal_and_herdr_are_for_admins_only() {
    let p = Purr::start().await;
    let mai = p.person("mai", "user").await;
    // the terminal is wired, so a user is refused at the role check (403); it never upgrades to a WebSocket
    assert_eq!(p.status("/api/term", &[PHONE]).await, 401, "stranger /api/term");
    assert_eq!(p.status("/api/term", &[PHONE, ("cookie", &mai)]).await, 403, "user /api/term");
    // herdr, the keeper and other machines: a stranger is turned away at the door (401); a user is refused (403), or 501
    // where no herdr runs on this machine — either way it never answers
    for path in ["/api/herdr", "/api/herdr/map", "/api/keep", "/api/machines"] {
        assert_eq!(p.status(path, &[PHONE]).await, 401, "stranger {path}");
        let user = p.status(path, &[PHONE, ("cookie", &mai)]).await;
        assert!([403, 501].contains(&user), "user {path} refused, got {user}");
    }
}

// ── what one person may use up ──

#[tokio::test]
async fn a_person_does_not_fill_the_disk_or_the_memory() {
    let p = Purr::start().await;
    let mai = p.person("mai", "user").await;
    p.0.app.chat.limits.write().unwrap().disk_mb = 1.0;
    let up = async |h: &[(&str, &str)]| p.0.ask(Method::POST, "/api/upload?name=x", h, Some(&"x".repeat(400_000))).await;
    for status in [200, 200, 429, 429] {
        assert_eq!(up(&[PHONE, ("cookie", &mai)]).await.status(), status);
    }
    assert_eq!(up(&[]).await.status(), 200, "an admin's are not counted");
    // 4 MB of this became 160 MB when it was read
    let many = format!("{{\"prompt\":\"x\",\"more\":[{}0]}}", "0,".repeat(10_000));
    let r = p.0.ask(Method::POST, "/api/turn", &[PHONE, ("cookie", &mai)], Some(&many)).await;
    assert_eq!(error(r).await, (413, "the request is too large".into()));
}

// everybody behind one address (an office, a container's published port) signs in through it
#[tokio::test]
async fn a_stranger_who_sends_slowly_keeps_nobody_from_signing_in() {
    use tokio::io::AsyncWriteExt;
    let p = Purr::start().await;
    p.person("mai", "user").await;
    let mut held = vec![];
    for _ in 0..20 {
        let mut c = tokio::net::TcpStream::connect(p.0.base.trim_start_matches("http://")).await.unwrap();
        let head = format!(
            "POST /api/auth/login HTTP/1.1\r\nhost: x\r\n{}: {}\r\ncontent-type: application/json\r\ncontent-length: 99\r\n\r\n{{",
            PHONE.0, PHONE.1
        );
        c.write_all(head.as_bytes()).await.unwrap();
        held.push(c);
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    tokio::time::timeout(Duration::from_secs(5), p.login("mai")).await.expect("mai waits for a stranger");
}
