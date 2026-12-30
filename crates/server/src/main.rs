//! `purrclaws`: starts the server. With any other word it is the command line (`purrclaws ask …`, `purrclaws help`).
//!
//! thClaws runs inside this program, and it runs shell commands in a sandbox by starting this very program again with
//! `__confine` as its first argument. That call must be answered before anything else happens, or every shell command
//! would start a second server.

fn main() -> std::process::ExitCode {
    thclaws_sdk::maybe_handle_confine_subcommand();
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        None | Some("serve") => {}
        Some("--version" | "-V" | "version") => {
            println!("purrclaws {}", purrclaws::VERSION);
            return std::process::ExitCode::SUCCESS;
        }
        Some(_) => {
            eprintln!("purrclaws: {}", purrclaws::command::run(std::env::args().skip(1).collect()));
            return std::process::ExitCode::FAILURE;
        }
    }
    let runtime = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("purrclaws: could not start: {e}");
            return std::process::ExitCode::FAILURE;
        }
    };
    let served = runtime.block_on(purrclaws::serve(purrclaws::Settings::from_env()));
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
