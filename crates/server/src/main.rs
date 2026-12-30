//! `purrclaws`: starts the server.
//!
//! thClaws runs inside this program, and it runs shell commands in a sandbox by starting this very program again with
//! `__confine` as its first argument. That call must be answered before anything else happens, or every shell command
//! would start a second server.

use purrclaws::core::{den, moving};

fn main() -> std::process::ExitCode {
    thclaws_sdk::maybe_handle_confine_subcommand();
    // or the guard, which ends what a killed server left running
    purr_guard::run_if_asked();
    // the model key will be in this program's memory: before that, shut it to other programs of the same user. The commands
    // an agent runs are such programs
    #[cfg(target_os = "linux")]
    if let Err(e) = rustix::process::set_dumpable_behavior(rustix::process::DumpableBehavior::NotDumpable) {
        eprintln!("purrclaws: other programs of this user can read this one's memory, and the model key in it: {e}");
    }
    let mut args = std::env::args().skip(1);
    let fail = |why: &str| {
        eprintln!("purrclaws: {why}");
        std::process::ExitCode::FAILURE
    };
    match args.next().as_deref() {
        // while there is one thread: whoever started this as root did it for this line
        None | Some("serve") => {
            if let Err(e) = den::enter() {
                return fail(&e);
            }
        }
        Some("as-owner") => return fail(&purrclaws::owner::run(args.collect())),
        Some("hub") => return std::process::ExitCode::from(purrclaws::hub::cli::main(args.collect())),
        Some("--version" | "-V" | "version") => {
            println!("purrclaws {}", purrclaws::VERSION);
            return std::process::ExitCode::SUCCESS;
        }
        Some(other) => {
            eprintln!(
                "purrclaws: unknown command {other}\n  purrclaws serve                    start the server (the default)\n  purrclaws as-owner <program> ...   as root: run it as the ordinary user, with the owner's token\n  purrclaws hub <command> ...        inside a chat: send, tree, sync, reply, report\n  purrclaws --version"
            );
            return std::process::ExitCode::from(2);
        }
    }
    let mut settings = purrclaws::Settings::from_env();
    if settings.key_on_stdin() {
        // once, before anything is started that would share this input
        settings.glm_key = purrclaws::core::secret::Secret::from_reader(std::io::stdin());
    }
    if let Err(e) = den::check(&settings.data) {
        return fail(&e);
    }
    // before anything reads the data, and before any command of an agent can run
    if den::is_on() {
        match moving::move_in(&settings.open, &settings.data) {
            Ok(said) => said.iter().for_each(|l| eprintln!("purrclaws: {l}")),
            Err(e) => return fail(&e.to_string()),
        }
        // where plugins of yours were before the fence: a command of an agent writes there, so nothing is started from it
        let old = settings.open("plugins");
        if old != settings.data.join("plugins") && std::fs::read_dir(&old).is_ok_and(|mut d| d.next().is_some()) {
            eprintln!(
                "purrclaws: the plugins in {} are not started any more. From the host: docker compose cp <plugin> purrclaws:/var/lib/purrclaws/plugins/",
                old.display()
            );
        }
    }
    let runtime = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
        Ok(r) => r,
        Err(e) => return fail(&format!("could not start: {e}")),
    };
    purr_guard::start();
    let served = runtime.block_on(purrclaws::serve(settings));
    // a walk over a slow disk must not hold the end of the program
    runtime.shutdown_timeout(std::time::Duration::from_secs(1));
    purr_guard::bye();
    match served {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => fail(&format!("{e:#}")),
    }
}
