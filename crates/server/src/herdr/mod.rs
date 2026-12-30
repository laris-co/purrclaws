//! herdr (the terminal manager): live panes with agents in them, over its socket (`herdr-sdk`), and the page's own
//! terminals.
pub mod agents;
pub mod args;
pub mod ask_answer;
pub mod ask_menu;
pub mod identity;
pub mod machines;
pub mod map;
pub mod panes;
pub mod procs;
pub mod rooms;
pub mod screen;
pub mod spaces;
pub mod team_control;
pub mod terminal_order;
pub mod terminals;
pub mod wezterm;

/// What the pages about herdr keep in memory (`App::herdr`).
#[derive(Default)]
pub struct State {
    /// the last answers of the slow reads (`map`)
    kept: map::Kept,
    machines: machines::Kept,
    /// slept.json is read, changed and written: one at a time
    slept: std::sync::Mutex<()>,
    /// what is under way in each member's folder
    hands: team_control::Hands,
    /// the last look at every process, for the pages that show them
    recent: procs::Recent,
}
