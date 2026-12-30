//! `purrclaws ask siam "hello"`: the command line, under the server's own name. It is the TypeScript program in `bin/`,
//! which talks to the running server over HTTP like any other client, so this process becomes it (an exec): nothing of a
//! server is started, and the exit code, the signals and the terminal are the program's.

use std::path::PathBuf;

/// The image's launcher. It knows who calls (root is the owner there), so it goes first, and by its full path: a program
/// of that name that an agent put on the PATH is not started for the owner.
const LAUNCHER: &str = "/usr/local/bin/purrbot";

/// What to run: `PURRCLAWS_CLI`, the image's launcher, else the source beside a checkout's `package.json`, with bun.
fn program() -> Result<Vec<PathBuf>, String> {
    if let Some(p) = std::env::var_os("PURRCLAWS_CLI").filter(|p| !p.is_empty()) {
        return Ok(vec!["bun".into(), p.into()]);
    }
    if std::path::Path::new(LAUNCHER).is_file() {
        return Ok(vec![LAUNCHER.into()]);
    }
    let root = crate::Settings::from_env().root;
    let source = root.join("bin/purrbot.ts");
    if source.is_file() {
        return Ok(vec!["bun".into(), source]);
    }
    let at = root.display();
    Err(format!(
        "no command line in {at}. Run it in purrclaws' folder, or say where that is:\n  PURRCLAWS_ROOT=<purrclaws' folder> purrclaws help"
    ))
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
