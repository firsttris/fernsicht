//! What the transfer needs of Windows: the user's download folder, names it
//! takes, and files read and written at an offset.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::windows::ffi::OsStringExt;
use std::os::windows::fs::{FileExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_TEMPORARY, FILE_FLAG_DELETE_ON_CLOSE,
};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::UI::Shell::{FOLDERID_Downloads, SHGetKnownFolderPath};

/// The user's download folder, wherever they moved it.
pub fn downloads() -> io::Result<PathBuf> {
    let mut text = std::ptr::null_mut();
    // SAFETY: a constant id and an out-pointer; the text it hands out ends
    // with 0 and is freed below, also after an error (as documented).
    unsafe {
        let hr = SHGetKnownFolderPath(&FOLDERID_Downloads, 0, std::ptr::null_mut(), &mut text);
        let path = (hr >= 0 && !text.is_null()).then(|| {
            let len = (0..).take_while(|&i| *text.add(i) != 0).count();
            std::ffi::OsString::from_wide(std::slice::from_raw_parts(text, len))
        });
        CoTaskMemFree(text.cast());
        path.map(PathBuf::from)
            .ok_or_else(|| io::Error::other("no download folder"))
    }
}

/// `name` as Windows takes it.
pub fn allowed(name: String) -> String {
    crate::place::windows_name(&name)
}

/// Creates `path`, which must not be there. The user's folders are theirs
/// alone, and what is made in them inherits that.
pub fn create_new(path: &Path) -> io::Result<File> {
    OpenOptions::new().write(true).create_new(true).open(path)
}

pub fn write_at(file: &File, mut data: &[u8], mut offset: u64) -> io::Result<()> {
    while !data.is_empty() {
        match file.seek_write(data, offset)? {
            0 => return Err(io::ErrorKind::WriteZero.into()),
            n => (data, offset) = (&data[n..], offset + n as u64),
        }
    }
    Ok(())
}

pub fn read_at(file: &File, mut data: &mut [u8], mut offset: u64) -> io::Result<()> {
    while !data.is_empty() {
        match file.seek_read(data, offset)? {
            0 => return Err(io::ErrorKind::UnexpectedEof.into()),
            n => (data, offset) = (&mut data[n..], offset + n as u64),
        }
    }
    Ok(())
}

/// The path in a `file://` URL (`/C:/Users/a/x.txt`), its percent-encoding
/// undone.
pub fn url_path(decoded: Vec<u8>) -> PathBuf {
    let text = String::from_utf8_lossy(&decoded).into_owned();
    match text.as_bytes() {
        [b'/', drive, b':', ..] if drive.is_ascii_alphabetic() => text[1..].into(),
        _ => text.into(),
    }
}

/// Bytes as an open file that is gone once it is closed; Windows keeps a
/// temporary one in memory where it can.
pub fn in_memory(bytes: &[u8]) -> io::Result<File> {
    static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let name = format!("fernsicht-picture-{}-{n}.tmp", std::process::id());
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .attributes(FILE_ATTRIBUTE_TEMPORARY)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
        .open(std::env::temp_dir().join(name))?;
    file.write_all(bytes)?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_download_folder_is_the_users() {
        assert!(downloads().unwrap().is_absolute());
    }

    #[test]
    fn a_url_with_a_drive_is_a_path() {
        let path = |s: &str| url_path(s.into());
        assert_eq!(path("/C:/Users/a/x.txt"), PathBuf::from("C:/Users/a/x.txt"));
        assert_eq!(path("/share/x"), PathBuf::from("/share/x"));
    }

    #[test]
    fn bytes_are_read_back_from_anywhere() {
        let f = in_memory(b"hello").unwrap();
        let mut end = [0; 3];
        read_at(&f, &mut end, 2).unwrap();
        assert_eq!(&end, b"llo");
        assert!(read_at(&f, &mut end, 3).is_err());
    }
}
