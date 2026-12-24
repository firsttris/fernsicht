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
    /// is set and not empty decides (POSIX, locale(7)).
    pub fn of_environment() -> Self {
        ["LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .find_map(|v| std::env::var(v).ok().filter(|l| !l.is_empty()))
            .map_or(Language::English, |l| Self::of_locale(&l))
    }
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
}
