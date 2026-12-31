//! What the host (`host/host.ts`) and this crate say to each other: one JSON object per line, orders on its stdin, news on
//! its stdout.

use std::collections::BTreeMap;
use std::path::PathBuf;

use purr_engine::{Attachment, Image, ToolKind, Usage};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Model keys by omp's provider name. It cannot be printed; it is written to the host's stdin and nowhere else.
#[derive(Clone, Default, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct Keys(pub BTreeMap<String, String>);

impl Keys {
    /// Z.ai's alone; none is no provider at all.
    pub fn zai(key: Option<&str>) -> Self {
        Self(key.map(|k| ("zai".to_string(), k.to_string())).into_iter().collect())
    }
}

impl std::fmt::Debug for Keys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Keys({})", self.0.keys().cloned().collect::<Vec<_>>().join(", "))
    }
}

/// One message of the talk before, words only.
#[derive(Debug, Clone, Serialize)]
pub struct Said {
    pub role: purr_engine::Role,
    pub text: String,
}

/// A key or a pass that stands for one: it cannot be printed either.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct Hidden(pub String);

impl std::fmt::Debug for Hidden {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("***")
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    pub turn: u64,
    pub session: String,
    /// the session is there already; else it is made with this id
    pub resume: bool,
    pub cwd: PathBuf,
    pub prompt: String,
    /// what was said in it so far, for a session omp has no file of
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub before: Vec<Said>,
    pub attachments: Vec<Attachment>,
    pub model: String,
    pub plan: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub append: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fence: Option<PathBuf>,
    pub env: BTreeMap<String, String>,
    /// this turn's own Z.ai key, or the pass for it; without one it runs on the host's
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<Hidden>,
}

/// To the host.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum Order {
    /// first: where omp's sessions are, and the keys; and where Z.ai is asked, when that is not Z.ai itself
    Init {
        sessions: PathBuf,
        keys: Keys,
        #[serde(skip_serializing_if = "Option::is_none")]
        door: Option<String>,
        /// the files and folders with keys, on this computer: no file tool opens them
        #[serde(skip_serializing_if = "Vec::is_empty")]
        closed: Vec<PathBuf>,
    },
    /// the keys changed
    Keys {
        keys: Keys,
    },
    Run(Run),
    Answer {
        ask: u64,
        ok: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        why: Option<String>,
    },
    Cancel {
        turn: u64,
    },
    Ping {
        id: u64,
    },
    Models {
        id: u64,
    },
    Fork {
        id: u64,
        session: String,
        to: String,
    },
}

/// From the host.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum News {
    Ready {
        version: String,
        #[serde(default)]
        ms: u64,
    },
    /// omp's SDK did not load: the host is about to exit
    Broken {
        error: String,
    },
    Ev {
        turn: u64,
        #[serde(flatten)]
        what: What,
    },
    Ask {
        turn: u64,
        ask: u64,
        tool: String,
        /// what to call it in the question: `read (fetch)`, so that "always" for web pages is not "always" for `ssh://`
        #[serde(default)]
        name: Option<String>,
        kind: ToolKind,
        #[serde(default)]
        input: Value,
        call: String,
    },
    /// a command started or ended (its process group), so it can be stopped when the host cannot do it any more
    Cmd {
        pid: i32,
        on: bool,
    },
    Done(End),
    /// the session file is closed
    Closed {
        turn: u64,
    },
    Reply {
        id: u64,
        #[serde(default)]
        ok: Value,
        #[serde(default)]
        error: Option<String>,
    },
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "e", rename_all = "lowercase")]
pub enum What {
    Text {
        text: String,
    },
    Thinking {
        text: String,
    },
    Tool {
        id: String,
        name: String,
        #[serde(default)]
        input: Value,
    },
    Result {
        id: String,
        ok: bool,
        #[serde(default)]
        output: String,
        #[serde(default)]
        images: Vec<Image>,
    },
    Note {
        text: String,
    },
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct End {
    pub turn: u64,
    pub stop: How,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub usage: Usage,
    #[serde(default)]
    pub steps: u32,
    #[serde(default)]
    pub cost: f64,
    #[serde(default)]
    pub api_ms: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum How {
    End,
    Cancelled,
    Limit,
    Failed,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn orders_read_like_the_host_expects() {
        let keys = Keys(BTreeMap::from([("zai".to_string(), "sekret-sekret".to_string())]));
        assert_eq!(format!("{:?}", Order::Keys { keys: keys.clone() }), "Keys { keys: Keys(zai) }", "a key is not printed");
        assert_eq!(
            serde_json::to_value(Order::Init { sessions: "/s".into(), keys: keys.clone(), door: None, closed: vec![] }).unwrap(),
            json!({ "t": "init", "sessions": "/s", "keys": { "zai": "sekret-sekret" } })
        );
        let v = serde_json::to_value(Order::Init {
            sessions: "/s".into(),
            keys,
            door: Some("http://127.0.0.1:1/x".into()),
            closed: vec!["/k/glm_key".into()],
        })
        .unwrap();
        assert_eq!(v["door"], "http://127.0.0.1:1/x");
        assert_eq!(v["closed"], json!(["/k/glm_key"]));
        let run = Order::Run(Run {
            turn: 7,
            session: "s".into(),
            resume: false,
            cwd: "/x".into(),
            prompt: "hi".into(),
            before: vec![Said { role: purr_engine::Role::User, text: "hello".into() }],
            attachments: vec![Attachment { path: "/a.png".into(), media_type: "image/png".into() }],
            model: "zai/glm-5.4".into(),
            plan: true,
            append: None,
            fence: None,
            env: BTreeMap::new(),
            key: Some(Hidden("sekret-of-ann".into())),
        });
        assert!(!format!("{run:?}").contains("sekret"));
        let v = serde_json::to_value(run).unwrap();
        assert_eq!((&v["t"], &v["turn"], &v["attachments"][0]["mediaType"]), (&json!("run"), &json!(7), &json!("image/png")));
        assert!(v.get("fence").is_none() && v["key"] == "sekret-of-ann");
        assert_eq!(v["before"], json!([{ "role": "user", "text": "hello" }]));
    }

    #[test]
    fn news_is_read_and_what_is_missing_has_a_default() {
        let n = |v: Value| serde_json::from_value::<News>(v).unwrap();
        assert!(
            matches!(n(json!({ "t": "ev", "turn": 1, "e": "text", "text": "hi" })), News::Ev { turn: 1, what: What::Text { text } } if text == "hi")
        );
        assert!(matches!(
            n(json!({ "t": "ask", "turn": 1, "ask": 2, "tool": "bash", "kind": "execute", "input": {}, "call": "c" })),
            News::Ask { kind: ToolKind::Execute, .. }
        ));
        let News::Done(e) = n(
            json!({ "t": "done", "turn": 1, "stop": "end", "usage": { "input": 5, "output": 1, "cacheRead": 2, "cacheWrite": 0 }, "apiMs": 9 }),
        ) else {
            panic!()
        };
        assert_eq!((e.stop, e.usage.cache_read, e.api_ms), (How::End, 2, Some(9)));
        assert!(serde_json::from_value::<News>(json!({ "t": "something new" })).is_err());
    }
}
