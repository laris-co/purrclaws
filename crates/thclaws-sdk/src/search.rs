//! Grep. thClaws' own reads every file whole and keeps every line it finds, which is fine in a program for one person: here
//! one search for `.` over a folder with a 220 MB log took 3 GB and with it the server of everybody. This one has the same
//! name, form and answer, reads line by line, stops when it has more than the model can be shown, and stops with the turn.

use std::io::{BufRead, BufReader, Read};
use std::path::Path;

use async_trait::async_trait;
use globset::{Glob, GlobMatcher};
use purr_engine::CancellationToken;
use regex::Regex;
use serde_json::Value;
use thclaws_core::Error;
use thclaws_core::sandbox::Sandbox;
use thclaws_core::tools::{GrepTool, Tool, req_str};

/// Found text kept at most. The model sees 50 KB of an answer; the rest is a file it can read.
const KEEP: usize = 1 << 20;
/// The longest piece of a file looked at as one line (a whole web page can be one line).
const LINE: u64 = 1 << 20;
/// What is shown of a line that long.
const SHOWN: usize = 2000;

pub struct Grep {
    pub stop: CancellationToken,
}

#[async_trait]
impl Tool for Grep {
    fn name(&self) -> &'static str {
        "Grep"
    }
    fn description(&self) -> &'static str {
        GrepTool.description()
    }
    fn input_schema(&self) -> Value {
        GrepTool.input_schema()
    }
    fn parallelizable(&self) -> bool {
        true
    }
    async fn call(&self, input: Value) -> thclaws_core::Result<String> {
        let base = input["path"].as_str().unwrap_or(".");
        let glob = input["glob"].as_str();
        let root = Sandbox::check(base)?;
        let re = Regex::new(req_str(&input, "pattern")?).map_err(|e| Error::Tool(format!("regex: {e}")))?;
        let only = glob.map(|g| Glob::new(g).map(|g| g.compile_matcher())).transpose();
        let only = only.map_err(|e| Error::Tool(format!("glob filter: {e}")))?;
        Ok(self.search(&root, [base, glob.unwrap_or("")].into_iter().any(names_a_dot), &re, only.as_ref()))
    }
}

/// Is a hidden folder asked for by its name (`.github`)? Then hidden and ignored files are searched too, as in thClaws.
fn names_a_dot(s: &str) -> bool {
    !s.starts_with('/') && s.split('/').any(|p| p.len() > 1 && p.starts_with('.') && p != "..")
}

impl Grep {
    fn search(&self, root: &Path, hidden: bool, re: &Regex, only: Option<&GlobMatcher>) -> String {
        let mut walk = ignore::WalkBuilder::new(root);
        walk.sort_by_file_path(|a, b| a.cmp(b));
        if hidden {
            walk.standard_filters(false);
        }
        let mut out = String::new();
        for e in walk.build().flatten() {
            if self.stop.is_cancelled() {
                break;
            }
            let wanted = only.is_none_or(|g| e.path().file_name().is_some_and(|n| g.is_match(n)));
            if !wanted || !e.file_type().is_some_and(|t| t.is_file()) {
                continue;
            }
            let before = out.len();
            if self.file(e.path(), re, &mut out).is_none() {
                // not text after all: thClaws does not show a line of such a file
                out.truncate(before);
            }
            if out.len() >= KEEP {
                out.push_str("... [more was found than fits here: search in fewer files or for less]\n");
                break;
            }
        }
        out.truncate(out.trim_end_matches('\n').len());
        out
    }

    /// `None`: it cannot be read, or is no text.
    fn file(&self, path: &Path, re: &Regex, out: &mut String) -> Option<()> {
        let mut from = BufReader::new(std::fs::File::open(path).ok()?);
        let (mut bytes, mut n, mut inside) = (Vec::new(), 1, false);
        while out.len() < KEEP && !self.stop.is_cancelled() {
            bytes.clear();
            if from.by_ref().take(LINE).read_until(b'\n', &mut bytes).ok()? == 0 {
                break;
            }
            let ends = bytes.last() == Some(&b'\n');
            let text = match std::str::from_utf8(&bytes) {
                Ok(t) => t.into(),
                // a long line was cut in the middle of a letter
                Err(_) if inside || (!ends && bytes.len() as u64 == LINE) => String::from_utf8_lossy(&bytes),
                Err(_) => return None,
            };
            let line = text.strip_suffix('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).unwrap_or(&text);
            if re.is_match(line) {
                let shown = crate::floor(line, SHOWN);
                let more = if shown < line.len() { "…" } else { "" };
                out.push_str(&format!("{}:{n}:{}{more}\n", path.display(), &line[..shown]));
            }
            inside = !ends;
            n += usize::from(ends);
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use thclaws_core::workdir::scope_workdir;

    async fn both(root: &Path, input: Value) -> (String, String) {
        let ours = Grep { stop: CancellationToken::new() };
        scope_workdir(root.into(), async { (ours.call(input.clone()).await.unwrap(), GrepTool.call(input).await.unwrap()) }).await
    }

    #[tokio::test]
    async fn it_finds_what_thclaws_finds() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().canonicalize().unwrap();
        std::fs::create_dir_all(root.join(".github")).unwrap();
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::create_dir_all(root.join("src")).unwrap();
        for (name, text) in [
            (".gitignore", "*.log\n"),
            ("src/a.rs", "fn one() {}\r\nแมว two\n"),
            ("src/b.txt", "one more"),
            ("x.log", "one ignored"),
            (".github/ci.yml", "one: hidden\n"),
        ] {
            std::fs::write(root.join(name), text).unwrap();
        }
        std::fs::write(root.join("blob"), b"one\n\xff\xfe\n").unwrap();
        for q in [
            json!({"pattern": "one"}),
            json!({"pattern": "one", "glob": "*.rs"}),
            json!({"pattern": "แมว", "path": "src"}),
            json!({"pattern": "one", "path": ".github"}),
            json!({"pattern": "nothing"}),
            json!({"pattern": "one$|\\}$", "path": "src/a.rs"}),
        ] {
            let (ours, theirs) = both(&root, q.clone()).await;
            assert_eq!(ours, theirs, "{q}");
        }
    }

    #[tokio::test]
    async fn a_large_file_is_not_held_and_a_long_line_is_cut() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().canonicalize().unwrap();
        std::fs::write(root.join("a.log"), "0123456789\n".repeat(400_000)).unwrap();
        std::fs::write(root.join("page.html"), "ก".repeat(1 << 20)).unwrap();
        let g = Grep { stop: CancellationToken::new() };
        let of = async |input| scope_workdir(root.clone(), g.call(input)).await.unwrap();
        let many = of(json!({"pattern": "."})).await;
        assert!(many.len() < KEEP + 200 && many.ends_with("or for less]"), "{}", many.len());
        let one = of(json!({"pattern": "ก", "path": "page.html"})).await;
        assert!(one.lines().count() == 3 && one.lines().all(|l| l.contains("page.html:1:") && l.len() < SHOWN + 200));
        g.stop.cancel();
        assert_eq!(of(json!({"pattern": "."})).await, "");
    }
}
