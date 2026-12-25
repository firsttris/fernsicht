//! Pipeline primitives shared by host and client.
//!
//! Everything in here is used on the hot path, so nothing allocates after
//! construction.

pub mod clock;
pub mod colour;
#[cfg(not(windows))]
pub mod desktop;
pub mod language;
pub mod latency;
pub mod signal;
pub mod slot;
pub mod sysinfo;
pub mod thread;

pub use clock::now_us;
pub use language::Language;
pub use slot::Slot;
