//! herdr (the terminal manager for coding agents) through its socket, instead of its command.
//!
//! herdr runs one server per session; each has a socket. [`Home`] knows where they are and which ones run; [`Herdr`] talks
//! to one of them: its agents, workspaces, tabs and panes, reading a pane, typing into it, and its events as a `Stream`.
//!
//! ```no_run
//! # async fn f() -> herdr_sdk::Result<()> {
//! use herdr_sdk::{Home, Read};
//!
//! let home = Home::from_env();
//! for s in home.sessions().await.iter().filter(|s| s.running) {
//!     let herdr = home.session(&s.name)?;
//!     for a in herdr.agents().await? {
//!         println!("{} {} {} {}", s.name, a.pane_id, a.status, a.title());
//!         println!("{}", herdr.read(&a.pane_id, Read::visible()).await?.text);
//!     }
//! }
//! # Ok(()) }
//! ```
//!
//! **The protocol** is lines of JSON: one request per connection, one answer, then herdr closes it; a subscription keeps
//! its connection and gets a line per event. This crate was written against protocol 22 (herdr 0.9.5). An older or newer
//! herdr is not refused: fields we do not know are ignored, fields that are missing take their default, and only a call
//! that herdr really cannot answer fails, with [`Error::Protocol`] naming both versions.

mod client;
mod error;
mod events;
pub mod fake;
mod home;
mod types;

pub use client::{Herdr, NewTab, NewWorkspace, Read, Source, Split, Toward};
pub use error::{Error, Result};
pub use events::{Event, Events, KINDS, Watch};
pub use home::{DEFAULT, Home, Session, valid_name};
pub use types::*;

/// The protocol number this crate was written against.
pub const PROTOCOL: u32 = 22;
