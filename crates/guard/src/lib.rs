//! Nothing outlives the server, however it ends.
//!
//! A server that is told to stop ends its programs itself. One that is killed (`kill -9`, out of memory, a panic that
//! aborts) cannot: a shell command goes on, and a plugin that does not look at its closed stdin spins for ever. So the
//! server starts a second, very small process of its own program, the guard, and holds a pipe to it. It says into the pipe
//! which process groups it started. When the pipe closes, whatever the reason, the guard ends those that are left.
//!
//! Why not `PR_SET_PDEATHSIG`: it is sent when the *thread* that started the program ends, and threads of an async runtime
//! come and go. It also covers only the program itself, not what that one started, and there is none on macOS.
//!
//! ```no_run
//! // first thing in main: the guard is this same program with another first argument
//! purr_guard::run_if_asked();
//! // once, when the server starts
//! purr_guard::start();
//! // for every program that leads a process group of its own; dropped when it was waited for
//! # let child = std::process::Command::new("true").spawn().unwrap();
//! let watched = purr_guard::watch(child.id());
//! # drop(watched);
//! ```
//!
//! What it finds:
//! - On Linux: the group, everything in its session (the jobs of a shell in a terminal have groups of their own) and
//!   everything they started, in whatever group. On macOS: the group.
//! - Not found: a program that put itself in a session of its own and whose parent had ended already when the server was
//!   killed (a real daemon).
//! - Let alone on purpose: herdr's server, also while the `herdr` in a terminal of ours that started it is still its
//!   parent. Its panes hold the person's other work.
//!
//! Without [`start`] (tests, another program that uses the SDKs) nothing is watched and nothing changes.

#[cfg(unix)]
mod left;

use std::collections::HashSet;
use std::io::Write;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

const ARGUMENT: &str = "__guard";
/// Its name among the processes: not the server's, so `pkill -9 purrclaws` leaves the guard alive to do its work.
const NAME: &str = "purr-guard";

static TELL: OnceLock<Mutex<Sender<Word>>> = OnceLock::new();

enum Word {
    /// a group that runs
    On(u32),
    /// it ended, and was waited for
    Off(u32),
    /// its leader ended and left something running on purpose
    Left(u32),
    /// the server ends by itself; answered when the guard was told
    Bye(Sender<()>),
}

/// Is this process meant to be the guard? Then this does the guard's work and never returns. Call it first in `main`.
pub fn run_if_asked() {
    if std::env::args_os().nth(1).is_some_and(|a| a == ARGUMENT) {
        #[cfg(unix)]
        left::guard();
        std::process::exit(0);
    }
}

/// Start the guard. Once per process; a second call does nothing.
pub fn start() {
    let (tell, told) = mpsc::channel();
    if TELL.set(Mutex::new(tell)).is_err() {
        return;
    }
    let mut guard = Guard::default();
    guard.begin();
    let _ = std::thread::Builder::new().name("guard".into()).spawn(move || {
        loop {
            match told.recv_timeout(Duration::from_secs(20)) {
                Ok(Word::Bye(done)) => {
                    guard.say("bye");
                    let _ = done.send(());
                    return;
                }
                Ok(w) => guard.hear(w),
                Err(RecvTimeoutError::Timeout) => guard.look(),
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    });
}

/// The server ends by itself and has ended its programs. What a command left running on purpose may stay.
pub fn bye() {
    let (done, wait) = mpsc::channel();
    tell(Word::Bye(done));
    let _ = wait.recv_timeout(Duration::from_millis(500));
}

fn tell(w: Word) {
    if let Some(t) = TELL.get() {
        let _ = t.lock().unwrap_or_else(|p| p.into_inner()).send(w);
    }
}

/// A program that runs. Dropping it says that it ended: do that after the program was waited for, never before.
#[derive(Debug)]
#[must_use = "dropped at once, nothing is watched"]
pub struct Watched(u32);

/// Watch the process group this process leads (`process_group(0)`, a pseudo-terminal's program).
pub fn watch(leader: impl Into<Option<u32>>) -> Watched {
    let pid = leader.into().filter(|p| *p > 1).unwrap_or(0);
    if pid != 0 {
        tell(Word::On(pid));
    }
    Watched(pid)
}

impl Watched {
    /// Its leader ended and may have left something in the background on purpose (`npm run dev &`). That goes on when the
    /// server ends by itself, and ends with one that was killed: then nobody would know of it any more.
    pub fn leave(mut self) {
        let pid = std::mem::take(&mut self.0);
        if pid != 0 {
            tell(Word::Left(pid));
        }
    }
}
impl Drop for Watched {
    fn drop(&mut self) {
        if self.0 != 0 {
            tell(Word::Off(self.0));
        }
    }
}

/// The server's side: the guard's process, and what it has to know if it must be started again.
#[derive(Default)]
struct Guard {
    process: Option<(Child, ChildStdin)>,
    groups: HashSet<u32>,
    starts: u32,
}

impl Guard {
    fn begin(&mut self) {
        // somebody ends it again and again: rather no guard than a loop
        self.starts += 1;
        if self.starts > 5 {
            return;
        }
        // on Linux this name is the running program itself, also after an update replaced its file
        let own = if cfg!(target_os = "linux") { Ok("/proc/self/exe".into()) } else { std::env::current_exe() };
        let Ok(own) = own else { return };
        let mut c = Command::new(own);
        // nothing of the server's: no key in its environment, no folder it holds, no terminal
        c.arg(ARGUMENT).env_clear().current_dir("/").stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            // a group of its own: Ctrl-C is for the server
            c.arg0(NAME).process_group(0);
        }
        match c.spawn() {
            Ok(mut child) => self.process = child.stdin.take().map(|i| (child, i)),
            Err(e) => eprintln!("purrclaws: no guard ({e}): programs may stay behind when this server is killed"),
        }
    }

    fn hear(&mut self, w: Word) {
        let line = match w {
            Word::On(p) => {
                self.groups.insert(p);
                format!("+{p}")
            }
            Word::Left(p) => {
                // the guard forgets it when nothing of it is left; here only what is needed after a restart of the guard
                self.groups.remove(&p);
                format!("~{p}")
            }
            Word::Off(p) => {
                self.groups.remove(&p);
                format!("-{p}")
            }
            Word::Bye(_) => return,
        };
        self.say(&line);
    }

    fn say(&mut self, line: &str) {
        let Some((_, to)) = &mut self.process else { return };
        if to.write_all(format!("{line}\n").as_bytes()).is_err() {
            self.again();
        }
    }

    /// Does the guard still live?
    fn look(&mut self) {
        if let Some((child, _)) = &mut self.process
            && matches!(child.try_wait(), Ok(Some(_)))
        {
            self.again();
        }
    }

    fn again(&mut self) {
        if let Some((mut child, _)) = self.process.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.begin();
        let all: String = self.groups.iter().map(|p| format!("+{p}\n")).collect();
        if let Some((_, to)) = &mut self.process {
            let _ = to.write_all(all.as_bytes());
        }
    }
}
