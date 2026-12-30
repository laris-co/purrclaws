//! What one person with role user, or one stranger, may use of this server's memory and disk. An admin may use it all.
//!
//!   - so many of a person's bodies are read at the same time ([`Crowd::place`]); the others wait their turn, and only
//!     theirs do. Whoever sends slowly on many connections holds up themselves. A stranger has no such queue: their bodies
//!     are small, and one address may be many people's;
//!   - a JSON body holds so many values at most ([`too_many_values`]): `[0,0,0…]` takes forty times its size once it is read;
//!   - so many bytes are staged for turns in a day ([`Crowd::stage`]). Staged files are not cleaned up by themselves.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use super::{Fail, Who, pair};
use crate::App;

const AT_ONCE: usize = 8;
/// Values in one JSON body of theirs: a turn's order has some thirty.
pub const MOST_VALUES: usize = 5000;
const DAY: Duration = Duration::from_secs(86_400);

struct One {
    places: Arc<Semaphore>,
    staged: VecDeque<(Instant, usize)>,
}
impl Default for One {
    fn default() -> Self {
        Self { places: Arc::new(Semaphore::new(AT_ONCE)), staged: VecDeque::new() }
    }
}

#[derive(Default)]
pub struct Crowd(Mutex<HashMap<String, One>>);

impl Crowd {
    fn all(&self) -> MutexGuard<'_, HashMap<String, One>> {
        let mut all = self.0.lock().unwrap_or_else(|p| p.into_inner());
        if all.len() > 1000 {
            // who has nothing here now
            all.retain(|_, o| Arc::strong_count(&o.places) > 1 || o.places.available_permits() < AT_ONCE || !o.staged.is_empty());
        }
        all
    }

    /// A place to read one body in, held until it is read. `None` is an admin: nobody counts theirs.
    pub async fn place(&self, who: Option<&str>) -> Option<OwnedSemaphorePermit> {
        let places = self.all().entry(who?.into()).or_default().places.clone();
        places.acquire_owned().await.ok()
    }

    /// May they stage this many bytes more today? Counted when they may.
    pub fn stage(&self, who: &str, bytes: usize, most_mb: f64) -> Result<(), Fail> {
        let mut all = self.all();
        let staged = &mut all.entry(who.into()).or_default().staged;
        while staged.front().is_some_and(|(at, _)| at.elapsed() > DAY) {
            staged.pop_front();
        }
        let sum: usize = staged.iter().map(|(_, n)| n).sum();
        if (sum + bytes) as f64 > most_mb * 1024.0 * 1024.0 {
            return Err(Fail::new(429, format!("your uploads of today are over {most_mb} MB: try again tomorrow, or ask an admin")));
        }
        staged.push_back((Instant::now(), bytes));
        Ok(())
    }
}

/// Whom to count for: a person with role user, or a stranger by their address. `None`: an admin.
pub fn who_counts(app: &App, who: Option<&Who>, h: &axum::http::HeaderMap, ip: &str) -> Option<String> {
    match who {
        Some(w) if w.is_admin() => None,
        Some(w) => Some(format!("person {}", w.id)),
        None => Some(format!("from {}", pair::client_ip(app, h, ip))),
    }
}

/// Does this JSON hold more than `most` values? Counted before it is read: what stands between two values, outside texts.
pub fn too_many_values(json: &[u8], most: usize) -> bool {
    let (mut n, mut text, mut skip) = (0, false, false);
    for b in json {
        match b {
            _ if skip => skip = false,
            b'\\' if text => skip = true,
            b'"' => text = !text,
            b',' | b'[' | b'{' if !text => n += 1,
            _ => {}
        }
        if n > most {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_counted_outside_texts() {
        assert!(!too_many_values(br#"{"text":"a, b, [c], {d}, \", e, f, g, h"}"#, 1));
        assert!(!too_many_values(br#"{"a":[1,2],"b":{}}"#, 5) && too_many_values(br#"{"a":[1,2],"b":{}}"#, 4));
        assert!(too_many_values(b"[[[[[[", 5));
        assert!(!too_many_values(br#""\\","#, 1), "a text that ends in a backslash ends");
    }

    #[tokio::test]
    async fn who_sends_much_waits_and_nobody_else_does() {
        let c = Crowd::default();
        let mut held = vec![];
        for _ in 0..AT_ONCE {
            held.push(c.place(Some("mai")).await);
        }
        let soon = |who| tokio::time::timeout(Duration::from_millis(50), c.place(who));
        assert!(soon(Some("mai")).await.is_err());
        assert!(soon(Some("ben")).await.unwrap().is_some() && soon(None).await.unwrap().is_none());
        held.pop();
        assert!(soon(Some("mai")).await.is_ok());
        for n in 0..3000 {
            let _ = c.place(Some(&n.to_string())).await;
        }
        assert!(c.0.lock().unwrap().len() < 1100, "who left is forgotten");
        assert!(soon(Some("mai")).await.is_ok() && c.0.lock().unwrap().contains_key("mai"));
    }

    #[test]
    fn a_day_of_uploads() {
        let c = Crowd::default();
        assert!(c.stage("mai", 600_000, 1.0).is_ok() && c.stage("mai", 400_000, 1.0).is_ok());
        assert_eq!(c.stage("mai", 100_000, 1.0).unwrap_err().status.as_u16(), 429);
        assert!(c.stage("ben", 100_000, 1.0).is_ok());
    }
}
