//! The den: what only this server may open, on a computer it shares with the commands of its agents.
//!
//! In the container those commands run as the same user as the server, so a file's owner says nothing. A group does: `den`,
//! which only the server has, and which no program it starts ever gets.
//!
//! - The entrypoint starts the server as root. [`enter`], the first thing `main` does, becomes the ordinary user for good
//!   and keeps `den` as its *saved* group only. An exec copies the effective group over the saved one, so whatever this
//!   server starts, by whatever library, has lost it, and there is no line of code that could forget to take it away.
//! - [`inside`] takes the group for one closure on one thread: file work on the data folder ([`at`]) and nothing else. The
//!   tools of thClaws run in this very process, on threads that never take it, so they are shut out too.
//! - A program with the server's own rights (the same user) could still look into the server: [`enter`] closes that as well
//!   (no `/proc/<pid>/mem`, `environ` or `fd`, no debugger).
//!
//! Why not `setpriv --egid=den` in the entrypoint: until Linux 6.17 or so an exec under no-new-privileges puts the effective
//! group back to the real one, so the server would start without `den` on most kernels in use, and only say that the fence
//! is off. (Tried on 6.8 and on 7.0: `scripts/proof/den.c`.)
//!
//! Without it (`cargo run`, a Mac) nothing changes: [`inside`] just runs its closure.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

#[cfg(target_os = "linux")]
use nix::unistd::{Gid, Group, Uid, User, getresgid, getresuid, setfsgid, setgroups, setresgid, setresuid};

/// The user the server becomes; the entrypoint says it. Without it a server that is started as root stays root.
pub const USER: &str = "PURRCLAWS_USER";
/// The name of the group, unless `PURRCLAWS_DEN` says another.
const GROUP: &str = "den";

#[cfg(target_os = "linux")]
static DEN: OnceLock<Gid> = OnceLock::new();
/// What is behind the fence: folders with all that is in them, and single files.
static CLOSED: OnceLock<Vec<PathBuf>> = OnceLock::new();

/// Is the fence on: does this process have what its children do not?
pub fn is_on() -> bool {
    #[cfg(target_os = "linux")]
    return DEN.get().is_some();
    #[cfg(not(target_os = "linux"))]
    false
}

/// Become the ordinary user and keep the den. The first thing `main` does: no other thread may exist yet. An error means
/// that the server must not start: it would run as root, or believe in a fence that is not there.
#[cfg(target_os = "linux")]
pub fn enter() -> Result<(), String> {
    let Some(name) = std::env::var(USER).ok().filter(|n| !n.is_empty() && Uid::effective().is_root()) else { return Ok(()) };
    let group = std::env::var("PURRCLAWS_DEN").ok().filter(|n| !n.is_empty()).unwrap_or_else(|| GROUP.into());
    let user = User::from_name(&name).ok().flatten().filter(|u| !u.uid.is_root()).ok_or(format!("there is no user {name} to run as"))?;
    let den = Group::from_name(&group).ok().flatten().ok_or(format!("there is no group {group}"))?.gid;
    if den == user.gid {
        return Err(format!("{group} is {name}'s own group: everything {name} starts would have it"));
    }
    become_user(&user, den).map_err(|e| format!("could not become {name}: {e}"))?;
    let _ = DEN.set(den);
    Ok(())
}
#[cfg(not(target_os = "linux"))]
pub fn enter() -> Result<(), String> {
    Ok(())
}

// for good: no way back to root, no other group, no capability, nobody looks in
#[cfg(target_os = "linux")]
fn become_user(user: &User, den: Gid) -> Result<(), String> {
    let word = |what: &'static str| move |e: nix::Error| format!("{what}: {e}");
    // the kernel opens or shuts /proc of a process anew at every change of a group, by this setting: with 1 it would be
    // open after the first `inside`
    if std::fs::read_to_string("/proc/sys/fs/suid_dumpable").is_ok_and(|v| v.trim() == "1") {
        return Err("programs of one user may look into each other here. On the computer itself: sudo sysctl -w fs.suid_dumpable=0".into());
    }
    leave_capabilities();
    nix::sys::prctl::set_no_new_privs().map_err(word("no-new-privileges"))?;
    setgroups(&[]).map_err(word("the other groups"))?;
    setresgid(user.gid, user.gid, den).map_err(word("the group"))?;
    setresuid(user.uid, user.uid, user.uid).map_err(word("the user"))?;
    nix::sys::prctl::set_dumpable(false).map_err(word("closing /proc"))?;
    let (u, g) = (getresuid().map_err(word("the user"))?, getresgid().map_err(word("the group"))?);
    let right = [u.real, u.effective, u.saved].iter().all(|x| *x == user.uid) && g.real == user.gid && g.effective == user.gid;
    if !right || g.saved != den {
        return Err("the kernel did not do as asked".into());
    }
    if setresuid(Uid::from_raw(0), Uid::from_raw(0), Uid::from_raw(0)).is_ok() {
        return Err("the way back to root is open".into());
    }
    Ok(())
}

// becoming an ordinary user empties the capabilities one has; this empties what an exec could ever give
#[cfg(target_os = "linux")]
fn leave_capabilities() {
    use rustix::thread::{CapabilitySet, remove_capability_from_bounding_set};
    for n in 0..64 {
        // a kernel does not know all 64; without the right to do this, no-new-privileges holds alone
        let _ = remove_capability_from_bounding_set(CapabilitySet::from_bits_retain(1 << n));
    }
}

/// The data folder is behind the fence from here on, and so are single files that only root and the den may read (the model
/// key). First a look whether the folder's fence holds: it opens inside and stays shut outside, and nobody can put another
/// one in its place. Does nothing without a fence.
pub fn close(folder: &Path, files: &[&Path]) -> Result<(), String> {
    if !is_on() {
        return Ok(());
    }
    let look = || std::fs::read_dir(folder).map(drop);
    if let Err(e) = inside(look) {
        return Err(format!("the server cannot open its own folder {}: {e}", folder.display()));
    }
    let above = folder.parent().unwrap_or(folder);
    if look().is_ok() || std::fs::File::create_new(above.join(".fence")).is_ok() {
        let (f, up) = (folder.display(), above.display());
        return Err(format!(
            "{f} is open to every command of an agent. As root: chown root:root {up} && chmod 755 {up} && chown root:{GROUP} {f} && chmod 770 {f}"
        ));
    }
    let _ = CLOSED.set(std::iter::once(folder).chain(files.iter().copied()).map(Path::to_path_buf).collect());
    Ok(())
}

/// Run this with the den's right, on this thread only and only until it ends, however it ends. Nothing async can be in it:
/// a task that waits would leave the right with a thread that goes on to somebody else's work.
pub fn inside<T>(work: impl FnOnce() -> T) -> T {
    #[cfg(target_os = "linux")]
    let _back = DEN.get().map(|den| Back(setfsgid(*den)));
    work()
}

/// Start a program that holds something of ours: the omp host, a plugin. It does not get the den, but it is private from its
/// first instruction on: the image gives `bun` to the group den to run and not to read (mode 0715), and Linux shuts the
/// `/proc` of a program its starter cannot read. Started from outside the den the same `bun` is a program like any other.
pub fn private<T>(start: impl FnOnce() -> T) -> T {
    inside(start)
}

#[cfg(target_os = "linux")]
struct Back(Gid);
#[cfg(target_os = "linux")]
impl Drop for Back {
    fn drop(&mut self) {
        // to what it was: one of these may be inside another
        setfsgid(self.0);
    }
}

/// Work on this path: [`inside`] when it is behind the fence, as anybody when it is not. A path with `..` in it is never
/// taken for one of ours.
pub fn at<T>(path: &Path, work: impl FnOnce() -> T) -> T {
    if holds(path) { inside(work) } else { work() }
}

/// Is this path behind the fence?
pub fn holds(path: &Path) -> bool {
    let up = || path.components().any(|c| c == std::path::Component::ParentDir);
    CLOSED.get().is_some_and(|all| all.iter().any(|f| path.starts_with(f))) && !up()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_a_fence_it_only_runs_the_work() {
        assert!(!is_on());
        assert!(close(Path::new("/nowhere"), &[]).is_ok());
        assert_eq!(at(Path::new("/nowhere/x"), || inside(|| 7)), 7);
        assert!(!holds(Path::new("/nowhere/x")), "nothing is closed");
    }

    #[test]
    fn a_test_never_changes_its_user() {
        assert_eq!(enter(), Ok(()));
    }
}
