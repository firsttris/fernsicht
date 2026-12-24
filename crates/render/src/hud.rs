//! What the window shows over the picture: a toolbar, the latency panel
//! and notices. Pure drawing on the CPU: text and sizes in, an image
//! (BGRA, premultiplied) out, made only when the content changes. The
//! colours are the app's (`web/ui/src/theme.css`), the font is its Geist
//! (`assets/make-font.py`).

use std::sync::LazyLock;

use ab_glyph::{Font, FontRef, Glyph, PxScale, ScaleFont};
use fernsicht_capture::CursorImage;

static FONT: LazyLock<FontRef<'static>> = LazyLock::new(|| {
    FontRef::try_from_slice(include_bytes!("../assets/geist.ttf")).expect("our own font")
});

/// Straight RGBA, 0–1.
type Colour = [f32; 4];

const fn rgb(hex: u32) -> Colour {
    [
        (hex >> 16) as f32 / 255.0,
        (hex >> 8 & 0xFF) as f32 / 255.0,
        (hex & 0xFF) as f32 / 255.0,
        1.0,
    ]
}

const PANEL: Colour = [9.0 / 255.0, 9.0 / 255.0, 11.0 / 255.0, 0.88];
const BORDER: Colour = rgb(0x3F_3F46);
const TEXT: Colour = rgb(0xFA_FAFA);
const MUTED: Colour = rgb(0xA1_A1AA);
const ACTIVE: Colour = rgb(0x3F_3F46);
const DANGER: Colour = rgb(0x7F_1D1D);
const HOT: Colour = rgb(0x60_A5FA);

/// Sizes in logical pixels.
const FONT_PX: f32 = 13.0;
const PADDING: f32 = 12.0;
const ROW: f32 = 20.0;
const BUTTON_HEIGHT: f32 = 30.0;
const GAP: f32 = 4.0;
const TABLE_WIDTH: f32 = 232.0;

/// A rectangle in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        (self.x..self.x + self.width).contains(&x) && (self.y..self.y + self.height).contains(&y)
    }

    fn inset(self, by: f32) -> Self {
        Self {
            x: self.x + by,
            y: self.y + by,
            width: self.width - 2.0 * by,
            height: self.height - 2.0 * by,
        }
    }
}

/// A button of the toolbar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Button {
    pub label: String,
    /// Switched on.
    pub on: bool,
    /// Ends something.
    pub danger: bool,
}

/// The toolbar's image and where its buttons are in it.
#[derive(Clone, Debug, PartialEq)]
pub struct Toolbar {
    pub image: CursorImage,
    pub buttons: Vec<Rect>,
}

fn font_scale(px: f32) -> PxScale {
    // Font sizes count the em, ab_glyph's scale the line height.
    let em = FONT.units_per_em().unwrap_or(1000.0);
    PxScale::from(px * FONT.height_unscaled() / em)
}

/// The glyphs of `text` from `x` on, and where they end.
fn layout(text: &str, px: f32, x: f32, baseline: f32) -> (Vec<Glyph>, f32) {
    let scale = font_scale(px);
    let font = FONT.as_scaled(scale);
    let mut at = x;
    let glyphs = text
        .chars()
        .map(|c| {
            let id = font.glyph_id(c);
            let glyph = id.with_scale_and_position(scale, ab_glyph::point(at, baseline));
            at += font.h_advance(id);
            glyph
        })
        .collect();
    (glyphs, at)
}

fn text_width(text: &str, px: f32) -> f32 {
    layout(text, px, 0.0, 0.0).1
}

/// Blends `colour` at `coverage` over the pixel at (x, y).
fn blend(image: &mut CursorImage, x: i32, y: i32, colour: Colour, coverage: f32) {
    let inside = (0..image.width as i32).contains(&x) && (0..image.height as i32).contains(&y);
    let alpha = colour[3] * coverage.clamp(0.0, 1.0);
    if !inside || alpha <= 0.0 {
        return;
    }
    let i = (y as usize * image.width as usize + x as usize) * 4;
    let [r, g, b, _] = colour;
    for (p, c) in image.pixels[i..i + 4].iter_mut().zip([b, g, r, 1.0]) {
        *p = (c * alpha * 255.0 + f32::from(*p) * (1.0 - alpha)).round() as u8;
    }
}

/// A filled rectangle with round corners and smooth edges.
fn fill(image: &mut CursorImage, r: Rect, radius: f32, colour: Colour) {
    let (cx, cy) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
    let (hx, hy) = (r.width / 2.0 - radius, r.height / 2.0 - radius);
    for y in r.y.floor() as i32..(r.y + r.height).ceil() as i32 {
        for x in r.x.floor() as i32..(r.x + r.width).ceil() as i32 {
            // How far the pixel's middle is outside the round rectangle.
            let dx = ((x as f32 + 0.5 - cx).abs() - hx).max(0.0);
            let dy = ((y as f32 + 0.5 - cy).abs() - hy).max(0.0);
            blend(image, x, y, colour, 0.5 - (dx.hypot(dy) - radius));
        }
    }
}

/// `text` from `x` on, its middle at height `y`.
fn write(image: &mut CursorImage, text: &str, x: f32, y: f32, px: f32, colour: Colour) {
    let font = FONT.as_scaled(font_scale(px));
    let baseline = (y + (font.ascent() + font.descent()) / 2.0).round();
    for glyph in layout(text, px, x.round(), baseline).0 {
        if let Some(outline) = FONT.outline_glyph(glyph) {
            let at = outline.px_bounds().min;
            outline.draw(|gx, gy, coverage| {
                let (x, y) = (at.x as i32 + gx as i32, at.y as i32 + gy as i32);
                blend(image, x, y, colour, coverage);
            });
        }
    }
}

/// An empty panel of this size with its border.
fn panel(width: f32, height: f32, scale: f32) -> CursorImage {
    let (w, h) = (width.ceil().max(1.0), height.ceil().max(1.0));
    let mut image = CursorImage {
        width: w as u32,
        height: h as u32,
        pixels: vec![0; w as usize * h as usize * 4],
    };
    let r = Rect {
        x: 0.0,
        y: 0.0,
        width: w,
        height: h,
    };
    let radius = 10.0 * scale;
    fill(&mut image, r, radius, BORDER);
    // Inside the border the panel is see-through: cleared first.
    let line = scale.round().max(1.0);
    let inner = r.inset(line);
    let mut hole = image.clone();
    hole.pixels.fill(0);
    fill(&mut hole, inner, radius - line, [1.0; 4]);
    for (p, h) in image
        .pixels
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(hole.pixels.as_chunks::<4>().0)
    {
        let keep = 1.0 - f32::from(h[3]) / 255.0;
        *p = p.map(|v| (f32::from(v) * keep).round() as u8);
    }
    fill(&mut image, inner, radius - line, PANEL);
    image
}

/// The toolbar: `title`, then the buttons, the one under the pointer (or
/// chosen with the keys) outlined.
pub fn toolbar(title: &str, buttons: &[Button], hot: Option<usize>, scale: f32) -> Toolbar {
    let px = FONT_PX * scale;
    let (pad, gap) = (PADDING * scale, GAP * scale);
    let height = BUTTON_HEIGHT * scale;
    let margin = 6.0 * scale;
    let mut x = pad + text_width(title, px) + pad;
    let rects: Vec<Rect> = buttons
        .iter()
        .map(|b| {
            let r = Rect {
                x,
                y: margin,
                width: text_width(&b.label, px) + 2.0 * pad,
                height,
            };
            x += r.width + gap;
            r
        })
        .collect();
    let mut image = panel(x - gap + margin, height + 2.0 * margin, scale);
    let middle = margin + height / 2.0;
    write(&mut image, title, pad, middle, px, TEXT);
    for (i, (b, r)) in buttons.iter().zip(&rects).enumerate() {
        let radius = 6.0 * scale;
        let back = match (b.danger, b.on) {
            (true, _) => Some(DANGER),
            (false, true) => Some(ACTIVE),
            (false, false) => None,
        };
        if hot == Some(i) {
            fill(&mut image, *r, radius, HOT);
            let line = (1.5 * scale).round().max(1.0);
            let back = back.unwrap_or([PANEL[0], PANEL[1], PANEL[2], 1.0]);
            fill(&mut image, r.inset(line), radius - line, back);
        } else if let Some(back) = back {
            fill(&mut image, *r, radius, back);
        }
        let colour = if b.on || b.danger || hot == Some(i) {
            TEXT
        } else {
            MUTED
        };
        write(&mut image, &b.label, r.x + pad, middle, px, colour);
    }
    Toolbar {
        image,
        buttons: rects,
    }
}

/// Names on the left, values on the right. Always the same width: its
/// numbers change once a second, its texture stays.
pub fn table(rows: &[(&str, String)], scale: f32) -> CursorImage {
    let px = FONT_PX * scale;
    let (pad, row) = (PADDING * scale, ROW * scale);
    let widest = rows
        .iter()
        .map(|(name, value)| text_width(name, px) + text_width(value, px) + 3.0 * pad)
        .fold(TABLE_WIDTH * scale, f32::max);
    let mut image = panel(widest, rows.len() as f32 * row + 2.0 * pad, scale);
    let right = image.width as f32 - pad;
    for (i, (name, value)) in rows.iter().enumerate() {
        let y = pad + (i as f32 + 0.5) * row;
        write(&mut image, name, pad, y, px, MUTED);
        let x = right - text_width(value, px);
        write(&mut image, value, x, y, px, TEXT);
    }
    image
}

/// A notice of one or more lines.
pub fn notice(lines: &[&str], scale: f32) -> CursorImage {
    let px = FONT_PX * scale;
    let (pad, row) = (PADDING * scale, ROW * scale);
    let widest = lines
        .iter()
        .map(|l| text_width(l, px))
        .fold(0.0f32, f32::max);
    let mut image = panel(
        widest + 2.0 * pad,
        lines.len() as f32 * row + 1.5 * pad,
        scale,
    );
    for (i, line) in lines.iter().enumerate() {
        let y = 0.75 * pad + (i as f32 + 0.5) * row;
        let colour = if i == 0 { TEXT } else { MUTED };
        write(&mut image, line, pad, y, px, colour);
    }
    image
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixel(i: &CursorImage, x: u32, y: u32) -> [u8; 4] {
        let at = ((y * i.width + x) * 4) as usize;
        i.pixels[at..at + 4].try_into().unwrap()
    }

    fn button(label: &str, on: bool, danger: bool) -> Button {
        Button {
            label: label.into(),
            on,
            danger,
        }
    }

    #[test]
    fn the_font_has_every_letter_the_panels_use() {
        for c in "AZaz09ÄÖÜäöüß·,.%:–…„“×/()+".chars() {
            assert_ne!(FONT.glyph_id(c).0, 0, "no glyph for {c:?}");
        }
        // A number that changes must not move what is next to it.
        assert_eq!(text_width("1111", 13.0), text_width("8888", 13.0));
    }

    #[test]
    fn colours_are_premultiplied_and_corners_see_through() {
        let bar = toolbar("PC", &[button("Trennen", false, true)], None, 1.0);
        let i = &bar.image;
        assert_eq!(i.pixels.len(), (i.width * i.height * 4) as usize);
        for p in i.pixels.as_chunks::<4>().0 {
            assert!(p[..3].iter().all(|c| *c <= p[3]), "{p:?}");
        }
        assert_eq!(pixel(i, 0, 0), [0; 4], "corner");
        let inside = pixel(i, 4, i.height / 2);
        assert_eq!(inside[3], 224, "the panel lets the picture through");
    }

    #[test]
    fn buttons_lie_side_by_side_in_the_bar() {
        let buttons = [
            button("Gaming", true, false),
            button("Ton aus", false, false),
            button("Trennen", false, true),
        ];
        for scale in [1.0, 1.5, 2.0] {
            let bar = toolbar("Arbeitszimmer", &buttons, Some(1), scale);
            assert_eq!(bar.buttons.len(), 3);
            for pair in bar.buttons.windows(2) {
                assert!(pair[0].x + pair[0].width < pair[1].x);
            }
            let last = bar.buttons[2];
            assert!(last.x + last.width < bar.image.width as f32);
            assert!(last.y + last.height < bar.image.height as f32);
            assert!(last.contains(last.x + 1.0, last.y + 1.0));
            assert!(!last.contains(last.x - 1.0, last.y + 1.0));
        }
        // What is hot is seen.
        let plain = toolbar("Arbeitszimmer", &buttons, None, 1.0);
        let hot = toolbar("Arbeitszimmer", &buttons, Some(1), 1.0);
        assert_eq!(plain.buttons, hot.buttons);
        assert_ne!(plain.image, hot.image);
    }

    #[test]
    fn a_table_keeps_its_size_while_its_numbers_change() {
        let rows = |v: &str| [("Netz", v.to_owned()), ("Decode", "2,0 ms".to_owned())];
        let (a, b) = (table(&rows("3,0 ms"), 1.25), table(&rows("128,4 ms"), 1.25));
        assert_eq!((a.width, a.height), (b.width, b.height));
        assert_ne!(a.pixels, b.pixels);
        // Longer than usual: wider, not cut off.
        let long = table(&rows(&"9".repeat(60)), 1.25);
        assert!(long.width > a.width);
    }

    #[test]
    fn a_notice_grows_with_its_text() {
        let one = notice(&["Verbindung unterbrochen"], 1.0);
        let two = notice(&["Verbindung unterbrochen", "verbinde neu …"], 1.0);
        assert_eq!(one.width, two.width);
        assert!(two.height > one.height);
    }
}
