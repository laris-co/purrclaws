//! herdr (the terminal manager): live panes with agents in them, over its socket (`herdr-sdk`), and the page's own
//! terminals. Skeleton: the shapes others use; the work is issue #11.
pub mod agents;
pub mod args;
pub mod ask_answer;
pub mod ask_menu;
pub mod machines;
pub mod map;
pub mod panes;
pub mod screen;
pub mod spaces;
pub mod team_control;
pub mod terminal_order;
mod terminal_said;
pub mod terminals;
pub mod wezterm;
