//! Which desktop runs and how (KWin or GNOME Shell, X11 or Wayland), and
//! whether a laptop's lid is closed: what decides which arrangement the
//! pointer is mapped by.

/// The desktop that runs, and how: which compositor's file to read and
/// which of Mutter's layout modes applies, and whether a laptop's lid is
/// closed (its panel is then left out, as Mutter does).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Session {
    /// `None`: not known; both files are tried, KWin's first.
    pub desktop: Option<Desktop>,
    /// GNOME on X11 lays out physically, on Wayland logically.
    pub x11: bool,
    pub lid_closed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Desktop {
    Kde,
    Gnome,
}

/// The session from the names of the running processes (`/proc/*/comm`):
/// KWin or GNOME Shell, and an Xorg server beside it.
pub fn session_of<'a>(processes: impl IntoIterator<Item = &'a str>, lid_closed: bool) -> Session {
    let (mut kde, mut gnome, mut x11) = (false, false, false);
    for name in processes {
        match name.trim() {
            "kwin_wayland" | "kwin_x11" => kde = true,
            "gnome-shell" => gnome = true,
            "Xorg" => x11 = true,
            _ => {}
        }
    }
    let desktop = match (kde, gnome) {
        (true, false) => Some(Desktop::Kde),
        (false, true) => Some(Desktop::Gnome),
        _ => None,
    };
    Session {
        desktop,
        x11,
        lid_closed,
    }
}

/// Whether one of the ACPI lid states (`/proc/acpi/button/lid/*/state`,
/// e.g. `state:      closed`) says closed.
pub fn lid_is_closed<'a>(states: impl IntoIterator<Item = &'a str>) -> bool {
    states
        .into_iter()
        .any(|s| s.split_whitespace().last() == Some("closed"))
}

/// A laptop's built-in panel (`meta_output_is_laptop_panel`,
/// src/backends/meta-output.c: eDP, LVDS, DSI).
pub(super) fn is_builtin(connector: &str) -> bool {
    ["eDP-", "LVDS-", "DSI-"]
        .iter()
        .any(|p| connector.starts_with(p))
}

/// The session on this machine (edge: reads `/proc`).
pub(super) fn this_session() -> Session {
    let read_all = |dir: &str, file: &str| -> Vec<String> {
        std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| std::fs::read_to_string(e.path().join(file)).ok())
            .collect()
    };
    let comms = read_all("/proc", "comm");
    let lids = read_all("/proc/acpi/button/lid", "state");
    session_of(
        comms.iter().map(String::as_str),
        lid_is_closed(lids.iter().map(String::as_str)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_running_desktop_and_lid_are_read() {
        let s = session_of(["systemd", "kwin_wayland\n", "Xwayland"], false);
        assert_eq!(s.desktop, Some(Desktop::Kde));
        let s = session_of(["gnome-shell", "Xorg"], true);
        assert_eq!(
            (s.desktop, s.x11, s.lid_closed),
            (Some(Desktop::Gnome), true, true)
        );
        assert_eq!(session_of(["sway"], false).desktop, None);
        assert!(lid_is_closed([
            "state:      open\n",
            "state:      closed\n"
        ]));
        assert!(!lid_is_closed(["state:      open\n"]));
        assert!(!lid_is_closed([]));
    }
}
