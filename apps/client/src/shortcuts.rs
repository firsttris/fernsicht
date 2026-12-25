//! System shortcuts (Meta, Meta+W, Alt+Tab, Ctrl+Alt+Del) for the host.
//!
//! The desktop the client runs on takes such keys before any window sees
//! them. While the session window has the focus and is fullscreen or holds
//! the pointer, it asks the desktop to pass them on:
//!
//! - Wayland: `zwp_keyboard_shortcuts_inhibit_manager_v1`, on winit's own
//!   connection. KDE asks the user once whether to allow it.
//! - X11: a keyboard grab.
//! - Windows: a keyboard hook (`WH_KEYBOARD_LL`), as SDL does.
//!
//! The client's own chords (Ctrl+Alt+Shift+F, M, Q) still work: the keys
//! reach the window, and the window handles those before forwarding.

#[cfg_attr(windows, path = "shortcuts/windows.rs")]
#[cfg_attr(not(windows), path = "shortcuts/linux.rs")]
mod sys;

pub use sys::ShortcutLock;

/// Whether system shortcuts should go to the host: only while input goes
/// there and the window clearly owns the keyboard. In a plain window,
/// Alt+Tab stays with this desktop, or there would be no way out.
pub fn wanted(focused: bool, sends_input: bool, fullscreen: bool, captured: bool) -> bool {
    focused && sends_input && (fullscreen || captured)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_go_to_the_host_only_when_the_window_owns_the_keyboard() {
        // focused, sends input, fullscreen, captured
        assert!(wanted(true, true, true, false), "fullscreen");
        assert!(wanted(true, true, false, true), "pointer captured");
        assert!(
            !wanted(true, true, false, false),
            "a plain window keeps Alt+Tab"
        );
        assert!(!wanted(false, true, true, true), "not focused");
        assert!(!wanted(true, false, true, true), "view only");
    }
}
