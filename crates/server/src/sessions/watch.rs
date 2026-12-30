//! What changes on its own, outside our own calls, told on the bus:
//!
//! - **transcripts**: the system tells which files under `~/.purrbot/projects` were written. They are gathered for half a
//!   second, those rows of the list are read again, and one `sessions.changed` names them. Where the system cannot watch
//!   (too many folders for inotify), every transcript is looked at every few seconds instead.
//! - **herdr's panes**: looked at every 3 s, only while somebody listens: one look for all pages instead of one each.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use notify::{EventKind, RecursiveMode, Watcher};
use serde_json::json;
use tokio::sync::mpsc;
use tokio::time::{MissedTickBehavior, interval, sleep};

use super::index;
use crate::App;
use crate::core::bus::BusEvent;
use crate::herdr::panes;

const GATHER: Duration = Duration::from_millis(500);
const LOOK: Duration = Duration::from_secs(5);
const PANES: Duration = Duration::from_secs(3);

/// Start watching, until the server closes.
pub fn start(app: &Arc<App>) {
    if !app.settings.watch {
        return;
    }
    let (a, b) = (app.clone(), app.clone());
    tokio::spawn(async move {
        let closing = a.closing.clone();
        tokio::select! { _ = closing.cancelled() => {}, _ = transcripts(a) => {} }
    });
    tokio::spawn(async move {
        let closing = b.closing.clone();
        tokio::select! { _ = closing.cancelled() => {}, _ = agents(b) => {} }
    });
}

/// The session a changed path is about: `<projects>/<folder>/<session>.jsonl`, nothing deeper.
fn id_of(root: &Path, path: &Path) -> Option<String> {
    let mut parts = path.strip_prefix(root).ok()?.components();
    let (_folder, file, None) = (parts.next()?, parts.next()?, parts.next()) else { return None };
    let id = Path::new(file.as_os_str()).file_stem().and_then(OsStr::to_str)?;
    (path.extension()? == "jsonl" && purr_engine::is_session_id(id)).then(|| id.to_string())
}

#[derive(Default)]
struct Gathered {
    ids: BTreeSet<String>,
    /// new folders: what was written in them before the system watched them, too
    folders: BTreeSet<PathBuf>,
    /// events were lost: look at everything
    all: bool,
    broken: Option<String>,
}

impl Gathered {
    fn add(&mut self, root: &Path, e: notify::Result<notify::Event>) {
        let e = match e {
            Ok(e) => e,
            Err(e) => return self.broken = Some(e.to_string()),
        };
        self.all |= e.need_rescan();
        // our own reading is an event as well
        if matches!(e.kind, EventKind::Access(_)) {
            return;
        }
        for p in e.paths {
            if let Some(id) = id_of(root, &p) {
                self.ids.insert(id);
            } else if p.parent() == Some(root) {
                self.folders.insert(p);
            }
        }
    }
    fn is_empty(&self) -> bool {
        self.ids.is_empty() && self.folders.is_empty() && !self.all && self.broken.is_none()
    }
}

async fn transcripts(app: Arc<App>) {
    let root = index::root(&app);
    let made = index::off(&app, {
        let root = root.clone();
        move |_| std::fs::create_dir_all(&root).and_then(|()| std::fs::canonicalize(&root)).ok()
    });
    let root = made.await.unwrap_or(root);
    let why = watched(&app, &root).await;
    app.log.add("sessions.not-watched", None, json!({ "message": why, "looksEverySec": LOOK.as_secs() }));
    app.sessions.index.set_watched(false);
    let mut tick = interval(LOOK);
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        if app.bus.listening() > 0 {
            tell(&app, index::look_everywhere(&app).await);
        }
    }
}

// runs as long as the system tells what changes; why it does not (any more)
async fn watched(app: &Arc<App>, root: &Path) -> String {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let at = root.to_path_buf();
    // it walks every folder: off the async threads. The watcher ends when it is dropped
    let w = tokio::task::spawn_blocking(move || {
        let mut w = notify::recommended_watcher(move |e| drop(tx.send(e)))?;
        w.watch(&at, RecursiveMode::Recursive)?;
        notify::Result::Ok(w)
    });
    let _w = match w.await {
        Ok(Ok(w)) => w,
        Ok(Err(e)) => return e.to_string(),
        Err(e) => return e.to_string(),
    };
    app.sessions.index.set_watched(true);
    // the list is there before the first page asks, and holds what was written before the watch began
    index::rebuild(app).await;
    while let Some(e) = rx.recv().await {
        let mut g = Gathered::default();
        g.add(root, e);
        if g.is_empty() {
            continue;
        }
        sleep(GATHER).await;
        while let Ok(e) = rx.try_recv() {
            g.add(root, e);
        }
        if let Some(why) = g.broken {
            return why;
        }
        if g.all {
            g.ids.extend(index::look_everywhere(app).await);
        }
        let folders = g.folders;
        let new = index::off(app, move |_| {
            let files = folders.iter().filter_map(|d| std::fs::read_dir(d).ok()).flatten().flatten().map(|e| e.path());
            files
                .filter_map(|f| Some(f.file_name()?.to_str()?.strip_suffix(".jsonl")?.to_string()))
                .filter(|id| purr_engine::is_session_id(id))
                .collect::<Vec<_>>()
        });
        g.ids.extend(new.await);
        let ids: Vec<String> = g.ids.into_iter().collect();
        index::touch(app, ids.clone()).await;
        // also those that did not change now: somebody read them between the writing and this
        tell(app, ids);
    }
    "the watcher ended".into()
}

fn tell(app: &App, ids: Vec<String>) {
    if !ids.is_empty() {
        app.bus.emit(BusEvent::Sessions { ids });
    }
}

type Panes = BTreeMap<(String, String), (String, String)>;

// the sessions whose pane appeared, went, or changed its status or its session; `None`: all as it was
fn moved(last: &Panes, now: &Panes) -> Option<Vec<String>> {
    let keys: BTreeSet<_> = last.keys().chain(now.keys()).collect();
    let changed: Vec<_> = keys.into_iter().filter(|k| last.get(*k) != now.get(*k)).collect();
    let ids: BTreeSet<String> =
        changed.iter().flat_map(|k| [last.get(*k), now.get(*k)]).flatten().map(|(_, id)| id.clone()).filter(|id| !id.is_empty()).collect();
    (!changed.is_empty()).then(|| ids.into_iter().collect())
}

async fn agents(app: Arc<App>) {
    let mut last: Option<Panes> = None;
    let mut tick = interval(PANES);
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        if app.bus.listening() == 0 {
            continue;
        }
        let now: Panes = panes::agents(&app, false).await.into_iter().map(|a| ((a.hsession, a.pane), (a.status, a.session_id))).collect();
        if let Some(ids) = last.as_ref().and_then(|l| moved(l, &now)) {
            app.bus.emit(BusEvent::Agents { ids });
        }
        last = Some(now);
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::*;
    use crate::Settings;
    use tokio::time::timeout;

    #[test]
    fn a_path_names_a_session_or_nothing() {
        let r = Path::new("/p");
        assert_eq!(id_of(r, Path::new(&format!("/p/-x-demo/{}.jsonl", id(1)))), Some(id(1)));
        for no in [
            "/p/-x-demo/index.jsonl".to_string(),
            format!("/p/{}.jsonl", id(1)),
            format!("/p/-x/{}/sub/{}.jsonl", id(1), id(2)),
            format!("/p/-x/.{}.tmp", id(1)),
            "/q".into(),
        ] {
            assert_eq!(id_of(r, Path::new(&no)), None, "{no}");
        }
    }

    #[test]
    fn panes_that_moved() {
        let p = |pane: &str, status: &str, id: &str| ((String::from("default"), pane.to_string()), (status.to_string(), id.to_string()));
        let a = Panes::from([p("w1:p1", "idle", "s1"), p("w1:p2", "idle", "")]);
        assert_eq!(moved(&a, &a.clone()), None);
        assert_eq!(moved(&a, &Panes::from([p("w1:p1", "working", "s2"), p("w1:p2", "idle", "")])), Some(vec!["s1".into(), "s2".into()]));
        assert_eq!(moved(&a, &Panes::from([p("w1:p1", "idle", "s1")])), Some(vec![]));
    }

    #[tokio::test]
    async fn writes_are_gathered_the_list_is_fresh_and_a_new_folder_is_not_missed() {
        let d = crate::tempdir::Dir::new();
        let app = App::new(Settings { watch: true, ..Settings::for_test(d.path()) });
        let mut rx = app.bus.subscribe();
        start(&app);
        for _ in 0..200 {
            if app.log.follow(None).0.iter().any(|e| e.kind == "sessions.read") {
                break;
            }
            sleep(Duration::from_millis(20)).await;
        }
        let f = transcript(&app, &id(1), "/x/new", "thclaws", &[user("u", "one")]);
        add(&f, &[assistant("a", "two")]);
        let e = timeout(Duration::from_secs(8), rx.recv()).await.unwrap().unwrap();
        assert_eq!(e, BusEvent::Sessions { ids: vec![id(1)] });
        assert_eq!(index::list(&app, false).await.rows[0].first_prompt, "one");
        for n in 0..20 {
            add(&f, &[assistant(&format!("b{n}"), "more")]);
        }
        timeout(Duration::from_secs(8), rx.recv()).await.unwrap().unwrap();
        assert!(timeout(Duration::from_millis(1500), rx.recv()).await.is_err(), "reading it is no change");
        std::fs::remove_file(&f).unwrap();
        timeout(Duration::from_secs(8), rx.recv()).await.unwrap().unwrap();
        assert!(index::list(&app, false).await.rows.is_empty());
        app.closing.cancel();
    }
}
