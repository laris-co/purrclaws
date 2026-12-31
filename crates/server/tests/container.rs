//! What the compose install relies on: the server as docker/entrypoint.sh starts it, and a person at the computer around the
//! container. For the server that person comes from another address (the bridge's gateway), by the name 127.0.0.1.

mod common;

use std::io::{BufRead, BufReader};
use std::net::SocketAddr;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use axum::body::{Body, to_bytes};
use axum::extract::ConnectInfo;
use axum::http::Request;
use common::{Server, error};
use purr_engine::{Event, Outcome};
use purrclaws::http::pair;
use reqwest::Method;
use serde_json::{Value, json};
use tower::ServiceExt;

// ── the person at the computer ──

struct Got {
    status: u16,
    cookies: Vec<String>,
    text: String,
    body: Value,
}
impl Got {
    fn error(&self) -> &str {
        self.body["error"].as_str().unwrap_or_default()
    }
}

type Headers<'a> = &'a [(&'a str, &'a str)];
/// a browser at the published port, and a phone behind `tailscale serve`
const HERE: (&str, &str) = ("host", "127.0.0.1:4750");
const PHONE: [(&str, &str); 2] = [("host", "box.example.ts.net"), ("x-forwarded-for", "198.51.100.9")];

async fn container(change: impl FnOnce(&mut purrclaws::Settings)) -> Server {
    Server::start_with(|s| {
        s.host = "0.0.0.0".into();
        s.container = true;
        s.proxies = vec!["172.19.0.1".into()];
        s.published_port = Some(4750);
        s.glm_key_on_host = Some("secrets/glm_key".into());
        change(s);
    })
    .await
}

/// A request that comes through the published port: from the gateway.
async fn call(s: &Server, m: &str, path: &str, h: Headers<'_>, body: Value) -> Got {
    let mut r = Request::builder().method(m).uri(path);
    for (k, v) in h {
        r = r.header(*k, *v);
    }
    let body = if body.is_null() { Body::empty() } else { Body::from(body.to_string()) };
    let mut r = r.body(body).unwrap();
    r.extensions_mut().insert(ConnectInfo(SocketAddr::from(([172, 19, 0, 1], 50000))));
    let r = purrclaws::router(s.app.clone()).oneshot(r).await.unwrap();
    let status = r.status().as_u16();
    let cookies = r.headers().get_all("set-cookie").iter().map(|c| c.to_str().unwrap().to_string()).collect();
    let text = String::from_utf8_lossy(&to_bytes(r.into_body(), 1 << 20).await.unwrap()).into_owned();
    Got { status, cookies, body: serde_json::from_str(&text).unwrap_or_default(), text }
}

fn paired(token: &str) -> String {
    format!("purrbot_pair={token}")
}

#[tokio::test]
async fn the_printed_link_signs_a_browser_in_safari_too() {
    let s = container(|_| {}).await;
    let r = call(&s, "GET", "/", &[HERE], Value::Null).await;
    assert_eq!(r.status, 401);
    assert!(r.text.contains("<code>docker compose exec purrclaws purrbot pair</code>") && !r.text.contains("Pair a phone"), "{}", r.text);

    let token = pair::token(&s.app, false).unwrap();
    let link = format!("/?pair={token}");
    let r = call(&s, "GET", &link, &[HERE], Value::Null).await;
    // Safari keeps no Secure cookie that came over plain http
    assert_eq!((r.status, r.cookies), (302, vec![format!("purrbot_pair={token}; Path=/; Max-Age=31536000; HttpOnly; SameSite=Lax")]));
    let me = call(&s, "GET", "/api/me", &[HERE, ("cookie", &paired(&token))], Value::Null).await;
    assert_eq!((me.status, &me.body["how"]), (200, &json!("pair")));
    // over https, and behind any proxy, the word stays
    for h in [&PHONE[..], &[HERE, ("x-forwarded-for", "198.51.100.9")], &[("host", "192.0.2.7:4750")]] {
        assert!(call(&s, "GET", &link, h, Value::Null).await.cookies[0].contains("; Secure"), "{h:?}");
    }
    // the same for a person who signs in with a password
    let invite = s.ask(Method::POST, "/api/users/invite", &[], Some(r#"{"login":"mai","name":"Mai","role":"user"}"#)).await;
    let v: Value = invite.json().await.unwrap();
    let link = v["link"].as_str().unwrap();
    // the port the computer has, not the one the server has inside
    assert!(link.starts_with("http://127.0.0.1:4750/?invite="), "{link}");
    let invite = link.split("invite=").nth(1).unwrap().to_string();
    let r = call(&s, "POST", "/api/auth/invite", &[HERE], json!({ "token": invite, "password": "a long password" })).await;
    assert!(r.cookies[0].starts_with("purrbot_user=") && !r.cookies[0].contains("Secure"), "{:?}", r.cookies);
}

#[tokio::test]
async fn a_phone_is_paired_from_the_page_alone() {
    let s = container(|_| {}).await;
    let token = pair::token(&s.app, false).unwrap();
    let cookie = paired(&token);
    let here = [HERE, ("cookie", cookie.as_str())];
    let phone = [PHONE[0], PHONE[1], ("cookie", cookie.as_str())];
    let v = call(&s, "GET", "/api/pair", &here, Value::Null).await.body;
    // the published port: the page builds its `tailscale serve` command from it
    assert_eq!(v, json!({ "link": null, "qr": null, "port": 4750, "here": true, "container": true }));

    let say = |base: &str| json!({ "base": base });
    assert_eq!(call(&s, "POST", "/api/pair", &[HERE], say("https://box.example.ts.net")).await.status, 401);
    let r = call(&s, "POST", "/api/pair", &phone, say("https://evil.example")).await;
    assert_eq!((r.status, r.error()), (403, "only from the computer running purrclaws"));
    for bad in
        ["", "box", "http://box.example.ts.net", "https://", "https://a:b@box.example.ts.net", "javascript:alert(1)", "https://x y.z"]
    {
        let r = call(&s, "POST", "/api/pair", &here, say(bad)).await;
        assert_eq!(r.status, 400, "{bad}: {}", r.text);
    }
    assert!(call(&s, "GET", "/api/pair", &here, Value::Null).await.body["link"].is_null());
    // no address is longer than DNS allows: a longer one fits in no QR code, and the page would have nothing to show
    let long = format!("https://{}.example", "a".repeat(300));
    assert_eq!(call(&s, "POST", "/api/pair", &here, say(&long)).await.status, 400);
    // a page of another program on this computer is the same site for the cookie, not the same page: it may not say where
    // phones go, nor unpair them
    for origin in ["http://127.0.0.1:3000", "http://localhost:3000"] {
        let theirs = [HERE, ("cookie", cookie.as_str()), ("origin", origin)];
        for body in [say("https://theirs.example.com"), json!({ "renew": true })] {
            let r = call(&s, "POST", "/api/pair", &theirs, body.clone()).await;
            assert_eq!((r.status, r.error()), (403, "origin not allowed"), "{origin} {body}");
        }
    }
    let own = [HERE, ("cookie", cookie.as_str()), ("origin", "http://127.0.0.1:4750")];
    assert_eq!(call(&s, "POST", "/api/pair", &own, say("https://box.example.ts.net")).await.status, 200);
    // as `tailscale serve` prints it, and as people copy it
    for good in ["https://box.example.ts.net:4751/", " box.example.ts.net:4751 ", "https://box.example.ts.net:4751/#/pair"] {
        assert_eq!(call(&s, "POST", "/api/pair", &here, say(good)).await.status, 200, "{good}");
        let v = call(&s, "GET", "/api/pair", &here, Value::Null).await.body;
        assert_eq!(v["link"], format!("https://box.example.ts.net:4751/?pair={token}"), "{good}");
        assert!(v["qr"].as_str().is_some_and(|q| q.starts_with("<svg")));
    }
    // the phone opens the link and is in; it may not do what the computer may
    let r = call(&s, "GET", &format!("/?pair={token}"), &PHONE, Value::Null).await;
    assert!(r.status == 302 && r.cookies[0].contains("; Secure"));
    assert_eq!(call(&s, "GET", "/api/pair", &phone, Value::Null).await.body["here"], false);

    // .env counts more, and says so
    let s = container(|s| s.pair_base = Some("https://set.example.ts.net".into())).await;
    let cookie = paired(&pair::token(&s.app, false).unwrap());
    let r = call(&s, "POST", "/api/pair", &[HERE, ("cookie", &cookie)], say("https://box.example.ts.net")).await;
    assert!(r.status == 409 && r.error().contains("PURRBOT_PAIR_BASE"), "{}", r.text);
}

#[tokio::test]
async fn a_new_code_unpairs_the_phones_and_not_the_browser_that_asked() {
    let s = container(|s| s.pair_base = Some("https://box.example.ts.net".into())).await;
    let old = paired(&pair::token(&s.app, false).unwrap());
    let phone = [PHONE[0], PHONE[1], ("cookie", old.as_str())];
    let renew = json!({ "renew": true });
    assert_eq!(call(&s, "POST", "/api/pair", &phone, renew.clone()).await.status, 403);
    // a page whose own name points at this computer has no cookie of ours, and no name of ours
    let evil = [("host", "evil.example:4750"), ("cookie", old.as_str())];
    assert_eq!(call(&s, "POST", "/api/pair", &evil, renew.clone()).await.status, 403);

    let r = call(&s, "POST", "/api/pair", &[HERE, ("cookie", &old)], renew).await;
    let token = r.body["token"].as_str().unwrap();
    assert_ne!(paired(token), old);
    assert_eq!(r.cookies, [format!("purrbot_pair={token}; Path=/; Max-Age=31536000; HttpOnly; SameSite=Lax")]);
    assert_eq!(call(&s, "GET", "/api/me", &phone, Value::Null).await.status, 401);
    let v = call(&s, "GET", "/api/pair", &[HERE, ("cookie", &paired(token))], Value::Null).await.body;
    assert_eq!(v["link"], format!("https://box.example.ts.net/?pair={token}"));
}

#[tokio::test]
async fn outside_a_container_nothing_of_this_is_there() {
    let s = Server::start().await;
    let v: Value = s.get("/api/pair").await.json().await.unwrap();
    assert!(v.get("container").is_none() && v["port"] == s.app.port(), "{v}");
    let cookie = paired(&pair::token(&s.app, false).unwrap());
    let r = call(&s, "POST", "/api/pair", &[HERE, ("cookie", &cookie)], json!({ "renew": true })).await;
    assert_eq!(r.status, 403, "a published port of something else is not this computer");
}

/// `PURRBOT_HOST=0.0.0.0` alone is no container: where others reach that port, any of them can send `Host: 127.0.0.1`.
#[tokio::test]
async fn listening_on_every_address_is_not_yet_a_container() {
    let s = Server::start_with(|s| s.host = "0.0.0.0".into()).await;
    let cookie = paired(&pair::token(&s.app, false).unwrap());
    let someone = [HERE, ("cookie", cookie.as_str())];
    for body in [json!({ "renew": true }), json!({ "base": "https://theirs.example.com" })] {
        assert_eq!(call(&s, "POST", "/api/pair", &someone, body.clone()).await.status, 403, "{body}");
    }
    let v = call(&s, "GET", "/api/pair", &someone, Value::Null).await.body;
    assert!(v.get("container").is_none() && v["here"] == false, "{v}");
}

// ── the key ──

#[tokio::test]
async fn a_chat_says_how_the_key_gets_in_and_keeps_it() {
    let s = container(|s| s.real_engines = true).await;
    let dir = s.app.settings.home.to_string_lossy().into_owned();
    let ask = |engine: &str| json!({ "prompt": "x", "cwd": dir, "engine": engine }).to_string();
    let steps = "(umask 077; cat > secrets/glm_key)    # paste the key, press Enter, then Ctrl-D\n    docker compose restart";
    let (status, e) = error(s.ask(Method::POST, "/api/turn", &[], Some(&ask("thclaws"))).await).await;
    assert!(status == 409 && e.ends_with(steps), "{e}");

    // Z.ai refuses the key: the reason is in the chat when it is opened again
    struct Refused;
    #[async_trait::async_trait]
    impl purr_engine::Engine for Refused {
        fn id(&self) -> &'static str {
            "fake"
        }
        fn label(&self) -> &'static str {
            "Fake"
        }
        fn note(&self) -> &'static str {
            "refused by Z.ai"
        }
        async fn status(&self) -> purr_engine::Status {
            purr_engine::Status { ready: true, text: "here".into() }
        }
        async fn models(&self) -> purr_engine::Result<Vec<purr_engine::Model>> {
            Ok(vec![])
        }
        fn run(
            &self,
            _: purr_engine::Turn,
            _: std::sync::Arc<dyn purr_engine::Approver>,
            _: purr_engine::CancellationToken,
        ) -> purr_engine::Events {
            let id = purr_engine::new_session_id();
            Box::pin(futures::stream::iter([
                Event::Session { id, model: Some("zai/glm-5.4".into()), version: "Fake 1".into() },
                Event::Done(Outcome::failed("Z.ai refused the key (401): check it.")),
            ]))
        }
    }
    s.app.engines.add(std::sync::Arc::new(Refused));
    let said = s.ask(Method::POST, "/api/turn", &[], Some(&ask("fake"))).await.text().await.unwrap();
    let lines: Vec<Value> = said.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let why = lines.iter().find(|e| e["type"] == "error").unwrap()["message"].as_str().unwrap();
    assert!(why.starts_with("Z.ai refused the key (401)") && why.contains(steps), "{why}");
    let id = lines[0]["sessionId"].as_str().unwrap();
    let kept = s.get(&format!("/api/sessions/{id}")).await.text().await.unwrap();
    assert!(kept.contains("Z.ai refused the key (401)") && kept.contains("docker compose restart"), "{kept}");
}

// ── the program, as docker/entrypoint.sh starts it ──

struct Running(Child, String);
impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[tokio::test]
async fn the_program_takes_what_the_image_and_the_entrypoint_set() {
    let home = purrclaws::tempdir::Dir::new();
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap();
    let key = home.path().join("key");
    std::fs::write(&key, "made-up-key-123456\n").unwrap();
    let mut p = Command::new(env!("CARGO_BIN_EXE_purrclaws"))
        .env_clear()
        .envs(std::env::var_os("PATH").map(|v| ("PATH", v)))
        .envs([
            ("HOME", home.path().as_os_str()),
            ("PURRCLAWS_GLM_KEY_FILE", key.as_os_str()),
            ("PURRBOT_CHARTER", repo.join("charter").as_os_str()),
        ])
        .envs([
            ("PURRBOT_HOST", "0.0.0.0"),
            ("PURRCLAWS_CONTAINER", "1"),
            ("PURRBOT_PORT", "0"), // 4747 in the container; any free one here
            ("PURRCLAWS_PORT", "4750"),
            ("PURRCLAWS_GLM_MODEL", "zai/glm-made-up"),
            ("PURRCLAWS_GLM_KEY_ON_HOST", "secrets/glm_key"),
        ])
        .current_dir(&repo)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // what `docker compose logs` shows besides
    let logged = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let (errors, log) = (p.stderr.take().unwrap(), logged.clone());
    std::thread::spawn(move || {
        BufReader::new(errors).lines().map_while(Result::ok).for_each(|l| log.lock().unwrap().push(l));
    });
    let mut said = BufReader::new(p.stdout.take().unwrap()).lines().map_while(Result::ok);
    let port = said.find_map(|l| l.strip_prefix("purrclaws ")?.rsplit_once(':').map(|(_, p)| p.to_string())).expect("it says its port");
    let mut p = Running(p, format!("http://127.0.0.1:{port}"));
    std::thread::spawn(move || said.for_each(drop));
    let web = reqwest::Client::new();
    let get = async |path: &str| -> Value {
        let r = web.get(format!("{}{path}", p.1)).send().await.unwrap();
        assert_eq!(r.status(), 200, "{path}");
        r.json().await.unwrap()
    };
    // the healthcheck, and the token that becomes the link the start prints
    assert_eq!(get("/api/working").await, json!([]));
    let r: Value = web.post(format!("{}/api/pair", p.1)).json(&json!({})).send().await.unwrap().json().await.unwrap();
    assert!(r["token"].as_str().is_some_and(|t| t.len() == 32), "{r}");
    let v = get("/api/pair").await;
    assert_eq!((&v["port"], &v["container"]), (&json!(4750), &json!(true)));
    // the page asks this once, and promises no desktop
    assert_eq!(get("/api/info").await["container"], true);
    // a new code: the log's last link holds it, so `grep pair= | tail -1` does not end at a dead one
    let r: Value = web.post(format!("{}/api/pair", p.1)).json(&json!({ "renew": true })).send().await.unwrap().json().await.unwrap();
    let new = r["token"].as_str().unwrap().to_string();
    let link = format!("http://127.0.0.1:4750/?pair={new}");
    let last = || logged.lock().unwrap().iter().rev().find(|l| l.contains("pair=")).cloned();
    purrclaws::testing::until_so("the new link in the log", || last().is_some_and(|l| l.ends_with(&link))).await;
    // the team that comes with it
    let teams = get("/api/workspaces").await;
    let charter = teams.as_array().unwrap().iter().find(|w| w["source"]["type"] == "charter").expect("the charter's team");
    assert_eq!(charter["bots"], 5);
    assert!(home.path().join("charter/README.md").is_file(), "the copy a person changes");
    // the model of everybody who picked none
    let engines = get("/api/engines").await;
    let thclaws = engines.as_array().unwrap().iter().find(|e| e["id"] == "thclaws").unwrap();
    assert!(thclaws["ready"] == true && thclaws["status"].as_str().unwrap().ends_with("zai/glm-made-up"), "{thclaws}");

    // `docker compose stop`
    let t = Instant::now();
    assert!(Command::new("kill").arg(p.0.id().to_string()).status().unwrap().success());
    let end = loop {
        match p.0.try_wait().unwrap() {
            Some(s) => break s,
            None if t.elapsed() > Duration::from_secs(8) => panic!("it does not stop"),
            None => tokio::time::sleep(Duration::from_millis(20)).await,
        }
    };
    assert!(end.success(), "{end}");
}
