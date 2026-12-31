//! Turns on another service than Z.ai. A small server plays it, in both ways services are talked to, so what is checked is
//! what really goes over the line: the address, the key, the model's name, and that a tool still waits for a yes.
mod common;

use std::sync::{Arc, Mutex};

use common::*;
use purr_engine::*;
use serde_json::{Value, json};
use thclaws_sdk::ThClaws;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const GLM: &str = "made-up-glm-key-of-the-server";
const OWN: &str = "made-up-key-of-the-service";

#[derive(Debug, Clone)]
struct Asked {
    /// `POST /v1/messages HTTP/1.1` and the headers, in small letters
    head: String,
    body: Value,
}

/// A model service: it calls Write in its first answer of a turn, and says what came of it in the second.
struct Upstairs {
    url: String,
    asked: Arc<Mutex<Vec<Asked>>>,
}

async fn upstairs(wire: Wire) -> Upstairs {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let asked: Arc<Mutex<Vec<Asked>>> = Arc::default();
    let seen = asked.clone();
    tokio::spawn(async move {
        loop {
            let (mut c, _) = l.accept().await.unwrap();
            let seen = seen.clone();
            tokio::spawn(async move {
                let (mut got, mut buf) = (Vec::new(), vec![0; 1 << 16]);
                let (head, body) = loop {
                    let n = c.read(&mut buf).await.unwrap();
                    if n == 0 {
                        return;
                    }
                    got.extend_from_slice(&buf[..n]);
                    let Some(at) = got.windows(4).position(|w| w == b"\r\n\r\n") else { continue };
                    let head = String::from_utf8_lossy(&got[..at]).to_string();
                    let low = head.to_lowercase();
                    let long = low.lines().find_map(|l| l.strip_prefix("content-length: ")?.parse().ok()).unwrap_or(0);
                    if got.len() >= at + 4 + long {
                        break (head, got[at + 4..].to_vec());
                    }
                };
                let body: Value = serde_json::from_slice(&body).unwrap_or_default();
                seen.lock().unwrap().push(Asked { head: head.clone(), body: body.clone() });
                let (status, answer) =
                    if head.starts_with("POST ") { ("200 OK", answer(wire, &body)) } else { ("404 Not Found", String::new()) };
                let head = format!(
                    "HTTP/1.1 {status}\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    answer.len()
                );
                let _ = c.write_all((head + &answer).as_bytes()).await;
                let _ = c.shutdown().await;
            });
        }
    });
    Upstairs { url, asked }
}

fn answer(wire: Wire, body: &Value) -> String {
    let last = body["messages"].as_array().and_then(|m| m.last()).cloned().unwrap_or_default();
    let result = match wire {
        Wire::Chat => (last["role"] == "tool").then(|| last["content"].to_string()),
        Wire::Messages => {
            last["content"].as_array().and_then(|b| b.iter().find(|b| b["type"] == "tool_result")).map(|b| b["content"].to_string())
        }
    };
    let write = json!({ "path": "a.txt", "content": "from the service" }).to_string();
    let events: Vec<Value> = match (wire, result) {
        (Wire::Chat, None) => vec![
            json!({ "choices": [{ "index": 0, "delta": { "role": "assistant", "content": "I write it. " }, "finish_reason": null }] }),
            json!({ "choices": [{ "index": 0, "delta": { "tool_calls": [{ "index": 0, "id": "c1", "type": "function", "function": { "name": "Write", "arguments": write } }] }, "finish_reason": "tool_calls" }] }),
            json!({ "choices": [], "usage": { "prompt_tokens": 1000, "completion_tokens": 20 } }),
        ],
        (Wire::Chat, Some(r)) => vec![
            json!({ "choices": [{ "index": 0, "delta": { "content": format!("The tool said {r}") }, "finish_reason": "stop" }] }),
            json!({ "choices": [], "usage": { "prompt_tokens": 1100, "completion_tokens": 10 } }),
        ],
        (Wire::Messages, None) => vec![
            json!({ "type": "message_start", "message": { "model": "tiny", "usage": { "input_tokens": 1000, "output_tokens": 1 } } }),
            json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "text", "text": "" } }),
            json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": "I write it. " } }),
            json!({ "type": "content_block_stop", "index": 0 }),
            json!({ "type": "content_block_start", "index": 1, "content_block": { "type": "tool_use", "id": "c1", "name": "Write", "input": {} } }),
            json!({ "type": "content_block_delta", "index": 1, "delta": { "type": "input_json_delta", "partial_json": write } }),
            json!({ "type": "content_block_stop", "index": 1 }),
            json!({ "type": "message_delta", "delta": { "stop_reason": "tool_use" }, "usage": { "output_tokens": 20 } }),
            json!({ "type": "message_stop" }),
        ],
        (Wire::Messages, Some(r)) => vec![
            json!({ "type": "message_start", "message": { "model": "tiny", "usage": { "input_tokens": 1100, "output_tokens": 1 } } }),
            json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "text", "text": "" } }),
            json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": format!("The tool said {r}") } }),
            json!({ "type": "content_block_stop", "index": 0 }),
            json!({ "type": "message_delta", "delta": { "stop_reason": "end_turn" }, "usage": { "output_tokens": 10 } }),
            json!({ "type": "message_stop" }),
        ],
    };
    let named = |e: &Value| e["type"].as_str().map(|t| format!("event: {t}\n")).unwrap_or_default();
    let lines: String = events.iter().map(|e| format!("{}data: {e}\n\n", named(e))).collect();
    if wire == Wire::Chat { lines + "data: [DONE]\n\n" } else { lines }
}

fn as_service(s: &Upstairs, wire: Wire, key: Option<&str>) -> Service {
    // as each is named by its maker: an OpenAI address ends in /v1, an Anthropic one does not
    let base_url = if wire == Wire::Chat { format!("{}/v1", s.url) } else { s.url.clone() };
    Service { id: "own".into(), name: "The box upstairs".into(), wire, base_url, key: key.map(Key::new), context: Some(200_000) }
}
fn on(s: Service, p: &Place, prompt: &str) -> Turn {
    Turn { model: Some("own/qwen/tiny:8b".into()), service: Some(s), ..turn(&p.root, prompt) }
}

#[tokio::test]
async fn a_turn_on_another_service_asks_before_it_writes() {
    for wire in [Wire::Chat, Wire::Messages] {
        let (s, p) = (upstairs(wire).await, place());
        let e = ThClaws::new(|| Some(GLM.into()));
        assert!(e.speaks().contains(&wire));

        // no: nothing is written, and the model is told why
        let nobody = Person::who_allows(&[]);
        let ev = all(&e, on(as_service(&s, wire, Some(OWN)), &p, "write a.txt"), nobody.clone()).await;
        assert_eq!((outcome(&ev).stop, outcome(&ev).error), (Stop::End, None), "{ev:?}");
        assert_eq!(nobody.tools(), ["Write"]);
        assert!(text(&ev).contains("I write it.") && text(&ev).contains("not on a Friday"), "{wire:?}: {}", text(&ev));
        assert!(!p.root.join("a.txt").exists());

        // yes, in the same talk
        let t = Turn { resume: Some(session(&ev)), ..on(as_service(&s, wire, Some(OWN)), &p, "write it then") };
        let ev = all(&e, t, Person::who_allows(&["Write"])).await;
        assert_eq!(std::fs::read_to_string(p.root.join("a.txt")).unwrap(), "from the service");
        let o = outcome(&ev);
        assert_eq!((o.steps, o.usage.input, o.usage.output, o.cost_usd), (2, 2100, 30, 0.0), "{o:?}");
        assert!(matches!(&ev[0], Event::Session { model: Some(m), .. } if m == "own/qwen/tiny:8b"), "{ev:?}");

        // what went over the line
        let asked = s.asked.lock().unwrap().clone();
        let posts: Vec<_> = asked.iter().filter(|a| a.head.starts_with("POST ")).collect();
        let (route, header) = match wire {
            Wire::Chat => ("POST /v1/chat/completions ", format!("authorization: bearer {OWN}")),
            Wire::Messages => ("POST /v1/messages ", format!("x-api-key: {OWN}")),
        };
        assert_eq!(posts.len(), 4);
        for a in &posts {
            assert!(a.head.starts_with(route) && a.head.to_lowercase().contains(&header), "{}", a.head);
            assert_eq!(a.body["model"], "qwen/tiny:8b", "the service knows it by its own name");
        }
        assert!(!format!("{asked:?}").contains(GLM), "the GLM key never goes to another service");
        // and what stays in the folder
        let kept = std::fs::read_to_string(p.root.join(format!(".thclaws/state/sessions/{}.jsonl", session(&ev)))).unwrap();
        assert!(kept.contains("own/qwen/tiny:8b") && !kept.contains(OWN) && !kept.contains(GLM));
    }
}

#[tokio::test]
async fn a_server_of_ones_own_needs_no_key_and_never_gets_ours() {
    for wire in [Wire::Chat, Wire::Messages] {
        let (s, p) = (upstairs(wire).await, place());
        let e = ThClaws::new(|| Some(GLM.into()));
        const TURNS: &str = "made-up-glm-key-of-the-turn";
        let t = Turn { key: Some(Key::new(TURNS)), ..on(as_service(&s, wire, None), &p, "write a.txt") };
        assert_eq!(outcome(&all(&e, t, Arc::new(DenyAll)).await).error, None);
        for a in s.asked.lock().unwrap().iter() {
            let all = format!("{a:?}");
            assert!(a.head.contains("purrclaws-has-no-key-for-this") && !all.contains(TURNS) && !all.contains(GLM), "{}", a.head);
        }
    }
}

#[tokio::test]
async fn a_model_too_small_for_an_agent_is_refused_before_anything() {
    let (s, p) = (upstairs(Wire::Chat).await, place());
    let small = Service { context: Some(8192), ..as_service(&s, Wire::Chat, None) };
    let ev = all(&ThClaws::new(|| None), on(small, &p, "hi"), Arc::new(DenyAll)).await;
    let why = outcome(&ev).error.unwrap();
    assert!(why.starts_with("own/qwen/tiny:8b takes 8k tokens at once, and an agent with its tools needs "), "{why}");
    assert!(s.asked.lock().unwrap().is_empty(), "the service heard nothing");
    assert!(!p.root.join(".thclaws/state/sessions").exists(), "nothing is left behind");
    // what an agent begins with. When this grows, the words above and docs/models.md say another number
    println!("{why}");

    let fits = Service { context: Some(32_768), ..as_service(&s, Wire::Chat, None) };
    assert_eq!(outcome(&all(&ThClaws::new(|| None), on(fits, &p, "hi"), Arc::new(DenyAll)).await).error, None);
    let asked = s.asked.lock().unwrap().clone();
    let post = asked.iter().find(|a| a.head.starts_with("POST ")).unwrap();
    let most = post.body["max_completion_tokens"].as_u64().unwrap();
    assert!((1..=8192).contains(&most), "an answer leaves room for the talk: {most}");
}

#[tokio::test]
async fn a_service_that_is_not_there_is_named() {
    let p = place();
    let gone = Service {
        id: "own".into(),
        name: "The box upstairs".into(),
        wire: Wire::Chat,
        base_url: "http://127.0.0.1:9/v1".into(),
        key: None,
        context: None,
    };
    let why = outcome(&all(&ThClaws::new(|| None), on(gone, &p, "hi"), Arc::new(DenyAll)).await).error.unwrap();
    assert!(why.starts_with("The box upstairs cannot be reached"), "{why}");
}
