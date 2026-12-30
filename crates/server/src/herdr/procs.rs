//! The processes of this machine: which agents run, in herdr or not, and who holds how much memory. Read with `sysinfo`
//! (`/proc` on Linux, the kernel's own calls on macOS): no `ps` and no `lsof` is started.
//!
//! [`all`] looks at every process, some milliseconds of work: call it off the async threads.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use regex::Regex;
use serde::Serialize;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

use super::panes;
use crate::sessions::home;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Proc {
    pub pid: u32,
    /// 0: none
    pub parent: u32,
    /// memory in KB (RSS)
    pub kb: u64,
    /// never empty: a process that hides its arguments is called by its name
    pub argv: Vec<String>,
}

/// Every process, without the folder it is in: [`engines`] asks that for the few it is about.
pub fn all() -> Vec<Proc> {
    let mut s = System::new();
    let once = UpdateKind::OnlyIfNotSet;
    let what = ProcessRefreshKind::nothing().with_memory().with_cmd(once).without_tasks();
    s.refresh_processes_specifics(ProcessesToUpdate::All, true, what);
    s.processes()
        .values()
        // a thread is no process of its own
        .filter(|p| p.thread_kind().is_none())
        .map(|p| {
            let mut argv: Vec<String> = p.cmd().iter().map(|a| a.to_string_lossy().into_owned()).collect();
            if argv.first().is_none_or(String::is_empty) {
                argv = vec![p.name().to_string_lossy().into_owned()];
            }
            Proc { pid: p.pid().as_u32(), parent: p.parent().map(|p| p.as_u32()).unwrap_or(0), kb: p.memory() / 1024, argv }
        })
        .collect()
}

/// One look at every process, good for two seconds. With very many of them a look takes seconds, and the pages that only
/// show what runs ask again and again. Whoever is about to start or end something looks for itself ([`all`], [`engines_in`]).
#[derive(Default)]
pub struct Recent(Mutex<Option<(Instant, Arc<Vec<Proc>>)>>);

impl Recent {
    /// [`all`], or what it said a moment ago. Who asks while somebody looks waits for that look.
    pub fn all(&self) -> Arc<Vec<Proc>> {
        let mut kept = self.0.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((at, procs)) = kept.as_ref()
            && at.elapsed() < Duration::from_secs(2)
        {
            return procs.clone();
        }
        let procs = Arc::new(all());
        *kept = Some((Instant::now(), procs.clone()));
        procs
    }
}

/// The memory of this machine in MB.
pub fn total_mb() -> u64 {
    let mut s = System::new();
    s.refresh_memory();
    s.total_memory() / 1_048_576
}

/// One variable of a process of ours (`WEZTERM_PANE`), for the processes `wanted` picks by their arguments.
pub fn with_variable(name: &str, wanted: impl Fn(&[String]) -> bool) -> Vec<String> {
    let mut s = System::new();
    let what = ProcessRefreshKind::nothing().with_cmd(UpdateKind::Always).without_tasks();
    s.refresh_processes_specifics(ProcessesToUpdate::All, true, what);
    let argv = |p: &sysinfo::Process| p.cmd().iter().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>();
    let pids: Vec<_> = s.processes().iter().filter(|(_, p)| wanted(&argv(p))).map(|(pid, _)| *pid).collect();
    let what = ProcessRefreshKind::nothing().with_environ(UpdateKind::Always);
    s.refresh_processes_specifics(ProcessesToUpdate::Some(&pids), false, what);
    let key = format!("{name}=");
    let of = |p: &sysinfo::Process| p.environ().iter().find_map(|v| Some(v.to_str()?.strip_prefix(&key)?.to_string()));
    pids.iter().filter_map(|p| of(s.process(*p)?)).collect()
}

fn base(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// What a program is called: `bun /usr/local/bin/omp` is `omp`.
pub fn name_of(argv: &[String]) -> &str {
    let first = argv.first().map(|a| base(a)).unwrap_or_default();
    match argv.get(1) {
        Some(script) if matches!(first, "bun" | "node") && !script.starts_with('-') => base(script),
        _ => first,
    }
}

/// A thClaws or omp a person can talk to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Running {
    pub pid: u32,
    pub engine: &'static str,
    /// the session it was told to go on with
    pub session: Option<String>,
    /// empty: another user's, or gone
    pub cwd: String,
}

/// When these processes started, in ms since 1970 (known in whole seconds).
pub fn started(pids: &[u32]) -> HashMap<u32, u64> {
    let pids: Vec<_> = pids.iter().copied().map(Pid::from_u32).collect();
    let mut s = System::new();
    s.refresh_processes_specifics(ProcessesToUpdate::Some(&pids), false, ProcessRefreshKind::nothing().without_tasks());
    pids.iter().filter_map(|p| Some((p.as_u32(), s.process(*p)?.start_time() * 1000))).collect()
}

/// The folders these processes are in.
fn folders(pids: impl Iterator<Item = u32>) -> HashMap<u32, String> {
    let pids: Vec<_> = pids.map(Pid::from_u32).collect();
    let mut s = System::new();
    let what = ProcessRefreshKind::nothing().with_cwd(UpdateKind::Always).without_tasks();
    s.refresh_processes_specifics(ProcessesToUpdate::Some(&pids), false, what);
    pids.iter().filter_map(|p| Some((p.as_u32(), s.process(*p)?.cwd()?.to_string_lossy().into_owned()))).collect()
}

/// The thClaws and omp processes among these, but for `but` (the ones herdr's panes hold) and those another one of them
/// started.
pub fn engines(procs: &[Proc], but: &HashSet<u32>) -> Vec<Running> {
    let by_pid: HashMap<u32, &Proc> = procs.iter().map(|p| (p.pid, p)).collect();
    let is_child = |p: &Proc| {
        let (mut at, mut steps) = (p.parent, 0);
        while let Some(up) = by_pid.get(&at).filter(|_| steps < 50) {
            if panes::engine_in(&up.argv).is_some() {
                return true;
            }
            (at, steps) = (up.parent, steps + 1);
        }
        false
    };
    let mut found: Vec<_> = procs
        .iter()
        .filter(|p| !but.contains(&p.pid))
        .filter_map(|p| Some((panes::engine_in(&p.argv)?, p)))
        .filter(|(_, p)| !is_child(p))
        .map(|(engine, p)| Running { pid: p.pid, engine, session: panes::resumed_in(&p.argv), cwd: String::new() })
        .collect();
    found.sort_by_key(|r| r.pid);
    let mut at = folders(found.iter().map(|r| r.pid));
    for r in &mut found {
        r.cwd = at.remove(&r.pid).unwrap_or_default();
    }
    found
}

/// The pids of the engines that run in each of these folders, in herdr or not: the guard against a second copy of a member.
/// The processes are looked at once for all of them.
pub fn engines_in(folders: &[String]) -> Vec<Vec<u32>> {
    let running: Vec<_> = engines(&all(), &HashSet::new()).into_iter().filter(|r| !r.cwd.is_empty()).collect();
    let real = |p: &str| home::real(Path::new(p));
    let at: Vec<_> = running.iter().map(|r| (real(&r.cwd), r.pid)).collect();
    folders.iter().map(|f| at.iter().filter(|(cwd, _)| *cwd == real(f)).map(|(_, pid)| *pid).collect()).collect()
}

// ── memory ───────────────────────────────────────────────────────────────────────────────────────────────────────────

pub fn mb(kb: u64) -> u64 {
    (kb + 512) / 1024
}

/// A process and everything under it: their memory in KB, and their pids.
pub fn tree(procs: &[Proc], root: u32) -> (u64, HashSet<u32>) {
    let mut children: HashMap<u32, Vec<&Proc>> = HashMap::new();
    for p in procs {
        children.entry(p.parent).or_default().push(p);
    }
    let own = |pid: u32| procs.iter().find(|p| p.pid == pid).map_or(0, |p| p.kb);
    let (mut kb, mut pids, mut todo) = (own(root), HashSet::from([root]), vec![root]);
    while let Some(at) = todo.pop() {
        for c in children.get(&at).into_iter().flatten() {
            if pids.insert(c.pid) {
                kb += c.kb;
                todo.push(c.pid);
            }
        }
    }
    (kb, pids)
}

/// The biggest process under a pane's shell, as a person would call it: `omp`, `bun server.ts`; empty for a bare shell.
pub fn top(procs: &[Proc], pids: &HashSet<u32>, shell: u32) -> String {
    let Some(p) = procs.iter().filter(|p| pids.contains(&p.pid) && p.pid != shell).max_by_key(|p| p.kb) else { return String::new() };
    let first = base(&p.argv[0]);
    let name = name_of(&p.argv);
    if name != first && panes::engine_in(&p.argv).is_some() {
        return name.into();
    }
    if first == "bun" || first == "node" || first.starts_with("python") {
        let arg = p.argv[1..].iter().find(|a| !a.starts_with('-')).map(|a| base(a)).unwrap_or_default();
        return format!("{first} {arg}").trim().into();
    }
    first.into()
}

static APP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"/([^/]+)\.app/").expect("a pattern"));
static SCRIPT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\.(m?[jt]s|py)$|^[^-].*/\.?bin/[\w.-]+$|^/\.?bin/[\w.-]+$").expect("a pattern"));
static REPO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"github\.com/[^/]+/([^/]+)/").expect("a pattern"));

/// What a process is, in a person's words: an agent, an app with its helpers under its own name, a script or an MCP server
/// by its repository and file, else the program's name.
pub fn describe(argv: &[String]) -> String {
    if let Some(app) = APP.captures(&argv.join(" ")) {
        return format!("{} (app)", &app[1]);
    }
    match (name_of(argv), panes::engine_in(argv)) {
        (_, Some("thclaws")) => return "thClaws (agent)".into(),
        (_, Some(engine)) => return format!("{engine} (agent)"),
        ("claude" | "codex", _) => return format!("{} (agent)", name_of(argv)),
        _ => {}
    }
    let exe = argv.first().map(String::as_str).unwrap_or_default();
    let name = base(exe);
    let script = argv.iter().skip(1).find(|a| SCRIPT.is_match(a)).map(String::as_str).unwrap_or_default();
    let repo = REPO.captures(if script.is_empty() { exe } else { script }).map(|c| c[1].to_string());
    let kind = if script.to_lowercase().contains("mcp") { "MCP " } else { "" };
    let file = base(script);
    if ["bun", "node", "deno", "uv", "uvx"].contains(&name) || name.to_lowercase().starts_with("python") {
        return match repo {
            Some(repo) => format!("{kind}{repo}/{file}"),
            None if !file.is_empty() => format!("{kind}{name} {file}"),
            None => name.into(),
        };
    }
    match repo.filter(|r| r != name) {
        Some(repo) => format!("{name} ({repo})"),
        None => name.into(),
    }
}

/// Processes of one kind, their memory summed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Part {
    pub what: String,
    #[serde(rename = "rssMb")]
    pub mb: u64,
    pub n: usize,
}

/// These processes summed by what they are, the biggest first; what holds less than 10 MB is left out.
pub fn parts<'a>(procs: impl Iterator<Item = &'a Proc>) -> Vec<Part> {
    let mut all: HashMap<String, (u64, usize)> = HashMap::new();
    for p in procs {
        let e = all.entry(describe(&p.argv)).or_default();
        *e = (e.0 + p.kb, e.1 + 1);
    }
    let mut out: Vec<_> =
        all.into_iter().filter(|(_, (kb, _))| *kb >= 10 * 1024).map(|(what, (kb, n))| Part { what, mb: mb(kb), n }).collect();
    out.sort_by(|a, b| b.mb.cmp(&a.mb).then_with(|| a.what.cmp(&b.what)));
    out
}

/// The agent's own process in a pane (the biggest one of its name) and its memory in MB; `(0, 0)`: none.
pub fn agent(procs: &[Proc], pids: &HashSet<u32>, name: Option<&str>) -> (u32, u64) {
    let own = procs.iter().filter(|p| pids.contains(&p.pid) && Some(name_of(&p.argv)) == name).max_by_key(|p| p.kb);
    own.map_or((0, 0), |p| (p.pid, mb(p.kb)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(cmd: &str) -> Vec<String> {
        cmd.split(' ').map(String::from).collect()
    }
    /// `pid parent KB command`, one per line
    fn table(text: &str) -> Vec<Proc> {
        let row = |l: &str| {
            let mut w = l.trim().splitn(4, ' ');
            let mut n = || w.next()?.parse::<u64>().ok();
            let (pid, parent, kb) = (n()?, n()?, n()?);
            Some(Proc { pid: pid as u32, parent: parent as u32, kb, argv: args(w.next()?) })
        };
        text.lines().filter_map(row).collect()
    }
    const PANE: &str = "100 1 2048 -zsh
        200 100 512000 /home/x/.local/bin/thclaws --cli --resume abc
        201 200 10240 /home/x/.local/bin/bun /opt/x/mcp.ts
        300 100 4096 caffeinate -i
        400 1 99999 /home/x/.local/bin/bun /opt/purrbot/server.ts";

    #[test]
    fn a_panes_memory_is_its_shell_and_everything_under_it() {
        let procs = table(PANE);
        assert_eq!(procs.len(), 5);
        assert_eq!(tree(&procs, 100), (2048 + 512000 + 10240 + 4096, HashSet::from([100, 200, 201, 300])));
        assert_eq!(tree(&procs, 999).0, 0, "a shell that is gone");
        assert_eq!(top(&procs, &tree(&procs, 100).1, 100), "thclaws");
        assert_eq!(top(&procs, &tree(&procs, 400).1, 0), "bun server.ts");
        assert_eq!(top(&procs, &HashSet::from([100]), 100), "", "a bare shell");
    }

    #[test]
    fn what_a_process_is_in_a_persons_words() {
        for (cmd, says) in [
            (
                "/Applications/Paper.app/Contents/Frameworks/Paper Helper (Renderer).app/Contents/MacOS/Paper Helper --type=renderer",
                "Paper (app)",
            ),
            ("thclaws --cli --resume 114a", "thClaws (agent)"),
            ("bun /usr/local/bin/omp --model zai/glm-5.4", "omp (agent)"),
            ("claude --resume 114a", "claude (agent)"),
            ("/home/x/.local/bin/bun /opt/Code/github.com/demo-org/notes-oracle/bin/mcp.ts", "MCP notes-oracle/mcp.ts"),
            ("/opt/Code/github.com/demo-org/find/.venv/bin/python3 /opt/Code/github.com/demo-org/find/.venv/bin/find serve", "find/find"),
            ("node /x/node_modules/.bin/n8n-mcp", "MCP node n8n-mcp"),
            ("/home/x/.local/bin/bun server.ts", "bun server.ts"),
            ("/bin/zsh -l", "zsh"),
            ("bun", "bun"),
        ] {
            assert_eq!(describe(&args(cmd)), says, "{cmd}");
        }
    }

    #[test]
    fn summed_by_what_they_are() {
        let procs = table(
            "1 0 512000 omp --resume a
            2 1 40960 /b/bun /opt/Code/github.com/o/r/mcp.ts
            3 1 40960 /b/bun /opt/Code/github.com/o/r/mcp.ts
            4 1 2048 /bin/zsh",
        );
        let part = |what: &str, mb, n| Part { what: what.into(), mb, n };
        assert_eq!(parts(procs.iter()), [part("omp (agent)", 500, 1), part("MCP r/mcp.ts", 80, 2)]);
    }

    #[test]
    fn the_agents_own_process_not_the_server_beside_it() {
        let procs = table(
            "10 1 2048 -zsh
            20 10 460800 bun /usr/local/bin/omp --resume a
            21 20 512000 node /x/n8n-mcp
            30 1 9999 omp other",
        );
        let pids = tree(&procs, 10).1;
        assert_eq!(agent(&procs, &pids, Some("omp")), (20, 450));
        assert_eq!((agent(&procs, &pids, None), agent(&procs, &pids, Some("codex"))), ((0, 0), (0, 0)));
    }

    #[test]
    fn engines_outside_herdr() {
        let procs = table(
            "10 1 1 -zsh
            20 10 1 thclaws --cli --resume sess-1
            21 20 1 bun /usr/local/bin/omp
            30 1 1 bun /usr/local/bin/omp --resume=abc
            40 1 1 thclaws --serve
            50 1 1 vim omp",
        );
        let brief = |but: &[u32]| {
            let found = engines(&procs, &but.iter().copied().collect());
            found.into_iter().map(|r| (r.pid, r.engine, r.session.unwrap_or_default())).collect::<Vec<_>>()
        };
        assert_eq!(brief(&[]), [(20, "thclaws", "sess-1".into()), (30, "omp", "abc".to_string())]);
        assert_eq!(brief(&[10, 20, 21]), [(30, "omp", "abc".to_string())]);
    }

    #[test]
    fn a_look_is_good_for_a_moment() {
        let kept = Recent::default();
        assert!(Arc::ptr_eq(&kept.all(), &kept.all()));
    }

    #[test]
    fn this_very_process_is_there() {
        let all = all();
        let me = all.iter().find(|p| p.pid == std::process::id()).unwrap();
        assert!(me.kb > 1000 && me.parent > 0, "{me:?}");
        assert_eq!(folders([me.pid].into_iter())[&me.pid], std::env::current_dir().unwrap().to_string_lossy());
        assert!(total_mb() > 100);
        let path = std::env::var("PATH").unwrap();
        let mine = me.argv.clone();
        assert!(with_variable("PATH", |argv| argv == mine).contains(&path));
    }
}
