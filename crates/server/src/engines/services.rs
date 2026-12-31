//! Model services besides Z.ai: another maker's (Anthropic, OpenAI) or a server of one's own. A model of one is called
//! `<service>/<model>`; Z.ai's are `zai/…` and need no row here.
//!
//! A row in config.json says where a service is and how one talks to it. Its key is not in there. It is a file beside the
//! GLM key, `keys/<host>`, **named by the address it belongs to**: whatever the settings are changed to, a key goes to the
//! host whose name is on it and nowhere else. In the container it comes in as the GLM key does, on standard input, so no
//! command of an agent finds it.
//!
//! What a service offers is asked of it, and remembered for a while: a server of one's own that is off must not hold up
//! every picker.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use futures::StreamExt;
use purr_engine::{Engine, Key, Model, Service, Wire};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::is_built_in;
use crate::App;
use crate::core::secret::Secret;
use crate::http::Fail;
use crate::workspaces::config;

/// A service, as config.json has it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    /// what stands before the names of its models
    pub id: String,
    pub name: String,
    pub wire: Wire,
    pub base_url: String,
    /// the models that are offered; none here: all the service names itself
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<String>,
    /// invited people (role user) may use it too. It is the owner's money or the owner's machine, so not unless they say so
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shared: bool,
}

/// One model of a service, as the service tells it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Offer {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// tokens it takes at once
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<u32>,
}

/// How a service is now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum State {
    Ready,
    /// it answers, and has no list of models: their names are typed in
    NoList,
    /// it wants a key and there is none
    NoKey,
    /// it does not take the key
    Refused,
    Away,
}
type Asked = Result<Vec<Offer>, (State, String)>;

/// One row of GET /api/model-services.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    #[serde(flatten)]
    pub row: Row,
    pub state: State,
    /// what is wrong, in words
    #[serde(skip_serializing_if = "Option::is_none")]
    pub said: Option<String>,
    pub has_key: bool,
    /// where its key belongs, and the commands that put it there
    pub key_file: String,
    pub key_how: String,
    pub offers: Vec<Offer>,
}

/// What the services said last, by address and key.
#[derive(Default)]
pub struct Lists(Mutex<HashMap<String, (Instant, Asked)>>);

const FRESH: Duration = Duration::from_secs(600);
/// a server that was off a moment ago may be on now
const AGAIN: Duration = Duration::from_secs(15);
const WAIT: Duration = Duration::from_secs(10);
/// a picker opens at once: what does not answer by then is not in it
const PICKER_WAIT: Duration = Duration::from_secs(3);
const MOST: usize = 4 << 20;

/// Names that mean something else already: Z.ai's own models, the engines, and the two an old team file may hold.
fn is_taken(id: &str) -> bool {
    is_built_in(id) || ["zai", "claude", "codex"].contains(&id)
}

/// A host inside one's own network. Only there may what is said to a model go over the line as it is, without https.
fn is_near(u: &url::Url) -> bool {
    match u.host() {
        Some(url::Host::Ipv4(a)) => {
            let shared = a.octets()[0] == 100 && (64..128).contains(&a.octets()[1]); // a tailnet's addresses
            IpAddr::from(a).is_loopback() || a.is_private() || shared
        }
        Some(url::Host::Ipv6(a)) => a.is_loopback() || (a.segments()[0] & 0xfe00) == 0xfc00,
        Some(url::Host::Domain(d)) => {
            let d = d.to_ascii_lowercase();
            !d.contains('.') || [".localhost", ".local", ".lan", ".internal", ".home.arpa", ".ts.net"].iter().any(|e| d.ends_with(e))
        }
        None => false,
    }
}

/// The address as it is kept: without the route people copy along, and without a slash at its end.
fn address(given: &str, wire: Wire) -> Result<String, String> {
    let given = given.trim();
    let u = url::Url::parse(given).map_err(|_| format!("\"{given}\" is not an address: it begins with https://"))?;
    if !u.username().is_empty() || u.password().is_some() {
        return Err("a name or a key does not belong into the address: the key is a file of its own".into());
    }
    if u.query().is_some() || u.fragment().is_some() {
        return Err("the address ends before the ?".into());
    }
    match u.scheme() {
        "https" => {}
        "http" if is_near(&u) => {}
        "http" => return Err("http:// is only for a server in your own network: over the internet it is https://".into()),
        _ => return Err("the address begins with https://".into()),
    }
    let routes: &[&str] = match wire {
        Wire::Chat => &["/chat/completions", "/models"],
        Wire::Messages => &["/v1/messages", "/v1/models", "/v1"],
    };
    let mut text = u.as_str().trim_end_matches('/');
    text = routes.iter().find_map(|r| text.strip_suffix(r)).unwrap_or(text).trim_end_matches('/');
    Ok(text.to_string())
}

/// The name of the file with the key for this address: `api.anthropic.com`, `10.0.0.2_8000`.
fn key_name(base_url: &str) -> Option<String> {
    let u = url::Url::parse(base_url).ok()?;
    let host = u.host_str()?.to_ascii_lowercase();
    let all = u.port().map_or(host.clone(), |p| format!("{host}_{p}"));
    Some(all.chars().map(|c| if c.is_ascii_alphanumeric() || ".-".contains(c) { c } else { '_' }).collect())
}

/// Where a person puts it, and how. In a container that is a file of the computer around it.
fn key_place(app: &App, name: &str) -> (String, String) {
    let s = &app.settings;
    if let Some(there) = &s.keys_on_host {
        let file = format!("{}/{name}", there.trim_end_matches('/'));
        let how = format!("(umask 077; cat > {file})    # paste the key, press Enter, then Ctrl-D\ndocker compose restart");
        return (file, how);
    }
    let dir = s.keys_dir();
    let file = dir.join(name).to_string_lossy().into_owned();
    let how = format!("mkdir -p '{}' && (umask 077; cat > '{file}')    # paste the key, press Enter, then Ctrl-D", dir.display());
    (file, how)
}

/// The key for this address, read now.
fn key_of(app: &App, base_url: &str) -> Option<Secret> {
    let name = key_name(base_url)?;
    let s = &app.settings;
    let key = if s.key_on_stdin() { s.keys.get(&name).cloned() } else { Secret::from_file(&s.keys_dir().join(name)) };
    key.inspect(|k| app.log.hide(k.expose()))
}

fn client() -> Option<&'static reqwest::Client> {
    static HTTP: OnceLock<Option<reqwest::Client>> = OnceLock::new();
    // nothing is followed: the key is for this address only
    HTTP.get_or_init(|| reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build().ok()).as_ref()
}

async fn get(url: String, wire: Wire, key: Option<&Secret>) -> Result<(u16, Value), String> {
    let mut r = client().ok_or("this server has no way to ask")?.get(url).timeout(WAIT);
    r = match (wire, key) {
        (Wire::Chat, Some(k)) => r.bearer_auth(k.expose()),
        (Wire::Messages, Some(k)) => r.header("x-api-key", k.expose()),
        _ => r,
    };
    let r = r.header("anthropic-version", "2023-06-01").send().await;
    let r = r.map_err(|e| if e.is_timeout() { "it does not answer".to_string() } else { "it cannot be reached".into() })?;
    let status = r.status().as_u16();
    let (mut body, mut pieces) = (Vec::new(), r.bytes_stream());
    while let Some(Ok(b)) = pieces.next().await {
        body.extend_from_slice(&b);
        if body.len() > MOST {
            return Err("its answer is too long to be a list of models".into());
        }
    }
    Ok((status, serde_json::from_slice(&body).unwrap_or_default()))
}

/// The models of an answer: OpenAI's form, which Anthropic's is too, with the size as each kind of server tells it.
fn offers_in(list: &Value) -> Option<Vec<Offer>> {
    let size = |m: &Value| {
        ["/max_model_len", "/context_length", "/context_window", "/max_input_tokens", "/meta/n_ctx", "/top_provider/context_length"]
            .iter()
            .find_map(|p| m.pointer(p)?.as_u64())
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| *n > 0)
    };
    let one = |m: &Value| {
        let id = m["id"].as_str().filter(|i| is_model_name(i))?.to_string();
        let name = ["display_name", "name"].iter().find_map(|k| m[*k].as_str()).map(str::trim).filter(|n| !n.is_empty() && *n != id);
        Some(Offer { name: name.map(|n| n.chars().take(80).collect()), context: size(m), id })
    };
    let mut all: Vec<&Value> = list["data"].as_array()?.iter().collect();
    // the newest first, where the service says when each was made (OpenAI: in no order at all)
    all.sort_by_key(|m| std::cmp::Reverse((m["created"].as_u64(), m["created_at"].as_str())));
    Some(all.into_iter().filter_map(one).take(500).collect())
}

/// Of all a maker lists, what a turn can run on; a build with a date only where nothing newer has its name.
fn to_talk_with(all: Vec<Offer>) -> Vec<Offer> {
    let names: std::collections::HashSet<String> = all.iter().map(|o| o.id.clone()).collect();
    let old = |id: &str| thclaws_sdk::undated(id) != id && names.contains(thclaws_sdk::undated(id));
    all.into_iter().filter(|o| thclaws_sdk::can_chat(&o.id) && !old(&o.id)).collect()
}

/// A model's name as services have them: `Qwen/Qwen3-8B`, `qwen3:8b`, `gpt-5.5`.
fn is_model_name(m: &str) -> bool {
    (1..=200).contains(&m.len()) && m.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.:/@+-[]".contains(&b))
}

async fn ask(row: &Row, key: Option<&Secret>) -> Asked {
    let route = if row.wire == Wire::Chat { "/models" } else { "/v1/models?limit=1000" };
    let (status, list) = get(format!("{}{route}", row.base_url), row.wire, key).await.map_err(|w| (State::Away, w))?;
    match status {
        200..300 => {}
        401 | 403 if key.is_none() => return Err((State::NoKey, format!("it asks for a key ({status})"))),
        401 | 403 => return Err((State::Refused, format!("it does not take the key ({status})"))),
        // it is there, and has no such route
        404 | 405 => return Ok(vec![]),
        n => return Err((State::Away, format!("it answers {n}"))),
    }
    let mut all = offers_in(&list).ok_or((State::Away, "what it answers is no list of models".to_string()))?;
    // llama.cpp says the size of what it runs at another door
    if row.wire == Wire::Chat && all.len() == 1 && all[0].context.is_none() {
        let root = row.base_url.strip_suffix("/v1").unwrap_or(&row.base_url);
        if let Ok((200, props)) = get(format!("{root}/props"), row.wire, key).await {
            let n = props.pointer("/default_generation_settings/n_ctx").and_then(Value::as_u64);
            all[0].context = n.and_then(|n| u32::try_from(n).ok()).filter(|n| *n > 0);
        }
    }
    if ["https://api.openai.com", "https://api.anthropic.com"].iter().any(|m| row.base_url.starts_with(m)) {
        all = to_talk_with(all);
    }
    Ok(all)
}

async fn offers(app: &App, row: &Row, again: bool) -> Asked {
    let key = key_of(app, &row.base_url);
    // another key is another question; what is kept of it is a hash
    let mark = Sha256::digest(key.as_ref().map(|k| k.expose()).unwrap_or_default());
    let name = format!("{:?} {} {mark:x}", row.wire, row.base_url);
    let kept = |l: &Lists| l.0.lock().unwrap_or_else(|p| p.into_inner()).get(&name).cloned();
    if let Some((at, got)) = kept(&app.services).filter(|_| !again)
        && at.elapsed() < if got.is_ok() { FRESH } else { AGAIN }
    {
        return got;
    }
    let got = ask(row, key.as_ref()).await;
    let mut all = app.services.0.lock().unwrap_or_else(|p| p.into_inner());
    all.retain(|_, (at, _)| at.elapsed() < FRESH);
    all.insert(name, (Instant::now(), got.clone()));
    got
}

fn rows(app: &App) -> Vec<Row> {
    config::read(app).services
}
fn named<'a>(rows: &'a [Row], model: &str) -> Option<&'a Row> {
    let (id, _) = model.split_once('/')?;
    rows.iter().find(|r| r.id == id)
}

/// The service a model's name points to, when it is one of Settings': where it is, for people.
pub fn whose(app: &App, model: &str) -> Option<Row> {
    named(&rows(app), model).cloned()
}

/// Is there a service this engine could answer on without a GLM key?
pub fn any_for(app: &App, e: &dyn Engine) -> bool {
    let speaks = e.speaks();
    !speaks.is_empty() && rows(app).iter().any(|r| speaks.contains(&r.wire))
}

/// The names of the services that answer now and that this engine can ask.
pub async fn ready_for(app: &App, e: &dyn Engine) -> Vec<String> {
    let speaks = e.speaks();
    let ask = |r: Row| async move {
        let there = tokio::time::timeout(PICKER_WAIT, offers(app, &r, false)).await.is_ok_and(|o| o.is_ok());
        there.then_some(r.name)
    };
    let all = rows(app).into_iter().filter(|r| speaks.contains(&r.wire));
    futures::future::join_all(all.map(ask)).await.into_iter().flatten().collect()
}

/// What a turn on this model gets to know of its service. `None`: it is Z.ai's, or a name of the engine's own. Refused in
/// words when the engine cannot talk to it, or when it is not for the person who asks.
pub async fn for_turn(app: &App, e: &dyn Engine, model: Option<&str>, admin: bool) -> Result<Option<Service>, Fail> {
    // an engine plugin has names of its own for models, and they may look like ours
    let Some(model) = model.filter(|_| is_built_in(e.id())) else { return Ok(None) };
    let Some(row) = whose(app, model) else { return Ok(None) };
    if !e.speaks().contains(&row.wire) {
        return Err(Fail::conflict(format!("{} cannot use {} yet: pick thClaws for {model}, or a GLM model", e.label(), row.name)));
    }
    if !admin && !row.shared {
        return Err(Fail::new(
            403,
            format!("{} is for the admins of this server: ask one to open it for everybody, or to give this bot another model", row.name),
        ));
    }
    let (_, id) = model.split_once('/').unwrap_or_default();
    // a level of thinking may stand behind the name
    let size = |all: Vec<Offer>| all.into_iter().find(|o| id == o.id || id.strip_prefix(&o.id).is_some_and(|r| r.starts_with(':')));
    let context = offers(app, &row, false).await.ok().and_then(size).and_then(|o| o.context);
    let key = key_of(app, &row.base_url).map(|k| Key::new(k.expose()));
    Ok(Some(Service { id: row.id, name: row.name, wire: row.wire, base_url: row.base_url, key, context }))
}

/// The models of the services for an engine's picker, behind its own. What does not answer at once is left out, but for
/// names that were typed in.
pub async fn models(app: &App, e: &dyn Engine) -> Vec<Model> {
    let speaks = e.speaks();
    let ask = |row: Row| async move {
        let got = tokio::time::timeout(PICKER_WAIT, offers(app, &row, false)).await;
        let all = got.ok().and_then(Result::ok).unwrap_or_default();
        let of = |o: &Offer| Model {
            value: format!("{}/{}", row.id, o.id),
            display_name: o.name.clone().unwrap_or_else(|| o.id.clone()),
            description: Some(o.context.map_or(row.name.clone(), |c| format!("{} · {}", row.name, purr_engine::context_in_words(c)))),
            context: o.context,
        };
        if row.models.is_empty() {
            return all.iter().map(of).collect();
        }
        let typed = |m: &String| Offer { id: m.clone(), name: None, context: None };
        row.models.iter().map(|m| of(&all.iter().find(|o| o.id == *m).cloned().unwrap_or_else(|| typed(m)))).collect::<Vec<_>>()
    };
    let rows = rows(app).into_iter().filter(|r| speaks.contains(&r.wire));
    futures::future::join_all(rows.map(ask)).await.concat()
}

/// The model of a turn that names none, on a server without a GLM key: the first one a service offers.
pub async fn first(app: &App, e: &dyn Engine) -> Option<String> {
    models(app, e).await.into_iter().next().map(|m| m.value)
}

/// An engine's own screen in a terminal asks for GLM only: a model of a service is refused there in words, so that it does
/// not quietly answer on another one.
pub fn in_a_terminal(app: &App, e: &dyn Engine, model: Option<&str>) -> Result<(), Fail> {
    let row = model.filter(|_| is_built_in(e.id())).and_then(|m| whose(app, m));
    row.map_or(Ok(()), |r| {
        let (e, name) = (e.label(), r.name);
        Err(Fail::conflict(format!(
            "{e}'s own screen in a terminal answers on GLM only, not on {name}: go on in the chat, or pick a GLM model"
        )))
    })
}

/// What a person does when the service did not take its key, or asked for one.
pub fn mend(app: &App, service: &Service, why: String) -> String {
    let about_the_key = why.contains("refused the key") || why.contains("asks for a key");
    match key_name(&service.base_url).filter(|_| about_the_key) {
        Some(name) => {
            format!("{why}\n\nTo mend it, put the key for {} in its file:\n\n    {}", service.name, indented(&key_place(app, &name).1))
        }
        None => why,
    }
}
fn indented(text: &str) -> String {
    text.replace('\n', "\n    ")
}
/// The file a service's key is from, for the Proof page.
pub fn key_file_of(base_url: &str) -> Option<String> {
    key_name(base_url).map(|n| format!("keys/{n}"))
}

async fn view(app: &App, row: Row, again: bool) -> View {
    let got = offers(app, &row, again).await;
    let name = key_name(&row.base_url).unwrap_or_default();
    let (key_file, key_how) = key_place(app, &name);
    let (state, said, offers) = match got {
        Ok(o) if o.is_empty() => (State::NoList, None, o),
        Ok(o) => (State::Ready, None, o),
        Err((s, why)) => (s, Some(why), vec![]),
    };
    View { state, said, has_key: key_of(app, &row.base_url).is_some(), key_file, key_how, offers, row }
}

pub async fn views(app: &App, again: bool) -> Vec<View> {
    futures::future::join_all(rows(app).into_iter().map(|r| view(app, r, again))).await
}

/// Add a service, or change it: the whole row, as the page sends it.
pub async fn put(app: &App, id: &str, v: &Value) -> Result<View, Fail> {
    if id.len() > 31 || !config::is_engine_name(id) {
        return Err(Fail::bad("the short name has small letters, digits and -, and at most 31 of them"));
    }
    if is_taken(id) {
        return Err(Fail::bad(format!("\"{id}\" means something else here already: pick another short name")));
    }
    let name = v["name"].as_str().unwrap_or_default().trim();
    if name.is_empty() || name.chars().count() > 60 || name.chars().any(char::is_control) {
        return Err(Fail::bad("the name has 1 to 60 letters"));
    }
    let wire: Wire = serde_json::from_value(v["wire"].clone())
        .map_err(|_| Fail::bad("wire is chat (as OpenAI, vLLM, llama.cpp and Ollama talk) or messages (as Anthropic does)"))?;
    let base_url = address(v["baseUrl"].as_str().unwrap_or_default(), wire).map_err(Fail::bad)?;
    let given = v["models"].as_array().map(Vec::as_slice).unwrap_or_default();
    let mut models: Vec<String> = Vec::new();
    for m in given.iter().map(|m| m.as_str().unwrap_or_default().trim()).filter(|m| !m.is_empty()) {
        if !is_model_name(m) {
            return Err(Fail::bad(format!("\"{}\" is no name of a model", m.chars().take(80).collect::<String>())));
        }
        if !models.iter().any(|x| x == m) {
            models.push(m.into());
        }
    }
    if models.len() > 200 {
        return Err(Fail::bad("at most 200 models of one service"));
    }
    let row = Row { id: id.into(), name: name.into(), wire, base_url, models, shared: v["shared"].as_bool() == Some(true) };
    config::set_service(app, id, Some(row.clone()))?;
    changed(app, json!({ "id": id, "name": row.name, "baseUrl": row.base_url, "shared": row.shared }));
    Ok(view(app, row, true).await)
}

/// Take a service away. Chats that ran on it stay; the next message there names another model.
pub fn remove(app: &App, id: &str) -> Result<(), Fail> {
    if !rows(app).iter().any(|r| r.id == id) {
        return Err(Fail::not_found(format!("no model service \"{id}\"")));
    }
    config::set_service(app, id, None)?;
    changed(app, json!({ "id": id, "gone": true }));
    Ok(())
}
fn changed(app: &App, what: Value) {
    app.log.add("model.service", None, what);
    app.bus.emit(crate::core::bus::BusEvent::Plugins);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_as_people_paste_it() {
        let chat = |a: &str| address(a, Wire::Chat);
        assert_eq!(chat(" https://api.openai.com/v1/ ").unwrap(), "https://api.openai.com/v1");
        assert_eq!(chat("https://api.openai.com/v1/chat/completions").unwrap(), "https://api.openai.com/v1");
        assert_eq!(chat("http://10.0.0.2:8000/v1").unwrap(), "http://10.0.0.2:8000/v1");
        for a in ["https://api.anthropic.com", "https://api.anthropic.com/v1", "https://api.anthropic.com/v1/messages"] {
            assert_eq!(address(a, Wire::Messages).unwrap(), "https://api.anthropic.com", "{a}");
        }
        for near in ["localhost", "127.0.0.1", "192.168.1.9", "100.100.1.2", "[::1]", "[fd00::2]", "box", "box.lan", "gpu.tail1234.ts.net"]
        {
            assert!(chat(&format!("http://{near}:8000/v1")).is_ok(), "{near}");
        }
        for (far, why) in [
            ("http://api.openai.com/v1", "own network"),
            ("http://8.8.8.8/v1", "own network"),
            ("http://169.254.169.254/latest", "own network"),
            ("http://127.0.0.1.example.com/v1", "own network"),
            ("https://me:pw@api.openai.com/v1", "a file of its own"),
            ("https://api.openai.com/v1?key=x", "before the ?"),
            ("ftp://box/v1", "https://"),
            ("api.openai.com", "https://"),
            ("", "https://"),
        ] {
            let no = chat(far).unwrap_err();
            assert!(no.contains(why), "{far}: {no}");
        }
    }

    #[test]
    fn a_key_is_named_by_the_address_it_goes_to() {
        for (at, name) in [
            ("https://api.anthropic.com", "api.anthropic.com"),
            ("https://API.openai.com/v1", "api.openai.com"),
            ("http://10.0.0.2:8000/v1", "10.0.0.2_8000"),
            ("http://[::1]:8000/v1", "___1__8000"),
        ] {
            assert_eq!(key_name(at).as_deref(), Some(name));
        }
        assert_eq!(key_name("../../etc/passwd"), None);
    }

    #[test]
    fn a_list_in_every_form() {
        let list = json!({ "data": [
            { "id": "Qwen/Qwen3-8B", "max_model_len": 32768 },
            { "id": "gpt-5.5" },
            { "id": "claude-opus-5-6", "display_name": "Claude Opus 5.6", "max_input_tokens": 1000000 },
            { "id": "tiny.gguf", "meta": { "n_ctx_train": 131072, "n_ctx": 16384 } },
            { "id": "a b" }, { "name": "none" }, { "id": 5 },
        ]});
        let got: Vec<_> = offers_in(&list).unwrap().into_iter().map(|o| (o.id, o.name, o.context)).collect();
        assert_eq!(
            got,
            [
                ("Qwen/Qwen3-8B".into(), None, Some(32768)),
                ("gpt-5.5".into(), None, None),
                ("claude-opus-5-6".into(), Some("Claude Opus 5.6".to_string()), Some(1_000_000)),
                ("tiny.gguf".into(), None, Some(16384)),
            ]
        );
        assert_eq!(offers_in(&json!({ "error": "no" })), None);
        let made = |id: &str, at: u64| json!({ "id": id, "created": at });
        let list = json!({ "data": [made("gpt-4o", 1), made("gpt-5.5-2026-04-23", 7), made("gpt-5.5", 7), made("whisper-1", 9), made("gpt-6.1-sol", 9), made("gpt-6-sol-2026-09-01", 8)] });
        let ids: Vec<_> = to_talk_with(offers_in(&list).unwrap()).into_iter().map(|o| o.id).collect();
        assert_eq!(ids, ["gpt-6.1-sol", "gpt-6-sol-2026-09-01", "gpt-5.5", "gpt-4o"]);
    }

    #[tokio::test]
    async fn a_row_is_checked_and_says_what_is_wrong() {
        let (app, _d) = App::for_test();
        let ok = json!({ "name": "Own", "wire": "chat", "baseUrl": "http://127.0.0.1:9/v1", "models": ["tiny", " tiny ", ""] });
        let v = put(&app, "own", &ok).await.unwrap();
        assert_eq!((v.state, v.row.models.as_slice(), v.has_key, v.row.shared), (State::Away, &["tiny".to_string()][..], false, false));
        for (id, field, bad, why) in [
            ("zai", "name", json!("x"), "something else"),
            ("claude", "name", json!("x"), "something else"),
            ("thclaws", "name", json!("x"), "something else"),
            ("Own", "name", json!("x"), "small letters"),
            ("own", "name", json!(" "), "1 to 60"),
            ("own", "wire", json!("soap"), "wire is chat"),
            ("own", "baseUrl", json!("http://example.com"), "own network"),
            ("own", "models", json!(["a b"]), "no name of a model"),
        ] {
            let mut v = ok.clone();
            v[field] = bad;
            let no = put(&app, id, &v).await.unwrap_err();
            assert!(no.message.contains(why), "{id} {field}: {}", no.message);
        }
        // the page's Save knows nothing of them and takes none away
        config::write(&app, &json!({ "engine": "omp" })).unwrap();
        assert_eq!(rows(&app).len(), 1);
        remove(&app, "own").unwrap();
        assert!(rows(&app).is_empty() && remove(&app, "own").is_err());
    }
}
