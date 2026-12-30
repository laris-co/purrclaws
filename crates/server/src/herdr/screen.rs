//! What thClaws and omp are doing, read off their screens. herdr does not know thClaws at all, and it knows omp's state only
//! where its own omp integration is installed: without a look at the screen, a pane that waits for a yes would be called
//! "idle", and the next message would be typed into its question. The rules were read off thClaws 0.162.0 and omp 19.9.0
//! in panes of herdr 0.9.5; a screen that fits none of them has no answer here.

use herdr_sdk::{Read, Status};

use super::ask_menu::{spins, thclaws_asks};

/// What to read of a pane to know what its engine does. thClaws writes line after line, and its question may be a line of
/// several screens (a file it wants to write): so its last lines as it wrote them, not what fits on the screen.
pub fn what_to_read(engine: &str) -> Read {
    if engine == "thclaws" { Read::unwrapped(400) } else { Read::visible() }
}

/// `screen` is the pane's text without colours, as [`what_to_read`] says.
pub fn status(engine: &str, screen: &str) -> Option<Status> {
    let lines: Vec<&str> = screen.lines().map(str::trim_end).filter(|l| !l.is_empty()).collect();
    match engine {
        "thclaws" => thclaws(&lines),
        "omp" => omp(&lines),
        _ => None,
    }
}

/// A line-by-line terminal: what it does stands last.
fn thclaws(lines: &[&str]) -> Option<Status> {
    let last = lines.last()?;
    if last.starts_with('❯') {
        return Some(Status::Idle);
    }
    // it asks with a line, and goes on turning its dots under it; anything else is words on their way, or dots
    Some(if thclaws_asks(lines).is_some() { Status::Blocked } else { Status::Working })
}

/// A full screen: its status row stands over the line to type in ("╰─").
fn omp(lines: &[&str]) -> Option<Status> {
    let Some(at) = lines.iter().rposition(|l| l.starts_with("╰─") && !l.ends_with('╯')).filter(|at| *at > 0) else {
        // the questions of its first run have the whole screen
        return lines.last().filter(|l| l.contains("Esc skip")).map(|_| Status::Blocked);
    };
    let row = lines[at - 1].trim_start();
    let asks = lines[..at].iter().rev().take(6).any(|l| l.starts_with('│') && l.contains("⎋ deny"));
    if row.starts_with('❓') || asks {
        Some(Status::Blocked)
    } else if spins(row) {
        Some(Status::Working)
    } else if row.starts_with('π') {
        Some(Status::Idle)
    } else {
        None
    }
}

/// The sessions a thClaws' text names, the first first. Its first lines name the one it is on; a program that was started
/// with none (`thclaws --cli`) says it nowhere else, and whatever it prints later may look the same ([`super::identity`]).
pub fn thclaws_sessions(text: &str) -> impl Iterator<Item = &str> {
    text.lines().filter_map(|l| {
        let (_, id) = l.trim_end().strip_prefix("thClaws ")?.split_once(" · session: ")?;
        (!id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')).then_some(id)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const THCLAWS: &str = "\
thClaws 0.162.0 (fbb282e) — model: zai/glm-5.4 · permissions: ask · session: sess-18f605085b7412b7
Type /help for commands, /quit to exit.
❯ ";
    const ASKS: &str = r#"❯ Run the shell command: touch made-by-thclaws. Then answer with one word.
The user wants me to run `touch made-by-thclaws` and then reply with a single word.
  ⠋ Bash (touch made-by-thclaws && ls -l made-by-thclaws)                                    0s
confirm with "Done".
[approval] Bash input={"command":"touch made-by-thclaws && ls -l made-by-thclaws","description":"Create empty file made
-by-thclaws in workspace"}
  ⠸ Bash (touch made-by-thclaws && ls -l made-by-thclaws)                                    1s
"#;

    #[test]
    fn what_thclaws_does() {
        let is = |s: &str| status("thclaws", s);
        assert_eq!(is(THCLAWS), Some(Status::Idle));
        assert_eq!(is(&THCLAWS.replace("❯ ", "❯ [marketplace] auto-refreshed: 3 skill(s)\n\n")), Some(Status::Idle));
        assert_eq!(is(&format!("{THCLAWS}Run it.\n  ⠙ Thinking (1s)\n")), Some(Status::Working));
        assert_eq!(is(&format!("{THCLAWS}Run it.\nI'll execute the command in")), Some(Status::Working));
        assert_eq!(is(ASKS), Some(Status::Blocked));
        // answered: first the tool runs, then the model goes on, then it waits for the next message
        assert_eq!(is(&format!("{ASKS}y\n  ⠙ Bash (touch made-by-thclaws)    7s")), Some(Status::Working));
        assert_eq!(is(&format!("{ASKS}y\n  ✓ Bash (touch made-by-thclaws)    6s\n  ⠙ Thinking (11s)")), Some(Status::Working));
        assert_eq!(is(&format!("{ASKS}y\n  ✓ Bash (touch made-by-thclaws)    6s\nDone.\n[tokens: 3in/8out]\n❯")), Some(Status::Idle));
        assert_eq!(is("  \n"), None);
        assert_eq!(status("codex", ASKS), None);
    }

    #[test]
    fn which_sessions_thclaws_names() {
        let both = format!("{THCLAWS}\n{}", THCLAWS.replace("7412b7", "000000"));
        assert_eq!(thclaws_sessions(&both).collect::<Vec<_>>(), ["sess-18f605085b7412b7", "sess-18f605085b000000"]);
        assert_eq!(thclaws_sessions("say: thClaws 1 · session: x").count(), 0);
    }

    #[test]
    fn what_omp_does() {
        let is = |s: &str| status("omp", s);
        let row =
            |r: &str| format!(" Denied\n\n {r} > ◉ GLM-5.4 > 📁 ~/demo/web > $0.03 ▶─1%────╎──┃──1M─\n╰─                 ⇧⇥ to change\n");
        assert_eq!(is(&row("π")), Some(Status::Idle));
        assert_eq!(is(&row("⣠ 10s")), Some(Status::Working));
        assert_eq!(is(&row("❓ 9s")), Some(Status::Blocked));
        let tool = "╭─ Allow tool: bash ───╮\n│ Command: echo hello  │\n│ ❯ Approve            │\n├──────────────────────┤\n│ ↑/↓ choose · ⏎ select · ⎋ deny · Ctrl+O details │\n╰──────────────────────╯\n";
        assert_eq!(is(&format!("{tool}{}", row("⣠ 10s").trim_start_matches(" Denied\n\n"))), Some(Status::Blocked));
        assert_eq!(is("  Setup step 1 of 6\n\n   Up/Down select · Enter confirm · Esc skip · Ctrl+C exit setup\n"), Some(Status::Blocked));
        assert_eq!(is("$ omp --version\n19.9.0\n$"), None);
    }
}
