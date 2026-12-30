//! `kill -9` the server while everything runs: a turn, a shell command of thClaws, a terminal, a plugin that floods its
//! output, an ACP agent that spins and never looks at its stdin, omp's host with a command of the agent. A moment later
//! nothing of it may be alive: 2 seconds, or longer when the machine has more to do than it can (this waits up to 30).
//!
//! The server is this program again (`serve`), because it needs a guard (`purr_guard`) and thClaws' sandbox helper, and
//! both are the server's own program started another time.

mod common;

#[cfg(target_os = "linux")]
fn main() {
    thclaws_sdk::maybe_handle_confine_subcommand();
    purr_guard::run_if_asked();
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    match std::env::args().nth(1).as_deref() {
        Some("serve") => {
            purr_guard::start();
            runtime.block_on(linux::serve(std::env::args().nth(2).unwrap().into()));
        }
        Some("--list") => println!("0 tests, 0 benchmarks"),
        _ => {
            runtime.block_on(linux::nothing_is_left());
            println!("test nothing_is_left_of_a_killed_server ... ok");
        }
    }
}
/// What lives is read from /proc. On macOS the guard's own test covers the groups.
#[cfg(not(target_os = "linux"))]
fn main() {}

#[cfg(target_os = "linux")]
mod linux {
    use std::io::{BufRead, BufReader};
    use std::net::SocketAddr;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use futures::StreamExt;
    use purrclaws::host::manager;
    use purrclaws::{App, Settings, router, tempdir};
    use serde_json::{Value, json};
    use thclaws_sdk::{ThClaws, script::Script};

    /// Ends for nothing but SIGKILL, and says its number in a file of the folder it runs in.
    const SPINS: &str = r#"echo $$ > "$0.pid"; trap '' TERM HUP INT PIPE; while :; do :; done"#;

    fn repo(p: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(p).canonicalize().unwrap()
    }

    fn plugin(lib: &Path, manifest: Value, files: &[(&str, &str)]) {
        let d = lib.join(manifest["id"].as_str().unwrap());
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("plugin.json"), manifest.to_string()).unwrap();
        let sdk = json!(repo("plugins/sdk.ts")).to_string();
        for (name, text) in files {
            std::fs::write(d.join(name), text.replace("SDK", &sdk)).unwrap();
        }
    }

    pub async fn serve(dir: PathBuf) {
        let settings = Settings::for_test(&dir);
        let (lib, work, bin) = (settings.plugin_dirs[0].clone(), dir.join("work"), dir.join("bin"));
        for d in [&work, &bin] {
            std::fs::create_dir_all(d).unwrap();
        }
        // on a closed pipe it goes on: it does not look
        let flood = format!(
            r#"import {{ writeFileSync, writeSync }} from "node:fs";
writeFileSync({}, String(process.pid));
for (;;) try {{ writeSync(1, "x".repeat(1000) + "\n"); }} catch {{}}"#,
            json!(work.join("plugin.pid"))
        );
        plugin(&lib, json!({ "id": "floods", "entry": "index.ts", "defaultOn": true }), &[("index.ts", &flood)]);
        let agent = std::fs::read_to_string(repo("crates/server/tests/fixtures/agent.ts")).unwrap();
        plugin(
            &lib,
            json!({ "id": "deaf", "entry": "index.ts", "defaultOn": true, "provides": ["engine"], "engine": { "label": "Deaf", "acp": "acp.ts" } }),
            &[
                ("index.ts", "import { definePlugin } from SDK;\ndefinePlugin({ start(c) { c.status({ state: \"on\" }); } });"),
                ("acp.ts", &agent),
            ],
        );
        // the program a terminal runs
        std::fs::write(
            bin.join("thclaws"),
            format!("#!/bin/sh\necho here\nset -- \nexec sh -c '{}' terminal\n", SPINS.replace('\'', r"'\''")),
        )
        .unwrap();
        std::fs::set_permissions(bin.join("thclaws"), std::fs::Permissions::from_mode(0o755)).unwrap();

        let app = App::for_test_with(settings);
        app.env.set("PATH", &format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()));
        app.engines.add(Arc::new(ThClaws::new(|| Some("made-up-key-for-a-test".into())).provider(|| Arc::new(Script::default()))));
        let host = repo("crates/omp-sdk/tests/fake_host.py").into_os_string();
        let omp = omp_sdk::Omp::new(dir.join("omp"), || Some("made-up-key-for-a-test".into()));
        let omp = omp.sessions_in(dir.join("omp/sessions")).host_command(vec!["python3".into(), "-I".into(), host]);
        app.engines.add(Arc::new(omp));

        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        println!("http://{}", l.local_addr().unwrap());
        manager::apply(&app).await;
        axum::serve(l, router(app).into_make_service_with_connect_info::<SocketAddr>()).await.unwrap();
    }

    /// Processes that run in this folder or name it, and are not us: `<pid> <command>`.
    fn there(dir: &Path) -> Vec<String> {
        let dir = dir.to_string_lossy();
        let me = std::process::id();
        let all = std::fs::read_dir("/proc").unwrap().flatten().filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok());
        all.filter(|p| *p != me)
            .filter_map(|p| {
                let at = PathBuf::from(format!("/proc/{p}"));
                let words = String::from_utf8_lossy(&std::fs::read(at.join("cmdline")).ok()?).replace('\0', " ");
                let cwd = std::fs::read_link(at.join("cwd")).ok()?;
                (!words.is_empty() && (words.contains(&*dir) || cwd.starts_with(&*dir))).then(|| format!("{p} {}", words.trim()))
            })
            .collect()
    }

    pub async fn nothing_is_left() {
        let dir = tempdir::Dir::new();
        let work = dir.path().join("work");
        let mut server =
            Command::new(std::env::current_exe().unwrap()).arg("serve").arg(dir.path()).stdout(Stdio::piped()).spawn().unwrap();
        let mut base = String::new();
        BufReader::new(server.stdout.take().unwrap()).read_line(&mut base).unwrap();
        let base = base.trim().to_string();

        let http = reqwest::Client::new();
        let ready = async |id: &str| {
            let all: Vec<Value> = http.get(format!("{base}/api/engines")).send().await.unwrap().json().await.unwrap();
            all.iter().any(|e| e["id"] == id && e["ready"] == true)
        };
        let since = Instant::now();
        while !ready("deaf").await {
            assert!(since.elapsed() < Duration::from_secs(60), "the engine plugin does not start");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let spins = |name: &str| format!("sh -c '{}' {name}", SPINS.replace('\'', r"'\''"));
        let bash = json!({ "command": format!("sleep 300 & {}", spins("shell")) });
        let mut turns = Vec::new();
        for (engine, prompt) in [
            ("fake", "slow, please".to_string()),
            ("thclaws", format!("call Bash {bash}")),
            ("deaf", "spin and hear nothing".into()),
            ("omp", "spin with a command".into()),
        ] {
            let order = json!({ "prompt": prompt, "cwd": work, "engine": engine, "permissionMode": "bypassPermissions" });
            let r = http.post(format!("{base}/api/turn")).header("content-type", "application/json").body(order.to_string()).send().await;
            let r = r.unwrap();
            assert_eq!(r.status(), 200, "{engine}: {}", r.text().await.unwrap());
            turns.push(tokio::spawn(r.bytes_stream().collect::<Vec<_>>()));
        }
        let term = format!("{}/api/term?cwd={}&engine=thclaws", base.replace("http", "ws"), work.display());
        let (terminal, _) = tokio_tungstenite::connect_async(term).await.unwrap();

        let names = ["plugin", "shell", "acp", "omp-command", "omp-left", "omp-host", "terminal"];
        let missing = || names.iter().filter(|n| !work.join(format!("{n}.pid")).is_file()).collect::<Vec<_>>();
        let since = Instant::now();
        while !missing().is_empty() {
            assert!(since.elapsed() < Duration::from_secs(60), "these did not start: {:?}; there are {:#?}", missing(), there(dir.path()));
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let before = there(dir.path());
        assert!(before.len() > names.len(), "{before:#?}");

        server.kill().unwrap(); // SIGKILL
        server.wait().unwrap();
        let since = Instant::now();
        let mut left = there(dir.path());
        while !left.is_empty() && since.elapsed() < Duration::from_secs(30) {
            tokio::time::sleep(Duration::from_millis(50)).await;
            left = there(dir.path());
        }
        println!("  {} processes; all gone after {:.1} s", before.len(), since.elapsed().as_secs_f64());
        for p in &left {
            let pid = p.split(' ').next().and_then(|p| p.parse().ok()).and_then(rustix::process::Pid::from_raw);
            let _ = rustix::process::kill_process(pid.unwrap(), rustix::process::Signal::KILL);
        }
        assert!(left.is_empty(), "still there 30 s after the server was killed: {left:#?}");
        drop((terminal, turns));
    }
}
