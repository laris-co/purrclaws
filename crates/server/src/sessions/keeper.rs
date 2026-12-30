//! The keeper: long runs stay awake, over restarts of herdr, of this server and of the machine. It looks every 30 s, and
//! only at sessions somebody set to long run ([`super::keep`]) and at team members whose file says so. `PURRBOT_KEEPER=0`
//! switches it off.
//!
//! Never two writers: a session somebody else writes is refused by the waking itself, and a member that runs in its folder
//! is not started again.

use std::collections::BTreeMap;
use std::os::unix::fs::MetadataExt;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use serde_json::{Value, json};

use super::keep::{self, Keep, Member, Sleep, iso};
use super::live::{self, Wake};
use crate::App;
use crate::core::debug::now_ms;
use crate::herdr::panes::{self, LiveAgent};
use crate::herdr::team_control;
use crate::workspaces::store;

const FIRST: Duration = Duration::from_secs(15);
const EVERY: Duration = Duration::from_secs(30);
const MIN: u64 = 60_000;
/// A herdr server that just started may be bringing its own panes back.
const RESTORE_GRACE: u64 = 60_000;
/// A pane that has not shown the session by then did not start it.
const WAKE_TIMEOUT: u64 = 3 * MIN;
/// So many wakes in so long: after that it waits for a person.
const TRIES: usize = 3;
const TRIES_IN: u64 = 15 * MIN;

/// A team member whose file says `sleep: longrun`, on this machine.
#[derive(Debug, Clone, PartialEq)]
pub struct LongMember {
    pub key: String,
    pub member: Member,
    pub cwd: String,
    pub hsession: String,
    pub quiet_min: Option<u64>,
}

/// One run of a herdr server: its socket is made when it starts, so a new inode or time means it was restarted.
#[derive(Debug, Clone, PartialEq)]
pub struct Generation {
    pub id: String,
    pub age_ms: u64,
}

/// Where a wake put it. The keeper keeps what it knew of a part that is not told.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Woke {
    pub hsession: Option<String>,
    pub pane: Option<String>,
}

/// What the keeper looks at and does; a test plays it, clock and all.
#[async_trait]
pub trait World: Send + Sync {
    /// ms since epoch
    fn now(&self) -> u64;
    /// our engines in panes, looked at now
    async fn agents(&self) -> Vec<LiveAgent>;
    /// those with no session to name yet
    async fn waiting(&self) -> Vec<LiveAgent>;
    /// a pane we just woke this session into is still coming up
    async fn starting(&self, id: &str) -> bool;
    async fn wake(&self, id: &str, hsession: &str, pane: Option<&str>) -> Result<Woke, String>;
    async fn sleep(&self, id: &str) -> Result<(), String>;
    async fn ensure_herdr(&self, hsession: &str) -> bool;
    /// `None`: that herdr session does not run
    async fn generation(&self, hsession: &str) -> Option<Generation>;
    /// Was this one started by us, with the folder's permission and its key? herdr brings an agent it knows back by itself
    /// when it starts again (omp, with its integration): without either.
    async fn is_ours(&self, a: &LiveAgent) -> bool;
    /// how long nothing was written in it
    async fn quiet_ms(&self, id: &str, cwd: &str) -> Option<u64>;
    async fn members(&self) -> Vec<LongMember>;
    /// wake a member the way its team page does
    async fn wake_member(&self, m: &Member, pane: Option<&str>) -> Result<Woke, String>;
}

/// Say how it is; the time counts only when that is new.
fn mark(k: &mut Keep, now: u64, state: &str, note: String) {
    if k.state.as_deref() != Some(state) || k.note.as_ref() != Some(&note) {
        k.at = Some(iso(now));
    }
    k.state = Some(state.into());
    k.note = Some(note);
}

/// One pass over the long runs: keep each one awake, or put it to sleep after its quiet time.
pub async fn tick(app: &App, w: &dyn World) {
    let before = keep::all(app);
    let mut all = before.clone();
    let now = w.now();
    // the team files say who is a long run: an entry comes and goes with them, and holds only how each one is doing
    let members = w.members().await;
    for m in &members {
        let k = all.entry(m.key.clone()).or_default();
        if k.sleep != Sleep::Longrun {
            *k = Keep { sleep: Sleep::Longrun, since: iso(now), hsession: Some(m.hsession.clone()), ..Default::default() };
        }
        (k.cwd, k.quiet_min, k.member) = (Some(m.cwd.clone()), m.quiet_min, Some(m.member.clone()));
    }
    all.retain(|id, k| k.member.is_none() || members.iter().any(|m| m.key == *id));

    if all.values().any(|k| k.sleep == Sleep::Longrun) {
        // in this order: one that shows its session in between is in the second list, not in neither
        let waiting = w.waiting().await;
        let agents = w.agents().await;
        for (id, k) in all.iter_mut().filter(|(_, k)| k.sleep == Sleep::Longrun) {
            one(app, w, now, id, k, &agents, &waiting).await;
        }
    }

    let changed: Vec<String> = all.keys().chain(before.keys()).filter(|id| all.get(*id) != before.get(*id)).cloned().collect();
    if changed.is_empty() {
        return;
    }
    // only what this pass changed, and only where nobody changed it meanwhile: a request made during the pass wins
    let done = keep::change(app, |file: &mut BTreeMap<String, Keep>| {
        for id in changed {
            if file.get(&id) != before.get(&id) {
                continue;
            }
            match all.remove(&id) {
                Some(k) => drop(file.insert(id, k)),
                None => drop(file.remove(&id)),
            }
        }
    });
    if let Err(e) = done {
        app.log.add("keep.error", None, json!({ "error": e.to_string() }));
    }
}

async fn one(app: &App, w: &dyn World, now: u64, id: &str, k: &mut Keep, agents: &[LiveAgent], waiting: &[LiveAgent]) {
    let member = k.member.clone();
    let named = member.as_ref().map(|m| m.name.clone());
    let same_folder = |a: &LiveAgent| k.cwd.is_some() && a.cwd.as_deref().map(slash) == k.cwd.as_deref().map(slash);
    // a member is awake when an engine runs in its folder; a session only as itself
    let live = agents.iter().find(|a| if member.is_some() { same_folder(a) } else { a.session_id == id });
    if let Some(a) = live {
        let g = w.generation(&a.hsession).await.map(|g| g.id);
        let restarted = k.generation.is_some() && k.generation != g && k.waking_since.is_none();
        let sid = if member.is_some() { a.session_id.as_str() } else { id };
        if restarted && a.status != "working" && !sid.is_empty() && !w.is_ours(a).await {
            let r = w.sleep(sid).await;
            app.log.add("keep.restored", Some(sid), json!({ "pane": a.pane, "closed": r.is_ok(), "error": r.as_ref().err() }));
            if r.is_ok() {
                (k.pane, k.hsession) = (None, Some(a.hsession.clone()));
                return wake(app, w, now, id, k, &a.hsession).await;
            }
        }
        (k.pane, k.hsession, k.generation) = (Some(a.pane.clone()), Some(a.hsession.clone()), g);
        (k.tries, k.waking_since) = (Some(vec![]), None);
        mark(k, now, "awake", format!("awake in herdr {} {}", a.hsession, a.pane));
        // one that works, or that waits for a person, does not fall asleep over it
        let Some(quiet) = k.quiet_min.filter(|_| a.status != "working" && a.status != "blocked") else { return };
        let cwd = k.cwd.clone().or_else(|| a.cwd.clone()).unwrap_or_default();
        if w.quiet_ms(sid, &cwd).await.is_none_or(|q| q <= quiet.saturating_mul(MIN)) {
            return;
        }
        let r = w.sleep(sid).await;
        app.log.add(
            "keep.sleep",
            Some(sid),
            json!({ "why": "quiet", "quietMin": quiet, "member": named, "ok": r.is_ok(), "error": r.as_ref().err() }),
        );
        if r.is_ok() {
            let then = if member.is_some() { "Wake or Start team brings it back" } else { "wakes for each message now" };
            if member.is_none() {
                k.sleep = Sleep::Adhoc;
            }
            mark(k, now, "slept", format!("fell asleep after {quiet} quiet min: {then}"));
        }
        return;
    }
    // a member somebody put to sleep (or that fell asleep) stays asleep until somebody wakes it
    if member.is_some() && matches!(k.state.as_deref(), Some("stopped" | "slept")) {
        return;
    }
    let hs = k.hsession.clone().filter(|h| !h.is_empty()).unwrap_or_else(|| herdr_sdk::DEFAULT.into());
    let there = waiting.iter().any(|a| a.hsession == hs && same_folder(a));
    if there || (member.is_none() && w.starting(id).await) {
        // started, not seen with its session yet: give it time, but not for ever
        let since = *k.waking_since.get_or_insert(now);
        if now.saturating_sub(since) > WAKE_TIMEOUT {
            let pane = k.pane.as_ref().map(|p| format!(" {p}")).unwrap_or_default();
            mark(k, now, "failed", format!("its pane did not show the session within 3 min: look at herdr {hs}{pane}"));
        } else {
            mark(k, now, "waking", format!("waking in herdr {hs}"));
        }
        return;
    }
    let Some(g) = w.generation(&hs).await else {
        // three times and no more: where there is no herdr, it is not looked for every 30 s for ever
        if k.state.as_deref() == Some("failed") && !may_try(k, now) {
            return;
        }
        let up = w.ensure_herdr(&hs).await;
        app.log.add("keep.herdr", Some(id), json!({ "hsession": hs, "started": up }));
        if up {
            mark(k, now, "waking", format!("started herdr {hs}; waking soon"));
        } else {
            k.tries.get_or_insert_default().push(now);
            mark(k, now, "failed", format!("herdr {hs} did not start"));
        }
        return;
    };
    if k.note.as_deref().is_some_and(|n| n.ends_with("did not start")) {
        // herdr is there now: those tries were for herdr, not for this session
        k.tries = Some(vec![]);
    }
    if g.age_ms < RESTORE_GRACE {
        return mark(k, now, "waking", format!("herdr {hs} just started: letting it restore its panes first"));
    }
    // gone while the same herdr server kept running: somebody closed its pane or ended the program there. That is a person
    // putting it to sleep, so it is not woken again until somebody wakes it
    if k.state.as_deref() == Some("awake") && k.generation.as_ref() == Some(&g.id) {
        let pane = k.pane.clone().unwrap_or_default();
        app.log.add("keep.stopped", Some(id), json!({ "hsession": hs, "pane": pane, "member": named }));
        let then = if member.is_some() {
            "asleep until someone wakes it (Wake, or Start team)"
        } else {
            k.sleep = Sleep::Adhoc;
            "asleep, wakes for each message (Wake keeps it awake again)"
        };
        return mark(k, now, "stopped", format!("its pane {pane} was closed in herdr: {then}"));
    }
    if k.state.as_deref() == Some("failed") && k.tries.as_ref().is_some_and(|t| t.len() >= TRIES) {
        return; // until somebody presses Wake again
    }
    if !may_try(k, now) {
        let why = k.note.clone().unwrap_or_default();
        return mark(k, now, "failed", format!("3 wakes in 15 min did not hold: {why}").trim().to_string());
    }
    wake(app, w, now, id, k, &hs).await;
}

async fn wake(app: &App, w: &dyn World, now: u64, id: &str, k: &mut Keep, hs: &str) {
    let member = k.member.clone();
    let named = member.as_ref().map(|m| m.name.clone());
    k.tries.get_or_insert_default().push(now);
    k.waking_since = Some(now);
    // its old pane again when herdr brought it back
    let r = match &member {
        Some(m) => w.wake_member(m, k.pane.as_deref()).await,
        None => w.wake(id, hs, k.pane.as_deref()).await,
    };
    let said: Value = match &r {
        Ok(o) => json!({ "ok": true, "pane": o.pane, "hsession": hs, "member": named }),
        Err(e) => json!({ "ok": false, "error": e, "hsession": hs, "member": named }),
    };
    app.log.add("keep.wake", member.is_none().then_some(id), said);
    match r {
        Ok(o) => {
            let why = if member.is_some() { "its team file says long run" } else { "its pane was gone after a restart" };
            let at = o.hsession.unwrap_or_else(|| hs.into());
            mark(k, now, "waking", format!("woken again in herdr {at} {} ({why})", o.pane.as_deref().unwrap_or_default()));
            k.hsession = Some(at);
            k.pane = o.pane.or(k.pane.take());
        }
        Err(e) => mark(k, now, "waking", format!("wake failed: {e}")),
    }
}

/// Fewer than three tries in the last 15 minutes? Older ones are forgotten.
fn may_try(k: &mut Keep, now: u64) -> bool {
    let t = k.tries.get_or_insert_default();
    t.retain(|t| now.saturating_sub(*t) < TRIES_IN);
    t.len() < TRIES
}

fn slash(p: &str) -> &str {
    p.trim_end_matches('/')
}

// ── the real one ─────────────────────────────────────────────────────────────────────────────────────────────────────

/// Keep them awake until the server stops: a pass soon after the start, then every 30 s.
pub fn start(app: &Arc<App>) {
    if !app.settings.keeper {
        return;
    }
    let app = app.clone();
    tokio::spawn(async move {
        let closing = app.closing.clone();
        let mut clock = tokio::time::interval_at(tokio::time::Instant::now() + FIRST, EVERY);
        // a pass that took long is not made up for
        clock.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                () = closing.cancelled() => return,
                _ = clock.tick() => {
                    let real = Real(app.clone());
                    // in a task of its own: a pass that breaks is not the end of the keeper
                    if let Err(e) = tokio::spawn(async move { tick(&real.0, &real).await }).await {
                        app.log.add("keep.error", None, json!({ "error": e.to_string() }));
                    }
                }
            }
        }
    });
}

struct Real(Arc<App>);

/// `<inode>:<ms>` of the session's socket, as the Bun server wrote it.
pub async fn generation(app: &App, hsession: &str) -> Option<Generation> {
    let herdr = panes::client(app, hsession).ok()?;
    if !herdr.is_running().await {
        return None;
    }
    let m = std::fs::metadata(herdr.socket()).ok()?;
    let changed = (m.ctime() * 1000 + m.ctime_nsec() / 1_000_000).max(0) as u64;
    Some(Generation { id: format!("{}:{changed}", m.ino()), age_ms: now_ms().saturating_sub(changed) })
}

#[async_trait]
impl World for Real {
    fn now(&self) -> u64 {
        now_ms()
    }
    async fn agents(&self) -> Vec<LiveAgent> {
        panes::agents(&self.0, true).await
    }
    async fn waiting(&self) -> Vec<LiveAgent> {
        panes::invalidate(&self.0);
        panes::waiting(&self.0).await
    }
    async fn starting(&self, id: &str) -> bool {
        live::waking_in(&self.0, id).await.is_some()
    }
    async fn wake(&self, id: &str, hsession: &str, pane: Option<&str>) -> Result<Woke, String> {
        let how = Wake { hsession: Some(hsession.into()), pane: pane.map(String::from), ..Default::default() };
        let held = live::hold(&self.0, id).await;
        // the pass began a while ago: somebody may have put it to sleep since
        if keep::of(&self.0, id).is_none_or(|k| k.sleep != Sleep::Longrun) {
            return Err("it is no long run any more".into());
        }
        let w = held.wake(how).await.map_err(|e| e.message)?;
        Ok(Woke { hsession: Some(w.hsession), pane: Some(w.pane) })
    }
    async fn sleep(&self, id: &str) -> Result<(), String> {
        live::sleep(&self.0, id).await.map(drop).map_err(|e| e.message)
    }
    async fn ensure_herdr(&self, hsession: &str) -> bool {
        panes::ensure_session(&self.0, hsession).await
    }
    async fn generation(&self, hsession: &str) -> Option<Generation> {
        generation(&self.0, hsession).await
    }
    async fn is_ours(&self, a: &LiveAgent) -> bool {
        let Ok(herdr) = panes::client(&self.0, &a.hsession) else { return true };
        // one that cannot be looked at is left alone
        let Ok(r) = herdr.running(&a.pane).await else { return true };
        r.programs.iter().filter_map(|p| p.argv.as_ref()).any(|argv| live::says_permission(argv))
    }
    async fn quiet_ms(&self, id: &str, _cwd: &str) -> Option<u64> {
        Some(now_ms().saturating_sub(live::last_written(&self.0, id).await?))
    }
    async fn members(&self) -> Vec<LongMember> {
        let app = self.0.clone();
        tokio::task::spawn_blocking(move || long_members(&app)).await.unwrap_or_default()
    }
    /// Through the team page's own route, so a member starts here exactly as Wake starts it: its herdr session, its key, its
    /// newest talk.
    async fn wake_member(&self, m: &Member, pane: Option<&str>) -> Result<Woke, String> {
        let mut url = url::Url::parse(&self.0.own_url()).map_err(|e| e.to_string())?;
        if let Ok(mut p) = url.path_segments_mut() {
            p.extend(["api", "workspaces", &m.ws, "bots", &m.bot, "wake"]);
        }
        url.query_pairs_mut().append_pair("by", "keeper").extend_pairs(pane.map(|p| ("pane", p)));
        // our own address: never through a proxy of the environment
        let http = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(120)).build().map_err(|e| e.to_string())?;
        let r = http.post(url).send().await.map_err(|e| e.without_url().to_string())?;
        let status = r.status();
        let v: Value = r.json().await.unwrap_or_default();
        let s = |k: &str| v[k].as_str().filter(|s| !s.is_empty()).map(String::from);
        // started (a pane came back) or running in its folder already: both hold
        if status.is_success() && (s("pane").is_some() || v["awake"] == true) {
            return Ok(Woke { hsession: s("herdr"), pane: s("pane") });
        }
        Err(s("error").or_else(|| s("did")).unwrap_or_else(|| format!("HTTP {}", status.as_u16())))
    }
}

/// The long-run members of this machine's teams. One folder, one entry, even when two teams list it.
fn long_members(app: &App) -> Vec<LongMember> {
    let mut out: Vec<LongMember> = vec![];
    for w in store::all(app) {
        for b in w.bots {
            let here = b.machine.as_deref().is_none_or(|m| m.is_empty() || m.eq_ignore_ascii_case(&app.settings.machine));
            if b.sleep != Some(Sleep::Longrun) || !here || out.iter().any(|m| m.cwd == b.cwd) {
                continue;
            }
            out.push(LongMember {
                key: keep::member_key(&w.id, &b.id),
                // where waking it from the team page puts it
                hsession: team_control::session_of(&w.id, &b),
                member: Member { ws: w.id.clone(), bot: b.id, name: b.name },
                cwd: b.cwd,
                quiet_min: b.quiet_min,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    const ID: &str = "11111111-2222-3333-4444-555555555555";
    const START: u64 = 1_800_000_000_000;

    /// herdr and the clock, played.
    struct Fake {
        now: AtomicU64,
        agents: Vec<LiveAgent>,
        waiting: Vec<LiveAgent>,
        starting: bool,
        generation: Mutex<Option<Generation>>,
        quiet: u64,
        restored: bool,
        members: Vec<LongMember>,
        no: Option<&'static str>,
        herdr_starts: bool,
        /// what a person does while the pass runs
        meanwhile: Option<Box<dyn Fn() + Send + Sync>>,
        calls: Mutex<Vec<String>>,
    }
    impl Default for Fake {
        fn default() -> Self {
            Self {
                now: AtomicU64::new(START),
                agents: vec![],
                waiting: vec![],
                starting: false,
                generation: Mutex::new(Some(Generation { id: "g1".into(), age_ms: 10 * MIN })),
                quiet: 0,
                restored: false,
                members: vec![],
                no: None,
                herdr_starts: true,
                meanwhile: None,
                calls: Mutex::default(),
            }
        }
    }
    impl Fake {
        fn call(&self, s: String) {
            self.calls.lock().unwrap().push(s);
        }
        fn calls(&self) -> Vec<String> {
            std::mem::take(&mut *self.calls.lock().unwrap())
        }
        fn later(&self, ms: u64) {
            self.now.fetch_add(ms, Ordering::Relaxed);
        }
        fn herdr(&self, id: &str, age_ms: u64) {
            *self.generation.lock().unwrap() = Some(Generation { id: id.into(), age_ms });
        }
    }
    #[async_trait]
    impl World for Fake {
        fn now(&self) -> u64 {
            self.now.load(Ordering::Relaxed)
        }
        async fn agents(&self) -> Vec<LiveAgent> {
            self.agents.clone()
        }
        async fn waiting(&self) -> Vec<LiveAgent> {
            self.waiting.clone()
        }
        async fn starting(&self, _: &str) -> bool {
            self.starting
        }
        async fn wake(&self, id: &str, hs: &str, pane: Option<&str>) -> Result<Woke, String> {
            self.call(format!("wake {} {hs} {}", &id[..4], pane.unwrap_or("-")));
            if let Some(f) = &self.meanwhile {
                f();
            }
            match self.no {
                Some(e) => Err(e.into()),
                None => Ok(Woke { hsession: Some(hs.into()), pane: Some(pane.unwrap_or("w2:p1").into()) }),
            }
        }
        async fn sleep(&self, id: &str) -> Result<(), String> {
            self.call(format!("sleep {}", &id[..4]));
            Ok(())
        }
        async fn ensure_herdr(&self, hs: &str) -> bool {
            self.call(format!("herdr {hs}"));
            self.herdr_starts
        }
        async fn generation(&self, _: &str) -> Option<Generation> {
            self.generation.lock().unwrap().clone()
        }
        async fn is_ours(&self, _: &LiveAgent) -> bool {
            !self.restored
        }
        async fn quiet_ms(&self, _: &str, _: &str) -> Option<u64> {
            Some(self.quiet)
        }
        async fn members(&self) -> Vec<LongMember> {
            self.members.clone()
        }
        async fn wake_member(&self, m: &Member, pane: Option<&str>) -> Result<Woke, String> {
            self.call(format!("member {}/{} {}", m.ws, m.bot, pane.unwrap_or("-")));
            Ok(Woke { hsession: None, pane: Some(pane.unwrap_or("w9:p1").into()) })
        }
    }

    fn agent(status: &str) -> LiveAgent {
        LiveAgent {
            session_id: ID.into(),
            pane: "w1:p1".into(),
            hsession: "default".into(),
            status: status.into(),
            cwd: Some("/home/ann".into()),
            ..Default::default()
        }
    }
    fn long() -> Keep {
        Keep { sleep: Sleep::Longrun, cwd: Some("/home/ann".into()), ..Default::default() }
    }
    fn was_awake(generation: &str) -> Keep {
        Keep {
            state: Some("awake".into()),
            pane: Some("w1:p1".into()),
            hsession: Some("default".into()),
            generation: Some(generation.into()),
            ..long()
        }
    }
    fn state(app: &App, id: &str) -> String {
        keep::of(app, id).and_then(|k| k.state).unwrap_or_default()
    }
    async fn pass(app: &App, w: Fake) -> Vec<String> {
        tick(app, &w).await;
        w.calls()
    }

    #[tokio::test]
    async fn awake_and_after_a_restart() {
        let (app, _d) = App::for_test();
        keep::set(&app, ID, Some(long())).unwrap();
        assert!(pass(&app, Fake { agents: vec![agent("idle")], ..Default::default() }).await.is_empty());
        let k = keep::of(&app, ID).unwrap();
        assert_eq!((k.state.as_deref(), k.pane.as_deref(), k.generation.as_deref()), (Some("awake"), Some("w1:p1"), Some("g1")));
        assert_eq!(k.at.as_deref(), Some("2027-01-15T08:00:00.000Z"));

        // herdr runs, but it is another run of it: woken again, in its old pane
        keep::set(&app, ID, Some(was_awake("old"))).unwrap();
        assert_eq!(pass(&app, Fake::default()).await, ["wake 1111 default w1:p1"]);
        assert_eq!(state(&app, ID), "waking");

        // its pane was closed while the same herdr kept running: a person did that
        keep::set(&app, ID, Some(was_awake("g1"))).unwrap();
        assert!(pass(&app, Fake::default()).await.is_empty());
        let k = keep::of(&app, ID).unwrap();
        assert_eq!((k.sleep, k.state.as_deref()), (Sleep::Adhoc, Some("stopped")));
        assert!(pass(&app, Fake::default()).await.is_empty(), "and it stays closed");
    }

    #[tokio::test]
    async fn the_machine_starts_again() {
        let (app, _d) = App::for_test();
        keep::set(&app, ID, Some(was_awake("old"))).unwrap();
        let w = Fake { generation: Mutex::new(None), ..Default::default() };
        tick(&app, &w).await;
        assert_eq!(w.calls(), ["herdr default"]);
        // herdr gets a minute to bring its own panes back
        w.herdr("g2", 5_000);
        w.later(30_000);
        tick(&app, &w).await;
        assert!(w.calls().is_empty() && state(&app, ID) == "waking");
        w.herdr("g2", 65_000);
        w.later(60_000);
        tick(&app, &w).await;
        assert_eq!(w.calls(), ["wake 1111 default w1:p1"]);
    }

    #[tokio::test]
    async fn one_that_herdr_brought_back_by_itself() {
        let (app, _d) = App::for_test();
        let back = |status: &str| Fake { restored: true, agents: vec![agent(status)], ..Default::default() };
        // it has no key and asks nobody: closed, and opened as we do it
        keep::set(&app, ID, Some(was_awake("old"))).unwrap();
        assert_eq!(pass(&app, back("idle")).await, ["sleep 1111", "wake 1111 default -"]);
        let k = keep::of(&app, ID).unwrap();
        assert_eq!((k.state.as_deref(), k.waking_since), (Some("waking"), Some(START)));
        // the new one is ours, whatever it looks like: never again and again
        assert!(pass(&app, back("idle")).await.is_empty() && state(&app, ID) == "awake");
        // one that works is not interrupted; one of the same herdr was started by a person
        keep::set(&app, ID, Some(was_awake("old"))).unwrap();
        assert!(pass(&app, back("working")).await.is_empty());
        keep::set(&app, ID, Some(was_awake("g1"))).unwrap();
        assert!(pass(&app, back("idle")).await.is_empty());
    }

    #[tokio::test]
    async fn one_that_starts_is_waited_for() {
        let (app, _d) = App::for_test();
        let none = LiveAgent { session_id: String::new(), ..agent("idle") };
        for w in [Fake { waiting: vec![none], ..Default::default() }, Fake { starting: true, ..Default::default() }] {
            keep::set(&app, ID, Some(was_awake("old"))).unwrap();
            tick(&app, &w).await;
            w.later(2 * MIN);
            tick(&app, &w).await;
            assert_eq!(state(&app, ID), "waking");
            w.later(MIN + 1);
            tick(&app, &w).await;
            assert!(w.calls().is_empty(), "never a second one beside it");
            assert_eq!(state(&app, ID), "failed");
            assert!(keep::of(&app, ID).unwrap().note.unwrap().contains("within 3 min: look at herdr default w1:p1"));
        }
    }

    #[tokio::test]
    async fn three_wakes_that_do_not_hold() {
        let (app, _d) = App::for_test();
        keep::set(&app, ID, Some(was_awake("old"))).unwrap();
        let w = Fake { no: Some("no such session"), ..Default::default() };
        for _ in 0..5 {
            tick(&app, &w).await;
            w.later(30_000);
        }
        assert_eq!(w.calls().len(), 3);
        assert_eq!(state(&app, ID), "failed");
        assert_eq!(keep::of(&app, ID).unwrap().note.unwrap(), "3 wakes in 15 min did not hold: wake failed: no such session");
        // not after an hour either: only when somebody wakes it (the route forgets the tries)
        w.later(60 * MIN);
        tick(&app, &w).await;
        assert!(w.calls().is_empty());
        // far apart they are three first tries
        keep::set(&app, ID, Some(was_awake("old"))).unwrap();
        for _ in 0..5 {
            tick(&app, &w).await;
            w.later(8 * MIN);
        }
        assert_eq!(w.calls().len(), 5);
    }

    #[tokio::test]
    async fn where_there_is_no_herdr() {
        let (app, _d) = App::for_test();
        keep::set(&app, ID, Some(was_awake("old"))).unwrap();
        let w = Fake { generation: Mutex::new(None), herdr_starts: false, ..Default::default() };
        for _ in 0..10 {
            tick(&app, &w).await;
            w.later(30_000);
        }
        assert_eq!(w.calls(), ["herdr default"; 3], "not every 30 s");
        assert_eq!(
            (state(&app, ID).as_str(), keep::of(&app, ID).unwrap().note.unwrap().as_str()),
            ("failed", "herdr default did not start")
        );
        w.later(15 * MIN);
        tick(&app, &w).await;
        assert_eq!(w.calls().len(), 1, "but again after a while: herdr may be there by now");
        for _ in 0..4 {
            tick(&app, &w).await;
        }
        w.calls();
        w.herdr("g2", 10 * MIN);
        tick(&app, &w).await;
        assert_eq!(w.calls(), ["wake 1111 default w1:p1"]);
    }

    #[tokio::test]
    async fn it_falls_asleep_when_it_is_quiet() {
        let (app, _d) = App::for_test();
        let quiet = Keep { quiet_min: Some(60), ..long() };
        for (status, ms, sleeps) in [("working", 120, false), ("blocked", 120, false), ("idle", 60, false), ("idle", 61, true)] {
            keep::set(&app, ID, Some(quiet.clone())).unwrap();
            let calls = pass(&app, Fake { agents: vec![agent(status)], quiet: ms * MIN, ..Default::default() }).await;
            assert_eq!(calls.len(), usize::from(sleeps), "{status} {ms}");
        }
        // more minutes than there are ms: never
        let long = Keep { quiet_min: Some(u64::MAX), ..long() };
        keep::set(&app, "22222222-2222-3333-4444-555555555555", Some(long)).unwrap();
        let other = LiveAgent { session_id: "22222222-2222-3333-4444-555555555555".into(), ..agent("idle") };
        assert!(pass(&app, Fake { agents: vec![other], quiet: 61 * MIN, ..Default::default() }).await.is_empty());
        let k = keep::of(&app, ID).unwrap();
        assert_eq!((k.sleep, k.state.as_deref()), (Sleep::Adhoc, Some("slept")));
    }

    #[tokio::test]
    async fn a_choice_made_while_a_pass_runs_wins() {
        let (app, _d) = App::for_test();
        keep::set(&app, ID, Some(was_awake("old"))).unwrap();
        let a = app.clone();
        let short = move || drop(keep::set(&a, ID, Some(Keep { sleep: Sleep::Short, ..Default::default() })));
        pass(&app, Fake { meanwhile: Some(Box::new(short)), ..Default::default() }).await;
        assert_eq!(keep::of(&app, ID).unwrap().sleep, Sleep::Short);
        // and one that was not there when the pass began is not lost
        let other = "22222222-2222-3333-4444-555555555555";
        keep::set(&app, ID, Some(was_awake("old"))).unwrap();
        let a = app.clone();
        let more = move || drop(keep::set(&a, other, Some(Keep::default())));
        pass(&app, Fake { meanwhile: Some(Box::new(more)), ..Default::default() }).await;
        assert!(keep::of(&app, other).is_some() && state(&app, ID) == "waking");
    }

    #[tokio::test]
    async fn team_members() {
        let (app, _d) = App::for_test();
        let key = keep::member_key("demo-team", "alpha");
        let m = LongMember {
            key: key.clone(),
            member: Member { ws: "demo-team".into(), bot: "alpha".into(), name: "ปราชญ์".into() },
            cwd: "/bots/alpha".into(),
            hsession: "demo".into(),
            quiet_min: Some(60),
        };
        let with = |agents: Vec<LiveAgent>| Fake { members: vec![m.clone()], agents, ..Default::default() };
        // an entry of its own, woken through its team
        assert_eq!(pass(&app, with(vec![])).await, ["member demo-team/alpha -"]);
        let k = keep::of(&app, &key).unwrap();
        assert_eq!((k.state.as_deref(), k.cwd.as_deref(), k.hsession.as_deref()), (Some("waking"), Some("/bots/alpha"), Some("demo")));
        // awake when an engine runs in its folder, whatever its session
        let there = LiveAgent { cwd: Some("/bots/alpha/".into()), hsession: "demo".into(), pane: "w5:p1".into(), ..agent("idle") };
        assert!(pass(&app, with(vec![there.clone()])).await.is_empty());
        assert_eq!(state(&app, &key), "awake");
        // after a restart: in its pane
        let restarted = Fake { generation: Mutex::new(Some(Generation { id: "g2".into(), age_ms: 10 * MIN })), ..with(vec![]) };
        assert_eq!(pass(&app, restarted).await, ["member demo-team/alpha w5:p1"]);
        // its quiet time: asleep, and still a long run in its file; also after the next restart
        assert_eq!(pass(&app, Fake { quiet: 61 * MIN, ..with(vec![there]) }).await, ["sleep 1111"]);
        assert_eq!((state(&app, &key).as_str(), keep::of(&app, &key).unwrap().sleep), ("slept", Sleep::Longrun));
        assert!(
            pass(&app, Fake { generation: Mutex::new(Some(Generation { id: "g3".into(), age_ms: 10 * MIN })), ..with(vec![]) })
                .await
                .is_empty()
        );
        // its file says so no longer: the entry goes, a session's own choice stays
        keep::set(&app, ID, Some(Keep { sleep: Sleep::Short, ..Default::default() })).unwrap();
        assert!(pass(&app, Fake::default()).await.is_empty());
        assert!(keep::of(&app, &key).is_none() && keep::of(&app, ID).is_some());
    }

    #[test]
    fn who_is_a_long_run_here() {
        use crate::workspaces::store::{Workspace, WsBot};
        let (app, _d) = App::for_test();
        let bot = |id: &str, machine: Option<&str>, cwd: &str, sleep| WsBot {
            id: id.into(),
            name: id.into(),
            machine: machine.map(String::from),
            cwd: cwd.into(),
            sleep: Some(sleep),
            ..Default::default()
        };
        let bots = vec![
            bot("a", None, "/a", Sleep::Longrun),
            bot("b", Some("TestBox"), "/b", Sleep::Longrun),
            bot("c", Some("elsewhere"), "/c", Sleep::Longrun),
            bot("d", None, "/d", Sleep::Short),
            bot("e", None, "/a", Sleep::Longrun),
        ];
        store::save(&app, &Workspace { id: "t".into(), name: "T".into(), bots, ..Default::default() }).unwrap();
        let m = long_members(&app);
        assert_eq!(m.iter().map(|m| m.key.as_str()).collect::<Vec<_>>(), ["member:t/a", "member:t/b"]);
        assert_eq!(m[0].hsession, "t", "in a herdr session of the team's own name, as its page opens it");
    }
}
