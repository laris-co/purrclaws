//! A pane whose agent stopped at a question waits for a key nobody in a chat can press. This reads the question off the
//! pane's screen, so a client can show it as buttons, and [`super::ask_answer`] turns a choice back into keys. Wrong here is
//! a wrong key in somebody's terminal, so the rules were read off real screens (`test/fixtures/ask-menu`), and what does
//! not fit them is no question.
//!
//! Three kinds of screen, as each program draws its questions:
//!
//! - **thClaws** (0.162.0) prints a line, `[approval] Bash input={…}`, and reads a word: `y`, `n`, `yolo`;
//! - **omp** (19.9.0) draws a box: `Allow tool: bash` with choices under a cursor, or the form of its `ask` tool;
//! - **numbered choices** under a cursor, as Claude Code (2.1.358) draws them: an agent that is neither of ours, or one of
//!   ours that shows such a list.

use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;
use serde_json::Value;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct AskOption {
    pub n: usize,
    pub label: String,
    /// the grey line under it
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sub: Option<String>,
    /// the choice takes words of one's own
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub text: bool,
    /// a question with several answers: is its box ticked? All choices of such a question have it, no others do
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on: Option<bool>,
}

/// How the program that asks takes an answer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Keys {
    /// the cursor goes to the choice, Enter takes it; boxes are sent from a line of their own under them
    #[default]
    List,
    /// omp's approval box: as a list, but the choices need not be neighbours (`rows` is where each stands), and it does not
    /// hear an Enter in its first half second
    Box { rows: Vec<usize> },
    /// omp's form: Enter anywhere in the question sends it
    Form,
    /// thClaws: a word for each choice, and Enter. `no` is the word that says no; `asked` counts the questions on the
    /// screen, so the same command asked for twice is two questions
    Line { words: Vec<&'static str>, no: &'static str, asked: usize },
}

/// The question a pane waits at.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct AskMenu {
    /// its heading and question; the same lines while its clock runs and its boxes are ticked
    pub question: Vec<String>,
    pub options: Vec<AskOption>,
    /// the option the cursor is on now; one more than the last: the line that sends the boxes
    pub cursor: usize,
    /// several answers: a line under the boxes sends them
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub sends: bool,
    /// seconds until the program answers it with a no by itself
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left: Option<u64>,
    #[serde(skip)]
    pub keys: Keys,
}

/// The question a pane waits at, given its engine and what the pane is said to do. `screen` is its text without colours:
/// for thClaws with the lines as it wrote them ([`herdr_sdk::Read::unwrapped`]), for the others the visible screen.
///
/// herdr knows a numbered menu by "enter to select": while the cursor is on a box it says "done". So whatever it says
/// that is not "blocked", the menu's keys must stand under it: then it is no list in somebody's answer.
pub fn ask_at(engine: &str, status: &str, screen: &str) -> Option<AskMenu> {
    let blocked = status == "blocked";
    let own = match engine {
        "thclaws" if blocked => thclaws(screen),
        "omp" if blocked => omp(screen),
        _ => None,
    };
    own.or_else(|| numbered(screen).filter(|(_, keys)| blocked || *keys).map(|(m, _)| m))
}

/// The keys that move the cursor from one line of a question to another.
pub fn way_to(from: usize, to: usize) -> Vec<&'static str> {
    vec![if to > from { "Down" } else { "Up" }; from.abs_diff(to)]
}

/// Does the pane still ask what it asked before? Whatever is ticked or typed by now, and wherever its lines break.
pub fn same_ask(before: &AskMenu, now: &AskMenu) -> bool {
    fn bare<'a>(s: impl IntoIterator<Item = &'a str>) -> String {
        s.into_iter().flat_map(str::chars).filter(|c| !c.is_whitespace()).collect()
    }
    let one = |o: &AskOption| bare([o.label.as_str(), o.sub.as_deref().unwrap_or_default()]);
    let question = |m: &AskMenu| bare(m.question.iter().map(String::as_str));
    let kind = match (&before.keys, &now.keys) {
        (Keys::Line { asked: a, .. }, Keys::Line { asked: b, .. }) => a == b,
        (a, b) => std::mem::discriminant(a) == std::mem::discriminant(b),
    };
    kind && before.sends == now.sends
        && question(before) == question(now)
        && before.options.len() == now.options.len()
        && before.options.iter().zip(&now.options).all(|(a, b)| a.text || one(a) == one(b))
}

fn re(s: &str) -> Regex {
    Regex::new(s).expect("a pattern of ours")
}

// ── thClaws ──────────────────────────────────────────────────────────────────────────────────────────────────────────

/// The lines thClaws begins a question with. A payment's answer has an amount in it: that one is left to the terminal.
const ASKS: [&str; 4] = ["[approval] ", "[approval required] ", "[agent asks]: ", "[payment] "];
/// A value of a tool's input that is longer is cut, and says so.
const LONG: usize = 4000;

/// The dots thClaws and omp turn while they work.
pub fn spins(line: &str) -> bool {
    line.trim_start().starts_with(|c: char| ('\u{2801}'..='\u{28FF}').contains(&c))
}

/// Where thClaws' last question begins, when nobody has answered it: only its own lines, its prompt and turning dots
/// follow it. The answer is written under the dots, or behind them ([`answered_behind`]).
pub(super) fn thclaws_asks(lines: &[&str]) -> Option<(usize, usize)> {
    let at = lines.iter().rposition(|l| ASKS.iter().any(|a| l.starts_with(a)))?;
    let rest = &lines[at + 1..];
    let end = rest.iter().position(|l| spins(l) || is_prompt(l)).unwrap_or(rest.len());
    let over = |l: &&str| l.starts_with(['✓', '✗', '❯']) || l.trim_start().starts_with(['✓', '✗']);
    let free = lines[at].starts_with("[agent asks]: ");
    let waits = |l: &&str| (spins(l) && !answered_behind(l, free)) || is_prompt(l);
    (!rest[..end].iter().any(over) && rest[end..].iter().all(waits)).then_some((at, at + 1 + end))
}
/// The cursor waits at the end of the dots' line, behind the time, so the echo of what is typed there stands on that line
/// (however it wraps on the screen). Without this an approved command says "needs you" as long as it runs, and every
/// further yes is typed into it. `free`: any words are an answer.
fn answered_behind(line: &str, free: bool) -> bool {
    static TIME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s{2,}(?:\d+h ?)?(?:\d+m ?)?\d+s\s*(\S.*)$").expect("a pattern"));
    let Some(typed) = TIME.captures(line).and_then(|c| c.get(1)) else { return false };
    free || ["y", "yes", "n", "no", "yolo"].iter().any(|w| typed.as_str().trim().eq_ignore_ascii_case(w))
}
fn is_prompt(l: &str) -> bool {
    l.trim_end().ends_with('▸') || l.trim() == ">"
}

fn thclaws(screen: &str) -> Option<AskMenu> {
    let lines: Vec<&str> = screen.lines().map(str::trim_end).filter(|l| !l.is_empty()).collect();
    let (at, end) = thclaws_asks(&lines)?;
    let asked = lines.iter().filter(|l| ASKS.iter().any(|a| l.starts_with(a))).count();
    let text = lines[at..end].join("\n");
    let yes_no = |more: Option<(&'static str, &'static str)>| {
        let all = [Some(("y", "Yes")), Some(("n", "No")), more];
        let (words, labels): (Vec<_>, Vec<_>) = all.into_iter().flatten().unzip();
        (Keys::Line { words, no: "n", asked }, labels)
    };
    let (question, (keys, labels)) = if let Some(q) = text.strip_prefix("[agent asks]: ") {
        // an empty line is "no answer" to it
        let keys = Keys::Line { words: vec![""], no: "", asked };
        let options = vec![AskOption { n: 1, label: "Type an answer".into(), text: true, ..Default::default() }];
        let question = ["[agent asks]".to_string()].into_iter().chain(q.lines().map(String::from)).collect();
        return Some(AskMenu { question, options, cursor: 1, keys, ..Default::default() });
    } else if let Some(call) = text.strip_prefix("[approval] ") {
        let (tool, input) = call.split_once(" input=").unwrap_or((call, ""));
        let more = ("yolo", "Yes, and never ask again in this session (yolo)");
        ([format!("[approval] {tool}")].into_iter().chain(input_lines(input)).collect(), yes_no(Some(more)))
    } else if text.starts_with("[approval required] ") {
        (text.lines().map(|l| l.trim().to_string()).collect(), yes_no(None))
    } else {
        return None;
    };
    let options = labels.iter().zip(1..).map(|(l, n)| AskOption { n, label: l.to_string(), ..Default::default() }).collect();
    Some(AskMenu { question, options, cursor: 1, keys, ..Default::default() })
}

/// A tool's input, one field after the other, with its line breaks. All of what the program shows is shown.
fn input_lines(input: &str) -> Vec<String> {
    let Ok(Value::Object(fields)) = serde_json::from_str::<Value>(input) else {
        return input.lines().map(String::from).collect();
    };
    let one = |(k, v): (String, Value)| {
        let v = v.as_str().map_or_else(|| v.to_string(), String::from);
        let more = v.chars().count().saturating_sub(LONG);
        let cut: String = v.chars().take(LONG).collect();
        let v = if more > 0 { format!("{cut}… ({more} more characters: see the pane)") } else { v };
        // a line break, or anything else that moves the cursor, is shown as what it is
        format!("{k}: {v}").lines().map(|l| l.replace(|c: char| c.is_control() && c != '\t', "\u{fffd}")).collect::<Vec<_>>()
    };
    fields.into_iter().flat_map(one).collect()
}

// ── omp ──────────────────────────────────────────────────────────────────────────────────────────────────────────────

/// The rule in a box, as [`last_box`] gives it.
const RULE: &str = "├";

/// The last box on the screen, as its title and its rows without the frame. omp's questions are boxes that begin with
/// `╭─ `; what a tool wrote stands in boxes that begin with `╭───`.
fn last_box(screen: &str) -> Option<(String, Vec<String>)> {
    let lines: Vec<&str> = screen.lines().map(str::trim_end).collect();
    let end = lines.iter().rposition(|l| l.starts_with('╰') && l.ends_with('╯'))?;
    let top = lines[..end].iter().rposition(|l| l.starts_with('╭'))?;
    let title = lines[top].strip_prefix("╭─ ")?.trim_end_matches('╮').trim_end_matches('─').trim().to_string();
    let row = |l: &&str| {
        if l.starts_with('├') {
            return RULE.to_string();
        }
        let l = l.strip_prefix('│').unwrap_or(l);
        l.strip_suffix('│').unwrap_or(l).trim_end().strip_prefix(' ').unwrap_or_default().to_string()
    };
    Some((title, lines[top + 1..end].iter().map(row).collect()))
}

/// Is a form of omp's `ask` tool on the screen (also when the keys are with the line to type in)?
pub fn omp_form(screen: &str) -> bool {
    last_box(screen).is_some_and(|(_, rows)| rows.iter().any(|r| matches!(r.as_str(), "  Submit" | "❯ Submit")))
}

fn omp(screen: &str) -> Option<AskMenu> {
    static CLOCK: LazyLock<Regex> = LazyLock::new(|| re(r"\s*\((\d+)s\)$"));
    let (title, rows) = last_box(screen)?;
    let left = CLOCK.captures(&title).and_then(|c| c[1].parse().ok());
    let title = CLOCK.replace(&title, "").into_owned();
    let menu = if title.starts_with("Allow tool: ") { approval(title, &rows) } else { form(title, &rows) }?;
    Some(AskMenu { left, ..menu })
}

/// A row that can be chosen: is the cursor on it, and its words.
fn choice(row: &str) -> Option<(bool, &str)> {
    row.strip_prefix("❯ ").map(|l| (true, l)).or_else(|| row.strip_prefix("  ").map(|l| (false, l)))
}

/// `Allow tool: bash`: what it wants to do, then the choices, a rule, and the keys. The choices are read from the bottom up,
/// by their words: a line of the command itself can look like anything.
fn approval(title: String, rows: &[String]) -> Option<AskMenu> {
    let rule = rows.iter().rposition(|r| r == RULE)?;
    let label = |i: usize| choice(rows.get(i)?).map(|(_, l)| l);
    let last = rule.checked_sub(1)?;
    label(last).filter(|l| l.starts_with("Deny"))?;
    let mut at = last.checked_sub(1)?;
    if label(at)?.ends_with(" for this session") {
        at = at.checked_sub(1)?;
    }
    let mut remember = None;
    match label(at)? {
        "Approve" => {}
        // scopes stand above it, and over them a switch, which is no answer
        "Approve Once" => {
            let switch = (0..at).rev().find(|i| label(*i).is_some_and(|l| l.ends_with("Remember across sessions")))?;
            (at, remember) = (switch, Some(switch));
        }
        _ => return None,
    }
    let lines: Vec<usize> = (at..=last).filter(|i| Some(*i) != remember).collect();
    let options: Vec<_> =
        lines.iter().zip(1..).filter_map(|(i, n)| Some(AskOption { n, label: label(*i)?.to_string(), ..Default::default() })).collect();
    let on = (at..=last).find(|i| choice(&rows[*i]).is_some_and(|c| c.0))?;
    let cursor = lines.iter().position(|i| *i == on).map_or(0, |i| i + 1);
    if options.len() != lines.len() || cursor == 0 {
        return None;
    }
    let details = rows[..at].iter().map(|r| r.trim_end_matches(['█', '│']).trim_end().to_string()).filter(|r| !r.is_empty());
    let question = [title].into_iter().chain(details).collect();
    Some(AskMenu { question, options, cursor, keys: Keys::Box { rows: lines }, ..Default::default() })
}

/// The form of omp's `ask` tool: the open question with its choices (`○` one answer, `☐` several), the others folded to a
/// line that begins with their mark. When all are answered the cursor is on Submit.
fn form(title: String, rows: &[String]) -> Option<AskMenu> {
    static ROW: LazyLock<Regex> = LazyLock::new(|| re(r"^(❯ |  )([○◉☐☑]) (.+)$"));
    static FOLD: LazyLock<Regex> = LazyLock::new(|| re(r"^[✓○!] \S"));
    // a form that is taller than its box scrolls: a box that is ticked out of sight would be sent unseen
    if rows.iter().any(|r| r.ends_with('█')) {
        return None;
    }
    if rows.iter().any(|r| r == "❯ Submit") {
        let answers = rows.iter().map(|r| r.trim()).filter(|r| !r.is_empty() && *r != "❯ Submit").map(String::from);
        return Some(AskMenu {
            question: [title].into_iter().chain(answers).collect(),
            options: vec![AskOption { n: 1, label: "Submit".into(), ..Default::default() }],
            cursor: 1,
            ..Default::default()
        });
    }
    let first = rows.iter().position(|r| ROW.is_match(r))?;
    let mut options: Vec<AskOption> = vec![];
    let mut cursor = 0;
    let mut several = false;
    for r in &rows[first..] {
        if let Some(c) = ROW.captures(r) {
            let boxed = matches!(&c[2], "☐" | "☑");
            if options.is_empty() {
                several = boxed;
            } else if several != boxed {
                return None;
            }
            let own = c[3].strip_prefix("Other:").map(str::trim);
            // words of one's own are the label of their line, once there are some
            let label = match own {
                Some("" | "type your own") => "Other: type your own".to_string(),
                Some(words) => words.into(),
                None => c[3].trim().into(),
            };
            let on = several.then(|| &c[2] == "☑");
            options.push(AskOption { n: options.len() + 1, label, text: own.is_some(), on, sub: None });
            if &c[1] == "❯ " {
                cursor = options.len();
            }
        } else if r.starts_with("    ")
            && let Some(last) = options.last_mut()
        {
            // a long label goes on, further in
            last.label = format!("{} {}", last.label, r.trim());
        } else {
            break;
        }
    }
    if cursor == 0 {
        return None;
    }
    // the open question's own words: back to the answers of a folded one (they stand three further in), or to the top
    let from = rows[..first].iter().rposition(|r| r.starts_with("   ") || FOLD.is_match(r)).map_or(0, |i| i + 1);
    let words = rows[from..first].iter().map(|r| r.trim().to_string()).filter(|r| !r.is_empty());
    static MANY: LazyLock<Regex> = LazyLock::new(|| re(r"^(.*) · \d+ of (\d+) answered$"));
    let title = match MANY.captures(&title) {
        // how many are answered changes with the first box that is ticked: which question it is does not
        Some(c) => format!("{} · question {} of {}", &c[1], rows[..from].iter().filter(|r| FOLD.is_match(r)).count() + 1, &c[2]),
        None => title,
    };
    Some(AskMenu {
        question: [title].into_iter().chain(words).collect(),
        options,
        cursor,
        sends: several,
        keys: Keys::Form,
        ..Default::default()
    })
}

// ── numbered choices ─────────────────────────────────────────────────────────────────────────────────────────────────

/// The screen's last numbered menu, and whether its keys ("↑/↓ to navigate · esc to cancel") stand under it.
fn numbered(screen: &str) -> Option<(AskMenu, bool)> {
    static KEYS: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)^\s*(?:↑/↓|←/→|enter|space|tab|esc|ctrl\+\w) to \w+(?: ·|$)"));
    static RULE: LazyLock<Regex> = LazyLock::new(|| re(r"^\s*[─━]{20,}"));
    let lines: Vec<&str> = screen.lines().map(str::trim_end).collect();
    // the menu is the block after the last horizontal rule
    let from = lines.iter().rposition(|l| RULE.is_match(l)).map_or(0, |i| i + 1);
    let block: Vec<&str> = lines[from..].iter().copied().filter(|l| !l.is_empty()).collect();
    // the question may have a line "1. ..." of its own: the choices are the ones that hold the cursor
    (0..block.len()).filter(|i| numbered_line(block[*i]).is_some_and(|l| l.n == 1)).find_map(|first| {
        let (menu, end) = choices_at(&block, first)?;
        let (question, left) = question_of(&block[..first]);
        Some((AskMenu { question, left, ..menu }, block.get(end).is_some_and(|l| KEYS.is_match(l))))
    })
}

struct Numbered<'a> {
    n: usize,
    /// where its number stands
    column: usize,
    label: &'a str,
}
fn numbered_line(l: &str) -> Option<Numbered<'_>> {
    static OPTION: LazyLock<Regex> = LazyLock::new(|| re(r"^(\s*(?:[❯›>]\s*)?)(\d+)\.\s+(.+)$"));
    let c = OPTION.captures(l)?;
    Some(Numbered { n: c[2].parse().ok()?, column: c[1].chars().count(), label: c.get(3)?.as_str() })
}
/// The column of the first character that is neither a space nor the cursor.
fn start_of(l: &str) -> Option<usize> {
    l.chars().position(|c| !c.is_whitespace() && !"❯›>".contains(c))
}

struct Row<'a> {
    label: &'a str,
    /// where the label begins
    at: usize,
    /// ticked or not, and the words behind the box
    boxed: Option<(bool, &'a str)>,
    sub: Vec<&'a str>,
}

/// The choices that begin at line `first`, and the line after them; none when there are fewer than two or no cursor.
fn choices_at(block: &[&str], first: usize) -> Option<(AskMenu, usize)> {
    static BOX: LazyLock<Regex> = LazyLock::new(|| re(r"^\[(.)\]\s+(.+)$"));
    let column = numbered_line(block[first])?.column;
    let mut rows: Vec<Row<'_>> = vec![];
    let (mut cursor, mut sends, mut end) = (0, false, first);
    while end < block.len() {
        let l = block[end];
        let marked = l.trim_start().starts_with(['❯', '›', '>']);
        // every number stands in the same column: a description can begin with "2. ", and stands further in
        if let Some(o) = numbered_line(l).filter(|o| o.column == column) {
            if o.n != rows.len() + 1 {
                break;
            }
            let boxed = BOX.captures(o.label).and_then(|c| Some((&c[1] != " ", c.get(2)?.as_str())));
            rows.push(Row { label: o.label, at: l.chars().count() - o.label.chars().count(), boxed, sub: vec![] });
            if marked {
                cursor = rows.len();
            }
            end += 1;
            continue;
        }
        let start = start_of(l);
        if start.is_none_or(|s| s < column) {
            break;
        }
        let count = rows.len();
        let last = rows.last_mut()?;
        // the line that sends stands where the boxes begin, under the last one; what belongs to a box stands further in
        if last.boxed.is_some() && start == Some(last.at) && block.get(end + 1).and_then(|l| start_of(l)).is_none_or(|s| s < column) {
            sends = true;
            if marked {
                cursor = count + 1;
            }
            end += 1;
            break;
        }
        last.sub.push(l.trim());
        end += 1;
    }
    if rows.len() < 2 || cursor == 0 {
        return None;
    }
    let boxes = sends && rows.iter().all(|r| r.boxed.is_some());
    let count = rows.len();
    let option = |(i, r): (usize, Row<'_>)| {
        let label = r.boxed.filter(|_| boxes).map_or(r.label, |b| b.1);
        let sub = r.sub.join(" ");
        // the last box is always the one for words of one's own, and has no description: once typed, they are its label
        let own = boxes && i + 1 == count;
        AskOption {
            n: i + 1,
            label: if own && !sub.is_empty() { format!("{label} {sub}") } else { label.into() },
            text: own || label.to_lowercase().starts_with("type something"),
            on: r.boxed.filter(|_| boxes).map(|b| b.0),
            sub: Some(sub).filter(|s| !s.is_empty() && !own),
        }
    };
    let options = rows.into_iter().enumerate().map(option).collect();
    Some((AskMenu { options, cursor, sends: boxes, ..Default::default() }, end))
}

/// What stands over the choices, without its frame, its clock and the ticks behind answered questions.
fn question_of(above: &[&str]) -> (Vec<String>, Option<u64>) {
    let (lines, left) = without_clock(above.iter().map(|l| l.trim().to_string()).collect());
    let frame = |l: &str| l.chars().all(|c| "─━╌┄┈═▔▁ ".contains(c));
    let clean = |l: String| {
        let l = l.strip_prefix('│').map_or(l.as_str(), str::trim_start).trim();
        // several questions at once: "Ask  Fruits ✔   Colour   Submit"
        if l.starts_with("Ask  ") { l.replace(" ✔", "") } else { l.to_string() }
    };
    (lines.into_iter().map(clean).filter(|l| !frame(l)).collect(), left)
}

/// Some prompts count down: "⚠ Claude Code will automatically block this request in 1:52, to avoid holding up an unattended
/// session". That is another line every second (on several lines in a narrow pane), so with it no answer would ever be for
/// the question that stands there now. Words we do not know stay, without their time. A line behind "│" is a command's or
/// a file's: nothing in it is touched.
fn without_clock(mut lines: Vec<String>) -> (Vec<String>, Option<u64>) {
    static CLOCK: LazyLock<Regex> = LazyLock::new(|| {
        re(r"^⚠ ?Claude Code will automatically \w+ this \w+ in (\d+):(\d\d), to avoid holding up an unattended session\.?$")
    });
    static TIME: LazyLock<Regex> = LazyLock::new(|| re(r"\b\d+:\d\d\b"));
    let Some(at) = lines.iter().rposition(|l| l.starts_with('⚠')) else { return (lines, None) };
    let end = lines.iter().skip(at + 1).position(|l| l.starts_with('│')).map_or(lines.len(), |i| at + 1 + i);
    for i in at + 1..=end {
        let left = CLOCK.captures(&lines[at..i].join(" ")).and_then(|c| Some(c[1].parse::<u64>().ok()? * 60 + c[2].parse::<u64>().ok()?));
        if left.is_some() {
            lines.drain(at..i);
            return (lines, left);
        }
    }
    for l in &mut lines[at..end] {
        *l = TIME.replace_all(l, "…").into_owned();
    }
    (lines, None)
}

#[cfg(test)]
pub(super) mod tests {
    use serde_json::json;

    use super::*;

    pub fn screen(name: &str) -> String {
        let f = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test/fixtures/ask-menu").join(format!("{name}.txt"));
        std::fs::read_to_string(&f).unwrap_or_else(|e| panic!("{}: {e}", f.display()))
    }
    fn parse(s: &str) -> Option<AskMenu> {
        numbered(s).map(|(m, _)| m)
    }
    fn json_of(m: &AskMenu) -> Value {
        serde_json::to_value(m).unwrap()
    }
    fn labels(m: &AskMenu) -> Vec<&str> {
        m.options.iter().map(|o| o.label.as_str()).collect()
    }
    fn fruit() -> Vec<Value> {
        vec![
            json!({ "n": 1, "label": "Apple", "sub": "crisp", "on": true }),
            json!({ "n": 2, "label": "Mango", "sub": "sweet", "on": false }),
            json!({ "n": 3, "label": "Durian", "sub": "strong", "on": true }),
        ]
    }

    const MODEL_SWITCH: &str = "● Bash(sleep 20; echo done)
  ⎿  Waiting…
────────────────────────────────────────────────────────────────────────
  Ask · Model switch

  │ Opus 5.5's safeguards flagged this session. You may be seeing this for the first time.
  │ Switch to Opus 4.8 and keep going whenever this happens? You can change this later in /config.
  ❯ 1. Switch automatically
       Continue on Opus 4.8 now, and switch without asking from now on
    2. Stay on Opus 5.5
       Stop here without switching, and ask me each time a message is flagged
    3. Type something else

  ↑/↓ to navigate · enter to select · esc to cancel";

    #[test]
    fn a_menu_with_grey_lines() {
        let m = parse(MODEL_SWITCH).unwrap();
        assert_eq!(m.question[0], "Ask · Model switch");
        assert!(m.question.last().unwrap().contains("Switch to Opus 4.8"));
        assert_eq!(
            json_of(&m)["options"],
            json!([
                { "n": 1, "label": "Switch automatically", "sub": "Continue on Opus 4.8 now, and switch without asking from now on" },
                { "n": 2, "label": "Stay on Opus 5.5", "sub": "Stop here without switching, and ask me each time a message is flagged" },
                { "n": 3, "label": "Type something else", "text": true },
            ])
        );
        assert_eq!(m.cursor, 1);
        assert!(json_of(&m).get("sends").is_none() && json_of(&m).get("left").is_none());
        assert_eq!((way_to(1, 2), way_to(3, 1), way_to(1, 1)), (vec!["Down"], vec!["Up", "Up"], vec![]));
    }

    #[test]
    fn a_permission_prompt_and_screens_without_a_menu() {
        let m = parse(" Bash command\n   rm -r build\n Do you want to proceed?\n   1. Yes\n ❯ 2. Yes, and don't ask again for rm commands\n   3. No, and tell Claude what to do differently (esc)\n").unwrap();
        assert_eq!(m.question, ["Bash command", "rm -r build", "Do you want to proceed?"]);
        assert_eq!((m.options.len(), m.cursor), (3, 2));
        for none in ["● 1. a numbered answer\n  just text", "> type here\n", "  1. one\n  2. two\n", &screen("answered"), &screen("trust")]
        {
            assert_eq!(parse(none), None, "{none}");
        }
        let m = parse(&screen("permission")).unwrap();
        assert_eq!(
            m.question,
            ["Bash command", "Write a numbered list", "cat > list.txt <<'EOF'", "1. one", "2. two", "EOF", "Do you want to proceed?"]
        );
        assert_eq!((labels(&m)[0], labels(&m)[3]), ("Yes", "No"));
    }

    #[test]
    fn several_answers() {
        let own = |label: &str, on: bool| json!({ "n": 4, "label": label, "text": true, "on": on });
        let with = |o: Value| Value::Array(fruit().into_iter().chain([o]).collect());
        assert_eq!(
            json_of(&parse(&screen("boxes")).unwrap()),
            json!({ "question": ["Ask · Fruits", "Which fruits do you like?"], "options": with(own("Type something else", false)), "cursor": 3, "sends": true })
        );
        let typed = parse(&screen("boxes-own-words")).unwrap();
        assert_eq!((&json_of(&typed)["options"], typed.cursor), (&with(own("Rambutan ครับ", true)), 4));
        let narrow = json_of(&parse(&screen("boxes-narrow")).unwrap());
        assert_eq!(
            narrow["options"][3],
            own("words of my own that are much longer than this narrow pane is wide, so that they break", true)
        );
        assert_eq!(
            narrow["options"][1],
            json!({ "n": 2, "label": "1. a label that begins with a number", "sub": "[x] a description that looks like a box", "on": false })
        );
        // a box that is called Submit is a box
        assert_eq!(narrow["options"][2], json!({ "n": 3, "label": "Submit", "sub": "a choice that is called Submit", "on": false }));
        assert_eq!(narrow["sends"], true);
        let submit = parse(&screen("boxes-on-submit")).unwrap();
        assert_eq!((submit.cursor, submit.options.len(), way_to(submit.cursor, 1).len()), (5, 4, 4));
    }

    #[test]
    fn numbers_and_keys_in_the_words_are_words() {
        let m = parse(&screen("boxes-odd-words")).unwrap();
        assert_eq!(m.question, ["Ask · Plans", "Two plans:", "1. the short one", "2. the long one"]);
        assert_eq!(
            json_of(&m)["options"],
            json!([
                { "n": 1, "label": "1. short", "sub": "2. a line that looks like a choice", "on": false },
                { "n": 2, "label": "2. long", "sub": "esc to cancel, they say", "on": false },
                { "n": 3, "label": "None", "on": false },
                { "n": 4, "label": "Type something else", "text": true, "on": false },
            ])
        );
        let one = parse(&screen("one-answer-odd-words")).unwrap();
        assert_eq!(one.question.last().unwrap(), "Which do you want to confirm?");
        assert_eq!((labels(&one), one.sends), (vec!["1. short", "2. long", "None", "Type something else"], false));
        let q = parse(&screen("one-answer-number-question")).unwrap();
        assert_eq!(
            (q.question, labels(&parse(&screen("one-answer-number-question")).unwrap()).len()),
            (vec!["Ask · Which".into(), "1. or 2.?".into()], 3)
        );
        let boxy = parse("────────────────────────\n  Which is done?\n  ❯ 1. [x] this\n       the first\n    2. [ ] that\n       the second\n    3. Type something else\n\n  ↑/↓ to navigate · enter to select · esc to cancel").unwrap();
        assert_eq!((labels(&boxy), boxy.sends), (vec!["[x] this", "[ ] that", "Type something else"], false));
    }

    #[test]
    fn one_of_several_questions() {
        let text = screen("one-of-several-questions");
        let m = parse(&text).unwrap();
        assert_eq!((m.question.clone(), m.sends), (vec!["Ask  Fruits   Colour   Submit".into(), "Which fruits do you like?".into()], true));
        let before = parse(&text.replacen("Fruits ✔", "Fruits", 1).replacen("[✔]", "[ ]", 1)).unwrap();
        assert!(before.options[0].on == Some(false) && same_ask(&before, &m));
        assert_eq!(
            json_of(&parse(&screen("review")).unwrap()),
            json!({ "question": ["Ask  Fruits   Colour   Submit", "Fruits:  Apple", "Colour:  Green"], "options": [{ "n": 1, "label": "Submit answers" }, { "n": 2, "label": "Cancel" }], "cursor": 1 })
        );
        assert_eq!(parse(&screen("review-nothing")).unwrap().question, ["Ask · Fruits", "Fruits:  Not answered"]);
    }

    #[test]
    fn a_prompt_that_counts_down() {
        let wide = parse(&screen("countdown")).unwrap();
        assert_eq!((wide.left, wide.question.last().unwrap().as_str()), (Some(119), "Do you want to proceed?"));
        assert!(!wide.question.join("\n").contains('⚠'));
        let later = parse(&screen("countdown").replace(" 1:59,", " 0:07,")).unwrap();
        assert_eq!((later.left, &later.question), (Some(7), &wide.question));
        let narrow = parse(&screen("countdown-narrow")).unwrap();
        assert!(narrow.left == Some(119) && same_ask(&wide, &narrow));
        let say = |above: &str| {
            parse(&format!("────────────────────────\n{above}\n Do you want to proceed?\n ❯ 1. Yes\n   2. No\n\n esc to cancel")).unwrap()
        };
        let other = say(" ⚠ This closes by itself in 1:52");
        assert_eq!((other.question[0].as_str(), other.left), ("⚠ This closes by itself in …", None));
        let command = say(" │ echo '⚠ Claude Code will automatically block this request in 1:52'");
        assert_eq!(command.question[0], "echo '⚠ Claude Code will automatically block this request in 1:52'");
    }

    #[test]
    fn whatever_herdr_calls_the_pane() {
        for name in [
            "boxes",
            "boxes-own-words",
            "boxes-on-submit",
            "boxes-narrow",
            "one-answer-own-line",
            "one-of-several-questions",
            "review",
            "countdown-narrow",
            "permission",
        ] {
            for status in ["done", "idle", "unknown", "blocked"] {
                assert!(ask_at("", status, &screen(name)).is_some(), "{name} {status}");
            }
        }
        let list = "  ❯ 1. one\n    2. two\n";
        assert!(ask_at("omp", "blocked", list).is_some() && ask_at("omp", "idle", list).is_none());
    }

    #[test]
    fn thclaws_asks_with_a_line() {
        let ask = |s: &str| ask_at("thclaws", "blocked", s);
        let m = ask(&screen("thclaws-approval")).unwrap();
        assert_eq!(m.question, ["[approval] Bash", "command: ls", "description: List directory contents"]);
        assert_eq!(labels(&m), ["Yes", "No", "Yes, and never ask again in this session (yolo)"]);
        // all of a long file is there, with its line breaks
        let long = ask(&screen("thclaws-long")).unwrap();
        assert_eq!((long.question.len(), long.question[1].as_str()), (62, "path: notes.txt"));
        assert_eq!(long.question[61], "line 60: the quick brown fox jumps over the lazy dog");
        // answered: the answer stands under the dots
        let two = screen("thclaws-approval");
        for after in ["y\n  ✓ Bash (ls)     43s\n", "y\n  ⠙ Bash (ls)     43s\n", "n\n[denied: Bash 3s]\n", "y"] {
            assert_eq!(ask(&format!("{two}{after}")), None, "{after}");
        }
        // the same command once more is another question
        let again = ask(&format!("{two}y\n  ✓ Bash (ls)   4s\n[approval] Bash input={{\"command\":\"ls\",\"description\":\"List directory contents\"}}\n  ⠙ Bash (ls)  5s\n")).unwrap();
        assert!(again.question == m.question && !same_ask(&m, &again));
        let q = ask(&screen("thclaws-asks")).unwrap();
        assert_eq!(
            json_of(&q),
            json!({ "question": ["[agent asks]", "Which fruit do you like?"], "options": [{ "n": 1, "label": "Type an answer", "text": true }], "cursor": 1 })
        );
        let policy = ask("[approval required] Bash rm -r x\n  the policy asks for a person\n[y]es / [n]o ▸ ").unwrap();
        assert_eq!((labels(&policy), policy.question.len()), (vec!["Yes", "No"], 2));
        assert_eq!(
            ask(
                "[payment] Fetch wants to pay 3 USDC → x on y\n  asking because z\n[o]nce / [b]udget <total USDC> [per-payment cap] / [n]o ▸ "
            ),
            None
        );
        assert_eq!(ask_at("thclaws", "idle", &screen("thclaws-approval")), None);
    }

    /// As thClaws 0.162.0 leaves a pane of herdr after a yes: the `y` stands behind the dots, not under them.
    #[test]
    fn an_answer_behind_the_dots_answers() {
        let ask = "[approval] Bash input={\"command\":\"sleep 150\"}\n";
        let dots = |behind: &str| format!("{ask}  ⠹ Bash (sleep 150)          0s{behind}\n  ⠦ Bash (sleep 150)          1m 3s{behind}\n");
        assert!(ask_at("thclaws", "blocked", &dots("")).is_some());
        for yes in ["y", "n", "yolo", " y"] {
            assert_eq!(ask_at("thclaws", "blocked", &dots(yes)), None, "{yes}");
        }
        // words that are no answer to a yes or no leave it open; to its own question they are one
        assert!(ask_at("thclaws", "blocked", &dots("diff to see.")).is_some());
        assert_eq!(ask_at("thclaws", "blocked", "[agent asks]: Which?\n  ⠹ Ask          3smango\n"), None);
    }

    #[test]
    fn control_characters_of_a_command_are_shown() {
        let m = ask_at("thclaws", "blocked", "[approval] Bash input={\"command\":\"echo a\\r\\u001b[2Krm -r x\\nls\"}\n  ⠙ Bash  5s\n")
            .unwrap();
        assert_eq!(m.question, ["[approval] Bash", "command: echo a\u{fffd}\u{fffd}[2Krm -r x", "ls"]);
        let m = ask_at("thclaws", "blocked", &format!("[approval] Write input={{\"content\":\"{}\"}}\n  ⠙ Write  5s\n", "x".repeat(5000)))
            .unwrap();
        assert!(m.question[1].ends_with("… (1000 more characters: see the pane)"));
    }

    #[test]
    fn omp_asks_before_a_tool_runs() {
        let ask = |s: &str| ask_at("omp", "blocked", s);
        let m = ask(&screen("omp-approval")).unwrap();
        assert_eq!(m.question, ["Allow tool: bash", "Command: touch one.txt && ls"]);
        assert_eq!((labels(&m), m.cursor, m.left), (vec!["Approve", "Approve bash for this session", "Deny"], 1, None));
        let clock = ask(&screen("omp-approval").replace("Allow tool: bash ──────", "Allow tool: bash (42s) ")).unwrap();
        assert!(clock.left == Some(42) && same_ask(&m, &clock));
        // scopes, a switch over them, and a command that looks like choices
        let scoped = "╭─ Allow tool: bash ───────────╮\n│ Command: cat <<E             │\n│   Approve                    │\n│   ☐ Remember across sessions │\n│   Deny                       │\n│   ☐ Remember across sessions │\n│   Approve git push           │\n│ ❯ Approve Once               │\n│   Approve bash for this session │\n│   Deny                       │\n├──────────────────────────────┤\n│ ↑/↓ choose · ⎋ deny          │\n╰──────────────────────────────╯\n";
        let m = ask(scoped).unwrap();
        assert_eq!(labels(&m), ["Approve git push", "Approve Once", "Approve bash for this session", "Deny"]);
        assert_eq!((m.cursor, m.question.len(), &m.keys), (2, 5, &Keys::Box { rows: vec![5, 6, 7, 8] }));
        // what a tool wrote is no question
        assert_eq!(ask(&screen("omp-approval").replace("╭─ Allow tool", "╭─── Allow tool")), None);
        assert_eq!(ask("╭─ Allow tool: bash ─╮\n│ x │\n╰──────╯\n"), None);
    }

    #[test]
    fn the_form_of_omps_ask_tool() {
        let ask = |s: &str| ask_at("omp", "blocked", &screen(s));
        let own = "Other: type your own";
        let one = ask("omp-one-answer").unwrap();
        assert_eq!(one.question, ["Ask", "Which fruit do you like?"]);
        assert_eq!(labels(&one), ["Apple — crisp, sweet-tart, everyday fruit.", "Mango — juicy, tropical, honey-sweet when ripe.", own]);
        assert_eq!((one.cursor, one.sends, one.options[2].text, one.options[0].on), (1, false, true, None));
        let typed = ask("omp-one-answer-own-words").unwrap();
        assert!(typed.cursor == 3 && typed.options[2].label == "teal" && same_ask(&one, &typed));

        let boxes = ask("omp-boxes").unwrap();
        assert_eq!((boxes.sends, boxes.options.len(), boxes.options[3].on), (true, 4, Some(false)));
        let typed = ask("omp-boxes-own-words").unwrap();
        assert_eq!((typed.options[0].on, typed.options[3].on, typed.options[3].label.as_str()), (Some(true), Some(true), "teal ครับ"));
        assert!(same_ask(&boxes, &typed));

        let two = ask("omp-two-questions").unwrap();
        assert_eq!((two.question.clone(), two.options.len()), (vec!["Ask · question 1 of 2".into(), "Which fruit do you like?".into()], 3));
        let submit = ask("omp-submit").unwrap();
        assert_eq!((labels(&submit), submit.question[0].as_str()), (vec!["Submit"], "Ask · 2 of 2 answered"));
        assert!(omp_form(&screen("omp-submit")) && !omp_form(&screen("omp-approval")));

        let second = "╭─ Ask · 1 of 2 answered ─╮\n│ ✓ Which fruit do you like?\n│    Apple   ✓ Mango\n│\n│ Which colours do you like?\n│ ❯ ☑ Red — warm, and a label that\n│     goes on\n│   ☐ Green\n│\n│   Submit                 │\n╰──────────╯\n";
        let m = ask_at("omp", "blocked", second).unwrap();
        assert_eq!(
            (m.question, m.options[0].label.as_str()),
            (vec!["Ask · question 2 of 2".into(), "Which colours do you like?".into()], "Red — warm, and a label that goes on")
        );
        // the keys are with the line to type in; a form that scrolls
        assert_eq!(ask_at("omp", "blocked", &second.replace('❯', " ")), None);
        assert_eq!(ask_at("omp", "blocked", &second.replace("Submit                 │", "Submit                █│")), None);
    }
}
