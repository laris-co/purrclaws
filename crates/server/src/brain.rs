//! A folder's brain: what its notes and past talks say about a new message, found before the turn. Skeleton: issue #12.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::App;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Hit {
    #[serde(rename = "where")]
    pub place: String,
    pub score: f64,
    pub text: String,
}

/// Is recall switched on for this folder?
pub fn is_on(_app: &App, _cwd: &Path) -> bool {
    false
}

/// The notes nearest to this message, best first.
pub async fn search(_app: &App, _cwd: &Path, _text: &str, _limit: usize) -> anyhow::Result<Vec<Hit>> {
    Ok(Vec::new())
}
