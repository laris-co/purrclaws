//! A key in memory: it cannot be printed, logged or turned into JSON by mistake.

use std::path::Path;

#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn new(s: impl Into<String>) -> Self {
        Self(s.into())
    }
    /// The first line of a file; `None` when there is no file or nothing in it.
    pub fn from_file(path: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(path).ok()?;
        text.lines().next().map(str::trim).filter(|l| !l.is_empty()).map(Self::new)
    }
    /// The first line with something in it, and no more is read after it.
    pub fn from_reader(from: impl std::io::Read) -> Option<Self> {
        use std::io::BufRead;
        // a key is short; whatever is longer is something else
        let lines = std::io::BufReader::new(from.take(8192)).lines();
        lines.map_while(Result::ok).map(|l| l.trim().to_string()).find(|l| !l.is_empty()).map(Self)
    }
    /// The key itself: only where it is handed to the service it opens.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(***)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_does_not_print() {
        let d = crate::tempdir::Dir::new();
        let f = d.path().join("k");
        assert!(Secret::from_file(&f).is_none());
        std::fs::write(&f, "\n").unwrap();
        assert!(Secret::from_file(&f).is_none());
        std::fs::write(&f, " made-up \nsecond\n").unwrap();
        let s = Secret::from_file(&f).unwrap();
        assert_eq!((s.expose(), format!("{s:?}").as_str()), ("made-up", "Secret(***)"));
    }

    #[test]
    fn from_standard_input() {
        let read = |t: &'static str| Secret::from_reader(t.as_bytes()).map(|s| s.expose().to_string());
        assert_eq!(read("\n  made-up \r\nsecond\n").as_deref(), Some("made-up"));
        assert_eq!(read("made-up").as_deref(), Some("made-up"));
        assert_eq!((read(""), read(" \n\n")), (None, None));
    }
}
