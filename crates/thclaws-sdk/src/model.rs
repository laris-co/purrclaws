//! The model behind a turn: Z.ai's GLM through thClaws' own client, made with the key and the address directly. thClaws'
//! `build_provider` would read the key from the environment, where every command it runs could see it.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::Instant;

use async_trait::async_trait;
use futures::StreamExt;
use purr_engine::{Key, Model, Usage, without_secrets};
use thclaws_core::cloudgate;
use thclaws_core::model_catalogue::{EffectiveCatalogue, TokenUsage};
use thclaws_core::providers::openai::OpenAIProvider;
use thclaws_core::providers::{EventStream, Provider, StreamRequest, ThinkingLevel};

use crate::{Inner, prompt};

/// thClaws' prefix for the models of Z.ai.
const ZAI: &str = "zai/";

/// `zai/glm-5.4:high` → the model, and thClaws' budget for that thinking level (`None`: as the model likes).
pub fn parse(name: &str) -> (String, Option<u32>) {
    match name.rsplit_once(':') {
        Some((model, level)) => match ThinkingLevel::parse(level) {
            Some(budget) => (model.into(), budget),
            None => (name.into(), None),
        },
        None => (name.into(), None),
    }
}

/// The model a turn runs on, or why it cannot.
pub fn choose(inner: &Inner, asked: Option<&str>) -> (String, Option<u32>) {
    let (mut model, budget) = parse(asked.map(str::trim).filter(|m| !m.is_empty()).unwrap_or(&inner.default_model));
    if model.starts_with("glm-") {
        model.insert_str(0, ZAI);
    }
    (model, budget)
}

/// Clients kept: each has its open connections.
const CLIENTS: usize = 8;

/// The client for `model`, and the key it holds (to cut it out of every text that leaves the engine). `own` is the key the
/// turn brought; without one it is the server's.
pub fn provider(inner: &Inner, model: &str, own: Option<&Key>) -> Result<(Arc<dyn Provider>, String), String> {
    let own = own.map(|k| k.expose().trim().to_string()).filter(|k| !k.is_empty());
    let key = own.or_else(|| inner.key());
    if let Some(key) = &key {
        // a tool that reads the key file gives the model a placeholder instead
        thclaws_core::secret_redact::register("GLM_KEY", key);
    }
    if let Some(make) = &inner.provider {
        return Ok((make(), key.unwrap_or_default()));
    }
    if !model.starts_with(ZAI) {
        return Err(format!("thClaws has a key for Z.ai (GLM) only here, so it cannot use {model}: pick a model that starts with {ZAI}"));
    }
    let key = key.ok_or_else(|| format!("thClaws has no key: {}", inner.key_hint))?;
    // one client for as long as the key is the same: the next turn finds the connection open
    let mut kept = crate::lock(&inner.clients);
    if let Some(at) = kept.iter().position(|(k, _)| *k == key) {
        kept[..=at].rotate_right(1);
        return Ok((kept[0].1.clone(), key));
    }
    let url = format!("{}/chat/completions", inner.base_url.trim_end_matches('/'));
    let client = OpenAIProvider::new(key.clone()).with_base_url(url).with_strip_model_prefix(ZAI);
    // thClaws' own gate for texts that must not reach a cloud model
    let client = cloudgate::wrap(Arc::new(client));
    kept.insert(0, (key.clone(), client.clone()));
    kept.truncate(CLIENTS);
    Ok((client, key))
}

/// The models of the picker: thClaws' catalogue, those this engine has a key for, the default first, then the newest.
pub fn catalogue(first: &str) -> Vec<Model> {
    let mut rows = EffectiveCatalogue::load().list_models_for_provider("zai");
    rows.retain(|(_, m)| m.chat != Some(false));
    let first = parse(first).0;
    rows.sort_by(|a, b| (b.0 == first, version_of(&b.0)).cmp(&(a.0 == first, version_of(&a.0))).then_with(|| a.0.cmp(&b.0)));
    rows.into_iter()
        .map(|(id, m)| Model {
            display_name: id.trim_start_matches(ZAI).replacen("glm", "GLM", 1),
            description: m.context.map(|c| match c {
                1_000_000.. => format!("{}M tokens of context", c / 1_000_000),
                _ => format!("{}k tokens of context", c / 1000),
            }),
            value: id,
        })
        .collect()
}

/// `zai/glm-5.4-flash` → (5, 4)
fn version_of(id: &str) -> (u32, u32) {
    let v = id.split("glm-").nth(1).unwrap_or_default();
    let mut n = v.split(['.', '-']).map(|p| p.parse().unwrap_or(0));
    (n.next().unwrap_or(0), n.next().unwrap_or(0))
}

/// Does it see pictures? thClaws' catalogue does not say, so Z.ai was asked (2026-12-30, a drawn cross): glm-5.4 and
/// glm-5.3-flash name it and its colours, like the vision models with a `v` behind the number (`glm-4.6v`); glm-5.3, 5.2,
/// 5.1, 5, 4.7 and 4.6 refuse the request. Newer ones are taken for seeing: when one is not, thClaws asks again without.
pub fn sees(model: &str) -> bool {
    let v = model.split("glm-").nth(1).unwrap_or_default().split(':').next().unwrap_or_default();
    let rest = v.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
    let number: Vec<u32> = v[..v.len() - rest.len()].split('.').filter_map(|n| n.parse().ok()).collect();
    rest.starts_with('v') || v == "5.3-flash" || number >= vec![5, 4]
}

/// What one turn used, its helpers included.
#[derive(Default)]
pub struct Meter {
    steps: AtomicU32,
    ms: AtomicU64,
    helpers: std::sync::Mutex<Usage>,
}

impl Meter {
    pub fn steps(&self) -> u32 {
        self.steps.load(Ordering::Relaxed)
    }
    pub fn ms(&self) -> u64 {
        self.ms.load(Ordering::Relaxed)
    }
    pub fn add_helper(&self, u: &thclaws_core::providers::Usage) {
        let mut sum = crate::lock(&self.helpers);
        *sum = plus(*sum, usage(u));
    }
    pub fn with_helpers(&self, u: &thclaws_core::providers::Usage) -> Usage {
        plus(usage(u), *crate::lock(&self.helpers))
    }
}

fn plus(a: Usage, b: Usage) -> Usage {
    Usage {
        input: a.input + b.input,
        output: a.output + b.output,
        cache_read: a.cache_read + b.cache_read,
        cache_write: a.cache_write + b.cache_write,
    }
}

fn usage(u: &thclaws_core::providers::Usage) -> Usage {
    Usage {
        input: u.input_tokens.into(),
        output: u.output_tokens.into(),
        cache_read: u.cache_read_input_tokens.unwrap_or(0).into(),
        cache_write: u.cache_creation_input_tokens.unwrap_or(0).into(),
    }
}

/// The price of a turn at the vendor's list prices, as thClaws' catalogue has them (a coding plan does not pay per token).
pub fn cost(model: &str, u: &Usage) -> f64 {
    let small = |n: u64| u32::try_from(n).unwrap_or(u32::MAX);
    let t = TokenUsage::from_usage(&thclaws_core::providers::Usage {
        input_tokens: small(u.input),
        output_tokens: small(u.output),
        cache_read_input_tokens: Some(small(u.cache_read)),
        cache_creation_input_tokens: Some(small(u.cache_write)),
        reasoning_output_tokens: None,
    });
    EffectiveCatalogue::load().compute_cost_usd(model, &t).unwrap_or(0.0)
}

/// The model of one agent of a turn: it sets the system prompt, counts the calls and measures the waiting.
///
/// The system prompt is set here because thClaws adds the to-do list of the *process'* folder to it, on every turn: this
/// replaces that by the list of the turn's own folder.
pub struct Metered {
    pub inner: Arc<dyn Provider>,
    pub system: String,
    pub root: PathBuf,
    pub meter: Arc<Meter>,
}

struct Clock(Instant, Arc<Meter>);
impl Drop for Clock {
    fn drop(&mut self) {
        self.1.ms.fetch_add(self.0.elapsed().as_millis() as u64, Ordering::Relaxed);
    }
}

#[async_trait]
impl Provider for Metered {
    async fn stream(&self, mut req: StreamRequest) -> thclaws_core::Result<EventStream> {
        let (root, mut system) = (self.root.clone(), self.system.clone());
        if let Ok(Some(todos)) = tokio::task::spawn_blocking(move || prompt::todos(&root)).await {
            system.push_str("\n\n");
            system.push_str(&todos);
        }
        req.system = Some(system);
        let clock = Clock(Instant::now(), self.meter.clone());
        let mut events = self.inner.stream(req).await?;
        self.meter.steps.fetch_add(1, Ordering::Relaxed);
        Ok(async_stream::stream! {
            let _clock = clock;
            while let Some(e) = events.next().await {
                yield e;
            }
        }
        .boxed())
    }
}

/// An error of the model's service in words a person can act on, without the key.
pub fn words(raw: &str, model: &str, key: &str) -> String {
    let raw = without_secrets(raw, &[key]);
    let raw = raw.trim_start_matches("provider error: ").trim();
    let status = raw.strip_prefix("http ").and_then(|r| r.split(|c: char| !c.is_ascii_digit()).next()).and_then(|n| n.parse::<u16>().ok());
    // what the service itself says: its JSON's message, else the text behind the status
    let said = raw
        .find('{')
        .and_then(|at| serde_json::Deserializer::from_str(&raw[at..]).into_iter::<serde_json::Value>().next()?.ok())
        .and_then(|v| ["/error/message", "/message", "/msg"].iter().find_map(|p| v.pointer(p)?.as_str().map(str::to_string)))
        .map(|m| format!(" It says: {}", m.trim()))
        .unwrap_or_default();
    match status {
        Some(401 | 403) => format!("Z.ai refused the key ({}): check it, or make a new one at z.ai.{said}", status.unwrap_or(401)),
        Some(402) => format!("The key has no credit left (402).{said}"),
        Some(429) => format!("The key has no quota left right now (429): try again later, or with a smaller model.{said}"),
        Some(404) => format!("Z.ai does not know {model} (404): pick another model.{said}"),
        Some(s @ 500..) => format!("Z.ai has a problem of its own ({s}): try again in a moment.{said}"),
        Some(s) => format!("Z.ai did not take the request ({s}).{said}"),
        None if no_network(raw) => "Z.ai cannot be reached: this computer has no way to it right now. Check the network.".into(),
        None if raw.contains("stream idle") => "The model stopped answering in the middle: try again.".into(),
        None => raw.to_string(),
    }
}

fn no_network(raw: &str) -> bool {
    let low = raw.to_ascii_lowercase();
    ["error sending request", "dns error", "connect error", "connection refused", "connection reset", "network is unreachable", "timed out"]
        .iter()
        .any(|m| low.contains(m))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thinking_level_is_not_part_of_the_name() {
        assert_eq!(parse("zai/glm-5.4"), ("zai/glm-5.4".into(), None));
        assert_eq!(parse("zai/glm-5.4:off"), ("zai/glm-5.4".into(), Some(0)));
        assert_eq!(parse("zai/glm-5.4:high").1, Some(ThinkingLevel::HIGH_BUDGET));
        assert_eq!(parse("zai/glm-5.4:auto"), ("zai/glm-5.4".into(), None));
        assert_eq!(parse("x/y:free"), ("x/y:free".into(), None));
    }

    #[test]
    fn the_picker_has_the_default_first_then_the_newest() {
        let m = catalogue(crate::DEFAULT_MODEL);
        assert_eq!((m[0].value.as_str(), m[0].display_name.as_str()), ("zai/glm-5.4", "GLM-5.4"));
        assert!(m.len() > 5 && m.iter().all(|m| m.value.starts_with("zai/")), "{m:?}");
        assert_eq!(catalogue("zai/glm-4.6:high")[0].value, "zai/glm-4.6");
        let at = |id: &str| m.iter().position(|m| m.value == id).unwrap();
        assert!(at("zai/glm-5.3") < at("zai/glm-4.7"));
    }

    #[test]
    fn who_sees_pictures() {
        for m in ["zai/glm-4.6v", "zai/glm-5v-turbo", "zai/glm-5.4", "zai/glm-5.4:high", "zai/glm-5.3-flash", "zai/glm-6", "zai/glm-5.10"] {
            assert!(sees(m), "{m}");
        }
        for m in ["zai/glm-5.3", "zai/glm-5.3:high", "zai/glm-5", "zai/glm-4.7", "zai/glm-4.7-flash", "zai/glm-4.6", "openai/gpt", ""] {
            assert!(!sees(m), "{m}");
        }
    }

    #[test]
    fn a_client_for_every_key_and_not_for_ever() {
        let e = crate::ThClaws::new(|| Some("made-up-key-of-the-server".into()));
        let of = |k: Option<&str>| provider(&e.inner, crate::DEFAULT_MODEL, k.map(Key::new).as_ref()).unwrap();
        let (server, key) = of(None);
        assert_eq!(key, "made-up-key-of-the-server");
        assert_eq!(of(Some("made-up-key-of-ann\n")).1, "made-up-key-of-ann");
        assert_eq!(of(Some(" ")).1, "made-up-key-of-the-server", "an empty one is none");
        assert!(Arc::ptr_eq(&server, &of(None).0), "the connection stays open");
        for n in 0..20 {
            of(Some(&format!("made-up-key-{n:04}")));
        }
        assert_eq!(crate::lock(&e.inner.clients).len(), CLIENTS);
    }

    #[test]
    fn errors_say_what_to_do_and_never_the_key() {
        let key = "made-up-key-123456";
        let w = |raw: &str| words(raw, "zai/glm-5.4", key);
        let e = w(
            r#"provider error: http 401 Unauthorized: {"error":{"code":"401","message":"token expired or incorrect made-up-key-123456"}}"#,
        );
        assert!(e.contains("refused the key") && e.contains("token expired or incorrect"), "{e}");
        assert!(!e.contains(key));
        assert!(w(r#"provider error: http 429 Too Many Requests: {"error":{"code":"1308","message":"Usage limit reached for 5 hour. Your limit will reset at 2026-12-31 01:00:00"}}"#).contains("reset at"));
        assert!(w("provider error: http: error sending request for url (https://api.z.ai/x)").contains("cannot be reached"));
        assert!(w("provider error: http 503 Service Unavailable: busy").contains("problem of its own"));
        assert_eq!(w("something else made-up-key-123456"), "something else <key>");
    }
}
