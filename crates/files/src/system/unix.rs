//! What the transfer needs of Linux: the desktop user's download folder,
//! written as them, and files read and written at an offset.

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::fd::FromRawFd;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use fernsicht_core::desktop::DesktopUser;

/// The download folder of the user at the desktop; from now on this thread
/// touches files as them.
pub fn downloads() -> io::Result<PathBuf> {
    let user = fernsicht_core::desktop::desktop_user()
        .ok_or_else(|| io::Error::other("nobody is logged in at the desktop"))?;
    become_user(&user)?;
    Ok(downloads_of(&user))
}

/// The download folder in `user-dirs.dirs` (xdg-user-dirs), if it names
/// one: `XDG_DOWNLOAD_DIR="$HOME/Downloads"`.
fn download_dir(user_dirs: &str, home: &Path) -> Option<PathBuf> {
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
fn downloads_of(user: &DesktopUser) -> PathBuf {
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
fn become_user(user: &DesktopUser) -> io::Result<()> {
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

/// `name` as this system takes it.
pub fn allowed(name: String) -> String {
    name
}

/// Creates `path`, which must not be there, for the user alone: what they
/// are sent is nobody else's business.
pub fn create_new(path: &Path) -> io::Result<File> {
    let mut new = OpenOptions::new();
    new.write(true).create_new(true).mode(0o600).open(path)
}

pub fn write_at(file: &File, data: &[u8], offset: u64) -> io::Result<()> {
    file.write_all_at(data, offset)
}

pub fn read_at(file: &File, data: &mut [u8], offset: u64) -> io::Result<()> {
    file.read_exact_at(data, offset)
}

/// The path in a `file://` URL, its percent-encoding undone.
pub fn url_path(decoded: Vec<u8>) -> PathBuf {
    OsString::from_vec(decoded).into()
}

/// Bytes as an open file without a name.
pub fn in_memory(bytes: &[u8]) -> io::Result<File> {
    // SAFETY: a plain system call with a constant name; what it returns is
    // a new descriptor nobody else owns.
    let mut file = unsafe {
        let fd = libc::memfd_create(c"fernsicht-picture".as_ptr(), libc::MFD_CLOEXEC);
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        File::from_raw_fd(fd)
    };
    file.write_all(bytes)?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use crate::place::Unfinished;

    use super::*;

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

    /// As root (CI's containers), the thread loses root's way around file
    /// permissions, and other threads keep it.
    #[test]
    fn a_thread_can_become_the_user() {
        // SAFETY: no preconditions.
        if unsafe { libc::geteuid() } != 0 {
            eprintln!("skipped: not root");
            return;
        }
        let d = std::env::temp_dir().join(format!("fs-user-{}", std::process::id()));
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
