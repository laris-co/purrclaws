//! The den: what only this server may open, on a computer it shares with the commands of its agents.
//!
//! In the container those commands run as the same user as the server, so a file's owner says nothing. A group does: `den`,
//! which only the server has, and which no program it starts ever gets.
//!
//! - The entrypoint starts the server as root. [`enter`], the first thing `main` does, becomes the ordinary user for good
//!   and keeps `den` as its *saved* group only. An exec copies the effective group over the saved one, so whatever this
//!   server starts, by whatever library, has lost it, and there is no line of code that could forget to take it away.
//! - [`inside`] takes the group for one closure on one thread: file work on a path of the data folder ([`DenPath`], through
//!   `core::files`) and nothing else. The
//!   tools of thClaws run in this very process, on threads that never take it, so they are shut out too.
//! - A program with the server's own rights (the same user) could still look into the server: [`enter`] closes that as well
//!   (no `/proc/<pid>/mem`, `environ` or `fd`, no debugger).
//!
//! Why not `setpriv --egid=den` in the entrypoint: before Linux 6.17 an exec under no-new-privileges puts the effective
//! group back to the real one, so the server would start without `den` on most kernels in use, and only say that the fence
//! is off. (Tried on 6.8 and on 7.0: `scripts/proof/den.c`.)
//!
//! Without it (`cargo run`, a Mac) nothing changes: [`inside`] just runs its closure.

use std::path::{Path, PathBuf};
#[cfg(target_os = "linux")]
use std::sync::OnceLock;

#[cfg(target_os = "linux")]
use nix::unistd::{Gid, Group, Uid, User, getresgid, getresuid, setfsgid, setgroups, setresgid, setresuid};

/// The user the server becomes; the entrypoint says it. Without it a server that is started as root stays root.
pub const USER: &str = "PURRCLAWS_USER";
/// The name of the group, unless `PURRCLAWS_DEN` says another.
const GROUP: &str = "den";

#[cfg(target_os = "linux")]
static DEN: OnceLock<Gid> = OnceLock::new();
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

/// Does the fence hold around the data folder: does it open inside and stay shut outside, and can nobody put another one in
/// its place? Without a fence there is nothing to look at.
pub fn check(folder: &Path) -> Result<(), String> {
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

/// A path in the data folder. `Settings::data` makes them and nobody else, so the type says what may be opened from inside: a
/// path that came from a team file, a bot's folder or a request is a plain `Path`, and `core::files` opens it as anybody,
/// also when it names a file in here. (A soul in a charter that says `/var/lib/purrclaws/data/owner-token` is refused, like
/// the command that wrote it there.) It does not turn into a `&Path` by itself, on purpose: whoever takes one opens the file as
/// anybody, which works on your computer and is refused in the container.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DenPath(PathBuf);

impl DenPath {
    /// The data folder itself.
    pub(crate) fn folder(at: &Path) -> Self {
        Self(at.to_path_buf())
    }
    /// Something in this folder. A name leads down and nowhere else: one with `..` or a slash in front names nothing.
    pub fn join(&self, part: impl AsRef<Path>) -> Self {
        let down = |p: &Path| p.components().all(|c| matches!(c, std::path::Component::Normal(_)));
        Self(self.0.join(Some(part.as_ref()).filter(|p| down(p)).unwrap_or(Path::new(".no-such-name"))))
    }
    pub fn with_file_name(&self, name: &str) -> Self {
        Self(self.0.parent().unwrap_or(&self.0).to_path_buf()).join(name)
    }
    // what a name says without a look at the disk
    pub fn file_name(&self) -> Option<&std::ffi::OsStr> {
        self.0.file_name()
    }
    pub fn extension(&self) -> Option<&std::ffi::OsStr> {
        self.0.extension()
    }
    pub fn display(&self) -> std::path::Display<'_> {
        self.0.display()
    }
    /// What is in this folder, in no order; nothing when there is no folder.
    pub fn list(&self) -> Vec<Self> {
        let names = |d: std::fs::ReadDir| d.flatten().map(|e| Self(e.path())).collect();
        inside(|| std::fs::read_dir(&self.0).map(names).unwrap_or_default())
    }
}
/// For the tests in this crate, which have no fence. Without it `std::fs` takes no path of the data folder, on purpose.
#[cfg(test)]
impl AsRef<Path> for DenPath {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}
impl serde::Serialize for DenPath {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(s)
    }
}

/// Where a file is, and with which right it is opened.
pub trait Place {
    fn path(&self) -> &Path;
    fn work<T>(&self, work: impl FnOnce() -> T) -> T;
}
impl Place for DenPath {
    fn path(&self) -> &Path {
        &self.0
    }
    fn work<T>(&self, work: impl FnOnce() -> T) -> T {
        inside(work)
    }
}
impl Place for Path {
    fn path(&self) -> &Path {
        self
    }
    fn work<T>(&self, work: impl FnOnce() -> T) -> T {
        work()
    }
}
impl Place for PathBuf {
    fn path(&self) -> &Path {
        self
    }
    fn work<T>(&self, work: impl FnOnce() -> T) -> T {
        work()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_a_fence_it_only_runs_the_work() {
        assert!(!is_on());
        assert!(check(Path::new("/nowhere")).is_ok());
        assert_eq!(inside(|| inside(|| 7)), 7);
    }

    #[test]
    fn a_name_leads_down_and_nowhere_else() {
        let d = DenPath::folder(Path::new("/data"));
        assert_eq!(d.join("rooms").join("a.json").path(), Path::new("/data/rooms/a.json"));
        assert_eq!(d.join("backups/prefs").with_file_name("x").path(), Path::new("/data/backups/x"));
        for no in ["..", "../users.json", "a/../../x", "/etc/passwd", "./x"] {
            assert_eq!(d.join(no).path(), Path::new("/data/.no-such-name"), "{no}");
        }
    }

    #[test]
    fn a_test_never_changes_its_user() {
        assert_eq!(enter(), Ok(()));
    }
}
