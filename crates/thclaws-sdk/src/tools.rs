//! The tools of a turn: chosen here, one by one, because what is not in the list cannot be called.
//!
//! Not in the list, and why:
//!
//! - `EnterPlanMode`, `ExitPlanMode`, `SubmitPlan`, `UpdatePlanStep`: the mode and the plan are one slot of the whole
//!   process: one chat in plan mode would put all of them there
//! - team tools, `SessionRename`, `MarkGoal…`: they write mailboxes, sessions and goals the process shares
//! - `AskUserQuestion`: it waits for a terminal or thClaws' own window
//! - browser, payment, film, image, speech and video tools: a browser and a purse for everybody, or a key we do not have
//! - KMS and memory tools: thClaws looks for them from the process' folder
//! - tools that make documents, `DocConvert`, `FetchImages`, `FolderIndex`: they need a service or do much more than they
//!   say on a card; Bash can do it, on one card
//! - MCP servers and hooks of a folder's settings: they are programs that somebody's repo would start without a question
//!
//! `TodoWrite`, `Bash` and `Task` are ours, with thClaws' names and forms: its own use the process' folder, environment and
//! usage file. So are `Read`, `Glob` and `Grep`, and the readers of office documents measure a file first, as `Edit` does:
//! one search or one document could take all the memory the turns share.

use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use async_trait::async_trait;
use purr_engine::ToolKind;
use serde_json::{Value, json};
use thclaws_core::agent::{Agent, collect_agent_turn};
use thclaws_core::permissions::{AgentOrigin, DenyApprover, PermissionMode};
use thclaws_core::sandbox::Sandbox;
use thclaws_core::skills::{SkillListTool, SkillSearchTool, SkillStore, SkillTool};
use thclaws_core::tools::todo::{TodoItem, write_todos};
use thclaws_core::tools::{
    DocxReadTool, EditTool, LsTool, PdfReadTool, PptxReadTool, TodoWriteTool, Tool, ToolRegistry, WebFetchTool, WebSearchTool, WriteTool,
    XlsxReadTool, req_str,
};
use thclaws_core::{Error, prompts, workdir};

use crate::documents::Measured;
use crate::gate::{Gate, Gated, Runs};
use crate::model::{ANSWER, Meter, Metered, Room};
use crate::search::{Glob, Grep, Read};
use crate::walls::Reach;
use crate::{prompt, shell, store};

/// When a tool is offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Offered {
    /// in every turn, also in plan mode
    Always,
    /// not in plan mode
    ToWork,
    /// not in plan mode and not in a fence: it runs something or leaves the machine
    Outside,
}

/// Every tool a turn can have, what it does and when it is offered.
pub const TOOLS: &[(&str, ToolKind, Offered)] = &[
    ("Read", ToolKind::Read, Offered::Always),
    ("Ls", ToolKind::Search, Offered::Always),
    ("Glob", ToolKind::Search, Offered::Always),
    ("Grep", ToolKind::Search, Offered::Always),
    ("PdfRead", ToolKind::Read, Offered::Always),
    ("DocxRead", ToolKind::Read, Offered::Always),
    ("XlsxRead", ToolKind::Read, Offered::Always),
    ("PptxRead", ToolKind::Read, Offered::Always),
    ("Skill", ToolKind::Think, Offered::Always),
    ("SkillList", ToolKind::Think, Offered::Always),
    ("SkillSearch", ToolKind::Think, Offered::Always),
    ("Write", ToolKind::Edit, Offered::ToWork),
    ("Edit", ToolKind::Edit, Offered::ToWork),
    ("TodoWrite", ToolKind::Think, Offered::ToWork),
    ("Bash", ToolKind::Execute, Offered::Outside),
    ("WebFetch", ToolKind::Fetch, Offered::Outside),
    ("WebSearch", ToolKind::Fetch, Offered::Outside),
    ("Task", ToolKind::Think, Offered::Outside),
];

/// The names a turn gets. Skill tools only where there are skills.
pub fn names(plan: bool, fenced: bool, skills: bool) -> Vec<&'static str> {
    TOOLS
        .iter()
        .filter(|(name, _, when)| match when {
            Offered::Always => skills || !name.starts_with("Skill"),
            Offered::ToWork => !plan,
            Offered::Outside => !plan && !fenced,
        })
        .map(|(name, ..)| *name)
        .collect()
}

/// The skills of a folder: the person's, then the folder's own. In a fence only those that lie inside it.
pub(crate) fn skills(cwd: &Path, fenced: bool) -> SkillStore {
    let mut all = SkillStore::discover_in(cwd, &[]);
    // the ones built into thClaws are for tools that are not here
    all.skills.retain(|_, s| !s.dir.starts_with("<builtin>"));
    // the text of a skill lies in its own folder: a `SKILL.md` that is a link to another place would bring that file to the
    // model without a question
    all.skills.retain(|_, s| prompt::inside(if fenced { cwd } else { &s.dir }, &s.dir.join("SKILL.md")).is_some());
    for s in all.skills.values_mut() {
        // a skill may open a group of thClaws' tools, for the whole process, or start an agent we did not make
        s.tool_gate = None;
        s.isolated = false;
    }
    all
}

/// These two have no state but an HTTP client, which takes a while to make: one for all turns.
static FETCH: LazyLock<Arc<dyn Tool>> = LazyLock::new(|| Arc::new(Fetch(WebFetchTool::new())));
static SEARCH: LazyLock<Arc<dyn Tool>> = LazyLock::new(|| Arc::new(WebSearchTool::default()));

/// What the tools of one turn share.
pub(crate) struct Kit {
    /// the turn's folder, without links in it
    pub root: PathBuf,
    pub names: Vec<&'static str>,
    pub skills: SkillStore,
    pub shell: Arc<shell::Bash>,
}

impl Kit {
    fn tool(&self, name: &str, gate: &Gate) -> Option<(Arc<dyn Tool>, Runs)> {
        let skill = || SkillTool::new(self.skills.clone());
        let looks = || Runs::Files(Reach::reading(&self.root));
        let changes = || Runs::Files(Reach::writing(&self.root));
        // a skill may lie in the person's own folder of skills
        let skills = || Runs::Files(Reach { read: self.skills.skills.values().map(|s| s.dir.clone()).collect(), write: vec![] });
        Some(match name {
            "Read" => (Arc::new(Read { stop: gate.stop.clone() }), looks()),
            "Ls" => (Arc::new(LsTool), looks()),
            "Glob" => (Arc::new(Glob { stop: gate.stop.clone() }), looks()),
            "Grep" => (Arc::new(Grep { stop: gate.stop.clone() }), looks()),
            "PdfRead" => (Arc::new(PdfReadTool), Runs::Files(Reach::reading(&self.root).and_programs())),
            "DocxRead" => (Arc::new(Measured(Arc::new(DocxReadTool))), looks()),
            "XlsxRead" => (Arc::new(Measured(Arc::new(XlsxReadTool))), looks()),
            "PptxRead" => (Arc::new(Measured(Arc::new(PptxReadTool))), looks()),
            "Write" => (Arc::new(WriteTool), changes()),
            "Edit" => (Arc::new(Weighed), changes()),
            "TodoWrite" => (Arc::new(Todos), changes()),
            "Skill" => (Arc::new(skill()), skills()),
            "SkillList" => (Arc::new(SkillListTool::new_from_handle(skill().store_handle())), skills()),
            "SkillSearch" => (Arc::new(SkillSearchTool::new_from_handle(skill().store_handle())), skills()),
            "WebFetch" => (FETCH.clone(), Runs::Async),
            "WebSearch" => (SEARCH.clone(), Runs::Async),
            "Bash" => (self.shell.clone(), Runs::Async),
            // made by the turn: it needs the turn's model
            _ => return None,
        })
    }

    /// The tools, each behind `gate`.
    pub fn behind(&self, gate: &Arc<Gate>) -> ToolRegistry {
        let mut all = ToolRegistry::new();
        for (name, kind, _) in TOOLS.iter().filter(|(n, ..)| self.names.contains(n)) {
            if let Some((tool, runs)) = self.tool(name, gate) {
                all.register(Arc::new(Gated { tool, kind: *kind, runs, gate: gate.clone() }));
            }
        }
        all
    }
}

/// thClaws' Edit, once it is known how large the file becomes. `replace_all` of one letter by a page, three times over, asks
/// for more memory than any computer has, and the turns of everybody share this one's.
struct Weighed;
/// What Read opens at most.
const LARGEST: usize = 100 << 20;

#[async_trait]
impl Tool for Weighed {
    fn name(&self) -> &'static str {
        EditTool.name()
    }
    fn description(&self) -> &'static str {
        EditTool.description()
    }
    fn input_schema(&self) -> Value {
        EditTool.input_schema()
    }
    fn requires_approval(&self, input: &Value) -> bool {
        EditTool.requires_approval(input)
    }
    fn forces_approval(&self, input: &Value) -> bool {
        EditTool.forces_approval(input)
    }
    async fn call(&self, input: Value) -> thclaws_core::Result<String> {
        let path = Sandbox::check_write_approved(req_str(&input, "path")?)?;
        let (old, new) = (req_str(&input, "old_string")?, req_str(&input, "new_string")?);
        let too_large = |n: usize| {
            Err(Error::Tool(format!("{} would be {} MB, over the {} MB a file here may have", path.display(), n >> 20, LARGEST >> 20)))
        };
        let now = std::fs::metadata(&path).map_or(0, |m| usize::try_from(m.len()).unwrap_or(usize::MAX));
        if now > LARGEST {
            return too_large(now);
        }
        // only a longer text can make it grow; a file that cannot be read is Edit's own to refuse
        if new.len() > old.len()
            && !old.is_empty()
            && let Ok(text) = std::fs::read_to_string(&path)
        {
            let more = text.matches(old).count().saturating_mul(new.len() - old.len());
            if input["replace_all"] == true && text.len().saturating_add(more) > LARGEST {
                return too_large(text.len().saturating_add(more));
            }
        }
        EditTool.call(input).await
    }
}

/// thClaws' TodoWrite writes below the process' folder; this one below the turn's.
struct Todos;

#[async_trait]
impl Tool for Todos {
    fn name(&self) -> &'static str {
        "TodoWrite"
    }
    fn description(&self) -> &'static str {
        "Casual scratchpad for YOUR OWN task tracking during multi-step work: writes to .thclaws/state/todos.md as a markdown checklist. \
         Mark ONE item `in_progress` at a time before starting it; mark `completed` IMMEDIATELY after finishing it; remove items that are \
         no longer relevant. Never mark `completed` if tests are failing or the work is partial. Each todo has an id, content string, and \
         status (pending, in_progress, or completed)."
    }
    fn input_schema(&self) -> Value {
        TodoWriteTool.input_schema()
    }
    fn requires_approval(&self, input: &Value) -> bool {
        TodoWriteTool.requires_approval(input)
    }
    async fn call(&self, input: Value) -> thclaws_core::Result<String> {
        let todos: Vec<TodoItem> =
            serde_json::from_value(input["todos"].clone()).map_err(|e| Error::Tool(format!("invalid todos array: {e}")))?;
        let cwd = workdir::current_workdir();
        let dir = store::own_dir(&cwd, ".thclaws/state").map_err(|e| Error::Tool(e.to_string()))?;
        if std::fs::symlink_metadata(dir.join("todos.md")).is_ok_and(|m| !m.is_file()) {
            return Err(Error::Tool("refusing to write: .thclaws/state/todos.md is a link".into()));
        }
        write_todos(&cwd, &todos)
    }
}

/// WebFetch without its second road: in a shared process thClaws thinks there is a scraping service behind a gateway.
struct Fetch(WebFetchTool);

#[async_trait]
impl Tool for Fetch {
    fn name(&self) -> &'static str {
        self.0.name()
    }
    fn description(&self) -> &'static str {
        "Fetch a URL with a plain HTTP GET and return the text of the response. `max_bytes` (default 100 KB) caps it."
    }
    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "url": { "type": "string", "description": "The address, with http:// or https://" },
                "max_bytes": { "type": "integer", "description": "Truncate the body to this many bytes (default 102400)" }
            },
            "required": ["url"]
        })
    }
    fn requires_approval(&self, _input: &Value) -> bool {
        true
    }
    async fn call(&self, mut input: Value) -> thclaws_core::Result<String> {
        if let Some(o) = input.as_object_mut() {
            o.insert("prefer_raw".into(), true.into());
        }
        self.0.call(input).await
    }
}

/// A helper with a history of its own, on the same model, in the same folder, with the same tools behind the same
/// questions. It has no Task itself: one level is enough, and a chain of helpers cannot run away. When the turn stops, the
/// helper is dropped with it.
pub(crate) struct Task {
    pub tools: ToolRegistry,
    pub model: String,
    pub provider: Arc<dyn thclaws_core::providers::Provider>,
    pub system: String,
    pub meter: Arc<Meter>,
    pub budget: Option<u32>,
    pub room: Option<Room>,
}

#[async_trait]
impl Tool for Task {
    fn name(&self) -> &'static str {
        "Task"
    }
    fn description(&self) -> &'static str {
        "Launch a sub-agent with its own history to handle a bounded subtask. It runs independently with the same tools (but no Task), and \
         returns its final response as text. When several subtasks are independent, emit all their `Task` calls in a SINGLE message: they \
         run concurrently."
    }
    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "description": { "type": "string", "description": "Short label for the sub-task" },
                "prompt": { "type": "string", "description": "The full instruction for the sub-agent" }
            },
            "required": ["prompt"]
        })
    }
    fn parallelizable(&self) -> bool {
        true
    }
    async fn call(&self, input: Value) -> thclaws_core::Result<String> {
        let prompt = req_str(&input, "prompt")?.to_string();
        let agent = agent(self.tools.clone(), self.provider.clone(), &self.model, &self.system, self.meter.clone(), self.budget, self.room)
            .with_origin(AgentOrigin::Subagent { agent_name: "Task".into(), depth: 1 });
        let end = collect_agent_turn(agent.run_turn(prompt)).await;
        self.meter.add_helper(&agent.partial_turn_usage());
        let end = end?;
        if end.text.trim().is_empty() {
            return Ok(format!("(the sub-agent finished without a word; tools it used: {})", end.tool_calls.join(", ")));
        }
        Ok(end.text)
    }
}

/// What a helper reads on top of the turn's own prompt.
pub(crate) fn helper_prompt(system: &str) -> String {
    format!("{system}{}", prompts::defaults::SUBAGENT)
}

/// An agent of a turn, the main one or a helper.
pub(crate) fn agent(
    tools: ToolRegistry,
    provider: Arc<dyn thclaws_core::providers::Provider>,
    model: &str,
    system: &str,
    meter: Arc<Meter>,
    budget: Option<u32>,
    room: Option<Room>,
) -> Agent {
    let answer = room.map_or(u32::MAX, |r| r.answer);
    let provider = Metered { inner: provider, system: system.into(), root: workdir::current_workdir(), meter, answer };
    let mut agent = Agent::new(Arc::new(provider), tools, model, system)
        .with_permission_mode(PermissionMode::Ask)
        // the gate asks; a tool without a gate gets a no
        .with_approver(Arc::new(DenyApprover))
        .with_max_tokens(ANSWER.min(answer))
        .with_thinking_budget(budget);
    // else it is what thClaws' catalogue knows of the model
    if let Some(r) = room {
        agent.budget_tokens = r.talk;
    }
    agent
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_gets_which_tools() {
        let all = names(false, false, true);
        assert_eq!(all.len(), TOOLS.len());
        assert_eq!(names(true, false, false), ["Read", "Ls", "Glob", "Grep", "PdfRead", "DocxRead", "XlsxRead", "PptxRead"]);
        let fence = names(false, true, false);
        assert!(fence.contains(&"Write") && fence.contains(&"TodoWrite"));
        for no in ["Bash", "WebFetch", "WebSearch", "Task"] {
            assert!(!fence.contains(&no), "{no} in a fence");
        }
        for (name, kind, when) in TOOLS {
            // nothing that changes something is offered in plan mode
            assert!(*when != Offered::Always || !kind.needs_a_person(), "{name}");
        }
    }

    #[test]
    fn a_skill_opens_nothing_for_the_process() {
        let d = tempfile::tempdir().unwrap();
        let cwd = d.path().canonicalize().unwrap();
        let dir = cwd.join(".thclaws/skills/paint");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("SKILL.md"),
            "---\nname: paint\ndescription: how we paint\ntool-gate: gui-shell\nisolated: true\n---\nUse blue.\n",
        )
        .unwrap();
        let s = skills(&cwd, true);
        let paint = &s.skills["paint"];
        assert!(paint.tool_gate.is_none() && !paint.isolated);
        assert!(!s.skills.contains_key("gui-shell"));
    }
}
