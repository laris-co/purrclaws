//! What a team bot remembers of its talks with everyone: one line per turn in `memory/<workspace>--<bot>.jsonl` of the data
//! folder (who, when, which session, and a gist of the bot's OWN answer, never the person's words). Here: reading and
//! clearing it, for admins (GET / DELETE /api/bot-memory). Writing it and what a turn is told of it is issue #7.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::App;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub at: u64,
    pub login: String,
    pub name: String,
    pub role: String,
    pub session: String,
    pub gist: String,
}

fn safe(s: &str) -> bool {
    (1..=80).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
}
fn file(app: &App, ws: &str, bot: &str) -> Option<PathBuf> {
    (safe(ws) && safe(bot)).then(|| app.settings.data("memory").join(format!("{ws}--{bot}.jsonl")))
}

// a line is some 300 bytes and nobody asks for more than 2,000 of them: a file that grew for years is read from its end
const TAIL: u64 = 2_000_000;
fn tail(f: &Path) -> std::io::Result<Vec<u8>> {
    let mut f = std::fs::File::open(f)?;
    let from = f.metadata()?.len().saturating_sub(TAIL);
    f.seek(SeekFrom::Start(from))?;
    let mut out = Vec::new();
    f.take(TAIL).read_to_end(&mut out)?;
    Ok(out) // the line it was cut in does not parse, so it is left out
}

/// The newest lines, oldest of them first.
pub fn read(app: &App, ws: &str, bot: &str, limit: usize) -> Vec<Line> {
    let text = file(app, ws, bot).and_then(|f| tail(&f).ok()).unwrap_or_default();
    let all: Vec<Line> = text.split(|b| *b == b'\n').filter_map(|l| serde_json::from_slice(l).ok()).collect();
    all[all.len().saturating_sub(limit)..].to_vec()
}

pub fn clear(app: &App, ws: &str, bot: &str) -> std::io::Result<()> {
    match file(app, ws, bot).map(std::fs::remove_file) {
        Some(Err(e)) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}
