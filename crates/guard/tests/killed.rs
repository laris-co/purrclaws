//! A server with programs of every kind is killed with SIGKILL, and another one ends by itself. What is left?
//! (2 seconds later nothing; this waits longer, for a machine that has too much to do.)
//!
//! This file is three programs: the test, the "server" it starts (`serve`), and that one's guard.

#[cfg(unix)]
fn main() {
    purr_guard::run_if_asked();
    match std::env::args().nth(1).as_deref() {
        Some("serve") => unix::serve(),
        // cargo asks a test program for its list
        Some("--list") => println!("0 tests, 0 benchmarks"),
        _ => {
            unix::a_killed_server_leaves_nothing();
            unix::the_guard_is_started_again();
            unix::one_that_ends_by_itself_leaves_what_was_left_on_purpose();
            println!("test result: ok. 3 passed; 0 failed (killed.rs)");
        }
    }
}
#[cfg(not(unix))]
fn main() {}

#[cfg(unix)]
mod unix {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::process::CommandExt;
    use std::process::{Child, ChildStdout, Command, Stdio};
    use std::time::{Duration, Instant};

    use rustix::process::{Pid, Signal, kill_process, test_kill_process};

    /// What the server starts. Each script says the numbers of its processes on stdout.
    const KINDS: [(&str, &str); 6] = [
        ("goes when its stdin closes", "echo $$; cat >/dev/null"),
        ("hears nothing and takes no hint", "trap '' TERM HUP INT; echo $$; while :; do :; done"),
        ("has children", "sleep 300 & echo $! $$; wait"),
        // the shell goes at once when its stdin closes: nobody is left who could say whose the other one is
        ("has a child with a session of its own", "SETSID sleep 300 >/dev/null 2>&1 & sleep 0.2; echo $! $$; cat >/dev/null"),
        ("ended and left something behind", "sleep 300 >/dev/null 2>&1 & echo $!"),
        // what `herdr` does when no server of it runs: it starts one as a child, in a session of its own, and stays. A link to
        // the shell by the name `herdr` stands for it, its child for what runs in a pane
        (
            "herdr's server and a pane of it",
            "D=$(mktemp -d); ln -s /bin/sh $D/herdr; SETSID $D/herdr -c 'sleep 300 >/dev/null 2>&1 & echo $! $$; rm -r '$D'; wait' server & cat >/dev/null",
        ),
    ];
    /// These are meant to go: all but herdr's server, the last one.
    const OURS: usize = 5;

    /// `serve`: start everything, say `<name of the kind>: <pids>`, then wait; a line on stdin ends it in order.
    #[allow(clippy::zombie_processes)] // one is left alive on purpose: the test looks whether it is still there
    pub fn serve() {
        purr_guard::start();
        let setsid = if cfg!(target_os = "linux") { "setsid" } else { "" };
        let mut all = Vec::new();
        for (n, (_, script)) in KINDS.iter().enumerate() {
            let mut c = Command::new("/bin/sh");
            c.args(["-c", &script.replace("SETSID", setsid)]).stdin(Stdio::piped()).stdout(Stdio::piped()).process_group(0);
            let mut child = c.spawn().unwrap();
            let watched = purr_guard::watch(child.id());
            let mut said = String::new();
            BufReader::new(child.stdout.take().unwrap()).read_line(&mut said).unwrap();
            println!("{n} {}", said.trim());
            if n == 4 {
                child.wait().unwrap();
                watched.leave();
            } else {
                all.push((child, watched));
            }
        }
        // one that nobody watches: not the guard's business
        let other = Command::new("sleep").arg("300").process_group(0).spawn().unwrap();
        println!("{} {}", KINDS.len(), other.id());
        println!("ready");
        std::io::stdout().flush().unwrap();
        let _ = std::io::stdin().lines().next();
        for (mut child, watched) in all {
            let _ = child.kill();
            let _ = child.wait();
            drop(watched);
        }
        purr_guard::bye();
    }

    struct Server {
        child: Child,
        /// the processes of each kind
        pids: Vec<Vec<i32>>,
        _out: BufReader<ChildStdout>,
    }
    fn start() -> Server {
        let mut c = Command::new(std::env::current_exe().unwrap());
        let mut child = c.arg("serve").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let mut out = BufReader::new(child.stdout.take().unwrap());
        let mut pids: Vec<Vec<i32>> = Vec::new();
        loop {
            let mut l = String::new();
            assert!(out.read_line(&mut l).unwrap() > 0, "the server ended early");
            if l.trim() == "ready" {
                break;
            }
            pids.push(l.split_whitespace().skip(1).map(|p| p.parse().unwrap()).collect());
        }
        assert!(pids.iter().flatten().all(|p| lives(*p)), "{pids:?}");
        // the guard looks every 2 s who started whom
        std::thread::sleep(Duration::from_secs(3));
        Server { child, pids, _out: out }
    }

    fn lives(pid: i32) -> bool {
        match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
            // one that ended and waits for its parent to look is gone
            Ok(s) => !s.contains(") Z "),
            Err(_) => !cfg!(target_os = "linux") && test_kill_process(Pid::from_raw(pid).unwrap()).is_ok(),
        }
    }
    fn end(pid: i32) {
        let _ = kill_process(Pid::from_raw(pid).unwrap(), Signal::KILL);
    }
    /// The kinds that still live.
    fn left(s: &Server, kinds: std::ops::Range<usize>) -> Vec<&'static str> {
        let since = Instant::now();
        loop {
            let left: Vec<_> = kinds.clone().filter(|n| s.pids[*n].iter().any(|p| lives(*p))).map(|n| KINDS[n].0).collect();
            if left.is_empty() || since.elapsed() > Duration::from_secs(30) {
                return left;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    pub fn a_killed_server_leaves_nothing() {
        let mut s = start();
        s.child.kill().unwrap();
        s.child.wait().unwrap();
        assert_eq!(left(&s, 0..OURS), Vec::<&str>::new());
        let other = s.pids[KINDS.len()][0];
        assert!(lives(other), "one that was not watched is let alone");
        // where there is no setsid (macOS) it stays in the group, and no herdr server does that
        if cfg!(target_os = "linux") {
            assert!(s.pids[OURS].iter().all(|p| lives(*p)), "herdr's server and its pane are let alone: {:?}", s.pids[OURS]);
        }
        s.pids[OURS..].iter().flatten().filter(|p| lives(**p)).for_each(|p| end(*p));
    }

    pub fn the_guard_is_started_again() {
        // only Linux tells the children of a process without another program
        let Ok(tasks) = std::fs::read_dir("/proc") else { return };
        let mut s = start();
        let me = s.child.id().to_string();
        let guard = tasks.flatten().filter_map(|e| {
            let stat = std::fs::read_to_string(e.path().join("stat")).ok()?;
            let (name, rest) = stat.rsplit_once(')')?;
            (name.ends_with("(purr-guard") && rest.split_whitespace().nth(1) == Some(&me))
                .then(|| e.file_name().to_string_lossy().parse().ok())?
        });
        let guards: Vec<i32> = guard.collect();
        assert_eq!(guards.len(), 1, "one guard, under its own name");
        end(guards[0]);
        // it is looked at every 20 s
        std::thread::sleep(Duration::from_secs(24));
        s.child.kill().unwrap();
        s.child.wait().unwrap();
        assert_eq!(left(&s, 0..4), Vec::<&str>::new());
        s.pids[4..].iter().flatten().filter(|p| lives(**p)).for_each(|p| end(*p));
    }

    pub fn one_that_ends_by_itself_leaves_what_was_left_on_purpose() {
        let mut s = start();
        writeln!(s.child.stdin.take().unwrap(), "end").unwrap();
        assert!(s.child.wait().unwrap().success());
        std::thread::sleep(Duration::from_secs(4));
        assert!(lives(s.pids[4][0]), "left on purpose");
        s.pids.iter().flatten().filter(|p| lives(**p)).for_each(|p| end(*p));
    }
}
