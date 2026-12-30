//! GET /api/events: the bus as Server-Sent Events, one stream per open page. Each event is one `data:` line of JSON: names
//! and ids, never data. The first one is `{"type":"hello"}`; a page that hears a second one (a new connection, or a page
//! so slow that events were dropped for it) reads everything again.
//!
//! A person with role user hears only about their own sessions; what belongs to the admins' pages never reaches them.

use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::extract::State;
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use bytes::Bytes;
use tokio::sync::broadcast::error::RecvError;
use tokio::time::{Instant, MissedTickBehavior, interval_at};

use super::Routes;
use crate::App;
use crate::core::bus::BusEvent;
use crate::http::{Who, users};
use crate::sessions::origin;

/// Keeps a proxy from closing a quiet stream.
const HEARTBEAT: Duration = Duration::from_secs(15);

pub fn routes() -> Routes {
    Routes::new().route("/api/events", get(events))
}

/// What somebody may hear of an event: all of it, the part about their own sessions, or nothing.
pub fn event_for(app: &App, e: BusEvent, who: &Who) -> Option<BusEvent> {
    if who.is_admin() {
        return Some(e);
    }
    // the rule of `roles::owns`, with one look at the file for all ids of the event
    let all = origin::all(app);
    let owns = |id: &String| all.get(id).is_some_and(|o| o.owner.as_deref() == Some(who.login.as_str()));
    let mine = |ids: Vec<String>| ids.into_iter().filter(owns).collect::<Vec<_>>();
    let some = |ids: Vec<String>| Some(ids).filter(|ids| !ids.is_empty());
    match e {
        BusEvent::Sessions { ids } => some(mine(ids)).map(|ids| BusEvent::Sessions { ids }),
        BusEvent::Approvals { ids } => some(mine(ids)).map(|ids| BusEvent::Approvals { ids }),
        BusEvent::Proof { ids } => some(mine(ids)).map(|ids| BusEvent::Proof { ids }),
        // also when none is left: that is how a page learns that its own turn is over
        BusEvent::Working { ids } => Some(BusEvent::Working { ids: mine(ids) }),
        BusEvent::TurnStarted { ref id } | BusEvent::TurnEnded { ref id } => owns(id).then_some(e),
        BusEvent::Agents { .. } | BusEvent::Rooms { .. } | BusEvent::Tasks | BusEvent::Plugins | BusEvent::Audit => None,
    }
}

async fn events(State(app): State<Arc<App>>, who: Who) -> Response {
    // listening begins before "hello": nothing between the two is lost
    let mut rx = app.bus.subscribe();
    let stream = async_stream::stream! {
        const HELLO: &str = "data: {\"type\":\"hello\"}\n\n";
        yield Ok::<_, std::convert::Infallible>(Bytes::from(format!("retry: 2000\n{HELLO}")));
        let mut beat = interval_at(Instant::now() + HEARTBEAT, HEARTBEAT);
        beat.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                _ = app.closing.cancelled() => break,
                _ = beat.tick() => {
                    // blocked, or another role now: the page comes back and gets what counts today
                    if !users::still_in(&app, &who) {
                        break;
                    }
                    yield Ok(Bytes::from_static(b": ping\n\n"));
                }
                e = rx.recv() => match e {
                    Ok(e) => {
                        if !users::still_in(&app, &who) {
                            break;
                        }
                        if let Some(text) = event_for(&app, e, &who).and_then(|e| serde_json::to_string(&e).ok()) {
                            yield Ok(format!("data: {text}\n\n").into());
                        }
                    }
                    // this reader was too slow; the others did not wait for it
                    Err(RecvError::Lagged(_)) => yield Ok(Bytes::from_static(HELLO.as_bytes())),
                    Err(RecvError::Closed) => break,
                },
            }
        }
    };
    let headers = [
        (header::CONTENT_TYPE, "text/event-stream"),
        (header::CACHE_CONTROL, "no-cache, no-transform"),
        (header::HeaderName::from_static("x-accel-buffering"), "no"),
    ];
    (headers, Body::from_stream(stream)).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::Role;
    use crate::sessions::origin;

    #[test]
    fn a_person_hears_their_own_sessions_only() {
        let (app, _d) = App::for_test();
        let (mine, other) = ("aaaaaaaa-2222-3333-4444-555555555555".to_string(), "11111111-2222-3333-4444-555555555555".to_string());
        origin::note_owner(&app, &mine, "mai", Default::default());
        let mai = Who { login: "mai".into(), role: Role::User, ..Who::local() };
        let hears = |e: BusEvent| event_for(&app, e, &mai);
        let both = vec![mine.clone(), other.clone()];
        assert_eq!(hears(BusEvent::Sessions { ids: both.clone() }), Some(BusEvent::Sessions { ids: vec![mine.clone()] }));
        assert_eq!(hears(BusEvent::Sessions { ids: vec![other.clone()] }), None);
        assert_eq!(hears(BusEvent::Working { ids: vec![other.clone()] }), Some(BusEvent::Working { ids: vec![] }));
        assert_eq!(hears(BusEvent::TurnEnded { id: mine.clone() }), Some(BusEvent::TurnEnded { id: mine }));
        for e in [
            BusEvent::TurnStarted { id: other },
            BusEvent::Tasks,
            BusEvent::Audit,
            BusEvent::Rooms { room: None },
            BusEvent::Agents { ids: both.clone() },
        ] {
            assert_eq!(hears(e), None);
        }
        assert_eq!(event_for(&app, BusEvent::Agents { ids: both.clone() }, &Who::local()), Some(BusEvent::Agents { ids: both }));
    }
}
