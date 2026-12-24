//! The video window's size, whether it was maximized and whether it shows
//! the latency panel, kept from one
//! session to the next (`window.json` beside the paired hosts). Its place
//! is the window manager's; Wayland tells no window where it is.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// In logical pixels, so that it looks the same on a monitor with another
/// scale.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowState {
    pub width: f64,
    pub height: f64,
    pub maximized: bool,
    /// The latency panel shows over the picture.
    #[serde(default)]
    pub latency: bool,
}

impl Default for WindowState {
    fn default() -> Self {
        Self {
            width: 1280.0,
            height: 720.0,
            maximized: false,
            latency: false,
        }
    }
}

/// How the window looks at the moment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Normal,
    Maximized,
    Fullscreen,
}

/// No smaller: a window nobody finds again.
const MIN: (f64, f64) = (320.0, 180.0);
/// No larger: beyond any desktop, the file is broken.
const MAX: f64 = 16_384.0;

/// The state after the window took this size and shape. Maximized and
/// fullscreen sizes are the monitor's, not the user's: the size to come
/// back to stays. Fullscreen itself is not remembered, nor does it change
/// whether the window beneath it is maximized.
pub fn resized(state: WindowState, (width, height): (f64, f64), shape: Shape) -> WindowState {
    match shape {
        // A minimized window can report 0×0.
        Shape::Normal if width >= MIN.0 && height >= MIN.1 => WindowState {
            width,
            height,
            maximized: false,
            ..state
        },
        Shape::Maximized => WindowState {
            maximized: true,
            ..state
        },
        Shape::Normal | Shape::Fullscreen => state,
    }
}

pub fn file(state_dir: &Path) -> PathBuf {
    state_dir.join("window.json")
}

/// The state from `path`; the default when there is none yet or it makes
/// no sense: a window's size is not worth a failed start.
pub fn load(path: &Path) -> WindowState {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|json| serde_json::from_str::<WindowState>(&json).ok())
        .filter(|s| (MIN.0..=MAX).contains(&s.width) && (MIN.1..=MAX).contains(&s.height))
        .unwrap_or_default()
}

pub fn save(path: &Path, state: &WindowState) -> std::io::Result<()> {
    std::fs::write(path, serde_json::to_string_pretty(state)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NORMAL: WindowState = WindowState {
        width: 1600.0,
        height: 900.0,
        maximized: false,
        latency: false,
    };

    #[test]
    fn the_size_before_maximizing_and_fullscreen_stays() {
        let s = resized(WindowState::default(), (1600.0, 900.0), Shape::Normal);
        assert_eq!(s, NORMAL);
        let max = resized(s, (2560.0, 1400.0), Shape::Maximized);
        assert_eq!(
            max,
            WindowState {
                maximized: true,
                ..NORMAL
            }
        );
        // Fullscreen from a maximized window, closed there: maximized.
        assert_eq!(resized(max, (2560.0, 1440.0), Shape::Fullscreen), max);
        assert_eq!(resized(s, (2560.0, 1440.0), Shape::Fullscreen), s);
        // Back to a window.
        assert_eq!(resized(max, (1600.0, 900.0), Shape::Normal), NORMAL);
        // Minimized.
        assert_eq!(resized(s, (0.0, 0.0), Shape::Normal), s);
    }

    #[test]
    fn is_read_back_and_a_broken_file_is_the_default() {
        let dir = std::env::temp_dir().join(format!("fernsicht-window-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = file(&dir);
        assert_eq!(load(&path), WindowState::default(), "no file yet");
        let state = WindowState {
            maximized: true,
            latency: true,
            ..NORMAL
        };
        save(&path, &state).unwrap();
        assert_eq!(load(&path), state);
        for broken in [
            "",
            "{",
            r#"{"width":1,"height":1,"maximized":false}"#,
            r#"{"width":1e9,"height":900,"maximized":false}"#,
        ] {
            std::fs::write(&path, broken).unwrap();
            assert_eq!(load(&path), WindowState::default(), "{broken}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
