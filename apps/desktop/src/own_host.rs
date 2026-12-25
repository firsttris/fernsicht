//! The host on this computer, as the app talks to it: its status, pairing,
//! its devices, and setting it up. There is a host for Linux only; elsewhere
//! the types have no values and nothing can be asked.

#[cfg_attr(windows, path = "own_host/none.rs")]
#[cfg_attr(not(windows), path = "own_host/linux.rs")]
mod system;

pub use system::*;
