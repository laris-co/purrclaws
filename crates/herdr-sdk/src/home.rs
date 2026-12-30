//! Where herdr keeps its sessions, and which of them run.
//!
//! The unnamed session (`default`) lives in herdr's config folder itself, `~/.config/herdr/herdr.sock`; a named one in
//! `~/.config/herdr/sessions/<name>/herdr.sock`. A folder without a server behind its socket is a stopped session.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::time::{Instant, sleep};

use crate::{Error, Herdr, Result};

/// The name of the unnamed session.
pub const DEFAULT: &str = "default";

/// herdr's folder on this machine. Cheap to make and to clone; it holds no connection.
#[derive(Debug, Clone)]
pub struct Home {
    dir: PathBuf,
    /// the unnamed session's socket, where it is not in the folder
    socket: Option<PathBuf>,
}

/// A session herdr knows: the lines of `herdr session list`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub name: String,
    pub running: bool,
    pub socket: PathBuf,
}

/// herdr's own rule for a session's name.
pub fn valid_name(name: &str) -> bool {
    !matches!(name, "" | "." | "..") && name.len() <= 64 && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

impl Home {
    /// Where herdr itself looks: `$XDG_CONFIG_HOME/herdr`, else `~/.config/herdr`.
    ///
    /// `HERDR_SOCKET_PATH` is set in every pane of herdr and names that pane's own session, so it does not change what
    /// `default` means. Only a socket outside herdr's folder (one mounted into a container, say) takes its place.
    pub fn from_env() -> Self {
        let var = |n: &str| std::env::var_os(n).filter(|v| !v.is_empty()).map(PathBuf::from);
        let config = var("XDG_CONFIG_HOME").unwrap_or_else(|| var("HOME").unwrap_or_else(|| "/".into()).join(".config"));
        let mut home = Self::at(config.join("herdr"));
        home.socket = var("HERDR_SOCKET_PATH").filter(|p| !p.starts_with(&home.dir));
        home
    }

    /// herdr's folder is `dir` (a test, another user's).
    pub fn at(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into(), socket: None }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn socket_of(&self, name: &str) -> PathBuf {
        match (&self.socket, name) {
            (Some(s), DEFAULT) => s.clone(),
            (None, DEFAULT) => self.dir.join("herdr.sock"),
            _ => self.dir.join("sessions").join(name).join("herdr.sock"),
        }
    }

    /// A client for one session, by name; empty is the unnamed one. It says nothing about whether the session runs.
    pub fn session(&self, name: &str) -> Result<Herdr> {
        let name = if name.is_empty() { DEFAULT } else { name };
        if !valid_name(name) {
            return Err(Error::Name(name.into()));
        }
        Ok(Herdr::new(name, self.socket_of(name)))
    }

    /// Every session: the unnamed one first, then the others by name. A machine without herdr has the unnamed one, stopped.
    pub async fn sessions(&self) -> Vec<Session> {
        let mut names = vec![];
        if let Ok(mut dir) = tokio::fs::read_dir(self.dir.join("sessions")).await {
            while let Ok(Some(e)) = dir.next_entry().await {
                let folder = e.file_type().await.is_ok_and(|t| t.is_dir());
                if let Some(n) = e.file_name().to_str().filter(|n| folder && *n != DEFAULT && valid_name(n)) {
                    names.push(n.to_string());
                }
            }
        }
        names.sort();
        names.insert(0, DEFAULT.into());
        let look = names.into_iter().map(|name| async move {
            let herdr = Herdr::new(&name, self.socket_of(&name));
            Session { running: herdr.is_running().await, socket: herdr.socket().into(), name }
        });
        futures::future::join_all(look).await
    }

    /// A client for the session, started first when it does not run.
    ///
    /// The one thing the socket cannot do: a server that is not there cannot be asked to start. So this runs the herdr
    /// program (`herdr --session <name> server`), without a window, in a process group of its own: it outlives us, and a
    /// Ctrl-C at our terminal does not reach the panes in it.
    ///
    /// `env` is the whole environment of that server, and every pane of the session inherits it: leave keys out of it.
    /// Its `HOME` / `XDG_CONFIG_HOME` must lead to this same folder. `HERDR_*` is dropped: it ties a program to a pane.
    pub async fn ensure<I, K, V>(&self, name: &str, program: &Path, env: I) -> Result<Herdr>
    where
        I: IntoIterator<Item = (K, V)>,
        K: AsRef<str>,
        V: AsRef<std::ffi::OsStr>,
    {
        let herdr = self.session(name)?;
        if herdr.is_running().await {
            return Ok(herdr);
        }
        let failed = |detail: String| Error::Start { session: herdr.name().into(), detail };
        let mut c = tokio::process::Command::new(program);
        if herdr.name() != DEFAULT {
            c.args(["--session", herdr.name()]);
        }
        c.arg("server").env_clear().stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        c.envs(env.into_iter().filter(|(k, _)| !k.as_ref().starts_with("HERDR_")).map(|(k, v)| (k.as_ref().to_string(), v)));
        #[cfg(unix)]
        c.process_group(0);
        let mut child = c.spawn().map_err(|e| failed(format!("{}: {e}", program.display())))?;
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            if herdr.hello().await.is_ok() {
                // the child is let go: tokio collects it when it ends one day
                return Ok(herdr);
            }
            if let Some(code) = child.try_wait()? {
                // somebody else may have started it in the same moment: then ours gives up, and theirs is the one
                if herdr.hello().await.is_ok() {
                    return Ok(herdr);
                }
                return Err(failed(format!("the herdr program ended ({code}); its words are in {}", self.log_of(&herdr).display())));
            }
            if Instant::now() > until {
                return Err(failed("no answer at its socket after 10 s".into()));
            }
            sleep(Duration::from_millis(50)).await;
        }
    }

    fn log_of(&self, herdr: &Herdr) -> PathBuf {
        herdr.socket().with_file_name("herdr-server.log")
    }
}

/// The herdr program: `HERDR_BIN_PATH`, else on the `PATH`, else `~/.local/bin/herdr` (where its installer puts it).
impl Home {
    pub fn program() -> Option<PathBuf> {
        let var = std::env::var_os;
        let given = var("HERDR_BIN_PATH").map(PathBuf::from);
        let on_path = var("PATH").map(|p| std::env::split_paths(&p).map(|d| d.join("herdr")).collect::<Vec<_>>()).unwrap_or_default();
        let local = var("HOME").map(|h| Path::new(&h).join(".local/bin/herdr"));
        given.into_iter().chain(on_path).chain(local).find(|p| p.is_file())
    }
}
