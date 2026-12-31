//! One turn of a workspace's bot, for rooms and tasks: here, as any other turn (its soul, its engine, its memory), or, for a
//! bot that lives on another machine, through the purrbot of that machine (`PURRBOT_PEERS`).

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use async_trait::async_trait;
use futures::StreamExt;
use serde_json::{Value, json};

use super::prefs;
use super::store::WsBot;
use crate::App;
use crate::chat::turn::{self, Said, TurnRequest};
use crate::http::{Fail, Who};
use crate::sessions::{answer, index};

/// How a bot takes one turn.
#[async_trait]
pub trait BotTurn: Send + Sync {
    async fn turn(&self, app: &Arc<App>, ws: &str, bot: &WsBot, prompt: String, session: Option<String>) -> Result<Said, Fail>;
}

/// The real one.
#[derive(Default)]
pub struct HereOrPeer {
    http: OnceLock<reqwest::Client>,
}

#[async_trait]
impl BotTurn for HereOrPeer {
    async fn turn(&self, app: &Arc<App>, ws: &str, bot: &WsBot, prompt: String, session: Option<String>) -> Result<Said, Fail> {
        let permission = prefs::permission_of(app, &bot.cwd);
        if let Some(machine) = bot.machine.as_deref().filter(|m| !m.is_empty() && !m.eq_ignore_ascii_case(&app.settings.machine)) {
            let base = peer(&app.settings.peers, machine)
                .ok_or_else(|| Fail::bad(format!("{} lives on {machine}, and no purrbot peer is set for it (PURRBOT_PEERS)", bot.name)))?;
            let mut body = json!({ "prompt": prompt, "cwd": bot.cwd, "permissionMode": permission });
            if let Some(s) = &session {
                body["sessionId"] = json!(s);
            }
            // the NAME of the bot's token goes along (that machine reads it from its own store), never a key
            if let Some(t) = bot.token.as_deref().filter(|t| !t.is_empty()) {
                body["auth"] = json!(format!("token:{t}"));
            }
            return ask_peer(self.http.get_or_init(client), base, machine, &body, session).await;
        }
        // rooms and tasks may share a talk (the one that was open in a pane): they take turns at it, however long one takes
        let _one = match &session {
            Some(id) => Some(app.lives.asking(id).lock_owned().await),
            None => None,
        };
        let order = TurnRequest {
            prompt: Some(prompt),
            // the folder's own credentials; without them the turn takes the bot's token, then Settings'
            auth: prefs::read(app).auth.get(&bot.cwd).cloned(),
            cwd: Some(bot.cwd.clone()),
            session_id: session,
            permission_mode: Some(permission),
            workspace: Some(ws.into()),
            bot: Some(bot.id.clone()),
            ..Default::default()
        };
        let (id, words) = (order.session_id.clone(), order.prompt.clone().unwrap_or_default());
        match (turn::ask(app, order, &Who::local()).await, id) {
            // its talk is open in a pane or a terminal: asked there, not beside it
            (Err(f), Some(id)) if ["herdr", "terminal"].iter().any(|by| f.more.get("writer").is_some_and(|w| w["by"] == *by)) => {
                let text = answer::ask(app, &id, &words).await?;
                let engine = index::get(app, &id).await.map(|row| row.engine.clone());
                Ok(Said { text, session: Some(id), engine })
            }
            (r, _) => r,
        }
    }
}

// A turn may take hours, so there is no limit on the whole; but a peer that is gone must be noticed.
fn client() -> reqwest::Client {
    let b = reqwest::Client::builder().connect_timeout(Duration::from_secs(15)).tcp_keepalive(Duration::from_secs(30));
    b.build().unwrap_or_default()
}

/// The peer whose first host label is this machine.
pub fn peer<'a>(peers: &'a [String], machine: &str) -> Option<&'a str> {
    peers.iter().map(String::as_str).find(|p| {
        let host = url::Url::parse(p).ok().and_then(|u| u.host_str().map(String::from)).unwrap_or_default();
        host.split('.').next().is_some_and(|h| h.eq_ignore_ascii_case(machine))
    })
}

/// The longest line of a peer that is read (a tool's result may be big, pictures and all).
const LINE_MAX: usize = 64 * 1024 * 1024;

// An error names the machine, not the peer's address: it stays in the room, and an address may have a password in it.
async fn ask_peer(http: &reqwest::Client, base: &str, machine: &str, body: &Value, session: Option<String>) -> Result<Said, Fail> {
    let gone = |e: reqwest::Error| Fail::new(502, format!("the purrbot on {machine} did not answer: {}", reason(e)));
    let mut r = http.post(format!("{base}/api/turn")).json(body).send().await.map_err(gone)?;
    let code = r.status();
    if !code.is_success() {
        let mut words = Vec::new();
        while words.len() < 4096
            && let Ok(Some(c)) = r.chunk().await
        {
            words.extend_from_slice(&c);
        }
        let words = String::from_utf8_lossy(&words);
        return Err(Fail::new(502, format!("turn failed: HTTP {} {}", code.as_u16(), super::rooms::cut(&words, 160)).trim_end()));
    }
    let mut heard = Heard { session, ..Default::default() };
    let mut rest: Vec<u8> = Vec::new();
    let mut stream = r.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(gone)?;
        let mut lines = chunk.split(|b| *b == b'\n');
        // what comes before the first line end belongs to the line that is still open
        rest.extend_from_slice(lines.next().unwrap_or_default());
        for next in lines {
            heard.line(&rest);
            rest.clear();
            rest.extend_from_slice(next);
        }
        if rest.len() > LINE_MAX {
            return Err(Fail::new(502, format!("the purrbot on {machine} sent a line that never ends")));
        }
    }
    heard.line(&rest);
    // a sign-in page, or a proxy that let go: an answer of no event at all is not "(no answer)" of the bot
    if !heard.any {
        return Err(Fail::new(502, format!("the purrbot on {machine} sent no answer that can be read")));
    }
    heard.said()
}

// the innermost reason ("connection refused"), not the chain of wrappers around it
fn reason(e: reqwest::Error) -> String {
    let e = e.without_url();
    let mut e: &dyn std::error::Error = &e;
    while let Some(s) = e.source() {
        e = s;
    }
    e.to_string()
}

/// What came out of a peer's stream so far. A peer may be an older purrbot: its events are read as loosely as it wrote them.
#[derive(Default)]
struct Heard {
    words: String,
    whole: String,
    error: String,
    session: Option<String>,
    engine: Option<String>,
    failed: bool,
    /// at least one line was an event
    any: bool,
    /// the turn came to its end
    ended: bool,
}

impl Heard {
    fn line(&mut self, line: &[u8]) {
        let Ok(e) = serde_json::from_slice::<Value>(line) else { return };
        self.any |= e["type"].is_string();
        let text = |v: &Value| v.as_str().filter(|s| !s.is_empty()).map(String::from);
        match e["type"].as_str().unwrap_or_default() {
            "init" => {
                self.session = text(&e["sessionId"]).or(self.session.take());
                self.engine = text(&e["engine"]);
            }
            "result" => {
                self.ended = true;
                self.session = text(&e["sessionId"]).or(self.session.take());
                self.failed = e["isError"] == true || e["subtype"].as_str().is_some_and(|s| !s.is_empty() && s != "success");
            }
            "delta" => self.words.push_str(e["text"].as_str().unwrap_or_default()),
            // only the words after the last tool call
            "user" => self.words.clear(),
            "assistant" if self.words.is_empty() => {
                let blocks = e["blocks"].as_array().into_iter().flatten();
                if let Some(t) = blocks.rev().filter(|b| b["type"] == "text").find_map(|b| text(&b["text"])) {
                    self.whole = t;
                }
            }
            "error" => self.error = text(&e["message"]).unwrap_or_else(|| "the turn failed".into()),
            _ => {}
        }
    }

    fn said(self) -> Result<Said, Fail> {
        let text = if self.words.is_empty() { &self.whole } else { &self.words }.trim().to_string();
        // a peer on older code sends no isError: the fixed error lines of its engine still mark a failure
        let old = ["Not logged in", "Invalid API key", "API Error", "Credit balance is too low"].iter().any(|l| text.starts_with(l));
        if self.failed || old || (text.is_empty() && !self.error.is_empty()) {
            let why = [text, self.error].into_iter().find(|s| !s.is_empty());
            return Err(Fail::new(502, why.unwrap_or_else(|| "the turn failed".into())));
        }
        if text.is_empty() && !self.ended {
            return Err(Fail::new(502, "the turn was cut off before it said anything"));
        }
        Ok(Said { text, session: self.session, engine: self.engine })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heard(lines: &[Value]) -> Result<Said, Fail> {
        let mut h = Heard { session: Some("old".into()), ..Default::default() };
        lines.iter().for_each(|l| h.line(l.to_string().as_bytes()));
        h.line(b"not json");
        h.said()
    }

    #[test]
    fn the_words_after_the_last_tool_call() {
        let s = heard(&[
            json!({ "type": "init", "sessionId": "new", "engine": "omp" }),
            json!({ "type": "delta", "text": "Let me look." }),
            json!({ "type": "user", "blocks": [] }),
            json!({ "type": "delta", "text": " All " }),
            json!({ "type": "delta", "text": "good. " }),
            json!({ "type": "result", "subtype": "success", "isError": false }),
        ]);
        assert_eq!(s.unwrap(), Said { text: "All good.".into(), session: Some("new".into()), engine: Some("omp".into()) });
        let s = heard(&[json!({ "type": "assistant", "blocks": [{ "type": "text", "text": "whole" }, { "type": "tool_use" }] })]);
        assert_eq!(s.unwrap(), Said { text: "whole".into(), session: Some("old".into()), engine: None });
    }

    #[test]
    fn a_failed_turn_says_why() {
        let why = |l: &[Value]| heard(l).unwrap_err().message;
        assert_eq!(why(&[json!({ "type": "error", "message": "no key" })]), "no key");
        assert_eq!(why(&[json!({ "type": "init", "sessionId": "x" })]), "the turn was cut off before it said anything");
        assert_eq!(heard(&[json!({ "type": "result", "subtype": "success" })]).unwrap().text, "", "a turn may end without a word");
        assert_eq!(why(&[json!({ "type": "result", "subtype": "error_max_turns" })]), "the turn failed");
        assert_eq!(why(&[json!({ "type": "delta", "text": "too long" }), json!({ "type": "result", "isError": true })]), "too long");
        assert_eq!(why(&[json!({ "type": "delta", "text": "Not logged in · run /login" })]), "Not logged in · run /login");
    }

    #[test]
    fn a_peer_is_found_by_its_first_name() {
        let peers = ["not a url".to_string(), "https://pear.example.net:4748".into(), "http://plum:4747".into()];
        assert_eq!(peer(&peers, "Pear"), Some("https://pear.example.net:4748"));
        assert_eq!(peer(&peers, "plum"), Some("http://plum:4747"));
        assert_eq!(peer(&peers, "pea"), None);
    }
}
