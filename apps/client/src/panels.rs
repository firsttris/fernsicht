//! The images over the picture: each made when what it shows changes, and
//! put in its place in the window.

use std::sync::Arc;

use fernsicht_client::Panels;
use fernsicht_core::Language;
use fernsicht_render::hud::{self, Button, Rect};
use fernsicht_render::{Panel, overlay};
use winit::dpi::PhysicalSize;

use crate::toolbar::Place;

/// Distance from the window's edges, in logical pixels.
const MARGIN: f32 = 14.0;

/// What is to be seen.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Content {
    /// The host's name, the buttons and the marked one, while it is open.
    pub toolbar: Option<(String, Vec<Button>, Option<usize>)>,
    pub latency: Option<overlay::Stats>,
    /// Lines of text at the bottom.
    pub notice: Option<Vec<String>>,
    pub window: PhysicalSize<u32>,
    pub scale: f32,
    pub language: Language,
}

/// The panels shown, and what they show.
#[derive(Default)]
pub struct Shown {
    content: Content,
    panels: Panels,
    /// Where the buttons are while the toolbar is open.
    pub toolbar: Option<Place>,
    /// Counts the images made: the renderer uploads a new one only.
    serial: u32,
}

fn over(a: &Panel, b: &Panel) -> bool {
    let right = |p: &Panel| p.x + p.image.width as i32;
    let bottom = |p: &Panel| p.y + p.image.height as i32;
    a.x < right(b) && b.x < right(a) && a.y < bottom(b) && b.y < bottom(a)
}

/// The toolbar as large as `scale` says, or as fits the window.
fn fitting_toolbar(
    (title, buttons, hot): &(String, Vec<Button>, Option<usize>),
    scale: f32,
    width: u32,
) -> hud::Toolbar {
    let bar = hud::toolbar(title, buttons, *hot, scale);
    if bar.image.width <= width {
        return bar;
    }
    let scale = scale * width as f32 / bar.image.width as f32;
    hud::toolbar(title, buttons, *hot, scale)
}

impl Shown {
    /// Shows `content`; the panels if that changed anything.
    pub fn update(&mut self, content: Content) -> Option<Panels> {
        if content == self.content {
            return None;
        }
        let old = std::mem::replace(&mut self.content, content);
        let new = &self.content;
        let (width, height) = (new.window.width as i32, new.window.height as i32);
        let margin = (MARGIN * new.scale).round() as i32;
        let rescaled = new.scale != old.scale;
        let mut serial = self.serial;
        let mut panel = |image, x, y| {
            serial = serial.wrapping_add(1);
            Panel {
                serial,
                image: Arc::new(image),
                x,
                y,
            }
        };

        if new.toolbar != old.toolbar || rescaled || new.window != old.window {
            let made = new
                .toolbar
                .as_ref()
                .map(|t| fitting_toolbar(t, new.scale, new.window.width));
            self.toolbar = made.as_ref().map(|bar| {
                let (w, h) = (bar.image.width as f32, bar.image.height as f32);
                let (x, y) = (((width as f32 - w) / 2.0).max(0.0).floor(), margin as f32);
                Place {
                    bar: Rect {
                        x,
                        y,
                        width: w,
                        height: h,
                    },
                    buttons: bar
                        .buttons
                        .iter()
                        .map(|b| Rect {
                            x: b.x + x,
                            y: b.y + y,
                            ..*b
                        })
                        .collect(),
                }
            });
            self.panels[0] = made
                .zip(self.toolbar.as_ref())
                .map(|(bar, p)| panel(bar.image, p.bar.x as i32, p.bar.y as i32));
        }
        if new.latency != old.latency || rescaled {
            self.panels[1] = new
                .latency
                .as_ref()
                .map(|s| panel(hud::table(&overlay::rows(s, new.language), new.scale), 0, 0));
        }
        if new.notice != old.notice || rescaled {
            self.panels[2] = new.notice.as_ref().map(|lines| {
                let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
                panel(hud::notice(&lines, new.scale), 0, 0)
            });
        }
        self.serial = serial;

        // Places follow the window without a new image.
        let [bar, latency, notice] = &mut self.panels;
        if let Some(p) = latency {
            (p.x, p.y) = (width - p.image.width as i32 - margin, margin);
            // Below the toolbar where that reaches so far.
            if let Some(bar) = bar.as_ref().filter(|bar| over(bar, p)) {
                p.y = bar.y + bar.image.height as i32 + margin;
            }
        }
        if let Some(p) = notice {
            p.x = (width - p.image.width as i32) / 2;
            p.y = height - p.image.height as i32 - 2 * margin;
        }
        Some(self.panels.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn content(width: u32) -> Content {
        let button = |label: &str| Button {
            label: label.into(),
            on: false,
            danger: false,
        };
        Content {
            toolbar: Some((
                "PC".into(),
                vec![button("Ton"), button("Vollbild"), button("Trennen")],
                None,
            )),
            latency: Some(overlay::Stats::default()),
            notice: Some(vec!["Hinweis".into()]),
            window: PhysicalSize::new(width, 720),
            scale: 1.0,
            language: Language::German,
        }
    }

    fn serials(p: &Panels) -> Vec<Option<u32>> {
        p.iter().map(|p| p.as_ref().map(|p| p.serial)).collect()
    }

    #[test]
    fn an_image_is_made_only_when_its_content_changes() {
        let mut s = Shown::default();
        let first = s.update(content(1280)).unwrap();
        assert_eq!(s.update(content(1280)), None, "nothing new");
        let slower = Content {
            latency: Some(overlay::Stats {
                fps: 30.0,
                ..Default::default()
            }),
            ..content(1280)
        };
        let second = s.update(slower).unwrap();
        let (a, b) = (serials(&first), serials(&second));
        assert_eq!((a[0], a[2]), (b[0], b[2]));
        assert_ne!(a[1], b[1]);
        // Closed again.
        assert_eq!(
            s.update(Content::default()).unwrap(),
            [const { None }; fernsicht_render::PANELS]
        );
        assert_eq!(s.toolbar, None);
    }

    #[test]
    fn panels_stay_in_the_window_and_apart() {
        for width in [320, 480, 800, 1280, 3840] {
            let mut s = Shown::default();
            let panels = s.update(content(width)).unwrap();
            for p in panels.iter().flatten() {
                assert!(p.x >= 0 && p.y >= 0, "{width}: {} {}", p.x, p.y);
                assert!(p.x + p.image.width as i32 <= width as i32 + 1, "{width}");
            }
            let (bar, latency) = (panels[0].as_ref().unwrap(), panels[1].as_ref().unwrap());
            assert!(!over(bar, latency), "{width}");
            // The buttons are where the picture shows them.
            let place = s.toolbar.as_ref().unwrap();
            assert_eq!(place.buttons.len(), 3);
            let b = place.buttons[2];
            let middle = (f64::from(b.x + b.width / 2.0), f64::from(b.y + 1.0));
            assert_eq!(place.button_at(middle), Some(2));
            assert!(place.contains(middle));
        }
    }
}
