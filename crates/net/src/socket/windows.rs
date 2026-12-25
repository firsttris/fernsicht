//! Windows' sockets, for the client: runs of datagrams in one receive (URO)
//! and congestion marks, both through `WSARecvMsg`; what goes out, goes one
//! by one. Checked against quinn-udp's `src/windows.rs`.
//!
//! Windows takes the TOS byte and ignores it (only qWAVE marks packets), so
//! input and sound carry no DSCP.

use std::ffi::c_void;
use std::io;
use std::net::{SocketAddr, UdpSocket};
use std::os::windows::io::AsRawSocket;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use socket2::Socket;
use windows_sys::Win32::Networking::WinSock as ws;

use super::{BUFFER_BYTES, CE, Dscp, Marking, Received, local_for};

fn raw(socket: &impl AsRawSocket) -> ws::SOCKET {
    socket.as_raw_socket() as ws::SOCKET
}

fn done(rc: i32) -> io::Result<()> {
    match rc {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

fn set(socket: &UdpSocket, level: i32, option: i32, value: u32) -> io::Result<()> {
    // SAFETY: setsockopt reads a DWORD from a valid pointer.
    done(unsafe {
        ws::setsockopt(
            raw(socket),
            level,
            option,
            (&raw const value).cast(),
            size_of::<u32>() as i32,
        )
    })
}

/// Marks what `socket` sends, where Windows is set up to.
pub fn set_dscp(socket: &UdpSocket, dscp: Dscp) -> io::Result<()> {
    match socket.local_addr()? {
        SocketAddr::V4(_) => set(socket, ws::IPPROTO_IP, ws::IP_TOS, dscp.tos().into()),
        SocketAddr::V6(_) => Ok(()),
    }
}

/// Sends one datagram; Windows has no marking for a single one.
pub fn send_marked(
    socket: &UdpSocket,
    to: SocketAddr,
    buf: &[u8],
    _mark: impl Into<Marking>,
) -> io::Result<usize> {
    // A connected socket takes no address here (WSAEISCONN).
    match socket.peer_addr() {
        Ok(peer) if peer == to => socket.send(buf),
        _ => socket.send_to(buf, to),
    }
}

/// Lets Windows hand over runs of equal datagrams from one sender in one
/// buffer (URO, Windows 10 2004). `false` where it cannot. Not on ARM,
/// where the sizes it reported were wrong (quinn issue 2041).
pub fn enable_gro(socket: &UdpSocket) -> bool {
    cfg!(target_arch = "x86_64")
        && receive_message().is_some()
        && set(
            socket,
            ws::IPPROTO_UDP,
            ws::UDP_RECV_MAX_COALESCED_SIZE,
            u16::MAX.into(),
        )
        .is_ok()
}

/// Lets [`recv_segments`] report the datagrams' ECN bits. `false` where
/// Windows refuses.
pub fn enable_ecn_reports(socket: &UdpSocket) -> bool {
    receive_message().is_some()
        && match socket.local_addr() {
            Ok(SocketAddr::V4(_)) => set(socket, ws::IPPROTO_IP, ws::IP_RECVECN, 1),
            Ok(SocketAddr::V6(_)) => set(socket, ws::IPPROTO_IPV6, ws::IPV6_RECVECN, 1),
            Err(e) => Err(e),
        }
        .is_ok()
}

type ReceiveMessage = unsafe extern "system" fn(
    ws::SOCKET,
    *mut ws::WSAMSG,
    *mut u32,
    *mut windows_sys::Win32::System::IO::OVERLAPPED,
    ws::LPWSAOVERLAPPED_COMPLETION_ROUTINE,
) -> i32;

/// `WSARecvMsg`, which is no export but an extension a socket is asked for.
fn receive_message() -> Option<ReceiveMessage> {
    static FOUND: OnceLock<Option<ReceiveMessage>> = OnceLock::new();
    *FOUND.get_or_init(|| {
        let socket = UdpSocket::bind("127.0.0.1:0").ok()?;
        let guid = ws::WSAID_WSARECVMSG;
        let mut found: Option<ReceiveMessage> = None;
        let mut len = 0;
        // SAFETY: the GUID and the pointer are alive for the call and of the
        // sizes given; NULL is `None`.
        let rc = unsafe {
            ws::WSAIoctl(
                raw(&socket),
                ws::SIO_GET_EXTENSION_FUNCTION_POINTER,
                (&raw const guid).cast(),
                size_of_val(&guid) as u32,
                (&raw mut found).cast(),
                size_of_val(&found) as u32,
                &mut len,
                std::ptr::null_mut(),
                None,
            )
        };
        (rc == 0).then_some(found).flatten()
    })
}

/// Receives into `buf`: one datagram, or with [`enable_gro`] a run of them
/// of one size (the last may be shorter). `buf` should hold 64 KiB.
pub fn recv_segments(socket: &UdpSocket, buf: &mut [u8]) -> io::Result<Received> {
    let got = match receive_message() {
        Some(receive) => receive_with(receive, socket, buf),
        None => socket.recv(buf).map(|len| Received {
            len,
            size: len,
            ce: false,
        }),
    };
    // The ICMP answer that nobody listens there: "reset" here, "refused"
    // to everybody else (WSARecv: "on a UDP-datagram socket this error
    // indicates a previous send operation resulted in an ICMP Port
    // Unreachable message").
    got.map_err(|e| match e.kind() {
        io::ErrorKind::ConnectionReset => io::ErrorKind::ConnectionRefused.into(),
        _ => e,
    })
}

/// [`recv_segments`], but waits `wait` at most (`WouldBlock` then). Windows
/// polls in whole milliseconds, so it may be one longer. It counts them in
/// ticks of its clock and may wake within the last one, a little early:
/// what is left is waited for as well.
pub fn recv_within(socket: &UdpSocket, buf: &mut [u8], wait: Duration) -> io::Result<Received> {
    // Two readings of the clock (some 20 ns each) per call beside the system call.
    let began = Instant::now();
    let mut fd = ws::WSAPOLLFD {
        fd: raw(socket),
        events: ws::POLLRDNORM,
        revents: 0,
    };
    loop {
        let left = wait.saturating_sub(began.elapsed());
        let ms = left.as_micros().div_ceil(1000).min(i32::MAX as u128) as i32;
        // SAFETY: one WSAPOLLFD, alive for the call.
        match unsafe { ws::WSAPoll(&mut fd, 1, ms) } {
            0 if began.elapsed() < wait => {}
            0 => return Err(io::ErrorKind::WouldBlock.into()),
            n if n < 0 => return Err(io::Error::last_os_error()),
            _ => return recv_segments(socket, buf),
        }
    }
}

/// `size` rounded up to where the next part of a control buffer starts
/// (`WSA_CMSGDATA_ALIGN`, `WSA_CMSGHDR_ALIGN`).
const fn aligned(size: usize) -> usize {
    size.next_multiple_of(align_of::<ws::CMSGHDR>())
}

fn receive_with(
    receive: ReceiveMessage,
    socket: &UdpSocket,
    buf: &mut [u8],
) -> io::Result<Received> {
    #[repr(C, align(8))]
    struct Control([u8; 128]);
    let mut control = Control([0; 128]);
    let mut data = ws::WSABUF {
        len: buf.len().min(u32::MAX as usize) as u32,
        buf: buf.as_mut_ptr(),
    };
    // Windows wants the sender's address taken, even where it is known.
    // SAFETY: a plain struct for which zeros are valid.
    let mut from: ws::SOCKADDR_INET = unsafe { std::mem::zeroed() };
    let mut msg = ws::WSAMSG {
        name: (&raw mut from).cast(),
        namelen: size_of::<ws::SOCKADDR_INET>() as i32,
        lpBuffers: &mut data,
        dwBufferCount: 1,
        Control: ws::WSABUF {
            len: control.0.len() as u32,
            buf: control.0.as_mut_ptr(),
        },
        dwFlags: 0,
    };
    let mut len = 0u32;
    // SAFETY: all buffers live for the (blocking) call.
    done(unsafe { receive(raw(socket), &mut msg, &mut len, std::ptr::null_mut(), None) })?;
    let len = len as usize;
    let used = (msg.Control.len as usize).min(control.0.len());
    let mut got = Received {
        len,
        size: len,
        ce: false,
    };
    for (level, kind, value) in messages(&control.0[..used]) {
        match (level, kind) {
            (ws::IPPROTO_UDP, kind) if kind == ws::UDP_COALESCED_INFO as i32 => {
                got.size = (value as usize).clamp(1, len.max(1));
            }
            (ws::IPPROTO_IP, ws::IP_ECN) | (ws::IPPROTO_IPV6, ws::IPV6_ECN) => {
                got.ce = value & 0b11 == u32::from(CE);
            }
            _ => {}
        }
    }
    Ok(got)
}

/// Level, type and value of the control messages in `control` (all we ask
/// for are four bytes long).
fn messages(control: &[u8]) -> impl Iterator<Item = (i32, i32, u32)> + '_ {
    const HEADER: usize = size_of::<ws::CMSGHDR>();
    let mut rest = control;
    std::iter::from_fn(move || {
        let header = rest.get(..HEADER)?;
        // SAFETY: HEADER bytes, read wherever they lie.
        let header: ws::CMSGHDR = unsafe { std::ptr::read_unaligned(header.as_ptr().cast()) };
        let value = rest.get(aligned(HEADER)..aligned(HEADER) + 4)?;
        let value = u32::from_ne_bytes(value.try_into().ok()?);
        let next = aligned(header.cmsg_len.max(HEADER)).min(rest.len());
        rest = &rest[next..];
        Some((header.cmsg_level, header.cmsg_type, value))
    })
}

/// The path MTU towards `peer` as the routing table knows it: a socket
/// connected to it is asked; nothing is sent.
pub fn path_mtu(peer: SocketAddr) -> Option<usize> {
    let socket = UdpSocket::bind(local_for(&peer)).ok()?;
    socket.connect(peer).ok()?;
    let (level, option) = match peer {
        SocketAddr::V4(_) => (ws::IPPROTO_IP, ws::IP_MTU),
        SocketAddr::V6(_) => (ws::IPPROTO_IPV6, ws::IPV6_MTU),
    };
    let mut mtu = 0u32;
    let mut len = size_of::<u32>() as i32;
    // SAFETY: getsockopt writes a DWORD into a valid pointer.
    let rc = unsafe {
        ws::getsockopt(
            raw(&socket),
            level,
            option,
            (&raw mut mtu).cast::<c_void>().cast(),
            &mut len,
        )
    };
    (rc == 0 && mtu > 0).then_some(mtu as usize)
}

/// Gives `socket` buffers of [`BUFFER_BYTES`]; Windows has no limit there.
pub(super) fn grow_buffers(socket: &Socket) {
    let _ = socket.set_recv_buffer_size(BUFFER_BYTES);
    let _ = socket.set_send_buffer_size(BUFFER_BYTES);
}

#[cfg(test)]
mod tests {
    use super::super::bind_udp;
    use super::*;

    #[test]
    fn control_messages_are_read_one_after_the_other() {
        let message = |level: i32, kind: i32, value: u32| {
            let header = ws::CMSGHDR {
                cmsg_len: aligned(size_of::<ws::CMSGHDR>()) + 4,
                cmsg_level: level,
                cmsg_type: kind,
            };
            let mut bytes = vec![0u8; aligned(header.cmsg_len)];
            // SAFETY: the vector holds a header.
            unsafe { std::ptr::write_unaligned(bytes.as_mut_ptr().cast(), header) };
            let at = aligned(size_of::<ws::CMSGHDR>());
            bytes[at..at + 4].copy_from_slice(&value.to_ne_bytes());
            bytes
        };
        let both = [message(17, 3, 1200), message(0, 50, 3)].concat();
        let read: Vec<_> = messages(&both).collect();
        assert_eq!(read, [(17, 3, 1200), (0, 50, 3)]);
        // Cut short, or a length of nothing: it ends.
        assert_eq!(messages(&both[..19]).count(), 0);
        assert!(messages(&[0; 64]).count() <= 4);
    }

    #[test]
    fn a_burst_arrives_whole() {
        let a = bind_udp("127.0.0.1:0").unwrap();
        let b = bind_udp("127.0.0.1:0").unwrap();
        eprintln!("URO {}, ECN {}", enable_gro(&b), enable_ecn_reports(&b));
        let to = b.local_addr().unwrap();
        for i in 0..20u8 {
            let size = if i < 19 { 1200 } else { 300 };
            send_marked(&a, to, &vec![i; size], Dscp::Video).unwrap();
        }
        let mut buf = vec![0u8; 65_536];
        let mut got = Vec::new();
        while got.len() < 20 {
            let r = recv_within(&b, &mut buf, Duration::from_secs(5)).unwrap();
            assert!(!r.ce);
            got.extend(buf[..r.len].chunks(r.size).map(<[u8]>::to_vec));
        }
        for (i, d) in got.iter().enumerate() {
            assert_eq!(d.len(), if i < 19 { 1200 } else { 300 });
            assert!(d.iter().all(|&v| v == i as u8), "datagram {i}");
        }
    }

    #[test]
    fn nobody_there_is_refused_not_reset() {
        let silent = UdpSocket::bind("127.0.0.1:0").unwrap();
        let to = silent.local_addr().unwrap();
        drop(silent);
        let a = super::super::connect_udp(&to.to_string()).unwrap();
        a.send(b"hello").unwrap();
        let got = recv_within(&a, &mut [0; 64], Duration::from_secs(2));
        assert_eq!(got.unwrap_err().kind(), io::ErrorKind::ConnectionRefused);
    }
}
