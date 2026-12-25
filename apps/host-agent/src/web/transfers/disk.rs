//! The threads that write a browser's files and read the host's.

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, bounded, unbounded};
use fernsicht_files::place::{self, Folder, Unfinished};

use super::{Message, PIECE, Transfer, TransferEnd, TransferKind};

/// Pieces that may wait for the disk: 32 MiB.
const TO_DISK: usize = 2048;
/// The most a file takes where the path is not measured, bytes per second.
const MOST: f64 = 30e6;

/// What the thread that writes gets.
pub(super) enum ToDisk {
    Begin(String),
    Piece(Vec<u8>),
    Whole,
    Cancel,
}

/// The thread that writes the browser's files, as the user at the desktop.
pub(super) fn keeper(to: Folder) -> Option<(Sender<ToDisk>, Receiver<TransferEnd>)> {
    let (tx, rx) = bounded(TO_DISK);
    let (ended, ends) = unbounded();
    std::thread::Builder::new()
        .name("web-files-in".into())
        .spawn(move || write_files(&rx, &to, &ended))
        .map_err(|e| log::warn!("files: {e}"))
        .ok()?;
    Some((tx, ends))
}

fn write_files(rx: &Receiver<ToDisk>, to: &Folder, ended: &Sender<TransferEnd>) {
    let mut now: Option<(Unfinished, u64)> = None;
    let failed = |e: std::io::Error| {
        log::warn!("files: the browser's file cannot be written: {e}");
        let _ = ended.send(TransferEnd::Failed);
    };
    for m in rx {
        match m {
            ToDisk::Begin(name) => {
                now = place::folder(to)
                    .and_then(|dir| Unfinished::create(&dir, &name))
                    .map_err(failed)
                    .ok()
                    .map(|f| (f, 0));
            }
            ToDisk::Piece(data) => {
                if let Some((f, at)) = &mut now {
                    match f.write(&data, *at) {
                        Ok(()) => *at += data.len() as u64,
                        Err(e) => {
                            now = None;
                            failed(e);
                        }
                    }
                }
            }
            ToDisk::Whole => match now.take().map(|(f, _)| f.finish()) {
                Some(Ok(path)) => {
                    log::info!("files: {} arrived from the browser", path.display());
                    let _ = ended.send(TransferEnd::Done);
                }
                Some(Err(e)) => failed(e),
                None => {}
            },
            ToDisk::Cancel => now = None,
        }
    }
}

/// Reads the files for the browser one after the other, no faster than
/// `most` says. Ends with the session.
pub(super) fn read_files(
    rx: &Receiver<(PathBuf, File)>,
    tx: &Sender<Message>,
    most: &dyn Fn() -> f64,
) {
    for (path, file) in rx {
        if let Err(e) = read_file(&path, file, tx, most) {
            log::warn!("files: {} did not get across: {e}", path.display());
            if tx.send(Message::Text(Transfer::Cancel)).is_err() {
                return;
            }
        }
    }
}

fn read_file(
    path: &Path,
    file: File,
    tx: &Sender<Message>,
    most: &dyn Fn() -> f64,
) -> std::io::Result<()> {
    let gone = |_| std::io::Error::other("the session ended");
    let about = file.metadata()?;
    if !about.is_file() {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    let size = about.len();
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    tx.send(Message::Text(Transfer::Begin {
        kind: TransferKind::File,
        name: name.into_owned(),
        size,
    }))
    .map_err(gone)?;
    let mut file = file.take(size);
    let (mut left, mut due) = (size, Instant::now());
    while left > 0 {
        let mut piece = vec![0; PIECE.min(left as usize)];
        file.read_exact(&mut piece)?;
        left -= piece.len() as u64;
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        // What was missed is not caught up on.
        due = due.max(Instant::now()) + pause(piece.len(), most());
        tx.send(Message::Piece(piece)).map_err(gone)?;
    }
    log::info!("files: {} sent to the browser", path.display());
    Ok(())
}

/// How long `bytes` take at `most` bytes per second.
fn pause(bytes: usize, most: f64) -> Duration {
    Duration::from_secs_f64(bytes as f64 / most.clamp(1e4, MOST))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hosts_files_leave_in_pieces_at_their_pace() {
        let path = std::env::temp_dir().join(format!("fs-web-out-{}", std::process::id()));
        std::fs::write(&path, vec![7; PIECE + 1]).unwrap();
        let (tx, rx) = unbounded();
        read_file(&path, File::open(&path).unwrap(), &tx, &|| f64::INFINITY).unwrap();
        let sizes: Vec<u64> = (rx.try_iter())
            .map(|m| match m {
                Message::Text(Transfer::Begin { size, .. }) => size,
                Message::Piece(p) => p.len() as u64,
                Message::Text(_) => panic!(),
            })
            .collect();
        assert_eq!(sizes, [PIECE as u64 + 1, PIECE as u64, 1]);
        assert_eq!(pause(1_000, 1e6), Duration::from_millis(1));
        assert_eq!(pause(30_000, f64::INFINITY), Duration::from_millis(1));
        std::fs::remove_file(&path).unwrap();
    }
}
