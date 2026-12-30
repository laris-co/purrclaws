//! What herdr answers, as far as we read it. Every field has a default, so an older herdr that leaves one out, or a newer
//! one that adds some, still reads.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

/// What an agent is doing, in herdr's words.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Idle,
    Working,
    /// it waits for a person: a permission, a question
    Blocked,
    /// it finished, and nobody has looked at it since
    Done,
    /// herdr cannot tell, or a word this crate does not know
    #[default]
    #[serde(other)]
    Unknown,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Working => "working",
            Self::Blocked => "blocked",
            Self::Done => "done",
            Self::Unknown => "unknown",
        }
    }
}
impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(self.as_str())
    }
}

/// Which herdr answers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Hello {
    pub version: String,
    pub protocol: u32,
}

/// The session an agent told herdr about (herdr's integration for that agent does that).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentSession {
    pub source: String,
    pub agent: String,
    /// `id`, or `path`: the session's file (pi, omp)
    pub kind: String,
    pub value: String,
}

impl AgentSession {
    /// The session's id. omp and pi name their file: `<time>_<id>.jsonl`.
    pub fn id(&self) -> Option<&str> {
        let id = match self.kind.as_str() {
            "path" => {
                let file = self.value.rsplit(['/', '\\']).next()?;
                let stem = file.strip_suffix(".jsonl").unwrap_or(file);
                stem.rsplit_once('_').map_or(stem, |(_, id)| id)
            }
            _ => &self.value,
        };
        (!id.is_empty()).then_some(id)
    }
}

/// A coding agent herdr knows, in the pane it runs in.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Agent {
    pub pane_id: String,
    pub tab_id: String,
    pub workspace_id: String,
    /// stays the same while the pane lives, also when it moves
    pub terminal_id: String,
    /// which program: `claude`, `codex`, `omp`, ...
    pub agent: Option<String>,
    /// the name a person or a script gave it
    pub name: Option<String>,
    #[serde(rename = "agent_status")]
    pub status: Status,
    #[serde(rename = "agent_session")]
    pub session: Option<AgentSession>,
    /// the pane's folder
    pub cwd: Option<String>,
    /// the folder of the program that runs in it now
    pub foreground_cwd: Option<String>,
    pub focused: bool,
    pub terminal_title: Option<String>,
    /// the title without its spinner
    pub terminal_title_stripped: Option<String>,
    /// its state comes from the agent itself, not from reading its screen
    pub screen_detection_skipped: bool,
}

impl Agent {
    pub fn title(&self) -> &str {
        self.terminal_title_stripped.as_deref().or(self.terminal_title.as_deref()).unwrap_or_default()
    }
    pub fn session_id(&self) -> Option<&str> {
        self.session.as_ref()?.id()
    }
}

/// One terminal in a tab.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pane {
    pub pane_id: String,
    pub tab_id: String,
    pub workspace_id: String,
    pub terminal_id: String,
    /// the name a person gave it
    pub label: Option<String>,
    pub agent: Option<String>,
    #[serde(rename = "agent_status")]
    pub status: Status,
    #[serde(rename = "agent_session")]
    pub session: Option<AgentSession>,
    pub cwd: Option<String>,
    pub foreground_cwd: Option<String>,
    pub focused: bool,
    pub terminal_title: Option<String>,
    pub terminal_title_stripped: Option<String>,
    pub scroll: Option<Scroll>,
}

impl Pane {
    /// Is the pane, or the program that runs in it, in this folder?
    pub fn is_in(&self, folder: &str) -> bool {
        self.cwd.as_deref() == Some(folder) || self.foreground_cwd.as_deref() == Some(folder)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Scroll {
    /// lines scrolled up from the end
    pub offset_from_bottom: u32,
    pub max_offset_from_bottom: u32,
    /// lines the pane shows
    pub viewport_rows: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tab {
    pub tab_id: String,
    pub workspace_id: String,
    pub number: u32,
    pub label: String,
    pub focused: bool,
    pub pane_count: u32,
    #[serde(rename = "agent_status")]
    pub status: Status,
}

/// A space: a folder's tabs and panes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Workspace {
    pub workspace_id: String,
    pub number: u32,
    pub label: String,
    pub focused: bool,
    pub pane_count: u32,
    pub tab_count: u32,
    pub active_tab_id: String,
    /// of all its agents together
    #[serde(rename = "agent_status")]
    pub status: Status,
    /// set when the space was opened on a git checkout
    pub worktree: Option<Checkout>,
}

/// The git checkout a space stands for.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Checkout {
    pub checkout_path: String,
    pub repo_name: String,
    pub repo_root: String,
    pub is_linked_worktree: bool,
}

/// A new space, or a new tab in one: what was made, and its first pane.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Made {
    /// not set for a new tab
    pub workspace: Option<Workspace>,
    pub tab: Tab,
    #[serde(rename = "root_pane")]
    pub pane: Pane,
}

/// What a pane shows, or showed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Screen {
    pub pane_id: String,
    pub workspace_id: String,
    pub tab_id: String,
    pub text: String,
    /// there is more above
    pub truncated: bool,
}

/// The programs in a pane's foreground.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Running {
    pub pane_id: String,
    pub shell_pid: Option<u32>,
    #[serde(rename = "foreground_processes")]
    pub programs: Vec<Program>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Program {
    pub pid: u32,
    pub name: String,
    pub argv: Option<Vec<String>>,
    pub cwd: Option<String>,
}

/// In character cells.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// How a tab's panes lie in it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Layout {
    pub workspace_id: String,
    pub tab_id: String,
    pub zoomed: bool,
    pub area: Rect,
    pub focused_pane_id: String,
    pub panes: Vec<Place>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Place {
    pub pane_id: String,
    pub focused: bool,
    pub rect: Rect,
}

/// Everything in a session, at one moment.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Snapshot {
    pub version: String,
    pub protocol: u32,
    pub focused_workspace_id: Option<String>,
    pub focused_tab_id: Option<String>,
    pub focused_pane_id: Option<String>,
    pub workspaces: Vec<Workspace>,
    pub tabs: Vec<Tab>,
    pub panes: Vec<Pane>,
    pub layouts: Vec<Layout>,
    pub agents: Vec<Agent>,
}

impl Snapshot {
    /// The size and place of every pane, by its id.
    pub fn rects(&self) -> BTreeMap<&str, Rect> {
        self.layouts.iter().flat_map(|l| &l.panes).map(|p| (p.pane_id.as_str(), p.rect)).collect()
    }
}
