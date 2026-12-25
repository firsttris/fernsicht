//! Keys by their place, as evdev codes: what the host's virtual keyboard
//! takes.

use winit::keyboard::PhysicalKey;
use winit::platform::scancode::PhysicalKeyExtScancode;

/// The evdev code of `key`; `None` where there is none.
pub fn evdev(key: PhysicalKey) -> Option<u16> {
    let code = key.to_scancode()?;
    // On Linux winit's scancodes are evdev's.
    let code = if cfg!(windows) {
        from_windows(code)?
    } else {
        u16::try_from(code).ok()?
    };
    (1..=fernsicht_proto::KEY_MAX)
        .contains(&code)
        .then_some(code)
}

/// The evdev code (`input-event-codes.h`) of a Windows scancode, 0xe0 in
/// front for the extended ones. Up to F12 both are the keyboard's set 1
/// (evdev took it over), but for Windows' Pause, which is evdev's Num Lock.
fn from_windows(scancode: u32) -> Option<u16> {
    Some(match scancode {
        0x45 | 0xe046 => 119, // Pause, and with Ctrl
        1..=0x53 | 0x56..=0x58 => scancode as u16,
        0x54 | 0xe037 => 99, // Print Screen, and with Alt
        0x59 => 117,         // keypad =
        0x64..=0x6e => scancode as u16 - 0x64 + 183, // F13 to F23
        0x70 => 93,          // Katakana/Hiragana
        0x71 => 123,         // Hanja
        0x72 => 122,         // Hangul
        0x73 => 89,          // Ro
        0x76 => 194,         // F24
        0x79 => 92,          // Henkan
        0x7b => 94,          // Muhenkan
        0x7d => 124,         // Yen
        0x7e => 121,         // keypad ,
        0xe010 => 165,       // previous track
        0xe019 => 163,       // next track
        0xe01c => 96,        // keypad Enter
        0xe01d => 97,        // right Ctrl
        0xe020 => 113,       // mute
        0xe021 => 140,       // calculator
        0xe022 => 164,       // play/pause
        0xe024 => 166,       // stop
        0xe02e => 114,       // quieter
        0xe030 => 115,       // louder
        0xe032 => 172,       // home page
        0xe035 => 98,        // keypad /
        0xe038 => 100,       // right Alt
        0xe045 => 69,        // Num Lock
        0xe047 => 102,       // Home
        0xe048 => 103,       // up
        0xe049 => 104,       // Page Up
        0xe04b => 105,       // left
        0xe04d => 106,       // right
        0xe04f => 107,       // End
        0xe050 => 108,       // down
        0xe051 => 109,       // Page Down
        0xe052 => 110,       // Insert
        0xe053 => 111,       // Delete
        0xe05b => 125,       // left Win
        0xe05c => 126,       // right Win
        0xe05d => 127,       // menu
        0xe065 => 217,       // search
        0xe066 => 156,       // bookmarks
        0xe067 => 173,       // reload
        0xe068 => 128,       // stop loading
        0xe069 => 159,       // forward
        0xe06a => 158,       // back
        0xe06c => 155,       // mail
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use winit::keyboard::KeyCode;

    use super::*;

    #[test]
    fn keys_keep_their_place_on_every_system() {
        for (key, want) in [
            (KeyCode::Escape, 1),
            (KeyCode::KeyY, 21),
            (KeyCode::KeyZ, 44),
            (KeyCode::IntlBackslash, 86),
            (KeyCode::F12, 88),
            (KeyCode::NumLock, 69),
            (KeyCode::Pause, 119),
            (KeyCode::NumpadEnter, 96),
            (KeyCode::ControlRight, 97),
            (KeyCode::AltRight, 100),
            (KeyCode::PrintScreen, 99),
            (KeyCode::ArrowUp, 103),
            (KeyCode::Delete, 111),
            (KeyCode::SuperLeft, 125),
            (KeyCode::F13, 183),
            (KeyCode::AudioVolumeUp, 115),
        ] {
            assert_eq!(evdev(PhysicalKey::Code(key)), Some(want), "{key:?}");
        }
    }

    #[test]
    fn windows_scancodes_have_one_place_each() {
        let mut codes: Vec<u16> = (0..0x100)
            .chain(0xe000..0xe100)
            .filter(|c| !matches!(c, 0xe046 | 0x54))
            .filter_map(from_windows)
            .collect();
        let all = codes.len();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), all, "two keys on one code");
        assert_eq!(from_windows(0), None);
        assert_eq!(from_windows(0xe0ff), None);
    }
}
