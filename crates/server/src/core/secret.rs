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
}
