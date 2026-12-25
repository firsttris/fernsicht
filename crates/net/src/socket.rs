//! UDP sockets with large kernel buffers, and bursts of equal datagrams in
//! one system call each way (UDP GSO to send, GRO to receive).
//!
//! A keyframe can be a few hundred kilobytes that arrive within a couple of
//! milliseconds. With the Linux default receive buffer (~208 KiB) the kernel
//! silently drops the tail of such a burst whenever the receiving thread is
//! briefly descheduled (`RcvbufErrors` in `/proc/net/snmp`). The kernel caps
//! the request at `net.core.rmem_max` / `wmem_max`; raise those with
//! `sysctl` if the warning shows up. Windows receives runs of datagrams, too
//! (URO), and sends one by one: only a client runs there.

use std::io;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs, UdpSocket};

use fernsicht_proto::MAX_DATAGRAM;
use socket2::{Domain, Protocol, Socket, Type};

#[cfg_attr(windows, path = "socket/windows.rs")]
#[cfg_attr(not(windows), path = "socket/linux.rs")]
mod sys;

pub use sys::{
    enable_ecn_reports, enable_gro, path_mtu, recv_segments, recv_within, send_marked, set_dscp,
};
#[cfg(not(windows))]
pub use sys::{send_segments, send_tos};

/// Datagrams one [`send_segments`] call may carry (the kernel's
/// `UDP_MAX_SEGMENTS`).
pub const MAX_SEGMENTS: usize = 64;

/// Bytes one [`send_segments`] call may carry: an IP packet holds 65,507,
/// and the chunks the pacer forms grow by sealing.
pub const MAX_SEGMENTS_BYTES: usize = 60_000;

/// How a datagram is marked for the network (DSCP): Wi-Fi (WMM) queues by
/// it, routers may prioritise by it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dscp {
    /// AF41: video (WMM video).
    Video = 34,
    /// EF: small and urgent, input, sound, pointer, feedback (WMM voice).
    Interactive = 46,
    /// CS1: files, which use only what the rest leaves (WMM background,
    /// RFC 8325 4.2.10; LE, its successor, is best effort to most Wi-Fi).
    Background = 8,
}

impl Dscp {
    /// The IPv4 TOS / IPv6 traffic class byte (ECN bits clear).
    pub fn tos(self) -> u8 {
        (self as u8) << 2
    }
}

/// ECN codepoints (RFC 3168): the TOS byte's two low bits. ECT(0): the
/// transport reacts to congestion marks; CE: a router marked congestion
/// instead of dropping the packet.
pub const ECT0: u8 = 0b10;
pub const CE: u8 = 0b11;

/// How a datagram is marked: its DSCP, and whether it is ECN-capable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Marking {
    pub dscp: Dscp,
    /// ECT(0): only for packets whose congestion marks the receiver
    /// reports and the sender reacts to (the native client's video, D3);
    /// marking others would ask routers for a courtesy nobody returns.
    pub ect: bool,
}

impl Marking {
    /// Video the client reports CE marks for.
    pub const VIDEO_ECN: Marking = Marking {
        dscp: Dscp::Video,
        ect: true,
    };

    pub fn tos(self) -> u8 {
        self.dscp.tos() | if self.ect { ECT0 } else { 0 }
    }
}

impl From<Dscp> for Marking {
    fn from(dscp: Dscp) -> Self {
        Marking { dscp, ect: false }
    }
}

/// What one [`recv_segments`] call brought.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Received {
    /// Bytes in the buffer.
    pub len: usize,
    /// The datagrams' size: iterate with `buf[..len].chunks(size)`.
    pub size: usize,
    /// They arrived marked CE (with [`enable_ecn_reports`]). The kernel
    /// coalesces only datagrams of one marking, so it holds for all.
    pub ce: bool,
}

impl Received {
    /// How many datagrams it holds.
    pub fn datagrams(&self) -> usize {
        self.len.div_ceil(self.size.max(1))
    }
}

/// The UDP payload a path of `mtu` bytes carries without fragments (IPv4
/// or IPv6 and UDP headers off), at most `MAX_DATAGRAM`; that much when
/// the MTU is not known.
pub fn datagram_for(mtu: Option<usize>, v6: bool) -> usize {
    const SMALLEST: usize = 512;
    let headers = if v6 { 40 + 8 } else { 20 + 8 };
    mtu.map_or(MAX_DATAGRAM, |m| m.saturating_sub(headers))
        .clamp(SMALLEST, MAX_DATAGRAM)
}

/// Requested send and receive buffer size.
pub const BUFFER_BYTES: usize = 4 * 1024 * 1024;

/// Binds a UDP socket with [`BUFFER_BYTES`] send/receive buffers.
pub fn bind_udp(addr: impl ToSocketAddrs) -> io::Result<UdpSocket> {
    let addr: SocketAddr = addr
        .to_socket_addrs()?
        .next()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no address"))?;
    let socket = Socket::new(Domain::for_address(addr), Type::DGRAM, Some(Protocol::UDP))?;
    sys::grow_buffers(&socket);
    socket.bind(&addr.into())?;
    Ok(socket.into())
}

/// A socket of `peer`'s family on any local address and port, to talk to
/// `peer` (a v4 socket cannot reach a v6 address).
pub fn local_for(peer: &SocketAddr) -> SocketAddr {
    match peer {
        SocketAddr::V4(_) => (Ipv4Addr::UNSPECIFIED, 0).into(),
        SocketAddr::V6(_) => (Ipv6Addr::UNSPECIFIED, 0).into(),
    }
}

/// The address of a name to talk to: IPv4 where it has one, because that is
/// what a host listens on unless told otherwise (`--bind 0.0.0.0`; one on
/// `[::]` hears IPv4 as well). The resolver puts IPv6 first (RFC 6724), and
/// routers and tailnets give their names both.
fn preferred(addrs: impl Iterator<Item = SocketAddr>) -> Option<SocketAddr> {
    // The first of the lowest: the resolver's order within a family.
    addrs.min_by_key(SocketAddr::is_ipv6)
}

/// A UDP socket ([`bind_udp`]) connected to `host` (`name:port`,
/// `1.2.3.4:port` or `[v6]:port`), at the address [`preferred`] picks.
pub fn connect_udp(host: &str) -> io::Result<UdpSocket> {
    let peer = preferred(host.to_socket_addrs()?)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("{host}: no address")))?;
    let socket = bind_udp(local_for(&peer))?;
    socket.connect(peer)?;
    Ok(socket)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn the_local_side_takes_the_peers_family() {
        let v4: SocketAddr = "192.0.2.1:47800".parse().unwrap();
        let v6: SocketAddr = "[fe80::1]:47800".parse().unwrap();
        assert_eq!(local_for(&v4), "0.0.0.0:0".parse().unwrap());
        assert_eq!(local_for(&v6), "[::]:0".parse().unwrap());
    }

    #[test]
    fn a_name_with_both_families_is_reached_over_v4() {
        let of = |list: &[&str]| preferred(list.iter().map(|a| a.parse().unwrap()));
        let want = |a: &str| Some(a.parse().unwrap());
        let (six, four) = ("[fd7a::1]:1", "100.64.0.1:1");
        assert_eq!(of(&[six, four, "100.64.0.2:1"]), want(four));
        assert_eq!(of(&[six, "[fd7a::2]:1"]), want(six));
        assert_eq!(of(&[]), None);
    }

    #[test]
    fn talks_to_a_v6_host() {
        // Machines without IPv6 (some containers) have no ::1.
        let Ok(host) = UdpSocket::bind("[::1]:0") else {
            return;
        };
        let client = connect_udp(&host.local_addr().unwrap().to_string()).unwrap();
        client.send(b"hi").unwrap();
        let mut buf = [0u8; 8];
        let (n, from) = host.recv_from(&mut buf).unwrap();
        assert_eq!(
            (&buf[..n], from),
            (&b"hi"[..], client.local_addr().unwrap())
        );
    }

    #[test]
    fn datagrams_fit_the_path() {
        // No MTU known, or a LAN's 1500: the protocol's own limit.
        assert_eq!(datagram_for(None, false), MAX_DATAGRAM);
        assert_eq!(datagram_for(Some(1500), false), MAX_DATAGRAM);
        // WireGuard (1420) and Tailscale (1280), over IPv4 and IPv6.
        assert_eq!(datagram_for(Some(1420), false), 1392);
        assert_eq!(datagram_for(Some(1420), true), 1372);
        assert_eq!(datagram_for(Some(1280), false), 1252);
        assert_eq!(datagram_for(Some(1280), true), 1232);
        // Nonsense stays usable.
        assert_eq!(datagram_for(Some(100), false), 512);
        // The loopback interface reports its own (large) MTU.
        let lo = path_mtu("127.0.0.1:9".parse().unwrap()).unwrap();
        assert!(lo >= 1500, "{lo}");
    }

    #[test]
    fn binds_and_talks() {
        let a = bind_udp("127.0.0.1:0").unwrap();
        let b = bind_udp("127.0.0.1:0").unwrap();
        a.send_to(b"hi", b.local_addr().unwrap()).unwrap();
        let mut buf = [0u8; 8];
        let (n, from) = b.recv_from(&mut buf).unwrap();
        assert_eq!((&buf[..n], from), (&b"hi"[..], a.local_addr().unwrap()));
    }

    #[test]
    fn a_wait_ends_on_time_and_at_once_with_a_datagram() {
        let a = UdpSocket::bind("127.0.0.1:0").unwrap();
        let b = UdpSocket::bind("127.0.0.1:0").unwrap();
        let mut buf = [0; 64];
        let began = std::time::Instant::now();
        let wait = Duration::from_millis(5);
        let e = recv_within(&b, &mut buf, wait).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::WouldBlock);
        assert!(began.elapsed() >= wait);
        a.send_to(b"hello", b.local_addr().unwrap()).unwrap();
        let got = recv_within(&b, &mut buf, Duration::from_secs(10)).unwrap();
        assert_eq!((got.len, got.size), (5, 5));
        assert!(began.elapsed() < Duration::from_secs(5));
    }
}
