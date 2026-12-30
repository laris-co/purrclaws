//! The walls the kernel keeps around work on a turn's folder.
//!
//! thClaws checks a path and then opens it. Between the two a command that still runs in the background (the person allowed
//! it once) can put a link in its place, and the server, which may open much more than that command may, reads or writes
//! what the link names. The same holds for the files this crate writes into the folder itself: the session, the long
//! answers of tools. No look at the path helps there, so the work is done on a thread that cannot open anything else:
//! Landlock on Linux, set for that one thread, which ends with the work.
//!
//! A Mac has nothing like it for a thread. There the checks of the paths are all there is.

use std::future::Future;
use std::path::PathBuf;

/// The files a piece of work can open. Everything else is "permission denied" for it, whoever owns it.
#[derive(Debug, Clone, Default)]
pub struct Reach {
    /// read, list and run
    pub read: Vec<PathBuf>,
    /// and change
    pub write: Vec<PathBuf>,
}

impl Reach {
    pub fn reading(dir: impl Into<PathBuf>) -> Self {
        Self { read: vec![dir.into()], write: vec![] }
    }
    pub fn writing(dir: impl Into<PathBuf>) -> Self {
        Self { read: vec![], write: vec![dir.into()] }
    }
    /// What a program of this computer needs to run (`pdftotext`), and the temporary folder for what it makes.
    pub fn and_programs(mut self) -> Self {
        self.read.extend(["/usr", "/bin", "/sbin", "/lib", "/lib32", "/lib64", "/etc", "/opt", "/nix"].map(PathBuf::from));
        self.write.extend([std::env::temp_dir(), "/dev/null".into()]);
        self
    }
}

/// From here on this thread, and every thread and program it starts, opens only what is in `reach`. There is no way back.
#[cfg(target_os = "linux")]
fn shut(reach: &Reach) -> Result<(), String> {
    use landlock::{ABI, Access, AccessFs, Ruleset, RulesetAttr, RulesetCreatedAttr, path_beneath_rules};
    let all = AccessFs::from_all(ABI::V5);
    // a kernel that knows less keeps what it knows; one without Landlock keeps nothing, and the checks of the paths remain
    let set = || {
        Ruleset::default()
            .handle_access(all)?
            .create()?
            .add_rules(path_beneath_rules(&reach.read, AccessFs::from_read(ABI::V5)))?
            .add_rules(path_beneath_rules(&reach.write, all))?
            .restrict_self()
    };
    set().map(drop).map_err(|e| format!("this folder could not be closed off: {e}"))
}
#[cfg(not(target_os = "linux"))]
fn shut(_reach: &Reach) -> Result<(), String> {
    Ok(())
}

const BROKE: &str = "the work on this folder broke down";

/// Work on files, behind the walls. It waits: call it off the async threads.
pub fn run<T: Send>(reach: &Reach, work: impl FnOnce() -> T + Send) -> Result<T, String> {
    std::thread::scope(|s| {
        let t = std::thread::Builder::new().name("folder".into()).spawn_scoped(s, || shut(reach).map(|()| work()));
        t.map_err(|e| format!("{BROKE}: {e}"))?.join().unwrap_or_else(|_| Err(BROKE.into()))
    })
}

/// The same for async work, which gets a runtime of its own: a thread of the server's that it started would stay behind the
/// walls and go on with somebody else's work.
pub async fn call<T: Send + 'static>(reach: Reach, work: impl Future<Output = T> + Send + 'static) -> Result<T, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let job = move || {
        let done = shut(&reach).and_then(|()| {
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| format!("{BROKE}: {e}"))?;
            let out = rt.block_on(work);
            // work that was stopped may still read a file: it ends by itself, and nobody waits for it
            rt.shutdown_background();
            Ok(out)
        });
        let _ = tx.send(done);
    };
    std::thread::Builder::new().name("folder".into()).spawn(job).map_err(|e| format!("{BROKE}: {e}"))?;
    rx.await.unwrap_or_else(|_| Err(BROKE.into()))
}

/// The first argument of this program when it is the second half of [`around`].
const MORE: &str = "__confine-more";

/// Call this first in `main` of every program that uses this crate: thClaws runs shell commands in a kernel sandbox by
/// starting the program again, with `__confine` as its first argument, and this crate adds a second one the same way.
pub fn maybe_handle_confine_subcommand() {
    #[cfg(target_os = "linux")]
    more();
    thclaws_core::confine::maybe_handle_confine_subcommand();
}

/// thClaws' sandbox for a command says where it may create, write and delete. It says nothing of `truncate`, which empties a
/// file without opening it, nor of signals: a command could empty the list of people and kill the server. This puts what is
/// missing around it (as far as the kernel knows it: `truncate` from Linux 6.2 on, signals and abstract sockets from 6.12).
pub fn around(cmd: tokio::process::Command, write: &[PathBuf]) -> tokio::process::Command {
    let inner = cmd.as_std();
    // elsewhere (Seatbelt) the sandbox knows every way to write already
    let Some(me) = std::env::current_exe().ok().filter(|_| cfg!(target_os = "linux")) else { return cmd };
    let mut out = tokio::process::Command::new(me);
    out.arg(MORE);
    // folders only: the others are devices and this program's own pipes, and nobody can make those shorter
    for w in write.iter().filter(|w| w.is_dir() && !w.starts_with("/dev") && !w.starts_with("/proc")) {
        out.arg(w);
    }
    out.arg("--").arg(inner.get_program()).args(inner.get_args());
    out
}

#[cfg(target_os = "linux")]
fn more() {
    use std::os::unix::process::CommandExt;
    let mut args = std::env::args_os().skip(1);
    if args.next().is_none_or(|a| a != MORE) {
        return;
    }
    let write: Vec<PathBuf> = args.by_ref().take_while(|a| a != "--").map(PathBuf::from).collect();
    let why = match (args.next(), shut_more(&write)) {
        (Some(program), Ok(())) => std::process::Command::new(program).args(args).exec().to_string(),
        (_, Err(e)) => e,
        (None, _) => "no command".into(),
    };
    eprintln!("the sandbox for commands did not start: {why}");
    std::process::exit(126);
}

#[cfg(target_os = "linux")]
fn shut_more(write: &[PathBuf]) -> Result<(), String> {
    use landlock::{AccessFs, Ruleset, RulesetAttr, RulesetCreatedAttr, Scope, make_bitflags, path_beneath_rules};
    let set = || {
        Ruleset::default()
            .handle_access(AccessFs::Truncate)?
            .scope(make_bitflags!(Scope::{AbstractUnixSocket | Signal}))?
            .create()?
            .add_rules(path_beneath_rules(write, AccessFs::Truncate))?
            .restrict_self()
    };
    set().map(drop).map_err(|e| e.to_string())
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::path::Path;

    use super::*;

    #[tokio::test]
    async fn behind_the_walls_there_is_only_the_folder() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().canonicalize().unwrap();
        let (mine, other) = (root.join("mine"), root.join("other"));
        for d in [&mine, &other] {
            std::fs::create_dir(d).unwrap();
            std::fs::write(d.join("a"), "text").unwrap();
        }
        std::os::unix::fs::symlink(other.join("a"), mine.join("link")).unwrap();
        let tries = |mine: &Path, other: &Path| {
            [
                std::fs::read(mine.join("a")).is_ok(),
                std::fs::write(mine.join("b"), "x").is_ok(),
                std::fs::read(other.join("a")).is_ok(),
                std::fs::read(mine.join("link")).is_ok(),
                std::fs::write(mine.join("link"), "x").is_ok(),
                std::fs::read_dir(other).is_ok(),
                std::fs::read("/proc/self/environ").is_ok(),
            ]
        };
        let only_mine = [true, true, false, false, false, false, false];
        assert_eq!(run(&Reach::writing(&mine), || tries(&mine, &other)).unwrap(), only_mine);
        assert!(!run(&Reach::reading(&mine), || tries(&mine, &other)).unwrap()[1], "reading is not writing");
        let (m, o) = (mine.clone(), other.clone());
        // also on a thread the work starts
        let there = async move { tokio::task::spawn_blocking(move || tries(&m, &o)).await.unwrap() };
        assert_eq!(call(Reach::writing(&mine), there).await.unwrap(), only_mine);
        // and this thread is as free as before
        assert!(std::fs::read(other.join("a")).is_ok());
        assert_eq!(std::fs::read(other.join("a")).unwrap(), b"text");
        assert!(run(&Reach::default(), || -> () { panic!("on purpose") }).is_err());
    }
}
