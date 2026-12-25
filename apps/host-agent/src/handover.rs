//! An open file from one process to another over a Unix socket
//! (`SCM_RIGHTS`, unix(7)): the caller opens it with its own rights and in
//! its own view of the file system. The host as a service has another one
//! (`PrivateTmp=`), and would have to know all the caller's groups.

use std::fs::File;
use std::io;
use std::mem::size_of;
use std::os::fd::{AsRawFd, FromRawFd, RawFd};
use std::os::unix::net::UnixStream;

/// Room for a control message with one descriptor, aligned for its header
/// (`CMSG_SPACE(4)` is 24 bytes on 64 bit).
type Control = [u64; 4];

fn message(io: &mut libc::iovec, control: &mut Control) -> libc::msghdr {
    // SAFETY: all zeros is a valid msghdr.
    let mut m: libc::msghdr = unsafe { std::mem::zeroed() };
    m.msg_iov = io;
    m.msg_iovlen = 1;
    m.msg_control = control.as_mut_ptr().cast();
    m.msg_controllen = size_of::<Control>() as _;
    m
}

/// Sends `data` and `file`; how much of the data went.
pub(crate) fn send(stream: &UnixStream, data: &[u8], file: &File) -> io::Result<usize> {
    let mut io = libc::iovec {
        iov_base: data.as_ptr().cast_mut().cast(),
        iov_len: data.len(),
    };
    let mut control = Control::default();
    let mut m = message(&mut io, &mut control);
    const FD: u32 = size_of::<RawFd>() as u32;
    // SAFETY: the control buffer is aligned and holds CMSG_SPACE(FD), so
    // the first header and its data lie in it; sendmsg reads both buffers,
    // which outlive the call.
    let n = unsafe {
        m.msg_controllen = libc::CMSG_SPACE(FD) as _;
        let c = libc::CMSG_FIRSTHDR(&m);
        (*c).cmsg_level = libc::SOL_SOCKET;
        (*c).cmsg_type = libc::SCM_RIGHTS;
        (*c).cmsg_len = libc::CMSG_LEN(FD) as _;
        libc::CMSG_DATA(c)
            .cast::<RawFd>()
            .write_unaligned(file.as_raw_fd());
        libc::sendmsg(stream.as_raw_fd(), &m, libc::MSG_NOSIGNAL)
    };
    usize::try_from(n).map_err(|_| io::Error::last_os_error())
}

/// Reads into `buf`, and takes the file that came along. The kernel closes
/// those there was no room for.
pub(crate) fn receive(stream: &UnixStream, buf: &mut [u8]) -> io::Result<(usize, Option<File>)> {
    let mut io = libc::iovec {
        iov_base: buf.as_mut_ptr().cast(),
        iov_len: buf.len(),
    };
    let mut control = Control::default();
    let mut m = message(&mut io, &mut control);
    // SAFETY: recvmsg writes within the two buffers, which outlive it.
    let n = unsafe { libc::recvmsg(stream.as_raw_fd(), &mut m, libc::MSG_CMSG_CLOEXEC) };
    let n = usize::try_from(n).map_err(|_| io::Error::last_os_error())?;
    let mut files = Vec::new();
    // SAFETY: the kernel filled in `msg_controllen`; the headers it wrote
    // are walked with its macros, and each descriptor in them is new and
    // ours alone.
    unsafe {
        let mut c = libc::CMSG_FIRSTHDR(&m);
        while !c.is_null() {
            if (*c).cmsg_level == libc::SOL_SOCKET && (*c).cmsg_type == libc::SCM_RIGHTS {
                let bytes = (*c).cmsg_len as usize - libc::CMSG_LEN(0) as usize;
                let fds = libc::CMSG_DATA(c).cast::<RawFd>();
                files.extend(
                    (0..bytes / size_of::<RawFd>())
                        .map(|i| File::from_raw_fd(fds.add(i).read_unaligned())),
                );
            }
            c = libc::CMSG_NXTHDR(&m, c);
        }
    }
    Ok((n, files.pop()))
}
