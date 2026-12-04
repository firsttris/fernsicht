//! GNOME's arrangement: Mutter keeps it in `~/.config/monitors.xml`, one
//! `<configuration>` per set of monitors it has seen, each monitor named by
//! connector, vendor, product and serial (the format:
//! src/backends/meta-monitor-config-store.c).

use fernsicht_input::uinput::AbsArea;
use serde::Deserialize;

use super::{Monitor, Rect, area_of};

#[derive(Deserialize)]
struct Monitors {
    #[serde(rename = "configuration", default)]
    configurations: Vec<Configuration>,
}

#[derive(Deserialize)]
struct Configuration {
    #[serde(default)]
    layoutmode: Option<String>,
    #[serde(rename = "logicalmonitor", default)]
    logical: Vec<LogicalMonitor>,
    #[serde(default)]
    disabled: Option<Disabled>,
}

#[derive(Deserialize)]
struct LogicalMonitor {
    x: i32,
    y: i32,
    #[serde(default = "one")]
    scale: f64,
    #[serde(rename = "monitor", default)]
    monitors: Vec<MonitorConfig>,
    #[serde(default)]
    transform: Option<Transform>,
}

fn one() -> f64 {
    1.0
}

#[derive(Deserialize)]
struct MonitorConfig {
    monitorspec: Spec,
    mode: Mode,
}

#[derive(Deserialize)]
struct Spec {
    connector: String,
    vendor: String,
    product: String,
    serial: String,
}

#[derive(Deserialize)]
struct Mode {
    width: u32,
    height: u32,
}

#[derive(Deserialize)]
struct Transform {
    rotation: String,
}

#[derive(Deserialize)]
struct Disabled {
    #[serde(rename = "monitorspec", default)]
    specs: Vec<Spec>,
}

/// Mutter's name for a kernel connector: the kernel's `HDMI-A-1` is
/// `HDMI-1` there (`meta_connector_type_get_name`,
/// src/backends/meta-connector.c); the other names monitors use are the
/// same.
fn mutter_name(kernel: &str) -> String {
    match kernel.strip_prefix("HDMI-A-") {
        Some(n) => format!("HDMI-{n}"),
        None => kernel.to_owned(),
    }
}

/// Whether `spec` names `monitor`: its connector, and its maker, model and
/// serial where the EDID could be read.
fn names(spec: &Spec, monitor: &Monitor) -> bool {
    spec.connector == mutter_name(&monitor.connector)
        && monitor.id.as_ref().is_none_or(|id| {
            id.vendor == spec.vendor && id.product == spec.product && id.serial == spec.serial
        })
}

/// Whether `config` is the one for exactly the `monitors` plugged in (on or
/// off), as Mutter picks it.
fn fits(config: &Configuration, monitors: &[Monitor]) -> bool {
    let specs: Vec<&Spec> = config
        .logical
        .iter()
        .flat_map(|l| l.monitors.iter().map(|m| &m.monitorspec))
        .chain(config.disabled.iter().flat_map(|d| d.specs.iter()))
        .collect();
    specs.len() == monitors.len() && monitors.iter().all(|m| specs.iter().any(|s| names(s, m)))
}

/// Mutter keeps a set of monitors in either layout mode; the logical one
/// (sizes divided by the scale) is GNOME's on Wayland with fractional
/// scaling, Ubuntu's default.
fn is_logical(config: &Configuration) -> bool {
    config.layoutmode.as_deref() != Some("physical")
}

/// A logical monitor's rectangle: the mode of its first monitor, turned
/// for a rotation and, in logical layout mode, divided by its scale
/// (`get_monitor_size_with_rotation`, `derive_logical_monitor_layouts`).
fn rect(l: &LogicalMonitor, logical: bool) -> Option<Rect> {
    let mode = &l.monitors.first()?.mode;
    let rotated = l
        .transform
        .as_ref()
        .is_some_and(|t| matches!(t.rotation.as_str(), "left" | "right"));
    let (w, h) = if rotated {
        (mode.height, mode.width)
    } else {
        (mode.width, mode.height)
    };
    let scale = if logical && l.scale > 0.0 {
        l.scale
    } else {
        1.0
    };
    Some(Rect {
        x: f64::from(l.x),
        y: f64::from(l.y),
        w: (f64::from(w) / scale).round(),
        h: (f64::from(h) / scale).round(),
    })
}

/// The captured monitor's area (`captured`, the kernel's connector name),
/// from Mutter's `monitors.xml` and the `monitors` plugged in.
pub fn from_mutter(xml: &str, captured: &str, monitors: &[Monitor]) -> Result<AbsArea, String> {
    let file: Monitors =
        quick_xml::de::from_str(xml).map_err(|e| format!("not Mutter's monitors.xml: {e}"))?;
    let mut fitting: Vec<&Configuration> = file
        .configurations
        .iter()
        .filter(|c| fits(c, monitors))
        .collect();
    fitting.sort_by_key(|c| !is_logical(c));
    let config = fitting.first().ok_or_else(|| {
        let plugged: Vec<&str> = monitors.iter().map(|m| m.connector.as_str()).collect();
        format!("no saved arrangement in monitors.xml for {plugged:?}")
    })?;
    let logical = is_logical(config);
    let wanted = mutter_name(captured);
    let placed: Vec<(bool, Rect)> = config
        .logical
        .iter()
        .filter_map(|l| {
            let shows = l.monitors.iter().any(|m| m.monitorspec.connector == wanted);
            Some((shows, rect(l, logical)?))
        })
        .collect();
    let target = placed
        .iter()
        .find(|(shows, _)| *shows)
        .map(|(_, r)| *r)
        .ok_or_else(|| format!("{captured} is not on in the arrangement"))?;
    let rects: Vec<Rect> = placed.iter().map(|(_, r)| *r).collect();
    area_of(&rects, target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::MonitorId;

    /// The shape of a real file: three 4K monitors side by side now (DP-2,
    /// DP-3, HDMI-2), and remembered arrangements with the same connector
    /// names for other monitors, in both layout modes.
    const THREE: &str = r#"<monitors version="2">
      <configuration>
        <layoutmode>physical</layoutmode>
        <logicalmonitor>
          <x>0</x><y>0</y><scale>1</scale><primary>yes</primary>
          <monitor>
            <monitorspec><connector>DP-2</connector><vendor>LEN</vendor><product>LEN P32p-20</product><serial>AAA</serial></monitorspec>
            <mode><width>3840</width><height>2160</height><rate>59.997</rate></mode>
          </monitor>
        </logicalmonitor>
        <logicalmonitor>
          <x>2552</x><y>2160</y><scale>1</scale>
          <monitor>
            <monitorspec><connector>DP-6</connector><vendor>DEL</vendor><product>DELL U2715H</product><serial>BBB</serial></monitorspec>
            <mode><width>2560</width><height>1440</height><rate>59.951</rate></mode>
          </monitor>
        </logicalmonitor>
        <disabled>
          <monitorspec><connector>HDMI-1</connector><vendor>IVM</vendor><product>PL3288UH</product><serial>CCC</serial></monitorspec>
        </disabled>
      </configuration>
      <configuration>
        <layoutmode>logical</layoutmode>
        <logicalmonitor>
          <x>0</x><y>0</y><scale>1.25</scale><primary>yes</primary>
          <monitor>
            <monitorspec><connector>DP-2</connector><vendor>LEN</vendor><product>LEN P32p-20</product><serial>AAA</serial></monitorspec>
            <mode><width>3840</width><height>2160</height><rate>59.997</rate></mode>
          </monitor>
        </logicalmonitor>
        <logicalmonitor>
          <x>3072</x><y>0</y><scale>1.25</scale>
          <monitor>
            <monitorspec><connector>HDMI-2</connector><vendor>IVM</vendor><product>PL3288UH</product><serial>DDD</serial></monitorspec>
            <mode><width>3840</width><height>2160</height><rate>60.000</rate></mode>
          </monitor>
        </logicalmonitor>
        <logicalmonitor>
          <x>1844</x><y>1728</y><scale>1</scale>
          <monitor>
            <monitorspec><connector>DP-3</connector><vendor>DEL</vendor><product>DELL U2715H</product><serial>BBB</serial></monitorspec>
            <mode><width>2560</width><height>1440</height><rate>59.951</rate></mode>
          </monitor>
        </logicalmonitor>
      </configuration>
      <configuration>
        <layoutmode>logical</layoutmode>
        <logicalmonitor>
          <x>3840</x><y>0</y><scale>1</scale><primary>yes</primary>
          <monitor>
            <monitorspec><connector>DP-3</connector><vendor>LEN</vendor><product>LEN P32p-20</product><serial>AAA</serial></monitorspec>
            <mode><width>3840</width><height>2160</height><rate>59.997</rate></mode>
          </monitor>
        </logicalmonitor>
        <logicalmonitor>
          <x>0</x><y>0</y><scale>1</scale>
          <monitor>
            <monitorspec><connector>DP-2</connector><vendor>IVM</vendor><product>PL3288UH</product><serial>EEE</serial></monitorspec>
            <mode><width>3840</width><height>2160</height><rate>60.000</rate></mode>
          </monitor>
        </logicalmonitor>
        <logicalmonitor>
          <x>7680</x><y>0</y><scale>1</scale>
          <monitor>
            <monitorspec><connector>HDMI-2</connector><vendor>IVM</vendor><product>PL3288UH</product><serial>DDD</serial></monitorspec>
            <mode><width>3840</width><height>2160</height><rate>60.000</rate></mode>
          </monitor>
        </logicalmonitor>
      </configuration>
    </monitors>"#;

    fn monitor(connector: &str, id: Option<(&str, &str, &str)>) -> Monitor {
        Monitor {
            connector: connector.into(),
            on: true,
            id: id.map(|(vendor, product, serial)| MonitorId {
                vendor: vendor.into(),
                product: product.into(),
                serial: serial.into(),
            }),
        }
    }

    fn now() -> [Monitor; 3] {
        [
            monitor("DP-2", Some(("IVM", "PL3288UH", "EEE"))),
            monitor("DP-3", Some(("LEN", "LEN P32p-20", "AAA"))),
            monitor("HDMI-A-2", Some(("IVM", "PL3288UH", "DDD"))),
        ]
    }

    #[test]
    fn three_monitors_side_by_side() {
        let right = from_mutter(THREE, "HDMI-A-2", &now()).unwrap();
        assert!((right.x - 2.0 / 3.0).abs() < 1e-9);
        assert!((right.width - 1.0 / 3.0).abs() < 1e-9);
        assert_eq!((right.y, right.height), (0.0, 1.0));
        let left = from_mutter(THREE, "DP-2", &now()).unwrap();
        assert_eq!(left.x, 0.0);
        let middle = from_mutter(THREE, "DP-3", &now()).unwrap();
        assert!((middle.x - 1.0 / 3.0).abs() < 1e-9);
    }

    #[test]
    fn the_same_connectors_with_other_monitors_are_another_arrangement() {
        let other = [
            monitor("DP-2", Some(("LEN", "LEN P32p-20", "AAA"))),
            monitor("DP-3", Some(("DEL", "DELL U2715H", "BBB"))),
            monitor("HDMI-A-2", Some(("IVM", "PL3288UH", "DDD"))),
        ];
        let a = from_mutter(THREE, "HDMI-A-2", &other).unwrap();
        assert!((a.x - 0.5).abs() < 1e-9);
        assert!((a.width - 0.5).abs() < 1e-9);
        assert!((a.height - 1728.0 / (1728.0 + 1440.0)).abs() < 1e-9);
    }

    #[test]
    fn without_an_edid_the_connector_names_decide() {
        let unread = [
            monitor("DP-2", None),
            monitor("DP-3", None),
            monitor("HDMI-A-2", None),
        ];
        assert!(from_mutter(THREE, "HDMI-A-2", &unread).is_ok());
    }

    #[test]
    fn a_disabled_monitor_belongs_to_the_set_but_is_not_on() {
        let set = [
            monitor("DP-2", Some(("LEN", "LEN P32p-20", "AAA"))),
            monitor("DP-6", Some(("DEL", "DELL U2715H", "BBB"))),
            monitor("HDMI-A-1", Some(("IVM", "PL3288UH", "CCC"))),
        ];
        let below = from_mutter(THREE, "DP-6", &set).unwrap();
        assert!((below.y - 0.6).abs() < 1e-9);
        assert!(from_mutter(THREE, "HDMI-A-1", &set).is_err());
    }

    #[test]
    fn rotation_turns_the_monitor() {
        let xml = r#"<monitors version="2"><configuration>
          <logicalmonitor><x>0</x><y>0</y><scale>2</scale>
            <monitor><monitorspec><connector>eDP-1</connector><vendor>A</vendor><product>B</product><serial>C</serial></monitorspec>
            <mode><width>2880</width><height>1800</height><rate>60</rate></mode></monitor></logicalmonitor>
          <logicalmonitor><x>1440</x><y>0</y><scale>1</scale>
            <monitor><monitorspec><connector>DP-1</connector><vendor>D</vendor><product>E</product><serial>F</serial></monitorspec>
            <mode><width>1920</width><height>1080</height><rate>60</rate></mode></monitor>
            <transform><rotation>right</rotation><flipped>no</flipped></transform></logicalmonitor>
        </configuration></monitors>"#;
        let set = [monitor("DP-1", None), monitor("eDP-1", None)];
        let laptop = from_mutter(xml, "eDP-1", &set).unwrap();
        assert!((laptop.width - 1440.0 / 2520.0).abs() < 1e-9);
        assert!((laptop.height - 900.0 / 1920.0).abs() < 1e-9);
        let portrait = from_mutter(xml, "DP-1", &set).unwrap();
        assert!((portrait.height - 1.0).abs() < 1e-9);
    }

    #[test]
    fn unknown_situations_are_errors() {
        assert!(from_mutter("", "DP-2", &now()).is_err());
        assert!(from_mutter("<monitors/>", "DP-2", &now()).is_err());
        assert!(from_mutter(THREE, "DP-2", &now()[..2]).is_err());
        assert!(from_mutter(THREE, "DP-9", &now()).is_err());
    }

    #[test]
    fn hdmi_is_named_without_its_type_letter() {
        assert_eq!(mutter_name("HDMI-A-2"), "HDMI-2");
        assert_eq!(mutter_name("HDMI-B-1"), "HDMI-B-1");
        assert_eq!(mutter_name("DP-3"), "DP-3");
        assert_eq!(mutter_name("eDP-1"), "eDP-1");
    }
}
