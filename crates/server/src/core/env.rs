//! The environment of the programs this server starts (a plugin, an ACP agent, a terminal), and the one way it reads a
//! secret out of `pass`.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

pub type Env = BTreeMap<String, String>;

/// Variables that tie a program to the terminal this server was started from: a child that inherits them reports itself
/// as that pane, or as a child of that session.
fn ties_to_a_terminal(k: &str) -> bool {
    [
        "HERDR_",
        "TMUX",
        "DIRENV_",
        "CLAUDE_PLUGIN_",
        "CODEX_COMPANION_",
        "CLAUDE_CODE_CHILD_",
        "CLAUDE_CODE_MESSAGING_",
        "CLAUDE_CODE_SESSION_",
    ]
    .iter()
    .any(|p| k.starts_with(p))
        || ["CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_EXECPATH", "CLAUDE_CODE_FORCE_SESSION_PERSISTENCE"].contains(&k)
}

/// This server's own environment without what ties it to a terminal.
pub fn base_env() -> Env {
    // vars() panics on a value that is not UTF-8; such a one is left out
    std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .filter(|(k, _)| !ties_to_a_terminal(k))
        .collect()
}

/// Where a program is, by its name on this environment's PATH (or by its own path); `None`: it is not installed.
pub fn which(name: &str, env: &Env) -> Option<PathBuf> {
    if name.contains('/') {
        return is_program(Path::new(name)).then(|| PathBuf::from(name));
    }
    std::env::split_paths(OsStr::new(env.get("PATH")?)).map(|d| d.join(name)).find(|p| is_program(p))
}

fn is_program(p: &Path) -> bool {
    let Ok(m) = std::fs::metadata(p) else { return false };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        m.is_file() && m.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    m.is_file()
}

/// The first line of a pass entry. The `pass` program really has to run: it is a shell script around gpg and the
/// person's own agent. A minute for the passphrase, then it is a no.
pub async fn read_pass(name: &str, env: &Env) -> Result<String, String> {
    let failed = || format!("could not read \"{name}\" from pass");
    let mut c = tokio::process::Command::new("pass");
    c.args(["show", name]).env_clear().envs(env).stdin(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true);
    let out = tokio::time::timeout(Duration::from_secs(60), c.output()).await.map_err(|_| failed())?.map_err(|_| failed())?;
    let text = String::from_utf8_lossy(&out.stdout);
    match text.lines().next().map(str::trim) {
        Some(v) if out.status.success() && !v.is_empty() => Ok(v.into()),
        _ => Err(failed()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_ties_to_a_terminal_stays_here() {
        for k in ["HERDR_PANE", "TMUX", "TMUX_PANE", "CLAUDECODE", "CLAUDE_CODE_SESSION_ID", "DIRENV_DIR"] {
            assert!(ties_to_a_terminal(k), "{k}");
        }
        for k in ["PATH", "HOME", "PURRBOT_PORT", "CLAUDE_CONFIG_DIR"] {
            assert!(!ties_to_a_terminal(k), "{k}");
        }
    }

    #[test]
    fn programs_are_found_on_the_given_path() {
        let env = Env::from([("PATH".into(), "/nowhere:/bin".into())]);
        assert_eq!(which("sh", &env), Some("/bin/sh".into()));
        assert_eq!(which("/bin/sh", &Env::new()), Some("/bin/sh".into()));
        assert_eq!(which("no-such-program", &env), None);
        assert_eq!(which("etc", &Env::from([("PATH".into(), "/".into())])), None, "a folder is no program");
    }
}
