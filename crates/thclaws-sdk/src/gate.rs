//! The gate around every tool: it asks before the tool runs, and runs it off the async threads.
//!
//! thClaws has a place of its own for an approver (`ApprovalSink`), but its answer is a bare yes or no: the model would
//! read "denied by user: Bash" and never why. So the question is asked here, inside the call, and a no comes back as the
//! tool's error, with the reason. For thClaws these tools need no approval; the approver it gets says no to everything,
//! so a tool that came into the list without this gate would not run.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use purr_engine::{Answer, Approver, Ask, CancellationToken, Image, ToolKind};
use serde_json::Value;
use thclaws_core::sandbox::Sandbox;
use thclaws_core::tools::Tool;
use thclaws_core::types::ToolResultContent;
use thclaws_core::{Error, workdir};

use crate::{lock, store};

/// The calls the model made and that have not ended. thClaws does not tell a tool the id of its call, so a tool finds it
/// by its name and input.
#[derive(Default)]
pub struct Calls {
    open: Mutex<VecDeque<Call>>,
}

struct Call {
    id: String,
    name: String,
    input: Value,
    claimed: bool,
    images: Vec<Image>,
}

impl Calls {
    /// A call was announced. False: this id is open already (some models send one twice).
    pub fn start(&self, id: &str, name: &str, input: &Value) -> bool {
        let mut open = lock(&self.open);
        if open.iter().any(|c| c.id == id) {
            return false;
        }
        open.push_back(Call { id: id.into(), name: name.into(), input: input.clone(), claimed: false, images: vec![] });
        true
    }
    /// It ended: the pictures it gave. `None`: it is not open.
    pub fn end(&self, id: &str) -> Option<Vec<Image>> {
        let mut open = lock(&self.open);
        let at = open.iter().position(|c| c.id == id)?;
        open.remove(at).map(|c| c.images)
    }
    pub fn still_open(&self) -> Vec<String> {
        lock(&self.open).drain(..).map(|c| c.id).collect()
    }
    /// The tool runs now: which call is it?
    fn claim(&self, name: &str, input: &Value) -> Option<String> {
        let mut open = lock(&self.open);
        let c = open.iter_mut().find(|c| !c.claimed && c.name == name && c.input == *input)?;
        c.claimed = true;
        Some(c.id.clone())
    }
    fn images(&self, id: &str, images: Vec<Image>) {
        if let Some(c) = lock(&self.open).iter_mut().find(|c| c.id == id) {
            c.images = images;
        }
    }
}

/// Who is asked, for the tools of one agent of a turn.
pub struct Gate {
    pub approver: Arc<dyn Approver>,
    /// none for a helper: its calls are not on the turn's stream
    pub calls: Option<Arc<Calls>>,
    pub stop: CancellationToken,
    /// nothing leaves the machine
    pub fenced: bool,
}

/// Where a tool's work runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Runs {
    /// it reads and writes files as it goes: on a thread that may wait
    Blocking,
    /// it waits properly
    Async,
}

pub struct Gated {
    pub tool: Arc<dyn Tool>,
    pub kind: ToolKind,
    pub runs: Runs,
    pub gate: Arc<Gate>,
}

impl Gated {
    async fn ask(&self, id: Option<String>, input: &Value) -> Result<(), String> {
        let wants = self.tool.requires_approval(input) || self.tool.forces_approval(input);
        // PdfRead asks only when the file would go to a service that reads it: then it is a fetch
        let kind = if wants && matches!(self.kind, ToolKind::Read | ToolKind::Search) { ToolKind::Fetch } else { self.kind };
        if !wants && !kind.needs_a_person() {
            return Ok(());
        }
        if self.gate.fenced && matches!(kind, ToolKind::Fetch | ToolKind::Execute) {
            return Err(format!("{} would leave this folder, and this chat may not.", self.tool.name()));
        }
        // a write that cannot happen (outside the folder, a protected file) is no question for a person
        if kind == ToolKind::Edit
            && let Some(path) = input["path"].as_str()
        {
            Sandbox::check_write_approved(path).map_err(|e| e.to_string().trim_start_matches("tool error: ").to_string())?;
        }
        let ask = Ask { tool: self.tool.name().into(), kind, input: input.clone(), tool_use_id: id };
        let answer = tokio::select! {
            a = self.gate.approver.ask(ask) => a,
            _ = self.gate.stop.cancelled() => Answer::Deny("the turn was stopped".into()),
        };
        match answer {
            Answer::Allow | Answer::AllowAlways => Ok(()),
            Answer::Deny(why) => Err(format!("{} did not run: the answer was no. {why}", self.tool.name())),
        }
    }

    async fn work(&self, input: Value) -> thclaws_core::Result<ToolResultContent> {
        if self.runs == Runs::Async {
            return self.tool.call_multimodal(input).await;
        }
        let (tool, stop, rt) = (self.tool.clone(), self.gate.stop.clone(), tokio::runtime::Handle::current());
        // `_scoped`: the other thread works in this turn's folder too
        let work = workdir::spawn_blocking_scoped(move || {
            rt.block_on(async {
                tokio::select! {
                    r = tool.call_multimodal(input) => r,
                    _ = stop.cancelled() => Err(Error::Tool("the turn was stopped".into())),
                }
            })
        });
        work.await.unwrap_or_else(|_| Err(Error::Tool(format!("{} broke down on this input", self.tool.name()))))
    }
}

#[async_trait]
impl Tool for Gated {
    fn name(&self) -> &'static str {
        self.tool.name()
    }
    fn description(&self) -> &'static str {
        self.tool.description()
    }
    fn input_schema(&self) -> Value {
        self.tool.input_schema()
    }
    fn parallelizable(&self) -> bool {
        self.tool.parallelizable()
    }
    fn requires_env(&self) -> &'static [&'static str] {
        self.tool.requires_env()
    }
    // `requires_approval` stays false: see the top of this file
    async fn call(&self, input: Value) -> thclaws_core::Result<String> {
        Ok(self.call_multimodal(input).await?.to_text())
    }
    async fn call_multimodal(&self, input: Value) -> thclaws_core::Result<ToolResultContent> {
        let id = self.gate.calls.as_ref().and_then(|c| c.claim(self.tool.name(), &input));
        self.ask(id.clone(), &input).await.map_err(Error::Tool)?;
        let out = self.work(input).await?;
        if let (Some(calls), Some(id), ToolResultContent::Blocks(_)) = (&self.gate.calls, &id, &out) {
            calls.images(id, store::split(out.clone()).1);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_tool_finds_its_call() {
        let c = Calls::default();
        assert!(c.start("1", "Read", &json!({"path": "a"})));
        assert!(c.start("2", "Read", &json!({"path": "b"})));
        assert!(c.start("3", "Read", &json!({"path": "b"})));
        assert!(!c.start("3", "Read", &json!({"path": "b"})), "sent twice");
        assert_eq!(c.claim("Read", &json!({"path": "b"})).as_deref(), Some("2"));
        assert_eq!(c.claim("Read", &json!({"path": "b"})).as_deref(), Some("3"));
        assert_eq!(c.claim("Read", &json!({"path": "b"})), None);
        assert_eq!(c.claim("Bash", &json!({"path": "a"})), None);
        c.images("2", vec![Image { media_type: "image/png".into(), data: "x".into() }]);
        assert_eq!(c.end("2").unwrap().len(), 1);
        assert!(c.end("2").is_none());
        assert_eq!(c.still_open(), ["1", "3"]);
    }
}
