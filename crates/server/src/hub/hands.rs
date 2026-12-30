//! What the hub reaches the sessions with.

use std::sync::Arc;

use async_trait::async_trait;
use purr_engine::{Message, Part, Role};
use serde_json::{Value, json};

use super::{cut, on_one_line};
use crate::App;
use crate::chat::turn::{self, TurnRequest};
use crate::herdr::panes;
use crate::http::{Fail, Who};
use crate::sessions::{index, transcripts};
use crate::sessions::writer::{self, Writer};
use crate::workspaces::prefs;
use crate::workspaces::store;

/// A session as the hub needs it.
#[derive(Debug, Clone, Default)]
pub struct Row {
    pub id: String,
    /// its own title, else what the list says about it, else its first prompt
    pub words: String,
    /// ms since epoch: last written
    pub at: u64,
    pub cwd: Option<String>,
    pub tag: Option<String>,
}

impl Row {
    pub(super) fn title(&self) -> String {
        let t = if self.words.is_empty() { cut(&self.id, 8).into() } else { on_one_line(&self.words) };
        cut(&t, 80).into()
    }
}

#[async_trait]
pub trait Hands: Send + Sync {
    /// every session of this server
    async fn sessions(&self) -> Vec<Row>;
    /// the folder of a session; `None`: there is no such session (any more)
    async fn folder(&self, id: &str) -> Option<String>;
    /// the last words its agent said
    async fn last_words(&self, id: &str) -> Option<String>;
    /// who writes it now
    async fn writer(&self, id: &str) -> Option<Writer>;
    /// type a line into the terminal or the pane that holds it; the error says why it could not
    async fn type_into(&self, id: &str, text: &str) -> Result<(), String>;
    /// type a line into any herdr pane
    async fn type_into_pane(&self, hsession: Option<&str>, pane: &str, text: &str) -> Result<(), String>;
    /// one turn, to its end: the words it ended with. No id: a new session starts. `bot`: whose session it is (its team, its
    /// id); not said: the folder tells
    async fn turn(&self, id: &str, cwd: &str, prompt: String, bot: Option<(&str, &str)>) -> Result<String, Fail>;
}

/// The server's own.
pub(super) struct Real(pub Arc<App>);

#[async_trait]
impl Hands for Real {
    async fn sessions(&self) -> Vec<Row> {
        let list = index::list(&self.0, false).await;
        let row = |r: &Arc<index::Row>| Row {
            id: r.session_id.clone(),
            words: r.title().into(),
            at: r.last_modified,
            cwd: Some(r.cwd.clone()).filter(|c| !c.is_empty()),
            tag: r.tag.clone(),
        };
        list.rows.iter().map(row).collect()
    }
    async fn folder(&self, id: &str) -> Option<String> {
        Some(index::get(&self.0, id).await?.cwd.clone())
    }
    async fn last_words(&self, id: &str) -> Option<String> {
        let (app, sid) = (self.0.clone(), id.to_string());
        let ours = tokio::task::spawn_blocking(move || {
            // the end is enough, whatever the size: 200 lines are many turns
            let lines = transcripts::last_lines(&transcripts::find(&app, &sid)?.file, 200);
            let words = lines.iter().rev().filter_map(|l| {
                let l: transcripts::Line = serde_json::from_slice(l).ok()?;
                (l.kind == "assistant").then(|| words_of(&l.message?.content))
            });
            Some(words.into_iter().find(|w| !w.trim().is_empty()))
        });
        if let Some(found) = ours.await.ok()? {
            return found;
        }
        // a talk started in a terminal: its engine keeps it
        for e in self.0.engines.list() {
            if let Some(all) = e.history(id).await {
                let said = |m: &Message| {
                    let text = |p: &Part| if let Part::Text(t) = p { Some(t.as_str()) } else { None };
                    m.parts.iter().filter_map(text).collect::<Vec<_>>().join(" ")
                };
                return all.iter().rev().filter(|m| m.role == Role::Assistant).map(said).find(|w| !w.trim().is_empty());
            }
        }
        None
    }
    async fn writer(&self, id: &str) -> Option<Writer> {
        writer::of(&self.0, id).await
    }
    async fn type_into(&self, id: &str, text: &str) -> Result<(), String> {
        let w = self.writer(id).await.ok_or("not live")?;
        match (w.by, &w.pane) {
            ("terminal", _) => {
                self.0.log.add("term.type", Some(id), json!({ "text": cut(text, 500) }));
                self.0.terminals.type_line(id, text).then_some(()).ok_or_else(|| "its terminal has ended".into())
            }
            ("herdr", Some(pane)) => self.type_into_pane(w.hsession.as_deref(), pane, text).await,
            _ => Err("a chat turn is running".into()),
        }
    }
    async fn type_into_pane(&self, hsession: Option<&str>, pane: &str, text: &str) -> Result<(), String> {
        let app = &self.0;
        let at = hsession.unwrap_or(herdr_sdk::DEFAULT);
        // herdr refuses a message for a pane it calls blocked, but it does not see every question: there the message would
        // become the answer
        if panes::pane_status(app, at, pane).await.map_err(|f| f.message)? == "blocked" {
            return Err("it waits at a question in its pane: answer that first".into());
        }
        let herdr = panes::client(app, at).map_err(|f| f.message)?;
        let done = match herdr.prompt(pane, text).await {
            // herdr does not know thClaws. Only where one of our agents sits is it typed in: a shell would run it
            Err(herdr_sdk::Error::NotFound { .. }) if panes::agents(app, false).await.iter().any(|a| a.pane == pane && a.hsession == at) => {
                let text = text.replace("\r\n", "\n").replace('\x1b', "");
                // as pasted text, so its line ends do not send it in pieces
                let text = if text.contains('\n') { format!("\x1b[200~{text}\x1b[201~") } else { text };
                herdr.run(pane, &text).await
            }
            other => other.map(drop),
        };
        app.log.add("herdr.prompt", None, json!({ "pane": pane, "hsession": hsession, "text": cut(text, 500), "ok": done.is_ok() }));
        done.map_err(|e| e.to_string())
    }
    async fn turn(&self, id: &str, cwd: &str, prompt: String, bot: Option<(&str, &str)>) -> Result<String, Fail> {
        let app = &self.0;
        let bot = bot.map(|(w, b)| (w.to_string(), b.to_string()));
        let (workspace, bot) = bot.or_else(|| store::for_path(app, cwd, None).map(|f| (f.workspace, f.bot.id))).unzip();
        let order = TurnRequest {
            prompt: Some(prompt),
            cwd: Some(cwd.into()),
            session_id: (!id.is_empty()).then(|| id.into()),
            // what the person picked for the folder in its composer
            permission_mode: Some(prefs::permission_of(app, cwd)),
            auth: prefs::read(app).auth.get(cwd).cloned(),
            workspace,
            bot,
            ..Default::default()
        };
        Ok(turn::ask(app, order, &Who::local()).await?.text)
    }
}

// the words of a message as a transcript holds it
fn words_of(content: &Value) -> String {
    let text = |b: &Value| if b["type"] == "text" { b["text"].as_str().map(String::from) } else { None };
    match content {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().filter_map(text).collect::<Vec<_>>().join(" "),
        _ => String::new(),
    }
}
