//! Which model answers in a chat, and which others could: one question and one answer, for a screen with room for one card
//! (the app for iPad and iPhone). The page puts the same together itself from the settings and each engine's models.
//!
//! What is chosen here is what the page's composer chooses: the model of this bot on this engine, for all its chats, from the
//! next message on.

use std::path::Path;

use purr_engine::Engine;
use serde::Serialize;

use super::turn::{self, Here};
use crate::App;
use crate::engines::{self, services};
use crate::http::Fail;
use crate::sessions::transcripts;
use crate::workspaces::{prefs, store};

/// One model one can choose.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Row {
    pub value: String,
    pub name: String,
    /// where it is asked: `Z.ai`, or a model service by its name
    pub service: String,
    /// tokens it takes at once
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<u32>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Choice {
    pub engine: String,
    pub engine_name: String,
    /// what answers the next message
    pub now: Option<String>,
    /// it was chosen for this bot; else it is what the bot, the session or the engine brings
    pub is_chosen: bool,
    pub rows: Vec<Row>,
}

/// The engine that answers in this chat, the folder it runs in, and what was said there.
async fn place(
    app: &App,
    cwd: &str,
    session: Option<&str>,
) -> Result<(std::sync::Arc<dyn Engine>, String, Option<std::path::PathBuf>), Fail> {
    let known = session.and_then(|s| transcripts::find(app, s));
    let (own, _) = turn::engine_of(app, known.as_ref(), session).await;
    if session.is_some() && own.is_none() {
        return Err(Fail::not_found("no such session"));
    }
    let cwd = known.as_ref().map_or(cwd.to_string(), |k| k.cwd.to_string_lossy().into_owned());
    if !Path::new(&cwd).is_absolute() {
        return Err(Fail::bad("cwd is the whole path of a folder"));
    }
    let member = || store::for_path(app, &cwd, None).and_then(|f| f.bot.engine);
    let name = own.or_else(member).or_else(|| prefs::engine_of(app, &cwd)).unwrap_or_else(|| engines::default_id(app));
    let engine = app.engines.get(&name).ok_or_else(|| Fail::conflict(format!("no engine \"{name}\" here")))?;
    Ok((engine, cwd, known.map(|k| k.file)))
}

pub async fn of(app: &App, cwd: &str, session: Option<&str>) -> Result<Choice, Fail> {
    let (engine, cwd, transcript) = place(app, cwd, session).await?;
    let e = engine.as_ref();
    let rows = engines::models(app, e.id()).await?;
    let here = Here { cwd: &cwd, asked: &cwd, bot: None, transcript };
    // the first one of the list is the engine's own default
    let now = turn::model_of(app, e, None, here, false).await?.or_else(|| rows.first().map(|m| m.value.clone()));
    let row = |m: purr_engine::Model| {
        let service = match services::whose(app, &m.value) {
            Some(s) => s.name,
            None if m.value.starts_with("zai/") => "Z.ai".into(),
            None => e.label().into(),
        };
        Row { service, name: m.display_name, context: m.context, value: m.value }
    };
    Ok(Choice {
        engine: e.id().into(),
        engine_name: e.label().into(),
        is_chosen: prefs::models_of(app, e.id(), &cwd).bot.is_some(),
        now,
        rows: rows.into_iter().map(row).collect(),
    })
}

/// Choose one of them for this bot; `None`: again what it would be by itself.
pub async fn choose(app: &App, cwd: &str, session: Option<&str>, model: Option<&str>) -> Result<Choice, Fail> {
    let (engine, folder, _) = place(app, cwd, session).await?;
    if let Some(m) = model
        && !engines::models(app, engine.id()).await?.iter().any(|x| x.value == m)
    {
        return Err(Fail::bad(format!("{} does not offer \"{}\" now", engine.label(), m.chars().take(120).collect::<String>())));
    }
    prefs::choose_model(app, engine.id(), &folder, model)?;
    of(app, cwd, session).await
}
