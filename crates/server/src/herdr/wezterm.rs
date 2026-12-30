//! Brings herdr to the front on the computer this server runs on: the WezTerm window that holds it, or a new one. WezTerm
//! has no library for this, only its command line. On a server with no screen there is none, and the answer says `failed`.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use base64::Engine as _;
use herdr_sdk::DEFAULT;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{panes, procs};
use crate::App;
use crate::core::debug::now_ms;

const WAIT: Duration = Duration::from_secs(3);

/// The answer of POST /api/herdr/show.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Shown {
    pub hsession: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
    /// raised: a window had it; opened: a new one; failed
    pub how: &'static str,
}

/// Focus the pane (or the space) in herdr, then raise its window.
pub async fn show(app: &App, hsession: String, workspace: Option<String>, pane: Option<String>) -> Shown {
    if let Ok(herdr) = panes::client(app, &hsession) {
        // the window comes up all the same when the pane is gone
        let _ = match (&pane, &workspace) {
            (Some(p), _) => match herdr.focus_agent(p).await {
                // herdr calls only what it knows an agent; thClaws is a pane to it
                Err(_) => herdr.focus_pane(p).await,
                ok => ok,
            },
            (None, Some(w)) => herdr.focus_workspace(w).await,
            _ => Ok(()),
        };
    }
    let how = match program(app) {
        Some(wezterm) => raise(app, &wezterm, &hsession).await,
        None => "failed",
    };
    app.log.add("herdr.wezterm", None, json!({ "hsession": hsession, "workspace": workspace, "pane": pane, "how": how }));
    Shown { hsession, workspace, pane, how }
}

/// Its own binary: `wezterm` looks for `wezterm-gui` beside the path it was called by, so a link to it does not do.
fn program(app: &App) -> Option<PathBuf> {
    let mac = PathBuf::from("/Applications/WezTerm.app/Contents/MacOS/wezterm");
    if app.settings.real_engines && mac.is_file() {
        return Some(mac);
    }
    let path = app.env.var("PATH")?;
    std::env::split_paths(&path).map(|d| d.join("wezterm")).find(|p| p.is_file())?.canonicalize().ok()
}

/// The herdr session a command shows: `herdr --session x`, `herdr session attach x`, a bare `herdr`.
fn client_of(argv: &[String]) -> Option<&str> {
    if procs::name_of(argv) != "herdr" {
        return None;
    }
    match argv[1..].iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => Some(DEFAULT),
        ["--session", s] | ["session", "attach", s] => Some(s),
        _ => None,
    }
}

#[derive(Debug, Deserialize)]
struct Window {
    pane_id: u64,
    #[serde(default)]
    tty_name: Option<String>,
}

async fn raise(app: &App, wezterm: &Path, hsession: &str) -> &'static str {
    // a program started in a WezTerm pane has the pane's number in its environment
    let want = hsession.to_string();
    let look = move || procs::with_variable("WEZTERM_PANE", |argv| client_of(argv) == Some(&want));
    let held = tokio::task::spawn_blocking(look).await.unwrap_or_default();
    let windows: Vec<Window> = match run(wezterm, &["cli", "list", "--format", "json"]).await {
        Some(out) => serde_json::from_slice(&out).unwrap_or_default(),
        None => vec![],
    };
    if let Some(w) = windows.iter().find(|w| held.contains(&w.pane_id.to_string())) {
        run(wezterm, &["cli", "activate-pane", "--pane-id", &w.pane_id.to_string()]).await;
        // the command line focuses panes, not windows: a user variable written into the pane tells WezTerm's own config to
        // raise its window
        let now = base64::engine::general_purpose::STANDARD.encode(now_ms().to_string());
        let told = match w.tty_name.clone() {
            // a terminal that was stopped (Ctrl-S) takes nothing: it holds up its own thread, not this answer
            Some(tty) => {
                let write = move || write_to(&tty, &format!("\x1b]1337;SetUserVar=purrbot_focus={now}\x07")).is_ok();
                matches!(tokio::time::timeout(WAIT, tokio::task::spawn_blocking(write)).await, Ok(Ok(true)))
            }
            None => false,
        };
        if !told {
            app.log.add("herdr.wezterm.raise", None, json!({ "tty": w.tty_name, "error": "tty not writable" }));
        }
        if cfg!(target_os = "macos") {
            run(Path::new("open"), &["-a", "WezTerm"]).await;
        }
        return "raised";
    }
    let Some(herdr) = panes::program(app) else { return "failed" };
    let started = tokio::process::Command::new(wezterm)
        .args(["start", "--"])
        .arg(herdr)
        .args(["session", "attach", hsession])
        .env_clear()
        .envs(panes::server_env(std::env::vars_os()))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut window) = started else { return "failed" };
    // with no screen it ends at once; a window stays, or hands over to the WezTerm that runs and ends well
    match tokio::time::timeout(Duration::from_millis(700), window.wait()).await {
        Ok(Ok(code)) if !code.success() => "failed",
        _ => "opened",
    }
}

// not a file that anybody could put there: only a terminal is written to
fn write_to(tty: &str, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::FileTypeExt;
    if !tty.starts_with("/dev/") || !std::fs::metadata(tty)?.file_type().is_char_device() {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    std::fs::OpenOptions::new().write(true).open(tty)?.write_all(text.as_bytes())
}

async fn run(program: &Path, args: &[&str]) -> Option<Vec<u8>> {
    let c = tokio::process::Command::new(program).args(args).stdin(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true).output();
    let out = tokio::time::timeout(WAIT, c).await.ok()?.ok()?;
    out.status.success().then_some(out.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn which_session_a_window_shows() {
        let of = |cmd: &str| client_of(&cmd.split(' ').map(String::from).collect::<Vec<_>>()).map(String::from);
        assert_eq!(of("/home/x/.local/bin/herdr --session team").as_deref(), Some("team"));
        assert_eq!(of("herdr session attach team").as_deref(), Some("team"));
        assert_eq!(of("herdr").as_deref(), Some("default"));
        for other in ["herdr --session team server", "herdr agent list", "zsh"] {
            assert_eq!(of(other), None, "{other}");
        }
    }

    #[tokio::test]
    async fn no_screen_here() {
        let (app, d) = App::for_test();
        app.env.set("PATH", &d.path().to_string_lossy());
        let s = show(&app, "demo".into(), None, Some("w1:p1".into())).await;
        assert_eq!(serde_json::to_value(s).unwrap(), json!({ "hsession": "demo", "pane": "w1:p1", "how": "failed" }));
    }
}
