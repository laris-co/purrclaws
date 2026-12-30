//! One writer per session. A chat turn, a terminal and a herdr pane on the same session would each add to its history from
//! their own memory and split the conversation. Which one writes now; the lock file two servers on one machine share is
//! in [`crate::chat`].

use serde::Serialize;

use super::live;
use crate::App;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Writer {
    /// chat | terminal | herdr
    pub by: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hsession: Option<String>,
}

/// Who writes this session now.
pub async fn of(app: &App, id: &str) -> Option<Writer> {
    let ours = |by| Some(Writer { by, pane: None, hsession: None });
    if app.chat.is_busy(id) {
        return ours("chat");
    }
    if app.terminals.is_running(id) {
        return ours("terminal");
    }
    // the look at the panes may be 3 s old and still hold one that was closed a moment ago: only a fresh one says no to a turn
    let seen = match live::agent(app, id, false).await {
        Some(_) => live::agent(app, id, true).await,
        None => None,
    };
    let (hsession, pane) = match seen {
        Some(a) => (a.hsession, a.pane),
        // woken a moment ago, and its program is still on its way
        None => live::waking_in(app, id).await?,
    };
    Some(Writer { by: "herdr", pane: Some(pane), hsession: Some(hsession) })
}
