//! The server's tests over real HTTP, as one program: each program of its own would link the whole server once more
//! (some twenty of them took longer to link than to run), and they would run one after the other.
//!
//! One part of it: `cargo test -p purrclaws --test all rooms::`. A file beside this folder is a program of its own as
//! always; that is for a test that needs the whole process for itself, like `turn_memory.rs` (it measures
//! its memory).

#[path = "../common/mod.rs"]
mod common;

mod acp;
mod brain;
mod charter;
mod debug;
mod docs;
mod engine_plugin;
mod fence;
mod herdr;
mod live;
mod mcp;
mod model;
mod orchestra;
mod passkeys;
mod people;
mod plugins;
mod rooms;
mod services;
mod sessions;
mod settings;
mod shell;
mod signin;
mod team;
mod team_hostile;
mod term;
mod turns;

/// A file in here that nobody names above would never run.
#[test]
fn every_file_in_this_folder_is_a_part() {
    let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/all");
    for f in std::fs::read_dir(here).unwrap() {
        let name = f.unwrap().file_name().into_string().unwrap();
        let part = name.trim_end_matches(".rs");
        assert!(part == "main" || include_str!("main.rs").contains(&format!("\nmod {part};\n")), "add `mod {part};` to tests/all/main.rs");
    }
}
