//! The languages people read: the video window, the app and the web viewer
//! speak German or English. What the programs print is always English.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Language {
    #[default]
    English,
    German,
}

impl Language {
    /// `german` or `english`, whichever this is.
    pub fn pick<T>(self, german: T, english: T) -> T {
        match self {
            Language::German => german,
            Language::English => english,
        }
    }

    /// The language of a locale's name ("de_DE.UTF-8", "de", "C").
    pub fn of_locale(locale: &str) -> Self {
        let language = locale.split(['_', '-', '.', '@']).next();
        match language {
            Some(l) if l.eq_ignore_ascii_case("de") => Language::German,
            _ => Language::English,
        }
    }

    /// What this process's environment asks for: the first of these that
    /// is set and not empty decides (POSIX, locale(7)). On Windows, which
    /// does not set them, the language the system speaks.
    pub fn of_environment() -> Self {
        ["LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .find_map(|v| std::env::var(v).ok().filter(|l| !l.is_empty()))
            .or_else(of_system)
            .map_or(Language::English, |l| Self::of_locale(&l))
    }
}

#[cfg(not(windows))]
fn of_system() -> Option<String> {
    None
}

/// The language Windows shows its own windows in ("de-DE").
#[cfg(windows)]
fn of_system() -> Option<String> {
    use windows_sys::Win32::Globalization::{GetUserDefaultUILanguage, LCIDToLocaleName};
    // LOCALE_NAME_MAX_LENGTH
    let mut name = [0u16; 85];
    // SAFETY: the buffer is as long as said. A language id is a locale id
    // with the default order (MAKELCID(id, SORT_DEFAULT)).
    let len = unsafe {
        LCIDToLocaleName(
            GetUserDefaultUILanguage().into(),
            name.as_mut_ptr(),
            name.len() as i32,
            0,
        )
    };
    // With the closing zero; 0 is a failure.
    let len = usize::try_from(len).ok()?.checked_sub(1)?;
    String::from_utf16(&name[..len]).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn german_locales_are_german_and_all_others_english() {
        for l in ["de", "de_DE.UTF-8", "de_AT", "de-CH", "DE", "de_DE@euro"] {
            assert_eq!(Language::of_locale(l), Language::German, "{l}");
        }
        for l in ["", "C", "C.UTF-8", "en_US.UTF-8", "fr_FR", "den_CA"] {
            assert_eq!(Language::of_locale(l), Language::English, "{l}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_names_its_language() {
        assert!(
            of_system().is_some_and(|l| l.len() >= 2),
            "{:?}",
            of_system()
        );
    }
}
