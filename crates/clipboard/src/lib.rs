//! The clipboard between client and host: text, and pictures, which go
//! across like files (`fernsicht_files::pictures`).
//!
//! - [`wayland`]: a Wayland desktop's clipboard through data control, the
//!   protocol for clipboard managers (no window, no focus needed).
//! - `windows`: Windows' clipboard.
//! - [`transfer`]: a text across the lossy link, in chunks with
//!   acknowledgements.

#[cfg(any(windows, test))]
mod dib;
pub mod transfer;
#[cfg(not(windows))]
pub mod wayland;
#[cfg(windows)]
pub mod windows;

pub use transfer::{CHUNK, Incoming, MAX_TEXT, Outgoing, Received, Reply, Sync};
#[cfg(not(windows))]
pub use wayland::Clipboard;
#[cfg(windows)]
pub use windows::Clipboard;

/// What a clipboard holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Content {
    Text(String),
    /// A picture as PNG.
    Picture(Vec<u8>),
}

impl From<&str> for Content {
    fn from(text: &str) -> Self {
        Content::Text(text.into())
    }
}

/// Whether what the clipboard holds when it is opened counts as a
/// change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Current {
    /// It comes as the first of [`Clipboard::changes`].
    Report,
    /// Only what is copied from now on (the host: the client's clipboard
    /// wins when a session starts).
    Skip,
}

/// Whose clipboard a session shares.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Place {
    /// None (`--no-clipboard`).
    Off,
    /// This machine's: the client's own session, the host's desktop user.
    #[default]
    Here,
    /// The compositor on this socket (tests).
    At(std::path::PathBuf),
}

/// The name of a desktop's compositor socket among the names in its
/// runtime directory: `wayland-0` if there, else the lowest `wayland-N`
/// (not the `.lock` files).
pub fn wayland_socket<'a>(names: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    names
        .into_iter()
        .filter_map(|n| Some((n.strip_prefix("wayland-")?.parse::<u32>().ok()?, n)))
        .min()
        .map(|(_, n)| n)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_desktops_socket_is_found_among_its_files() {
        use super::wayland_socket;
        let names = ["pulse", "wayland-1", "wayland-0.lock", "wayland-0", "bus"];
        assert_eq!(wayland_socket(names), Some("wayland-0"));
        assert_eq!(
            wayland_socket(["wayland-2", "wayland-1.lock"]),
            Some("wayland-2")
        );
        assert_eq!(wayland_socket(["pulse", "wayland-x"]), None);
    }
}
