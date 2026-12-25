//! Where a file goes: into the user's download folder, under the name the
//! sender gave it, made harmless, and never over a file that is there.

use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use fernsicht_core::desktop::DesktopUser;
use fernsicht_proto::{MAX_FILE_NAME, MAX_FILE_PATH};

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
    format!("{}{ext}", &stem[..end])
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
        Folder::Downloads => {
            let user = fernsicht_core::desktop::desktop_user()
                .ok_or_else(|| io::Error::other("nobody is logged in at the desktop"))?;
            become_user(&user)?;
            Ok(downloads_of(&user))
        }
    }
}

/// The names to try for `name`: itself, then "name (1).ext" and so on.
fn candidates(name: &str) -> impl Iterator<Item = String> {
    let (stem, ext) = split(name);
    std::iter::once(name.to_owned()).chain((1..1000).map(move |n| format!("{stem} ({n}){ext}")))
}

/// The download folder in `user-dirs.dirs` (xdg-user-dirs), if it names
/// one: `XDG_DOWNLOAD_DIR="$HOME/Downloads"`.
pub fn download_dir(user_dirs: &str, home: &Path) -> Option<PathBuf> {
    let value = user_dirs.lines().find_map(|l| {
        let v = l.trim().strip_prefix("XDG_DOWNLOAD_DIR=")?.trim();
        v.strip_prefix('"')?.strip_suffix('"')
    })?;
    match value.strip_prefix("$HOME/") {
        Some(rest) => Some(home.join(rest)),
        None if value.starts_with('/') => Some(PathBuf::from(value)),
        // "$HOME/" alone means there is none.
        None => None,
    }
}

/// `user`'s download folder.
pub fn downloads_of(user: &DesktopUser) -> PathBuf {
    let dirs = std::fs::read_to_string(user.home.join(".config/user-dirs.dirs"));
    dirs.ok()
        .and_then(|t| download_dir(&t, &user.home))
        .unwrap_or_else(|| user.home.join("Downloads"))
}

/// Makes this thread touch files as `user` from now on: the host runs as
/// root, and a link in the user's folder must not lead it anywhere the
/// user could not write. Raw system calls, because glibc's `setgroups`
/// changes all threads (credentials(7), "C library/kernel differences").
/// Leaving file-system uid 0 also drops the capabilities that skip file
/// permissions (capabilities(7)). Nothing to do for a host that is the
/// user already.
pub fn become_user(user: &DesktopUser) -> io::Result<()> {
    // SAFETY: plain system calls on integers; setgroups reads no group.
    unsafe {
        if libc::geteuid() == user.uid {
            return Ok(());
        }
        if libc::syscall(libc::SYS_setgroups, 0usize, std::ptr::null::<libc::gid_t>()) != 0 {
            return Err(io::Error::last_os_error());
        }
        // These two never fail but by keeping the old value, which the
        // second call of each returns.
        libc::syscall(libc::SYS_setfsgid, user.gid);
        libc::syscall(libc::SYS_setfsuid, user.uid);
        let gid = libc::syscall(libc::SYS_setfsgid, u32::MAX);
        let uid = libc::syscall(libc::SYS_setfsuid, u32::MAX);
        if (uid, gid) != (user.uid.into(), user.gid.into()) {
            return Err(io::Error::from(io::ErrorKind::PermissionDenied));
        }
    }
    Ok(())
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
        self.file.write_all_at(data, offset)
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

/// Creates the first of `names` that is not there. For the user alone:
/// what they are sent is nobody else's business.
fn first_free(dir: &Path, names: impl Iterator<Item = String>) -> io::Result<(PathBuf, File)> {
    for name in names {
        let path = dir.join(name);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
        {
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
        std::os::unix::fs::symlink("/tmp", d.join("p/out")).unwrap();
        assert!(write("p/out/a.txt").is_err());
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
    fn the_download_folder_is_the_desktops() {
        let home = Path::new("/home/a");
        let of = |t: &str| download_dir(t, home);
        assert_eq!(
            of("# x\nXDG_DOWNLOAD_DIR=\"$HOME/Heruntergeladen\"\n"),
            Some("/home/a/Heruntergeladen".into())
        );
        assert_eq!(of("XDG_DOWNLOAD_DIR=\"/data/dl\""), Some("/data/dl".into()));
        assert_eq!(of("XDG_DOWNLOAD_DIR=\"dl\""), None);
        assert_eq!(of("XDG_DESKTOP_DIR=\"$HOME/x\""), None);
    }

    #[test]
    fn nothing_is_overwritten_and_nothing_unfinished_stays() {
        let d = dir("place");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("a.txt"), "mine").unwrap();
        // A link to somewhere else is a name that is taken.
        std::os::unix::fs::symlink("/nowhere/x", d.join("a (1).txt")).unwrap();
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

    /// As root (CI's containers), the thread loses root's way around file
    /// permissions, and other threads keep it.
    #[test]
    fn a_thread_can_become_the_user() {
        // SAFETY: no preconditions.
        if unsafe { libc::geteuid() } != 0 {
            eprintln!("skipped: not root");
            return;
        }
        let d = dir("user");
        std::fs::create_dir_all(&d).unwrap();
        let user = DesktopUser {
            uid: 12345,
            gid: 12345,
            name: "x".into(),
            home: d.clone(),
        };
        let at = d.clone();
        std::thread::spawn(move || {
            become_user(&user).unwrap();
            let e = Unfinished::create(&at, "a").unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::PermissionDenied);
        })
        .join()
        .unwrap();
        assert!(Unfinished::create(&d, "a").is_ok());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
