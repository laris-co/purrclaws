//! The panes herdr runs agents in, as the rest of the server reads them. Skeleton: issue #11.

use serde::Serialize;

use crate::App;

/// An agent in a herdr pane that holds a session.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveAgent {
    pub session_id: String,
    pub pane: String,
    /// the herdr session (`default` is the unnamed one)
    pub hsession: String,
    /// working | idle | done | blocked | unknown
    pub status: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
}

/// The live agents; up to 3 s old unless `fresh`. Empty when this machine has no herdr.
pub async fn agents(_app: &App, _fresh: bool) -> Vec<LiveAgent> {
    Vec::new()
}

/// Is this a pane id (`w1:p2`)?
pub fn is_pane(s: &str) -> bool {
    let ok = |s: &str, c: char| s.strip_prefix(c).is_some_and(|r| !r.is_empty() && r.bytes().all(|b| b.is_ascii_alphanumeric()));
    s.split_once(':').is_some_and(|(w, p)| ok(w, 'w') && ok(p, 'p'))
}

#[cfg(test)]
mod tests {
    #[test]
    fn pane_ids() {
        assert!(super::is_pane("w1K:p2") && !super::is_pane("w1:p2; ls") && !super::is_pane("p2") && !super::is_pane("w:p"));
    }
}
