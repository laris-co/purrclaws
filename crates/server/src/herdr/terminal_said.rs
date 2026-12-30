//! What was said in a terminal. thClaws and omp write their own session file there, not our transcript, and the chat page
//! shows the transcript: so when a terminal ends, the messages its engine has more than at the start are added to it.

use std::path::PathBuf;
use std::sync::Arc;

use purr_engine::{Engine, Message, Role};
use serde_json::json;

use super::terminals::{HISTORY, Order};
use crate::App;
use crate::chat::blocks;
use crate::core::debug::now_ms;
use crate::sessions::transcripts::{self, Writer};

pub struct Said {
    engine: Arc<dyn Engine>,
    session: String,
    cwd: PathBuf,
    /// how many messages the engine had when the terminal opened
    had: usize,
}

impl Said {
    /// Look at the engine's side before the program starts. `None`: a new session (its id is not known here), or a pane.
    pub async fn before(app: &App, o: &Order) -> Option<Self> {
        let (engine, session) = (o.engine.clone()?, o.session.clone()?);
        let Ok(had) = tokio::time::timeout(HISTORY, engine.history(&session)).await else {
            app.log.add(
                "term.said",
                Some(&session),
                json!({ "messages": 0, "error": format!("{} did not tell its history", engine.label()) }),
            );
            return None;
        };
        let had = had?.len();
        Some(Self { engine, session, cwd: o.cwd.clone(), had })
    }

    pub async fn write_down(self, app: &Arc<App>) {
        let Ok(Some(all)) = tokio::time::timeout(HISTORY, self.engine.history(&self.session)).await else {
            let error = format!("{} did not tell its history", self.engine.label());
            return app.log.add("term.said", Some(&self.session), json!({ "messages": 0, "error": error }));
        };
        // fewer than before: the program made its history shorter (a compact), and what is new cannot be told apart
        let new: Vec<Message> = all.into_iter().skip(self.had).collect();
        if new.is_empty() {
            return;
        }
        let (at, id, engine, n) = (app.clone(), self.session.clone(), self.engine.id(), new.len());
        let written = tokio::task::spawn_blocking(move || -> std::io::Result<()> {
            // a session with no transcript of ours is read from its engine: it has these messages already
            if transcripts::find(&at, &self.session).is_none() {
                return Ok(());
            }
            let (mut w, _) = Writer::open(&at, engine, &self.cwd, &self.session)?;
            for m in new {
                let (content, when) = (m.parts.iter().map(blocks::of_part).collect(), m.at.unwrap_or_else(now_ms));
                match m.role {
                    Role::User => w.user(content, when)?,
                    Role::Assistant => w.assistant(content, m.model.as_deref(), when)?,
                }
            }
            Ok(())
        })
        .await;
        let error = match written {
            Ok(Ok(())) => None,
            Ok(Err(e)) => Some(e.to_string()),
            Err(e) => Some(e.to_string()),
        };
        app.log.add("term.said", Some(&id), json!({ "messages": n, "error": error }));
        crate::sessions::index::touch(app, vec![id]).await;
    }
}
