//! `purrclaws`: starts the server.
//!
//! thClaws runs inside this program, and it runs shell commands in a sandbox by starting this very program again with
//! `__confine` as its first argument. That call must be answered before anything else happens, or every shell command
//! would start a second server.

fn main() -> std::process::ExitCode {
    thclaws_sdk::maybe_handle_confine_subcommand();
    // the model key will be in this program's memory: before that, shut it to other programs of the same user. The commands
    // an agent runs are such programs
    #[cfg(target_os = "linux")]
    if let Err(e) = rustix::process::set_dumpable_behavior(rustix::process::DumpableBehavior::NotDumpable) {
        eprintln!("purrclaws: other programs of this user can read this one's memory, and the model key in it: {e}");
    }
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        None | Some("serve") => {}
        Some("--version" | "-V" | "version") => {
            println!("purrclaws {}", purrclaws::VERSION);
            return std::process::ExitCode::SUCCESS;
        }
        Some(other) => {
            eprintln!("purrclaws: unknown command {other}\n  purrclaws serve      start the server (the default)\n  purrclaws --version");
            return std::process::ExitCode::from(2);
        }
    }
    let runtime = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("purrclaws: could not start: {e}");
            return std::process::ExitCode::FAILURE;
        }
    };
    let mut settings = purrclaws::Settings::from_env();
    if settings.key_on_stdin() {
        // once, before anything is started that would share this input
        settings.glm_key = purrclaws::core::secret::Secret::from_reader(std::io::stdin());
    }
    let served = runtime.block_on(purrclaws::serve(settings));
    // a walk over a slow disk must not hold the end of the program
    runtime.shutdown_timeout(std::time::Duration::from_secs(1));
    match served {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("purrclaws: {e:#}");
            std::process::ExitCode::FAILURE
        }
    }
}
