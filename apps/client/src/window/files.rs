//! Files on their way to or from the host: what it says about them.

use std::time::{Duration, Instant};

use fernsicht_client::files::{FileProgress, FileStep};
use fernsicht_core::Language;

/// How long the end of a file is shown.
const SHOWN: Duration = Duration::from_secs(6);

/// The file on its way, or how the last one ended until the time given.
#[derive(Clone, Debug)]
pub(super) struct Shown {
    pub(super) file: FileProgress,
    pub(super) until: Option<Instant>,
}

pub(super) fn shown(file: FileProgress, now: Instant) -> Shown {
    let until = (file.state != FileStep::Moving).then_some(now + SHOWN);
    Shown { file, until }
}

/// "Urlaub.jpg wird gesendet: 42 %".
pub(super) fn text(f: &FileProgress, host: &str, language: Language) -> Vec<String> {
    let name = shortened(&f.name);
    let pick = |de: &str, en: &str| language.pick(de, en).to_owned();
    let why = match f.state {
        FileStep::Moving => {
            let percent = (f.done * 100).checked_div(f.size).unwrap_or(0);
            if f.incoming {
                return vec![language.pick(
                    format!("„{name}“ kommt von „{host}“: {percent} %"),
                    format!("Receiving {name} from {host}: {percent} %"),
                )];
            }
            return vec![language.pick(
                format!("„{name}“ wird gesendet: {percent} %"),
                format!("Sending {name}: {percent} %"),
            )];
        }
        FileStep::Done if f.incoming => {
            return vec![language.pick(
                format!("„{name}“ von „{host}“ liegt im Download-Ordner"),
                format!("{name} from {host} is in the download folder"),
            )];
        }
        FileStep::Done => {
            return vec![language.pick(
                format!("„{name}“ liegt auf „{host}“ im Download-Ordner"),
                format!("{name} is in the download folder of {host}"),
            )];
        }
        FileStep::Unreadable => pick(
            "Das ist keine lesbare Datei (Ordner bitte vorher packen)",
            "This is not a readable file (pack folders first)",
        ),
        FileStep::Changed => pick(
            "Die Datei wurde währenddessen kürzer",
            "The file got shorter meanwhile",
        ),
        FileStep::Refused => language.pick(
            format!("„{host}“ nimmt von diesem Gerät keine Dateien an"),
            format!("{host} takes no files from this device"),
        ),
        FileStep::NotWritten if f.incoming => pick(
            "Sie ließ sich hier nicht speichern (Platz?)",
            "It could not be saved here (space?)",
        ),
        FileStep::NotWritten => language.pick(
            format!("„{host}“ konnte sie nicht speichern (Platz? jemand angemeldet?)"),
            format!("{host} could not save it (space? somebody logged in?)"),
        ),
        FileStep::NoAnswer => language.pick(
            format!("Keine Antwort: „{host}“ braucht wohl eine neuere Version"),
            format!("No answer: {host} probably needs a newer version"),
        ),
        FileStep::Cancelled => pick("Die Verbindung war weg", "The connection was gone"),
    };
    let failed = if f.incoming {
        language.pick(
            format!("„{name}“ ist nicht angekommen"),
            format!("{name} did not arrive"),
        )
    } else {
        language.pick(
            format!("„{name}“ wurde nicht gesendet"),
            format!("{name} was not sent"),
        )
    };
    vec![failed, why]
}

/// A long name's beginning and end: the end says what kind it is.
fn shortened(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    if chars.len() <= 40 {
        return name.to_owned();
    }
    let (start, end) = (&chars[..24], &chars[chars.len() - 14..]);
    start
        .iter()
        .chain(&['…'])
        .chain(end)
        .copied()
        .collect::<String>()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(state: FileStep, done: u64) -> FileProgress {
        FileProgress {
            name: "Urlaub.jpg".into(),
            size: 200,
            done,
            state,
            incoming: false,
        }
    }

    #[test]
    fn a_file_says_how_far_it_is_and_why_not() {
        let de = |f| text(&f, "PC", Language::German);
        assert_eq!(
            de(file(FileStep::Moving, 84)),
            ["„Urlaub.jpg“ wird gesendet: 42 %"]
        );
        let empty = FileProgress {
            size: 0,
            ..file(FileStep::Moving, 0)
        };
        assert_eq!(de(empty), ["„Urlaub.jpg“ wird gesendet: 0 %"]);
        let arrived = FileProgress {
            incoming: true,
            ..file(FileStep::Done, 200)
        };
        assert_eq!(
            de(arrived),
            ["„Urlaub.jpg“ von „PC“ liegt im Download-Ordner"]
        );
        let failed = text(&file(FileStep::Refused, 0), "PC", Language::English);
        assert_eq!(
            failed,
            [
                "Urlaub.jpg was not sent",
                "PC takes no files from this device"
            ]
        );
    }

    #[test]
    fn a_long_name_keeps_its_ending() {
        let name = format!("{}.tar.gz", "ü".repeat(100));
        let short = shortened(&name);
        assert_eq!(short.chars().count(), 39);
        assert!(short.ends_with(".tar.gz"));
    }

    #[test]
    fn only_the_end_goes_away_by_itself() {
        let now = Instant::now();
        assert_eq!(shown(file(FileStep::Moving, 1), now).until, None);
        assert!(shown(file(FileStep::Done, 200), now).until.is_some());
    }
}
