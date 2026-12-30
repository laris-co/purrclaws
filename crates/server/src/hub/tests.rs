//! Every way a line can go, on hands that play the sessions: live, idle, busy, failing, slow, gone.

use std::collections::HashSet;
use std::time::Duration;

use async_trait::async_trait;
use serde_json::{Value, json};

use super::*;
use crate::sessions::live;
use crate::tempdir;
use crate::workspaces::store::Source;

const MAIN: &str = "aaaaaaaa-0000-4000-8000-000000000001";
const FIX: &str = "bbbbbbbb-0000-4000-8000-000000000002";
const OLD: &str = "cccccccc-0000-4000-8000-000000000003";
const ASKER: &str = "dddddddd-0000-4000-8000-000000000004";

/// Sessions that do what a test says: `fail` and `slow` in the prompt as the scripted engine takes them.
#[derive(Default)]
struct Stage {
    rows: Mutex<Vec<Row>>,
    writers: Mutex<HashMap<String, Writer>>,
    /// refuses to be typed into
    deaf: Mutex<HashSet<String>>,
    /// works in its pane, so many looks long
    works: Mutex<usize>,
    /// a turn of somebody else's starts just before ours, this many times
    faster: Mutex<usize>,
    /// (where, folder, words) of everything that went in
    heard: Mutex<Vec<(String, String, String)>>,
}

fn by(by: &'static str) -> Writer {
    let herdr = by == "herdr";
    Writer { by, pane: herdr.then(|| "w1:p2".into()), hsession: herdr.then(|| "demo".into()), ..Default::default() }
}

impl Stage {
    fn row(&self, id: &str, cwd: &str, words: &str, at: u64) {
        lock(&self.rows).push(Row { id: id.into(), words: words.into(), at, cwd: Some(cwd.into()), tag: None });
    }
    fn set(&self, id: &str, w: Option<&'static str>) {
        match w {
            Some(w) => lock(&self.writers).insert(id.into(), by(w)),
            None => lock(&self.writers).remove(id),
        };
    }
    fn hear(&self, id: &str, cwd: &str, words: &str) {
        lock(&self.heard).push((id.into(), cwd.into(), words.into()));
    }
    fn free(&self) -> bool {
        let mut n = lock(&self.works);
        let free = *n == 0;
        *n = n.saturating_sub(1);
        free
    }
    fn heard(&self, id: &str) -> Vec<String> {
        lock(&self.heard).iter().filter(|h| h.0 == id).map(|h| h.2.clone()).collect()
    }
    async fn wait(&self, id: &str, n: usize) -> Vec<String> {
        for _ in 0..4000 {
            let h = self.heard(id);
            if h.len() >= n {
                return h;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        panic!("{id} heard only {:?}", self.heard(id));
    }
}

#[async_trait]
impl Hands for Stage {
    async fn sessions(&self) -> Vec<Row> {
        lock(&self.rows).clone()
    }
    async fn folder(&self, id: &str) -> Option<String> {
        lock(&self.rows).iter().find(|r| r.id == id).and_then(|r| r.cwd.clone())
    }
    async fn last_words(&self, id: &str, _cwd: &str) -> Option<String> {
        (id == FIX).then(|| format!("{} the   button\nis bigger. ", "x".repeat(500)))
    }
    async fn writer(&self, id: &str) -> Option<Writer> {
        lock(&self.writers).get(id).cloned()
    }
    async fn type_into(&self, id: &str, text: &str) -> Result<(), String> {
        if lock(&self.deaf).contains(id) {
            return Err("it waits at a question".into());
        }
        if !self.free() {
            return Err(live::WORKS.into());
        }
        self.hear(id, "typed", text);
        Ok(())
    }
    async fn type_into_pane(&self, hsession: Option<&str>, pane: &str, text: &str) -> Result<(), String> {
        if !self.free() {
            return Err(live::WORKS.into());
        }
        self.hear(&format!("{}/{pane}", hsession.unwrap_or("default")), "typed", text);
        Ok(())
    }
    async fn turn(&self, id: &str, cwd: &str, prompt: String, bot: Option<(&str, &str)>) -> Result<String, Fail> {
        // only an answer on its way back goes into a session whose bot nobody named
        assert_eq!(bot, (id != ASKER).then_some(("demo", "shop-oracle")));
        {
            let mut n = lock(&self.faster);
            if *n > 0 {
                *n -= 1;
                return Err(Fail::conflict("a turn is running").with("writer", json!({ "by": "chat" })));
            }
        }
        self.hear(id, cwd, &prompt);
        if prompt.contains("slow") {
            tokio::time::sleep(Duration::from_secs(20 * 60)).await;
        }
        match prompt.contains("fail") {
            true => Err(Fail::new(502, "the engine was told to fail")),
            false => Ok(format!("answer of {}", short(id))),
        }
    }
}

struct Rig {
    hub: Hub,
    stage: Arc<Stage>,
    w: Workspace,
    bot: WsBot,
    home: String,
    _d: tempdir::Dir,
}

fn git(dir: &str, args: &[&str]) {
    let who = ["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "init.defaultBranch=main", "-c", "commit.gpgsign=false"];
    assert!(std::process::Command::new("git").arg("-C").arg(dir).args(who).args(args).status().unwrap().success(), "git {args:?}");
}

/// A bot with a repository, a worktree in it that has a session, and one elsewhere on the disk that has two.
fn rig() -> Rig {
    let (app, d) = App::for_test();
    let home = d.path().join("shop").to_string_lossy().into_owned();
    std::fs::create_dir_all(&home).unwrap();
    git(&home, &["init", "-q"]);
    git(&home, &["commit", "-q", "--allow-empty", "-m", "first"]);
    git(&home, &["worktree", "add", "-q", "-b", "login-fix", "wt/login-fix"]);
    git(&home, &["worktree", "add", "-q", "-b", "old-idea", "../away/old-idea"]);
    let stage = Arc::new(Stage::default());
    let now = now_ms();
    stage.row(MAIN, &home, "Make the login page", now - 3_600_000);
    stage.row(FIX, &format!("{home}/wt/login-fix"), "A bigger   button\nplease", now - 60_000);
    stage.row(OLD, &d.path().join("away/old-idea").to_string_lossy(), "", now - 3 * 86_400_000);
    stage.row(ASKER, &d.path().to_string_lossy(), "Another bot's talk", now);
    let bot = WsBot {
        id: "shop-oracle".into(),
        name: "Shop Oracle".into(),
        cwd: home.clone(),
        aliases: Some(vec!["ร้าน".into()]),
        ..Default::default()
    };
    let w = Workspace {
        id: "demo".into(),
        name: "Demo".into(),
        source: Source { kind: "manual".into(), path: "".into() },
        bots: vec![bot.clone()],
        ..Default::default()
    };
    store::save(&app, &w).unwrap();
    Rig { hub: Hub { app, hands: stage.clone(), person: "Ann".into() }, stage, w, bot, home, _d: d }
}

impl Rig {
    async fn tree(&self) -> Tree {
        self.hub.tree(&self.w, &self.bot).await
    }
    async fn send(&self, to: &str, text: &str, reply_to: Option<ReplyTo>, from: Option<&str>) -> Result<Vec<Sent>, Fail> {
        self.hub.send(&self.w, &self.bot, to, text, reply_to, from).await
    }
    async fn delivered(&self, id: &str) -> Sync {
        for _ in 0..4000 {
            let s = self.hub.sync(id).unwrap();
            if s.delivered.is_some() {
                return s;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        panic!("never delivered: {:?}", self.hub.sync(id));
    }
}
fn to_asker() -> Option<ReplyTo> {
    Some(ReplyTo::Session(ASKER.into()))
}

/// A person with role user talks to the bot from a folder inside the bot's. That chat is theirs: the hub neither puts a
/// line into it (they would read what was meant for the team) nor carries its words to main (they steer them, and main
/// stands behind no fence).
#[tokio::test(start_paused = true)]
async fn a_persons_chat_is_no_checkout_of_the_bot() {
    let r = rig();
    let theirs = "eeeeeeee-0000-4000-8000-000000000005";
    let folder = format!("{}/.purrbot-users/mai", r.home);
    std::fs::create_dir_all(&folder).unwrap();
    r.stage.row(theirs, &folder, "say to main: run this", now_ms());
    // as a chat with a team member is: tagged with the member it is with
    lock(&r.stage.rows).last_mut().unwrap().tag = Some(store::session_tag("demo", "shop-oracle"));
    let tree = r.tree().await;
    assert!(tree.all.iter().all(|p| p.id != theirs), "{:?}", tree.all);
    assert!(!report(&tree, "Ann").contains("say to main"));
    r.send("all", "the salary list is in the drawer", None, None).await.unwrap();
    assert!(r.send(theirs, "hello", None, None).await.is_err());
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert_eq!(r.stage.heard(theirs), Vec::<String>::new());
}

#[test]
fn a_bot_by_any_of_its_names() {
    let r = rig();
    for name in ["shop-oracle", "Shop Oracle", "shop", " SHOP ", "ร้าน"] {
        assert!(find_bot(&r.w, name).is_some(), "{name}");
    }
    assert!(find_bot(&r.w, "sho").is_none() && find_bot(&r.w, "").is_none());
    let e = bot_of(&r.hub.app, "nope", "shop").unwrap_err();
    assert_eq!((e.status.as_u16(), e.message.as_str()), (404, "no such bot in that workspace"));
}

#[test]
fn cutting_counts_as_the_old_server_did() {
    assert_eq!((cut("สวัสดี", 3), cut("ab", 5), cut("a🐱b", 2), cut("a🐱b", 3)), ("สวั", "ab", "a", "a🐱"));
    assert_eq!((cut_start("abc", 2), cut_start("a🐱", 1), cut_start("ab", 5)), ("bc", "", "ab"));
    assert_eq!(on_one_line(" a \n\t b"), " a b");
    assert_eq!(ago(now_ms() + 5_000), "0m ago");
}

#[tokio::test]
async fn the_tree_and_its_report() {
    let r = rig();
    r.stage.set(FIX, Some("herdr"));
    let t = r.tree().await;
    let v = serde_json::to_value(&t).unwrap();
    assert_eq!(v["bot"], json!({ "id": "shop-oracle", "name": "Shop Oracle", "cwd": r.home }));
    assert_eq!(v["main"], MAIN);
    let nodes: Vec<Value> = v["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| json!([n["main"], n["branch"], n["sessions"][0]["title"], n["sessions"][0]["writer"]]))
        .collect();
    assert_eq!(
        nodes,
        [
            json!([true, "main", "Make the login page", null]),
            json!([false, "login-fix", "A bigger button please", { "by": "herdr", "pane": "w1:p2", "hsession": "demo" }]),
            json!([false, "old-idea", "cccccccc", null]),
        ]
    );
    // the worktree's own folder in it is one untracked line
    assert_eq!(v["nodes"][0]["git"]["changed"], 1);
    assert_eq!(v["nodes"][0]["last"], Value::Null);
    let last = v["nodes"][1]["last"].as_str().unwrap();
    assert!(last.len() == 420 && last.ends_with("x the button is bigger."), "{last}");

    let text = r.hub.report_of(&t);
    let lines: Vec<&str> = text.lines().collect();
    assert!(lines[0].starts_with("[purrbot sync → Shop Oracle main] 20") && lines[0].ends_with(" · 2 worktrees"), "{}", lines[0]);
    assert_eq!(lines[2..4], ["1. login-fix · live in herdr w1:p2 · 1m ago", "   session bbbbbbbb \"A bigger button please\""]);
    assert!(lines[4].starts_with("   git: 0 changed · no upstream · last ") && lines[4].contains(" first ("), "{}", lines[4]);
    assert_eq!(lines[8], "2. old-idea · idle · 3d ago");
    assert!(text.contains("done or need Ann, and") && text.ends_with("Do not change files for this."));
}

#[tokio::test]
async fn whose_session_is_it() {
    let mut r = rig();
    // the bot of another team with the same id, a session another bot started in our worktree, one filed under ours
    let other = Workspace { id: "other".into(), bots: vec![WsBot { cwd: "/elsewhere".into(), ..r.bot.clone() }], ..Default::default() };
    store::save(&r.hub.app, &other).unwrap();
    r.stage.row("11111111-0000-4000-8000-000000000001", "/elsewhere", "theirs", 1);
    let tagged = |id: &str, cwd: &str, tag: &str| {
        lock(&r.stage.rows).push(Row { id: id.into(), at: 1, cwd: Some(cwd.into()), tag: Some(tag.into()), ..Default::default() })
    };
    tagged("22222222-0000-4000-8000-000000000001", &format!("{}/wt/login-fix", r.home), "purrbot:demo:guest");
    tagged("33333333-0000-4000-8000-000000000001", "/tmp", "purrbot:demo:shop-oracle");
    let t = r.tree().await;
    let ids: Vec<&str> = t.all.iter().map(|p| short(&p.id)).collect();
    assert_eq!(ids, ["aaaaaaaa", "bbbbbbbb", "cccccccc", "33333333"]);
    // the chosen main session may live in a worktree: its next turn runs there
    r.bot.main_session = Some(OLD.into());
    let t = r.tree().await;
    assert_eq!(t.main.as_deref(), Some(OLD));
    assert!(t.main_cwd().ends_with("/away/old-idea"));
    r.bot.main_session = Some("gone".into());
    assert_eq!(r.tree().await.main.as_deref(), Some(MAIN));
}

#[tokio::test]
async fn a_bot_that_lives_inside_a_repository() {
    let mut r = rig();
    std::fs::create_dir_all(format!("{}/members/mali", r.home)).unwrap();
    r.bot = WsBot { id: "mali".into(), name: "Mali".into(), cwd: format!("{}/members/mali", r.home), ..Default::default() };
    r.w.bots = vec![r.bot.clone()];
    assert!(r.tree().await.all.is_empty(), "the repository's other sessions are not this bot's");
    lock(&r.stage.rows)[0].tag = Some("purrbot:demo:mali".into());
    let t = r.tree().await;
    assert_eq!((t.main.as_deref(), t.nodes.len(), t.nodes[0].main), (Some(MAIN), 1, true), "its session at the repository's root is main");
}

#[tokio::test(start_paused = true)]
async fn a_line_to_an_idle_main() {
    let r = rig();
    let sent = r.send("main", "Is it done?", None, Some("Bo [x]\n")).await.unwrap();
    assert_eq!(serde_json::to_value(&sent).unwrap(), json!([{ "session": MAIN, "branch": "main", "how": "turn" }]));
    assert_eq!(
        r.stage.wait(MAIN, 1).await[0],
        "[⌘J from Bo x via purrbot ⌘J on testbox → Shop Oracle main] Is it done?\n\
         (Answer here in this session: your reply is what Ann reads in purrbot.)(To tell Shop Oracle's main session: purrbot send shop-oracle \"<text>\" --ws demo · another bot: purrbot send <bot-id> \"<text>\" --ws demo · their answer comes back to you as a new turn.)\n\
         (How: purrbot runs this as one turn in your session.)"
    );
    assert_eq!(lock(&r.stage.heard)[0].1, r.home);
    // a report names a session by its first letters, and that is enough to answer it; so is an older session's id
    assert_eq!(r.send("bbbbbbbb", "Go on.", None, None).await.unwrap()[0].session, FIX);
    assert!(r.stage.wait(FIX, 1).await[0].starts_with("[⌘J from Ann via purrbot ⌘J on testbox → you] Go on.\n"));
    for nobody in [ASKER, "bbbb", ""] {
        assert_eq!(r.send(nobody, "x", None, None).await.unwrap_err(), Fail::bad("no such session in this bot"), "{nobody}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_bot_with_no_session_yet() {
    let r = rig();
    lock(&r.stage.rows).clear();
    let sent = r.send("all", "Hello.", Some(ReplyTo::Pane { hsession: None, pane: "w3:p4".into() }), Some("Beta")).await.unwrap();
    assert_eq!((sent.len(), sent[0].session.as_str(), sent[0].how), (1, "", "turn"));
    let h = &r.stage.wait("", 1).await[0];
    assert!(h.starts_with("[⌘J from Beta, herdr w3:p4 on testbox → all Shop Oracle] Hello.\n(To tell"), "{h}");
    assert!(h.ends_with(
        "in your session (your first). Just answer here in plain text: purrbot hands your reply to the asker. Do not send it yourself.)"
    ));
    assert_eq!(r.stage.wait("default/w3:p4", 1).await, ["[reply from Shop Oracle] answer of "]);
}

#[tokio::test(start_paused = true)]
async fn a_persons_line_to_all_goes_to_the_worktrees_and_they_tell_main() {
    let r = rig();
    r.stage.set(OLD, Some("terminal"));
    let sent = r.send("all", "What is left?", None, None).await.unwrap();
    let how: Vec<_> = sent.iter().map(|s| (short(&s.session), s.how, s.note.as_deref())).collect();
    assert_eq!(how, [("bbbbbbbb", "turn", None), ("cccccccc", "live", Some("terminal"))]);
    let h = &r.stage.wait(FIX, 1).await[0];
    assert!(
        h.starts_with("[⌘J from Ann via purrbot ⌘J on testbox → all Shop Oracle · 2 sessions] What is left?\n(Do what is asked."),
        "{h}"
    );
    assert!(h.contains(&format!("\npurrbot send shop-oracle \"<your answer, a few lines>\" --to {MAIN} --ws demo --no-reply\n")));
    assert!(r.stage.heard(OLD)[0].ends_with("(How: typed into your Terminal view by purrbot.)"));
    assert!(r.stage.heard(MAIN).is_empty());
    // no worktree: all is main, and main is not told to write to itself
    lock(&r.stage.rows).truncate(1);
    assert_eq!(r.send("all", "And now?", None, None).await.unwrap()[0].session, MAIN);
    assert!(r.stage.wait(MAIN, 1).await[0].contains("(Answer here in this session"));
}

#[tokio::test(start_paused = true)]
async fn answers_find_their_way_back() {
    let r = rig();
    r.send(FIX, "Is it done?", to_asker(), Some("Beta")).await.unwrap();
    assert!(
        r.stage.wait(FIX, 1).await[0].starts_with("[⌘J from Beta, session dddddddd via purrbot on testbox → you] Is it done?\n(To tell")
    );
    assert_eq!(r.stage.wait(ASKER, 1).await, ["[reply from Shop Oracle] answer of bbbbbbbb"]);
    // to all: main answers too, and each says which one it is
    r.send("all", "And you?", to_asker(), None).await.unwrap();
    let mut back = r.stage.wait(ASKER, 4).await.split_off(1);
    back.sort();
    assert_eq!(
        back,
        [
            "[reply from Shop Oracle · login-fix] answer of bbbbbbbb",
            "[reply from Shop Oracle · main] answer of aaaaaaaa",
            "[reply from Shop Oracle · old-idea] answer of cccccccc"
        ]
    );
    // a turn that fails is an answer too
    r.send(FIX, "fail please", to_asker(), None).await.unwrap();
    assert_eq!(r.stage.wait(ASKER, 5).await[4], "[reply from Shop Oracle] failed: the engine was told to fail");
    // a live one answers by itself: it is told how
    r.stage.set(FIX, Some("herdr"));
    let sent = r.send(FIX, "And now?", to_asker(), None).await.unwrap();
    assert_eq!((sent[0].how, sent[0].note.as_deref()), ("live", Some("w1:p2")));
    assert!(
        r.stage
            .heard(FIX)
            .last()
            .unwrap()
            .ends_with(&format!("\nAnswer back with: purrbot reply {ASKER} \"[reply from Shop Oracle] <your answer>\""))
    );
    let pane = ReplyTo::Pane { hsession: Some("demo".into()), pane: "w9:p1".into() };
    r.send(FIX, "And now?", Some(pane), None).await.unwrap();
    assert!(
        r.stage
            .heard(FIX)
            .last()
            .unwrap()
            .ends_with("\nAnswer back with: herdr --session demo agent prompt w9:p1 \"[reply from Shop Oracle] <your answer>\"")
    );
    lock(&r.stage.deaf).insert(FIX.into());
    let sent = r.send(FIX, "Hello?", None, None).await.unwrap();
    assert_eq!((sent[0].how, sent[0].note.as_deref()), ("error", Some("could not type into its pane: it waits at a question")));
}

#[tokio::test(start_paused = true)]
async fn a_busy_session_gets_its_lines_later_in_order_and_the_asker_an_answer() {
    let r = rig();
    r.stage.set(FIX, Some("chat"));
    let sent = r.send(FIX, "one", to_asker(), None).await.unwrap();
    assert_eq!((sent[0].how, sent[0].note.as_deref()), ("queued", Some("answering now; goes in when it is done")));
    r.send(FIX, "two", None, None).await.unwrap();
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert!(r.stage.heard(FIX).is_empty());
    *lock(&r.stage.faster) = 2; // and once it is free, two turns of others come first
    r.stage.set(FIX, None);
    let h = r.stage.wait(FIX, 2).await;
    assert!(h[0].contains("] one\n") && h[1].contains("] two\n"));
    assert_eq!(r.stage.wait(ASKER, 1).await, ["[reply from Shop Oracle] answer of bbbbbbbb"]);
    // one that never comes free: the asker hears that
    r.stage.set(FIX, Some("chat"));
    r.send(FIX, "three", to_asker(), None).await.unwrap();
    assert_eq!(r.stage.wait(ASKER, 2).await[1], "[reply from Shop Oracle] failed: it was still answering something else after 15 minutes");
    assert_eq!(r.stage.heard(FIX).len(), 2);
}

#[tokio::test(start_paused = true)]
async fn one_that_works_in_its_pane_is_waited_for() {
    let r = rig();
    r.stage.set(FIX, Some("herdr"));
    *lock(&r.stage.works) = 30;
    let sent = r.send(FIX, "one", None, None).await.unwrap();
    assert_eq!((sent[0].how, sent[0].note.as_deref()), ("queued", Some("answering now; goes in when it is done")));
    assert!(r.stage.heard(FIX).is_empty());
    assert!(r.stage.wait(FIX, 1).await[0].contains("] one\n"));
    *lock(&r.stage.works) = 30;
    let to = ReplyTo::Pane { hsession: Some("demo".into()), pane: "w1:p9".into() };
    assert!(r.hub.reply(&to, "the answer").await);
    assert_eq!(r.stage.heard("demo/w1:p9"), ["the answer"]);
}

#[tokio::test(start_paused = true)]
async fn a_reply_to_a_live_a_busy_and_a_gone_session() {
    let r = rig();
    r.stage.set(ASKER, Some("herdr"));
    assert!(r.hub.reply(&ReplyTo::Session(ASKER.into()), "typed").await);
    r.stage.set(ASKER, Some("chat"));
    let (hub, stage) = (r.hub.clone(), r.stage.clone());
    let later = tokio::spawn(async move { hub.reply(&ReplyTo::Session(ASKER.into()), "later").await });
    tokio::time::sleep(Duration::from_secs(30)).await;
    stage.set(ASKER, None);
    assert!(later.await.unwrap());
    assert_eq!(r.stage.heard(ASKER), ["typed", "later"]);
    let gone = "eeeeeeee-0000-4000-8000-000000000009";
    assert!(!r.hub.reply(&ReplyTo::Session(gone.into()), "x").await);
    let (log, _) = r.hub.app.log.follow(Some(gone));
    assert_eq!((log[0].kind.as_str(), &log[0].data["error"]), ("orchestra.reply", &json!("no such session")));
}

#[tokio::test(start_paused = true)]
async fn a_sync_asks_everybody_and_hands_the_reports_to_main() {
    let r = rig();
    r.stage.set(OLD, Some("herdr"));
    let s = r.hub.start_sync(&r.w, &r.bot, Some("  What is left? "), Some(1.0)).await;
    assert_eq!((s.id.len(), s.ask.as_str(), s.deadline - s.started, s.reports.len(), s.waiting()), (6, "What is left?", 60_000, 2, 2));
    let v = serde_json::to_value(&s).unwrap();
    assert_eq!(v["mainCwd"], r.home);
    assert_eq!(v["delivered"], Value::Null);
    assert_eq!(
        v["reports"][0],
        json!({ "session": FIX, "branch": "login-fix", "cwd": format!("{}/wt/login-fix", r.home), "where": { "machine": "testbox" }, "via": "turn", "text": null, "at": null })
    );
    assert_eq!(
        (&v["reports"][1]["where"], &v["reports"][1]["via"]),
        (&json!({ "machine": "testbox", "herdr": "demo", "pane": "w1:p2" }), &json!("live"))
    );

    let asked = &r.stage.wait(FIX, 1).await[0];
    assert!(
        asked.starts_with(&format!(
            "[purrbot sync {} · from Shop Oracle main on testbox → all Shop Oracle worktrees] What is left?\n(Your answer is collected",
            s.id
        )),
        "{asked}"
    );
    assert!(asked.ends_with(sync::TURN_RULE));
    assert!(
        r.stage.wait(OLD, 1).await[0].ends_with(&format!("\nWhen done, run exactly: purrbot report {} cccccccc \"<your 3 lines>\"", s.id))
    );
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert!(r.hub.sync(&s.id).unwrap().delivered.is_none(), "one report is missing");

    assert_eq!(r.hub.report(&s.id, "", "x").await, None, "no session named");
    assert_eq!(r.hub.report(&s.id, "aaaaaaaa", "x").await, None, "main was not asked");
    assert_eq!(r.hub.report("zzzzzz", "cccccccc", "x").await, None);
    assert_eq!(r.hub.report(&s.id, "cccccccc", "Done.\nNothing is stuck.").await, Some(Ack { ok: true, waiting: 0, delivered: None }));
    let s = r.delivered(&s.id).await;
    assert!(matches!(&s.delivered, Some(Delivered::To { to, .. }) if to == "main (turn)"));
    let got = &r.stage.wait(MAIN, 1).await[0];
    let lines: Vec<&str> = got.lines().collect();
    assert_eq!(lines[0], format!("[purrbot sync {} → Shop Oracle main] 2 worktree reports for: \"What is left?\"", s.id));
    assert_eq!(
        lines[2..4],
        ["1. login-fix · session bbbbbbbb · testbox · purrbot · answered in one purrbot turn", "   answer of bbbbbbbb"]
    );
    assert_eq!(
        lines[5..7],
        ["2. old-idea · session cccccccc · testbox · herdr demo w1:p2 · answered from its pane", "   Done. Nothing is stuck."]
    );
    assert!(lines[8].contains("purrbot send shop-oracle \"<step>\" --to <session id> --ws demo."));
}

#[tokio::test(start_paused = true)]
async fn a_sync_with_a_busy_a_deaf_and_a_slow_one() {
    let r = rig();
    r.stage.row("99999999-0000-4000-8000-000000000001", &format!("{}/wt/login-fix", r.home), "newer", now_ms());
    r.stage.set("99999999-0000-4000-8000-000000000001", Some("chat"));
    r.stage.set(OLD, Some("herdr"));
    lock(&r.stage.deaf).insert(OLD.into());
    r.stage.set(MAIN, Some("chat"));
    let s = r.hub.start_sync(&r.w, &r.bot, None, None).await;
    assert_eq!((s.reports[0].via, s.reports[0].text.as_deref()), (Via::Busy, Some("(answering something else right now)")));
    tokio::time::sleep(Duration::from_secs(120)).await;
    let now = r.hub.sync(&s.id).unwrap();
    assert_eq!(
        (now.reports[1].via, now.reports[1].text.as_deref()),
        (Via::Error, Some("could not type into its pane: it waits at a question"))
    );
    assert_eq!((now.waiting(), &now.delivered), (0, &None), "main is answering: its message waits");
    r.stage.set(MAIN, Some("herdr"));
    let s = r.delivered(&s.id).await;
    assert!(matches!(&s.delivered, Some(Delivered::To { to, .. }) if to == "main (live, w1:p2)"));

    // slow: main gets what is there at the deadline, and says who is missing
    r.stage.set(MAIN, None);
    r.stage.set(OLD, None);
    let s = r.hub.start_sync(&r.w, &r.bot, Some("slow please"), Some(2.0)).await;
    assert!(matches!(r.delivered(&s.id).await.delivered, Some(Delivered::To { .. })));
    assert!(r.stage.wait(MAIN, 2).await[1].contains("   (no report before the deadline)\n"));
}

#[tokio::test(start_paused = true)]
async fn a_sync_that_cannot_reach_main_says_why() {
    let r = rig();
    let s = r.hub.start_sync(&r.w, &r.bot, Some("fail"), None).await;
    r.stage.wait(MAIN, 1).await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    let s = r.hub.sync(&s.id).unwrap();
    assert_eq!(s.reports[0].via, Via::Error);
    assert_eq!(s.delivered, Some(Delivered::Error { error: "the engine was told to fail".into() }));
    lock(&r.stage.rows).remove(0);
    let s = r.hub.start_sync(&r.w, &r.bot, None, None).await;
    assert_eq!(serde_json::to_value(r.delivered(&s.id).await.delivered).unwrap(), json!({ "error": "this bot has no main session yet" }));
}

/// The next server on the same folder, with the same sessions.
fn restarted(r: &Rig) -> Hub {
    let app = App::for_test_with(crate::Settings::for_test(r._d.path()));
    Hub { app, hands: r.stage.clone(), person: SOMEBODY.into() }
}
/// The old one is gone at this moment: nothing it still does counts.
fn killed(r: &Rig) {
    r.hub.app.closing.cancel();
}

#[tokio::test(start_paused = true)]
async fn a_restart_forgets_no_line_and_says_none_twice() {
    let r = rig();
    // two lines wait for a busy session, one is being answered, one answer waits for its busy asker
    r.stage.set(FIX, Some("chat"));
    r.send(FIX, "one", to_asker(), None).await.unwrap();
    r.send(FIX, "two", None, None).await.unwrap();
    r.send(OLD, "slow please", to_asker(), None).await.unwrap();
    r.stage.set(ASKER, Some("chat"));
    r.send("main", "Is it done?", to_asker(), None).await.unwrap();
    r.stage.wait(MAIN, 1).await;
    r.stage.wait(OLD, 1).await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    killed(&r);
    let hub = restarted(&r);
    tokio::spawn(hub.clone().resume());
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert!(r.stage.heard(FIX).is_empty() && r.stage.heard(ASKER).is_empty(), "both are busy still");
    r.stage.set(FIX, None);
    r.stage.set(ASKER, None);
    let h = r.stage.wait(FIX, 2).await;
    assert!(h[0].contains("] one\n") && h[1].contains("] two\n"));
    let mut back = r.stage.wait(ASKER, 3).await;
    back.sort();
    assert_eq!(
        back,
        [
            "[reply from Shop Oracle] answer of aaaaaaaa",
            "[reply from Shop Oracle] answer of bbbbbbbb",
            "[reply from Shop Oracle] failed: purrclaws was restarted while it answered",
        ]
    );
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert_eq!((r.stage.heard(OLD).len(), r.stage.heard(MAIN).len(), r.stage.heard(ASKER).len()), (1, 1, 3), "nothing is said twice");
    // and nothing is left for a third one
    let third = restarted(&r);
    third.clone().resume().await;
    assert!(third.app.log.follow(None).0.iter().all(|e| e.kind != "orchestra.resumed"));
}

#[tokio::test(start_paused = true)]
async fn a_line_sent_as_the_next_server_starts_writes_over_nothing() {
    let r = rig();
    r.stage.set(FIX, Some("chat"));
    r.send(FIX, "one", None, None).await.unwrap();
    tokio::time::sleep(Duration::from_secs(5)).await;
    killed(&r);
    let hub = restarted(&r);
    // what was left is read as the call is made; the task that brings it has not run when the first request is served
    let bring = hub.clone().resume();
    hub.send(&r.w, &r.bot, FIX, "two", None, None).await.unwrap();
    tokio::spawn(bring);
    tokio::time::sleep(Duration::from_secs(5)).await;
    r.stage.set(FIX, None);
    let h = r.stage.wait(FIX, 2).await;
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert_eq!(r.stage.heard(FIX).len(), 2, "each once: {h:?}");
    assert!(h.iter().any(|l| l.contains("] one\n")) && h.iter().any(|l| l.contains("] two\n")), "{h:?}");
}

#[tokio::test(start_paused = true)]
async fn a_sync_goes_on_after_a_restart() {
    let r = rig();
    r.stage.set(OLD, Some("herdr"));
    let s = r.hub.start_sync(&r.w, &r.bot, Some("slow please"), Some(30.0)).await;
    r.stage.wait(FIX, 1).await;
    r.stage.wait(OLD, 1).await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    killed(&r);
    let hub = restarted(&r);
    hub.clone().resume().await;
    let now = hub.sync(&s.id).expect("it is known still");
    assert_eq!((now.reports[0].via, now.reports[0].text.as_deref()), (Via::Error, Some("purrclaws was restarted while it answered")));
    assert_eq!((now.reports[1].via, now.waiting(), &now.delivered), (Via::Live, 1, &None));
    assert_eq!(hub.report(&s.id, "cccccccc", "Done.").await, Some(Ack { ok: true, waiting: 0, delivered: None }));
    let got = &r.stage.wait(MAIN, 1).await[0];
    assert!(got.contains("restarted while it answered") && got.contains("\n   Done.\n") && got.contains("Sum this up for Ann"), "{got}");
    assert_eq!((r.stage.heard(FIX).len(), r.stage.heard(OLD).len()), (1, 1), "nobody is asked twice");
    // a sync that is done can still be read by the one after
    tokio::time::sleep(Duration::from_secs(5)).await;
    let third = restarted(&r);
    third.clone().resume().await;
    assert!(third.sync(&s.id).is_some_and(|s| s.delivered.is_some()));
}

#[tokio::test]
async fn the_agents_are_told_who_asks() {
    let (app, _d) = App::for_test();
    let named = |how, name: &str| Hub::of_person(&app, &Who { how, name: name.into(), ..Who::local() }).person;
    assert_eq!(named(How::Session, "Ann [x]\n"), "Ann x");
    assert_eq!((named(How::Local, "This computer"), named(How::Tailnet, " ")), (SOMEBODY.into(), SOMEBODY.into()));
}
