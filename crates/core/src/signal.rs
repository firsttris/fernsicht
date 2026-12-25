//! Ending a program cleanly on SIGINT and SIGTERM (Ctrl+C, `systemctl
//! stop`): the signals set a stop flag the program's loop watches, so its
//! destructors run (keys released, GPU clocks restored, Bye sent).

use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Turns SIGINT and SIGTERM into `stop`. A second signal ends the process
/// at once, for a loop that hangs. Call it before starting other threads:
/// they inherit the blocked signals, and only the waiting thread takes
/// them (processes started later get a clean mask from `std::process`).
#[cfg(target_os = "linux")]
pub fn stop_on_signals(stop: Arc<AtomicBool>) -> io::Result<()> {
    // SAFETY: the set is initialised by sigemptyset before use; the
    // functions only read and write the set we own.
    let set = unsafe {
        let mut set = std::mem::MaybeUninit::<libc::sigset_t>::uninit();
        libc::sigemptyset(set.as_mut_ptr());
        libc::sigaddset(set.as_mut_ptr(), libc::SIGINT);
        libc::sigaddset(set.as_mut_ptr(), libc::SIGTERM);
        set.assume_init()
    };
    // SAFETY: a valid set; the old mask is not needed.
    let rc = unsafe { libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut()) };
    if rc != 0 {
        return Err(io::Error::from_raw_os_error(rc));
    }
    std::thread::Builder::new()
        .name("signals".into())
        .spawn(move || {
            loop {
                let mut sig = 0;
                // SAFETY: a valid set of blocked signals and an out-int.
                if unsafe { libc::sigwait(&set, &mut sig) } != 0 {
                    continue;
                }
                if stop.swap(true, Ordering::AcqRel) {
                    std::process::exit(128 + sig);
                }
                log::info!("signal {sig}: stopping");
            }
        })?;
    Ok(())
}

/// Turns Ctrl+C, Ctrl+Break and the closing of the console into `stop`. A
/// second one ends the process at once. Windows ends it five seconds after
/// the console was closed, whatever this says.
#[cfg(windows)]
pub fn stop_on_signals(stop: Arc<AtomicBool>) -> io::Result<()> {
    use std::sync::OnceLock;
    use windows_sys::Win32::System::Console::{CTRL_CLOSE_EVENT, SetConsoleCtrlHandler};
    static STOP: OnceLock<Arc<AtomicBool>> = OnceLock::new();
    // Called on a thread of its own (HandlerRoutine).
    unsafe extern "system" fn handler(event: u32) -> i32 {
        let again = STOP.get().is_none_or(|s| s.swap(true, Ordering::AcqRel));
        if !again && event == CTRL_CLOSE_EVENT {
            // The process ends when this returns: leave the loop its time.
            std::thread::sleep(std::time::Duration::from_secs(5));
        }
        // 0: not handled, the default handler ends the process.
        i32::from(!again)
    }
    if STOP.set(stop).is_err() {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    // SAFETY: a handler that lives as long as the program.
    match unsafe { SetConsoleCtrlHandler(Some(handler), 1) } {
        0 => Err(io::Error::last_os_error()),
        _ => Ok(()),
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
pub fn stop_on_signals(_stop: Arc<AtomicBool>) -> io::Result<()> {
    Ok(())
}
