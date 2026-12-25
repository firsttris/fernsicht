//! Where a file goes: into the user's download folder, under the name the
//! sender gave it, made harmless, and never over a file that is there.

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

use fernsicht_proto::{MAX_FILE_NAME, MAX_FILE_PATH};

use crate::system;

/// Room for " (999)" and the name of the unfinished file.
const NAME_ROOM: usize = 32;

/// Characters that turn text around: "gpj.exe" would read "exe.jpg".
fn turns_text(c: char) -> bool {
    matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// `name` as a file name here: its last part only (no path gets in), no
/// control characters, not hidden, not too long.
pub fn harmless(name: &str) -> String {
    let plain = plain(name);
    fitted(plain.trim_start_matches(|c: char| c == '.' || c.is_whitespace()))
}

/// `name` as a way from the download folder on, `Photos/2024/a.jpg`: only
/// down, never out of it, each part made harmless. Parts within a folder
/// that is not hidden may be (`project/.gitignore`). The parts that do not
/// fit into [`MAX_FILE_PATH`] are left out, the file's name never.
pub fn harmless_path(name: &str) -> String {
    let mut parts = name
        .split('/')
        .filter(|p| !matches!(p.trim(), "" | "." | ".."));
    let Some(first) = parts.next() else {
        return harmless("");
    };
    let mut all = vec![harmless(first)];
    all.extend(parts.map(|p| fitted(&plain(p))));
    let file = all.pop().unwrap_or_default();
    let mut path = String::new();
    for folder in all {
        if path.len() + folder.len() + file.len() + 2 > MAX_FILE_PATH {
            break;
        }
        path += &folder;
        path.push('/');
    }
    path + &file
}

/// The last part of `name`, on one line and in reading order.
fn plain(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let plain: String = last
        .chars()
        .filter(|&c| !turns_text(c))
        .map(|c| if c.is_control() { '_' } else { c })
        .collect();
    plain.trim().to_owned()
}

/// `plain` where it is a name, and not too long.
fn fitted(plain: &str) -> String {
    if matches!(plain, "" | "." | "..") {
        return "Datei".into();
    }
    let (stem, ext) = split(plain);
    let ext = if ext.len() > NAME_ROOM { "" } else { ext };
    let stem = if ext.is_empty() { plain } else { stem };
    let room = MAX_FILE_NAME - NAME_ROOM - ext.len();
    let end = (0..=room.min(stem.len()))
        .rev()
        .find(|&i| stem.is_char_boundary(i))
        .unwrap_or(0);
    system::allowed(format!("{}{ext}", &stem[..end]))
}

/// `name` as Windows takes it. A colon would write into a stream of
/// another file, a device's name (`CON`, `nul.txt`) to the device, and dots
/// and spaces at the end are dropped silently ("Naming Files, Paths, and
/// Namespaces").
#[cfg(any(windows, test))]
pub(crate) fn windows_name(name: &str) -> String {
    let plain: String = name
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '|' | '?' | '*' | '/' | '\\' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let plain = plain.trim_end_matches(['.', ' ']);
    if plain.is_empty() {
        return "_".into();
    }
    let stem = plain.split('.').next().unwrap_or_default().trim_end();
    let numbered = |s: &str| {
        let digit = |d: char| matches!(d, '0'..='9' | '¹' | '²' | '³');
        let mut rest = s.chars().skip(3);
        ["COM", "LPT"].iter().any(|p| s.starts_with(p))
            && rest.next().is_some_and(digit)
            && rest.next().is_none()
    };
    let upper = stem.to_uppercase();
    match upper.as_str() {
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" => format!("_{plain}"),
        s if numbered(s) => format!("_{plain}"),
        _ => plain.to_owned(),
    }
}

/// Name and extension (with its dot).
fn split(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(at) if at > 0 => name.split_at(at),
        _ => (name, ""),
    }
}

/// Where files sent to this machine go.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Folder {
    /// It takes none.
    #[default]
    Off,
    /// The download folder of the user at the desktop, written as them.
    Downloads,
    At(PathBuf),
}

/// Finds the folder for the next file, on the thread that writes them. The
/// user is looked up for each: one may log in only later, or another.
pub fn folder(to: &Folder) -> io::Result<PathBuf> {
    match to {
        Folder::Off => Err(io::ErrorKind::PermissionDenied.into()),
        Folder::At(dir) => Ok(dir.clone()),
        Folder::Downloads => system::downloads(),
    }
}

/// The names to try for `name`: itself, then "name (1).ext" and so on.
fn candidates(name: &str) -> impl Iterator<Item = String> {
    let (stem, ext) = split(name);
    std::iter::once(name.to_owned()).chain((1..1000).map(move |n| format!("{stem} ({n}){ext}")))
}

/// A file that is still arriving, hidden beside where it goes. Dropped
/// before [`finish`](Unfinished::finish), it is deleted.
#[derive(Debug)]
pub struct Unfinished {
    file: File,
    part: PathBuf,
    dir: PathBuf,
    name: String,
}

impl Unfinished {
    pub fn create(dir: &Path, name: &str) -> io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        let path = harmless_path(name);
        let (folders, name) = path.rsplit_once('/').unwrap_or(("", &path));
        let dir = folders
            .split('/')
            .filter(|f| !f.is_empty())
            .try_fold(dir.to_owned(), |at, folder| down(at.join(folder)))?;
        let (part, file) = first_free(&dir, candidates(&format!(".{name}.part")))?;
        Ok(Self {
            file,
            part,
            name: name.to_owned(),
            dir,
        })
    }

    pub fn write(&self, data: &[u8], offset: u64) -> io::Result<()> {
        system::write_at(&self.file, data, offset)
    }

    /// The file is whole: gives it its name, or the next one free.
    pub fn finish(self) -> io::Result<PathBuf> {
        // An empty file holds the name until the real one replaces it, so
        // that nothing that is there can be.
        let (path, _) = first_free(&self.dir, candidates(&self.name))?;
        std::fs::rename(&self.part, &path)?;
        Ok(path)
    }
}

impl Drop for Unfinished {
    fn drop(&mut self) {
        // Gone already once it is finished.
        let _ = std::fs::remove_file(&self.part);
    }
}

/// A folder within the download folder, made if it is not there. A link in
/// its place would lead out of it: that is no folder here.
fn down(folder: PathBuf) -> io::Result<PathBuf> {
    match std::fs::create_dir(&folder) {
        Ok(()) => Ok(folder),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            let there = std::fs::symlink_metadata(&folder)?;
            there.is_dir().then_some(folder).ok_or(e)
        }
        Err(e) => Err(e),
    }
}

/// Creates the first of `names` that is not there, for the user alone.
fn first_free(dir: &Path, names: impl Iterator<Item = String>) -> io::Result<(PathBuf, File)> {
    for name in names {
        let path = dir.join(name);
        match system::create_new(&path) {
            Ok(f) => return Ok((path, f)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::from(io::ErrorKind::AlreadyExists))
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("fs-files-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn names_are_made_harmless() {
        for (name, want) in [
            ("Bericht.pdf", "Bericht.pdf"),
            ("Überblick März.txt", "Überblick März.txt"),
            ("../../etc/passwd", "passwd"),
            ("C:\\Users\\x\\a.doc", "a.doc"),
            ("/", "Datei"),
            ("..", "Datei"),
            (".bashrc", "bashrc"),
            (". .bashrc", "bashrc"),
            ("a\nb\0.txt", "a_b_.txt"),
            ("bild\u{202e}gpj.exe", "bildgpj.exe"),
            ("  ", "Datei"),
        ] {
            assert_eq!(harmless(name), want, "{name:?}");
        }
        let long = harmless(&format!("{}.tar", "ü".repeat(200)));
        assert!(long.ends_with("ü.tar") && long.len() <= MAX_FILE_NAME - NAME_ROOM + 1);
    }

    #[test]
    fn windows_gets_names_it_takes() {
        for (name, want) in [
            ("Bericht März.pdf", "Bericht März.pdf"),
            ("a.txt:hidden", "a.txt_hidden"),
            ("what?*.txt", "what__.txt"),
            ("CON", "_CON"),
            ("nul.txt", "_nul.txt"),
            ("Com1.log", "_Com1.log"),
            ("COM².x", "_COM².x"),
            ("compass.txt", "compass.txt"),
            ("com10", "com10"),
            ("dots. .", "dots"),
            (".gitignore", ".gitignore"),
            ("...", "_"),
        ] {
            assert_eq!(windows_name(name), want, "{name:?}");
        }
    }

    #[test]
    fn a_way_there_only_leads_down() {
        for (name, want) in [
            ("a.txt", "a.txt"),
            ("Photos/2024/a.jpg", "Photos/2024/a.jpg"),
            ("project/.gitignore", "project/.gitignore"),
            (".ssh/authorized_keys", "ssh/authorized_keys"),
            ("../../etc/passwd", "etc/passwd"),
            ("/etc//./cron.d/x", "etc/cron.d/x"),
            ("a/.. /b", "a/b"),
            ("a/x\\..", "a/Datei"),
            ("..", "Datei"),
        ] {
            assert_eq!(harmless_path(name), want, "{name:?}");
        }
        let deep = harmless_path(&format!("{}a.txt", "folder/".repeat(300)));
        assert!(deep.len() <= MAX_FILE_PATH && deep.ends_with("folder/a.txt"));
    }

    #[test]
    fn a_folder_arrives_as_one() {
        let d = dir("folder");
        let write = |name: &str| {
            let f = Unfinished::create(&d, name)?;
            f.write(b"x", 0)?;
            f.finish()
        };
        assert_eq!(write("p/q/a.txt").unwrap(), d.join("p/q/a.txt"));
        assert_eq!(write("p/b.txt").unwrap(), d.join("p/b.txt"));
        assert_eq!(write("p/b.txt").unwrap(), d.join("p/b (1).txt"));
        // Neither through a link nor over a file.
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/tmp", d.join("p/out")).unwrap();
            assert!(write("p/out/a.txt").is_err());
        }
        assert!(write("p/b.txt/a.txt").is_err());
        std::fs::remove_dir_all(&d).unwrap();
    }

    proptest! {
        #[test]
        fn no_path_leaves_the_folder(name in "[a./\\\\ \u{202e}]{0,40}|.{0,300}") {
            let p = harmless_path(&name);
            prop_assert!(p.len() <= MAX_FILE_PATH && !p.starts_with(['/', '.']));
            for part in p.split('/') {
                prop_assert!(!matches!(part, "" | "." | ".."), "{p:?}");
                prop_assert!(!part.contains(['\0', '\\']));
            }
        }

        #[test]
        fn no_name_leaves_the_folder(name in ".{0,300}") {
            let n = harmless(&name);
            prop_assert!(!n.is_empty() && !n.starts_with('.') && !n.contains('/'));
            prop_assert!(!n.contains('\0'));
            let longest = candidates(&format!(".{n}.part")).last().unwrap();
            prop_assert!(longest.len() <= MAX_FILE_NAME, "{}", longest.len());
        }
    }

    #[test]
    fn nothing_is_overwritten_and_nothing_unfinished_stays() {
        let d = dir("place");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("a.txt"), "mine").unwrap();
        // A link to somewhere else is a name that is taken.
        #[cfg(unix)]
        std::os::unix::fs::symlink("/nowhere/x", d.join("a (1).txt")).unwrap();
        #[cfg(not(unix))]
        std::fs::write(d.join("a (1).txt"), "taken").unwrap();
        let f = Unfinished::create(&d, "a.txt").unwrap();
        f.write(b"ello", 1).unwrap();
        f.write(b"h", 0).unwrap();
        assert_eq!(f.finish().unwrap(), d.join("a (2).txt"));
        assert_eq!(std::fs::read(d.join("a (2).txt")).unwrap(), b"hello");
        assert_eq!(std::fs::read(d.join("a.txt")).unwrap(), b"mine");
        drop(Unfinished::create(&d, "b.txt").unwrap());
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 3);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
