//! The guard's own process: it reads what the server starts, and when the server is gone it ends what is left.

use std::collections::HashSet;
use std::io::BufRead;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process, kill_process_group, test_kill_process, test_kill_process_group};

/// A program that saw its stdin or its terminal close may write its last words for so long. Then it is asked, then made
/// to go: all of it is over within 5 seconds, also on a busy machine.
const ASKED: Duration = Duration::from_millis(1000);
const MADE_TO: Duration = Duration::from_millis(2000);
const GIVE_UP: Duration = Duration::from_secs(10);
/// How often the guard looks who belongs to the groups. A few small files under /proc for each program that runs.
const LOOK: Duration = Duration::from_secs(2);

#[derive(Default)]
struct Groups {
    run: HashSet<i32>,
    left: HashSet<i32>,
    /// what the programs had started at the last look
    started: HashSet<(i32, u64)>,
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
    // shut like the server: an agent's command could otherwise open the pipe's other end in /proc/<pid>/fd and hold it,
    // and the guard would never hear that the server is gone
    #[cfg(target_os = "linux")]
    let _ = rustix::process::set_dumpable_behavior(rustix::process::DumpableBehavior::NotDumpable);
    debug_assert_eq!(super::NAME, "purr-guard");
    let groups: Arc<Mutex<Groups>> = Arc::default();
    let swept = groups.clone();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(LOOK);
            let mut g = lock(&swept);
            // the number of an empty group is free for another program
            g.left.retain(|g| group_is_there(*g));
            let all = g.run.iter().chain(&g.left).copied().collect::<Vec<_>>();
            drop(g);
            let started = below(all);
            lock(&swept).started = started;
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
    let (groups, started) = {
        let g = lock(&groups);
        (g.run.union(&g.left).copied().collect(), g.started.clone())
    };
    end(&groups, started);
}

/// Everything these started and what that started, by /proc/<pid>/task/<thread>/children. Empty where there is none.
fn below(mut todo: Vec<i32>) -> HashSet<(i32, u64)> {
    let mut all = HashSet::new();
    while let Some(pid) = todo.pop() {
        let Some(p) = read(pid).filter(|p| !let_alone(p) && all.insert((pid, p.began))) else { continue };
        for t in std::fs::read_dir(format!("/proc/{}/task", p.pid)).into_iter().flatten().flatten() {
            let of = std::fs::read_to_string(t.path().join("children")).unwrap_or_default();
            todo.extend(of.split_ascii_whitespace().filter_map(|c| c.parse::<i32>().ok()));
        }
    }
    all
}

fn end(groups: &HashSet<i32>, started: HashSet<(i32, u64)>) {
    if groups.is_empty() {
        return;
    }
    // Held still for a moment: a program that goes at once, now that its stdin is closed, would leave its children without
    // a parent, and nothing would say any more whose they were. For one that was faster than this, the last look counts.
    groups.iter().for_each(|g| to_group(*g, Signal::STOP));
    let mut all = Family(started);
    all.grow(groups);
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
struct Family(HashSet<(i32, u64)>);

impl Family {
    fn grow(&mut self, groups: &HashSet<i32>) {
        let table = table();
        // the ones that ended are let go: their number may come back
        self.0.retain(|x| table.iter().any(|p| (p.pid, p.began) == *x));
        let me = std::process::id() as i32;
        loop {
            let before = self.0.len();
            for p in table.iter().filter(|p| p.pid != me) {
                let ours = groups.contains(&p.group) || groups.contains(&p.session) || self.0.iter().any(|(n, _)| *n == p.parent);
                if ours && !let_alone(p) {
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

/// herdr's server holds the person's other work: every pane of it, with the agents in them. `herdr` starts it in a session
/// of its own but as its own child, so while the `herdr` that started it (in one of our terminals) still runs, it looks
/// like ours. It is nobody's leftover, and neither is what runs in it.
fn let_alone(p: &Process) -> bool {
    p.session == p.pid && std::fs::read(format!("/proc/{}/cmdline", p.pid)).is_ok_and(|c| is_herdr_server(&c))
}

/// `herdr server`, `herdr --session <name> server`: not a client of a session that is called `server`.
fn is_herdr_server(cmdline: &[u8]) -> bool {
    let words: Vec<&[u8]> = cmdline.split(|b| *b == 0).filter(|w| !w.is_empty()).collect();
    let [program, .., last] = words[..] else { return false };
    program.rsplit(|b| *b == b'/').next() == Some(b"herdr") && last == b"server" && words[words.len() - 2] != b"--session"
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
    pids.filter_map(read).collect()
}

fn read(pid: i32) -> Option<Process> {
    parse(pid, &std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?)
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
    fn which_is_herdrs_server() {
        let is = |words: &[&str]| is_herdr_server(words.iter().flat_map(|w| w.bytes().chain([0])).collect::<Vec<_>>().as_slice());
        assert!(is(&["/home/x/.local/bin/herdr", "server"]) && is(&["herdr", "--session", "team", "server"]));
        for other in [&["herdr"][..], &["herdr", "--session", "server"], &["herdr", "server", "stop"], &["sh", "server"], &["server"], &[]]
        {
            assert!(!is(other), "{other:?}");
        }
    }

    #[test]
    fn a_line_of_the_table() {
        let stat = "7 (a) S (b) S 3 5 6 0 -1 4194560 1 0 0 0 1 2 0 0 20 0 1 0 12345 0 0 184 0 0";
        let p = parse(7, stat).unwrap();
        assert_eq!((p.pid, p.parent, p.group, p.session, p.began), (7, 3, 5, 6, 12345));
        assert!(parse(7, "7 (x) Z 3 5 6 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 1 0").is_none(), "one that ended");
        assert!(parse(7, "").is_none());
    }
}
