//! The owner of this server, when the fence is on (`core::den`): coming from this computer makes nobody the owner there, so
//! two doors are opened by hand. The log shows the link that signs a browser in, and
//! `docker compose exec purrclaws purrbot …` runs with the owner's token.

use crate::App;
use crate::http::pair;

/// What the log says once the server listens: whether the fence is on, and how to get in.
pub fn welcome(app: &App) {
    if !app.settings.fenced {
        return;
    }
    let token = match pair::owner_token(app).and_then(|_| pair::token(app, false)) {
        Ok(t) => t,
        Err(e) => return eprintln!("purrclaws: the keys of this server cannot be written: {e}"),
    };
    eprintln!("purrclaws: the fence is on: the commands of an agent are not the owner here (docs/security.md)");
    say_links(app, &token);
}

/// The links with the pairing token in them, to the log. At the start, and again after a new code: `docker compose logs |
/// grep pair= | tail -1` must not end at a dead one.
pub fn say_links(app: &App, token: &str) {
    eprintln!("purrclaws: ready. Open this link in a browser on this computer: {}/?pair={token}", app.browser_url());
    if let Some(base) = app.settings.pair_base.clone().or_else(|| pair::saved_base(app)) {
        eprintln!("purrclaws: from another device: {base}/?pair={token}");
    }
}

/// Where the command line finds the number of the pipe that holds the owner's token.
pub const TOKEN_FD: &str = "PURRBOT_OWNER_FD";

/// `purrclaws as-owner <program> …`, as root: read the owner's token, become the ordinary user for good, and be that
/// program. It comes back only with a reason why not.
///
/// The token goes through a pipe that the program reads once, never through its environment: whatever a program starts
/// gets the environment it was started with, also a variable that it has deleted since (Bun's `spawn` does), and those
/// are programs whose `/proc` any command of an agent reads.
///
/// And every command of an agent is the same user. So the program must be one that this user cannot read: Linux closes the `/proc` of such a program from its first instruction on. The image makes
/// `bun` so for whoever comes with the group den, and only for them (mode 0715, root:den): this process takes the group for
/// the one moment of the exec, and the program does not have it.
#[cfg(target_os = "linux")]
pub fn run(command: Vec<String>) -> String {
    use std::io::Write;
    use std::os::fd::IntoRawFd;
    use std::os::unix::fs::MetadataExt;
    use std::os::unix::process::CommandExt;

    use nix::unistd::{Gid, Group, Uid, User, setfsgid, setgroups, setresgid, setresuid};

    let Some((program, args)) = command.split_first() else { return "as-owner needs a program to run".into() };
    if !Uid::effective().is_root() {
        return "as-owner is for root: docker compose exec purrclaws purrbot".into();
    }
    let name = std::env::var(crate::core::den::USER).unwrap_or_else(|_| "purr".into());
    let (user, den) = match (User::from_name(&name), Group::from_name("den")) {
        (Ok(Some(u)), Ok(Some(g))) if !u.uid.is_root() => (u, g.gid),
        _ => return format!("there is no user {name}, or no group den"),
    };
    let closed = std::fs::metadata(program).is_ok_and(|m| m.uid() == 0 && Gid::from_raw(m.gid()) == den && m.mode() & 0o060 == 0);
    if !closed {
        return format!(
            "{program} would show the owner's token to every command of an agent: chown root:den {program} && chmod 0715 {program}"
        );
    }
    let data = std::env::var("PURRBOT_DATA_DIR").unwrap_or_else(|_| "/var/lib/purrclaws/data".into());
    let file = std::path::Path::new(&data).join(pair::OWNER_TOKEN);
    let token = match std::fs::read_to_string(&file) {
        Ok(t) => t.trim().to_string(),
        Err(e) => return format!("{}: {e}. The server makes it at its start: docker compose logs", file.display()),
    };
    let become_user = || {
        nix::sys::prctl::set_no_new_privs()?;
        setgroups(&[])?;
        setresgid(user.gid, user.gid, user.gid)?;
        setfsgid(den);
        setresuid(user.uid, user.uid, user.uid)?;
        nix::sys::prctl::set_dumpable(false)
    };
    if let Err(e) = become_user() {
        return format!("could not become {name}: {e}");
    }
    // a token is far shorter than what a pipe holds, so writing it waits for nobody. Neither end closes itself at the exec
    let pipe = nix::unistd::pipe().map_err(std::io::Error::from).and_then(|(read, write)| {
        std::fs::File::from(write).write_all(token.as_bytes())?;
        Ok(read.into_raw_fd())
    });
    let fd = match pipe {
        Ok(fd) => fd,
        Err(e) => return format!("could not hand the token over: {e}"),
    };
    let e = std::process::Command::new(program)
        .args(args)
        .env(TOKEN_FD, fd.to_string())
        .env("HOME", &user.dir)
        .env("USER", &name)
        // what it would otherwise take from folders the agents write: transpiled code, and plugins to load in itself
        .env("BUN_RUNTIME_TRANSPILER_CACHE_PATH", "0")
        .env("PURRBOT_PLUGIN_DIRS", "/app/plugins:/var/lib/purrclaws/plugins")
        .exec();
    format!("could not run {program}: {e}")
}
#[cfg(not(target_os = "linux"))]
pub fn run(_command: Vec<String>) -> String {
    "as-owner is for the container".into()
}
