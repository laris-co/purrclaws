//! Plugins: folders with a plugin.json and a program, each run as a process of its own (they are written in TypeScript,
//! so this is one of the places where a program really has to be started).
pub mod manager;
pub mod manifest;
pub mod maw;
pub mod program;
