#![doc = include_str!("../README.md")]

mod client;
mod error;
mod events;
pub mod fake;
mod home;
mod types;

pub use client::{Herdr, NewTab, NewWorkspace, Read, Source, Split, Toward, without_nulls};
pub use error::{Error, Result};
pub use events::{Event, Events, KINDS, Watch};
pub use home::{DEFAULT, Home, Session, valid_name};
pub use types::*;

/// The protocol number this crate was written against.
pub const PROTOCOL: u32 = 22;
