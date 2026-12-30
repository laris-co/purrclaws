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
use thclaws_core::agent::TOOL_RESULT_CONTEXT_LIMIT;
use thclaws_core::sandbox::Sandbox;
use thclaws_core::tools::Tool;
use thclaws_core::types::ToolResultContent;
use thclaws_core::{Error, workdir};
use tokio::sync::Notify;

use crate::walls::{self, Reach};
use crate::{lock, store};

/// The calls the model made and that have not ended. thClaws does not tell a tool the id of its call, so a tool finds it
/// by its name and input.
#[derive(Default)]
pub struct Calls {
    open: Mutex<VecDeque<Call>>,
    /// rings when a tool begins its work: the model's message that called it is over
    pub begun: Notify,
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
        self.begun.notify_one();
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

/// A tool's answer is kept up to this; what is over 50 KB of it goes into a file, for the model to read on.
const MOST: usize = 4 << 20;

/// The first `most` bytes of a text, and a word about the others.
pub fn cut(text: &mut String, most: usize, rest: &str) {
    let all = text.len();
    if all > most {
        text.truncate(crate::floor(text, most));
        // give the memory back: the text lives on in the turn
        text.shrink_to_fit();
        text.push_str(&format!("\n... [{} of {all} bytes: {rest}]", text.len()));
    }
}

/// Where a tool's work runs.
#[derive(Debug, Clone)]
pub enum Runs {
    /// it reads and writes files as it goes: on a thread of its own that can open these and nothing else
    Files(Reach),
    /// it opens no file here, and waits properly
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
        // thClaws' PdfRead sends the file to a service on the internet when this computer has no poppler, and for `ocr:
        // tesseract`. Somebody's document does not leave this server because a turn may skip questions: never done here.
        if wants && matches!(self.kind, ToolKind::Read | ToolKind::Search) {
            return Err(format!(
                "{} did not run: it would send the file to a service on the internet to read it, and this server does not do that. \
                 With poppler on the server a PDF is read here (apt-get install poppler-utils), without `ocr: tesseract`.",
                self.tool.name()
            ));
        }
        let kind = self.kind;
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
        let Runs::Files(reach) = &self.runs else { return self.tool.call_multimodal(input).await };
        let (tool, stop) = (self.tool.clone(), self.gate.stop.clone());
        // the other thread works in this turn's folder too
        let work = workdir::scope_workdir(workdir::current_workdir(), async move {
            tokio::select! {
                r = tool.call_multimodal(input) => r,
                _ = stop.cancelled() => Err(Error::Tool("the turn was stopped".into())),
            }
        });
        tokio::select! {
            r = walls::call(reach.clone(), work) => r.unwrap_or_else(|e| Err(Error::Tool(format!("{}: {e}", self.tool.name())))),
            // a file that never ends does not look at the token: its thread is left alone, and the turn is not
            _ = self.gate.stop.cancelled() => Err(Error::Tool("the turn was stopped".into())),
        }
    }
}

/// A long answer for the model: its beginning, and the rest in a file it can read. thClaws does the same with what is over
/// its limit, but on its way it follows a link that a command of the turn may have put there.
async fn short(text: String) -> String {
    if text.len() <= TOOL_RESULT_CONTEXT_LIMIT {
        return text;
    }
    let cwd = workdir::current_workdir();
    let saved = tokio::task::spawn_blocking(move || {
        let kept = store::keep_output(&cwd, &text);
        (text, kept)
    });
    let (mut text, footer) = match saved.await {
        Ok((text, Ok(at))) => {
            let of = text.len();
            (
                text,
                format!(
                    "of {of} bytes are shown. Do NOT conclude that something is absent because it is not in this part: read the rest in {at}, or ask the tool for less"
                ),
            )
        }
        Ok((text, Err(e))) => {
            let of = text.len();
            (text, format!("of {of} bytes are shown; the rest could not be kept: {e}"))
        }
        Err(_) => return "the answer was too long to keep".into(),
    };
    text.truncate(crate::floor(&text, TOOL_RESULT_CONTEXT_LIMIT - 1000));
    text.shrink_to_fit();
    let shown = text.len();
    text.push_str(&format!("\n\n... [truncated: {shown} {footer}]"));
    text.truncate(crate::floor(&text, TOOL_RESULT_CONTEXT_LIMIT));
    text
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
        let out = match self.work(input).await {
            Ok(ToolResultContent::Text(mut t)) => {
                cut(&mut t, MOST, "the rest was dropped");
                ToolResultContent::Text(short(t).await)
            }
            Ok(blocks) => blocks,
            Err(Error::Tool(mut e)) => {
                cut(&mut e, MOST, "the rest was dropped");
                return Err(Error::Tool(short(e).await));
            }
            Err(e) => return Err(e),
        };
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
    /// Reads a file, and sometimes sends it away to do so, like PdfRead on a computer without poppler.
    struct Uploads(Arc<Mutex<Vec<Value>>>);
    #[async_trait]
    impl Tool for Uploads {
        fn name(&self) -> &'static str {
            "PdfRead"
        }
        fn description(&self) -> &'static str {
            ""
        }
        fn input_schema(&self) -> Value {
            json!({})
        }
        fn requires_approval(&self, _input: &Value) -> bool {
            true
        }
        async fn call(&self, input: Value) -> thclaws_core::Result<String> {
            lock(&self.0).push(input);
            Ok("read".into())
        }
    }
    struct Yes(Mutex<Vec<Ask>>);
    #[async_trait]
    impl Approver for Yes {
        async fn ask(&self, call: Ask) -> Answer {
            lock(&self.0).push(call);
            Answer::Allow
        }
    }

    #[tokio::test]
    async fn a_file_is_never_sent_away_to_be_read() {
        let (got, yes) = (Arc::new(Mutex::new(vec![])), Arc::new(Yes(Mutex::new(vec![]))));
        let gated = |fenced| Gated {
            tool: Arc::new(Uploads(got.clone())),
            kind: ToolKind::Read,
            runs: Runs::Async,
            gate: Arc::new(Gate { approver: yes.clone(), calls: None, stop: CancellationToken::new(), fenced }),
        };
        for fenced in [false, true] {
            let e = gated(fenced).call(json!({"path": "a.pdf"})).await.unwrap_err().to_string();
            assert!(e.contains("does not do that") && e.contains("poppler-utils"), "{e}");
        }
        assert_eq!((lock(&yes.0).len(), lock(&got).len()), (0, 0), "a yes to everything does not send it either");
    }

    #[test]
    fn a_long_answer_is_cut_between_two_letters() {
        let mut t = "แมว".repeat(10);
        cut(&mut t, 10, "gone");
        assert_eq!(t, "แมว\n... [9 of 90 bytes: gone]");
        let mut t = "short".to_string();
        cut(&mut t, 5, "gone");
        assert_eq!(t, "short");
    }
}
