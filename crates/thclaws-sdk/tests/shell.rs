//! Bash for real, on the scripted model. thClaws runs a command in a kernel sandbox by starting this very program again
//! with `__confine`, which a normal test program does not answer: so this one has a main of its own.

mod common;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::*;
use futures::StreamExt;
use purr_engine::*;
use serde_json::json;
use thclaws_sdk::ThClaws;
use thclaws_sdk::script::Script;

const KEY: &str = "made-up-key-abcdef-987654";

fn bash(command: &str) -> String {
    call("Bash", json!({ "command": command }))
}

async fn run(cwd: &std::path::Path, command: &str) -> (bool, String) {
    let (e, _) = engine();
    ends(&all(&e, turn(cwd, &(bash(command) + "\nsay ok")), Arc::new(AllowAll)).await).remove(0)
}

fn alive(mark: &str) -> bool {
    std::fs::read_dir("/proc").into_iter().flatten().flatten().any(|p| {
        std::fs::read(p.path().join("cmdline")).is_ok_and(|c| String::from_utf8_lossy(&c).contains(mark) && !c.starts_with(b"/bin/sh\0-c"))
    })
}

async fn allowed_and_denied() {
    let (e, _) = engine();
    let p = place();
    let (a, b) = (p.folder("ann"), p.folder("bob"));
    let script = bash("pwd > where.txt; cat where.txt") + "\ntell";
    let (yes, no) = (Person::who_allows(&["Bash"]), Person::who_allows(&[]));
    let (x, y) = tokio::join!(all(&e, turn(&a, &script), yes), all(&e, turn(&b, &script), no));
    assert_eq!(ends(&x), [(true, a.display().to_string())]);
    assert_eq!(std::fs::read_to_string(a.join("where.txt")).unwrap().trim(), a.display().to_string());
    assert!(!b.join("where.txt").exists() && text(&y).contains("not on a Friday"));
}

async fn output_and_exit_code() {
    let p = place();
    assert_eq!(run(&p.root, "echo out; echo err >&2; exit 3").await, (false, "out\n[stderr]\nerr\n[exit code 3]".into()));
    assert_eq!(run(&p.root, "true").await, (true, String::new()));
    let (ok, said) = run(&p.root, "echo started; sleep 600 & echo $! > pid").await;
    assert!(ok && said.contains("started") && said.contains("still running"), "{said}");
    let pid = std::fs::read_to_string(p.root.join("pid")).unwrap();
    std::process::Command::new("kill").arg(pid.trim()).status().unwrap();
}

async fn a_time_limit() {
    let (e, _) = engine();
    let p = place();
    // a number of this run only: the test may run twice at once on a computer
    let mark = format!("701.{}", std::process::id());
    let mut said = String::new();
    // a slow machine may need more than the first limit to get as far as the first word
    for limit in [400, 2000, 10_000, 30_000] {
        let c = call("Bash", json!({"command": format!("echo first; sleep {mark}"), "timeout": limit}));
        let ev = all(&e, turn(&p.root, &(c + "\nsay ok")), Arc::new(AllowAll)).await;
        let (ok, words) = ends(&ev).remove(0);
        assert!(!ok && words.contains("time limit"), "{words}");
        said = words;
        if said.contains("first") {
            break;
        }
    }
    assert!(said.contains("first"), "what it said before is kept: {said}");
    until_so("the end of the command", async || !alive(&mark)).await;
}

async fn the_folders_variables_and_never_the_key() {
    let script = Arc::new(Script::default());
    let e = ThClaws::new(|| Some(KEY.into())).provider(move || script.clone());
    let p = place();
    let env = BTreeMap::from([("FROM_ENVRC".to_string(), "it's; \"quoted\" && $fine".to_string()), ("MY_MODEL_KEY".into(), KEY.into())]);
    let t = Turn { env, ..turn(&p.root, &(bash("printf '%s\\n' \"$FROM_ENVRC\"; env") + "\nsay ok")) };
    let (ok, said) = ends(&all(&e, t, Arc::new(AllowAll)).await).remove(0);
    assert!(ok && said.starts_with("it's; \"quoted\" && $fine\n"), "{said}");
    assert!(!said.contains(KEY) && !said.contains("MY_MODEL_KEY"), "{said}");
    assert!(said.contains("THCLAWS_MODEL=zai/glm-5.4"));
}

/// The key's own file, with a yes to everything, and written so that no filter for the plain key would see it.
async fn no_command_opens_the_file_with_the_key() {
    let home = std::path::PathBuf::from(std::env::var("HOME").unwrap()).canonicalize().unwrap();
    let dir = home.join(format!("key-test-{}", new_session_id()));
    std::fs::create_dir_all(dir.join("secrets")).unwrap();
    let file = dir.join("secrets/zai");
    std::fs::write(&file, KEY).unwrap();
    std::fs::write(dir.join("secrets/other"), "beside it").unwrap();
    std::os::unix::fs::symlink(dir.join("secrets"), dir.join("door")).unwrap();
    let p = place();
    let tries = |e: ThClaws| {
        let (d, root) = (dir.display().to_string(), p.root.clone());
        async move {
            let c = bash(&format!("base64 {d}/secrets/zai; base64 {d}/door/zai; cat {d}/secrets/other; ls /usr/bin/env"));
            ends(&all(&e, turn(&root, &(c + "\nsay ok")), Arc::new(AllowAll)).await).remove(0).1
        }
    };
    let (open, _) = engine();
    assert!(tries(open).await.contains("bWFkZS11cC1rZXk"), "without its name nobody can keep it closed");
    let (e, _) = engine();
    let said = tries(e.key_file(&file)).await;
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(!said.contains("bWFkZS11cC1rZXk") && said.matches("Permission denied").count() >= 2, "{said}");
    assert!(said.contains("beside it") && said.contains("/usr/bin/env"), "{said}");
}

async fn the_sandbox_keeps_a_command_in_its_folder() {
    let p = place();
    let (a, b) = (p.folder("ann"), p.folder("bob"));
    // the temporary folder is open for commands, so the other place is one outside it
    let out = std::env::current_dir().unwrap().join(format!("escape-{}", new_session_id()));
    let (ok, said) = run(&a, &format!("echo x > {}", out.display())).await;
    assert!(!ok && !out.exists(), "{said}");
    assert!(!run(&a, "cat /proc/1/environ /proc/self/environ").await.0, "the environment of other programs");
    let (ok, _) = run(&a, "echo x > mine.txt").await;
    assert!(ok && a.join("mine.txt").exists());
    assert_eq!(std::fs::read_dir(&b).unwrap().count(), 0);
}

async fn stop_kills_the_command_and_its_children() {
    let number = std::cell::Cell::new(9000);
    let one = async |how: &str| {
        let (e, _) = engine();
        let p = place();
        let mark = format!("{}.{}", number.replace(number.get() + 1), std::process::id());
        // a shell that starts a shell that starts a sleep
        let c = bash(&format!("echo go > go; sh -c 'sleep {mark}; true'; true"));
        let stop = CancellationToken::new();
        let mut s = e.run(turn(&p.root, &(c + "\nsay ok")), Arc::new(AllowAll), stop.clone());
        while !matches!(s.next().await, Some(Event::ToolStart { .. })) {}
        // the turn goes on only while it is read
        until_so("the command runs", async || {
            let early = tokio::time::timeout(Duration::from_millis(50), s.next()).await;
            assert!(early.is_err(), "it ended: {early:?}");
            p.root.join("go").exists() && alive(&mark)
        })
        .await;
        let t = Instant::now();
        if how == "cancel" {
            stop.cancel();
            let rest: Vec<Event> = s.collect().await;
            assert_eq!(outcome(&rest).stop, Stop::Cancelled);
            assert!(!ends(&rest)[0].0);
        } else {
            drop(s);
        }
        let told = t.elapsed();
        until_so(&format!("{how}: the end of the child"), async || !alive(&mark)).await;
        told
    };
    at_once("Stop", async || one("cancel").await).await;
    one("drop").await;
}

async fn a_server_does_not_hold_the_turn() {
    let p = place();
    // the folder of this run, on the command line of both servers, to find and end them by
    let mark = format!("--directory {}", p.root.display());
    // `python -m http.server`, as thClaws knows servers, behind a step that has to be done first
    let t = Instant::now();
    let behind = format!("echo prepared > step && python3 -m http.server 0 --bind 127.0.0.1 {mark}");
    let alone = format!("python3 -m http.server 0 --bind 127.0.0.1 {mark}");
    let (behind, alone) = tokio::join!(run(&p.root, &behind), run(&p.root, &alone));
    assert!(behind.0 && behind.1.contains("still running"), "{}", behind.1);
    assert!(p.root.join("step").exists() && t.elapsed() < LONG * 2, "not until thClaws' own limit, two minutes");
    assert!(alone.0 && alone.1.contains("Server started"), "{}", alone.1);
    let _ = std::process::Command::new("pkill").args(["--full", "--", &mark]).status();
}

fn main() {
    thclaws_sdk::maybe_handle_confine_subcommand();
    if !cfg!(target_os = "linux") {
        println!("the tests with a shell look into /proc: only on Linux");
        return;
    }
    println!("\nrunning 8 tests with a shell");
    // all at once, as in a usual test program: most of them wait for a clock of thClaws
    macro_rules! test {
        ($($name:ident)*) => { [$((stringify!($name), std::thread::spawn(|| {
            let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
            let t = Instant::now();
            rt.block_on($name());
            println!("test {} ... ok ({:.1} s)", stringify!($name), t.elapsed().as_secs_f32());
        }))),*] };
    }
    let all = test! {
        allowed_and_denied output_and_exit_code a_time_limit the_folders_variables_and_never_the_key
        no_command_opens_the_file_with_the_key
        the_sandbox_keeps_a_command_in_its_folder stop_kills_the_command_and_its_children a_server_does_not_hold_the_turn
    };
    let mut failed = false;
    for (name, t) in all {
        if t.join().is_err() {
            println!("test {name} ... FAILED");
            failed = true;
        }
    }
    println!("sandbox: {:?}", thclaws_sdk::thclaws_core::confine::enforcement_state());
    if failed {
        std::process::exit(101);
    }
}
