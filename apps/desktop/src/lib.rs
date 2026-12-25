//! The desktop app's logic; `main.rs` wires it to Tauri.

pub mod backend;
pub mod links;
pub mod own_host;
#[cfg(not(windows))]
pub mod share;
