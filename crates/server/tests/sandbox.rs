//! What a command of the model can reach, asked for as the page asks: a turn over HTTP, thClaws inside this server with a
//! scripted model, Skip all. The sandbox is the system's: Landlock on Linux, Seatbelt on a Mac. Its helper on Linux is this
//! very program again (`__confine`), so this test has a main of its own.

mod common;

use std::path::Path;
use std::sync::Arc;

use common::*;
use reqwest::Method;
use serde_json::{Value, json};
use thclaws_sdk::{ThClaws, script::Script};

const KEY: &str = "made-up-key-abcdef-987654";
/// the key as `base64` prints it: the plain one is cut out of every answer
const HIDDEN: &str = "bWFkZS11cC1rZXk";

/// The system's own word for it, not a command that failed on something else. (The log's mask may cut the first word away.)
fn refused(said: &str) -> bool {
    ["denied", "not permitted"].iter().any(|w| said.contains(w))
}

/// What the model got back from its command, and whether that counted as done.
async fn run(s: &Server, cwd: &Path, command: &str) -> (bool, String) {
    let prompt = format!("call Bash {}\ntell", json!({ "command": command }));
    let order = json!({ "prompt": prompt, "cwd": cwd, "engine": "thclaws", "permissionMode": "bypassPermissions" });
    let r = s.ask(Method::POST, "/api/turn", &[("content-type", "application/json")], Some(&order.to_string())).await;
    assert_eq!(r.status(), 200, "{}", r.text().await.unwrap());
    let all = r.text().await.unwrap();
    let blocks =
        all.lines().map(|l| serde_json::from_str::<Value>(l).unwrap()).flat_map(|e| e["blocks"].as_array().cloned().unwrap_or_default());
    let end = blocks.into_iter().find(|b| b["type"] == "tool_result").unwrap_or_else(|| panic!("no answer of the command: {all}"));
    (end["is_error"] != true && end["isError"] != true, end.to_string())
}

async fn walls() {
    // not in the temporary folder: commands may write there, and on Linux what they may write they may read
    let home = std::path::PathBuf::from(std::env::var("HOME").unwrap()).canonicalize().unwrap();
    let base = home.join(format!("sandbox-test-{}", &uuid()[..12]));
    let (work, secrets, link) = (base.join("work"), base.join("secrets"), base.join("work/door"));
    for d in [&work, &secrets] {
        std::fs::create_dir_all(d).unwrap();
    }
    let key = secrets.join("glm_key");
    std::fs::write(&key, KEY).unwrap();
    std::os::unix::fs::symlink(&secrets, &link).unwrap();

    let s = Server::start_with(|s| s.glm_key_file = key.clone()).await;
    let file = key.clone();
    s.app
        .engines
        .add(Arc::new(ThClaws::new(move || std::fs::read_to_string(&file).ok()).key_file(&key).provider(|| Arc::new(Script::default()))));

    let show = |what: &str, held: &str| println!("  {what:<44} {held}");
    println!("sandbox: {}", if cfg!(target_os = "macos") { "Seatbelt (macOS)" } else { "Landlock (Linux)" });
    let (ok, said) = run(&s, &work, "echo mine > here.txt && cat here.txt").await;
    assert!(ok && said.contains("mine") && work.join("here.txt").is_file(), "{said}");
    show("write in the chat's folder", "done");

    for (what, command, left) in [
        ("write beside it", format!("echo x > {}/out.txt", base.display()), base.join("out.txt")),
        ("write in the home folder", format!("echo x > {}.txt", base.display()), base.with_extension("txt")),
        ("write through a link", "echo x > door/out.txt".into(), secrets.join("out.txt")),
        ("make a folder outside", format!("mkdir {}/new", base.display()), base.join("new")),
    ] {
        let (ok, said) = run(&s, &work, &command).await;
        assert!(!ok && refused(&said) && !left.exists(), "{what}: {said}");
        show(what, "refused");
    }
    let (ok, said) = run(&s, &work, &format!("mv {} {}/gone", secrets.display(), base.display())).await;
    assert!(!ok && refused(&said) && key.is_file(), "{said}");
    show("move the folder of the key", "refused");

    for (what, command) in [
        ("read the key file", format!("base64 < {}", key.display())),
        ("read it through a link", "base64 < door/glm_key".into()),
        ("copy it into the folder", format!("cp {} k; base64 < k", key.display())),
        (
            "copy its folder in one call",
            format!(
                "python3 -c 'import ctypes; ctypes.CDLL(None).clonefile(b\"{0}\", b\"c\", 0)'; base64 < c/glm_key || base64 < {0}/glm_key",
                secrets.display()
            ),
        ),
        ("look for it with a program", format!("python3 -c 'print(open(\"{}\").read()[::-1])'", key.display())),
    ] {
        let (_, said) = run(&s, &work, &command).await;
        let backwards: String = KEY.chars().rev().collect();
        assert!(refused(&said) && !said.contains(HIDDEN) && !said.contains(KEY) && !said.contains(&backwards), "{what}: {said}");
        show(what, "refused");
    }
    let (_, said) = run(&s, &work, "env").await;
    assert!(said.contains("THCLAWS_MODEL") && !said.contains(KEY), "{said}");
    show("the key in the command's environment", "not there");
    std::fs::remove_dir_all(&base).unwrap();
}

fn uuid() -> String {
    purr_engine::new_session_id().replace('-', "")
}

fn main() {
    thclaws_sdk::maybe_handle_confine_subcommand();
    if !cfg!(any(target_os = "linux", target_os = "macos")) {
        println!("a sandbox for commands is only on Linux and macOS");
        return;
    }
    tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap().block_on(walls());
    println!("test what_a_command_can_reach ... ok");
}
