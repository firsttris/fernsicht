//! Windows' clipboard. One thread owns a window nobody sees: Windows tells
//! it when something was copied (`WM_CLIPBOARDUPDATE`), and what the other
//! side copied is put there in its name, so it knows its own again.
//!
//! Text has Windows' line ends here and Linux' on the way. A picture goes
//! as PNG where a program offers that, else from the old `CF_DIB`; it is
//! put there as both.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;
use std::time::Duration;

use windows_sys::Win32::Foundation::{GlobalFree, HANDLE, HWND};
use windows_sys::Win32::System::DataExchange::{
    AddClipboardFormatListener, CloseClipboard, EmptyClipboard, GetClipboardData,
    GetClipboardOwner, IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW,
    SetClipboardData,
};
use windows_sys::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows_sys::Win32::System::Ole::{CF_DIB, CF_UNICODETEXT};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, DispatchMessageW, GetMessageW, HWND_MESSAGE, MSG, PostMessageW,
    WM_APP, WM_CLIPBOARDUPDATE,
};

use crate::transfer::MAX_TEXT;
use crate::{Content, Current, dib};

/// The largest picture that is read, as it lies in memory.
const MAX_BYTES: usize = 256 * 1024 * 1024;
/// The largest that goes across (PNG).
const MAX_PICTURE: usize = 32 * 1024 * 1024;

/// Tells the thread to look at its commands; one that is gone: to end.
const WAKE: u32 = WM_APP;

/// The desktop's clipboard, until dropped.
pub struct Clipboard {
    /// `None` once it is dropped.
    commands: Option<Sender<Content>>,
    changes: Receiver<Content>,
    /// How many [`Self::set`] are on the clipboard.
    taken: Arc<AtomicU32>,
    window: usize,
    thread: Option<JoinHandle<()>>,
}

impl Clipboard {
    /// Only Wayland has sockets to other desktops.
    pub fn at(_socket: &Path, _current: Current) -> Result<Self, String> {
        Err("no Wayland on Windows".into())
    }

    pub fn of_session(current: Current) -> Result<Self, String> {
        let (commands, command_rx) = channel();
        let (change_tx, changes) = channel();
        let (ready_tx, ready) = channel();
        let taken = Arc::new(AtomicU32::new(0));
        let count = taken.clone();
        let thread = std::thread::Builder::new()
            .name("clipboard".into())
            .spawn(move || match window() {
                Err(e) => drop(ready_tx.send(Err(e))),
                Ok(w) => {
                    if current == Current::Report {
                        report(w, &change_tx);
                    }
                    let _ = ready_tx.send(Ok(w as usize));
                    run(w, &command_rx, &change_tx, &count);
                    // SAFETY: this thread's own window.
                    unsafe { DestroyWindow(w) };
                }
            })
            .map_err(|e| e.to_string())?;
        let window = ready
            .recv()
            .map_err(|_| "the clipboard's thread ended".to_owned())??;
        Ok(Self {
            commands: Some(commands),
            changes,
            taken,
            window,
            thread: Some(thread),
        })
    }

    /// Makes `content` the desktop's clipboard.
    pub fn set(&self, content: Content) {
        if let Some(c) = &self.commands
            && c.send(content).is_ok()
        {
            self.wake();
        }
    }

    /// How many of [`Self::set`] are on the clipboard so far: a paste after
    /// that finds the new content.
    pub fn taken(&self) -> u32 {
        self.taken.load(Ordering::Acquire)
    }

    /// What was copied on the desktop (not those [`Self::set`] put there),
    /// the current one first.
    pub fn changes(&self) -> &Receiver<Content> {
        &self.changes
    }

    fn wake(&self) {
        // SAFETY: a message without pointers; a window that is gone is an
        // error that needs no answer.
        unsafe { PostMessageW(self.window as HWND, WAKE, 0, 0) };
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        self.commands = None;
        self.wake();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// A window for messages only, told of every change of the clipboard.
fn window() -> Result<HWND, String> {
    let failed = |what: &str| format!("{what}: {}", std::io::Error::last_os_error());
    // SAFETY: "STATIC" is a class Windows has; the rest are nulls it allows.
    unsafe {
        let w = CreateWindowExW(
            0,
            wide("STATIC").as_ptr(),
            std::ptr::null(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        );
        if w.is_null() {
            return Err(failed("no window for the clipboard"));
        }
        if AddClipboardFormatListener(w) == 0 {
            let e = failed("the clipboard cannot be watched");
            DestroyWindow(w);
            return Err(e);
        }
        Ok(w)
    }
}

fn run(window: HWND, commands: &Receiver<Content>, changes: &Sender<Content>, taken: &AtomicU32) {
    use std::sync::mpsc::TryRecvError;
    // SAFETY: a plain struct for which zeros are valid.
    let mut msg: MSG = unsafe { std::mem::zeroed() };
    // SAFETY: a valid message to fill; it returns 0 or -1 at the end.
    while unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) } > 0 {
        match msg.message {
            WM_CLIPBOARDUPDATE => report(window, changes),
            WAKE => loop {
                match commands.try_recv() {
                    Ok(content) => match put(window, content) {
                        Ok(()) => drop(taken.fetch_add(1, Ordering::Release)),
                        Err(e) => log::info!("clipboard: {e}"),
                    },
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return,
                }
            },
            // SAFETY: the message just received.
            _ => drop(unsafe { DispatchMessageW(&msg) }),
        }
    }
}

/// The clipboard, open until dropped. Another program may have it open for
/// a moment.
struct Open;

impl Open {
    fn by(window: HWND) -> Result<Self, String> {
        for _ in 0..20 {
            // SAFETY: this thread's window; closed in drop.
            if unsafe { OpenClipboard(window) } != 0 {
                return Ok(Self);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Err(format!("in use ({})", std::io::Error::last_os_error()))
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: opened by this thread.
        unsafe { CloseClipboard() };
    }
}

fn png_format() -> u32 {
    // SAFETY: a text that ends with 0; the same name gives the same number.
    unsafe { RegisterClipboardFormatW(wide("PNG").as_ptr()) }
}

/// Hands what was copied to `changes`, unless it is our own.
fn report(window: HWND, changes: &Sender<Content>) {
    // SAFETY: a plain query.
    if unsafe { GetClipboardOwner() } == window {
        return;
    }
    let Ok(open) = Open::by(window) else { return };
    // Text goes first where both are offered, as from Wayland.
    if let Some(text) = data(&open, CF_UNICODETEXT.into()) {
        drop(open);
        let units = text
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| u16::from_ne_bytes(*b));
        let text: Vec<u16> = units.take_while(|&u| u != 0).collect();
        let text = String::from_utf16_lossy(&text).replace("\r\n", "\n");
        if !text.is_empty() && text.len() <= MAX_TEXT {
            let _ = changes.send(Content::Text(text));
        }
        return;
    }
    let png = data(&open, png_format());
    let old = png.is_none().then(|| data(&open, CF_DIB.into())).flatten();
    // Compressing takes its time: not with the clipboard open.
    drop(open);
    // A program may leave more memory than picture, which PNG allows.
    if let Some(png) = png.or_else(|| dib::to_png(&old?))
        && png.len() <= MAX_PICTURE
    {
        let _ = changes.send(Content::Picture(png));
    }
}

/// A copy of what the clipboard holds in `format`.
fn data(_open: &Open, format: u32) -> Option<Vec<u8>> {
    // SAFETY: the clipboard is open; the memory stays its own and is only
    // read while it is locked, as far as it goes.
    unsafe {
        if IsClipboardFormatAvailable(format) == 0 {
            return None;
        }
        let memory = GetClipboardData(format);
        if memory.is_null() {
            return None;
        }
        let size = GlobalSize(memory);
        let start = GlobalLock(memory).cast::<u8>();
        if start.is_null() {
            return None;
        }
        let bytes = (size <= MAX_BYTES).then(|| std::slice::from_raw_parts(start, size).to_vec());
        GlobalUnlock(memory);
        bytes
    }
}

/// Puts `content` on the clipboard in the name of `window`.
fn put(window: HWND, content: Content) -> Result<(), String> {
    let formats = match content {
        Content::Text(text) => {
            let text = text.replace("\r\n", "\n").replace('\n', "\r\n");
            let bytes = wide(&text).iter().flat_map(|u| u.to_ne_bytes()).collect();
            vec![(u32::from(CF_UNICODETEXT), bytes)]
        }
        Content::Picture(png) => {
            let old = dib::from_png(&png).map(|d| (u32::from(CF_DIB), d));
            [(png_format(), png)].into_iter().chain(old).collect()
        }
    };
    let _open = Open::by(window)?;
    // SAFETY: the clipboard is open.
    if unsafe { EmptyClipboard() } == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    for (format, bytes) in formats {
        hand_over(format, &bytes)?;
    }
    Ok(())
}

/// Gives the open clipboard a copy of `bytes`.
fn hand_over(format: u32, bytes: &[u8]) -> Result<(), String> {
    let failed = || Err(std::io::Error::last_os_error().to_string());
    // SAFETY: memory of that size, written while locked; the clipboard owns
    // it once it took it, else it is freed.
    unsafe {
        let memory: HANDLE = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1));
        if memory.is_null() {
            return failed();
        }
        let start = GlobalLock(memory).cast::<u8>();
        if !start.is_null() {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), start, bytes.len());
            GlobalUnlock(memory);
            if !SetClipboardData(format, memory).is_null() {
                return Ok(());
            }
        }
        let e = failed();
        GlobalFree(memory);
        e
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WAIT: Duration = Duration::from_secs(10);

    /// Two of them are like two programs. One test: they share one
    /// clipboard.
    #[test]
    fn what_one_program_copies_the_other_gets() {
        let a = Clipboard::of_session(Current::Skip).unwrap();
        let b = Clipboard::of_session(Current::Skip).unwrap();
        a.set("zwei\nZeilen, ü 😀".into());
        assert_eq!(
            b.changes().recv_timeout(WAIT),
            Ok("zwei\nZeilen, ü 😀".into())
        );
        assert_eq!(a.taken(), 1);
        // A picture, the second way round.
        let mut png = Vec::new();
        let mut e = png::Encoder::new(&mut png, 2, 1);
        e.set_color(png::ColorType::Rgb);
        let mut w = e.write_header().unwrap();
        w.write_image_data(&[1, 2, 3, 4, 5, 6]).unwrap();
        w.finish().unwrap();
        b.set(Content::Picture(png.clone()));
        match a.changes().recv_timeout(WAIT) {
            Ok(Content::Picture(got)) => assert!(got.starts_with(&png)),
            other => panic!("{other:?}"),
        }
        // Its own never comes back, and one opened later gets what is there.
        assert!(b.changes().try_recv().is_err());
        a.set("zuletzt".into());
        assert_eq!(b.changes().recv_timeout(WAIT), Ok("zuletzt".into()));
        let c = Clipboard::of_session(Current::Report).unwrap();
        assert_eq!(c.changes().recv_timeout(WAIT), Ok("zuletzt".into()));
        assert!(a.changes().try_recv().is_err());
    }
}
