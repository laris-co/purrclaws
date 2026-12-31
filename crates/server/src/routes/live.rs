//! A session between its messages: who writes it, what runs it, why it does not answer, how it sleeps, the question its pane
//! waits at, and waking it in herdr. The list, its messages, rename and fork are in [`super::sessions`].

use std::collections::BTreeMap;
use std::sync::Arc;

use async_trait::async_trait;
use axum::Json;
use axum::extract::State;
use axum::routing::{get, post};
use serde::Deserialize;
use serde_json::{Value, json};

use super::Routes;
use crate::App;
use crate::core::debug::now_ms;
use crate::herdr::ask_answer::{self, Answer, AskPane, PAUSE};
use crate::herdr::ask_menu::{self, AskMenu};
use crate::herdr::panes::{self, LiveAgent};
use crate::herdr::wezterm::{self, Shown};
use crate::http::{B, Fail, Q, SessionId};
use crate::sessions::keep::{self, Keep, Sleep};
use crate::sessions::live::{self, KeepView, Released, Wake};
use crate::sessions::{fork, health, index, origin, proof, writer};

pub fn routes() -> Routes {
    Routes::new()
        .route("/api/sessions/{id}/writer", get(who_writes))
        .route("/api/sessions/{id}/status", get(status))
        .route("/api/sessions/{id}/health", get(why))
        .route("/api/sessions/{id}/send", post(send))
        .route("/api/sessions/{id}/ask", get(question).post(answer))
        .route("/api/sessions/{id}/open-herdr", post(open))
        .route("/api/sessions/{id}/summon", post(summon))
        .route("/api/sessions/{id}/fork-herdr", post(fork_into_herdr))
        .route("/api/sessions/{id}/release", post(release))
        .route("/api/sessions/{id}/keep", get(read_keep).post(set_keep))
        .route("/api/keep", get(all_keeps))
        .route("/api/session-states", get(states))
}

// slow file work of a handler, off the async threads
async fn off<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, Fail> {
    tokio::task::spawn_blocking(f).await.map_err(|e| Fail::new(500, e.to_string()))
}

// all of it, in a task of its own: a client that hangs up in the middle leaves no message without its Enter, and no pane
// that nobody wrote down
async fn whole<T: Send + 'static>(f: impl Future<Output = Result<T, Fail>> + Send + 'static) -> Result<T, Fail> {
    tokio::spawn(f).await.map_err(|e| Fail::new(500, e.to_string()))?
}

async fn who_writes(State(app): State<Arc<App>>, SessionId(id): SessionId) -> Json<Value> {
    Json(json!({ "writer": writer::of(&app, &id).await }))
}

async fn states(State(app): State<Arc<App>>) -> Json<Vec<live::State>> {
    Json(live::states(&app).await)
}

// ── what runs it, and why it may not answer ──────────────────────────────────────────────────────────────────────────

/// The turns looked through for a session's last one.
const PROOFS: usize = 400;

/// A pane that holds the session: the rows that say what it runs. Else the last turn: engine, where to, model.
async fn status(State(app): State<Arc<App>>, SessionId(id): SessionId) -> Result<Json<Value>, Fail> {
    if let Some(a) = live::agent(&app, &id, false).await {
        let text = live::screen_of(&app, &a).await.unwrap_or_default();
        let lines = live::status_lines(&a.engine, &text);
        return Ok(Json(json!({ "kind": "pane", "hsession": a.hsession, "pane": a.pane, "status": a.status, "lines": lines })));
    }
    let at = app.clone();
    let p = off(move || proof::read(&at, PROOFS).into_iter().find(|p| p["session"] == id.as_str())).await?.unwrap_or_default();
    let engine = Some(&p["engineName"]).filter(|n| n.is_string()).unwrap_or(&p["engine"]);
    let creds = if p["creds"].is_array() { p["creds"].clone() } else { json!([]) };
    Ok(Json(
        json!({ "kind": "turn", "engine": engine, "dest": p["dest"], "model": p["model"], "creds": creds, "ctx": null, "at": p["at"] }),
    ))
}

#[derive(Deserialize)]
struct Lines {
    lines: Option<f64>,
}
/// The end of a transcript that is looked at.
const END: u64 = 400_000;

async fn why(State(app): State<Arc<App>>, SessionId(id): SessionId, Q(q): Q<Lines>) -> Result<Json<Value>, Fail> {
    let agent = live::agent(&app, &id, false).await;
    let screen = match &agent {
        Some(a) => live::screen_of(&app, a).await,
        None => None,
    };
    let menu = agent.as_ref().zip(screen.as_deref()).and_then(|(a, s)| live::menu_on(a, s));
    // the time of the last line counts only while something works
    let modified = match &agent {
        Some(a) if a.status == "working" => live::last_written(&app, &id).await,
        _ => None,
    };
    let at = app.clone();
    let transcript = off(move || live::end_of(&at, &id, END)).await?;
    let checks = health::check(&health::Input {
        transcript: transcript.as_deref(),
        modified,
        now: now_ms(),
        agent: agent.as_ref(),
        screen: screen.as_deref(),
        menu: menu.as_ref(),
    });
    let mut out = json!({ "level": health::worst(&checks), "checks": checks, "at": keep::iso(now_ms()) });
    if let Some(a) = agent {
        (out["pane"], out["hsession"], out["status"]) = (json!(a.pane), json!(a.hsession), json!(a.status));
        let n = q.lines.unwrap_or(0.0) as usize;
        if n > 0
            && let Ok(h) = panes::client(&app, &a.hsession)
            && let Ok(seen) = h.read(&a.pane, herdr_sdk::Read::visible()).await
        {
            out["screen"] = json!(health::screen_tail(&seen.text, n));
        }
    }
    Ok(Json(out))
}

// ── writing into it ──────────────────────────────────────────────────────────────────────────────────────────────────

#[derive(Deserialize)]
struct Words {
    text: Option<String>,
    origin: Option<String>,
    via: Option<String>,
}

async fn send(State(app): State<Arc<App>>, SessionId(id): SessionId, B(b): B<Words>) -> Result<Json<Value>, Fail> {
    let text = live::typeable(b.text.as_deref().unwrap_or_default()).trim().to_string();
    if text.is_empty() {
        return Err(Fail::bad("empty"));
    }
    whole(async move {
        let (sent, to) = live::send(&app, &id, &text).await?;
        off(move || origin::note(&app, &id, b.origin.as_deref() == Some("human"), b.via.as_deref(), None)).await?;
        Ok(Json(json!({ "sent": sent, "to": to })))
    })
    .await
}

async fn question(State(app): State<Arc<App>>, SessionId(id): SessionId) -> Json<Value> {
    // a question half answered is nobody's business
    drop(app.lives.answering(&id).lock().await);
    Json(match live::ask_of(&app, &id).await {
        Some((a, menu)) => json!({ "pane": a.pane, "hsession": a.hsession, "ask": menu }),
        None => json!({ "ask": null }),
    })
}

#[derive(Deserialize)]
struct Choice {
    choose: Option<f64>,
    several: Option<Vec<f64>>,
    text: Option<String>,
    cancel: Option<bool>,
}

async fn answer(State(app): State<Arc<App>>, SessionId(id): SessionId, B(b): B<Choice>) -> Result<Json<Value>, Fail> {
    whole(async move {
        let turnstile = app.lives.answering(&id);
        let Ok(_mine) = turnstile.try_lock() else { return Err(Fail::conflict("another answer to this menu is on its way")) };
        let Some((agent, menu)) = live::ask_of(&app, &id).await else {
            return Err(Fail::conflict("the pane is not waiting at a menu (anymore)"));
        };
        let pane = agent.pane.clone();
        let keyboard = Keyboard { app: app.clone(), agent };
        let done = |did: &str| app.log.add("session.ask", Some(&id), json!({ "pane": pane, "did": did }));
        if b.cancel == Some(true) {
            let r = ask_answer::cancel(&keyboard, &menu, PAUSE).await;
            panes::invalidate(&app);
            r?;
            done("esc");
            return Ok(Json(json!({ "did": "cancel", "pane": pane })));
        }
        let a = Answer { choose: b.choose, several: b.several, text: b.text.map(|t| live::typeable(&t).replace('\t', " ")) };
        let r = ask_answer::answer(&keyboard, &menu, &a, PAUSE).await;
        panes::invalidate(&app);
        let picks = r?;
        let numbers = picks.iter().map(usize::to_string).collect::<Vec<_>>().join(", ");
        let label = menu.options.iter().filter(|o| picks.contains(&o.n)).map(|o| o.label.as_str()).collect::<Vec<_>>().join(", ");
        let did = format!("choose {numbers}");
        done(&did);
        Ok(Json(json!({ "did": did, "label": label, "pane": pane })))
    })
    .await
}

/// A real pane to answer in.
struct Keyboard {
    app: Arc<App>,
    agent: LiveAgent,
}
impl Keyboard {
    fn herdr(&self) -> Result<herdr_sdk::Herdr, Fail> {
        panes::client(&self.app, &self.agent.hsession)
    }
}
fn unreached(_: herdr_sdk::Error) -> Fail {
    Fail::conflict("herdr did not reach the pane")
}
#[async_trait]
impl AskPane for Keyboard {
    async fn menu(&self) -> Option<AskMenu> {
        // its state in the list is old by now: the question itself tells
        ask_menu::ask_at(&self.agent.engine, "blocked", &live::screen_of(&self.app, &self.agent).await?)
    }
    async fn press(&self, keys: &[&str]) -> Result<(), Fail> {
        self.herdr()?.send_keys(&self.agent.pane, keys).await.map_err(unreached)
    }
    async fn words(&self, words: &str) -> Result<(), Fail> {
        self.herdr()?.send_text(&self.agent.pane, words).await.map_err(unreached)
    }
    async fn line(&self, words: &str) -> Result<(), Fail> {
        self.herdr()?.run(&self.agent.pane, words).await.map_err(unreached)
    }
    async fn has_form(&self) -> bool {
        self.agent.engine == "omp" && live::screen_of(&self.app, &self.agent).await.is_some_and(|s| ask_menu::omp_form(&s))
    }
}

// ── awake and asleep ─────────────────────────────────────────────────────────────────────────────────────────────────

async fn open(State(app): State<Arc<App>>, SessionId(id): SessionId) -> Result<Json<Shown>, Fail> {
    let a = live::agent(&app, &id, true)
        .await
        .ok_or_else(|| Fail::conflict("this session is not running in herdr (use Fork → run in herdr)"))?;
    let workspace = a.pane.split(':').next().map(String::from);
    Ok(Json(wezterm::show(&app, a.hsession, workspace, Some(a.pane)).await))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Summon {
    hsession: Option<String>,
    show: Option<bool>,
    quiet_min: Option<f64>,
}

/// Wake it for a long run: the SAME session in a herdr pane, kept awake from now on.
async fn summon(State(app): State<Arc<App>>, SessionId(id): SessionId, B(b): B<Summon>) -> Result<Json<Value>, Fail> {
    whole(async move {
        let held = live::hold(&app, &id).await;
        let a = held.wake(Wake { hsession: b.hsession, show: b.show != Some(false), ..Default::default() }).await?;
        let was = keep::of(&app, &id);
        let cwd = index::get(&app, &id).await.map(|r| r.cwd.clone()).filter(|c| !c.is_empty());
        let quiet = match b.quiet_min {
            Some(n) => minutes(Some(n)),
            // not said: what was saved stays
            None => was.as_ref().and_then(|k| k.quiet_min),
        };
        keep::set(&app, &id, Some(live::long_run(was, &a, cwd, quiet)))?;
        let mut out = json!(a);
        (out["sessionId"], out["sleep"]) = (json!(id), json!("longrun"));
        Ok(Json(out))
    })
    .await
}
fn minutes(n: Option<f64>) -> Option<u64> {
    n.filter(|n| *n >= 1.0).map(|n| n.round() as u64)
}

#[derive(Deserialize)]
struct Fork {
    hsession: Option<String>,
    target: Option<String>,
    show: Option<bool>,
    origin: Option<String>,
    via: Option<String>,
}

/// A copy with a new id, opened in a new space; the original stays where it is.
async fn fork_into_herdr(State(app): State<Arc<App>>, SessionId(id): SessionId, B(b): B<Fork>) -> Result<Json<Value>, Fail> {
    let here = format!("{}:", app.settings.machine);
    let hsession = match b.target.as_deref() {
        Some(t) => Some(t.strip_prefix(&here).map(String::from).ok_or_else(|| {
            Fail::conflict(format!(
                "another machine ({t}): the session's transcript must travel there first. Not built in purrbot yet; for now ask that machine's agent or use the herdr board's fork."
            ))
        })?),
        None => b.hsession.clone(),
    }
    .filter(|h| !h.is_empty());
    let row = index::get(&app, &id).await.filter(|r| !r.cwd.is_empty()).ok_or_else(|| Fail::not_found("no such session"))?;
    // everything that can say no does so before there is a copy: the old server left one behind each time
    if let Some(no) = crate::chat::fence::scratch_refusal(std::path::Path::new(&row.cwd)) {
        return Err(Fail::new(403, no));
    }
    let mut running = panes::sessions(&app).await;
    // nothing runs yet (a new install, a computer that started again): the unnamed session starts here, as it does for a
    // team member
    let unnamed = hsession.as_deref().is_none_or(|h| h == herdr_sdk::DEFAULT);
    if running.is_empty() && unnamed && panes::ensure_session(&app, herdr_sdk::DEFAULT).await {
        running.push(herdr_sdk::DEFAULT.into());
    }
    match &hsession {
        Some(h) if !running.contains(h) => {
            return Err(Fail::conflict(format!("herdr session \"{h}\" is not running: start it in herdr first")));
        }
        None if running.is_empty() => return Err(Fail::conflict("no herdr session is running")),
        _ => {}
    }
    whole(async move {
        let title: String = row.title().chars().take(60).collect();
        let title = format!("{} (herdr)", if title.is_empty() { "session" } else { &title });
        let new = fork::copy(&app, &row, Some(&title)).await?;
        let (at, from, to) = (app.clone(), id.clone(), new.clone());
        off(move || origin::copy(&at, &from, &to, b.origin.as_deref() == Some("human"), b.via.as_deref())).await?;
        let held = live::hold(&app, &new).await;
        let a = held.wake(Wake { hsession, show: b.show != Some(false), pane: None, copy: true }).await?;
        // kept like a long-run member, so that it is opened again after a restart; closing its pane or "back to chat" ends it
        keep::set(&app, &new, Some(live::long_run(None, &a, Some(row.cwd.clone()), None)))?;
        app.log.add("session.fork-herdr", Some(&id), json!({ "to": new, "hsession": a.hsession, "pane": a.pane }));
        Ok(Json(json!({ "sessionId": new, "hsession": a.hsession, "workspace": a.workspace, "pane": a.pane })))
    })
    .await
}

/// Back to the chat: its pane is closed, and a long run ends with it.
async fn release(State(app): State<Arc<App>>, SessionId(id): SessionId) -> Result<Json<Value>, Fail> {
    whole(async move {
        let held = live::hold(&app, &id).await;
        let r: Released = held.sleep().await?;
        if keep::of(&app, &id).is_some_and(|k| k.sleep == Sleep::Longrun) {
            keep::set(&app, &id, None)?;
        }
        let mut out = json!(r);
        if r.released == "free" {
            out["note"] = json!("no herdr pane holds this session");
        }
        Ok(Json(out))
    })
    .await
}

#[derive(Deserialize)]
struct Folder {
    cwd: Option<String>,
}

async fn read_keep(State(app): State<Arc<App>>, SessionId(id): SessionId, Q(q): Q<Folder>) -> Json<KeepView> {
    let cwd = q.cwd.or_else(|| keep::of(&app, &id).and_then(|k| k.cwd));
    Json(live::keep_view(&app, &id, cwd.as_deref()).await)
}

async fn all_keeps(State(app): State<Arc<App>>) -> Json<BTreeMap<String, Keep>> {
    Json(keep::all(&app))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SetKeep {
    sleep: Option<String>,
    quiet_min: Option<f64>,
    cwd: Option<String>,
    hsession: Option<String>,
}

async fn set_keep(State(app): State<Arc<App>>, SessionId(id): SessionId, B(b): B<SetKeep>) -> Result<Json<KeepView>, Fail> {
    let sleep = match b.sleep.as_deref() {
        None => None,
        Some("adhoc") => Some(Sleep::Adhoc),
        Some("short") => Some(Sleep::Short),
        Some("longrun") => Some(Sleep::Longrun),
        Some(_) => return Err(Fail::bad("sleep must be one of adhoc, short, longrun, or null")),
    };
    whole(async move { choose(&app, &id, sleep, b).await }).await
}

async fn choose(app: &Arc<App>, id: &str, sleep: Option<Sleep>, b: SetKeep) -> Result<Json<KeepView>, Fail> {
    let held = live::hold(app, id).await;
    let was = keep::of(app, id);
    let cwd = match b.cwd.filter(|c| !c.is_empty()).or_else(|| was.as_ref().and_then(|k| k.cwd.clone())) {
        Some(c) => Some(c),
        None => index::get(app, id).await.map(|r| r.cwd.clone()).filter(|c| !c.is_empty()),
    };
    if sleep == Some(Sleep::Longrun) {
        let a = held.wake(Wake { hsession: b.hsession, ..Default::default() }).await?;
        keep::set(app, id, Some(live::long_run(was, &a, cwd.clone(), minutes(b.quiet_min))))?;
        return Ok(Json(live::keep_view(app, id, cwd.as_deref()).await));
    }
    // nothing stays awake in herdr for it
    held.sleep().await?;
    // how the long run did says nothing about the new choice
    keep::set(app, id, sleep.map(|sleep| Keep { sleep, cwd: cwd.clone(), ..Default::default() }))?;
    Ok(Json(live::keep_view(app, id, cwd.as_deref()).await))
}
