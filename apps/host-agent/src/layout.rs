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

use std::path::Path;

use fernsicht_input::uinput::AbsArea;

pub use edid::MonitorId;

const KWIN_CONFIG: &str = ".config/kwinoutputconfig.json";
const MUTTER_CONFIG: &str = ".config/monitors.xml";

/// A monitor plugged in to one of the GPUs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Monitor {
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
                connector: connector.to_owned(),
                on: read("enabled") == "enabled",
                id: std::fs::read(path.join("edid"))
                    .ok()
                    .and_then(|bytes| edid::parse(&bytes)),
            })
        })
        .collect();
    found.sort_by(|a, b| a.connector.cmp(&b.connector));
    found
}

/// The captured monitor's area among the `monitors` plugged in, from the
/// compositor's file under the desktop user's `home`; the whole desktop
/// when there is one monitor or the arrangement is unknown.
fn area_in(captured: &str, monitors: &[Monitor], home: Option<&Path>) -> Result<AbsArea, String> {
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
    match (read(KWIN_CONFIG), read(MUTTER_CONFIG)) {
        (Ok(json), Err(_)) => kwin::from_kwin(&json, captured, &active),
        (Err(_), Ok(xml)) => mutter::from_mutter(&xml, captured, monitors),
        (Ok(json), Ok(xml)) => kwin::from_kwin(&json, captured, &active).or_else(|kde| {
            mutter::from_mutter(&xml, captured, monitors).map_err(|gnome| format!("{kde}; {gnome}"))
        }),
        (Err(e), Err(_)) => Err(format!(
            "neither ~/{KWIN_CONFIG} nor ~/{MUTTER_CONFIG} ({e})"
        )),
    }
}

/// The captured monitor's area in the desktop, or the whole desktop when
/// the arrangement is unknown (logged).
pub fn input_area(captured: &str) -> AbsArea {
    let monitors = plugged_in(Path::new("/sys"));
    let home = fernsicht_core::desktop::desktop_user().map(|u| u.home);
    match area_in(captured, &monitors, home.as_deref()) {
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
            connector: connector.into(),
            on,
            id: None,
        }
    }

    #[test]
    fn a_single_monitor_needs_no_config() {
        let one = [monitor("DP-1", true), monitor("HDMI-A-1", false)];
        assert_eq!(area_in("DP-1", &one, None), Ok(AbsArea::default()));
        let two = [monitor("DP-1", true), monitor("HDMI-A-1", true)];
        assert!(area_in("DP-1", &two, None).is_err());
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
                    connector: "DP-2".into(),
                    on: true,
                    id: edid::parse(&edid::tests::EDID_LEN),
                },
                monitor("DP-3", false),
                monitor("HDMI-A-2", true),
            ]
        );
        assert!(found[0].id.is_some());
    }
}
