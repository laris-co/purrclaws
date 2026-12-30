//! Permission cards: a tool call an engine wants to make, held until a person says Allow or Deny (or 15 minutes pass:
//! then it is a no). "Always allow" lasts for the session and is kept in memory: a restart forgets it, as the card says.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use purr_engine::{Answer, CancellationToken};
use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::oneshot;

use super::lock;
use crate::App;
use crate::core::bus::BusEvent;
use crate::core::debug::now_ms;

/// How long a card waits for a person.
pub const PATIENCE: Duration = Duration::from_secs(15 * 60);

/// A name on a card that is not where the file is: a link on the way leads there. `to` is null when it leads to nothing yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Leads {
    pub path: String,
    pub to: Option<PathBuf>,
}

/// What a person cannot see in the call itself.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hints {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub leads_to: Vec<Leads>,
    /// files that make programs run later (git's hooks, an engine's settings)
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub starts_programs: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Card {
    pub id: String,
    /// none while a new session has no id yet
    pub session: Option<String>,
    pub cwd: String,
    pub tool: String,
    pub input: Value,
    pub at: u64,
    #[serde(flatten)]
    pub hints: Hints,
    /// a person's turn that asks for something only an admin may allow: their page says so and shows no button
    #[serde(rename = "forAdmin", skip_serializing_if = "std::ops::Not::not")]
    pub admin_only: bool,
}

struct Open {
    card: Card,
    answer: oneshot::Sender<Answer>,
}

#[derive(Default)]
pub struct Approvals {
    open: Mutex<HashMap<String, Open>>,
    /// tools a person always allowed, by session
    always: Mutex<HashMap<String, HashSet<String>>>,
}

impl Approvals {
    /// The cards that wait, oldest first; all, or one session's.
    pub fn waiting(&self, session: Option<&str>) -> Vec<Card> {
        let mut v: Vec<Card> =
            lock(&self.open).values().map(|o| o.card.clone()).filter(|c| session.is_none_or(|s| c.session.as_deref() == Some(s))).collect();
        v.sort_by_key(|c| c.at);
        v
    }
    pub fn always_allows(&self, session: &str, tool: &str) -> bool {
        lock(&self.always).get(session).is_some_and(|t| t.contains(tool))
    }
    pub fn allow_always(&self, session: &str, tool: &str) {
        lock(&self.always).entry(session.into()).or_default().insert(tool.into());
    }
}

pub fn card(app: &App, id: &str) -> Option<Card> {
    lock(&app.chat.approvals.open).get(id).map(|o| o.card.clone())
}

fn changed(app: &App, session: Option<&String>) {
    app.bus.emit(BusEvent::Approvals { ids: session.cloned().into_iter().collect() });
}

/// A card that is on show. It goes when this is dropped, also when nobody waits for the answer any more.
struct OnShow<'a> {
    app: &'a App,
    id: String,
    session: Option<String>,
}
impl Drop for OnShow<'_> {
    fn drop(&mut self) {
        lock(&self.app.chat.approvals.open).remove(&self.id);
        changed(self.app, self.session.as_ref());
    }
}

/// Show a card and wait for its answer. `shown` gets the card once it can be answered (the turn's stream tells the page).
pub async fn ask(app: &App, card: Card, stop: &CancellationToken, shown: impl FnOnce(&Card)) -> Answer {
    let (tx, rx) = oneshot::channel();
    let (id, session) = (card.id.clone(), card.session.clone());
    lock(&app.chat.approvals.open).insert(id.clone(), Open { card: card.clone(), answer: tx });
    let on_show = OnShow { app, id: id.clone(), session: session.clone() };
    app.log.add("approval.ask", session.as_deref(), json!({ "approval": id, "tool": card.tool }));
    changed(app, session.as_ref());
    shown(&card);
    let answer = tokio::select! {
        a = rx => a.unwrap_or_else(|_| Answer::Deny("nobody could answer".into())),
        _ = tokio::time::sleep(PATIENCE) => Answer::Deny("No answer in 15 minutes.".into()),
        _ = stop.cancelled() => Answer::Deny("The turn was stopped.".into()),
    };
    if let (Answer::AllowAlways, Some(s)) = (&answer, &session) {
        app.chat.approvals.allow_always(s, &card.tool);
    }
    app.log.add("approval.answer", session.as_deref(), json!({ "approval": id, "tool": card.tool, "allow": answer.allowed() }));
    drop(on_show);
    answer
}

/// Answer a card. False: it does not wait any more.
pub fn answer(app: &App, id: &str, a: Answer) -> bool {
    lock(&app.chat.approvals.open).remove(id).is_some_and(|o| o.answer.send(a).is_ok())
}

/// A folder was just set to Skip all: its waiting cards are answered yes. A person's (role user) never are.
pub fn settle_skipped(app: &App) {
    for c in app.chat.approvals.waiting(None) {
        if !c.admin_only && !c.cwd.is_empty() && crate::workspaces::prefs::permission_of(app, &c.cwd) == "bypassPermissions" {
            app.log.add(
                "approval.auto",
                c.session.as_deref(),
                json!({ "approval": c.id, "tool": c.tool, "why": "folder is now Skip all" }),
            );
            answer(app, &c.id, Answer::Allow);
        }
    }
}

/// A new card for a tool call.
pub fn new_card(session: Option<String>, cwd: &str, tool: &str, input: Value, admin_only: bool) -> Card {
    let (id, hints) = (purr_engine::new_session_id(), Hints::default());
    Card { id, session, cwd: cwd.into(), tool: tool.into(), input, at: now_ms(), hints, admin_only }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_card_waits_for_its_answer_and_always_is_remembered() {
        let (app, _d) = App::for_test();
        let c = new_card(Some("s".into()), "/x", "Bash", json!({}), false);
        let (id, app2) = (c.id.clone(), app.clone());
        let waiting = tokio::spawn(async move { ask(&app2, c, &CancellationToken::new(), |_| {}).await });
        while app.chat.approvals.waiting(Some("s")).is_empty() {
            tokio::task::yield_now().await;
        }
        assert!(answer(&app, &id, Answer::AllowAlways));
        assert_eq!(waiting.await.unwrap(), Answer::AllowAlways);
        assert!(app.chat.approvals.always_allows("s", "Bash") && !app.chat.approvals.always_allows("s", "Write"));
        assert!(!answer(&app, &id, Answer::Allow), "answered once");
    }

    #[tokio::test]
    async fn a_stopped_turn_is_a_no() {
        let (app, _d) = App::for_test();
        let stop = CancellationToken::new();
        stop.cancel();
        let a = ask(&app, new_card(None, "", "Write", json!({}), false), &stop, |_| {}).await;
        assert!(!a.allowed());
        assert!(app.chat.approvals.waiting(None).is_empty());
    }
}
