//! Pictures as old Windows programs exchange them (`CF_DIB`: a
//! `BITMAPINFOHEADER` and the rows, wingdi.h), from and to PNG.

use std::io::Cursor;

const HEADER: usize = 40;
const BI_RGB: u32 = 0;
const BI_BITFIELDS: u32 = 3;
/// More pixels than any screen or camera has: not worth the memory.
const MAX_PIXELS: usize = 1 << 28;

/// A PNG as a DIB with 32 bits a pixel. What shines through is put on
/// white: the header knows no alpha, and most programs would show black.
pub fn from_png(png: &[u8]) -> Option<Vec<u8>> {
    let mut decoder = png::Decoder::new(Cursor::new(png));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    let mut pixels = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut pixels).ok()?;
    let samples = info.color_type.samples();
    let (width, height) = (info.width as usize, info.height as usize);
    let mut dib = Vec::with_capacity(HEADER + width * height * 4);
    dib.extend((HEADER as u32).to_le_bytes());
    dib.extend(i32::try_from(width).ok()?.to_le_bytes());
    dib.extend(i32::try_from(height).ok()?.to_le_bytes());
    dib.extend(1u16.to_le_bytes());
    dib.extend(32u16.to_le_bytes());
    dib.extend(BI_RGB.to_le_bytes());
    dib.resize(HEADER, 0);
    let on_white = |v: u8, a: u8| {
        let (v, a) = (u16::from(v), u16::from(a));
        ((v * a + 255 * (255 - a) + 127) / 255) as u8
    };
    // The last row comes first.
    for row in pixels[..info.line_size * height].rchunks_exact(info.line_size) {
        for p in row[..width * samples].chunks_exact(samples) {
            let ([r, g, b], a) = match *p {
                [v] => ([v; 3], 255),
                [v, a] => ([v; 3], a),
                [r, g, b] => ([r, g, b], 255),
                [r, g, b, a] => ([r, g, b], a),
                _ => return None,
            };
            dib.extend([on_white(b, a), on_white(g, a), on_white(r, a), 0]);
        }
    }
    Some(dib)
}

/// A DIB with 24 or 32 bits a pixel, which is what there is of
/// screenshots and copied pictures, as PNG.
pub fn to_png(dib: &[u8]) -> Option<Vec<u8>> {
    let u32_at = |i: usize| Some(u32::from_le_bytes(dib.get(i..i + 4)?.try_into().ok()?));
    let header = u32_at(0)? as usize;
    let width = usize::try_from(u32_at(4)? as i32).ok()?;
    let height = u32_at(8)? as i32;
    let bytes = usize::from(u16::from_le_bytes(dib.get(14..16)?.try_into().ok()?) / 8);
    let compression = u32_at(16)?;
    let rows = height.unsigned_abs() as usize;
    if header < HEADER
        || !matches!(bytes, 3 | 4)
        || width == 0
        || rows == 0
        || width.checked_mul(rows)? > MAX_PIXELS
    {
        return None;
    }
    // Where the colours lie in a pixel: blue, green, red, or as the masks
    // say, which follow a short header and are part of a longer one.
    let (masks, after) = match compression {
        BI_RGB => ([0x00ff_0000, 0x0000_ff00, 0x0000_00ff], header),
        BI_BITFIELDS if bytes == 4 => {
            let masks = [u32_at(HEADER)?, u32_at(HEADER + 4)?, u32_at(HEADER + 8)?];
            (masks, header.max(HEADER + 12))
        }
        _ => return None,
    };
    let place = |mask: u32| (mask >> mask.trailing_zeros() == 0xff).then(|| mask.trailing_zeros());
    let [red, green, blue] = [place(masks[0])?, place(masks[1])?, place(masks[2])?];
    let stride = (width * bytes).next_multiple_of(4);
    let data = dib.get(after..)?.get(..stride * rows)?;
    let mut rgb = Vec::with_capacity(width * rows * 3);
    for row in 0..rows {
        let at = if height > 0 { rows - 1 - row } else { row };
        for p in data[at * stride..][..width * bytes].chunks_exact(bytes) {
            let v = p.iter().rev().fold(0u32, |v, &b| v << 8 | u32::from(b));
            rgb.extend([(v >> red) as u8, (v >> green) as u8, (v >> blue) as u8]);
        }
    }
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width as u32, rows as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header().ok()?;
    writer.write_image_data(&rgb).ok()?;
    writer.finish().ok()?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn png(width: u32, height: u32, color: png::ColorType, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut e = png::Encoder::new(&mut out, width, height);
        e.set_color(color);
        e.write_header().unwrap().write_image_data(data).unwrap();
        out
    }

    fn pixels(png: &[u8]) -> Vec<u8> {
        let mut r = png::Decoder::new(Cursor::new(png)).read_info().unwrap();
        let mut data = vec![0; r.output_buffer_size().unwrap()];
        r.next_frame(&mut data).unwrap();
        data
    }

    #[test]
    fn a_picture_survives_the_way_there_and_back() {
        let data: Vec<u8> = (0..3 * 2 * 3).map(|i| i * 13).collect();
        let dib = from_png(&png(3, 2, png::ColorType::Rgb, &data)).unwrap();
        assert_eq!(dib.len(), HEADER + 24);
        // Bottom row first, blue first.
        assert_eq!(dib[HEADER..HEADER + 4], [data[11], data[10], data[9], 0]);
        assert_eq!(pixels(&to_png(&dib).unwrap()), data);
    }

    #[test]
    fn what_shines_through_is_white() {
        let dib = from_png(&png(
            2,
            1,
            png::ColorType::Rgba,
            &[9, 9, 9, 0, 0, 0, 255, 128],
        ));
        assert_eq!(dib.unwrap()[HEADER..], [255, 255, 255, 0, 255, 127, 127, 0]);
    }

    #[test]
    fn other_layouts_are_read() {
        // 24 bit, one pixel a row (padded to four bytes), top row first.
        let mut dib = vec![0; HEADER];
        dib[0] = 40;
        dib[4] = 1;
        dib[8..12].copy_from_slice(&(-2i32).to_le_bytes());
        dib[14] = 24;
        dib.extend([3, 2, 1, 0, 6, 5, 4, 0]);
        assert_eq!(pixels(&to_png(&dib).unwrap()), [1, 2, 3, 4, 5, 6]);
        // Masks after the header: red first.
        dib.truncate(HEADER);
        dib[8..12].copy_from_slice(&1i32.to_le_bytes());
        dib[14] = 32;
        dib[16] = BI_BITFIELDS as u8;
        dib.extend([0xff, 0, 0, 0, 0, 0xff, 0, 0, 0, 0, 0xff, 0, 7, 8, 9, 0]);
        assert_eq!(pixels(&to_png(&dib).unwrap()), [7, 8, 9]);
        // A palette: not read.
        dib[14] = 8;
        assert_eq!(to_png(&dib), None);
    }

    proptest! {
        #[test]
        fn nonsense_is_no_picture(
            mut dib in proptest::collection::vec(any::<u8>(), 0..200),
            bits in prop_oneof![Just(24u8), Just(32)],
        ) {
            to_png(&dib);
            if dib.len() > HEADER {
                dib[..4].copy_from_slice(&40u32.to_le_bytes());
                dib[14..20].copy_from_slice(&[bits, 0, 0, 0, 0, 0]);
                to_png(&dib);
            }
            from_png(&dib);
        }
    }
}
