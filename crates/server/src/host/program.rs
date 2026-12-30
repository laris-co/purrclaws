//! One long-lived program that talks in lines: a plugin, or an engine plugin's ACP agent. Lines go in on its stdin, its
//! stdout and stderr come back line by line, and it is asked to go before it is made to go.
//!
//! Its stdin closes when this server ends, however it ends (also `kill -9`): a program that watches its stdin never
//! outlives the server. One that does not is ended by the guard (`purr_guard`).

use std::process::{ExitStatus, Stdio};
use std::sync::Mutex;
use std::time::Duration;

use rustix::process::{Pid, Signal, kill_process_group};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::{mpsc, watch};

/// How long things may take.
#[derive(Clone, Copy)]
struct Patience {
    /// until it went by itself, once it was told to
    alone: Duration,
    /// until it went after SIGTERM
    term: Duration,
    /// Its last words may still be in the pipe when it ended; a program it left behind may hold the pipe for ever.
    last_words: Duration,
}
const PATIENCE: Patience = Patience { alone: Duration::from_secs(3), term: Duration::from_secs(3), last_words: Duration::from_millis(500) };
/// The longest line that is read (an agent's picture is one line). A longer one is thrown away: a program that prints
/// without an end does not fill this server's memory.
const LONGEST: usize = 32 * 1024 * 1024;
/// Lines that may wait for a program that does not read its stdin.
const WAITING: usize = 256;

pub struct Program {
    /// lines for its stdin; `None` closes it
    lines: Mutex<Option<mpsc::Sender<String>>>,
    /// true, or gone with this struct: it has to end
    go: watch::Sender<bool>,
    /// its exit code, once it ended (128 + the signal, when one ended it)
    code: watch::Receiver<Option<i32>>,
}

impl Program {
    /// Start it. `out` and `err` get each line it says, in order; both are done before [`Program::ended`] answers.
    pub fn start(
        command: Command,
        out: impl FnMut(String) + Send + 'static,
        err: impl FnMut(String) + Send + 'static,
    ) -> std::io::Result<Self> {
        Self::start_with(PATIENCE, command, out, err)
    }
    fn start_with(
        patience: Patience,
        command: Command,
        mut out: impl FnMut(String) + Send + 'static,
        mut err: impl FnMut(String) + Send + 'static,
    ) -> std::io::Result<Self> {
        let out = move |l| {
            out(l);
            std::future::ready(())
        };
        let err = move |l| {
            err(l);
            std::future::ready(())
        };
        Self::start_inner(patience, command, out, err)
    }

    /// The same for a listener that may need a moment. Until it is ready for the next line nothing more is read, so a
    /// program that talks faster has to wait: its words do not heap up here.
    pub fn start_patient<A, B>(
        command: Command,
        out: impl FnMut(String) -> A + Send + 'static,
        err: impl FnMut(String) -> B + Send + 'static,
    ) -> std::io::Result<Self>
    where
        A: Future<Output = ()> + Send + 'static,
        B: Future<Output = ()> + Send + 'static,
    {
        Self::start_inner(PATIENCE, command, out, err)
    }

    fn start_inner<A, B>(
        patience: Patience,
        mut command: Command,
        out: impl FnMut(String) -> A + Send + 'static,
        err: impl FnMut(String) -> B + Send + 'static,
    ) -> std::io::Result<Self>
    where
        A: Future<Output = ()> + Send + 'static,
        B: Future<Output = ()> + Send + 'static,
    {
        // a group of its own: when it has to be made to go, what it started goes with it
        #[cfg(unix)]
        command.process_group(0);
        let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
        let watched = purr_guard::watch(child.id());
        let (tx, mut rx) = mpsc::channel::<String>(WAITING);
        if let Some(mut stdin) = child.stdin.take() {
            tokio::spawn(async move {
                // the end of this task drops its stdin: closed, which tells it to go
                while let Some(l) = rx.recv().await {
                    if stdin.write_all(l.as_bytes()).await.is_err() {
                        return;
                    }
                }
            });
        }
        let out = tokio::spawn(read(child.stdout.take(), out));
        let err = tokio::spawn(read(child.stderr.take(), err));
        let (done, code) = watch::channel(None);
        let (go, mut going) = watch::channel(false);
        tokio::spawn(async move {
            let status = tokio::select! {
                s = child.wait() => s,
                () = async { let _ = going.wait_for(|g| *g).await; } => match tokio::time::timeout(patience.alone, child.wait()).await {
                    Ok(s) => s,
                    Err(_) => {
                        // not waited for yet, so the number is still this process
                        let group = child.id().and_then(|p| Pid::from_raw(p as i32));
                        if let Some(p) = group {
                            let _ = kill_process_group(p, Signal::TERM);
                        }
                        match tokio::time::timeout(patience.term, child.wait()).await {
                            Ok(s) => s,
                            Err(_) => {
                                if let Some(p) = group {
                                    let _ = kill_process_group(p, Signal::KILL);
                                }
                                let _ = child.start_kill();
                                child.wait().await
                            }
                        }
                    }
                },
            };
            drop(watched);
            let (stop_out, stop_err) = (out.abort_handle(), err.abort_handle());
            let _ = tokio::time::timeout(patience.last_words, async { tokio::join!(out, err) }).await;
            stop_out.abort();
            stop_err.abort();
            let _ = done.send(Some(status.map_or(-1, code_of)));
        });
        Ok(Self { lines: Mutex::new(Some(tx)), go, code })
    }

    /// One line for its stdin. False: it was told to go already, or it does not read what it is told.
    pub fn say(&self, line: &str) -> bool {
        let l = self.lines.lock().unwrap_or_else(|p| p.into_inner());
        l.as_ref().is_some_and(|tx| tx.try_send(format!("{line}\n")).is_ok())
    }

    /// Close its stdin: a program that does not go by itself gets SIGTERM after 3 seconds and SIGKILL after 6.
    pub fn let_go(&self) {
        self.lines.lock().unwrap_or_else(|p| p.into_inner()).take();
        self.go.send_replace(true);
    }

    /// Its end, for somebody who does not hold it: the exit code.
    pub fn end(&self) -> impl Future<Output = i32> + Send + use<> {
        let mut code = self.code.clone();
        async move { code.wait_for(Option::is_some).await.ok().and_then(|c| *c).unwrap_or(-1) }
    }
    /// Wait until it ended: its exit code.
    pub async fn ended(&self) -> i32 {
        self.end().await
    }

    pub fn is_running(&self) -> bool {
        self.code.borrow().is_none()
    }
}

/// The exit code of a program, 128 + the signal when one ended it.
pub fn code_of(s: ExitStatus) -> i32 {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        s.code().or_else(|| s.signal().map(|n| 128 + n)).unwrap_or(-1)
    }
    #[cfg(not(unix))]
    s.code().unwrap_or(-1)
}

async fn read<F: Future<Output = ()>>(from: Option<impl AsyncRead + Unpin>, mut each: impl FnMut(String) -> F) {
    let Some(from) = from else { return };
    let mut from = BufReader::new(from);
    let mut line = Vec::new();
    let mut too_long = false;
    loop {
        let Ok(part) = from.fill_buf().await else { return };
        let end = part.iter().position(|b| *b == b'\n');
        let n = end.unwrap_or(part.len());
        let last = part.is_empty();
        too_long |= line.len() + n > LONGEST;
        if too_long {
            line = Vec::new();
        } else {
            line.extend_from_slice(&part[..n]);
        }
        from.consume(end.map_or(n, |n| n + 1));
        if end.is_some() || (last && !line.is_empty()) {
            if !std::mem::take(&mut too_long) {
                each(String::from_utf8_lossy(&line).trim_end_matches('\r').to_string()).await;
            }
            // a long one does not stay in memory for the short ones after it
            line = Vec::new();
        }
        if last {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Instant;

    use super::*;
    use crate::testing::{LONG, ends, until_so};

    /// Whatever is in time on a machine that stands still now and then.
    const EASY: Patience = Patience { alone: LONG, term: LONG, last_words: LONG };
    /// Over at once.
    const SHORT: Duration = Duration::from_millis(100);

    fn sh(script: &str, patience: Patience) -> (Program, Arc<Mutex<Vec<String>>>) {
        let said = Arc::new(Mutex::new(Vec::new()));
        let (a, b) = (said.clone(), said.clone());
        let mut c = Command::new("/bin/sh");
        c.args(["-c", script]);
        let p = Program::start_with(patience, c, move |l| a.lock().unwrap().push(l), move |l| b.lock().unwrap().push(format!("err {l}")))
            .unwrap();
        (p, said)
    }

    #[tokio::test]
    async fn lines_in_lines_out_and_its_code() {
        let (p, said) = sh("read x; echo \"got $x\"; echo no newline >&2; printf last; exit 3", EASY);
        assert!(p.say("hello") && p.is_running());
        assert_eq!(p.ended().await, 3);
        let mut s = said.lock().unwrap().clone();
        s.sort();
        assert_eq!(s, ["err no newline", "got hello", "last"]);
    }

    #[tokio::test]
    async fn it_goes_when_its_stdin_closes_and_a_deaf_one_is_made_to() {
        let (p, _) = sh("cat >/dev/null; exit 0", EASY);
        p.let_go();
        assert!(!p.say("too late"));
        assert_eq!(p.ended().await, 0);
        let t = Instant::now();
        let (p, _) = sh("exec sleep 600", Patience { alone: SHORT, ..EASY });
        p.let_go();
        assert_eq!(p.ended().await, 143, "SIGTERM");
        assert!(t.elapsed() >= SHORT && t.elapsed() < LONG, "after its time, not much after: {:?}", t.elapsed());
    }

    #[tokio::test]
    async fn a_line_without_an_end_is_thrown_away_and_the_next_one_read() {
        let (p, said) = sh("head -c 40000000 /dev/zero; echo; echo after; echo; printf '\\r\\n'; printf end", EASY);
        assert_eq!(p.ended().await, 0);
        assert_eq!(*said.lock().unwrap(), ["after", "", "", "end"]);
    }

    #[tokio::test]
    async fn one_that_does_not_read_does_not_collect_lines() {
        let (p, _) = sh("exec sleep 600", Patience { alone: SHORT, ..EASY });
        let line = "x".repeat(1000);
        // some go into the pipe, the queue takes its number, and then it is a no
        assert!((0..2000).any(|_| !p.say(&line)));
        assert!(p.is_running());
        p.let_go();
        p.ended().await;
    }

    #[tokio::test]
    async fn what_it_started_goes_with_it() {
        let (p, said) =
            sh("trap '' TERM; sleep 601 >/dev/null 2>&1 & echo $!; wait; sleep 600", Patience { alone: SHORT, term: SHORT, ..EASY });
        until_so("the number of its child", || !said.lock().unwrap().is_empty()).await;
        let child = Pid::from_raw(said.lock().unwrap()[0].parse().unwrap()).unwrap();
        assert!(rustix::process::test_kill_process(child).is_ok());
        p.let_go();
        assert_eq!(p.ended().await, 137, "SIGKILL");
        until_so("the end of its child", || rustix::process::test_kill_process(child).is_err()).await;
    }

    #[tokio::test]
    async fn a_child_that_keeps_the_pipe_does_not_keep_us() {
        let (p, said) = sh("sleep 600 & echo $!; exit 5", Patience { last_words: Duration::from_secs(1), ..EASY });
        assert_eq!(ends("the program", p.ended()).await, 5);
        let child = Pid::from_raw(said.lock().unwrap()[0].parse().unwrap()).unwrap();
        rustix::process::kill_process(child, Signal::KILL).expect("its child runs on");
    }
}
