//! For tests: wait for the thing itself, never for a time in which it "should" have happened. A machine that builds four
//! things at once can stand still for seconds, so a test that sleeps and then looks fails there with nothing broken.
//!
//! What a test may still do with a clock: sleep before it says that something did *not* happen (a slow machine only makes
//! that easier to pass), and compare a time with one that is far away from it.

use std::time::Duration;

/// So long may take what only has to happen. It is reached when something is broken.
pub const LONG: Duration = Duration::from_secs(30);

/// Look until it is there; `what` is named when it never comes.
pub async fn until<T>(what: &str, mut look: impl AsyncFnMut() -> Option<T>) -> T {
    let end = std::time::Instant::now() + LONG;
    loop {
        // the clock first: after a standstill it looks once more before it gives up
        let last = std::time::Instant::now() >= end;
        if let Some(v) = look().await {
            return v;
        }
        assert!(!last, "it never came: {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// The same for a plain yes or no.
pub async fn until_so(what: &str, mut so: impl FnMut() -> bool) {
    until(what, async || so().then_some(())).await;
}

/// Wait for its end; `what` is named when it does not end.
pub async fn ends<T>(what: &str, f: impl Future<Output = T>) -> T {
    tokio::time::timeout(LONG, f).await.unwrap_or_else(|_| panic!("it does not end: {what}"))
}

/// Write a program that a test is going to start. Another process writes it: were the file open for writing in this one,
/// a program that another test starts at that moment would take a copy of the handle along, and starting ours fails with
/// "text file busy".
pub fn program(path: &std::path::Path, text: &str) {
    use std::io::Write;
    let mut sh = std::process::Command::new("/bin/sh");
    sh.args(["-c", "cat > \"$1\" && chmod 755 \"$1\"", "sh"]).arg(path).stdin(std::process::Stdio::piped());
    let mut sh = sh.spawn().expect("a shell");
    sh.stdin.take().expect("a pipe").write_all(text.as_bytes()).expect("it reads");
    assert!(sh.wait().expect("it ends").success(), "not written: {}", path.display());
}
