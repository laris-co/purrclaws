//! Passkeys. The answers in fixtures/passkeys.json were made by made-up devices of every kind and taken by the Bun
//! server's own library (fixtures/passkeys.ts): the same must be taken here, and the same key kept. Then every way to
//! bend one. The whole round, with a device that signs, runs over real HTTP.

mod common;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ciborium::{Value as Cbor, cbor};
use common::Server;
use p256::ecdsa::signature::Signer;
use purrclaws::http::passkeys::{self, Party, check_new, check_sign_in};
use purrclaws::http::users;
use reqwest::Method;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

fn recorded() -> (Party, Value) {
    let v: Value = serde_json::from_str(include_str!("fixtures/passkeys.json")).unwrap();
    (Party { rp: v["rp"].as_str().unwrap().into(), origin: v["origin"].as_str().unwrap().into() }, v["keys"].clone())
}
fn text(v: &Value) -> &str {
    v.as_str().unwrap()
}

#[test]
fn every_kind_of_key_the_old_server_took() {
    let (party, keys) = recorded();
    assert_eq!(keys.as_array().unwrap().len(), 8);
    for k in keys.as_array().unwrap() {
        let name = format!("{} {}", k["kind"], k["fmt"]);
        let new = check_new(&k["added"], text(&k["challenge"]), &party).unwrap_or_else(|e| panic!("{name}: {e}"));
        let kept = &k["kept"];
        assert_eq!((new.id.as_str(), new.public_key.as_str()), (text(&kept["id"]), text(&kept["publicKey"])), "{name}");
        assert_eq!((json!(new.counter), json!(new.transports)), (kept["counter"].clone(), kept["transports"].clone()), "{name}");
        let used = |c: u64| check_sign_in(&k["used"], text(&k["signInChallenge"]), &party, "u_mai", &new.public_key, c);
        assert_eq!(used(new.counter), Ok(k["counter"].as_u64().unwrap()), "{name}");
        // a counter that did not go up is a copied key, or the same answer again
        for seen in [9, 10] {
            assert_eq!(used(seen).unwrap_err(), format!("Response counter value 9 was lower than expected {seen}"));
        }
    }
}

#[test]
fn a_bent_answer_is_refused() {
    let (party, keys) = recorded();
    for k in keys.as_array().unwrap() {
        let key = text(&k["kept"]["publicKey"]);
        let (c1, c2) = (text(&k["challenge"]), text(&k["signInChallenge"]));
        let bend = |v: &Value, path: &str, new: Value| {
            let mut v = v.clone();
            *v.pointer_mut(path).unwrap() = new;
            v
        };
        // one bit of what the device signed, of the signature, of the page's part
        let flip = |v: &Value, path: &str, at: usize| {
            let mut b = URL_SAFE_NO_PAD.decode(v.pointer(path).unwrap().as_str().unwrap()).unwrap();
            let at = at % b.len();
            b[at] ^= 1;
            bend(v, path, json!(URL_SAFE_NO_PAD.encode(b)))
        };
        let used = |a: &Value, c: &str, p: &Party, who: &str, key: &str| check_sign_in(a, c, p, who, key, 0);
        for (path, at) in [
            ("/response/signature", 20),
            ("/response/signature", 60),
            ("/response/authenticatorData", 3),
            ("/response/authenticatorData", 36),
            ("/response/clientDataJSON", 40),
        ] {
            assert!(used(&flip(&k["used"], path, at), c2, &party, "u_mai", key).is_err(), "{} {path} {at}", k["kind"]);
        }
        let elsewhere = Party { rp: party.rp.clone(), origin: "https://evil.example".into() };
        assert!(used(&k["used"], c2, &elsewhere, "u_mai", key).unwrap_err().contains("Unexpected response origin"));
        let other = Party { rp: "evil.example".into(), origin: party.origin.clone() };
        assert_eq!(used(&k["used"], c2, &other, "u_mai", key).unwrap_err(), "Unexpected RP ID hash");
        assert!(used(&k["used"], c1, &party, "u_mai", key).unwrap_err().contains("challenge"));
        assert!(used(&k["used"], "", &party, "u_mai", key).is_err());
        assert_eq!(used(&k["used"], c2, &party, "u_ben", key).unwrap_err(), "that passkey is somebody else's");
        assert!(used(&bend(&k["used"], "/type", json!("password")), c2, &party, "u_mai", key).is_err());
        assert!(used(&bend(&k["used"], "/rawId", json!("AAAA")), c2, &party, "u_mai", key).is_err());
        for bad in ["", "!", "AAAA", text(&k["used"]["id"])] {
            assert!(used(&k["used"], c2, &party, "u_mai", bad).is_err(), "a broken kept key");
            for path in ["/response/signature", "/response/authenticatorData", "/response/clientDataJSON"] {
                assert!(used(&bend(&k["used"], path, json!(bad)), c2, &party, "u_mai", key).is_err());
            }
            assert!(check_new(&bend(&k["added"], "/response/attestationObject", json!(bad)), c1, &party).is_err());
        }
        // an answer for signing in adds no key, and the other way round
        assert!(check_new(&k["used"], c2, &party).is_err() && used(&k["added"], c1, &party, "u_mai", key).is_err());
        assert!(check_new(&k["added"], c1, &elsewhere).is_err() && check_new(&k["added"], c1, &other).is_err());
        assert!(check_new(&bend(&k["added"], "/id", json!("AAAA")), c1, &party).is_err());
    }
    // a key signs for itself only
    let of = |kind: &str| keys.as_array().unwrap().iter().filter(|k| k["kind"] == kind).cloned().collect::<Vec<_>>();
    for kind in ["ES256", "ES384", "EdDSA", "RS256"] {
        let two = of(kind);
        let e = check_sign_in(&two[0]["used"], text(&two[0]["signInChallenge"]), &party, "u_mai", text(&two[1]["kept"]["publicKey"]), 0);
        assert_eq!(e.unwrap_err(), "the signature is wrong", "{kind}");
    }
}

/// A device in software: ES256, as most phones.
struct Device {
    id: Vec<u8>,
    key: p256::ecdsa::SigningKey,
    counter: u32,
    flags: u8,
}
impl Device {
    fn new(id: &str) -> Self {
        let secret: [u8; 32] = Sha256::digest(id).into();
        Self { id: id.as_bytes().to_vec(), key: p256::ecdsa::SigningKey::from_slice(&secret).unwrap(), counter: 0, flags: 0x05 }
    }
    fn name(&self) -> String {
        URL_SAFE_NO_PAD.encode(&self.id)
    }
    fn auth(&mut self, rp: &str, key: bool) -> Vec<u8> {
        self.counter += 1;
        let mut a = Sha256::digest(rp).to_vec();
        a.push(self.flags | if key { 0x40 } else { 0 });
        a.extend(self.counter.to_be_bytes());
        if key {
            let point = self.key.verifying_key().to_encoded_point(false);
            let (x, y) = (Cbor::Bytes(point.x().unwrap().to_vec()), Cbor::Bytes(point.y().unwrap().to_vec()));
            a.extend([0; 16]);
            a.extend((self.id.len() as u16).to_be_bytes());
            a.extend(&self.id);
            ciborium::into_writer(&cbor!({ 1 => 2, 3 => -7, -1 => 1, -2 => x, -3 => y }).unwrap(), &mut a).unwrap();
        }
        a
    }
    fn client(kind: &str, options: &Value, origin: &str) -> Vec<u8> {
        json!({ "type": kind, "challenge": options["challenge"], "origin": origin, "crossOrigin": false }).to_string().into_bytes()
    }
    fn add(&mut self, options: &Value, origin: &str) -> Value {
        let auth = self.auth(options["rp"]["id"].as_str().unwrap(), true);
        let mut object = vec![];
        ciborium::into_writer(&cbor!({ "fmt" => "none", "attStmt" => {}, "authData" => Cbor::Bytes(auth) }).unwrap(), &mut object).unwrap();
        let b = |x: &[u8]| URL_SAFE_NO_PAD.encode(x);
        json!({ "id": self.name(), "rawId": self.name(), "type": "public-key", "clientExtensionResults": {},
            "response": { "clientDataJSON": b(&Self::client("webauthn.create", options, origin)), "attestationObject": b(&object), "transports": ["internal"] } })
    }
    fn sign(&mut self, options: &Value, origin: &str) -> Value {
        let (auth, client) = (self.auth(options["rpId"].as_str().unwrap(), false), Self::client("webauthn.get", options, origin));
        let s: p256::ecdsa::Signature = self.key.sign(&[auth.as_slice(), &Sha256::digest(&client)].concat());
        let b = |x: &[u8]| URL_SAFE_NO_PAD.encode(x);
        json!({ "id": self.name(), "rawId": self.name(), "type": "public-key", "clientExtensionResults": {},
            "response": { "clientDataJSON": b(&client), "authenticatorData": b(&auth), "signature": b(s.to_der().as_bytes()) } })
    }
}

const ORIGIN: &str = "https://purr.example";
struct Purr(Server);
impl Purr {
    async fn start() -> Self {
        Self(Server::start_with(|s| s.pair_base = Some(ORIGIN.into())).await)
    }
    async fn post(&self, path: &str, body: Value, who: &str) -> (u16, Value, String) {
        let r = self.0.ask(Method::POST, path, &[("x-forwarded-for", "198.51.100.9"), ("cookie", who)], Some(&body.to_string())).await;
        let cookie = r.headers().get("set-cookie").map(|c| c.to_str().unwrap().split(';').next().unwrap().to_string()).unwrap_or_default();
        (r.status().as_u16(), r.json().await.unwrap(), cookie)
    }
    async fn person(&self, login: &str) -> String {
        let (_, token) = users::invite(&self.0.app, login, None, None, &purrclaws::http::Who::local()).unwrap();
        self.post("/api/auth/invite", json!({ "token": token, "password": "correct horse battery" }), "").await.2
    }
    async fn add(&self, d: &mut Device, who: &str) -> (u16, Value) {
        let (status, options, _) = self.post("/api/me/passkeys/options", json!({}), who).await;
        assert_eq!(status, 200, "{options}");
        let (status, v, _) =
            self.post("/api/me/passkeys/verify", json!({ "name": " Tablet ", "credential": d.add(&options, ORIGIN) }), who).await;
        (status, v)
    }
    async fn sign_in(&self, d: &mut Device, origin: &str) -> (u16, Value, String) {
        let (_, options, _) = self.post("/api/auth/passkey/options", json!({}), "").await;
        self.post("/api/auth/passkey/verify", d.sign(&options, origin), "").await
    }
}

#[tokio::test]
async fn add_one_and_sign_in_with_it() {
    let p = Purr::start().await;
    let mai = p.person("mai").await;
    let (_, o, _) = p.post("/api/me/passkeys/options", json!({}), &mai).await;
    let id = users::by_login(&p.0.app, "mai").unwrap().id;
    let mut want = json!({
        "challenge": o["challenge"], "rp": { "name": "purrclaws", "id": "purr.example" },
        "user": { "id": URL_SAFE_NO_PAD.encode(&id), "name": "mai", "displayName": "mai" },
        "pubKeyCredParams": [{ "alg": -35, "type": "public-key" }, { "alg": -8, "type": "public-key" }, { "alg": -7, "type": "public-key" }, { "alg": -257, "type": "public-key" }],
        "timeout": 60000, "attestation": "none", "excludeCredentials": [],
        "authenticatorSelection": { "residentKey": "required", "userVerification": "preferred", "requireResidentKey": true },
        "extensions": { "credProps": true }, "hints": []
    });
    assert_eq!(o, want);
    let mut d = Device::new("a tablet");
    let (status, v) = p.add(&mut d, &mai).await;
    assert_eq!((status, &v["name"], &v["id"]), (200, &json!("Tablet"), &json!(d.name())), "{v}");
    let (_, o, _) = p.post("/api/me/passkeys/options", json!({}), &mai).await;
    want["excludeCredentials"] = json!([{ "id": d.name(), "transports": ["internal"], "type": "public-key" }]);
    want["challenge"] = o["challenge"].clone();
    assert_eq!(o, want, "the browser is told which device has one already");
    let (status, me, cookie) = p.sign_in(&mut d, ORIGIN).await;
    assert_eq!((status, &me["login"], &me["how"]), (200, &json!("mai"), &json!("session")), "{me}");
    let r = p.0.ask(Method::GET, "/api/me", &[("x-forwarded-for", "198.51.100.9"), ("cookie", &cookie)], None).await;
    assert_eq!(r.status(), 200);
    let u = users::by_login(&p.0.app, "mai").unwrap();
    assert_eq!((u.passkeys[0].counter, u.passkeys[0].last_used.is_some()), (u64::from(d.counter), true));
    // it goes with "no password", which closes the sign-in she had
    purrclaws::http::signin::set(&p.0.app, Some("nopassword"), None, &purrclaws::http::Who::local()).unwrap();
    assert_eq!(p.sign_in(&mut d, ORIGIN).await.0, 200);
    let gone = p.0.ask(Method::DELETE, &format!("/api/me/passkeys/{}", d.name()), &[("cookie", &cookie)], None).await;
    assert_eq!(gone.status(), 200);
    assert_eq!(p.sign_in(&mut d, ORIGIN).await.0, 401);
}

#[tokio::test]
async fn what_does_not_sign_in() {
    let p = Purr::start().await;
    let (mai, ben) = (p.person("mai").await, p.person("ben").await);
    let mut d = Device::new("mai's phone");
    assert_eq!(p.add(&mut d, &mai).await.0, 200);
    let no = json!({ "error": "that passkey did not sign in" });
    let refused = |r: (u16, Value, String)| assert_eq!((r.0, r.1, r.2.as_str()), (401, no.clone(), ""));
    refused(p.sign_in(&mut d, "https://evil.example").await);
    refused(p.sign_in(&mut Device::new("nobody's"), ORIGIN).await);
    // a challenge is good once, and only the one that was given
    let (_, options, _) = p.post("/api/auth/passkey/options", json!({}), "").await;
    let answer = d.sign(&options, ORIGIN);
    assert_eq!(p.post("/api/auth/passkey/verify", answer.clone(), "").await.0, 200);
    refused(p.post("/api/auth/passkey/verify", answer, "").await);
    refused(p.post("/api/auth/passkey/verify", d.sign(&json!({ "rpId": "purr.example", "challenge": "made-up" }), ORIGIN), "").await);
    // the one for a new key does not sign in
    let (_, new, _) = p.post("/api/me/passkeys/options", json!({}), &mai).await;
    refused(
        p.post("/api/auth/passkey/verify", d.sign(&json!({ "rpId": "purr.example", "challenge": new["challenge"] }), ORIGIN), "").await,
    );
    // a device that did not check who holds it, or was not touched
    for flags in [0x01, 0x04, 0x00] {
        d.flags = flags;
        refused(p.sign_in(&mut d, ORIGIN).await);
    }
    d.flags = 0x05;
    // somebody else's challenge, and somebody else's passkey under their own name
    let (_, for_mai, _) = p.post("/api/me/passkeys/options", json!({}), &mai).await;
    let mut other = Device::new("ben's phone");
    let r = p.post("/api/me/passkeys/verify", json!({ "credential": other.add(&for_mai, ORIGIN) }), &ben).await;
    assert_eq!((r.0, r.1["error"].as_str()), (400, Some("that passkey could not be added: try again")));
    let mut same_id = Device { key: other.key.clone(), ..Device::new("mai's phone") };
    let r = p.add(&mut same_id, &ben).await;
    assert_eq!((r.0, r.1["error"].as_str()), (400, Some("that passkey could not be added: it is in use here already")));
    assert_eq!(p.sign_in(&mut d, ORIGIN).await.1["login"], "mai", "and hers still is hers");
    // a blocked person's
    let id = users::by_login(&p.0.app, "mai").unwrap().id;
    p.0.ask(Method::PUT, &format!("/api/users/{id}"), &[], Some(r#"{"status":"blocked"}"#)).await;
    refused(p.sign_in(&mut d, ORIGIN).await);
}

#[tokio::test]
async fn passkeys_are_for_this_servers_own_address() {
    let p = Purr::start().await;
    let evil = [("x-forwarded-for", "198.51.100.9"), ("host", "evil.example"), ("x-forwarded-host", "evil.example")];
    let r: Value = p.0.ask(Method::POST, "/api/auth/passkey/options", &evil, None).await.json().await.unwrap();
    assert_eq!(
        (r["rpId"].as_str(), r["userVerification"].as_str(), r["timeout"].as_u64()),
        (Some("purr.example"), Some("preferred"), Some(60000))
    );
    assert!(r.get("allowCredentials").is_none() && r["challenge"].as_str().unwrap().len() == 43);
    // no https address: only this computer's own page
    let s = Server::start().await;
    let words = "passkeys work on this purrclaws's https address (tailscale serve) or http://localhost";
    let ask = async |origin: &str| -> (u16, Value) {
        let r = s.ask(Method::POST, "/api/auth/passkey/options", &[("origin", origin)], None).await;
        (r.status().as_u16(), r.json().await.unwrap())
    };
    let port = s.base.rsplit(':').next().unwrap().parse::<u16>().unwrap();
    // the test server listens on a port its settings do not know: 0
    assert_eq!(s.app.port(), 0);
    assert_eq!(ask(&format!("http://localhost:{port}")).await, (400, json!({ "error": words })), "another port is another page");
}

#[test]
fn a_challenge_lives_once_and_for_one_person() {
    let c = passkeys::Challenges::default();
    let here = Party { rp: "a.example".into(), origin: "https://a.example".into() };
    let there = Party { rp: "b.example".into(), origin: "https://b.example".into() };
    for (n, (user, party, good)) in [(None, &here, true), (Some("u_1"), &here, false), (None, &there, false)].into_iter().enumerate() {
        let k = format!("c{n}");
        c.keep(&k, None, &here);
        assert_eq!(c.take(&k, user, party), good);
        assert!(!c.take(&k, None, &here), "used up, right or wrong");
    }
    c.keep("mine", Some("u_1"), &here);
    assert!(!c.take("mine", Some("u_2"), &here));
    // thousands asked for by a stranger push out the oldest, never grow without end
    for i in 0..10_050 {
        c.keep(&format!("n{i}"), None, &here);
    }
    assert!(c.take("n10049", None, &here) && !c.take("n0", None, &here));
}
