//! Where the captured monitor lies in the desktop, for mapping absolute
//! pointer input (compositors spread an absolute pointer over all
//! monitors together).
//!
//! KMS knows the monitors but not how the compositor arranges them. The
//! monitors plugged in come from sysfs, across all GPUs (a desktop may
//! drive monitors from its iGPU and a graphics card at once); the
//! arrangement from the compositor's own file in the home of the desktop's
//! user (see `fernsicht_core::desktop`): KDE Plasma's
//! `~/.config/kwinoutputconfig.json` ([`kwin`]) or GNOME's
//! `~/.config/monitors.xml` ([`mutter`]). Elsewhere, or if that fails, the
//! captured monitor is taken as the whole desktop (right for a single
//! monitor).

mod edid;
mod kwin;
mod mutter;
mod session;

use std::path::Path;

use fernsicht_input::uinput::AbsArea;

pub use edid::MonitorId;
pub use session::{Desktop, Session};
use session::{is_builtin, this_session};

const KWIN_CONFIG: &str = ".config/kwinoutputconfig.json";
const MUTTER_CONFIG: &str = ".config/monitors.xml";

/// A monitor plugged in to one of the GPUs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Monitor {
    /// Its card, e.g. `card1`.
    pub card: String,
    /// The kernel's connector name, e.g. `HDMI-A-1`.
    pub connector: String,
    /// Whether it shows a picture.
    pub on: bool,
    /// Who made it, from its EDID; `None` where that cannot be read.
    pub id: Option<MonitorId>,
}

/// A monitor's rectangle in desktop coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Rect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

/// `target` as a part of the desktop that `rects` span together.
fn area_of(rects: &[Rect], target: Rect) -> Result<AbsArea, String> {
    let min_x = rects.iter().map(|r| r.x).fold(f64::INFINITY, f64::min);
    let min_y = rects.iter().map(|r| r.y).fold(f64::INFINITY, f64::min);
    let max_x = rects
        .iter()
        .map(|r| r.x + r.w)
        .fold(f64::NEG_INFINITY, f64::max);
    let max_y = rects
        .iter()
        .map(|r| r.y + r.h)
        .fold(f64::NEG_INFINITY, f64::max);
    let (dw, dh) = (max_x - min_x, max_y - min_y);
    if dw <= 0.0 || dh <= 0.0 {
        return Err("empty desktop".into());
    }
    Ok(AbsArea {
        x: (target.x - min_x) / dw,
        y: (target.y - min_y) / dh,
        width: target.w / dw,
        height: target.h / dh,
    })
}

/// The monitors plugged in to any GPU under `sys` (`/sys`, or a stand-in
/// in tests), by connector name.
pub fn plugged_in(sys: &Path) -> Vec<Monitor> {
    let mut found: Vec<Monitor> = std::fs::read_dir(sys.join("class/drm"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let (card, connector) = name.split_once('-')?;
            card.strip_prefix("card")?.parse::<u32>().ok()?;
            let path = e.path();
            let read = |file: &str| {
                std::fs::read_to_string(path.join(file))
                    .map(|s| s.trim().to_owned())
                    .unwrap_or_default()
            };
            (read("status") == "connected").then_some(())?;
            Some(Monitor {
                card: card.to_owned(),
                connector: connector.to_owned(),
                on: read("enabled") == "enabled",
                id: std::fs::read(path.join("edid"))
                    .ok()
                    .and_then(|bytes| edid::parse(&bytes)),
            })
        })
        .collect();
    found.sort_by(|a, b| (&a.connector, &a.card).cmp(&(&b.connector, &b.card)));
    found
}

/// The captured monitor's area (its card, empty where unknown, and
/// connector) among the `monitors` plugged in, from the compositor's file
/// under the desktop user's `home`; the whole desktop when there is one
/// monitor or the arrangement is unknown.
fn area_in(
    (card, captured): (&str, &str),
    monitors: &[Monitor],
    home: Option<&Path>,
    session: Session,
) -> Result<AbsArea, String> {
    // A closed lid takes the panel out of the desktop (Mutter leaves it
    // out of the set it looks the arrangement up by; KWin turns it off).
    let monitors: Vec<Monitor> = monitors
        .iter()
        .filter(|m| !(session.lid_closed && is_builtin(&m.connector)))
        .cloned()
        .collect();
    let monitors = monitors.as_slice();
    let active: Vec<String> = monitors
        .iter()
        .filter(|m| m.on)
        .map(|m| m.connector.clone())
        .collect();
    if active.len() <= 1 {
        return Ok(AbsArea::default());
    }
    let home = home.ok_or("no home directory")?;
    let read = |file: &str| std::fs::read_to_string(home.join(file));
    let kde = |json: String| kwin::from_kwin(&json, captured, &active);
    let gnome = |xml: String| mutter::from_mutter(&xml, (card, captured), monitors, !session.x11);
    // The running desktop's file only: an old file of the other desktop
    // would map the pointer by a stale arrangement.
    let (kwin, mutter) = match session.desktop {
        Some(Desktop::Kde) => (read(KWIN_CONFIG), Err(io_none())),
        Some(Desktop::Gnome) => (Err(io_none()), read(MUTTER_CONFIG)),
        None => (read(KWIN_CONFIG), read(MUTTER_CONFIG)),
    };
    match (kwin, mutter) {
        (Ok(json), Err(_)) => kde(json),
        (Err(_), Ok(xml)) => gnome(xml),
        (Ok(json), Ok(xml)) => kde(json).or_else(|k| gnome(xml).map_err(|g| format!("{k}; {g}"))),
        (Err(e), Err(_)) => Err(format!(
            "neither ~/{KWIN_CONFIG} nor ~/{MUTTER_CONFIG} ({e})"
        )),
    }
}

fn io_none() -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::NotFound, "not this desktop's")
}

/// `monitors` with those KMS reports on (`ports`: card and connector) on,
/// besides those sysfs says are: some drivers do not keep sysfs `enabled`
/// up to date.
fn with_kms_state(mut monitors: Vec<Monitor>, ports: &[fernsicht_capture::Port]) -> Vec<Monitor> {
    for m in &mut monitors {
        m.on |= ports
            .iter()
            .any(|p| p.card == m.card && p.connector == m.connector);
    }
    monitors
}

/// The captured monitor's area in the desktop, or the whole desktop when
/// the arrangement is unknown (logged).
pub fn input_area(screen: &fernsicht_capture::ScreenInfo) -> AbsArea {
    let captured = screen.connector.as_str();
    let monitors = with_kms_state(plugged_in(Path::new("/sys")), &screen.ports);
    let home = fernsicht_core::desktop::desktop_user().map(|u| u.home);
    match area_in(
        (&screen.card, captured),
        &monitors,
        home.as_deref(),
        this_session(),
    ) {
        Ok(area) => {
            log::info!("pointer input mapped to {captured}: {area:?} of the desktop");
            area
        }
        Err(e) => {
            log::warn!(
                "monitor arrangement unknown ({e}); the pointer may land on another monitor"
            );
            AbsArea::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(connector: &str, on: bool) -> Monitor {
        Monitor {
            card: "card0".into(),
            connector: connector.into(),
            on,
            id: None,
        }
    }

    #[test]
    fn a_single_monitor_needs_no_config() {
        let one = [monitor("DP-1", true), monitor("HDMI-A-1", false)];
        let none = Session::default();
        assert_eq!(
            area_in(("", "DP-1"), &one, None, none),
            Ok(AbsArea::default())
        );
        let two = [monitor("DP-1", true), monitor("HDMI-A-1", true)];
        assert!(area_in(("", "DP-1"), &two, None, none).is_err());
    }

    #[test]
    fn the_desktop_spans_all_rectangles() {
        let left = Rect {
            x: 0.0,
            y: 0.0,
            w: 3840.0,
            h: 2160.0,
        };
        let below = Rect {
            x: 1920.0,
            y: 2160.0,
            w: 2560.0,
            h: 1440.0,
        };
        let a = area_of(&[left, below], below).unwrap();
        assert!((a.x - 1920.0 / 4480.0).abs() < 1e-9);
        assert!((a.y - 0.6).abs() < 1e-9);
        assert!((a.width - 2560.0 / 4480.0).abs() < 1e-9);
        assert!((a.height - 0.4).abs() < 1e-9);
        assert!(area_of(&[], left).is_err());
    }

    #[test]
    fn monitors_are_read_from_every_gpu() {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let sys = std::env::temp_dir().join(format!("fernsicht-layout-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&sys);
        let drm = sys.join("class/drm");
        for (node, status, enabled) in [
            ("card0-HDMI-A-2", "connected", "enabled"),
            ("card0-DP-4", "disconnected", "disabled"),
            ("card0-Writeback-1", "unknown", "disabled"),
            ("card1-DP-2", "connected", "enabled"),
            ("card1-DP-3", "connected", "disabled"),
        ] {
            std::fs::create_dir_all(drm.join(node)).unwrap();
            std::fs::write(drm.join(node).join("status"), format!("{status}\n")).unwrap();
            std::fs::write(drm.join(node).join("enabled"), format!("{enabled}\n")).unwrap();
        }
        std::fs::create_dir_all(drm.join("card0")).unwrap();
        std::fs::create_dir_all(drm.join("renderD128")).unwrap();
        std::fs::write(drm.join("card1-DP-2/edid"), edid::tests::EDID_LEN).unwrap();
        let found = plugged_in(&sys);
        std::fs::remove_dir_all(&sys).unwrap();
        assert_eq!(
            found,
            [
                Monitor {
                    card: "card1".into(),
                    connector: "DP-2".into(),
                    on: true,
                    id: edid::parse(&edid::tests::EDID_LEN),
                },
                Monitor {
                    card: "card1".into(),
                    ..monitor("DP-3", false)
                },
                monitor("HDMI-A-2", true),
            ]
        );
        assert!(found[0].id.is_some());
    }

    /// A docked laptop with its lid closed: the panel is out of the
    /// desktop, so two external monitors are the whole set.
    #[test]
    fn a_closed_lid_leaves_the_panel_out() {
        let home = std::env::temp_dir().join(format!("fernsicht-lid-{}", std::process::id()));
        std::fs::create_dir_all(home.join(".config")).unwrap();
        std::fs::write(
            home.join(MUTTER_CONFIG),
            r#"<monitors version="2"><configuration>
              <logicalmonitor><x>0</x><y>0</y><scale>1</scale>
                <monitor><monitorspec><connector>DP-1</connector><vendor>A</vendor><product>A</product><serial>1</serial></monitorspec>
                <mode><width>1920</width><height>1080</height><rate>60</rate></mode></monitor></logicalmonitor>
              <logicalmonitor><x>1920</x><y>0</y><scale>1</scale>
                <monitor><monitorspec><connector>DP-2</connector><vendor>B</vendor><product>B</product><serial>2</serial></monitorspec>
                <mode><width>1920</width><height>1080</height><rate>60</rate></mode></monitor></logicalmonitor>
            </configuration></monitors>"#,
        )
        .unwrap();
        let set = [
            monitor("DP-1", true),
            monitor("DP-2", true),
            monitor("eDP-1", true),
        ];
        let gnome = |lid_closed| Session {
            desktop: Some(Desktop::Gnome),
            x11: false,
            lid_closed,
        };
        let area = area_in(("card0", "DP-2"), &set, Some(&home), gnome(true));
        let open = area_in(("card0", "DP-2"), &set, Some(&home), gnome(false));
        // On KDE, GNOME's file is not read.
        let kde = Session {
            desktop: Some(Desktop::Kde),
            ..gnome(true)
        };
        let other = area_in(("card0", "DP-2"), &set, Some(&home), kde);
        std::fs::remove_dir_all(&home).unwrap();
        assert!((area.unwrap().x - 0.5).abs() < 1e-9);
        assert!(open.is_err(), "the open lid's panel is not in the file");
        assert!(other.is_err());
    }

    /// A monitor KMS reports on counts as on though sysfs says otherwise.
    #[test]
    fn kms_state_beats_a_stale_sysfs() {
        let ports = [fernsicht_capture::Port {
            card: "card0".into(),
            connector: "DP-1".into(),
        }];
        let set = with_kms_state(vec![monitor("DP-1", false), monitor("DP-2", false)], &ports);
        assert_eq!(set.iter().map(|m| m.on).collect::<Vec<_>>(), [true, false]);
    }
}
