//! A model that follows the prompt like a script, to try the engine without a key: `ThClaws::new(|| None).provider(...)`.
//!
//! Each line of the prompt is one answer of the model; ` ;; ` separates the things one answer has.
//!
//! | piece | what the model does |
//! |---|---|
//! | `say <text>` | says it |
//! | `think <text>` | thinks it |
//! | `call <tool> <json>` | calls a tool |
//! | `tell` | says what the last tools gave back, as the model got it |
//! | `system` | says its system prompt |
//! | `slow` | says a word every 20 ms and never ends |
//! | `wait <ms>` | sends nothing for so long, in the middle of its answer |
//! | `fail <text>` | the service answers with this error |

use std::sync::Mutex;
use std::time::Duration;

use async_trait::async_trait;
use futures::StreamExt;
use thclaws_core::Error;
use thclaws_core::providers::{EventStream, Provider, ProviderEvent, StreamRequest, Usage};
use thclaws_core::types::{ContentBlock, Role};

#[derive(Default)]
pub struct Script {
    /// every request, as the service would get it
    pub seen: Mutex<Vec<StreamRequest>>,
}

fn said(b: &ContentBlock) -> Option<&str> {
    if let ContentBlock::Text { text } = b { Some(text) } else { None }
}

#[async_trait]
impl Provider for Script {
    async fn stream(&self, req: StreamRequest) -> thclaws_core::Result<EventStream> {
        crate::lock(&self.seen).push(req.clone());
        let at = req.messages.iter().rposition(|m| m.role == Role::User && m.content.iter().any(|b| said(b).is_some()));
        let at = at.ok_or_else(|| Error::Provider("the script got no prompt".into()))?;
        let prompt = req.messages[at].content.iter().find_map(said).unwrap_or_default();
        let step = req.messages[at + 1..].iter().filter(|m| m.role == Role::Assistant).count();
        let line = prompt.lines().nth(step).unwrap_or_default().to_string();
        if let Some(why) = line.strip_prefix("fail ") {
            return Err(Error::Provider(why.into()));
        }
        let results: Vec<String> = req
            .messages
            .last()
            .into_iter()
            .flat_map(|m| &m.content)
            .filter_map(|b| if let ContentBlock::ToolResult { content, .. } = b { Some(content.to_text()) } else { None })
            .collect();
        let events = async_stream::stream! {
            yield Ok(ProviderEvent::MessageStart { model: req.model.clone() });
            for (n, piece) in line.split(" ;; ").enumerate() {
                let (word, rest) = piece.trim().split_once(' ').unwrap_or((piece.trim(), ""));
                match word {
                    "say" => yield Ok(ProviderEvent::TextDelta(rest.into())),
                    "think" => yield Ok(ProviderEvent::ThinkingDelta(rest.into())),
                    "tell" => yield Ok(ProviderEvent::TextDelta(results.join("\n---\n"))),
                    "system" => yield Ok(ProviderEvent::TextDelta(req.system.clone().unwrap_or_default())),
                    "slow" => loop {
                        yield Ok(ProviderEvent::TextDelta("word ".into()));
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    },
                    "wait" => tokio::time::sleep(Duration::from_millis(rest.parse().unwrap_or(0))).await,
                    "call" => {
                        let (name, input) = rest.split_once(' ').unwrap_or((rest, "{}"));
                        yield Ok(ProviderEvent::ToolUseStart { id: format!("call-{at}-{step}-{n}"), name: name.into(), thought_signature: None });
                        yield Ok(ProviderEvent::ToolUseDelta { partial_json: input.into() });
                        yield Ok(ProviderEvent::ContentBlockStop);
                    }
                    _ => {}
                }
            }
            let usage = Usage { input_tokens: 10, output_tokens: 5, cache_read_input_tokens: Some(3), ..Default::default() };
            yield Ok(ProviderEvent::MessageStop { stop_reason: Some("stop".into()), usage: Some(usage) });
        };
        Ok(events.boxed())
    }
}
