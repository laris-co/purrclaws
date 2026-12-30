//! The guard's own process: it reads what the server starts, and when the server is gone it ends what is left.

use std::collections::HashSet;
use std::io::BufRead;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process, kill_process_group, test_kill_process, test_kill_process_group};

/// A program that saw its stdin or its terminal close may write its last words for so long. Then it is asked, then made
/// to go. All of it is over well within 5 seconds.
const ASKED: Duration = Duration::from_millis(1500);
const MADE_TO: Duration = Duration::from_millis(2500);
const GIVE_UP: Duration = Duration::from_secs(10);
/// How often a group whose leader has ended is looked at: its number is free for another program once it is empty.
const SWEEP: Duration = Duration::from_secs(15);

#[derive(Default)]
struct Groups {
    run: HashSet<i32>,
    left: HashSet<i32>,
}

fn lock(g: &Mutex<Groups>) -> MutexGuard<'_, Groups> {
    g.lock().unwrap_or_else(|p| p.into_inner())
}

fn to_group(g: i32, s: Signal) {
    if let Some(p) = Pid::from_raw(g) {
        let _ = kill_process_group(p, s);
    }
}
fn group_is_there(g: i32) -> bool {
    Pid::from_raw(g).is_some_and(|p| test_kill_process_group(p).is_ok())
}

pub fn guard() {
    #[cfg(target_os = "linux")]
    let _ = rustix::thread::set_name(c"purr-guard");
    debug_assert_eq!(super::NAME, "purr-guard");
    let groups: Arc<Mutex<Groups>> = Arc::default();
    let swept = groups.clone();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(SWEEP);
            lock(&swept).left.retain(|g| group_is_there(*g));
        }
    });
    for line in std::io::stdin().lock().lines() {
        // not text any more, or an error: the server is not there
        let Ok(line) = line else { break };
        let mut g = lock(&groups);
        if line == "bye" {
            g.left.clear();
            continue;
        }
        let Some((what, pid)) = line.split_at_checked(1).and_then(|(w, p)| Some((w, p.parse::<i32>().ok().filter(|p| *p > 1)?))) else {
            continue;
        };
        match what {
            "+" => drop(g.run.insert(pid)),
            "-" => drop(g.run.remove(&pid)),
            _ => {
                g.run.remove(&pid);
                if group_is_there(pid) {
                    g.left.insert(pid);
                }
            }
        }
    }
    let groups: HashSet<i32> = {
        let g = lock(&groups);
        g.run.union(&g.left).copied().collect()
    };
    end(&groups);
}

fn end(groups: &HashSet<i32>) {
    if groups.is_empty() {
        return;
    }
    // Held still for a moment: a program that goes at once, now that its stdin is closed, would leave its children without
    // a parent, and nothing would say any more whose they were.
    groups.iter().for_each(|g| to_group(*g, Signal::STOP));
    let mut all = Family::of(groups);
    groups.iter().for_each(|g| to_group(*g, Signal::CONT));
    let since = Instant::now();
    let mut asked = false;
    while all.lives(groups) && since.elapsed() < GIVE_UP {
        // what they started in the meantime
        if since.elapsed() > MADE_TO {
            all.signal(groups, Signal::KILL);
        } else if since.elapsed() > ASKED && !asked {
            asked = true;
            all.signal(groups, Signal::TERM);
        }
        std::thread::sleep(Duration::from_millis(50));
        all.grow(groups);
    }
}

/// Every process of these groups and sessions, and all they started: a number and when it began, because a number is used
/// again.
#[derive(Default)]
struct Family(HashSet<(i32, u64)>);

impl Family {
    fn of(groups: &HashSet<i32>) -> Self {
        let mut f = Self::default();
        f.grow(groups);
        f
    }

    fn grow(&mut self, groups: &HashSet<i32>) {
        let table = table();
        // the ones that ended are let go: their number may come back
        self.0.retain(|x| table.iter().any(|p| (p.pid, p.began) == *x));
        let me = std::process::id() as i32;
        loop {
            let before = self.0.len();
            for p in table.iter().filter(|p| p.pid != me) {
                let ours = groups.contains(&p.group) || groups.contains(&p.session) || self.0.iter().any(|(n, _)| *n == p.parent);
                if ours {
                    self.0.insert((p.pid, p.began));
                }
            }
            if self.0.len() == before {
                return;
            }
        }
    }

    fn lives(&self, groups: &HashSet<i32>) -> bool {
        // without a table of processes (macOS) the groups are all that is known
        !self.0.is_empty() || (!cfg!(target_os = "linux") && groups.iter().any(|g| group_is_there(*g)))
    }

    fn signal(&self, groups: &HashSet<i32>, s: Signal) {
        if !cfg!(target_os = "linux") {
            return groups.iter().for_each(|g| to_group(*g, s));
        }
        for p in self.0.iter().filter_map(|(p, _)| Pid::from_raw(*p)) {
            if test_kill_process(p).is_ok() {
                let _ = kill_process(p, s);
            }
        }
    }
}

struct Process {
    pid: i32,
    parent: i32,
    group: i32,
    session: i32,
    /// clock ticks since the machine started
    began: u64,
}

/// The processes that run, from /proc. Empty where there is none. One that ended and waits for its parent does not count.
fn table() -> Vec<Process> {
    let names = std::fs::read_dir("/proc").into_iter().flatten().flatten();
    let pids = names.filter_map(|e| e.file_name().to_str()?.parse::<i32>().ok());
    pids.filter_map(|pid| parse(pid, &std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?)).collect()
}

fn parse(pid: i32, stat: &str) -> Option<Process> {
    // "7 (a name) S 1 7 7 …": the name may hold anything, also a bracket
    let mut f = stat.rsplit_once(')')?.1.split_ascii_whitespace();
    if matches!(f.next()?, "Z" | "X") {
        return None;
    }
    let mut n = || f.next()?.parse::<i32>().ok();
    let (parent, group, session) = (n()?, n()?, n()?);
    Some(Process { pid, parent, group, session, began: f.nth(15)?.parse().ok()? })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_of_the_table() {
        let stat = "7 (a) S (b) S 3 5 6 0 -1 4194560 1 0 0 0 1 2 0 0 20 0 1 0 12345 0 0 184 0 0";
        let p = parse(7, stat).unwrap();
        assert_eq!((p.pid, p.parent, p.group, p.session, p.began), (7, 3, 5, 6, 12345));
        assert!(parse(7, "7 (x) Z 3 5 6 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 1 0").is_none(), "one that ended");
        assert!(parse(7, "").is_none());
    }
}
