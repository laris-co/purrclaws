//! The event bus: the server says WHAT changed, on one stream (GET /api/events), and a page fetches a route again only
//! when an event names its data. Events are small: a name and the ids it touches, never the data itself, so the route a
//! page then reads still applies its role rule to what it answers.

use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum BusEvent {
    /// transcripts that were written
    #[serde(rename = "sessions.changed")]
    Sessions { ids: Vec<String> },
    #[serde(rename = "turn.started")]
    TurnStarted { id: String },
    #[serde(rename = "turn.ended")]
    TurnEnded { id: String },
    /// the sessions a chat turn runs in now
    #[serde(rename = "working.changed")]
    Working { ids: Vec<String> },
    /// a permission card was made or answered
    #[serde(rename = "approvals.changed")]
    Approvals { ids: Vec<String> },
    /// herdr panes' agents appeared, went or changed status
    #[serde(rename = "agents.changed")]
    Agents { ids: Vec<String> },
    #[serde(rename = "rooms.changed")]
    Rooms {
        #[serde(skip_serializing_if = "Option::is_none")]
        room: Option<String>,
    },
    #[serde(rename = "tasks.changed")]
    Tasks,
    #[serde(rename = "plugins.changed")]
    Plugins,
    #[serde(rename = "proof.changed")]
    Proof { ids: Vec<String> },
    #[serde(rename = "audit.changed")]
    Audit,
}

pub struct Bus {
    tx: broadcast::Sender<BusEvent>,
}

impl Default for Bus {
    fn default() -> Self {
        Self { tx: broadcast::channel(1024).0 }
    }
}

impl Bus {
    /// tell everybody who listens
    pub fn emit(&self, e: BusEvent) {
        let _ = self.tx.send(e);
    }
    pub fn subscribe(&self) -> broadcast::Receiver<BusEvent> {
        self.tx.subscribe()
    }
    /// how many listen now (the look at herdr's panes runs only while somebody does)
    pub fn listening(&self) -> usize {
        self.tx.receiver_count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn events_have_the_names_the_page_listens_for() {
        let b = Bus::default();
        b.emit(BusEvent::Tasks); // nobody listens: no error
        let mut rx = b.subscribe();
        assert_eq!(b.listening(), 1);
        b.emit(BusEvent::Approvals { ids: vec!["a".into()] });
        b.emit(BusEvent::Rooms { room: None });
        assert_eq!(serde_json::to_string(&rx.recv().await.unwrap()).unwrap(), r#"{"type":"approvals.changed","ids":["a"]}"#);
        assert_eq!(serde_json::to_string(&rx.recv().await.unwrap()).unwrap(), r#"{"type":"rooms.changed"}"#);
    }
}
