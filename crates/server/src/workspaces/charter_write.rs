//! Adding a member writes it into the charter as a git commit on a branch of its own: the team file edited as text
//! (comments and order stay), then `oracles/<name>/config.yaml`. The charter's own checkout is not touched (`git`), and the
//! branch is left for a person to push or merge: nothing is pushed here.

use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;

use super::{git, yaml};
use crate::http::Fail;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct NewMember {
    pub name: String,
    pub role: Option<String>,
    pub body: Option<String>,
    pub machine: Option<String>,
    pub engine: Option<String>,
    pub model: Option<String>,
    pub soul: Option<String>,
    pub token: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Added {
    pub repo: String,
    pub branch: String,
    pub commit: String,
    pub files: Vec<String>,
    /// what `git show --stat` says of it
    pub diff: String,
}

// characters that YAML takes for the end of a line, or does not take at all, wherever they stand
fn odd(c: char) -> bool {
    matches!(c, '\u{7f}'..='\u{9f}' | '\u{2028}' | '\u{2029}' | '\u{feff}' | '\u{fffe}' | '\u{ffff}')
}
// JSON's quoting is YAML's too, but for these
fn quoted(v: &str) -> String {
    let json = serde_json::Value::from(v).to_string();
    json.chars().map(|c| if odd(c) { format!("\\u{:04x}", c as u32) } else { c.into() }).collect()
}
// one value as YAML writes it on its own line: plain when it can only be a word or a path, quoted when it could be
// anything else to YAML (a number, a yes, a brace)
fn scalar(v: &str) -> String {
    static PLAIN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z/~][A-Za-z0-9_./@-]*$").expect("a pattern"));
    const WORDS: [&str; 10] = ["true", "false", "null", "yes", "no", "on", "off", "y", "n", "~"];
    if PLAIN.is_match(v) && !WORDS.contains(&v.to_lowercase().as_str()) { v.into() } else { quoted(v) }
}
fn said(v: &Option<String>) -> Option<&str> {
    v.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

/// The member's own file.
pub fn member_config(m: &NewMember, by: &str, date: &str) -> String {
    let mut out = vec![format!("# {}: added by {by} on {date}", m.name)];
    for (k, v) in [("body", &m.body), ("machine", &m.machine), ("engine", &m.engine), ("model", &m.model), ("claude_token", &m.token)] {
        out.extend(said(v).map(|v| format!("{k}: {}", scalar(v))));
    }
    out.push("enabled: true".into());
    if let Some(soul) = said(&m.soul) {
        let soul = soul.replace("\r\n", "\n");
        if soul.contains(|c| odd(c) || (c.is_control() && c != '\n' && c != '\t')) {
            out.push(format!("soul: {}", quoted(&soul)));
        } else {
            out.push("soul: |".into());
            out.extend(soul.lines().map(|l| if l.trim().is_empty() { String::new() } else { format!("  {}", l.trim_end()) }));
        }
    }
    format!("{}\n", out.join("\n"))
}

/// The team file with the member after the last line of its `members:` block.
pub fn add_member_text(text: &str, m: &NewMember) -> Result<String, Fail> {
    static BLOCK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^members:\s*(#.*)?$").expect("a pattern"));
    let mut lines: Vec<&str> = text.split('\n').collect();
    let at = lines.iter().position(|l| BLOCK.is_match(l)).ok_or_else(|| Fail::bad("the team file has no members: block"))?;
    let now = yaml::parse(text).map_err(|e| Fail::bad(format!("the team file's YAML does not parse: {e}")))?;
    if now["members"].as_array().into_iter().flatten().any(|x| yaml::js(&x["name"]) == m.name) {
        return Err(Fail::bad(format!("{} is already a member", m.name)));
    }
    let mut end = at;
    for (i, l) in lines.iter().enumerate().skip(at + 1) {
        let t = l.trim_start();
        if l.trim().is_empty() || (t.starts_with('#') && l.len() - t.len() < 2) {
            continue;
        }
        // its items may stand at the margin (`- name:`) or further in
        if l.len() - t.len() >= 2 || t.starts_with("- ") { end = i } else { break }
    }
    let role = said(&m.role).map(|r| format!("    role: {}", quoted(r)));
    // an item stands where the others stand
    let indent = lines[at + 1..=end].iter().find(|l| l.trim_start().starts_with("- ")).map_or(2, |l| l.len() - l.trim_start().len());
    let shift = |s: &str| format!("{}{}", " ".repeat(indent), &s[2..]);
    let mut add = vec![shift(&format!("  - name: {}", scalar(&m.name)))];
    add.extend(role.as_deref().map(shift));
    lines.splice(end + 1..end + 1, add.iter().map(String::as_str));
    let text = lines.join("\n");
    // never commit a file nobody can read: a list this simple edit does not understand is left to the person
    let there = |v: &serde_json::Value| v["members"].as_array().is_some_and(|l| l.iter().any(|x| x["name"] == m.name.as_str()));
    if !yaml::parse(&text).is_ok_and(|v| there(&v)) {
        return Err(Fail::bad(format!("could not add {} to members: in the team file: write it in by hand", m.name)));
    }
    Ok(text)
}

/// Commit a new member to the charter. `by` says who did it, in the file and the message.
pub fn add_member(charter: &Path, team_file: &str, m: &NewMember, by: &str) -> Result<Added, Fail> {
    let b = m.name.as_bytes();
    let ok = |c: &u8| c.is_ascii_lowercase() || c.is_ascii_digit();
    if !(2..=61).contains(&b.len()) || !ok(&b[0]) || !b.iter().all(|c| ok(c) || *c == b'-') {
        return Err(Fail::bad("name: lowercase letters, digits and - only"));
    }
    // the team file may be a link into the team's own repository: commit where the file really lives
    let real = std::fs::canonicalize(charter.join("teams").join(team_file))?;
    let repo = git::root(real.parent().unwrap_or(charter))?;
    let rel = real.strip_prefix(&repo).unwrap_or(&real).to_string_lossy().into_owned();
    let date = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let branch = format!("purrbot/add-{}-{date}", m.name);
    let at = repo.display();
    if !git::has_commit(&repo) {
        return Err(Fail::bad(format!(
            "{at} has no commit yet, so there is nothing to start a branch from: git -C {at} add -A && git -C {at} commit -m \"The team charter\""
        )));
    }
    let Some(text) = git::file_at_head(&repo, &rel)? else {
        return Err(Fail::bad(format!(
            "{rel} is not in the last commit of {at}, where a new member starts from: git -C {at} add -A && git -C {at} commit -m \"Our team\""
        )));
    };
    let mut files = vec![(rel, add_member_text(&text, m)?)];
    // the member's own config: in the charter's oracles/, only when the team file lives in that same repository
    let config = format!("oracles/{}/config.yaml", m.name);
    if git::root(charter).is_ok_and(|r| r == repo) && git::file_at_head(&repo, &config)?.is_none() {
        files.push((config, member_config(m, by, &date)));
    }
    let role = said(&m.role).map(|r| format!(" ({r})")).unwrap_or_default();
    let message = format!(
        "charter: add {}{role}\n\nAdded from purrbot ({by}). Push this branch and open a PR to make it part of the charter.\n",
        m.name
    );
    let made = git::commit_on_branch(&repo, &branch, &files, &message)?;
    let files = files.into_iter().map(|(p, _)| p).collect();
    Ok(Added { repo: repo.to_string_lossy().into(), branch, commit: made.commit, files, diff: made.stat })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(name: &str, role: Option<&str>) -> NewMember {
        NewMember { name: name.into(), role: role.map(String::from), ..Default::default() }
    }

    #[test]
    fn the_team_file_keeps_its_comments_and_order() {
        let y =
            "# the day shift\nname: day\nmembers: # who\n  - name: a\n    role: x\n  # a note\n  - name: b   # counts\n\nsleep: adhoc\n";
        assert_eq!(
            add_member_text(y, &member("c", Some("Watches \"the\" door"))).unwrap(),
            "# the day shift\nname: day\nmembers: # who\n  - name: a\n    role: x\n  # a note\n  - name: b   # counts\n  - name: c\n    role: \"Watches \\\"the\\\" door\"\n\nsleep: adhoc\n"
        );
        assert_eq!(add_member_text(y, &member("b", None)).unwrap_err().message, "b is already a member");
        assert_eq!(add_member_text("name: x\n", &member("b", None)).unwrap_err().message, "the team file has no members: block");
        // items at the margin are YAML too
        let y = "members:\n- name: a\n  role: x\nlead: a\n";
        assert_eq!(
            add_member_text(y, &member("c", Some("r"))).unwrap(),
            "members:\n- name: a\n  role: x\n- name: c\n  role: \"r\"\nlead: a\n"
        );
        assert_eq!(add_member_text("members:\n", &member("c", None)).unwrap(), "members:\n  - name: c\n");
    }

    #[test]
    fn its_own_file_reads_back_as_it_was_given() {
        let m = NewMember {
            name: "mee".into(),
            engine: Some("omp".into()),
            body: Some("~/team/mee".into()),
            token: Some("yes".into()),
            soul: Some("You are Mee.\n\n  You never: shout.\n".into()),
            ..Default::default()
        };
        let text = member_config(&m, "purrclaws on testbox", "2026-12-30");
        assert_eq!(
            text,
            "# mee: added by purrclaws on testbox on 2026-12-30\nbody: ~/team/mee\nengine: omp\nclaude_token: \"yes\"\nenabled: true\nsoul: |\n  You are Mee.\n\n    You never: shout.\n"
        );
        let v = crate::workspaces::yaml::parse(&text).unwrap();
        assert_eq!((v["claude_token"].as_str(), v["soul"].as_str()), (Some("yes"), Some("You are Mee.\n\n  You never: shout.\n")));
    }
}
