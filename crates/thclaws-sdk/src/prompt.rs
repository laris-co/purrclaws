//! The system prompt of a turn: thClaws' own text, put together for the turn's folder.
//!
//! thClaws' `build_full_system_prompt` cannot be used as it is: it reads parts from the process' folder, starts git, and
//! describes tools that are not here (plan mode, workflows, making documents). This one uses the same pieces (its base
//! prompt, its context block, its rules about secrets, its memory and its skill list) and says which tools there are.

use std::path::{Path, PathBuf};

use thclaws_core::context::{GitInfo, ProjectContext, find_claude_md};
use thclaws_core::memory::MemoryStore;
use thclaws_core::prompts::defaults;
use thclaws_core::skills::SkillStore;
use thclaws_core::{branding, secret_redact};

/// `path` inside `root`, with every link followed; `None` when it is not there or leads out.
pub fn inside(root: &Path, path: &Path) -> Option<PathBuf> {
    path.canonicalize().ok().filter(|p| p.starts_with(root))
}

fn text_inside(root: &Path, path: &Path) -> Option<String> {
    std::fs::read_to_string(inside(root, path)?).ok().filter(|t| !t.trim().is_empty())
}

pub struct Parts<'a> {
    /// the turn's folder, without links in it
    pub cwd: &'a Path,
    pub fenced: bool,
    pub skills: &'a SkillStore,
    /// the names of the tools this turn has
    pub tools: &'a [&'static str],
    pub append: Option<&'a str>,
}

pub fn build(p: &Parts) -> String {
    let mut out = ProjectContext {
        cwd: p.cwd.into(),
        git: if p.fenced { None } else { git(p.cwd) },
        project_instructions: instructions(p.cwd, p.fenced),
    }
    .build_system_prompt(&base(p.cwd, p.fenced));
    let mut add = |section: String| {
        if !section.trim().is_empty() {
            out.push_str("\n\n");
            out.push_str(section.trim());
        }
    };
    add(secret_redact::prompt_section().into());
    add(tools(p));
    if !p.fenced
        && let Some(dir) = inside(p.cwd, &p.cwd.join(".thclaws/memory"))
        && let Some(notes) = MemoryStore::new(dir).system_prompt_section()
    {
        add(format!("# Memory (things you noted yourself; may be stale; no source)\n{notes}"));
    }
    add(skills(p.skills));
    add(p.append.unwrap_or_default().into());
    out
}

/// thClaws' base prompt, or the one a folder or the person put in its place, where thClaws looks for them.
fn base(cwd: &Path, fenced: bool) -> String {
    const FILE: &str = "thclaws/prompt/system.md";
    let own = || {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        std::fs::read_to_string(cwd.join(format!(".{FILE}")))
            .or_else(|_| std::fs::read_to_string(home.unwrap_or_default().join(".config").join(FILE)))
    };
    let text = if fenced { None } else { own().ok() };
    branding::apply_template(text.as_deref().unwrap_or(defaults::SYSTEM))
}

/// AGENTS.md / CLAUDE.md as thClaws finds them: the person's own, those of every folder above, this folder's. In a fence
/// only this folder's: the ones above it are outside.
fn instructions(cwd: &Path, fenced: bool) -> Option<String> {
    if !fenced {
        return find_claude_md(cwd);
    }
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

/// The skill list in thClaws' words.
fn skills(store: &SkillStore) -> String {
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
    for s in all {
        out.push_str(&format!("\n- **{}** — {}", s.name, s.description));
        if !s.when_to_use.is_empty() {
            out.push_str(&format!("\n  Trigger: {}", s.when_to_use));
        }
    }
    out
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
        let of = |fenced| build(&Parts { cwd: &cwd, fenced, skills: &none, tools: &["Read", "Task"], append: Some("You are Mai.") });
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
        assert_eq!(instructions(&cwd, true), None);
        assert_eq!(todos(&cwd), None);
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
