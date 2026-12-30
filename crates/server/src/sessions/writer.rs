//! One writer per session. A chat turn, a terminal and a herdr pane on the same session would each add to its history from
//! their own memory and split the conversation. Which one writes now; the lock file two servers on one machine share is
//! in [`crate::chat`].

use serde::Serialize;

use super::live;
use crate::App;

/// A pane: pane ids repeat between herdr's sessions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Place {
    pub hsession: String,
    pub pane: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Writer {
    /// chat | terminal | herdr
    pub by: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hsession: Option<String>,
    /// more panes with the same talk: somebody opened it a second time by hand, and both add to it
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub also: Vec<Place>,
}

impl Writer {
    pub fn ours(by: &'static str) -> Self {
        Self { by, ..Default::default() }
    }
    /// Words may go to one that is alone. With two, each knows only a part of the talk, and nobody can say which one is meant.
    pub fn alone(&self) -> Result<(), String> {
        if self.also.is_empty() {
            return Ok(());
        }
        let first = (self.hsession.as_deref().unwrap_or_default(), self.pane.as_deref().unwrap_or_default());
        let all: Vec<_> = [first]
            .into_iter()
            .chain(self.also.iter().map(|p| (p.hsession.as_str(), p.pane.as_str())))
            .map(|(h, p)| format!("herdr {h} {p}"))
            .collect();
        Err(format!("this talk is open {} times, in {}: close all but one of them first", all.len(), all.join(" and in ")))
    }
}

/// Who writes this session now.
pub async fn of(app: &App, id: &str) -> Option<Writer> {
    if app.chat.is_busy(id) {
        return Some(Writer::ours("chat"));
    }
    match beside_chat(app, id, false).await {
        // the look at the panes may be 3 s old and still hold one that was closed a moment ago: only a fresh one says no
        Some(w) if w.by == "herdr" => beside_chat(app, id, true).await,
        w => w,
    }
}

/// Who writes it that is no chat turn. For whoever holds the session already ([`crate::chat::Claim`]): `now` sees also a pane
/// that somebody opened a moment ago.
pub async fn beside_chat(app: &App, id: &str, now: bool) -> Option<Writer> {
    if app.terminals.is_running(id) {
        return Some(Writer::ours("terminal"));
    }
    in_herdr(app, id, now).await
}

/// The panes that hold it.
pub async fn in_herdr(app: &App, id: &str, now: bool) -> Option<Writer> {
    let mut all = live::agents_of(app, id, now).await.into_iter().map(|a| Place { hsession: a.hsession, pane: a.pane });
    let first = match all.next() {
        Some(p) => p,
        // woken a moment ago, and its program is still on its way
        None => live::waking_in(app, id).await.map(|(hsession, pane)| Place { hsession, pane })?,
    };
    Some(Writer { by: "herdr", pane: Some(first.pane), hsession: Some(first.hsession), also: all.collect() })
}
