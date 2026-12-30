use std::pin::Pin;
use std::task::{Context, Poll};

use futures::{Stream, stream};
use serde_json::{Value, json};
use tokio::time::timeout;

use crate::client::{next_line, result_of, without_nulls};
use crate::types::*;
use crate::{Error, Herdr, Result};

/// What herdr tells about the whole session, without naming a pane.
pub const KINDS: [&str; 16] = [
    "workspace.created",
    "workspace.updated",
    "workspace.renamed",
    "workspace.closed",
    "workspace.focused",
    "tab.created",
    "tab.closed",
    "tab.focused",
    "tab.renamed",
    "pane.created",
    "pane.closed",
    "pane.updated",
    "pane.focused",
    "pane.moved",
    "pane.exited",
    "pane.agent_detected",
];

/// What to be told.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Watch {
    /// one of [`KINDS`], or another kind of herdr's that needs no pane (`layout.updated`)
    Kind(String),
    /// what the agent in this pane is doing, each time that changes. herdr wants the pane's name for this one:
    /// `pane.updated` does not come when only the state changed.
    Status(String),
    /// a line of this pane's output that has this text in it, or fits this pattern
    Output { pane: String, text: String, regex: bool },
}

impl Watch {
    fn to_json(&self) -> Value {
        match self {
            Self::Kind(k) => json!({ "type": k }),
            Self::Status(pane) => json!({ "type": "pane.agent_status_changed", "pane_id": pane }),
            Self::Output { pane, text, regex } => json!({
                "type": "pane.output_matched", "pane_id": pane, "source": "recent",
                "match": { "type": if *regex { "regex" } else { "substring" }, "value": text },
            }),
        }
    }
}

/// Something happened in a session. What the event is about is filled in, the rest is `None`; all of it is in `data`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Event {
    /// `pane.created`, `pane.agent_status_changed`, ...
    pub kind: String,
    pub workspace_id: Option<String>,
    pub tab_id: Option<String>,
    pub pane_id: Option<String>,
    pub agent: Option<String>,
    pub status: Option<Status>,
    pub workspace: Option<Workspace>,
    pub tab: Option<Tab>,
    pub pane: Option<Pane>,
    pub data: Value,
}

impl Event {
    pub(crate) fn from_json(mut v: Value) -> Option<Self> {
        let data = v.get_mut("data")?.take();
        // herdr writes `pane_created` for some kinds and `pane.agent_status_changed` for others, whatever was asked for
        let name = v.get("event")?.as_str()?;
        let kind = if name.contains('.') { name.to_string() } else { name.replacen('_', ".", 1) };
        fn part<T: serde::de::DeserializeOwned>(data: &Value, key: &str) -> Option<T> {
            data.get(key).filter(|v| !v.is_null()).and_then(|v| T::deserialize(without_nulls(v.clone())).ok())
        }
        let (workspace, tab, pane): (Option<Workspace>, Option<Tab>, Option<Pane>) =
            (part(&data, "workspace"), part(&data, "tab"), part(&data, "pane"));
        let of = |key: &str| part::<String>(&data, key);
        Some(Self {
            workspace_id: of("workspace_id")
                .or_else(|| pane.as_ref().map(|p| p.workspace_id.clone()))
                .or_else(|| tab.as_ref().map(|t| t.workspace_id.clone()))
                .or_else(|| workspace.as_ref().map(|w| w.workspace_id.clone())),
            tab_id: of("tab_id").or_else(|| pane.as_ref().map(|p| p.tab_id.clone())).or_else(|| tab.as_ref().map(|t| t.tab_id.clone())),
            pane_id: of("pane_id").or_else(|| pane.as_ref().map(|p| p.pane_id.clone())),
            agent: of("agent").or_else(|| pane.as_ref().and_then(|p| p.agent.clone())),
            status: part(&data, "agent_status").or_else(|| pane.as_ref().map(|p| p.status)),
            kind,
            workspace,
            tab,
            pane,
            data,
        })
    }
}

/// herdr's events, as they come. It ends when herdr stops; dropping it ends the subscription. An [`Error::EventsLost`]
/// means it was read too slowly: read the state again and subscribe again.
pub struct Events(Pin<Box<dyn Stream<Item = Result<Event>> + Send>>);

impl Stream for Events {
    type Item = Result<Event>;
    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.0.as_mut().poll_next(cx)
    }
}

impl Herdr {
    /// Subscribe. It returns when herdr has said yes, so nothing that happens after that is missed. herdr keeps no history:
    /// to know the state and what changes it, subscribe first and take the [`Herdr::snapshot`] then.
    pub async fn events(&self, watch: impl IntoIterator<Item = Watch>) -> Result<Events> {
        const METHOD: &str = "events.subscribe";
        let subscriptions: Vec<_> = watch.into_iter().map(|w| w.to_json()).collect();
        let begin = async {
            let mut c = self.open(METHOD, json!({ "subscriptions": subscriptions })).await?;
            let line = next_line(&mut c).await?.ok_or_else(|| Error::Closed { session: self.name().into() })?;
            result_of(METHOD, &line)?;
            Ok::<_, Error>(c)
        };
        let c = timeout(self.patience(), begin).await.map_err(|_| self.too_late(METHOD, self.patience()))?;
        let c = self.fit(METHOD, c).await?;
        Ok(Events(Box::pin(stream::unfold(Some(c), |c| async move {
            let mut c = c?;
            loop {
                let line = match next_line(&mut c).await {
                    Ok(Some(l)) => l,
                    Ok(None) => return None,
                    Err(e) => return Some((Err(e), None)),
                };
                let Ok(v) = serde_json::from_slice::<Value>(&line) else { continue };
                if v.get("error").is_some() {
                    return Some((Err(result_of(METHOD, &line).err().unwrap_or(Error::EventsLost)), None));
                }
                if let Some(e) = Event::from_json(v) {
                    return Some((Ok(e), Some(c)));
                }
            }
        }))))
    }

    /// Everything about the session as it is now: [`KINDS`], and the state of the agent in each pane there is. A pane that
    /// comes later is told by `pane.created` and `pane.agent_detected`: subscribe again to hear its state, too.
    pub async fn everything(&self) -> Result<Events> {
        let mut tries = 0;
        loop {
            let panes = self.panes(None).await?;
            let status = panes.into_iter().map(|p| Watch::Status(p.pane_id));
            match self.events(KINDS.iter().map(|k| Watch::Kind(k.to_string())).chain(status)).await {
                // a pane was closed between the two calls, and herdr refuses them all for the one it does not know
                Err(Error::NotFound { .. }) if tries < 5 => tries += 1,
                r => return r,
            }
        }
    }
}
