//! Brings herdr to the front on the computer this server runs on. Here only the pane is focused; raising the window that
//! holds it belongs to the pages about herdr (issue #11).

use serde::Serialize;

use super::panes;
use crate::App;

/// The answer of POST /api/herdr/show.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Shown {
    pub hsession: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
    /// raised: a window had it; opened: a new one; failed
    pub how: &'static str,
}

/// Focus the pane (or the space) in herdr, then raise its window.
pub async fn show(app: &App, hsession: String, workspace: Option<String>, pane: Option<String>) -> Shown {
    if let Ok(herdr) = panes::client(app, &hsession) {
        let _ = match (&pane, &workspace) {
            (Some(p), _) => herdr.focus_pane(p).await,
            (None, Some(w)) => herdr.focus_workspace(w).await,
            _ => Ok(()),
        };
    }
    Shown { hsession, workspace, pane, how: "failed" }
}
