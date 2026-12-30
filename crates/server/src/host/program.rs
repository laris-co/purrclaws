//! One long-lived program that talks in lines: a plugin, or an engine plugin's ACP agent. Lines go in on its stdin, its
//! stdout and stderr come back line by line, and it is asked to go before it is made to go.
//!
//! Its stdin closes when this server ends, however it ends (also `kill -9`): a program that watches its stdin never
//! outlives the server.

use std::process::{ExitStatus, Stdio};
use std::sync::Mutex;
use std::time::Duration;

use rustix::process::{Pid, Signal, kill_process};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::{mpsc, watch};

/// How long it may take to go by itself, and how long after SIGTERM.
const PATIENCE: Duration = Duration::from_secs(3);
/// Its last words may still be in the pipe when it ended; a program it left behind may hold the pipe for ever.
const LAST_WORDS: Duration = Duration::from_millis(500);

pub struct Program {
    /// lines for its stdin; `None` closes it
    lines: Mutex<Option<mpsc::UnboundedSender<String>>>,
    /// true, or gone with this struct: it has to end
    go: watch::Sender<bool>,
    /// its exit code, once it ended (128 + the signal, when one ended it)
    code: watch::Receiver<Option<i32>>,
}

impl Program {
    /// Start it. `out` and `err` get each line it says, in order; both are done before [`Program::ended`] answers.
    pub fn start(
        mut command: Command,
        out: impl FnMut(String) + Send + 'static,
        err: impl FnMut(String) + Send + 'static,
    ) -> std::io::Result<Self> {
        let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
        let (tx, mut rx) = mpsc::unbounded_channel::<String>();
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
                () = async { let _ = going.wait_for(|g| *g).await; } => match tokio::time::timeout(PATIENCE, child.wait()).await {
                    Ok(s) => s,
                    Err(_) => {
                        // not waited for yet, so the number is still this process
                        if let Some(p) = child.id().and_then(|p| Pid::from_raw(p as i32)) {
                            let _ = kill_process(p, Signal::TERM);
                        }
                        match tokio::time::timeout(PATIENCE, child.wait()).await {
                            Ok(s) => s,
                            Err(_) => {
                                let _ = child.start_kill();
                                child.wait().await
                            }
                        }
                    }
                },
            };
            let (stop_out, stop_err) = (out.abort_handle(), err.abort_handle());
            let _ = tokio::time::timeout(LAST_WORDS, async { tokio::join!(out, err) }).await;
            stop_out.abort();
            stop_err.abort();
            let _ = done.send(Some(status.map_or(-1, code_of)));
        });
        Ok(Self { lines: Mutex::new(Some(tx)), go, code })
    }

    /// One line for its stdin. False: it was told to go already.
    pub fn say(&self, line: &str) -> bool {
        let l = self.lines.lock().unwrap_or_else(|p| p.into_inner());
        l.as_ref().is_some_and(|tx| tx.send(format!("{line}\n")).is_ok())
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

fn code_of(s: ExitStatus) -> i32 {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        s.code().or_else(|| s.signal().map(|n| 128 + n)).unwrap_or(-1)
    }
    #[cfg(not(unix))]
    s.code().unwrap_or(-1)
}

async fn read(from: Option<impl AsyncRead + Unpin>, mut each: impl FnMut(String)) {
    let Some(from) = from else { return };
    let mut from = BufReader::new(from);
    let mut line = Vec::new();
    loop {
        line.clear();
        match from.read_until(b'\n', &mut line).await {
            Ok(0) | Err(_) => return,
            Ok(_) => each(String::from_utf8_lossy(&line).trim_end_matches(['\n', '\r']).to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Instant;

    use super::*;

    fn sh(script: &str) -> (Program, Arc<Mutex<Vec<String>>>) {
        let said = Arc::new(Mutex::new(Vec::new()));
        let (a, b) = (said.clone(), said.clone());
        let mut c = Command::new("/bin/sh");
        c.args(["-c", script]);
        let p = Program::start(c, move |l| a.lock().unwrap().push(l), move |l| b.lock().unwrap().push(format!("err {l}"))).unwrap();
        (p, said)
    }

    #[tokio::test]
    async fn lines_in_lines_out_and_its_code() {
        let (p, said) = sh("read x; echo \"got $x\"; echo no newline >&2; printf last; exit 3");
        assert!(p.say("hello") && p.is_running());
        assert_eq!(p.ended().await, 3);
        let mut s = said.lock().unwrap().clone();
        s.sort();
        assert_eq!(s, ["err no newline", "got hello", "last"]);
    }

    #[tokio::test]
    async fn it_goes_when_its_stdin_closes_and_a_deaf_one_is_made_to() {
        let (p, _) = sh("cat >/dev/null; exit 0");
        p.let_go();
        assert!(!p.say("too late"));
        assert_eq!(p.ended().await, 0);
        let t = Instant::now();
        let (p, _) = sh("exec sleep 60");
        p.let_go();
        assert_eq!(p.ended().await, 143, "SIGTERM");
        assert!(t.elapsed() >= PATIENCE && t.elapsed() < PATIENCE * 2);
    }

    #[tokio::test]
    async fn a_child_that_keeps_the_pipe_does_not_keep_us() {
        let (p, _) = sh("sleep 30 & exit 5");
        assert_eq!(tokio::time::timeout(Duration::from_secs(3), p.ended()).await, Ok(5));
    }
}
