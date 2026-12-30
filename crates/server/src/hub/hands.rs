//! What the hub reaches the sessions with.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use purr_engine::{Message, Part, Role};
use serde_json::{Value, json};

use super::{cut, on_one_line};
use crate::App;
use crate::chat::turn::{self, TurnRequest};
use crate::herdr::panes;
use crate::http::{Fail, Who};
use crate::sessions::writer::{self, Writer};
use crate::sessions::{home, index};
use crate::workspaces::prefs;
use crate::workspaces::store;

/// A session as the hub needs it.
#[derive(Debug, Clone, Default)]
pub struct Row {
    pub id: String,
    /// its own title, else what the list says about it, else its first prompt
    pub words: String,
    /// ms since epoch: last written
    pub at: u64,
    pub cwd: Option<String>,
    pub tag: Option<String>,
}

impl Row {
    pub(super) fn title(&self) -> String {
        let t = if self.words.is_empty() { cut(&self.id, 8).into() } else { on_one_line(&self.words) };
        cut(&t, 80).into()
    }
}

#[async_trait]
pub trait Hands: Send + Sync {
    /// every session of this server
    async fn sessions(&self) -> Vec<Row>;
    /// the folder of a session; `None`: there is no such session (any more)
    async fn folder(&self, id: &str) -> Option<String>;
    /// the last words its agent said
    async fn last_words(&self, id: &str, cwd: &str) -> Option<String>;
    /// who writes it now
    async fn writer(&self, id: &str) -> Option<Writer>;
    /// type a line into the terminal or the pane that holds it; the error says why it could not
    async fn type_into(&self, id: &str, text: &str) -> Result<(), String>;
    /// type a line into any herdr pane
    async fn type_into_pane(&self, hsession: Option<&str>, pane: &str, text: &str) -> Result<(), String>;
    /// one turn, to its end: the words it ended with. No id: a new session starts. `bot`: whose session it is (its team, its
    /// id); not said: the folder tells
    async fn turn(&self, id: &str, cwd: &str, prompt: String, bot: Option<(&str, &str)>) -> Result<String, Fail>;
}

/// The server's own.
pub(super) struct Real(pub Arc<App>);

#[async_trait]
impl Hands for Real {
    async fn sessions(&self) -> Vec<Row> {
        let list = index::list(&self.0, false).await;
        let row = |r: &Arc<index::Row>| Row {
            id: r.session_id.clone(),
            words: r.title().into(),
            at: r.last_modified,
            cwd: Some(r.cwd.clone()).filter(|c| !c.is_empty()),
            tag: r.tag.clone(),
        };
        list.rows.iter().map(row).collect()
    }
    async fn folder(&self, id: &str) -> Option<String> {
        Some(index::get(&self.0, id).await?.cwd.clone())
    }
    async fn last_words(&self, id: &str, cwd: &str) -> Option<String> {
        let ours = home::transcript(&self.0, Path::new(cwd), id);
        if let Some(found) = tokio::task::spawn_blocking(move || last_in(&ours)).await.ok()? {
            return Some(found);
        }
        // a talk started in a terminal: its engine keeps it
        for e in self.0.engines.list() {
            if let Some(all) = e.history(id).await {
                let said = |m: &Message| {
                    let texts = m.parts.iter().filter_map(|p| if let Part::Text(t) = p { Some(t.as_str()) } else { None });
                    texts.collect::<Vec<_>>().join(" ")
                };
                return all.iter().rev().filter(|m| m.role == Role::Assistant).map(said).find(|w| !w.trim().is_empty());
            }
        }
        None
    }
    async fn writer(&self, id: &str) -> Option<Writer> {
        writer::of(&self.0, id).await
    }
    async fn type_into(&self, id: &str, text: &str) -> Result<(), String> {
        let w = self.writer(id).await.ok_or("not live")?;
        match (w.by, &w.pane) {
            ("terminal", _) => {
                self.0.log.add("term.type", Some(id), json!({ "text": cut(text, 500) }));
                self.0.terminals.type_line(id, text).then_some(()).ok_or_else(|| "its terminal has ended".into())
            }
            ("herdr", Some(pane)) => self.type_into_pane(w.hsession.as_deref(), pane, text).await,
            _ => Err("a chat turn is running".into()),
        }
    }
    async fn type_into_pane(&self, hsession: Option<&str>, pane: &str, text: &str) -> Result<(), String> {
        let app = &self.0;
        let at = hsession.unwrap_or(herdr_sdk::DEFAULT);
        // herdr refuses a message for a pane it calls blocked, but it does not see every question: there the message would
        // become the answer
        if panes::pane_status(app, at, pane).await.map_err(|f| f.message)? == "blocked" {
            return Err("it waits at a question in its pane: answer that first".into());
        }
        let herdr = panes::client(app, at).map_err(|f| f.message)?;
        let done = match herdr.prompt(pane, text).await {
            // herdr does not know thClaws. Only where one of our agents sits is it typed in: a shell would run it
            Err(herdr_sdk::Error::NotFound { .. })
                if panes::agents(app, false).await.iter().any(|a| a.pane == pane && a.hsession == at) =>
            {
                // no key but the ones a text has: an Enter in the middle would send half of it, a ctrl+c end the program
                let mut text = text.replace("\r\n", "\n").replace('\r', "\n");
                text.retain(|c| !c.is_control() || c == '\n' || c == '\t');
                // as pasted text, so its line ends do not send it in pieces
                let text = if text.contains('\n') { format!("\x1b[200~{text}\x1b[201~") } else { text };
                herdr.run(pane, &text).await
            }
            other => other.map(drop),
        };
        app.log.add("herdr.prompt", None, json!({ "pane": pane, "hsession": hsession, "text": cut(text, 500), "ok": done.is_ok() }));
        done.map_err(|e| e.to_string())
    }
    async fn turn(&self, id: &str, cwd: &str, prompt: String, bot: Option<(&str, &str)>) -> Result<String, Fail> {
        let app = &self.0;
        let bot = bot.map(|(w, b)| (w.to_string(), b.to_string()));
        let (workspace, bot) = bot.or_else(|| store::for_path(app, cwd, None).map(|f| (f.workspace, f.bot.id))).unzip();
        let order = TurnRequest {
            prompt: Some(prompt),
            cwd: Some(cwd.into()),
            session_id: (!id.is_empty()).then(|| id.into()),
            // what the person picked for the folder in its composer
            permission_mode: Some(prefs::permission_of(app, cwd)),
            auth: prefs::read(app).auth.get(cwd).cloned(),
            workspace,
            bot,
            ..Default::default()
        };
        Ok(turn::ask(app, order, &Who::local()).await?.text)
    }
}

// the last words an agent said in a transcript of ours, from its end only: a session that lives for weeks is huge. A few
// pictures or long outputs may stand behind them: then a larger end is read, once
fn last_in(file: &Path) -> Option<String> {
    [1, 16].into_iter().find_map(|mib| last_in_the_end(file, mib * 1024 * 1024))
}
fn last_in_the_end(file: &Path, most: u64) -> Option<String> {
    let mut f = File::open(file).ok()?;
    let size = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(size.saturating_sub(most))).ok()?;
    let mut end = Vec::new();
    // only up to the size it had: it may grow while we read
    f.take(most).read_to_end(&mut end).ok()?;
    let said = |line: &[u8]| {
        // the first piece may be half a line: that is no JSON
        let l: Value = serde_json::from_slice(line).ok()?;
        (l["type"] == "assistant").then(|| words_of(&l["message"]["content"])).filter(|w| !w.trim().is_empty())
    };
    end.rsplit(|b| *b == b'\n').find_map(said)
}

// the words of a message as a transcript holds it
fn words_of(content: &Value) -> String {
    let text = |b: &Value| if b["type"] == "text" { b["text"].as_str().map(String::from) } else { None };
    match content {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().filter_map(text).collect::<Vec<_>>().join(" "),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tempdir;

    #[test]
    fn last_words_come_from_the_end_of_the_file() {
        let d = tempdir::Dir::new();
        let f = d.path().join("s.jsonl");
        assert_eq!(last_in(&f), None);
        let say = |kind: &str, content: Value| format!("{}\n", json!({ "type": kind, "message": { "content": content } }));
        let mut text = say("assistant", json!([{ "type": "text", "text": "x".repeat(1_500_000) }]));
        text += &say(
            "assistant",
            json!([{ "type": "text", "text": "It is" }, { "type": "thinking", "thinking": "hm" }, { "type": "text", "text": "done." }]),
        );
        text += &say("assistant", json!([{ "type": "tool_use", "id": "t", "name": "Ls", "input": {} }]));
        text += &say("user", json!("thanks"));
        text += "{\"type\":\"assist";
        std::fs::write(&f, &text).unwrap();
        assert_eq!(last_in(&f).as_deref(), Some("It is done."));
        text += &format!("\n{}", say("user", json!([{ "type": "tool_result", "content": "x".repeat(3_000_000) }])));
        std::fs::write(&f, &text).unwrap();
        assert_eq!(last_in(&f).as_deref(), Some("It is done."), "behind a long output");
    }
    #[tokio::test]
    async fn a_line_typed_into_a_pane() {
        use herdr_sdk::fake::{self, FakeHerdr};
        let (app, d) = App::for_test();
        let herdr = FakeHerdr::start(&d.path().join(".config/herdr"), "demo");
        // thClaws in w1:p1, a shell in w1:p2, omp in w2:p1; herdr knows only omp for an agent
        herdr.on("pane.process_info", |p| {
            let what = match p["pane_id"].as_str() {
                Some("w1:p1") => "pane.process_info thclaws",
                Some("w2:p1") => "pane.process_info omp",
                _ => "pane.process_info",
            };
            fake::recorded()[what].clone()
        });
        let screen = "thClaws 0.162.0 (fbb282e) — model: zai/glm-5.4 · permissions: ask · session: sess-18f605085b7412b7\n❯ ";
        herdr.on("pane.read", move |_| fake::result(json!({ "read": { "text": screen } })));
        herdr.on("pane.get", |p| {
            let omp = if p["pane_id"] == "w2:p1" { json!("omp") } else { Value::Null };
            fake::result(json!({ "pane": { "pane_id": p["pane_id"], "agent": omp, "agent_status": "idle" } }))
        });
        herdr.on("agent.prompt", |p| {
            let what = if p["target"] == "w2:p1" { "agent.prompt" } else { "error agent.prompt 2" };
            fake::recorded()[what].clone()
        });
        let hands = Real(app);
        let typed = |pane: &'static str, text: &'static str| hands.type_into_pane(Some("demo"), pane, text);

        assert_eq!(typed("w2:p1", "one\ntwo").await, Ok(()));
        assert_eq!(herdr.asked("agent.prompt")[0]["text"], "one\ntwo");
        assert_eq!(typed("w1:p1", "one\r\x1b[201~t\x03wo").await, Ok(()));
        assert_eq!(herdr.asked("pane.send_input")[0]["text"], "\x1b[200~one\n[201~two\x1b[201~", "one paste, and no way out of it");
        assert_eq!(typed("w1:p2", "rm notes").await, Err("agent target nobody not found".into()));
        assert_eq!(herdr.asked("pane.send_input").len(), 1, "a shell would run it: nothing is typed");
        assert!(hands.type_into_pane(None, "w1:p1", "x").await.unwrap_err().contains("is not running"));

        herdr.on("pane.read", |_| fake::result(json!({ "read": { "text": "[approval] Bash input={}\n  ⠸ Bash (touch x)   1s" } })));
        assert_eq!(typed("w1:p1", "yes").await, Err("it waits at a question in its pane: answer that first".into()));
        assert_eq!(herdr.asked("pane.send_input").len(), 1);
    }
}
