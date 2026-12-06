//! The monitors that are on, across all cards: the captured card's from
//! its KMS state, the other cards' from sysfs, so the host neither opens
//! them every few seconds nor ever becomes their DRM master (the first
//! process to open a card node with no master becomes it, e.g. during a VT
//! switch; `drm_master_open`, drivers/gpu/drm/drm_auth.c).

use std::collections::HashMap;
use std::path::Path;

use super::CrtcCandidate;
use crate::{Port, ScreenInfo};

/// A monitor that shows a picture: its card (`card1`), the kernel's
/// connector name and its mode size.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MonitorOn {
    pub card: String,
    pub connector: String,
    pub size: (u32, u32),
}

/// The monitors on `card`'s active CRTCs, in CRTC order.
pub fn on_card(
    card: &str,
    crtcs: &[CrtcCandidate],
    mode_size: &HashMap<u32, (u32, u32)>,
) -> Vec<MonitorOn> {
    crtcs
        .iter()
        .filter(|c| c.active)
        .flat_map(|c| {
            let size = mode_size.get(&c.id).copied().unwrap_or_default();
            c.connectors.iter().map(move |name| MonitorOn {
                card: card.to_owned(),
                connector: name.clone(),
                size,
            })
        })
        .collect()
}

/// The monitors on the cards under `sys` (`/sys`, or a stand-in in tests)
/// other than `except`, by sysfs: connected and enabled, the size of the
/// first mode listed (the kernel sorts the preferred mode first; a monitor
/// run at another mode shows its real size once switched to). Firmware
/// framebuffers (simpledrm) are left out: they are no GPU, and their
/// "Unknown-1" no monitor of their own.
pub fn on_other_cards(sys: &Path, except: &str) -> Vec<MonitorOn> {
    let drm = sys.join("class/drm");
    let mut found: Vec<MonitorOn> = std::fs::read_dir(&drm)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let (card, connector) = name.split_once('-')?;
            card.strip_prefix("card")?.parse::<u32>().ok()?;
            if card == except || is_firmware_framebuffer(&drm.join(card)) {
                return None;
            }
            let read =
                |file: &str| std::fs::read_to_string(e.path().join(file)).unwrap_or_default();
            (read("status").trim() == "connected" && read("enabled").trim() == "enabled")
                .then_some(())?;
            Some(MonitorOn {
                card: card.to_owned(),
                connector: connector.to_owned(),
                size: read("modes")
                    .lines()
                    .next()
                    .and_then(mode_size)
                    .unwrap_or_default(),
            })
        })
        .collect();
    found.sort_by(|a, b| (a.card.as_str(), &a.connector).cmp(&(b.card.as_str(), &b.connector)));
    found
}

/// `3840x2160` (sysfs `modes`, maybe with an `i` for interlaced).
fn mode_size(line: &str) -> Option<(u32, u32)> {
    let (w, h) = line.trim().split_once('x')?;
    let h: String = h.chars().take_while(char::is_ascii_digit).collect();
    Some((w.parse().ok()?, h.parse().ok()?))
}

/// Whether the card's device is a firmware framebuffer (simpledrm, efifb)
/// rather than a GPU.
fn is_firmware_framebuffer(card: &Path) -> bool {
    std::fs::read_link(card.join("device/driver")).is_ok_and(|d| {
        d.file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| matches!(n, "simple-framebuffer" | "simpledrm" | "efi-framebuffer"))
    })
}

/// `N` of `cardN`, for ordering cards by number.
fn card_number(card: &str) -> u32 {
    card.strip_prefix("card")
        .and_then(|n| n.parse().ok())
        .unwrap_or(u32::MAX)
}

/// The captured monitor (`card`, `connector`) and all `monitors` on, card
/// by card. Monitors are switched by name and kernel connector names count
/// per card (two cards both have a `DP-1`), so a name that more than one
/// card has is shown with its card, except on the captured card: the
/// monitors there keep their plain names, which the compositor's
/// arrangement and the client's current monitor go by.
pub fn screen_info(monitors: &[MonitorOn], card: &str, connector: &str) -> ScreenInfo {
    let mut sorted: Vec<&MonitorOn> = monitors.iter().collect();
    sorted.sort_by_key(|m| card_number(&m.card));
    let clashes = |m: &MonitorOn| {
        m.card != card
            && sorted
                .iter()
                .any(|o| o.card != m.card && o.connector == m.connector)
    };
    ScreenInfo {
        connector: connector.to_owned(),
        card: card.to_owned(),
        active: sorted
            .iter()
            .map(|m| {
                if clashes(m) {
                    format!("{} ({})", m.connector, m.card)
                } else {
                    m.connector.clone()
                }
            })
            .collect(),
        sizes: sorted.iter().map(|m| m.size).collect(),
        ports: sorted
            .iter()
            .map(|m| Port {
                card: m.card.clone(),
                connector: m.connector.clone(),
            })
            .collect(),
    }
}

/// The render node of the same GPU as card node `card` (by number, e.g.
/// 128 for `/dev/dri/renderD128`): the one in the device's `drm` directory
/// under `sys` (`/sys`, or a stand-in in tests).
pub fn render_node_of(sys: &Path, card: &Path) -> Option<u32> {
    let name = card.file_name()?.to_str()?;
    std::fs::read_dir(sys.join("class/drm").join(name).join("device/drm"))
        .ok()?
        .flatten()
        .find_map(|e| {
            e.file_name()
                .to_str()?
                .strip_prefix("renderD")?
                .parse()
                .ok()
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on(card: &str, connector: &str, size: (u32, u32)) -> MonitorOn {
        MonitorOn {
            card: card.into(),
            connector: connector.into(),
            size,
        }
    }

    #[test]
    fn the_monitors_of_active_crtcs_are_on() {
        let crtc = |id, active, connectors: &[&str]| CrtcCandidate {
            id,
            index: id,
            active,
            connectors: connectors.iter().map(|c| c.to_string()).collect(),
        };
        let crtcs = [crtc(40, true, &["DP-2"]), crtc(41, false, &["DP-3"])];
        let sizes = HashMap::from([(40, (2560, 1440))]);
        assert_eq!(
            on_card("card1", &crtcs, &sizes),
            [on("card1", "DP-2", (2560, 1440))]
        );
    }

    /// Two AMD cards both have a `DP-1`: the captured card's keeps its
    /// name, the other card's is shown with its card, and each name leads
    /// to its own card.
    #[test]
    fn a_name_two_cards_have_is_told_apart() {
        let monitors = [
            on("card1", "DP-1", (3840, 2160)),
            on("card1", "DP-2", (2560, 1440)),
            on("card0", "DP-1", (1920, 1080)),
            on("card0", "HDMI-A-2", (3840, 2160)),
        ];
        let s = screen_info(&monitors, "card1", "DP-1");
        assert_eq!(s.active, ["DP-1 (card0)", "HDMI-A-2", "DP-1", "DP-2"]);
        assert_eq!(
            s.sizes,
            [(1920, 1080), (3840, 2160), (3840, 2160), (2560, 1440)]
        );
        let current = s.active.iter().position(|n| *n == s.connector).unwrap();
        assert_eq!(
            s.ports[current],
            Port {
                card: "card1".into(),
                connector: "DP-1".into()
            }
        );
        assert_eq!(s.ports[0].card, "card0");
        assert_eq!(s.ports[0].connector, "DP-1");
        // Captured on card0, the labels change sides.
        let s = screen_info(&monitors, "card0", "HDMI-A-2");
        assert_eq!(s.active, ["DP-1", "HDMI-A-2", "DP-1 (card1)", "DP-2"]);
    }

    #[test]
    fn names_on_one_card_stay_plain() {
        let monitors = [
            on("card0", "HDMI-A-2", (3840, 2160)),
            on("card1", "DP-2", (0, 0)),
        ];
        let s = screen_info(&monitors, "card0", "HDMI-A-2");
        assert_eq!(s.active, ["HDMI-A-2", "DP-2"]);
        assert_eq!(s.card, "card0");
    }

    #[test]
    fn sysfs_modes_give_the_size() {
        assert_eq!(mode_size("3840x2160\n"), Some((3840, 2160)));
        assert_eq!(mode_size("1920x1080i"), Some((1920, 1080)));
        assert_eq!(mode_size(""), None);
    }

    #[test]
    fn other_cards_come_from_sysfs() {
        let sys = std::env::temp_dir().join(format!("fernsicht-sysmon-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&sys);
        let drm = sys.join("class/drm");
        let connector = |name: &str, status: &str, enabled: &str, modes: &str| {
            let d = drm.join(name);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("status"), status).unwrap();
            std::fs::write(d.join("enabled"), enabled).unwrap();
            std::fs::write(d.join("modes"), modes).unwrap();
        };
        connector(
            "card0-DP-1",
            "connected\n",
            "enabled\n",
            "3840x2160\n1920x1080\n",
        );
        connector("card0-DP-2", "connected\n", "disabled\n", "1920x1080\n");
        connector("card0-HDMI-A-1", "disconnected\n", "disabled\n", "");
        connector("card1-DP-1", "connected\n", "enabled\n", "2560x1440\n");
        // A firmware framebuffer's card.
        connector("card2-Unknown-1", "connected\n", "enabled\n", "1024x768\n");
        let fb = sys.join("bus/platform/drivers/simple-framebuffer");
        std::fs::create_dir_all(&fb).unwrap();
        std::fs::create_dir_all(drm.join("card2/device")).unwrap();
        std::os::unix::fs::symlink(&fb, drm.join("card2/device/driver")).unwrap();
        assert_eq!(
            on_other_cards(&sys, "card1"),
            [on("card0", "DP-1", (3840, 2160))]
        );
        assert_eq!(
            on_other_cards(&sys, "card0"),
            [on("card1", "DP-1", (2560, 1440))]
        );
        std::fs::remove_dir_all(&sys).unwrap();
    }
}
