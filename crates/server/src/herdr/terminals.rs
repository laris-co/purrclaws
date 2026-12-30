//! The page's Terminal view: a program in a pseudo-terminal, over a WebSocket. Skeleton: issue #11.

use serde_json::{Value, json};

#[derive(Default)]
pub struct Terminals {}

impl Terminals {
    /// Does a terminal of ours run this session?
    pub fn is_running(&self, _session: &str) -> bool {
        false
    }
    /// Type a line into the terminal that runs this session. False: there is none.
    pub fn type_line(&self, _session: &str, _text: &str) -> bool {
        false
    }
    /// `terminals` in GET /api/info: a list, one row per terminal. The page looks through it when a session opens.
    pub fn view(&self) -> Value {
        json!([])
    }
}
