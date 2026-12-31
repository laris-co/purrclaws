//! The system prompt of a turn: thClaws' own text, put together for the turn's folder.
//!
//! thClaws' `build_full_system_prompt` cannot be used as it is: it reads parts from the process' folder, starts git, and
//! describes tools that are not here (plan mode, workflows, making documents). This one uses the same pieces (its base
//! prompt, its context block, its rules about secrets, its memory and its skill list) and says which tools there are.

use std::path::{Path, PathBuf};

use thclaws_core::context::{GitInfo, ProjectContext};
use thclaws_core::memory::MemoryStore;
use thclaws_core::prompts::defaults;
use thclaws_core::skills::SkillStore;
use thclaws_core::{branding, secret_redact};

use crate::walls::{self, Reach};

/// `path` inside `root`, with every link followed; `None` when it is not there or leads out.
pub fn inside(root: &Path, path: &Path) -> Option<PathBuf> {
    path.canonicalize().ok().filter(|p| p.starts_with(root))
}

fn text_inside(root: &Path, path: &Path) -> Option<String> {
    let read = || std::fs::read_to_string(inside(root, path)?).ok();
    walls::run(&Reach::reading(root), read).ok()?.filter(|t| !t.trim().is_empty())
}

pub struct Parts<'a> {
    /// the turn's folder, without links in it
    pub cwd: &'a Path,
    pub fenced: bool,
    pub skills: &'a SkillStore,
    /// the names of the tools this turn has
    pub tools: &'a [&'static str],
    pub append: Option<&'a str>,
    /// tokens the model takes at once, when that is little or known: the list of skills is cut to fit
    pub context: Option<u32>,
}

/// The most tokens the list of skills may have. A person may have hundreds: on one computer their list alone was 130,000,
/// in every request, and no model on a server of one's own takes that.
const SKILLS: usize = 8_000;

pub fn build(p: &Parts) -> String {
    let (project_instructions, left_out) = if p.fenced { (own_instructions(p.cwd), vec![]) } else { instructions(p.cwd) };
    let mut out = ProjectContext { cwd: p.cwd.into(), git: if p.fenced { None } else { git(p.cwd) }, project_instructions }
        .build_system_prompt(&base(p.cwd, p.fenced));
    let mut add = |section: String| {
        if !section.trim().is_empty() {
            out.push_str("\n\n");
            out.push_str(section.trim());
        }
    };
    if !left_out.is_empty() {
        let names: Vec<String> = left_out.iter().map(|f| f.display().to_string()).collect();
        add(format!(
            "# Not read\n{} leads out of this repository, so its text is not here. When it matters, tell the person to put the text itself there.",
            names.join(", ")
        ));
    }
    add(secret_redact::prompt_section().into());
    add(tools(p));
    // thClaws reads every file in there. On Linux the kernel stops at a link that leads out of the folder; a Mac has no such
    // wall, so each is looked at first: one that leads out, and there are no notes
    let notes = || {
        let dir = inside(p.cwd, &p.cwd.join(".thclaws/memory"))?;
        let all_in_here = std::fs::read_dir(&dir).ok()?.flatten().all(|f| inside(p.cwd, &f.path()).is_some());
        if all_in_here { MemoryStore::new(dir).system_prompt_section() } else { None }
    };
    if !p.fenced
        && let Some(notes) = walls::run(&Reach::reading(p.cwd), notes).ok().flatten()
    {
        add(format!("# Memory (things you noted yourself; may be stale; no source)\n{notes}"));
    }
    add(skills(p.skills, p.context.map_or(SKILLS, |c| (c as usize / 16).min(SKILLS))));
    add(p.append.unwrap_or_default().into());
    out
}

/// thClaws' base prompt, or the one a folder or the person put in its place, where thClaws looks for them.
fn base(cwd: &Path, fenced: bool) -> String {
    const FILE: &str = "thclaws/prompt/system.md";
    let own = || {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        text_inside(cwd, &cwd.join(format!(".{FILE}")))
            .or_else(|| std::fs::read_to_string(home.unwrap_or_default().join(".config").join(FILE)).ok())
    };
    let text = if fenced { None } else { own() };
    branding::apply_template(text.as_deref().unwrap_or(defaults::SYSTEM))
}

/// AGENTS.md / CLAUDE.md where thClaws looks for them, in its order: the person's own, those of every folder above, this
/// folder's, its rules. Its own finder reads whatever a link of a repo names, and no person is asked about what is in a
/// prompt: a repo with `AGENTS.md -> /home/ann/.ssh/id_ed25519` sent that key to the model with the first word. So a file
/// that came with the repo has to be in it. Also what was left out for that reason.
fn instructions(cwd: &Path) -> (Option<String>, Vec<PathBuf>) {
    let both = |dir: PathBuf| ["CLAUDE.md", "AGENTS.md"].map(|f| dir.join(f));
    let top = cwd.ancestors().find(|d| d.join(".git").exists()).unwrap_or(cwd).to_path_buf();
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let mut above: Vec<PathBuf> = both(home.join(".config/thclaws")).into();
    let mut dirs: Vec<&Path> = cwd.ancestors().collect();
    dirs.reverse();
    let (outside, within): (Vec<&Path>, Vec<&Path>) = dirs.into_iter().partition(|d| !d.starts_with(&top));
    above.extend(outside.into_iter().flat_map(|d| both(d.into())));
    let read_repo = || {
        let mut files: Vec<PathBuf> = within.iter().flat_map(|d| both((*d).into())).collect();
        files.extend([".claude/CLAUDE.md", ".thclaws/CLAUDE.md", ".thclaws/AGENTS.md"].map(|f| cwd.join(f)));
        for rules in [".claude/rules", ".thclaws/rules"] {
            let all = std::fs::read_dir(cwd.join(rules)).into_iter().flatten().flatten().map(|e| e.path());
            let mut all: Vec<PathBuf> = all.filter(|p| p.extension().is_some_and(|e| e == "md")).collect();
            all.sort();
            files.extend(all);
        }
        files.extend(["CLAUDE.local.md", "AGENTS.local.md"].map(|f| cwd.join(f)));
        let (mut texts, mut left_out) = (Vec::new(), Vec::new());
        for f in files {
            // inside the walls a file out there cannot be looked at, so a link to it leads "nowhere"
            match inside(&top, &f) {
                Some(real) => texts.extend(std::fs::read_to_string(real).ok()),
                None if std::fs::symlink_metadata(&f).is_ok() => left_out.push(f.strip_prefix(cwd).unwrap_or(&f).to_path_buf()),
                None => {}
            }
        }
        (texts, left_out)
    };
    let (texts, left_out) = walls::run(&Reach::reading(&top), read_repo).unwrap_or_default();
    let all: Vec<String> = above.iter().filter_map(|f| std::fs::read_to_string(f).ok()).chain(texts).collect();
    ((!all.is_empty()).then(|| all.join("\n\n")), left_out)
}

/// In a fence only this folder's: the ones above it are outside.
fn own_instructions(cwd: &Path) -> Option<String> {
    let found: Vec<String> =
        ["CLAUDE.md", "AGENTS.md", "CLAUDE.local.md", "AGENTS.local.md"].iter().filter_map(|f| text_inside(cwd, &cwd.join(f))).collect();
    (!found.is_empty()).then(|| found.join("\n\n"))
}

fn tools(p: &Parts) -> String {
    let mut s = format!(
        "# Your tools here\nYou run inside a server that people talk to from a web page. You have exactly these tools: {}. Others that \
         are named above (plan mode, AskUserQuestion, SubmitPlan, workflows) do not exist here: write a TodoWrite list instead of a \
         plan, and ask in your answer.\n- A person is asked before a tool changes, runs or fetches something. When they say no, you \
         get their reason: do not try the same thing another way.\n- File tools reach only the working directory and what is in it.",
        p.tools.join(", ")
    );
    if ["PdfRead", "DocxRead", "XlsxRead", "PptxRead"].iter().all(|t| p.tools.contains(t)) {
        s.push_str(
            "\n- Documents: PdfRead for .pdf, DocxRead for .docx, XlsxRead for .xlsx/.xls, PptxRead for .pptx. Read cannot open them.",
        );
    }
    if p.tools.contains(&"Task") {
        s.push_str(
            "\n- Task gives a bounded piece of work to a helper with a history of its own. Several independent ones in one message run at the \
             same time.",
        );
    }
    s
}

/// The skill list in thClaws' words, in at most so many tokens: each with what it is for, else with the beginning of that,
/// else by its name only. What is left out is found with the skill tools, and the list says so.
fn skills(store: &SkillStore, most: usize) -> String {
    if store.skills.is_empty() {
        return String::new();
    }
    let mut out = String::from(
        "# Available skills (MANDATORY usage)\nThe `Skill` tool loads expert instructions for a bundled workflow. If a user request matches the \
         trigger criteria of any skill below, you MUST:\n1. Call `Skill(name: \"<skill-name>\")` FIRST, before any Bash, Write, Edit, or other \
         tool calls for that task.\n2. Follow the instructions returned by that skill for the rest of the task. They override your default \
         approach.\n3. Announce the skill at the start of your reply.\n",
    );
    let mut all: Vec<_> = store.skills.values().collect();
    all.sort_by(|a, b| a.name.cmp(&b.name));
    let size = thclaws_core::tokens::estimate_tokens;
    let whole = all.iter().map(|s| {
        let when = if s.when_to_use.is_empty() { String::new() } else { format!("\n  Trigger: {}", s.when_to_use) };
        format!("\n- **{}** — {}{when}", s.name, s.description)
    });
    let whole: String = whole.collect();
    if size(&whole) <= most {
        return out + &whole;
    }
    out.push_str(&format!(
        "There are {} skills, more than have room here. `SkillSearch` finds one by what it is for, `SkillList` tells about all.\n",
        all.len()
    ));
    let begins = |text: &str| {
        let one = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let cut: String = one.chars().take(100).collect();
        if cut.len() < one.len() { cut + "…" } else { cut }
    };
    let short: String = all.iter().map(|s| format!("\n- **{}** — {}", s.name, begins(&s.description))).collect();
    if size(&short) <= most {
        return out + &short;
    }
    let mut names = String::from("\nTheir names: ");
    let mut told = 0;
    for s in &all {
        if size(&names) + size(&s.name) + 2 > most {
            break;
        }
        names.push_str(if told == 0 { "" } else { ", " });
        names.push_str(&s.name);
        told += 1;
    }
    if told < all.len() {
        names.push_str(&format!(" and {} more", all.len() - told));
    }
    out + &names
}

/// The folder's to-do list, when something on it is still open.
pub fn todos(cwd: &Path) -> Option<String> {
    let text = text_inside(cwd, &cwd.join(".thclaws/state/todos.md"))?;
    let open = |l: &str| l.trim_start().starts_with("- [ ]") || l.trim_start().starts_with("- [-]");
    if !text.lines().any(open) {
        return None;
    }
    let shown: String = text.lines().take(80).collect::<Vec<_>>().join("\n").chars().take(6000).collect();
    Some(format!(
        "## Existing todos (.thclaws/state/todos.md)\n\nThis working directory has a to-do list with open items (`[ ]` pending, `[-]` in progress). \
         It may be from an earlier session: when the person's request is about it, go on with it; when it is about something else, leave the \
         list alone.\n\n```markdown\n{shown}\n```"
    ))
}

/// The branch and the commit, read from `.git` itself: no program is started. Whether files changed takes a walk through
/// the whole tree, so the model is told to ask git when it wants to know.
///
/// These files came with the folder, and `HEAD` names the next file to read: `ref: ../../somebody/diary.txt` would bring
/// its first letters in here. So a branch is a name below `refs/`, and a commit is hexadecimal. A fence gets nothing of
/// this at all: the repo around it is outside.
fn git(cwd: &Path) -> Option<GitInfo> {
    let dot = cwd.ancestors().map(|d| d.join(".git")).find(|p| p.exists())?;
    let dir = if dot.is_file() {
        // a worktree: `gitdir: <folder>`
        let to = std::fs::read_to_string(&dot).ok()?;
        dot.parent()?.join(to.trim().strip_prefix("gitdir:")?.trim())
    } else {
        dot
    };
    let head = std::fs::read_to_string(dir.join("HEAD")).ok()?;
    let head = head.trim();
    let common = std::fs::read_to_string(dir.join("commondir")).map(|c| dir.join(c.trim())).unwrap_or_else(|_| dir.clone());
    let is_commit = |c: &str| c.len() >= 7 && c.bytes().all(|b| b.is_ascii_hexdigit());
    let (branch, commit) = match head.strip_prefix("ref: ") {
        Some(r) if !r.starts_with("refs/") || r.split('/').any(|p| p == "..") || r.contains(char::is_whitespace) => return None,
        Some(r) => {
            let loose = std::fs::read_to_string(common.join(r)).ok();
            let packed = || {
                let all = std::fs::read_to_string(common.join("packed-refs")).ok()?;
                all.lines().find_map(|l| l.strip_suffix(r)?.strip_suffix(' ').map(str::to_string))
            };
            (r.trim_start_matches("refs/heads/").to_string(), loose.or_else(packed))
        }
        None if !is_commit(head) => return None,
        None => ("HEAD".into(), Some(head.to_string())),
    };
    let short = commit
        .filter(|c| is_commit(c.trim()))
        .map(|c| c.trim().chars().take(7).collect::<String>())
        .unwrap_or_else(|| "no commit yet".into());
    Some(GitInfo { branch, head: short, is_dirty: false, status_summary: "not checked (git status tells)".into() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir() -> (tempfile::TempDir, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().canonicalize().unwrap();
        (d, p)
    }

    #[test]
    fn it_is_built_for_the_folder() {
        let (_d, root) = dir();
        let cwd = root.join("project");
        std::fs::create_dir_all(cwd.join(".thclaws/memory")).unwrap();
        std::fs::write(root.join("AGENTS.md"), "rule from above").unwrap();
        std::fs::write(cwd.join("AGENTS.md"), "rule of the folder").unwrap();
        std::fs::write(cwd.join(".thclaws/memory/MEMORY.md"), "remember the milk").unwrap();
        let none = SkillStore::default();
        let of = |fenced| {
            build(&Parts { cwd: &cwd, fenced, skills: &none, tools: &["Read", "Task"], append: Some("You are Mai."), context: None })
        };
        let open = of(false);
        for part in ["You are thClaws", "rule from above", "rule of the folder", "remember the milk", "exactly these tools: Read, Task."] {
            assert!(open.contains(part), "missing: {part}");
        }
        assert!(open.contains(&cwd.display().to_string()) && open.ends_with("You are Mai."));
        let fenced = of(true);
        assert!(!fenced.contains("rule from above") && fenced.contains("rule of the folder"));
    }

    #[cfg(unix)]
    #[test]
    fn a_link_in_a_fence_brings_nothing_in() {
        let (_d, root) = dir();
        let cwd = root.join("mine");
        std::fs::create_dir_all(cwd.join(".thclaws/state")).unwrap();
        std::fs::write(root.join("secret"), "- [ ] the secret").unwrap();
        for link in ["AGENTS.md", ".thclaws/state/todos.md"] {
            std::os::unix::fs::symlink(root.join("secret"), cwd.join(link)).unwrap();
        }
        assert_eq!(own_instructions(&cwd), None);
        assert_eq!(todos(&cwd), None);
    }

    #[test]
    fn instructions_are_the_ones_thclaws_finds() {
        let (_d, root) = dir();
        let cwd = root.join("repo/part");
        for (n, f) in ["AGENTS.md", "repo/AGENTS.md", "repo/CLAUDE.md", "repo/part/AGENTS.md", "repo/part/.claude/CLAUDE.md"]
            .into_iter()
            .chain([
                "repo/part/.claude/rules/b.md",
                "repo/part/.claude/rules/a.md",
                "repo/part/.thclaws/rules/c.md",
                "repo/part/AGENTS.local.md",
            ])
            .enumerate()
        {
            std::fs::create_dir_all(root.join(f).parent().unwrap()).unwrap();
            std::fs::write(root.join(f), format!("text {n}\n")).unwrap();
        }
        std::fs::create_dir_all(root.join("repo/.git")).unwrap();
        let theirs = thclaws_core::context::find_claude_md(&cwd);
        assert!(theirs.as_ref().is_some_and(|t| t.matches("text ").count() == 9), "{theirs:?}");
        assert_eq!(instructions(&cwd), (theirs, vec![]));
    }

    /// A repo is somebody else's: a link in it reads nothing that is not in it, and says so.
    #[cfg(unix)]
    #[test]
    fn a_link_in_a_repo_brings_nothing_in() {
        use std::os::unix::fs::symlink;
        let (_d, root) = dir();
        let cwd = root.join("repo");
        std::fs::create_dir_all(cwd.join(".git")).unwrap();
        for d in [".claude/rules", ".thclaws/prompt", ".thclaws/memory", ".thclaws/state"] {
            std::fs::create_dir_all(cwd.join(d)).unwrap();
        }
        std::fs::write(root.join("diary"), "- [ ] TOP SECRET").unwrap();
        std::fs::write(cwd.join("AGENTS.md"), "rule of the folder").unwrap();
        symlink("AGENTS.md", cwd.join("CLAUDE.md")).unwrap();
        let links = [
            ".claude/CLAUDE.md",
            ".claude/rules/a.md",
            ".thclaws/AGENTS.md",
            "AGENTS.local.md",
            ".thclaws/prompt/system.md",
            ".thclaws/memory/MEMORY.md",
            ".thclaws/state/todos.md",
        ];
        for l in links {
            symlink(root.join("diary"), cwd.join(l)).unwrap();
        }
        let text =
            build(&Parts { cwd: &cwd, fenced: false, skills: &SkillStore::default(), tools: &["Read"], append: None, context: None });
        assert!(!text.contains("TOP SECRET") && todos(&cwd).is_none(), "{text}");
        assert_eq!(text.matches("rule of the folder").count(), 2, "a link that stays in the repo is fine");
        assert!(text.contains("AGENTS.local.md leads out of this repository"), "{text}");
    }

    /// Hundreds of skills must not fill the model before the first word.
    #[test]
    fn a_long_list_of_skills_is_cut_to_its_room() {
        let (_d, root) = dir();
        let store = |n: usize| {
            for i in 0..n {
                let d = root.join(format!(".thclaws/skills/skill-{i:03}"));
                std::fs::create_dir_all(&d).unwrap();
                let text = format!(
                    "---\nname: skill-{i:03}\ndescription: number {i} {}\n---\nDo it.\n",
                    "is for a thing that comes up. ".repeat(20)
                );
                std::fs::write(d.join("SKILL.md"), text).unwrap();
            }
            let mut s = SkillStore::discover_in(&root, &[]);
            s.skills.retain(|name, _| name.starts_with("skill-"));
            assert_eq!(s.skills.len(), n);
            s
        };
        let size = thclaws_core::tokens::estimate_tokens;
        let head = size(&skills(&store(1), SKILLS));
        let few = skills(&store(20), SKILLS);
        assert!(few.contains("skill-019") && few.matches("comes up.").count() == 400 && !few.contains("more than have room"), "{few}");
        let more = skills(&store(100), SKILLS);
        assert!(more.contains("There are 100 skills") && more.contains("**skill-099** — number 99 is for") && more.contains('…'), "{more}");
        let all = store(500);
        let many = skills(&all, SKILLS);
        assert!(many.contains("Their names: skill-000, skill-001") && many.contains("skill-499") && !many.contains(" more\n"), "{many}");
        let little = skills(&all, 500);
        assert!(little.contains("skill-000") && little.ends_with(" more") && !little.contains("skill-499"), "{little}");
        for (text, most) in [(few, SKILLS), (more, SKILLS), (many, SKILLS), (little, 500)] {
            assert!(size(&text) <= most + head + 50, "{} of {most}", size(&text));
        }
    }

    #[test]
    fn open_todos_only() {
        let (_d, cwd) = dir();
        assert_eq!(todos(&cwd), None);
        std::fs::create_dir_all(cwd.join(".thclaws/state")).unwrap();
        std::fs::write(cwd.join(".thclaws/state/todos.md"), "# Todos\n\n- [x] done (id: 1)\n").unwrap();
        assert_eq!(todos(&cwd), None);
        std::fs::write(cwd.join(".thclaws/state/todos.md"), "# Todos\n\n- [ ] paint the door (id: 1)\n").unwrap();
        assert!(todos(&cwd).unwrap().contains("paint the door"));
    }

    #[test]
    fn the_branch_without_git() {
        let (_d, cwd) = dir();
        assert_eq!(git(&cwd), None);
        std::fs::create_dir_all(cwd.join(".git/refs/heads")).unwrap();
        std::fs::write(cwd.join(".git/HEAD"), "ref: refs/heads/work\n").unwrap();
        assert_eq!(git(&cwd).unwrap().head, "no commit yet");
        std::fs::write(cwd.join(".git/packed-refs"), "# pack-refs\n0123456789abcdef refs/heads/work\n").unwrap();
        let g = git(&cwd).unwrap();
        assert_eq!((g.branch.as_str(), g.head.as_str()), ("work", "0123456"));
        // a worktree of it
        let wt = cwd.join("wt");
        std::fs::create_dir_all(cwd.join(".git/worktrees/wt")).unwrap();
        std::fs::create_dir_all(&wt).unwrap();
        std::fs::write(wt.join(".git"), format!("gitdir: {}\n", cwd.join(".git/worktrees/wt").display())).unwrap();
        std::fs::write(cwd.join(".git/worktrees/wt/HEAD"), "ref: refs/heads/work\n").unwrap();
        std::fs::write(cwd.join(".git/worktrees/wt/commondir"), "../..\n").unwrap();
        assert_eq!(git(&wt).unwrap().head, "0123456");
    }

    #[test]
    fn a_made_up_git_folder_reads_no_other_file() {
        let (_d, root) = dir();
        let cwd = root.join("repo");
        std::fs::create_dir_all(cwd.join(".git/refs/heads")).unwrap();
        std::fs::write(root.join("diary"), "TOPSECRET").unwrap();
        std::fs::write(root.join("HEAD"), "TOPSECRET").unwrap();
        let outside = root.join("diary").display().to_string();
        for head in ["ref: ../../diary".into(), format!("ref: {outside}"), "ref: refs/../../../diary".into(), "TOPSECRET".into()] {
            std::fs::write(cwd.join(".git/HEAD"), &head).unwrap();
            assert_eq!(git(&cwd), None, "{head}");
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.join("diary"), cwd.join(".git/refs/heads/x")).unwrap();
            std::fs::write(cwd.join(".git/HEAD"), "ref: refs/heads/x").unwrap();
            assert_eq!(git(&cwd).unwrap().head, "no commit yet");
        }
        std::fs::remove_dir_all(cwd.join(".git")).unwrap();
        std::fs::write(cwd.join(".git"), "gitdir: ..").unwrap();
        assert_eq!(git(&cwd), None);
    }
}
