//! A terminal that floods, and a watcher who does not read. Alone in its file: it measures the memory of its whole process.

mod common;

use std::time::{Duration, Instant};

use common::term::{S1, Ws, info, server};
use purrclaws::testing::LONG;

// memory of this process in MB (0 where there is no /proc)
fn memory() -> u64 {
    let s = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    s.lines().find_map(|l| l.strip_prefix("VmRSS:")).and_then(|l| l.trim().split(' ').next()?.parse::<u64>().ok()).unwrap_or(0) / 1024
}

#[tokio::test(flavor = "multi_thread")]
async fn a_flood_and_a_watcher_who_does_not_read() {
    let s = server("yes 0123456789 | head -c 50000000; echo; echo the-end; cat").await;
    let before = memory();
    let slow = Ws::open(&s, &format!("session={S1}"), &[]).await.unwrap();
    let t = Instant::now();
    // it never reads: it is dropped, the program goes on, and the rest of the server answers all the time
    let (mut answers, mut longest) = (0, Duration::ZERO);
    // the server's own word: "attached" is false also before the server has taken the watcher in, and a look at that
    // moment measured nothing
    let dropped = || s.app.log.follow(None).0.iter().any(|e| e.kind == "term.slow");
    loop {
        let one = Instant::now();
        assert_eq!(s.get("/api/working").await.status(), 200);
        (answers, longest) = (answers + 1, longest.max(one.elapsed()));
        info(&s).await;
        if dropped() {
            break;
        }
        assert!(t.elapsed() < LONG * 2, "it is dropped");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    println!("dropped after {:?}, {answers} other answers, the slowest {longest:?}, memory {before} -> {} MB", t.elapsed(), memory());
    assert_eq!(info(&s).await[0]["attached"], false);
    // it is dropped after five seconds: a server that waits for it gives one answer or two in that time
    assert!(answers >= 5, "{answers} answers, the slowest {longest:?}");
    // measured before the next watcher: what that one has read is in this process too
    assert!(memory() < before + 40, "{before} -> {} MB", memory());
    tokio::time::sleep(Duration::from_secs(2)).await; // with nobody to wait for, the rest goes by quickly
    let mut w = Ws::open(&s, &format!("session={S1}"), &[]).await.unwrap();
    w.shows("the-end").await;
    drop(slow);
    // and one who reads gets all of it (in the same test: the memory above is the whole process')
    let s = server("yes 0123456789 | head -c 50000000; echo the-end").await;
    let mut w = Ws::open(&s, "", &[]).await.unwrap();
    let t = Instant::now();
    w.ended().await;
    println!("50 MB in {:?}", t.elapsed());
    // the terminal writes \r\n for every \n
    assert!(w.seen.len() > 54_000_000 && w.seen.ends_with(b"the-end\r\n"), "{}", w.seen.len());
}
