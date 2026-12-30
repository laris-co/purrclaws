//! The end of a talk, with the time of every message: what `purrclaws peek`, `active`, `online` and `talk --wait` look at.
//! They ask again every few seconds, often about many sessions, so only the end of a transcript is read, never all of it.
//!
//! A session in a herdr pane is written by its engine, into the engine's own file. While it works there that file is what
//! counts; once it pauses, what is new there is added to our transcript first (as [`super::catch_up`] does by itself while
//! somebody looks at the page).

use std::sync::Arc;

use purr_engine::{Message, Role};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::{catch_up, from_line, index, live, transcripts};
use crate::App;
use crate::chat::blocks;

/// Messages told when nobody says how many, and at most.
pub const LAST: usize = 25;
pub const MOST: usize = 2000;

/// `None`: there is no such session.
pub async fn of(app: &Arc<App>, id: &str, last: usize) -> Option<Value> {
    let last = last.min(MOST);
    let pane = live::agent(app, id, false).await;
    if pane.as_ref().is_some_and(|p| p.status != "working") {
        catch_up::session(app, id).await;
    }
    let row = index::get(app, id).await?;
    let (at, sid) = (app.clone(), id.to_string());
    let ours = tokio::task::spawn_blocking(move || {
        let file = index::transcript_of(&at, &sid)?.file.clone();
        let m = std::fs::metadata(&file).ok()?;
        Some((end_of(&file, last), file, m.len(), index::modified_ms(&m)))
    });
    let ours = ours.await.unwrap_or_default();
    let works = pane.is_some_and(|p| p.status == "working");
    let theirs = if works || ours.is_none() { of_engine(app, &row.engine, id, last).await } else { None };
    let file = ours.as_ref().map(|(_, f, ..)| f.clone());
    let bytes = ours.as_ref().map(|(.., n, _)| *n);
    let written = ours.as_ref().map_or(row.last_modified, |(.., at)| *at);
    let messages = theirs.or(ours.map(|(m, ..)| m)).unwrap_or_default();
    // an engine's own file is not looked at here: its last message says when it was written
    let modified = messages.iter().filter_map(|m| m["at"].as_u64()).fold(written, u64::max);
    Some(json!({
        "session": id, "engine": row.engine, "cwd": row.cwd, "title": row.title(),
        "file": file, "bytes": bytes, "modified": modified, "messages": messages,
    }))
}

async fn of_engine(app: &App, engine: &str, id: &str, last: usize) -> Option<Vec<Value>> {
    let e = app.engines.get(engine)?;
    let all = tokio::time::timeout(index::ENGINE_TIME, e.history(id)).await.ok()??;
    let from = all.len().saturating_sub(last);
    Some(all[from..].iter().map(message_of).collect())
}
fn message_of(m: &Message) -> Value {
    let content = Value::Array(m.parts.iter().map(blocks::of_part).collect());
    told(if m.role == Role::User { "user" } else { "assistant" }, &m.id, m.at, m.model.as_deref(), false, content)
}

/// The last messages of a transcript, oldest first.
fn end_of(file: &std::path::Path, last: usize) -> Vec<Value> {
    // some lines are names and tags, so a few more are read; when those were not enough, twice as many
    let mut lines = last + 8;
    loop {
        let read = transcripts::last_lines(file, lines);
        let all = read.len() < lines;
        let mut out: Vec<Value> = read.iter().filter_map(|l| line(l)).collect();
        if all || out.len() >= last || lines > 4 * MOST {
            return out.split_off(out.len().saturating_sub(last));
        }
        lines *= 2;
    }
}

fn line(l: &[u8]) -> Option<Value> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Line {
        #[serde(rename = "type")]
        kind: String,
        uuid: Option<String>,
        at: Option<u64>,
        #[serde(default)]
        is_api_error_message: bool,
        message: Option<Value>,
    }
    let l: Line = from_line(l)?;
    let mut m = l.message.filter(|m| m.is_object() && (l.kind == "user" || l.kind == "assistant"))?;
    let model = m["model"].as_str().map(String::from);
    Some(told(&l.kind, l.uuid.as_deref().unwrap_or_default(), l.at, model.as_deref(), l.is_api_error_message, m["content"].take()))
}

fn told(role: &str, uuid: &str, at: Option<u64>, model: Option<&str>, failed: bool, content: Value) -> Value {
    let mut blocks = super::history::blocks(content);
    for b in blocks.iter_mut().filter_map(Value::as_object_mut) {
        // a terminal shows no picture, and one is megabytes
        if b.contains_key("src") {
            b.insert("src".into(), Value::Null);
        }
        if let Some(i) = b.get_mut("images") {
            *i = json!([]);
        }
    }
    let mut m = Map::from_iter([("role".to_string(), json!(role)), ("uuid".into(), json!(uuid)), ("at".into(), json!(at))]);
    if let Some(model) = model {
        m.insert("model".into(), json!(model));
    }
    if failed {
        // why the turn failed, in the server's words: no answer of the model's
        m.insert("failed".into(), json!(true));
    }
    m.insert("blocks".into(), json!(blocks));
    Value::Object(m)
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::*;

    #[tokio::test]
    async fn the_end_with_times() {
        let (app, _d) = App::for_test();
        let picture = json!({ "type": "user", "uuid": "p", "at": 4, "message": { "content": [
            { "type": "image", "source": { "type": "base64", "media_type": "image/png", "data": "QUJD" } }] } });
        let failed = json!({ "type": "assistant", "uuid": "f", "at": 5, "isApiErrorMessage": true, "message": { "content": [{ "type": "text", "text": "429" }] } });
        let mut lines = vec![user("u1", "hello"), assistant("a1", "hi")];
        // names and tags are no messages: however many there are, the messages before them are found
        lines.extend((0..40).map(|n| json!({ "type": "title", "title": n.to_string(), "at": 3 })));
        lines.extend([picture, failed]);
        let file = transcript(&app, &id(1), "/x", "thclaws", &lines);
        let t = of(&app, &id(1), 3).await.unwrap();
        assert_eq!((t["file"].as_str(), t["engine"].as_str(), t["cwd"].as_str()), (file.to_str(), Some("thclaws"), Some("/x")));
        assert_eq!(t["bytes"].as_u64(), Some(std::fs::metadata(&file).unwrap().len()));
        let m = t["messages"].as_array().unwrap();
        assert_eq!(m.len(), 3);
        assert_eq!(
            m[0],
            json!({ "role": "assistant", "uuid": "a1", "at": 3, "model": "m/1", "blocks": [{ "type": "text", "text": "hi" }] })
        );
        assert_eq!(m[1]["blocks"][0], json!({ "type": "image", "src": null }));
        assert_eq!((m[2]["failed"].as_bool(), m[2]["blocks"][0]["text"].as_str()), (Some(true), Some("429")));
        assert_eq!(of(&app, &id(1), 0).await.unwrap()["messages"], json!([]));
        assert_eq!(of(&app, &id(1), 99).await.unwrap()["messages"].as_array().unwrap().len(), 4);
        assert!(of(&app, &id(2), 3).await.is_none());
    }
}
