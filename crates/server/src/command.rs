//! `purrclaws ask siam "hello"`: the command line, under the server's own name. It is the TypeScript program in `bin/`,
//! which talks to the running server over HTTP like any other client, so this process becomes it (an exec): nothing of a
//! server is started, and the exit code, the signals and the terminal are the program's.

use std::path::{Path, PathBuf};

/// The image's launcher. It knows who calls (root is the owner there), so it goes first, and by its full path: a program
/// of that name that an agent put on the PATH is not started for the owner.
const LAUNCHER: &str = "/usr/local/bin/purrbot";

/// `bin/purrbot.ts` of purrclaws' own folder: the one `PURRCLAWS_ROOT` says, else the checkout this program was built in
/// (above its `target/`, or where its sources are). Never the folder somebody stands in: an agent may have written a
/// `bin/purrbot.ts` there, and it would run as whoever typed `purrclaws`.
fn source(root: Option<&Path>, exe: Option<&Path>, sources: &Path) -> Option<PathBuf> {
    let has = |dir: &Path| Some(dir.join("bin/purrbot.ts")).filter(|p| p.is_file());
    match root {
        Some(dir) => has(dir),
        None => exe
            .and_then(|e| e.ancestors().find(|a| a.file_name().is_some_and(|n| n == "target"))?.parent())
            .and_then(has)
            // this crate is two folders below the checkout
            .or_else(|| sources.ancestors().nth(2).and_then(has)),
    }
}

/// bun, reading nothing from the folder it is started in: a `bunfig.toml` there can run a script before ours, and a `.env`
/// can name another server.
fn bun(script: PathBuf) -> Vec<PathBuf> {
    ["bun", "--no-env-file", "--config=/dev/null", "--no-install"].into_iter().map(PathBuf::from).chain([script]).collect()
}

/// What to run: `PURRCLAWS_CLI`, the image's launcher, else the source in purrclaws' folder, with bun.
fn program() -> Result<Vec<PathBuf>, String> {
    let env = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(p) = env("PURRCLAWS_CLI") {
        return Ok(bun(p));
    }
    if Path::new(LAUNCHER).is_file() {
        return Ok(vec![LAUNCHER.into()]);
    }
    let (root, exe) = (env("PURRCLAWS_ROOT"), std::env::current_exe().ok());
    source(root.as_deref(), exe.as_deref(), Path::new(env!("CARGO_MANIFEST_DIR"))).map(bun).ok_or_else(|| {
        "no command line found (bin/purrbot.ts). Say where purrclaws' folder is:\n  PURRCLAWS_ROOT=<purrclaws' folder> purrclaws help"
            .to_string()
    })
}

/// Become the command line with these arguments. It comes back only with the reason why not.
#[cfg(unix)]
pub fn run(args: Vec<String>) -> String {
    use std::os::unix::process::CommandExt;
    let words = match program() {
        Ok(w) => w,
        Err(why) => return why,
    };
    let mut c = std::process::Command::new(&words[0]);
    c.args(&words[1..]).args(args);
    if std::env::var_os("PURRBOT_CLI_NAME").is_none() {
        c.env("PURRBOT_CLI_NAME", "purrclaws"); // what its help and hints call it
    }
    let e = c.exec();
    let missing = e.kind() == std::io::ErrorKind::NotFound && words[0].as_os_str() == "bun";
    let hint = if missing { "\n  curl -fsSL https://bun.sh/install | bash" } else { "" };
    format!("could not run {}: {e}{hint}", words[0].display())
}
#[cfg(not(unix))]
pub fn run(_args: Vec<String>) -> String {
    "the command line needs a Unix system".into()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// a made-up checkout: its command line, and a program built in it
    fn checkout(at: &Path) -> PathBuf {
        std::fs::create_dir_all(at.join("bin")).unwrap();
        std::fs::write(at.join("bin/purrbot.ts"), "").unwrap();
        at.join("target/release/purrclaws")
    }

    #[test]
    fn the_command_line_of_purrclaws_and_never_of_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let (ours, theirs) = (dir.path().join("ours"), dir.path().join("theirs"));
        let exe = checkout(&ours);
        checkout(&theirs);
        let script = Some(ours.join("bin/purrbot.ts"));
        let nowhere = dir.path().join("gone/crates/server");
        assert_eq!(source(None, Some(&exe), &nowhere), script);
        // a build folder elsewhere, and an installed program: the sources it was built from
        for exe in ["/elsewhere/target/purrclaws", "/usr/bin/purrclaws"] {
            assert_eq!(source(None, Some(Path::new(exe)), &ours.join("crates/server")), script);
        }
        // said: that one and no other
        assert_eq!(source(Some(&theirs), Some(&exe), &nowhere), Some(theirs.join("bin/purrbot.ts")));
        assert_eq!(source(Some(&nowhere), Some(&exe), &nowhere), None);
        assert_eq!(source(None, Some(Path::new("/usr/bin/purrclaws")), &nowhere), None);
    }
}
