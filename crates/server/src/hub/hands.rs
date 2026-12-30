//! What the hub reaches the sessions with.

use std::sync::Arc;

use async_trait::async_trait;

use super::{cut, on_one_line};
use crate::App;
use crate::chat::turn::{self, TurnRequest};
use crate::http::{Fail, Who};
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
    async fn last_words(&self, id: &str, cwd: &str) -> Option<String>;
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
        todo!()
    }
    async fn folder(&self, _id: &str) -> Option<String> {
        todo!()
    }
    async fn last_words(&self, _id: &str, _cwd: &str) -> Option<String> {
        todo!()
    }
    async fn writer(&self, id: &str) -> Option<Writer> {
        writer::of(&self.0, id).await
    }
    async fn type_into(&self, _id: &str, _text: &str) -> Result<(), String> {
        todo!()
    }
    async fn type_into_pane(&self, _hsession: Option<&str>, _pane: &str, _text: &str) -> Result<(), String> {
        todo!()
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
