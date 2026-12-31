//! A key in memory: it cannot be printed, logged or turned into JSON by mistake.

use std::collections::BTreeMap;
use std::path::Path;

#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn new(s: impl Into<String>) -> Self {
        Self(s.into())
    }
    /// The first line of a file; `None` when there is no file or nothing in it.
    pub fn from_file(path: &Path) -> Option<Self> {
        let text = super::files::read_text(path).ok()?;
        text.lines().next().map(str::trim).filter(|l| !l.is_empty()).map(Self::new)
    }
    /// What the entrypoint of the container hands over: a line that is one word is the GLM key, `<address> <key>` is the key
    /// of the model service at that address (`engines::services`).
    pub fn all_from(from: impl std::io::Read) -> (Option<Self>, BTreeMap<String, Self>) {
        use std::io::BufRead;
        let (mut glm, mut others) = (None, BTreeMap::new());
        // keys are short; whatever is longer is something else
        for l in std::io::BufReader::new(from.take(1 << 16)).lines().map_while(Result::ok) {
            match l.trim().split_once(char::is_whitespace) {
                Some((name, key)) => drop(others.insert(name.to_string(), Self(key.trim().into()))),
                None if l.trim().is_empty() => {}
                None => drop(glm.get_or_insert_with(|| Self(l.trim().into()))),
            }
        }
        (glm, others)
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
        let read = |t: &'static str| Secret::all_from(t.as_bytes()).0.map(|s| s.expose().to_string());
        assert_eq!(read("\n  made-up \r\nsecond\n").as_deref(), Some("made-up"));
        assert_eq!(read("made-up").as_deref(), Some("made-up"));
        assert_eq!((read(""), read(" \n\n")), (None, None));
    }

    #[test]
    fn the_keys_of_other_services_stand_behind_their_address() {
        let read = |t: &'static str| {
            let (glm, others) = Secret::all_from(t.as_bytes());
            (glm.map(|s| s.expose().to_string()), others.into_iter().map(|(n, k)| (n, k.expose().to_string())).collect::<Vec<_>>())
        };
        let own = |n: &str, k: &str| (n.to_string(), k.to_string());
        assert_eq!(
            read("made-up-glm\napi.example.com made-up-1\n10.0.0.2_8000\tmade-up-2 \r\n"),
            (Some("made-up-glm".into()), vec![own("10.0.0.2_8000", "made-up-2"), own("api.example.com", "made-up-1")])
        );
        // without a GLM key the first line is no key of ours
        assert_eq!(read("api.example.com made-up-1\n"), (None, vec![own("api.example.com", "made-up-1")]));
    }
}
