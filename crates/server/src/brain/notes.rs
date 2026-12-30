//! The notes a brain is made of: which folders, which files, and their text cut into passages.

use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::atomic::AtomicBool;
use std::time::UNIX_EPOCH;

use chrono::{DateTime, NaiveDate};
use regex::Regex;

use crate::App;

/// the bot's folder of notes
pub const PSI: &str = "ψ";
/// a passage: at most this many characters; shorter ones than LEAST join the next
const CAP: usize = 1200;
const LEAST: usize = 40;
/// a longer heading is a paragraph somebody put a # before: it goes in front of every piece of its section
const HEADING: usize = 200;
const MAX_FILES: usize = 200_000;
/// a "note" of more than this is a log or data
const MAX_BYTES: u64 = 2 << 20;

const SKIP: [&str; 9] = [".git", ".brain", "node_modules", ".venv", "dist", "build", "target", "vendor", "wt"];
// text files that are no notes
const NO_NOTES: [&str; 4] = ["requirements", "CMakeLists", "robots", "LICENSE"];
// and those that a turn should not be told by itself
const PRIVATE: [&str; 6] = ["password", "passwd", "secret", "token", "credential", "apikey"];

#[derive(Debug, Clone, PartialEq)]
pub struct Note {
    pub path: PathBuf,
    /// as a person reads it: `ψ/memory/deploy.md`
    pub place: String,
    /// its folder, below the notes: `memory`
    pub room: String,
    /// when it was changed, ms since epoch
    pub at: u64,
    pub bytes: u64,
}

fn is_note(p: &Path) -> bool {
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    let stem = p.file_stem().and_then(|e| e.to_str()).unwrap_or_default();
    matches!(ext.as_str(), "md" | "markdown" | "mdx")
        || (matches!(ext.as_str(), "txt" | "org" | "rst")
            && !NO_NOTES.iter().any(|n| stem.starts_with(n))
            && !PRIVATE.iter().any(|n| stem.to_ascii_lowercase().replace(['-', '_', ' '], "").contains(n)))
}

/// The notes of one input of a brain (`ψ`, `.` = the folder itself, a file, or another repo's folder), sorted by path.
/// ψ is often a link to a vault: that one link is followed, links inside it (whole repos) are not. In the folder itself
/// what git ignores is left out: it is output, not notes.
pub fn of_input(folder: &Path, input: &str, stop: &AtomicBool) -> Vec<Note> {
    let whole = input == ".";
    let root = if whole { folder.to_path_buf() } else { folder.join(input) };
    let root = std::fs::canonicalize(&root).unwrap_or(root);
    // the inputs are in a file of the folder, and a cloned one can name anything there: `/` is not somebody's notes
    if input != PSI && !is_a_project(&root) {
        return Vec::new();
    }
    let mut walk = ignore::WalkBuilder::new(&root);
    walk.standard_filters(false).hidden(true).follow_links(false).max_filesize(Some(MAX_BYTES)).sort_by_file_path(Path::cmp);
    if whole {
        walk.git_ignore(true).git_exclude(true).parents(false).require_git(false);
    }
    walk.filter_entry(move |e| e.depth() == 0 || !e.file_name().to_str().is_some_and(|n| SKIP.contains(&n) || (whole && n == PSI)));
    let mut out = Vec::new();
    for e in walk.build().take(MAX_FILES * 5).flatten() {
        if out.len() >= MAX_FILES || super::go_on(stop).is_err() {
            break;
        }
        if !e.file_type().is_some_and(|t| t.is_file()) || !is_note(e.path()) {
            continue;
        }
        let Ok(meta) = e.metadata() else { continue };
        let rel = e.path().strip_prefix(&root).unwrap_or(e.path()).to_string_lossy().into_owned();
        let place = match (whole, rel.is_empty()) {
            (true, _) => rel.clone(),
            (_, true) => input.to_string(),
            _ => format!("{}/{rel}", input.trim_end_matches('/')),
        };
        let room = match Path::new(&rel).parent().map(|p| p.to_string_lossy().into_owned()).filter(|p| !p.is_empty()) {
            Some(p) => p,
            None if whole => folder.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            None => input.trim_end_matches('/').rsplit('/').next().unwrap_or(input).to_string(),
        };
        let at = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as u64);
        out.push(Note { path: e.into_path(), place, room, at, bytes: meta.len() });
    }
    out
}

/// The note's text, never more than a note may have: a file can grow after it was found.
pub fn text_of(note: &Note) -> Option<String> {
    let mut bytes = Vec::new();
    std::fs::File::open(&note.path).ok()?.take(MAX_BYTES).read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// The newest notes that have at most `most` bytes together, in the order they came; and how many were left out.
pub fn newest(found: &mut Vec<Note>, most: u64) -> usize {
    let mut by_age: Vec<(u64, usize)> = found.iter().enumerate().map(|(i, n)| (n.at, i)).collect();
    by_age.sort_unstable_by_key(|(at, i)| (std::cmp::Reverse(*at), *i));
    let mut sum = 0;
    let taken: HashSet<PathBuf> = by_age
        .into_iter()
        .map(|(_, i)| &found[i])
        .take_while(|n| {
            sum += n.bytes;
            sum <= most
        })
        .map(|n| n.path.clone())
        .collect();
    let all = found.len();
    if taken.len() < all {
        found.retain(|n| taken.contains(&n.path));
    }
    all - found.len()
}

/// A home folder or the top of the disk is not one bot's project: only its ψ is read, never all that is below it.
fn is_a_project(folder: &Path) -> bool {
    let real = std::fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
    let home = std::env::var_os("HOME").map(PathBuf::from).and_then(|h| std::fs::canonicalize(h).ok());
    real.components().count() > 2 && home.as_deref() != Some(&real)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    pub path: PathBuf,
    pub repo: PathBuf,
    pub notes: usize,
    pub bytes: u64,
}

/// Where a bot's notes really are. A team's bot often points at a sandbox folder with an empty ψ/, and the ghq tree can
/// hold several repos of the same name (an empty mirror next to the real one), so every candidate ψ/ is measured and the
/// one with the most notes comes first.
pub fn sources(app: &App, folder: &Path, name: &str, stop: &AtomicBool) -> Vec<Source> {
    static NOT_WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new("[^a-z0-9]+").expect("a pattern"));
    let base = folder.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let lower = name.to_lowercase();
    let slug = NOT_WORD.replace_all(lower.strip_suffix(" oracle").unwrap_or(&lower).trim(), "-").trim_matches('-').to_string();
    let want = [base, if slug.is_empty() { slug } else { format!("{slug}-oracle") }];
    let mut repos = vec![folder.to_path_buf()];
    repos
        .extend(ghq_repos(app).into_iter().filter(|r| r.file_name().and_then(|n| n.to_str()).is_some_and(|n| want.iter().any(|w| w == n))));
    let (mut seen, mut out) = (Vec::new(), Vec::new());
    for repo in repos {
        let Ok(real) = std::fs::canonicalize(repo.join(PSI)) else { continue };
        if seen.contains(&real) {
            continue;
        }
        seen.push(real.clone());
        let notes = of_input(&repo, PSI, stop);
        out.push(Source { path: real, repo, notes: notes.len(), bytes: notes.iter().map(|n| n.bytes).sum() });
    }
    out.sort_by_key(|s| std::cmp::Reverse(s.notes));
    out
}

/// What `ghq list -p` prints, read from its folders: root/host/owner/repo.
fn ghq_repos(app: &App) -> Vec<PathBuf> {
    static ROOT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^\s*root\s*=\s*(.+?)\s*$").expect("a pattern"));
    let mut roots: Vec<PathBuf> = std::env::var_os("GHQ_ROOT").map(|r| std::env::split_paths(&r).collect()).unwrap_or_default();
    if roots.is_empty() {
        let config = std::fs::read_to_string(app.settings.home.join(".gitconfig")).unwrap_or_default();
        let ghq = config.split("\n[").find(|s| s.trim_start_matches('[').starts_with("ghq]")).unwrap_or_default();
        roots = ROOT.captures_iter(ghq).map(|c| app.settings.expand(c[1].trim_matches('"'))).collect();
    }
    if roots.is_empty() {
        roots.push(app.settings.home.join("ghq"));
    }
    let below = |dirs: Vec<PathBuf>| -> Vec<PathBuf> {
        dirs.iter().filter_map(|d| std::fs::read_dir(d).ok()).flat_map(|d| d.flatten().map(|e| e.path())).collect()
    };
    let mut out = below(below(below(roots)));
    out.sort();
    out
}

#[derive(Debug, Clone, PartialEq)]
pub struct Passage {
    /// `ψ/memory/deploy.md#rollback`
    pub place: String,
    pub title: String,
    pub text: String,
}

/// A note as passages: one for each heading, a long one cut where a paragraph, a line or a word ends.
pub fn passages(note: &Note, text: &str) -> Vec<Passage> {
    static FRONT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)\A---\r?\n.*?\n---\r?(\n|\z)").expect("a pattern"));
    let text = FRONT.replace(text, "");
    let stem = note.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let mut parts: Vec<(String, String)> = vec![Default::default()];
    let mut fence = false;
    for line in text.lines() {
        let l = line.trim_start();
        if l.starts_with("```") || l.starts_with("~~~") {
            fence = !fence;
            continue;
        }
        let depth = line.bytes().take_while(|b| *b == b'#').count();
        if !fence && (1..=4).contains(&depth) && line[depth..].starts_with([' ', '\t']) {
            parts.push((line.trim_matches(['#', ' ', '\t']).chars().take(HEADING).collect(), String::new()));
        } else if !l.starts_with("![")
            && let Some((_, body)) = parts.last_mut()
        {
            body.push_str(line);
            body.push('\n');
        }
    }
    let mut out: Vec<Passage> = Vec::new();
    let mut small = String::new(); // a heading with hardly a word under it goes with what follows
    let last = parts.len() - 1;
    for (i, (head, body)) in parts.into_iter().enumerate() {
        let body = body.trim();
        let whole = [head.as_str(), body].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join("\n");
        if body.is_empty() || whole.chars().count() < LEAST {
            if !body.is_empty() {
                small.push_str(&whole);
                small.push('\n');
            }
            if i < last || small.is_empty() {
                continue;
            }
        }
        let place = |head: &str| if head.is_empty() { note.place.clone() } else { format!("{}#{}", note.place, anchor(head)) };
        let title = if head.is_empty() { stem.clone() } else { head.clone() };
        if whole.chars().count() < LEAST || body.is_empty() {
            // the last small ones: to the passage before them, or alone when the note is nothing else
            let rest = std::mem::take(&mut small);
            match out.last_mut() {
                Some(p) if p.text.chars().count() + rest.chars().count() < CAP => {
                    p.text.push('\n');
                    p.text.push_str(rest.trim());
                }
                // a changelog can be nothing but small sections: many of them are more than one passage
                _ => out.extend(pieces(&rest).into_iter().map(|p| Passage { place: place(""), title: title.clone(), text: p.to_string() })),
            }
            continue;
        }
        let body = format!("{}{body}", std::mem::take(&mut small));
        for piece in pieces(&body) {
            let text = if head.is_empty() { piece.to_string() } else { format!("{head}\n{piece}") };
            out.push(Passage { place: place(&head), title: title.clone(), text });
        }
    }
    out.retain(|p| p.text.chars().any(char::is_alphanumeric));
    out
}

fn pieces(body: &str) -> Vec<&str> {
    let (mut out, mut rest) = (Vec::new(), body.trim());
    while let Some((end, _)) = rest.char_indices().nth(CAP) {
        let part = &rest[..end];
        // not too early: a cut in the first half would make crumbs
        let cut = ["\n\n", "\n", " "].iter().filter_map(|s| part.rfind(s)).find(|i| *i > end / 2).unwrap_or(end);
        out.push(rest[..cut].trim());
        rest = rest[cut..].trim_start();
    }
    if !rest.is_empty() {
        out.push(rest);
    }
    out
}

/// A heading as its address in the file: `Roll back!` is `roll-back`.
fn anchor(head: &str) -> String {
    let marks = |c: char| ('\u{0e00}'..='\u{0eff}').contains(&c);
    let s: String = head.to_lowercase().chars().filter(|c| c.is_alphanumeric() || marks(*c) || matches!(c, ' ' | '-' | '_')).collect();
    s.split_whitespace().collect::<Vec<_>>().join("-").chars().take(80).collect()
}

/// When a note is from: the date in its name, the one it says at its top, or when the file was changed (ms).
pub fn day_of(note: &Note, text: &str) -> u64 {
    static DATE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:^|\D)(20\d\d-[01]\d-[0-3]\d)(?:\D|$)").expect("a pattern"));
    static FRONT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?s)\A---\r?\n(?:.*?\n)??date:\s*['"]?([0-9T:+Z. -]+)"#).expect("a pattern"));
    let day = |s: &str| {
        let whole = DateTime::parse_from_rfc3339(s.trim()).ok().map(|d| d.timestamp_millis());
        whole.or_else(|| Some(NaiveDate::parse_from_str(s.get(..10)?, "%Y-%m-%d").ok()?.and_hms_opt(0, 0, 0)?.and_utc().timestamp_millis()))
    };
    let name = note.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let named = DATE.captures(&name).and_then(|c| day(&c[1]));
    named.or_else(|| FRONT.captures(text).and_then(|c| day(&c[1]))).and_then(|ms| u64::try_from(ms).ok()).unwrap_or(note.at)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(place: &str) -> Note {
        Note { path: place.into(), place: place.into(), room: "x".into(), at: 5, bytes: 0 }
    }

    #[test]
    fn a_note_is_cut_at_its_headings() {
        let text = "---\ndate: 2026-02-03\n---\n# Deploy\n\nWe deploy every Friday after the standup, never on Monday.\n\n## Roll back!\n\
            ```bash\n# not a heading\ngit revert HEAD && just ship\n```\n![a picture](x.png)\n\n## Later\nsoon\n";
        let p = passages(&note("ψ/deploy.md"), text);
        assert_eq!(p.iter().map(|p| p.place.as_str()).collect::<Vec<_>>(), ["ψ/deploy.md#deploy", "ψ/deploy.md#roll-back"]);
        assert_eq!(p[1].text, "Roll back!\n# not a heading\ngit revert HEAD && just ship\nLater\nsoon");
        assert_eq!(p[0].title, "Deploy");
        assert_eq!(day_of(&note("a.md"), text), 1_770_076_800_000);
        assert_eq!(day_of(&note("2026-02-04_x.md"), text), 1_770_163_200_000);
        assert_eq!(day_of(&note("a.md"), "no date"), 5);
        assert!(passages(&note("e.md"), "# Only a title\n").is_empty());
        assert_eq!(passages(&note("s.md"), "แมวชื่อมะลิ")[0].text, "แมวชื่อมะลิ");
        assert_eq!(anchor("วิธีย้อนกลับ (Rollback)"), "วิธีย้อนกลับ-rollback");
    }

    #[test]
    fn long_text_is_cut_between_words_and_nothing_is_lost() {
        let words = "word ".repeat(1000);
        let p = passages(&note("a.md"), &words);
        assert!(p.len() >= 4 && p.iter().all(|p| p.text.chars().count() <= CAP && p.text.ends_with("word")));
        assert_eq!(p.iter().map(|p| p.text.split(' ').count()).sum::<usize>(), 1000);
        let thai = "แมว".repeat(1000); // no space at all: cut between letters
        assert_eq!(passages(&note("a.md"), &thai).iter().map(|p| p.text.chars().count()).sum::<usize>(), 3000);
    }

    #[test]
    fn no_passage_is_longer_than_it_may_be() {
        // a changelog: hundreds of headings with two words under each
        let small: String = (0..500).map(|i| format!("## 1.0.{i}\nfixed a bug\n")).collect();
        let p = passages(&note("changes.md"), &small);
        assert!(p.len() > 5 && p.iter().all(|p| p.text.chars().count() <= CAP), "{:?}", p.iter().map(|p| p.text.len()).collect::<Vec<_>>());
        assert_eq!(p.iter().map(|p| p.text.matches("fixed a bug").count()).sum::<usize>(), 500);
        // a "heading" that is a whole page goes in front of every piece of what is under it
        let p = passages(&note("a.md"), &format!("# {}\n{}", "long ".repeat(20_000), "word ".repeat(2_000)));
        assert!(p.iter().all(|p| p.text.chars().count() <= CAP + HEADING + 1 && p.title.chars().count() <= HEADING), "{}", p[0].text.len());
    }

    #[test]
    fn of_too_many_notes_the_newest_are_read() {
        let mut n: Vec<Note> = (0..5).map(|i| Note { at: [3, 9, 1, 7, 5][i], bytes: 10, ..note(&format!("{i}.md")) }).collect();
        assert_eq!(newest(&mut n, 50), 0);
        assert_eq!((newest(&mut n, 39), n.iter().map(|n| n.place.as_str()).collect::<Vec<_>>()), (2, vec!["1.md", "3.md", "4.md"]));
    }

    #[test]
    fn which_files_are_notes() {
        let d = crate::tempdir::Dir::new();
        let f = d.path().join("bot");
        for p in [
            "README.md",
            "notes.txt",
            "requirements.txt",
            "main.rs",
            "api_token.txt",
            "My Passwords.txt",
            "out/log.md",
            "node_modules/x/README.md",
            ".hidden/a.md",
            "ψ/memory/a.md",
            "ψ/b.md",
        ] {
            std::fs::create_dir_all(f.join(p).parent().unwrap()).unwrap();
            std::fs::write(f.join(p), "text").unwrap();
        }
        std::fs::write(f.join(".gitignore"), "out/\nψ\n").unwrap();
        let stop = AtomicBool::new(false);
        let names = |i: &str| of_input(&f, i, &stop).into_iter().map(|n| (n.place, n.room)).collect::<Vec<_>>();
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(names("."), [pair("README.md", "bot"), pair("notes.txt", "bot")]);
        assert_eq!(names("ψ"), [pair("ψ/b.md", "ψ"), pair("ψ/memory/a.md", "memory")], "ψ is read though git ignores it");
        assert_eq!(names("ψ/b.md"), [pair("ψ/b.md", "b.md")]);
        assert!(names("gone").is_empty() && names("/").is_empty() && names(&"../".repeat(30)).is_empty());
    }
}
