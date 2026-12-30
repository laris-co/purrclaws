//! The commands that run now, written down: a server that is killed hard cannot stop them, so the next one does. (In a
//! container they end with it anyway.) Linux only: elsewhere nothing says that a process is still the one it was.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::lock;

#[derive(Default)]
pub struct Running {
    file: Option<PathBuf>,
    /// the leaders of their process groups, and when each was started
    now: Mutex<BTreeMap<i32, String>>,
}

impl Running {
    /// Ends what the server before this one left, and writes its own there from now on.
    pub fn at(file: PathBuf) -> Self {
        end_all(&file);
        Self { file: Some(file), now: Mutex::default() }
    }
    pub fn began(&self, leader: Option<i32>) {
        if let Some((pid, at)) = leader.and_then(|p| Some((p, started(p)?))) {
            self.change(|n| n.insert(pid, at).is_none());
        }
    }
    /// It ended, or it goes on because somebody wanted it to.
    pub fn over(&self, leader: Option<i32>) {
        if let Some(pid) = leader {
            self.change(|n| n.remove(&pid).is_some());
        }
    }
    fn change(&self, what: impl FnOnce(&mut BTreeMap<i32, String>) -> bool) {
        let mut now = lock(&self.now);
        if what(&mut now)
            && let Some(f) = &self.file
        {
            let all: String = now.iter().map(|(pid, at)| format!("{pid} {at}\n")).collect();
            let part = f.with_extension("part");
            let _ = f.parent().map(std::fs::create_dir_all);
            let _ = std::fs::write(&part, all).and_then(|()| std::fs::rename(&part, f));
        }
    }
}

/// When a process was started, as the kernel says it, with the start of the computer: a number is given out again some day.
fn started(pid: i32) -> Option<String> {
    let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // the name stands in brackets and may hold anything; the 22nd field is the 20th behind it
    Some(format!("{} {}", stat.rsplit_once(") ")?.1.split_whitespace().nth(19)?, boot.trim()))
}

/// Which of the written ones still are what they were. The file may stand where a command of an agent writes, so no line
/// of it may name 1: a signal to "the group of 1" goes to every process this user has.
fn left_over(text: &str) -> Vec<i32> {
    let lines = text.lines().filter_map(|l| l.split_once(' '));
    let ours = lines.filter_map(|(p, at)| Some((p.parse::<i32>().ok()?, at)));
    ours.filter(|(pid, at)| *pid > 1 && started(*pid).as_deref() == Some(*at)).map(|(pid, _)| pid).collect()
}

fn end_all(file: &Path) {
    // only a plain file is read: a pipe in its place would hold the start of the server for ever
    let plain = std::fs::symlink_metadata(file).is_ok_and(|m| m.is_file());
    let text = plain.then(|| std::fs::read_to_string(file).ok()).flatten().unwrap_or_default();
    for pid in left_over(&text) {
        #[cfg(unix)]
        if let Some(p) = rustix::process::Pid::from_raw(pid) {
            let _ = rustix::process::kill_process_group(p, rustix::process::Signal::KILL);
        }
    }
    let _ = std::fs::remove_file(file);
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::os::unix::process::{CommandExt, ExitStatusExt};

    use super::*;

    #[test]
    fn the_next_server_ends_what_the_last_one_left() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("here/commands");
        let sleep = || std::process::Command::new("sh").args(["-c", "sleep 77 & wait"]).process_group(0).spawn().unwrap();
        let (mut left, mut wanted, mut other) = (sleep(), sleep(), sleep());
        let id = |c: &std::process::Child| Some(c.id() as i32);
        let first = Running::at(file.clone());
        for c in [&left, &wanted] {
            first.began(id(c));
        }
        first.over(id(&wanted));
        // the number of a program that is not the one from then
        let text = std::fs::read_to_string(&file).unwrap();
        std::fs::write(&file, format!("{text}{} 1 {}\nrubbish\n", other.id(), text.split_whitespace().last().unwrap())).unwrap();
        drop(first);
        drop(Running::at(file.clone()));
        assert_eq!(left.wait().unwrap().signal(), Some(9));
        assert!(wanted.try_wait().unwrap().is_none() && other.try_wait().unwrap().is_none() && !file.exists());
        for c in [&mut wanted, &mut other] {
            let _ = rustix::process::kill_process_group(rustix::process::Pid::from_child(c), rustix::process::Signal::KILL);
            c.wait().unwrap();
        }
    }

    #[test]
    fn no_line_names_everybody() {
        let me = std::process::id() as i32;
        let line = |pid: i32| format!("{pid} {}\n", started(pid).unwrap());
        assert_eq!(left_over(&(line(1) + &line(me))), [me], "read only: nothing is signalled here");
    }
}
