//! Who made a monitor, read from its EDID (VESA E-EDID 1.4, base block) the
//! way Mutter names it in `monitors.xml`: `set_output_details_from_edid`
//! (src/backends/meta-output.c) takes the vendor's three letters, the
//! product name and serial descriptors (the last of each, as libdisplay-info
//! lists them to `decode_edid_info`, src/backends/edid-parse.c), and their
//! numbers as `0x%04x` and `0x%08x` where a descriptor is missing, empty or
//! not UTF-8.

const HEADER: [u8; 8] = [0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00];
const PRODUCT_NAME: u8 = 0xfc;
const SERIAL: u8 = 0xff;

/// A monitor's maker, model and serial number.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MonitorId {
    /// The PNP ID, e.g. `DEL`.
    pub vendor: String,
    pub product: String,
    pub serial: String,
}

/// The monitor in `edid`, or `None` if it is no EDID.
pub fn parse(edid: &[u8]) -> Option<MonitorId> {
    let base = edid.get(..128)?;
    if base[..8] != HEADER {
        return None;
    }
    let maker = u16::from_be_bytes([base[8], base[9]]);
    let vendor = [10, 5, 0]
        .iter()
        .map(|shift| char::from(b'@' + ((maker >> shift) & 0x1f) as u8))
        .collect();
    let product_code = u16::from_le_bytes([base[10], base[11]]);
    let serial_number = u32::from_le_bytes([base[12], base[13], base[14], base[15]]);
    let text = |tag: u8| {
        base[54..126]
            .as_chunks::<18>()
            .0
            .iter()
            .rev()
            .find(|d| d[..3] == [0, 0, 0] && d[3] == tag)
            .and_then(|d| descriptor_text(&d[5..18]))
            .filter(|s| !s.is_empty())
    };
    Some(MonitorId {
        vendor,
        product: text(PRODUCT_NAME).unwrap_or_else(|| format!("0x{product_code:04x}")),
        serial: text(SERIAL).unwrap_or_else(|| format!("0x{serial_number:08x}")),
    })
}

/// A display descriptor's text: up to 13 bytes, ended by a line feed and
/// padded with spaces; `None` if it is not UTF-8.
fn descriptor_text(bytes: &[u8]) -> Option<String> {
    let end = bytes
        .iter()
        .position(|&b| b == b'\n')
        .unwrap_or(bytes.len());
    std::str::from_utf8(&bytes[..end])
        .ok()
        .map(|s| s.trim_end().to_owned())
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// An EDID base block: Lenovo (`LEN`, 0x30ae), product code 0x61f6,
    /// serial number 0x01010101, a detailed timing, then the serial,
    /// range limits and product name descriptors.
    pub(in crate::layout) const EDID_LEN: [u8; 128] = {
        let mut e = [0u8; 128];
        let head = [
            0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00, 0x30, 0xae, 0xf6, 0x61, 0x01, 0x01,
            0x01, 0x01,
        ];
        let mut i = 0;
        while i < head.len() {
            e[i] = head[i];
            i += 1;
        }
        e[54] = 0x04;
        e[55] = 0x74;
        let serial = *b"\0\0\0\xff\0VNA4Y9Y1\n    ";
        let range = *b"\0\0\0\xfd\0\x18\x4c\x1e\x87\x3c\0\x0a\x20\x20\x20\x20\x20\x20";
        let name = *b"\0\0\0\xfc\0LEN P32p-20\n ";
        let mut d = 0;
        while d < 18 {
            e[72 + d] = serial[d];
            e[90 + d] = range[d];
            e[108 + d] = name[d];
            d += 1;
        }
        e
    };

    #[test]
    fn maker_model_and_serial_come_from_the_descriptors() {
        assert_eq!(
            parse(&EDID_LEN),
            Some(MonitorId {
                vendor: "LEN".into(),
                product: "LEN P32p-20".into(),
                serial: "VNA4Y9Y1".into(),
            })
        );
    }

    #[test]
    fn without_descriptors_the_numbers_stand_in() {
        let mut e = EDID_LEN;
        e[72..126].fill(0);
        e[75] = 0x10;
        e[93] = 0x10;
        e[111] = 0x10;
        let id = parse(&e).unwrap();
        assert_eq!(id.product, "0x61f6");
        assert_eq!(id.serial, "0x01010101");
    }

    /// Two product name descriptors: the last one counts, as in Mutter. A
    /// name that is not UTF-8 gives way to the number.
    #[test]
    fn the_last_descriptor_counts_and_must_be_utf8() {
        let mut e = EDID_LEN;
        e[90..108].copy_from_slice(b"\0\0\0\xfc\0FIRST NAME\n  ");
        // The fixture's name (LEN P32p-20) comes after it.
        assert_eq!(parse(&e).unwrap().product, "LEN P32p-20");
        e[113] = 0xff;
        assert_eq!(parse(&e).unwrap().product, "0x61f6");
    }

    #[test]
    fn what_is_no_edid_is_none() {
        assert_eq!(parse(&[]), None);
        assert_eq!(parse(&EDID_LEN[..127]), None);
        let mut e = EDID_LEN;
        e[0] = 1;
        assert_eq!(parse(&e), None);
    }
}
