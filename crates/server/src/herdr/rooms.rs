//! "Open as room": the awake members of a team side by side in one herdr space, and back to spaces of their own. The real
//! panes move, nothing is started again. herdr's sessions are apart from each other, so each has a room of its own.

use std::collections::HashSet;

use herdr_sdk::Herdr;
use serde_json::{Value, json};

use super::panes;
use crate::App;
use crate::http::Fail;

/// A member's pane, and what its own space is called.
#[derive(Debug, Clone)]
pub struct Seat {
    pub pane: String,
    pub name: String,
}

/// herdr's answer to a move, as far as we go on with it.
struct Moved {
    pane: String,
    tab: String,
}

async fn to(herdr: &Herdr, pane: &str, destination: Value) -> Result<Moved, Fail> {
    let v = herdr.call("pane.move", json!({ "pane_id": pane, "destination": destination, "focus": false })).await?;
    // {move_result: {pane: {...}}} or the pane itself, by herdr's version
    let p = [&v["move_result"]["pane"], &v["pane"]].into_iter().find(|p| p.is_object()).cloned().unwrap_or_default();
    let word = |k: &str| p[k].as_str().unwrap_or_default().to_string();
    let m = Moved { pane: word("pane_id"), tab: word("tab_id") };
    if m.pane.is_empty() || m.tab.is_empty() {
        return Err(Fail::new(500, "herdr did not say where the pane went"));
    }
    Ok(m)
}

/// Put them side by side in a space with this name. One that is there already takes them in. How many are in it now.
pub async fn open(app: &App, hsession: &str, room: &str, seats: &[Seat]) -> Result<usize, Fail> {
    let herdr = panes::client(app, hsession)?;
    let done = side_by_side(&herdr, room, seats).await;
    panes::invalidate(app);
    done
}

async fn side_by_side(herdr: &Herdr, room: &str, seats: &[Seat]) -> Result<usize, Fail> {
    let space = herdr.workspaces().await?.into_iter().find(|w| w.label == room);
    let mut there = match &space {
        Some(w) => herdr.panes(Some(&w.workspace_id)).await?,
        None => vec![],
    };
    let inside: HashSet<String> = there.iter().map(|p| p.pane_id.clone()).collect();
    let mut last = there.pop().map(|p| Moved { pane: p.pane_id, tab: p.tab_id });
    let mut n = seats.iter().filter(|s| inside.contains(&s.pane)).count();
    for s in seats.iter().filter(|s| !inside.contains(&s.pane)) {
        let destination = match &last {
            None => json!({ "type": "new_workspace", "label": room }),
            // to the right, then below, then to the right again: no pane gets too thin
            Some(at) => {
                let split = if n % 2 == 1 { "right" } else { "down" };
                json!({ "type": "tab", "tab_id": at.tab, "target_pane_id": at.pane, "split": split })
            }
        };
        last = Some(to(herdr, &s.pane, destination).await?);
        n += 1;
    }
    Ok(n)
}

/// Each back to a space of its own. How many went.
pub async fn close(app: &App, hsession: &str, room: &str, seats: &[Seat]) -> Result<usize, Fail> {
    let herdr = panes::client(app, hsession)?;
    let done = apart(&herdr, room, seats).await;
    panes::invalidate(app);
    done
}

async fn apart(herdr: &Herdr, room: &str, seats: &[Seat]) -> Result<usize, Fail> {
    let Some(space) = herdr.workspaces().await?.into_iter().find(|w| w.label == room) else { return Ok(0) };
    let inside = herdr.panes(Some(&space.workspace_id)).await?;
    let going: Vec<_> = seats.iter().filter(|s| inside.iter().any(|p| p.pane_id == s.pane)).collect();
    for (i, s) in going.iter().enumerate() {
        // the last one needs no move: the room is its own now
        if i + 1 == inside.len() {
            herdr.rename_workspace(&space.workspace_id, &s.name).await?;
        } else {
            to(herdr, &s.pane, json!({ "type": "new_workspace", "label": s.name })).await?;
        }
    }
    Ok(going.len())
}
