//! Filler data an encoder pads its frames with to reach its bitrate, taken
//! off again: the network has no use for it, and a small change on the
//! screen would go out at a full frame's size.
//!
//! VAAPI's constant bitrate asks for it unless told not to (Mesa,
//! `frontends/va/picture_*_enc.c`: `fill_data_enable =
//! !disable_bit_stuffing`), and FFmpeg does not tell it (`vaapi_encode.c`).
//! Mesa's Vulkan encoder on AMD does the same, unasked.

use fernsicht_proto::Codec;

/// `nal_unit_type` 12, "Filler data" (H.264, table 7-1).
const H264_FILLER: u8 = 12;
/// `FD_NUT` (H.265, table 7-1).
const HEVC_FILLER: u8 = 38;
/// `OBU_PADDING` (AV1, section 6.2.2).
const AV1_PADDING: u8 = 15;

/// Takes the filler off `data`, one encoded frame.
pub(crate) fn strip(codec: Codec, data: &mut Vec<u8>) {
    match codec {
        Codec::H264 => strip_nals(data, 1, |h| h[0] & 0x1f == H264_FILLER),
        Codec::Hevc => strip_nals(data, 2, |h| h[0] >> 1 & 0x3f == HEVC_FILLER),
        Codec::Av1 => strip_obus(data),
        Codec::Synthetic => {}
    }
}

/// Filler NAL units follow the picture they pad (H.264 7.4.1.2.3, H.265
/// 7.4.2.4.4), so the frame's end tells: 0xff bytes and the stop bit
/// (`filler_data_rbsp`), behind a start code and a header. A frame without
/// any costs a look at its last bytes.
fn strip_nals(data: &mut Vec<u8>, header: usize, is_filler: impl Fn(&[u8]) -> bool) {
    loop {
        let end = data.len() - data.iter().rev().take_while(|&&b| b == 0).count();
        let Some(body) = data[..end].strip_suffix(&[0x80]) else {
            return;
        };
        let ones = body.iter().rev().take_while(|&&b| b == 0xff).count();
        let Some(start) = (body.len() - ones).checked_sub(header) else {
            return;
        };
        let Some(before) = body[..start].strip_suffix(&[0, 0, 1]) else {
            return;
        };
        if !is_filler(&body[start..]) {
            return;
        }
        // The start code may have a fourth byte.
        let keep = before.strip_suffix(&[0]).unwrap_or(before).len();
        data.truncate(keep);
    }
}

/// Goes from OBU to OBU (a handful a frame) by their sizes; a frame whose
/// sizes do not add up stays as it is.
fn strip_obus(data: &mut Vec<u8>) {
    let mut at = 0;
    while let Some((kind, len)) = data.get(at..).and_then(obu) {
        if kind == AV1_PADDING {
            data.drain(at..at + len);
        } else {
            at += len;
        }
    }
}

/// The type and whole length of the OBU `data` begins with (AV1, 5.3.1).
fn obu(data: &[u8]) -> Option<(u8, usize)> {
    let first = *data.first()?;
    let (extension, has_size) = (first >> 2 & 1, first >> 1 & 1 == 1);
    if !has_size {
        return None;
    }
    let size_at = 1 + usize::from(extension);
    // leb128, 8 bytes at most (4.10.5).
    let mut size = 0usize;
    for (i, &b) in data.get(size_at..)?.iter().take(8).enumerate() {
        size |= usize::from(b & 0x7f) << (7 * i);
        if b & 0x80 == 0 {
            let len = (size_at + i + 1).checked_add(size)?;
            return (len <= data.len()).then_some((first >> 3 & 0xf, len));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stripped(codec: Codec, parts: &[&[u8]]) -> Vec<u8> {
        let mut data = parts.concat();
        strip(codec, &mut data);
        data
    }

    #[test]
    fn filler_nals_go_and_the_picture_stays() {
        let slice: &[u8] = &[0, 0, 0, 1, 0x65, 0x88, 0xff, 0xff, 0x80];
        let filler: &[u8] = &[0, 0, 0, 1, 12, 0xff, 0xff, 0xff, 0x80];
        let short: &[u8] = &[0, 0, 1, 12, 0x80, 0, 0];
        for tail in [&[][..], &[filler], &[filler, short], &[short, filler]] {
            let parts = [&[slice], tail].concat();
            assert_eq!(stripped(Codec::H264, &parts), slice, "{parts:?}");
        }
        let slice: &[u8] = &[0, 0, 1, 0x26, 0x01, 0xaf, 0xff, 0x80];
        let filler: &[u8] = &[0, 0, 0, 1, 38 << 1, 1, 0xff, 0xff, 0x80];
        assert_eq!(stripped(Codec::Hevc, &[slice, filler, filler]), slice);
        assert_eq!(stripped(Codec::H264, &[]), []);
        assert_eq!(stripped(Codec::H264, &[&[0x80]]), [0x80]);
    }

    #[test]
    fn padding_obus_go_and_the_others_stay() {
        let delimiter: &[u8] = &[2 << 3 | 2, 0];
        let frame: &[u8] = &[6 << 3 | 2, 3, 1, 2, 3];
        // With an extension byte, and a size of two bytes.
        let long = [&[15 << 3 | 6, 0, 0x80, 0x01][..], &[0; 128]].concat();
        let padding: &[u8] = &[15 << 3 | 2, 1, 0x80];
        let want = [delimiter, frame].concat();
        let got = stripped(Codec::Av1, &[delimiter, &long, frame, padding]);
        assert_eq!(got, want);
        // Sizes that lie, or none: as it is.
        for odd in [&[15 << 3 | 2, 9, 0][..], &[15 << 3, 0], &[15 << 3 | 2]] {
            assert_eq!(stripped(Codec::Av1, &[odd]), odd);
        }
    }
}
