//! What a system names a piece of GPU memory by that another API or process
//! may use: a file descriptor on Linux, a handle on Windows (where nothing
//! here hands one out yet; the types stay, so that pictures look alike).

#[cfg(not(windows))]
pub use std::os::fd::{BorrowedFd as HandleRef, OwnedFd as Handle};
#[cfg(windows)]
pub use std::os::windows::io::{BorrowedHandle as HandleRef, OwnedHandle as Handle};

/// Takes over the descriptor Vulkan handed out.
///
/// # Safety
/// It is open and nobody else's.
#[cfg(not(windows))]
pub unsafe fn from_raw(fd: i32) -> Handle {
    // SAFETY: as the caller promises.
    unsafe { std::os::fd::FromRawFd::from_raw_fd(fd) }
}

/// Vulkan has no file descriptors on Windows, so nothing gets here.
///
/// # Safety
/// As on Linux.
#[cfg(windows)]
pub unsafe fn from_raw(fd: i32) -> Handle {
    // SAFETY: as the caller promises.
    unsafe { std::os::windows::io::FromRawHandle::from_raw_handle(fd as usize as _) }
}

/// The descriptor, for as long as `handle` lives.
#[cfg(not(windows))]
pub fn raw(handle: &Handle) -> i32 {
    std::os::fd::AsRawFd::as_raw_fd(handle)
}

/// None that Vulkan would take.
#[cfg(windows)]
pub fn raw(_handle: &Handle) -> i32 {
    -1
}

/// Gives the descriptor away, to Vulkan.
#[cfg(not(windows))]
pub fn into_raw(handle: Handle) -> i32 {
    std::os::fd::IntoRawFd::into_raw_fd(handle)
}

/// None that Vulkan would take.
#[cfg(windows)]
pub fn into_raw(_handle: Handle) -> i32 {
    -1
}
