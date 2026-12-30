//! One writer per session. A chat turn and a terminal on the same session would both add to its history from their own
//! memory and split the conversation. Which one writes now, and the lock file two servers on one machine share.

use serde::Serialize;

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

/// Who writes this session now. Skeleton: a chat turn, or a terminal of ours; herdr's panes are issue #9.
pub async fn of(app: &App, id: &str) -> Option<Writer> {
    let by = if app.chat.is_busy(id) {
        "chat"
    } else if app.terminals.is_running(id) {
        "terminal"
    } else {
        return None;
    };
    Some(Writer { by, pane: None, hsession: None })
}
