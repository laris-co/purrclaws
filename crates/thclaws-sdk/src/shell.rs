//! Bash. thClaws' own runs a command with the environment of the whole process and has no way to give one more variable
//! to it (a folder's `.envrc`) or keep one from it. This one looks the same to the model (name, description, input,
//! output) and uses the same kernel sandbox: files are written only in the turn's folder, the temporary folder and the
//! package managers' caches, and nothing under /proc is read. On a Mac the sandbox is Seatbelt (`sandbox-exec`) and there is
//! no /proc; what a program was started with (its environment) any other program of the same user can read there, and
//! Seatbelt has no rule against that. So keep keys in a file, not in the environment.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use serde_json::Value;
use thclaws_core::sandbox::Sandbox;
use thclaws_core::tools::bash::{BashTool, is_server_command};
use thclaws_core::tools::{Tool, req_str};
use thclaws_core::{Error, confine, workdir};
use tokio::io::{AsyncRead, AsyncReadExt};

use crate::running::Running;
use crate::{lock, walls};

const TIMEOUT_MS: u64 = 120_000;
const MAX_TIMEOUT_MS: u64 = 600_000;
/// how long a server may talk before the turn goes on without it
const SERVER_START: Duration = Duration::from_secs(5);
const KEEP: usize = 16 << 20;

/// thClaws' own tokens, which no command needs. Model services' keys are [`purr_engine::is_model_key`]'s: no command needs
/// those either, and a command can print its environment.
const NEVER: &[&str] = &["THCLAWS_CLOUD_HMAC_SECRET", "THCLAWS_CLOUD_TOKEN", "THCLAWS_SERVE_TOKEN", "THCLAWS_SERVE_ADDR_FILE"];

/// Nobody can answer a prompt here: programs that ask are told so, as thClaws tells them.
const QUIET: &[(&str, &str)] = &[
    ("CI", "1"),
    ("NPM_CONFIG_YES", "true"),
    ("PNPM_CONFIRM", "no"),
    ("DEBIAN_FRONTEND", "noninteractive"),
    ("TERM", "dumb"),
    ("HOMEBREW_NO_AUTO_UPDATE", "1"),
    ("PIP_DISABLE_PIP_VERSION_CHECK", "1"),
];

pub struct Bash {
    pub env: BTreeMap<String, String>,
    /// the model's key: a variable that holds it is not handed on, whatever its name is
    pub key: String,
    pub model: String,
    /// the files keys are in, when they are in files: no command can open them
    pub closed: Vec<PathBuf>,
    pub running: Arc<Running>,
}

/// The command in the kernel sandbox, or why it does not run (thClaws refuses in a shared process without a sandbox).
///
/// The policy is made here and not taken from thClaws' settings: for a program with many people it trusts the
/// `.thclaws/settings.json` of the folder the server was started in, and the agents may work in that very folder. One line
/// in it (`bash.sandbox_write_paths`) opened the whole disk to the commands of every chat after the next start.
fn confined(command: &str, closed: &[PathBuf]) -> Result<tokio::process::Command, String> {
    // does this computer have a sandbox at all?
    confine::shell_command_async("true")?;
    let root = Sandbox::try_root().map_err(|e| e.to_string())?.ok_or("this turn has no folder")?;
    if let Some(file) = held(&root, closed).filter(|_| cfg!(target_os = "linux")) {
        return Err(format!(
            "there is no shell in this chat: its folder holds the file of a model key ({}), and Linux cannot close one file in an \
             open folder. The file tools still work. For a shell, pick a folder for this chat that does not hold that file, or move \
             the key (and the folder `keys` beside it) out of the folders of your chats, name the key's new place in \
             PURRCLAWS_GLM_KEY_FILE and start purrclaws again.",
            file.display()
        ));
    }
    let mut policy = confine::build_policy(confine::ConfineMode::Workspace, &root, &[], &[], true);
    for file in closed.iter().filter_map(|f| f.canonicalize().ok()) {
        // the sandbox on Linux knows only what may be read, so the folders above the file are replaced by what else is in
        // them
        policy.read_roots = policy.read_roots.map(|roots| roots.into_iter().flat_map(|r| all_but(r, &file)).collect());
        policy.deny_read.push(file);
    }
    let gone = || String::from("the sandbox for commands is not there any more");
    let cmd = confine::confined_command(command, &policy).ok_or_else(gone)?;
    if cfg!(target_os = "macos") { tighter(&cmd, &policy.deny_read).ok_or_else(gone) } else { Ok(walls::around(cmd, &policy.write_roots)) }
}

/// What thClaws' Seatbelt profile leaves open:
/// - It knows a file by its path. In a folder where the command may write, `mv secrets s; cat s/key` would open what is
///   closed at its own place, and `clonefile` copies a whole folder without a look at the files in it, from anywhere. So
///   neither what is closed nor a folder above it can be moved or cloned.
/// - `open some.app`, or an Apple event to a terminal, has another program do the work, and that one is in no sandbox.
/// - A command may end any program of this user: the server, and every chat with it. Its own it still may.
fn tighter(cmd: &tokio::process::Command, closed: &[PathBuf]) -> Option<tokio::process::Command> {
    let cmd = cmd.as_std();
    let mut args = cmd.get_args();
    // sandbox-exec -p <profile> sh -c <command>
    let profile = args.next().filter(|a| *a == "-p").and_then(|_| args.next())?.to_str()?;
    let places: BTreeSet<&Path> = closed.iter().flat_map(|p| p.ancestors()).collect();
    let mut rules =
        String::from("(deny lsopen appleevent-send)\n(deny signal)\n(allow signal (target self))\n(allow signal (target same-sandbox))\n");
    if !places.is_empty() {
        let places: String =
            places.iter().map(|p| format!(" (literal \"{}\")", p.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\""))).collect();
        rules.push_str(&format!("(deny file-write* file-clone{places})\n"));
    }
    let mut c = tokio::process::Command::new(cmd.get_program());
    c.arg("-p").arg(format!("{profile}{rules}")).args(args);
    Some(c)
}

/// The first key's file that is in `root`, named from there.
fn held(root: &Path, closed: &[PathBuf]) -> Option<PathBuf> {
    let root = root.canonicalize().ok()?;
    let files = closed.iter().filter_map(|f| f.canonicalize().ok()).filter(|f| f.is_file());
    files.filter_map(|f| f.strip_prefix(&root).ok().map(Path::to_path_buf)).next()
}

fn all_but(root: PathBuf, file: &Path) -> Vec<PathBuf> {
    if !file.starts_with(&root) {
        return vec![root];
    }
    let inside = std::fs::read_dir(&root).into_iter().flatten().flatten();
    // a link that leads to a folder above the file would open it again
    inside.filter_map(|e| e.path().canonicalize().ok().map(|to| (e.path(), to))).fold(Vec::new(), |mut all, (at, to)| {
        if at == to {
            all.extend(all_but(at, file));
        } else if !file.starts_with(&to) {
            all.push(to);
        }
        all
    })
}

impl Bash {
    fn holds_the_key(&self, value: &str) -> bool {
        self.key.len() >= 8 && value.contains(&self.key)
    }

    fn command(&self, mut cmd: tokio::process::Command, cwd: &Path) -> tokio::process::Command {
        for (k, v) in std::env::vars_os() {
            if self.holds_the_key(&v.to_string_lossy()) {
                cmd.env_remove(k);
            }
        }
        cmd.envs(QUIET.iter().copied());
        cmd.envs(self.env.iter().filter(|(_, v)| !self.holds_the_key(v)));
        let inherited = std::env::vars_os().filter_map(|(k, _)| k.into_string().ok());
        for k in inherited.chain(self.env.keys().cloned()).filter(|k| purr_engine::is_model_key(k)) {
            cmd.env_remove(k);
        }
        for k in NEVER {
            cmd.env_remove(k);
        }
        // skills address their own scripts by it, and follow the person's model
        cmd.env("THCLAWS_AGENT_DIR", workdir::current_workdir()).env("THCLAWS_MODEL", &self.model);
        // by it the next server knows that a process it is told to end is a command of ours
        cmd.envs(self.running.mark());
        cmd.current_dir(cwd).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(unix)]
        cmd.process_group(0);
        cmd
    }
}

#[async_trait]
impl Tool for Bash {
    fn name(&self) -> &'static str {
        "Bash"
    }
    fn description(&self) -> &'static str {
        BashTool::default().description()
    }
    fn input_schema(&self) -> Value {
        BashTool::default().input_schema()
    }
    fn requires_approval(&self, _input: &Value) -> bool {
        true
    }

    async fn call(&self, input: Value) -> thclaws_core::Result<String> {
        let asked = req_str(&input, "command")?.to_string();
        let cwd: PathBuf = Sandbox::check(input["cwd"].as_str().unwrap_or("."))?;
        let ms = input["timeout"].as_u64().or_else(|| input["timeout_secs"].as_u64().map(|s| s.saturating_mul(1000)));
        let limit = Duration::from_millis(ms.unwrap_or(TIMEOUT_MS).min(MAX_TIMEOUT_MS));

        // `npm install && npm run dev`: the install gets its time, the server after it goes to the background
        let server = is_server_command(&asked);
        let (command, alone) = match asked.rsplit_once("&&") {
            Some((before, last)) if server && whole(before) => (format!("{before}&& {{ {} & }}", last.trim()), false),
            _ => (asked.clone(), server),
        };
        // the first call finds out which sandbox this computer has, by running programs
        let cmd = {
            let closed = self.closed.clone();
            workdir::spawn_blocking_scoped(move || confined(&command, &closed)).await
        };
        let cmd = cmd.map_err(|_| Error::Tool("the sandbox for commands broke down".into()))?.map_err(Error::Tool)?;

        let mut child = self.command(cmd, &cwd).spawn().map_err(|e| Error::Tool(format!("could not start the command: {e}")))?;
        // from here on, however this ends (also by being dropped), the command and its children end with it
        let mut group = Group::of(&child, &self.running);
        let (out, err) = (Pipe::read(child.stdout.take()), Pipe::read(child.stderr.take()));
        match tokio::time::timeout(if alone { SERVER_START } else { limit }, child.wait()).await {
            Err(_) if alone => {
                group.leave();
                let said = Pipe::take(out, err, Duration::from_millis(200)).await.0;
                Ok(format!("Server started and running in background. The process goes on after this tool returns.\n{said}")
                    .trim_end()
                    .into())
            }
            Err(_) => {
                drop(group);
                let said = Pipe::take(out, err, Duration::from_millis(200)).await.0;
                Err(Error::Tool(format!("stopped after {} s, its time limit. What it said until then:\n{said}", limit.as_secs())))
            }
            Ok(Err(e)) => Err(Error::Tool(format!("the command was lost: {e}"))),
            Ok(Ok(status)) => {
                // what it put in the background on purpose goes on
                group.leave();
                let (mut said, held) = Pipe::take(out, err, if server { SERVER_START } else { Duration::from_secs(2) }).await;
                if !status.success() {
                    said.push_str(&format!("\n{EXIT}{}]", status.code().unwrap_or(-1)));
                }
                if held {
                    said.push_str("\n(a program this command started is still running and holds its output; not waiting for it)");
                }
                // thClaws' own hint names a setting that switches the sandbox off; there is none here
                if confine::denied_hint(&said).is_some() {
                    said.push_str(
                        "\n\nnote: the sandbox may have refused this. Commands here write only in the working directory, the temporary \
                         folder and the caches of package managers, and do not ",
                    );
                    said.push_str(if cfg!(target_os = "macos") {
                        "start setuid programs (ps, sudo) or apps (open)."
                    } else {
                        "read /proc."
                    });
                }
                Ok(said.trim_start_matches('\n').into())
            }
        }
    }
}

/// Does this end outside of quotes? The `&&` of `echo "a && vite"` is no place to cut a command.
fn whole(command: &str) -> bool {
    let mut open = None;
    let mut chars = command.chars();
    while let Some(c) = chars.next() {
        match (open, c) {
            (None | Some('"'), '\\') => drop(chars.next()),
            (None, '"' | '\'') => open = Some(c),
            (Some(o), c) if o == c => open = None,
            _ => {}
        }
    }
    open.is_none()
}

const EXIT: &str = "[exit code ";

/// Did the command end with an error? (Its text says so; for the model that is an answer like any other.)
pub fn failed(output: &str) -> bool {
    output.lines().any(|l| l.strip_prefix(EXIT).and_then(|r| r.strip_suffix(']')).is_some_and(|n| n.parse::<i32>().is_ok()))
}

/// Kills the command's whole process group when it is dropped: the shell, and everything it started.
struct Group {
    running: Arc<Running>,
    number: Option<i32>,
    #[cfg(unix)]
    leader: Option<rustix::process::Pid>,
    /// when the server is killed, nobody is left to drop this
    watched: Option<purr_guard::Watched>,
}

impl Group {
    fn of(child: &tokio::process::Child, running: &Arc<Running>) -> Self {
        let number = child.id().and_then(|id| i32::try_from(id).ok());
        running.began(number);
        Self {
            running: running.clone(),
            number,
            #[cfg(unix)]
            leader: number.and_then(rustix::process::Pid::from_raw),
            watched: Some(purr_guard::watch(child.id())),
        }
    }
    fn leave(&mut self) {
        #[cfg(unix)]
        {
            self.leader = None;
            if let Some(w) = self.watched.take() {
                w.leave();
            }
        }
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Some(p) = self.leader.take() {
            let _ = rustix::process::kill_process_group(p, rustix::process::Signal::KILL);
        }
        self.running.over(self.number);
    }
}

/// Reads a pipe to its end, also after somebody took what was there: a program in the background that writes into a closed
/// pipe would die of it.
struct Pipe {
    seen: Arc<Mutex<Vec<u8>>>,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl Pipe {
    fn read(from: Option<impl AsyncRead + Unpin + Send + 'static>) -> Self {
        let seen: Arc<Mutex<Vec<u8>>> = Arc::default();
        let to = seen.clone();
        let task = from.map(|mut from| {
            tokio::spawn(async move {
                let mut buf = vec![0; 8192];
                while let Ok(n @ 1..) = from.read(&mut buf).await {
                    let mut s = lock(&to);
                    let room = KEEP.saturating_sub(s.len()).min(n);
                    s.extend_from_slice(&buf[..room]);
                }
            })
        });
        Self { seen, task }
    }

    /// What both said, in thClaws' form, and whether somebody still holds them after `patience`.
    async fn take(out: Self, err: Self, patience: Duration) -> (String, bool) {
        let (a, b) = (out.task, err.task);
        let both = async {
            for t in [a, b].into_iter().flatten() {
                let _ = t.await;
            }
        };
        let held = tokio::time::timeout(patience, both).await.is_err();
        let text = |p: &Arc<Mutex<Vec<u8>>>| String::from_utf8_lossy(&std::mem::take(&mut *lock(p))).trim_end_matches('\n').to_string();
        let (mut said, complaints) = (text(&out.seen), text(&err.seen));
        if !complaints.is_empty() {
            said.push_str(&format!("\n[stderr]\n{complaints}"));
        }
        (said.trim_start_matches('\n').into(), held)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_exit_code_is_seen_and_a_text_about_one_is_not() {
        assert!(failed("no such file\n[exit code 2]"));
        assert!(failed("[exit code 2]\n\n[bash.sandbox=workspace] note: …"));
        assert!(!failed("all good") && !failed("it said [exit code 2] before") && !failed("[exit code x]"));
    }

    #[test]
    fn a_command_is_not_cut_inside_quotes() {
        assert!(whole("npm install ") && whole(r#"echo "it's" "#) && whole(r#"echo \" "#));
        assert!(!whole(r#"echo "a "#) && !whole("echo 'a \\' '") && !whole(r#"echo "a\" "#));
    }

    #[test]
    fn what_the_profile_of_a_mac_gets_on_top() {
        let mut c = tokio::process::Command::new("/usr/bin/sandbox-exec");
        c.args(["-p", "(version 1)\n", "sh", "-c", "mv a b"]);
        let c = tighter(&c, &["/h/a \"b\"/key".into(), "/h/.ssh".into()]).unwrap();
        let args: Vec<_> = c.as_std().get_args().map(|a| a.to_string_lossy()).collect();
        assert_eq!(
            args[1],
            "(version 1)\n(deny lsopen appleevent-send)\n(deny signal)\n(allow signal (target self))\n(allow signal (target same-sandbox))\n(deny file-write* file-clone (literal \"/\") (literal \"/h\") (literal \"/h/.ssh\") (literal \"/h/a \\\"b\\\"\") (literal \"/h/a \\\"b\\\"/key\"))\n"
        );
        assert_eq!(args[2..], ["sh", "-c", "mv a b"]);
        assert!(tighter(&tokio::process::Command::new("bwrap"), &[]).is_none(), "another sandbox than the one we know");
    }

    #[test]
    fn the_environment_has_the_folders_variables_and_no_key() {
        let env = [("FROM_ENVRC", "yes"), ("SNEAKY", "x made-up-key-1234 y"), ("ZAI_API_KEY", "other"), ("HF_TOKEN", "other")];
        let b = Bash {
            env: env.map(|(k, v)| (k.into(), v.into())).into(),
            key: "made-up-key-1234".into(),
            model: "m".into(),
            closed: vec![],
            running: Arc::default(),
        };
        let cmd = b.command(tokio::process::Command::new("true"), Path::new("/"));
        let set: BTreeMap<String, Option<String>> =
            cmd.as_std().get_envs().map(|(k, v)| (k.to_string_lossy().into_owned(), v.map(|v| v.to_string_lossy().into_owned()))).collect();
        assert_eq!(set["FROM_ENVRC"].as_deref(), Some("yes"));
        assert!(!set.contains_key("SNEAKY"));
        assert_eq!(set["ZAI_API_KEY"], None, "taken away");
        assert_eq!(set["HF_TOKEN"], None, "a key of any model service the server knows");
        assert_eq!(set["TERM"].as_deref(), Some("dumb"));
    }
}
