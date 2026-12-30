//! A message's content (text, thinking, tool calls, tool results, pictures) cut into the small blocks a page or the CLI
//! draws: `blocks` of the assistant and user events, and of a session's history.

use base64::Engine as _;
use purr_engine::{Image, Part};
use serde_json::{Value, json};

/// A tool's result is shown up to this many characters; the transcript keeps the rest.
const SHOWN: usize = 4000;
/// Base64 of a picture that still goes into a message as it is; a larger one is a note.
const INLINE: usize = 4 * 1024 * 1024;
/// What a transcript keeps of one tool result.
const KEPT: usize = 1024 * 1024;

/// The first `n` characters, and whether that was all.
fn cut(s: &str, n: usize) -> (&str, bool) {
    match s.char_indices().nth(n) {
        Some((at, _)) => (&s[..at], false),
        None => (s, true),
    }
}

/// Content as the transcript has it, as blocks for the page.
pub fn blocks(content: &Value) -> Vec<Value> {
    match content {
        Value::String(s) => vec![json!({ "type": "text", "text": s })],
        Value::Array(a) => a.iter().map(block).collect(),
        _ => vec![],
    }
}

fn block(b: &Value) -> Value {
    match b["type"].as_str().unwrap_or_default() {
        "text" => json!({ "type": "text", "text": b["text"] }),
        "thinking" => json!({ "type": "thinking", "text": b["thinking"] }),
        "tool_use" => json!({ "type": "tool_use", "id": b["id"], "name": b["name"], "input": b["input"] }),
        "image" => image(b),
        "tool_result" => {
            let c = &b["content"];
            let (mut text, mut images) = (String::new(), vec![]);
            match c {
                Value::String(s) => text.push_str(s),
                Value::Array(a) => {
                    text = a.iter().map(|x| x["text"].as_str().unwrap_or_default()).collect::<Vec<_>>().join("\n");
                    images = a.iter().filter(|x| x["type"] == "image").map(image).filter(|x| !x["src"].is_null()).collect();
                }
                _ => {}
            }
            json!({ "type": "tool_result", "toolUseId": b["tool_use_id"], "isError": b["is_error"].as_bool().unwrap_or(false), "text": cut(&text, SHOWN).0, "images": images })
        }
        other => json!({ "type": other }),
    }
}

/// A picture for the page: a data URL when it is small enough, else a note.
fn image(b: &Value) -> Value {
    let s = &b["source"];
    match (s["type"].as_str(), s["data"].as_str()) {
        (Some("base64"), Some(d)) if !d.is_empty() && d.len() < INLINE => {
            json!({ "type": "image", "src": format!("data:{};base64,{d}", s["media_type"].as_str().unwrap_or("image/png")) })
        }
        (Some("base64"), _) => json!({ "type": "image", "src": null, "note": "image too large to show" }),
        _ => json!({ "type": "image", "src": null, "note": "image" }),
    }
}

/// A picture as the transcript keeps it.
pub fn image_content(media_type: &str, base64: &str) -> Value {
    json!({ "type": "image", "source": { "type": "base64", "media_type": media_type, "data": base64 } })
}

/// A staged picture's bytes as the transcript keeps them, when the page could show it.
pub fn picture(media_type: &str, bytes: &[u8]) -> Option<Value> {
    // base64 is a third longer
    (bytes.len() < INLINE / 4 * 3).then(|| image_content(media_type, &base64::engine::general_purpose::STANDARD.encode(bytes)))
}

pub fn tool_use(id: &str, name: &str, input: &Value) -> Value {
    json!({ "type": "tool_use", "id": id, "name": name, "input": input })
}

pub fn tool_result(id: &str, ok: bool, output: &str, images: &[Image]) -> Value {
    let (kept, whole) = cut(output, KEPT);
    let text = if whole { kept.to_string() } else { format!("{kept}\n… (cut here: {} bytes in all)", output.len()) };
    let mut content = vec![json!({ "type": "text", "text": text })];
    content.extend(images.iter().map(|i| image_content(&i.media_type, &i.data)));
    json!({ "type": "tool_result", "tool_use_id": id, "is_error": !ok, "content": content })
}

/// A piece of an engine's own history, as the transcript keeps it.
pub fn of_part(p: &Part) -> Value {
    match p {
        Part::Text(t) => json!({ "type": "text", "text": t }),
        Part::Thinking(t) => json!({ "type": "thinking", "thinking": t }),
        Part::ToolUse { id, name, input } => tool_use(id, name, input),
        Part::ToolResult { id, ok, output, images } => tool_result(id, *ok, output, images),
        Part::Image(i) => image_content(&i.media_type, &i.data),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_of_block() {
        let c = json!([
            { "type": "text", "text": "hi" },
            { "type": "thinking", "thinking": "hm", "signature": "x" },
            tool_use("t1", "Write", &json!({ "file_path": "a" })),
            { "type": "server_tool_use", "secret": 1 },
        ]);
        assert_eq!(
            blocks(&c),
            [
                json!({ "type": "text", "text": "hi" }),
                json!({ "type": "thinking", "text": "hm" }),
                json!({ "type": "tool_use", "id": "t1", "name": "Write", "input": { "file_path": "a" } }),
                json!({ "type": "server_tool_use" }),
            ]
        );
        assert_eq!(blocks(&json!("plain")), [json!({ "type": "text", "text": "plain" })]);
        assert!(blocks(&Value::Null).is_empty());
    }

    #[test]
    fn results_with_pictures_are_cut_for_the_page_only() {
        let long = "ก".repeat(5000);
        let kept = tool_result("t1", false, &long, &[Image { media_type: "image/png".into(), data: "AAAA".into() }]);
        assert_eq!(kept["content"][0]["text"].as_str().unwrap().chars().count(), 5000);
        let b = &blocks(&json!([kept]))[0];
        assert_eq!(b["text"].as_str().unwrap().chars().count(), 4000);
        assert_eq!((b["toolUseId"].as_str(), b["isError"].as_bool()), (Some("t1"), Some(true)));
        assert_eq!(b["images"][0]["src"], "data:image/png;base64,AAAA");
        let big = image(&image_content("image/png", &"A".repeat(INLINE)));
        assert_eq!(big, json!({ "type": "image", "src": null, "note": "image too large to show" }));
        let s = tool_result("t", true, &"x".repeat(KEPT + 10), &[]);
        assert!(s["content"][0]["text"].as_str().unwrap().ends_with("bytes in all)"));
    }
}
