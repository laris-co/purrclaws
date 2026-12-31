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

/// Does a program with this on its command line run, apart from the shell that was told to start it?
fn alive(mark: &str) -> bool {
    if cfg!(target_os = "macos") {
        let all = std::process::Command::new("/bin/ps").args(["-axww", "-o", "args="]).output().unwrap().stdout;
        return String::from_utf8_lossy(&all).lines().any(|l| l.contains(mark) && !l.contains("sh -c "));
    }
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

/// The next server ends only what carries the list's mark: without it on a real command, nothing left over is ever ended.
async fn a_command_carries_the_mark_of_the_list() {
    let p = place();
    let (e, _) = engine();
    let list = p.root.join("commands");
    let e = e.commands_file(&list);
    let turn = turn(&p.folder("work"), &(bash("printf %s \"$PURRCLAWS_COMMANDS\"") + "\nsay ok"));
    let (ok, said) = ends(&all(&e, turn, Arc::new(AllowAll)).await).remove(0);
    assert!(ok && said == list.display().to_string(), "{said}");
}

/// The key's own file, with a yes to everything, and written so that no filter for the plain key would see it.
async fn no_command_opens_the_file_with_the_key() {
    let home = std::path::PathBuf::from(std::env::var("HOME").unwrap()).canonicalize().unwrap();
    let dir = home.join(format!("key-test-{}", new_session_id()));
    std::fs::create_dir_all(dir.join("secrets")).unwrap();
    let file = dir.join("secrets/zai");
    std::fs::write(&file, KEY).unwrap();
    std::fs::write(dir.join("secrets/other"), "beside it").unwrap();
    std::fs::create_dir_all(dir.join("secrets/keys")).unwrap();
    std::fs::write(dir.join("secrets/keys/api.example.com"), "made-up-key-of-another-service").unwrap();
    std::os::unix::fs::symlink(dir.join("secrets"), dir.join("door")).unwrap();
    let p = place();
    let tries = |e: ThClaws| {
        let (d, root) = (dir.display().to_string(), p.root.clone());
        async move {
            let c = bash(&format!(
                "base64 < {d}/secrets/zai; base64 < {d}/door/zai; base64 < {d}/secrets/keys/api.example.com; base64 < {d}/door/keys/api.example.com; ls {d}/secrets/keys; cat {d}/secrets/other; ls /usr/bin/env"
            ));
            ends(&all(&e, turn(&root, &(c + "\nsay ok")), Arc::new(AllowAll)).await).remove(0).1
        }
    };
    let (open, _) = engine();
    let said = tries(open).await;
    assert!(said.contains("bWFkZS11cC1rZXk") && said.contains("b2YtYW5vdGhl"), "without their names nobody can keep them closed: {said}");
    let (e, _) = engine();
    let said = tries(e.key_file(&file).key_folder(dir.join("secrets/keys"))).await;
    std::fs::remove_dir_all(&dir).unwrap();
    let refused = if cfg!(target_os = "macos") { "Operation not permitted" } else { "Permission denied" };
    assert!(!said.contains("bWFkZS11cC1rZXk") && !said.contains("b2YtYW5vdGhl") && said.matches(refused).count() >= 5, "{said}");
    assert!(said.contains("beside it") && said.contains("/usr/bin/env"), "{said}");
}

/// Landlock cannot close one file in the turn's folder, so there a shell does not start, and the words say what to do.
async fn on_linux_no_shell_in_a_folder_that_holds_a_key() {
    if cfg!(target_os = "macos") {
        return;
    }
    let p = place();
    let dir = p.folder("secrets/keys");
    std::fs::write(p.root.join("secrets/zai"), KEY).unwrap();
    std::fs::write(dir.join("api.example.com"), "made-up-key-of-another-service").unwrap();
    for closed in ["zai", "keys"] {
        let (e, _) = engine();
        let e = match closed {
            "zai" => e.key_file(p.root.join("secrets/zai")),
            _ => e.key_folder(&dir),
        };
        let turn = turn(&p.root, &(bash("base64 < secrets/zai; base64 < secrets/keys/api.example.com") + "\nsay ok"));
        let (ok, said) = ends(&all(&e, turn, Arc::new(AllowAll)).await).remove(0);
        assert!(!ok && said.contains("there is no shell in this chat") && said.contains("PURRCLAWS_GLM_KEY_FILE"), "{said}");
        assert!(!said.contains("bWFkZS11cC1rZXk") && !said.contains("b2YtYW5vdGhl"), "{said}");
    }
    // a folder beside the keys has its shell
    let (e, _) = engine();
    let e = e.key_file(p.root.join("secrets/zai"));
    let beside = p.folder("work");
    let (ok, said) = ends(&all(&e, turn(&beside, &(bash("echo here") + "\nsay ok")), Arc::new(AllowAll)).await).remove(0);
    assert!(ok && said == "here", "{said}");
}

/// Also when the key is in the turn's own folder. (Landlock only grants: a folder that is open is open with all in it.)
async fn on_a_mac_the_key_is_not_moved_or_cloned() {
    if !cfg!(target_os = "macos") {
        return;
    }
    let p = place();
    let dir = p.folder("secrets");
    std::fs::write(dir.join("zai"), KEY).unwrap();
    let (e, _) = engine();
    let e = e.key_file(dir.join("zai"));
    for c in [
        "base64 < secrets/zai",
        "mv secrets s2; base64 < s2/zai",
        "mv secrets/zai out; base64 < out",
        "ln secrets/zai out; base64 < out",
        "cp -c secrets/zai out; base64 < out",
    ] {
        let (_, said) = ends(&all(&e, turn(&p.root, &(bash(c) + "\nsay ok")), Arc::new(AllowAll)).await).remove(0);
        assert!(!said.contains("bWFkZS11cC1rZXk") && dir.join("zai").is_file(), "{c}: {said}");
    }
    // `clonefile` copies a folder with all in it in one call, which `cp` does not use for folders; also from outside this one
    let clone = |from: &str, to: &str| {
        format!("python3 -c 'import ctypes; print(\"clone\", ctypes.CDLL(None).clonefile(b\"{from}\", b\"{to}\", 0))'")
    };
    let (outer, work) = (dir.display().to_string(), p.folder("work"));
    for (at, c) in [
        (&p.root, clone("secrets", "s3") + "; base64 < s3/zai"),
        (&work, clone(&outer, "s4") + "; base64 < s4/zai"),
        (&work, clone(&p.root.display().to_string(), "/private/tmp/purr-clone") + "; base64 < /private/tmp/purr-clone/secrets/zai"),
    ] {
        let (_, said) = ends(&all(&e, turn(at, &(bash(&c) + "\nsay ok")), Arc::new(AllowAll)).await).remove(0);
        assert!(said.contains("clone -1") && !said.contains("bWFkZS11cC1rZXk"), "{c}: {said}");
    }
    let c = bash(&format!("mkdir -p a/b && echo x > a/b/c && {} && cat d/b/c", clone("a", "d")));
    let (ok, said) = ends(&all(&e, turn(&work, &(c + "\nsay ok")), Arc::new(AllowAll)).await).remove(0);
    assert!(ok && said.ends_with('x'), "a folder without a secret in it is cloned: {said}");
    let c = bash("echo x > secrets/other && mkdir new && mv secrets/other new/ && cat new/other");
    assert_eq!(ends(&all(&e, turn(&p.root, &(c + "\nsay ok")), Arc::new(AllowAll)).await).remove(0), (true, "x".into()));
}

/// `open` has the system start the program: it would run without the sandbox. (This one shows no window.)
async fn no_app_is_opened_outside_of_the_sandbox() {
    if !cfg!(target_os = "macos") {
        return;
    }
    let p = place();
    let work = p.folder("work");
    let contents = p.folder("work/out.app/Contents/MacOS");
    let info = "<plist version=\"1.0\"><dict><key>CFBundleExecutable</key><string>out</string><key>CFBundleIdentifier</key>\
                <string>purrclaws.test.out</string><key>LSBackgroundOnly</key><true/></dict></plist>";
    std::fs::write(work.join("out.app/Contents/Info.plist"), info).unwrap();
    let out = p.root.join("it-ran");
    std::fs::write(contents.join("out"), format!("#!/bin/sh\ntouch '{}'\n", out.display())).unwrap();
    // without a key too
    let (ok, said) = run(&work, "chmod +x out.app/Contents/MacOS/out; open -g -j ./out.app").await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(!ok && !out.exists(), "{said}");
}

async fn the_sandbox_keeps_a_command_in_its_folder() {
    let p = place();
    let (a, b) = (p.folder("ann"), p.folder("bob"));
    // the temporary folder is open for commands, so the other place is one outside it
    let out = std::env::current_dir().unwrap().join(format!("escape-{}", new_session_id()));
    let (ok, said) = run(&a, &format!("echo x > {}", out.display())).await;
    assert!(!ok && !out.exists(), "{said}");
    // a Mac has no /proc; its `ps`, which shows the environment of other programs, is setuid and not started in here
    let look = if cfg!(target_os = "macos") { "ps eww" } else { "cat /proc/1/environ /proc/self/environ" };
    assert!(!run(&a, look).await.0, "the environment of other programs");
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
    let _ = std::process::Command::new("pkill").args(["-f", "--", &mark]).status();
}

fn main() {
    thclaws_sdk::maybe_handle_confine_subcommand();
    if !cfg!(any(target_os = "linux", target_os = "macos")) {
        println!("the tests with a shell need a sandbox: only on Linux and macOS");
        return;
    }
    println!("\nrunning 10 tests with a shell");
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
        allowed_and_denied output_and_exit_code a_time_limit the_folders_variables_and_never_the_key a_command_carries_the_mark_of_the_list
        no_command_opens_the_file_with_the_key on_linux_no_shell_in_a_folder_that_holds_a_key on_a_mac_the_key_is_not_moved_or_cloned
        no_app_is_opened_outside_of_the_sandbox the_sandbox_keeps_a_command_in_its_folder stop_kills_the_command_and_its_children a_server_does_not_hold_the_turn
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
