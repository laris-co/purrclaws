//! One chat turn: the request, its events (one JSON line each), and running it on an engine. Skeleton: the shapes and the
//! two ways to call it; the turn itself is issue #7.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::App;
use crate::http::{Fail, Who};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TurnRequest {
    pub prompt: Option<String>,
    pub cwd: Option<String>,
    pub session_id: Option<String>,
    pub model: Option<String>,
    pub auth: Option<String>,
    pub args: Option<String>,
    pub debug: Option<bool>,
    pub attachments: Option<Vec<purr_engine::Attachment>>,
    pub workspace: Option<String>,
    pub bot: Option<String>,
    pub permission_mode: Option<String>,
    pub turn_id: Option<String>,
    pub engine: Option<String>,
    pub origin: Option<String>,
    pub via: Option<String>,
    pub trace: Option<String>,
    pub from: Option<String>,
    pub queued_at: Option<f64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tokens {
    #[serde(rename = "in")]
    pub input: u64,
    pub out: u64,
    pub cache_read: u64,
    pub cache_write: u64,
}

/// One line of the answer of POST /api/turn. `docs/contract/README.md` and server/models/chat.ts have every field.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", rename_all_fields = "camelCase")]
pub enum TurnEvent {
    Recall {
        ms: u64,
        hits: Vec<Value>,
    },
    /// `claude_code` is the engine's name and version: the page's old name for it
    Init {
        session_id: String,
        model: String,
        cwd: String,
        claude_code: String,
        trace: String,
    },
    Delta {
        text: String,
    },
    ThinkingDelta {
        text: String,
    },
    /// thinking | writing | tool
    Phase {
        phase: &'static str,
        #[serde(skip_serializing_if = "Option::is_none")]
        tool: Option<String>,
    },
    Assistant {
        blocks: Vec<Value>,
    },
    User {
        blocks: Vec<Value>,
    },
    Approval {
        id: String,
        tool: String,
        input: Value,
        #[serde(skip_serializing_if = "Option::is_none")]
        tool_use_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        for_admin: Option<bool>,
    },
    ApprovalDone {
        id: String,
        allow: bool,
    },
    Result {
        subtype: String,
        is_error: bool,
        session_id: String,
        ms: u64,
        turns: u32,
        cost_usd: f64,
        denied: Vec<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        api_ms: Option<u64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        tokens: Option<Tokens>,
    },
    Error {
        message: String,
    },
}

pub type TurnStream = futures::stream::BoxStream<'static, TurnEvent>;

/// Start a turn. An early refusal is the `Fail`; after that everything comes on the stream. Dropping the stream only
/// detaches the reader: the turn runs to its end, and Stop ends it.
pub async fn start(_app: &Arc<App>, _order: TurnRequest, _who: &Who) -> Result<TurnStream, Fail> {
    Err(Fail::new(501, "not ported to the Rust server yet"))
}

/// What a turn said, for callers that wait for the end (rooms, tasks, the hub).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Said {
    /// the words after its last tool call, trimmed
    pub text: String,
    pub session: Option<String>,
}

/// Run a turn and wait for its words. A turn that failed is an error with its reason.
pub async fn ask(app: &Arc<App>, order: TurnRequest, who: &Who) -> Result<Said, Fail> {
    use futures::StreamExt;
    let mut s = start(app, order, who).await?;
    let (mut words, mut whole, mut err, mut out, mut failed) = (String::new(), String::new(), String::new(), Said::default(), false);
    while let Some(e) = s.next().await {
        match e {
            TurnEvent::Init { session_id, .. } => out.session = Some(session_id),
            TurnEvent::Delta { text } => words.push_str(&text),
            TurnEvent::User { .. } => words.clear(),
            TurnEvent::Assistant { blocks } => {
                if let Some(t) = blocks.iter().rev().find(|b| b["type"] == "text").and_then(|b| b["text"].as_str()) {
                    whole = t.into();
                }
            }
            TurnEvent::Result { is_error, session_id, .. } => {
                failed = is_error;
                out.session = Some(session_id);
            }
            TurnEvent::Error { message } => err = message,
            _ => {}
        }
    }
    out.text = if words.trim().is_empty() { whole.trim().into() } else { words.trim().into() };
    if failed || (out.text.is_empty() && !err.is_empty()) {
        let why = [err, out.text].into_iter().find(|s| !s.is_empty()).unwrap_or_else(|| "the turn failed".into());
        return Err(Fail::new(502, why));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn events_read_like_the_page_expects() {
        let v = |e: TurnEvent| serde_json::to_value(e).unwrap();
        assert_eq!(v(TurnEvent::ThinkingDelta { text: "x".into() }), json!({ "type": "thinking_delta", "text": "x" }));
        assert_eq!(v(TurnEvent::Phase { phase: "writing", tool: None }), json!({ "type": "phase", "phase": "writing" }));
        assert_eq!(
            v(TurnEvent::Init { session_id: "s".into(), model: "m".into(), cwd: "/".into(), claude_code: "c".into(), trace: "t".into() })["claudeCode"],
            "c"
        );
        let r = TurnEvent::Result {
            subtype: "success".into(),
            is_error: false,
            session_id: "s".into(),
            ms: 1,
            turns: 1,
            cost_usd: 0.0,
            denied: vec![],
            api_ms: None,
            tokens: Some(Tokens { input: 5, ..Default::default() }),
        };
        assert_eq!(v(r)["tokens"], json!({ "in": 5, "out": 0, "cacheRead": 0, "cacheWrite": 0 }));
        let o: TurnRequest = serde_json::from_value(json!({ "prompt": "x", "sessionId": null, "queuedAt": 5 })).unwrap();
        assert_eq!((o.prompt.as_deref(), o.session_id, o.queued_at), (Some("x"), None, Some(5.0)));
    }
}
