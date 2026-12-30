//! Passkeys (WebAuthn): what the browser is asked, and the checks of what it answers. The same as the Bun server's library
//! (@simplewebauthn/server 14) made and checked, for the same stored keys: a credential id and a COSE public key, both
//! base64url, a counter.
//!
//! An answer counts when all of this holds:
//!   - its challenge is one of ours, not used before and not older than 5 minutes ([`Challenges`]);
//!   - it was made on this server's own page (origin) and for its name (the hash of the rp id), not inside another site;
//!   - the person touched the device; for signing in, the device also checked who they are (a PIN, a face, a finger);
//!   - the signature is right, and the device's counter went up (a copied key shows itself there).
//!
//! We ask for no attestation (who made the device), so only `none` and a device that vouches for itself are read. The
//! keys are ES256, ES384, EdDSA and RS256 (Windows Hello), checked in pure Rust.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::alphabet::URL_SAFE;
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig};
use base64::engine::{DecodePaddingMode, general_purpose::URL_SAFE_NO_PAD};
use ciborium::Value as Cbor;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::pair::random;
use super::users::User;

/// COSE's numbers of the signature kinds we take, in the order the browser is told.
const ALGORITHMS: [i64; 4] = [-35, -8, -7, -257];
const LIVES: Duration = Duration::from_secs(5 * 60);
/// Anybody may ask for a sign-in challenge: so many are kept, then the oldest goes.
const MAX_CHALLENGES: usize = 10_000;

/// The one address passkeys are for: this server's own name and origin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Party {
    pub rp: String,
    pub origin: String,
}

#[derive(Debug, Clone)]
struct Waiting {
    /// whose new passkey it is for; `None`: somebody signing in
    user: Option<String>,
    rp: String,
    since: Instant,
}
/// The challenges that wait for an answer.
#[derive(Default)]
pub struct Challenges(Mutex<HashMap<String, Waiting>>);
impl Challenges {
    pub fn keep(&self, challenge: &str, user: Option<&str>, party: &Party) {
        let mut all = self.0.lock().unwrap_or_else(|p| p.into_inner());
        all.retain(|_, w| w.since.elapsed() < LIVES);
        if all.len() >= MAX_CHALLENGES
            && let Some(k) = all.iter().min_by_key(|(_, w)| w.since).map(|(k, _)| k.clone())
        {
            all.remove(&k);
        }
        all.insert(challenge.into(), Waiting { user: user.map(String::from), rp: party.rp.clone(), since: Instant::now() });
    }
    /// Is this the challenge we gave this person (or somebody signing in) for this address? It is gone either way.
    pub fn take(&self, challenge: &str, user: Option<&str>, party: &Party) -> bool {
        let w = self.0.lock().unwrap_or_else(|p| p.into_inner()).remove(challenge);
        w.is_some_and(|w| w.since.elapsed() < LIVES && w.user.as_deref() == user && w.rp == party.rp)
    }
}

/// What `navigator.credentials.get` is given, and its challenge.
pub fn sign_in_options(party: &Party) -> (String, Value) {
    let challenge = random(32);
    let o = json!({ "rpId": party.rp, "challenge": challenge, "timeout": 60000, "userVerification": "preferred" });
    (challenge, o)
}

/// What `navigator.credentials.create` is given, and its challenge.
pub fn new_options(party: &Party, u: &User) -> (String, Value) {
    let challenge = random(32);
    let had: Vec<Value> = u
        .passkeys
        .iter()
        .map(|p| match &p.transports {
            Some(t) => json!({ "id": p.id, "transports": t, "type": "public-key" }),
            None => json!({ "id": p.id, "type": "public-key" }),
        })
        .collect();
    let o = json!({
        "challenge": challenge,
        "rp": { "name": "purrclaws", "id": party.rp },
        "user": { "id": URL_SAFE_NO_PAD.encode(&u.id), "name": u.login, "displayName": u.name },
        "pubKeyCredParams": ALGORITHMS.map(|alg| json!({ "alg": alg, "type": "public-key" })),
        "timeout": 60000,
        "attestation": "none",
        "excludeCredentials": had,
        "authenticatorSelection": { "residentKey": "required", "userVerification": "preferred", "requireResidentKey": true },
        "extensions": { "credProps": true },
        "hints": [],
    });
    (challenge, o)
}

/// A browser's base64url, with or without padding.
fn decode(v: &Value) -> Option<Vec<u8>> {
    const ANY: GeneralPurpose =
        GeneralPurpose::new(&URL_SAFE, GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent));
    ANY.decode(v.as_str()?).ok()
}

/// The challenge an answer says it is for, "" when it says none.
pub fn challenge_of(answer: &Value) -> String {
    decode(&answer["response"]["clientDataJSON"])
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|v| v["challenge"].as_str().map(String::from))
        .unwrap_or_default()
}

/// A new passkey as an answer proves it.
#[derive(Debug, Clone, PartialEq)]
pub struct New {
    pub id: String,
    pub public_key: String,
    pub counter: u64,
    pub transports: Option<Vec<String>>,
}

type Said<T> = Result<T, String>;
macro_rules! ensure {
    ($ok:expr, $($words:tt)*) => { if !$ok { return Err(format!($($words)*)) } };
}

/// Check the answer to [`new_options`]. An error is the words for the page.
pub fn check_new(answer: &Value, challenge: &str, party: &Party) -> Said<New> {
    let id = credential_id(answer)?;
    let r = &answer["response"];
    let client = client_data(r, "webauthn.create", "registration", challenge, party)?;
    let object = decode(&r["attestationObject"]).ok_or("the attestation object was not base64url")?;
    let object: Cbor = ciborium::from_reader(object.as_slice()).map_err(|_| "attestationObject was not a CBOR map")?;
    let part = |k: &str| object.as_map().and_then(|m| m.iter().find(|(x, _)| x.as_text() == Some(k)).map(|(_, v)| v));
    let raw = part("authData").and_then(Cbor::as_bytes).ok_or("the attestation object holds no authenticator data")?;
    let auth = AuthData::read(raw)?;
    auth.is_for(party)?;
    ensure!(auth.present(), "User presence was required, but user was not present");
    let (credential, cose) = auth.credential.ok_or("No credential ID was provided by authenticator")?;
    ensure!(URL_SAFE_NO_PAD.encode(credential) == id, "the credential ID is not the authenticator's");
    let key = Key::read(cose)?;
    let none = Cbor::Null;
    let statement = part("attStmt").unwrap_or(&none);
    match part("fmt").and_then(Cbor::as_text) {
        Some("none") => ensure!(statement.as_map().is_none_or(|m| m.is_empty()), "None attestation had unexpected attestation statement"),
        Some("packed") => {
            let part = |k: &str| statement.as_map().and_then(|m| m.iter().find(|(x, _)| x.as_text() == Some(k)).map(|(_, v)| v));
            ensure!(part("x5c").is_none(), "Unsupported Attestation Format: packed, with a certificate (none was asked for)");
            let alg = part("alg").and_then(Cbor::as_integer).and_then(|n| i64::try_from(n).ok());
            ensure!(alg == Some(key.algorithm()), "Attestation statement algorithm was not the same as credential public key algorithm");
            let sig = part("sig").and_then(Cbor::as_bytes).ok_or("No attestation signature provided in attestation statement (Packed)")?;
            ensure!(key.verify(&[raw, client.as_slice()].concat(), sig), "not verified");
        }
        f => return Err(format!("Unsupported Attestation Format: {}", f.unwrap_or("none given"))),
    }
    let transports =
        r["transports"].as_array().map(|t| t.iter().filter_map(Value::as_str).take(10).map(|t| t.chars().take(40).collect()).collect());
    Ok(New { id, public_key: URL_SAFE_NO_PAD.encode(cose), counter: auth.counter.into(), transports })
}

/// Check the answer to [`sign_in_options`] with the key that was kept: the device's new counter.
pub fn check_sign_in(answer: &Value, challenge: &str, party: &Party, user: &str, public_key: &str, counter: u64) -> Said<u64> {
    credential_id(answer)?;
    let r = &answer["response"];
    let client = client_data(r, "webauthn.get", "authentication", challenge, party)?;
    let raw = decode(&r["authenticatorData"]).ok_or("Credential response authenticatorData was not a base64url string")?;
    let signature = decode(&r["signature"]).ok_or("Credential response signature was not a base64url string")?;
    // the device names the person it signs in: it must be the one whose key this is
    match &r["userHandle"] {
        Value::Null => {}
        h => ensure!(h == "" || decode(h).is_some_and(|h| h == user.as_bytes()), "that passkey is somebody else's"),
    }
    let auth = AuthData::read(&raw)?;
    auth.is_for(party)?;
    ensure!(auth.present(), "User not present during authentication");
    ensure!(auth.verified(), "User verification required, but user could not be verified");
    let now = u64::from(auth.counter);
    ensure!((now == 0 && counter == 0) || now > counter, "Response counter value {now} was lower than expected {counter}");
    let cose = URL_SAFE_NO_PAD.decode(public_key).map_err(|_| "the kept key is broken")?;
    ensure!(Key::read(&cose)?.verify(&[raw.as_slice(), client.as_slice()].concat(), &signature), "the signature is wrong");
    Ok(now)
}

fn credential_id(answer: &Value) -> Said<String> {
    let id = answer["id"].as_str().filter(|i| !i.is_empty()).ok_or("Missing credential ID")?;
    ensure!(answer["rawId"] == id, "Credential ID was not base64url-encoded");
    // the length signing in takes (POST /api/auth/passkey/verify)
    ensure!(id.len() <= 1000, "that credential ID is too long");
    let kind = answer["type"].as_str().unwrap_or_default();
    ensure!(kind == "public-key", "Unexpected credential type {kind}, expected \"public-key\"");
    Ok(id.into())
}

/// The part the browser itself wrote: what was asked, on which page. Its hash is part of what the device signed.
fn client_data(r: &Value, kind: &str, word: &str, challenge: &str, party: &Party) -> Said<[u8; 32]> {
    let raw = decode(&r["clientDataJSON"]).ok_or("Credential response clientDataJSON was not a string")?;
    let c: Value = serde_json::from_slice(&raw).map_err(|_| "clientDataJSON was not JSON")?;
    let text = |k: &str| c[k].as_str().unwrap_or_default();
    ensure!(text("type") == kind, "Unexpected {word} response type: {}", text("type"));
    ensure!(!challenge.is_empty() && text("challenge") == challenge, "Unexpected {word} response challenge");
    ensure!(c["topOrigin"].is_null() && c["crossOrigin"] != true, "the passkey was used inside a page of another site");
    ensure!(text("origin") == party.origin, "Unexpected response origin \"{}\", expected one of: {}", text("origin"), party.origin);
    Ok(Sha256::digest(&raw).into())
}

/// What the device says: for which name, how the person was there, its counter, and a new key when it made one.
struct AuthData<'a> {
    rp: &'a [u8],
    flags: u8,
    counter: u32,
    credential: Option<(&'a [u8], &'a [u8])>,
}
impl<'a> AuthData<'a> {
    fn read(b: &'a [u8]) -> Said<Self> {
        ensure!(b.len() >= 37, "Authenticator data was {} bytes, expected at least 37 bytes", b.len());
        let (rp, rest) = b.split_at(32);
        let flags = rest[0];
        let counter = u32::from_be_bytes([rest[1], rest[2], rest[3], rest[4]]);
        let mut rest = &rest[5..];
        let mut credential = None;
        let short = "the authenticator data ends too soon";
        if flags & 0x40 != 0 {
            // 16 bytes that name the kind of device, the id's length, the id, the key
            let head = rest.get(16..18).ok_or(short)?;
            let n = usize::from(u16::from_be_bytes([head[0], head[1]]));
            let id = rest.get(18..18 + n).ok_or(short)?;
            let cose = first_cbor(&rest[18 + n..])?;
            rest = &rest[18 + n + cose.len()..];
            credential = Some((id, cose));
        }
        if flags & 0x80 != 0 {
            rest = &rest[first_cbor(rest)?.len()..];
        }
        ensure!(rest.is_empty(), "Leftover bytes detected while parsing authenticator data");
        ensure!(flags & 0x18 != 0x10, "Single-device credential indicated that it was backed up, which should be impossible.");
        Ok(Self { rp, flags, counter, credential })
    }
    fn is_for(&self, party: &Party) -> Said<()> {
        ensure!(self.rp == Sha256::digest(party.rp.as_bytes()).as_slice(), "Unexpected RP ID hash");
        Ok(())
    }
    fn present(&self) -> bool {
        self.flags & 1 != 0
    }
    fn verified(&self) -> bool {
        self.flags & 4 != 0
    }
}

/// The bytes of the first CBOR value in `b`.
fn first_cbor(b: &[u8]) -> Said<&[u8]> {
    let mut rest = b;
    ciborium::from_reader::<Cbor, _>(&mut rest).map_err(|_| "the authenticator data is broken")?;
    Ok(&b[..b.len() - rest.len()])
}

/// A public key as a device gives it (COSE).
enum Key {
    Es256(p256::ecdsa::VerifyingKey),
    Es384(p384::ecdsa::VerifyingKey),
    EdDsa(ed25519_dalek::VerifyingKey),
    Rs256(rsa::pkcs1v15::VerifyingKey<rsa::sha2::Sha256>),
}
impl Key {
    fn read(cose: &[u8]) -> Said<Self> {
        let v: Cbor = ciborium::from_reader(cose).map_err(|_| "Credential public key was not a CBOR map")?;
        let map = v.as_map().ok_or("Credential public key was not a CBOR map")?;
        let get = |k: i64| map.iter().find(|(x, _)| x.as_integer().is_some_and(|x| x == k.into())).map(|(_, v)| v);
        let int = |k: i64| get(k).and_then(Cbor::as_integer).and_then(|n| i64::try_from(n).ok());
        let bytes = |k: i64| get(k).and_then(Cbor::as_bytes).map(Vec::as_slice).ok_or("the public key is not complete");
        // a point of a curve, from its two halves
        let point = |n: usize| -> Said<Vec<u8>> {
            let (x, y) = (bytes(-2)?, bytes(-3)?);
            ensure!(x.len() == n && y.len() == n, "the public key is not on its curve");
            Ok([&[4], x, y].concat())
        };
        let off = |_| "the public key is not on its curve".to_string();
        // kind of key (1), of signature (3), curve (-1)
        match (int(1), int(3), int(-1)) {
            (_, None, _) => Err("Credential public key was missing numeric alg".into()),
            (Some(2), Some(-7), Some(1)) => p256::ecdsa::VerifyingKey::from_sec1_bytes(&point(32)?).map(Self::Es256).map_err(off),
            (Some(2), Some(-35), Some(2)) => p384::ecdsa::VerifyingKey::from_sec1_bytes(&point(48)?).map(Self::Es384).map_err(|e| off(e)),
            (Some(1), Some(-8), Some(6)) => {
                let x: [u8; 32] = bytes(-2)?.try_into().map_err(|_| "the public key is not on its curve")?;
                ed25519_dalek::VerifyingKey::from_bytes(&x).map(Self::EdDsa).map_err(|_| "the public key is not on its curve".into())
            }
            (Some(3), Some(-257), _) => {
                // -1 and -2 are the RSA key's two numbers
                let n = |k| bytes(k).map(rsa::BigUint::from_bytes_be);
                let key = rsa::RsaPublicKey::new(n(-1)?, n(-2)?).map_err(|e| format!("the public key is no RSA key: {e}"))?;
                ensure!(rsa::traits::PublicKeyParts::size(&key) >= 256, "the public key is too short");
                Ok(Self::Rs256(rsa::pkcs1v15::VerifyingKey::new(key)))
            }
            (_, Some(alg), _) => {
                Err(format!("Unexpected public key alg \"{alg}\", expected one of \"{}\"", ALGORITHMS.map(|a| a.to_string()).join(", ")))
            }
        }
    }
    fn algorithm(&self) -> i64 {
        match self {
            Self::Es256(_) => -7,
            Self::Es384(_) => -35,
            Self::EdDsa(_) => -8,
            Self::Rs256(_) => -257,
        }
    }
    fn verify(&self, data: &[u8], signature: &[u8]) -> bool {
        use p256::ecdsa::signature::Verifier;
        match self {
            Self::Es256(k) => p256::ecdsa::Signature::from_der(signature).is_ok_and(|s| k.verify(data, &s).is_ok()),
            Self::Es384(k) => p384::ecdsa::Signature::from_der(signature).is_ok_and(|s| k.verify(data, &s).is_ok()),
            Self::EdDsa(k) => ed25519_dalek::Signature::from_slice(signature).is_ok_and(|s| k.verify_strict(data, &s).is_ok()),
            Self::Rs256(k) => rsa::pkcs1v15::Signature::try_from(signature).is_ok_and(|s| k.verify(data, &s).is_ok()),
        }
    }
}
