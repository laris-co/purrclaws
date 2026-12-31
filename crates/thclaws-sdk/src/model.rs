//! The model behind a turn: Z.ai's GLM, or a service the turn brings (`purr_engine::Service`), through thClaws' own clients,
//! made with the key and the address directly. thClaws' `build_provider` would read the key from the environment, where
//! every command it runs could see it.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::Instant;

use async_trait::async_trait;
use futures::StreamExt;
use purr_engine::{Key, Model, Service, Usage, Wire};
use thclaws_core::cloudgate;
use thclaws_core::model_catalogue::{EffectiveCatalogue, TokenUsage};
use thclaws_core::providers::anthropic::AnthropicProvider;
use thclaws_core::providers::openai::OpenAIProvider;
use thclaws_core::providers::{EventStream, Provider, ProviderKind, StreamRequest, ThinkingLevel};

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

/// What a client says where a server of one's own asks for no key: thClaws' clients always send one.
const NO_KEY: &str = "purrclaws-has-no-key-for-this";

/// The client for `model`, and the key it holds (to cut it out of every text that leaves the engine). A `service` has its own
/// key or none: a GLM key never goes there. Without a service it is Z.ai, with `own`, the key the turn brought, or else the
/// server's.
pub fn provider(inner: &Inner, model: &str, own: Option<&Key>, service: Option<&Service>) -> Result<(Arc<dyn Provider>, String), String> {
    let some = |k: &Key| Some(k.expose().trim().to_string()).filter(|k| !k.is_empty());
    let key = match service {
        Some(s) => s.key.as_ref().and_then(some),
        None => own.and_then(some).or_else(|| inner.key()),
    };
    if let Some(key) = &key {
        // a tool that reads the key file gives the model a placeholder instead
        let name = service.map_or("GLM_KEY".into(), |s| format!("{}_KEY", s.id.to_uppercase().replace('-', "_")));
        thclaws_core::secret_redact::register(&name, key);
    }
    if let Some(make) = &inner.provider {
        return Ok((make(), key.unwrap_or_default()));
    }
    // one client for as long as the key and the address are the same: the next turn finds the connection open
    let mut kept = crate::lock(&inner.clients);
    let mut keep = |name: String, make: &dyn Fn() -> Arc<dyn Provider>| {
        if let Some(at) = kept.iter().position(|(k, _)| *k == name) {
            kept[..=at].rotate_right(1);
        } else {
            // thClaws' own gate for texts that must not reach a cloud model
            kept.insert(0, (name, cloudgate::wrap(make())));
            kept.truncate(CLIENTS);
        }
        kept[0].1.clone()
    };
    if let Some(s) = service {
        let sent = key.clone().unwrap_or_else(|| NO_KEY.into());
        let base = s.base_url.trim_end_matches('/');
        let make = || -> Arc<dyn Provider> {
            match s.wire {
                Wire::Chat => Arc::new(OpenAIProvider::new(sent.clone()).with_base_url(format!("{base}/chat/completions"))),
                Wire::Messages => Arc::new(AnthropicProvider::new(sent.clone()).with_base_url(format!("{base}/v1/messages"))),
            }
        };
        return Ok((keep(format!("{:?} {base} {sent}", s.wire), &make), key.unwrap_or_default()));
    }
    if !model.starts_with(ZAI) {
        let name = model.split_once('/').map_or(model, |(s, _)| s);
        return Err(format!(
            "there is no model service \"{name}\" here, so thClaws cannot use {model}: pick a model that starts with {ZAI}"
        ));
    }
    let key = key.ok_or_else(|| format!("thClaws has no key: {}", inner.key_hint))?;
    let url = format!("{}/chat/completions", inner.base_url.trim_end_matches('/'));
    let make =
        || -> Arc<dyn Provider> { Arc::new(OpenAIProvider::new(key.clone()).with_base_url(url.clone()).with_strip_model_prefix(ZAI)) };
    Ok((keep(key.clone(), &make), key))
}

/// How the tokens a model takes at once are shared out: the answer may have so many, and the talk with the system prompt
/// so many.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Room {
    pub answer: u32,
    pub talk: usize,
}
/// The most one answer may have.
pub const ANSWER: u32 = 32_000;
/// The least that must be left for what is said: a question, and what one or two tools give back.
const LEAST: usize = 4_000;

/// The room of a model that takes `context` tokens at once. `system` and `tools`: what every request begins with. An error
/// when an agent does not fit in it at all.
pub fn room(model: &str, context: u32, system: usize, tools: usize) -> Result<Room, String> {
    let answer = (context / 4).min(ANSWER);
    let talk = (context as usize).saturating_sub(answer as usize + tools);
    if talk < system + LEAST {
        let k = |n: usize| n.div_ceil(1000);
        // a quarter of the whole is the answer's
        let need = (system + tools + LEAST) * 4 / 3;
        return Err(format!(
            "{model} takes {}k tokens at once, and an agent with its tools needs {}k: start it with more room (vLLM: --max-model-len, llama.cpp: --ctx-size), or pick another model",
            context as usize / 1000,
            k(need)
        ));
    }
    Ok(Room { answer, talk })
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
            description: m.context.map(purr_engine::context_in_words),
            context: m.context,
            value: id,
        })
        .collect()
}

/// Can a turn run on this model of OpenAI's or Anthropic's? They list what paints, listens and embeds as well, and OpenAI
/// some that answer at another route only (`…-pro`, `…-codex`): thClaws knows them by their names.
pub fn can_chat(id: &str) -> bool {
    const OTHER_WORK: [&str; 9] = ["audio", "realtime", "transcribe", "tts", "image", "search", "instruct", "embedding", "moderation"];
    let c = EffectiveCatalogue::load();
    let known = c.cache.as_ref().and_then(|c| c.find_entry(id)).or_else(|| c.baseline.find_entry(id));
    matches!(ProviderKind::detect(id), Some(ProviderKind::OpenAI | ProviderKind::Anthropic))
        && known.is_none_or(|m| m.chat != Some(false))
        && !id.split('-').any(|w| OTHER_WORK.contains(&w))
}

/// `gpt-5.4-2026-03-05` → `gpt-5.4`: the name a maker gives the newest build of a model.
pub fn undated(id: &str) -> &str {
    thclaws_core::model_catalogue::undated(id)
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

/// Is this a service whose prices thClaws' catalogue has? A server of one's own may run a model of the same name for nothing.
pub fn has_prices(service: Option<&Service>) -> bool {
    let of_the_maker = |s: &Service| ["https://api.anthropic.com", "https://api.openai.com"].iter().any(|m| s.base_url.starts_with(m));
    service.is_none_or(of_the_maker)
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
    /// the most one answer may have: thClaws asks for more by itself when an answer was cut off
    pub answer: u32,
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
        req.max_tokens = req.max_tokens.min(self.answer);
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
        let of = |k: Option<&str>| provider(&e.inner, crate::DEFAULT_MODEL, k.map(Key::new).as_ref(), None).unwrap();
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
    fn a_service_gets_its_own_key_and_no_other() {
        let e = crate::ThClaws::new(|| Some("made-up-key-of-the-server".into()));
        let service = |wire, key: Option<&str>| Service {
            id: "own".into(),
            name: "own".into(),
            wire,
            base_url: "http://127.0.0.1:9/v1/".into(),
            key: key.map(Key::new),
            context: None,
        };
        let of = |s: &Service| provider(&e.inner, "own/tiny", Some(&Key::new("made-up-key-of-the-turn")), Some(s)).unwrap();
        let (chat, key) = of(&service(Wire::Chat, Some("made-up-key-of-own")));
        assert_eq!(key, "made-up-key-of-own");
        assert_eq!(of(&service(Wire::Chat, None)).1, "", "neither the turn's GLM key nor the server's goes there");
        assert!(Arc::ptr_eq(&chat, &of(&service(Wire::Chat, Some("made-up-key-of-own"))).0));
        assert!(!Arc::ptr_eq(&chat, &of(&service(Wire::Messages, Some("made-up-key-of-own"))).0));
        let no = provider(&e.inner, "own/tiny", None, None).err().unwrap();
        assert!(no.contains("no model service \"own\"") && no.contains("zai/"), "{no}");
    }

    #[test]
    fn what_a_maker_lists_and_one_can_talk_with() {
        for yes in ["gpt-6.1-sol", "gpt-5.5", "gpt-4o-mini", "o4-mini", "claude-opus-5-6", "claude-haiku-5-5", "gpt-99"] {
            assert!(can_chat(yes), "{yes}");
        }
        for no in [
            "gpt-5.5-pro",
            "gpt-5.3-codex",
            "gpt-image-2",
            "gpt-4o-mini-tts",
            "gpt-4o-realtime-preview",
            "gpt-5-search-api",
            "gpt-3.5-turbo-instruct",
            "text-embedding-3-small",
            "whisper-1",
            "omni-moderation-latest",
            "sora-2",
        ] {
            assert!(!can_chat(no), "{no}");
        }
        assert_eq!((undated("gpt-5.4-2026-03-05"), undated("gpt-5.4")), ("gpt-5.4", "gpt-5.4"));
    }

    #[test]
    fn a_small_model_gets_a_short_talk_or_a_reason() {
        assert_eq!(room("own/big", 262_144, 6_000, 4_000).unwrap(), Room { answer: 32_000, talk: 226_144 });
        assert_eq!(room("own/small", 32_768, 6_000, 4_000).unwrap(), Room { answer: 8_192, talk: 20_576 });
        let no = room("own/tiny", 8_192, 6_000, 4_000).unwrap_err();
        assert!(no.starts_with("own/tiny takes 8k tokens at once, and an agent with its tools needs 19k"), "{no}");
        // what it asks for is enough
        assert!(room("own/x", 19_000, 6_000, 4_000).is_ok());
    }

    #[test]
    fn only_a_makers_own_service_has_a_price() {
        let at =
            |base: &str| Service { id: "a".into(), name: "a".into(), wire: Wire::Chat, base_url: base.into(), key: None, context: None };
        assert!(has_prices(None) && has_prices(Some(&at("https://api.openai.com/v1"))));
        assert!(!has_prices(Some(&at("http://10.0.0.2:8000/v1"))));
        assert!(cost("claude-sonnet-5-6", &Usage { input: 1_000_000, ..Default::default() }) > 0.0);
    }
}
