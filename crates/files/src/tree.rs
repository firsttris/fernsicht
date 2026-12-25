//! What a dropped path stands for: the file itself, or every file in the
//! folder, each with its way there from the folder on.

use std::collections::VecDeque;
use std::io;
use std::path::{Path, PathBuf};

/// A file to send: where it is, and its name for the other side.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub path: PathBuf,
    /// `a.txt`, or `Photos/2024/a.jpg` in a folder.
    pub name: String,
}

/// The files at `path`, found while they are asked for: a large folder is
/// not read in one go. An error stands for a folder that cannot be read.
/// Links in a folder are left out: they may lead anywhere, or in a circle.
pub fn files_at(path: &Path) -> impl Iterator<Item = Result<Found, (Found, io::Error)>> + use<> {
    let first = Found {
        path: path.to_owned(),
        name: last_name(path),
    };
    // Folders first come first; within one, by name.
    let mut ahead: VecDeque<(Found, bool)> = VecDeque::from([(first, path.is_dir())]);
    std::iter::from_fn(move || {
        loop {
            let (found, folder) = ahead.pop_front()?;
            if !folder {
                return Some(Ok(found));
            }
            match inside(&found) {
                Ok(more) => {
                    for m in more.into_iter().rev() {
                        ahead.push_front(m);
                    }
                }
                Err(e) => return Some(Err((found, e))),
            }
        }
    })
}

fn last_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

/// The files and folders in `folder`, and which are folders.
fn inside(folder: &Found) -> io::Result<Vec<(Found, bool)>> {
    let mut all = Vec::new();
    for entry in std::fs::read_dir(&folder.path)? {
        let entry = entry?;
        // Of the entry itself, not of what a link leads to.
        let kind = entry.file_type()?;
        if kind.is_file() || kind.is_dir() {
            let name = format!("{}/{}", folder.name, entry.file_name().to_string_lossy());
            let path = entry.path();
            all.push((Found { path, name }, kind.is_dir()));
        }
    }
    all.sort_by(|a, b| a.0.name.cmp(&b.0.name));
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_its_files_with_their_way_there() {
        let d = std::env::temp_dir().join(format!("fs-tree-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("Photos/2024/empty")).unwrap();
        for f in ["Photos/b.txt", "Photos/2024/a.jpg", "Photos/.hidden"] {
            std::fs::write(d.join(f), f).unwrap();
        }
        // In a circle, and out of the folder.
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&d, d.join("Photos/circle")).unwrap();
            std::os::unix::fs::symlink("/etc/passwd", d.join("Photos/passwd")).unwrap();
        }
        let names =
            |p: &str| -> Vec<String> { files_at(&d.join(p)).map(|f| f.unwrap().name).collect() };
        assert_eq!(
            names("Photos"),
            ["Photos/.hidden", "Photos/2024/a.jpg", "Photos/b.txt"]
        );
        assert_eq!(names("Photos/b.txt"), ["b.txt"]);
        assert!(names("Photos/2024/empty").is_empty());
        // Opening it says that it is not there.
        assert_eq!(names("gone"), ["gone"]);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
