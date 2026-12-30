//! Grep, Glob and Read. thClaws' own hold all they find, or the whole file, which is fine in a program for one person: here
//! one search for `.` over a folder with a 220 MB log took 3 GB and with it the server of everybody. These have the same
//! names, forms and answers, go line by line, stop when they have more than the model can be shown, and stop with the turn.

use std::io::{BufRead, BufReader, Read as _};
use std::path::Path;

use async_trait::async_trait;
use globset::GlobMatcher;
use purr_engine::CancellationToken;
use regex::Regex;
use serde_json::Value;
use thclaws_core::Error;
use thclaws_core::sandbox::Sandbox;
use thclaws_core::tools::{GlobTool, GrepTool, ReadTool, Tool, req_str};
use thclaws_core::types::ToolResultContent;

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
        let only = glob.map(|g| globset::Glob::new(g).map(|g| g.compile_matcher())).transpose();
        let only = only.map_err(|e| Error::Tool(format!("glob filter: {e}")))?;
        Ok(self.search(&root, [base, glob.unwrap_or("")].into_iter().any(names_a_dot), &re, only.as_ref()))
    }
}

/// Is a hidden folder asked for by its name (`.github`)? Then hidden and ignored files are searched too, as in thClaws.
fn names_a_dot(s: &str) -> bool {
    !s.starts_with('/') && s.split('/').any(|p| p.len() > 1 && p.starts_with('.') && p != "..")
}

fn walker(root: &Path, hidden: bool) -> ignore::WalkBuilder {
    let mut walk = ignore::WalkBuilder::new(root);
    walk.sort_by_file_path(|a, b| a.cmp(b));
    if hidden {
        walk.standard_filters(false);
    }
    walk
}

pub struct Glob {
    pub stop: CancellationToken,
}

#[async_trait]
impl Tool for Glob {
    fn name(&self) -> &'static str {
        "Glob"
    }
    fn description(&self) -> &'static str {
        GlobTool.description()
    }
    fn input_schema(&self) -> Value {
        GlobTool.input_schema()
    }
    fn parallelizable(&self) -> bool {
        true
    }
    async fn call(&self, input: Value) -> thclaws_core::Result<String> {
        let (pattern, base) = (req_str(&input, "pattern")?, input["path"].as_str().unwrap_or("."));
        let root = Sandbox::check(base)?;
        let wanted = globset::Glob::new(pattern).map_err(|e| Error::Tool(format!("glob syntax: {e}")))?.compile_matcher();
        let (mut found, mut size, mut more) = (Vec::new(), 0, "");
        for e in walker(&root, [base, pattern].into_iter().any(names_a_dot)).build().flatten() {
            if self.stop.is_cancelled() {
                break;
            }
            if e.file_type().is_some_and(|t| t.is_file()) && wanted.is_match(e.path().strip_prefix(&root).unwrap_or(e.path())) {
                let name = e.path().to_string_lossy().into_owned();
                size += name.len() + 1;
                found.push(name);
            }
            if size >= KEEP {
                more = "\n... [there are more files than fit here: ask for a narrower pattern]";
                break;
            }
        }
        found.sort();
        Ok(found.join("\n") + more)
    }
}

/// Up to this a file is read as thClaws reads it: whole.
const WHOLE: u64 = 4 << 20;

pub struct Read {
    pub stop: CancellationToken,
}

#[async_trait]
impl Tool for Read {
    fn name(&self) -> &'static str {
        "Read"
    }
    fn description(&self) -> &'static str {
        ReadTool.description()
    }
    fn input_schema(&self) -> Value {
        ReadTool.input_schema()
    }
    fn parallelizable(&self) -> bool {
        true
    }
    async fn call(&self, input: Value) -> thclaws_core::Result<String> {
        Ok(self.call_multimodal(input).await?.to_text())
    }
    async fn call_multimodal(&self, input: Value) -> thclaws_core::Result<ToolResultContent> {
        let path = Sandbox::check(req_str(&input, "path")?)?;
        let Ok(m) = std::fs::metadata(&path) else { return ReadTool.call_multimodal(input).await };
        if !m.is_file() && !m.is_dir() {
            return Err(Error::Tool(format!("{} is no file: a pipe or a device has no end", path.display())));
        }
        if m.len() <= WHOLE {
            return ReadTool.call_multimodal(input).await;
        }
        let failed = |e: std::io::Error| Error::Tool(format!("read {}: {e}", path.display()));
        let mut from = BufReader::with_capacity(1 << 16, std::fs::File::open(&path).map_err(failed)?);
        let head = from.fill_buf().map_err(failed)?;
        let picture = ["png", "jpg", "jpeg", "webp", "gif"].iter().any(|p| path.extension().is_some_and(|e| e.eq_ignore_ascii_case(p)));
        if picture && m.len() > 25 * WHOLE {
            return Err(Error::Tool(format!("{} is {} MB, too large for a picture", path.display(), m.len() >> 20)));
        }
        // a picture, or a document: thClaws names the tool for it
        if picture || [&b"%PDF"[..], b"PK\x03\x04", &[0xD0, 0xCF, 0x11, 0xE0]].iter().any(|k| head.starts_with(k)) {
            return ReadTool.call_multimodal(input).await;
        }
        let first = input["offset"].as_u64().unwrap_or(1).max(1);
        let last = input["limit"].as_u64().map_or(u64::MAX, |n| first.saturating_add(n));
        self.lines(from, first, last, m.len()).map(ToolResultContent::Text).map_err(failed)
    }
}

impl Read {
    /// The lines from `first` up to and without `last`, as many as fit.
    fn lines(&self, mut from: impl BufRead, first: u64, last: u64, size: u64) -> std::io::Result<String> {
        let (mut out, mut skipped, mut n) = (Vec::new(), Vec::new(), 1);
        while n < last && !self.stop.is_cancelled() {
            let to = if n < first { &mut skipped } else { &mut out };
            to.truncate(if n < first { 0 } else { to.len() });
            // a line may be as long as the file: in pieces
            if from.by_ref().take(LINE).read_until(b'\n', to)? == 0 {
                break;
            }
            n += u64::from(to.last() == Some(&b'\n'));
            if out.len() as u64 >= WHOLE {
                break;
            }
        }
        let whole = out.len() as u64 >= WHOLE;
        match std::str::from_utf8(&out) {
            Ok(_) => {}
            // cut in the middle of a letter
            Err(e) if whole && e.error_len().is_none() => out.truncate(e.valid_up_to()),
            Err(_) => return Err(std::io::Error::other("stream did not contain valid UTF-8")),
        }
        let mut text = String::from_utf8(out).map_err(std::io::Error::other)?;
        if whole {
            text.push_str(&format!("\n... [the file goes on, {size} bytes in all: read on with offset {n}]"));
        } else if first > 1 || last < u64::MAX {
            text.truncate(text.trim_end_matches(['\r', '\n']).len());
        }
        Ok(text)
    }
}

impl Grep {
    fn search(&self, root: &Path, hidden: bool, re: &Regex, only: Option<&GlobMatcher>) -> String {
        let mut out = String::new();
        for e in walker(root, hidden).build().flatten() {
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
    async fn files_by_name_as_thclaws_finds_them() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().canonicalize().unwrap();
        for f in ["a-b.rs", "a/b.rs", "a/c/d.txt", ".github/ci.yml", ".git/x", "skip/e.rs"] {
            std::fs::create_dir_all(root.join(f).parent().unwrap()).unwrap();
            std::fs::write(root.join(f), "x").unwrap();
        }
        std::fs::write(root.join(".gitignore"), "skip\n").unwrap();
        let ours = Glob { stop: CancellationToken::new() };
        for q in [
            json!({"pattern": "**/*.rs"}),
            json!({"pattern": "*", "path": "a"}),
            json!({"pattern": ".github/*"}),
            json!({"pattern": "*.none"}),
        ] {
            let (a, b) =
                scope_workdir(root.clone(), async { (ours.call(q.clone()).await.unwrap(), GlobTool.call(q.clone()).await.unwrap()) }).await;
            assert_eq!(a, b, "{q}");
        }
        let many = root.join("many").join("x".repeat(200));
        std::fs::create_dir_all(&many).unwrap();
        for n in 0..5000 {
            std::fs::write(many.join(n.to_string()), "").unwrap();
        }
        let all = scope_workdir(root, ours.call(json!({"pattern": "**"}))).await.unwrap();
        assert!(all.len() < KEEP + 1000 && all.ends_with("a narrower pattern]"), "{}", all.len());
    }

    #[tokio::test]
    async fn a_large_file_is_read_piece_by_piece() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().canonicalize().unwrap();
        let line = |n: usize| format!("แมว line {n:07}\r\n");
        std::fs::write(root.join("big.log"), (1..=600_000).map(line).collect::<String>()).unwrap();
        std::fs::write(root.join("one"), "ก".repeat(3 << 20)).unwrap();
        std::fs::write(root.join("blob"), vec![0xff; 5 << 20]).unwrap();
        let r = Read { stop: CancellationToken::new() };
        let of = async |input: Value| scope_workdir(root.clone(), r.call(input)).await;
        // a part of it, as thClaws would have cut it out
        for q in [
            json!({"path": "big.log", "offset": 500_000, "limit": 3}),
            json!({"path": "big.log", "offset": 600_001}),
            json!({"path": "big.log", "limit": 1}),
        ] {
            let theirs = scope_workdir(root.clone(), ReadTool.call(q.clone())).await.unwrap();
            assert_eq!(of(q.clone()).await.unwrap().replace('\r', ""), theirs, "{q}");
        }
        let all = of(json!({"path": "big.log"})).await.unwrap();
        assert!(all.starts_with("แมว line 0000001") && (all.len() as u64) < WHOLE + LINE, "{}", all.len());
        let next = all.rsplit_once("offset ").unwrap().1.trim_end_matches(']').parse::<usize>().unwrap();
        assert!(all.contains(line(next - 1).trim_end()) && !all.contains(line(next).trim_end()), "{next}");
        assert!(of(json!({"path": "one"})).await.unwrap().contains("the file goes on"));
        assert!(of(json!({"path": "blob"})).await.unwrap_err().to_string().contains("UTF-8"));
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
