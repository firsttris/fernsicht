//! Finding hosts in the LAN: a question to every broadcast address (and to
//! known hosts directly), answers for a moment.
//!
//! The answers are unauthenticated: a host's key is proven only by the
//! handshake when connecting, and pairing proves it with the PIN. A lying
//! answer can at worst add a wrong entry to the list.

use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, ToSocketAddrs, UdpSocket};
use std::time::{Duration, Instant};

use fernsicht_net::tailnet::is_tailnet;
use fernsicht_proto::{Discover, MAX_DATAGRAM, Packet};
use fernsicht_secure::{PublicKey, Trusted};

/// A host that answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundHost {
    /// Where its answer came from (its stream port).
    pub addr: SocketAddr,
    pub name: String,
    pub key: PublicKey,
    /// Pairing is open there: a PIN is shown.
    pub pairing: bool,
    /// A client is connected.
    pub busy: bool,
    pub os: String,
    pub gpu: String,
}

/// How often the question goes out during one search (broadcasts over
/// Wi-Fi get lost now and then).
const ROUNDS: u32 = 3;

/// The IPv4 broadcast address of every network this machine is in, with
/// `port`. Falls back to 255.255.255.255 if none is found.
pub fn broadcast_targets(port: u16) -> Vec<SocketAddr> {
    let mut targets: Vec<SocketAddr> = broadcasts()
        .into_iter()
        .map(|ip| SocketAddr::V4(SocketAddrV4::new(ip, port)))
        .collect();
    targets.sort();
    targets.dedup();
    if targets.is_empty() {
        targets.push(SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::BROADCAST, port)));
    }
    targets
}

/// The broadcast address of `ip`'s network with a mask of `bits`; none
/// where a network has no room for one (a VPN's /32, a link's /31).
#[cfg(any(windows, test))]
fn broadcast_of(ip: Ipv4Addr, bits: u8) -> Option<Ipv4Addr> {
    let hosts = u32::MAX.checked_shr(bits.into())?;
    (hosts > 1 && !ip.is_loopback()).then(|| Ipv4Addr::from(u32::from(ip) | hosts))
}

/// Of every network this machine is in now (`GetAdaptersAddresses`).
#[cfg(windows)]
fn broadcasts() -> Vec<Ipv4Addr> {
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST,
        GetAdaptersAddresses, IP_ADAPTER_ADDRESSES_LH,
    };
    use windows_sys::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    use windows_sys::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};
    // Aligned for the structures; the size Microsoft recommends, doubled.
    let mut buf = vec![0u64; 4096];
    let mut len = (buf.len() * 8) as u32;
    let first = buf.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
    let mut found = Vec::new();
    // SAFETY: a buffer of `len` bytes, into which the call puts a list of
    // adapters with their addresses; read only while it is alive.
    unsafe {
        let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_DNS_SERVER | GAA_FLAG_SKIP_MULTICAST;
        let family = u32::from(AF_INET);
        if GetAdaptersAddresses(family, flags, std::ptr::null(), first, &mut len) != 0 {
            return found;
        }
        let mut adapter = first.cast_const();
        while let Some(a) = adapter.as_ref() {
            let mut address = a.FirstUnicastAddress;
            while let Some(u) = address.as_ref().filter(|_| a.OperStatus == IfOperStatusUp) {
                let at = u.Address.lpSockaddr.cast::<SOCKADDR_IN>();
                if at.as_ref().is_some_and(|s| s.sin_family == AF_INET) {
                    let ip = Ipv4Addr::from(u32::from_be((*at).sin_addr.S_un.S_addr));
                    found.extend(broadcast_of(ip, u.OnLinkPrefixLength));
                }
                address = u.Next;
            }
            adapter = a.Next;
        }
    }
    found
}

/// Of every network this machine is in now.
#[cfg(not(windows))]
fn broadcasts() -> Vec<Ipv4Addr> {
    let mut found = Vec::new();
    let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: getifaddrs fills `list`, freed below with freeifaddrs; the
    // entries are only read while the list lives.
    unsafe {
        if libc::getifaddrs(&mut list) == 0 {
            let mut cur = list;
            while let Some(ifa) = cur.as_ref() {
                let flags = ifa.ifa_flags;
                let wanted = flags & libc::IFF_UP as u32 != 0
                    && flags & libc::IFF_BROADCAST as u32 != 0
                    && flags & libc::IFF_LOOPBACK as u32 == 0;
                let broadcast = ifa.ifa_ifu;
                if wanted
                    && !broadcast.is_null()
                    && i32::from((*broadcast).sa_family) == libc::AF_INET
                {
                    let sin = &*(broadcast as *const libc::sockaddr_in);
                    found.push(Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr)));
                }
                cur = ifa.ifa_next;
            }
            libc::freeifaddrs(list);
        }
    }
    found
}

/// How long the names of paired hosts may take to resolve; a name server
/// that does not answer must not hold up the list.
const RESOLVE_WAIT: Duration = Duration::from_secs(1);

/// Where the paired hosts were last, to ask them directly: that also works
/// where broadcasts do not get through (a VPN). A host paired by its name
/// (`zentrale:47800`) counts with every address the name has now.
pub fn paired_targets(trusted: &Trusted) -> Vec<SocketAddr> {
    let (known, names): (Vec<_>, Vec<_>) = trusted
        .peers
        .iter()
        .flat_map(|p| p.address.iter().chain(&p.tailnet).cloned())
        .map(|a| a.parse::<SocketAddr>().map_err(|_| a))
        .partition(Result::is_ok);
    let mut targets: Vec<SocketAddr> = known.into_iter().filter_map(Result::ok).collect();
    targets.extend(resolve(
        names.into_iter().filter_map(Result::err),
        RESOLVE_WAIT,
    ));
    targets
}

/// The addresses of `names` (`host:port`) that resolve within `wait`, all
/// asked at once.
fn resolve(names: impl Iterator<Item = String>, wait: Duration) -> Vec<SocketAddr> {
    let (tx, rx) = std::sync::mpsc::channel();
    for name in names {
        let tx = tx.clone();
        // Left behind if its name server never answers: getaddrinfo cannot
        // be cancelled, and gives up by itself.
        std::thread::spawn(move || {
            if let Ok(addrs) = name.to_socket_addrs() {
                let _ = tx.send(addrs.collect::<Vec<_>>());
            }
        });
    }
    // The channel closes with the last name, usually long before `wait`.
    drop(tx);
    let until = Instant::now() + wait;
    std::iter::from_fn(|| {
        rx.recv_timeout(until.saturating_duration_since(Instant::now()))
            .ok()
    })
    .flatten()
    .collect()
}

/// Asks `targets` which hosts are there and collects the answers for
/// `wait`. A host reachable over several networks is listed once. Sorted
/// by name.
pub fn discover(targets: &[SocketAddr], wait: Duration) -> std::io::Result<Vec<FoundHost>> {
    let socket = UdpSocket::bind("0.0.0.0:0")?;
    socket.set_broadcast(true)?;
    let mut nonce = [0u8; 8];
    fernsicht_secure::random(&mut nonce);
    let nonce = u64::from_le_bytes(nonce);
    let mut question = [0u8; Discover::LEN];
    Discover { nonce }.encode(&mut question);

    let start = Instant::now();
    let mut found: Vec<FoundHost> = Vec::new();
    let mut buf = [0u8; MAX_DATAGRAM];
    let mut rounds = 0;
    loop {
        let elapsed = start.elapsed();
        if elapsed >= wait {
            break;
        }
        if rounds < ROUNDS && elapsed >= wait * rounds / ROUNDS {
            for t in targets {
                // One unreachable network must not stop the others.
                let _ = socket.send_to(&question, t);
            }
            rounds += 1;
        }
        let next_round = wait * rounds / ROUNDS;
        let until = if rounds < ROUNDS { next_round } else { wait };
        let timeout = until
            .saturating_sub(start.elapsed())
            .max(Duration::from_millis(1));
        socket.set_read_timeout(Some(timeout))?;
        let (n, from) = match socket.recv_from(&mut buf) {
            Ok(r) => r,
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            // An ICMP "unreachable" for a direct question to a host that is off.
            // (Windows says "reset".)
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::ConnectionReset
                ) =>
            {
                continue;
            }
            Err(e) => return Err(e),
        };
        let Ok(Packet::Announce(a)) = Packet::decode(&buf[..n]) else {
            continue;
        };
        if a.nonce != nonce {
            continue;
        }
        if let Some(known) = found.iter_mut().find(|f| f.key.0 == a.key) {
            // Reached both ways: the LAN is the shorter one.
            if is_tailnet(known.addr.ip()) && !is_tailnet(from.ip()) {
                known.addr = from;
            }
            continue;
        }
        found.push(FoundHost {
            addr: from,
            name: a.name.to_owned(),
            key: PublicKey(a.key),
            pairing: a.pairing,
            busy: a.busy,
            os: a.os.to_owned(),
            gpu: a.gpu.to_owned(),
        });
    }
    found.sort_by(|a, b| a.name.cmp(&b.name).then(a.addr.cmp(&b.addr)));
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fernsicht_proto::Announce;

    /// A fake host on localhost answering every question with `name`.
    fn fake_host(name: &'static str, key: u8, answers: usize) -> SocketAddr {
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        let addr = socket.local_addr().unwrap();
        std::thread::spawn(move || {
            let mut buf = [0u8; 2048];
            let mut out = [0u8; MAX_DATAGRAM];
            for _ in 0..answers {
                let Ok((n, from)) = socket.recv_from(&mut buf) else {
                    return;
                };
                let Ok(Packet::Discover(d)) = Packet::decode(&buf[..n]) else {
                    continue;
                };
                // A stale answer first: other nonce, must be ignored.
                let stale = Announce {
                    nonce: d.nonce ^ 1,
                    key: [99; 32],
                    pairing: false,
                    busy: false,
                    name: "stale",
                    os: "",
                    gpu: "",
                };
                let n = stale.encode(&mut out);
                socket.send_to(&out[..n], from).unwrap();
                let a = Announce {
                    nonce: d.nonce,
                    key: [key; 32],
                    pairing: true,
                    busy: false,
                    name,
                    os: "Bazzite",
                    gpu: "Radeon · H.264",
                };
                let n = a.encode(&mut out);
                socket.send_to(&out[..n], from).unwrap();
            }
        });
        addr
    }

    #[test]
    fn a_networks_last_address_is_its_broadcast() {
        let of = |ip: [u8; 4], bits| broadcast_of(ip.into(), bits).map(|b| b.octets());
        assert_eq!(of([192, 168, 1, 20], 24), Some([192, 168, 1, 255]));
        assert_eq!(of([10, 1, 2, 3], 12), Some([10, 15, 255, 255]));
        assert_eq!(of([100, 64, 0, 1], 32), None);
        assert_eq!(of([10, 0, 0, 1], 31), None);
        assert_eq!(of([127, 0, 0, 1], 8), None);
        assert!(!broadcast_targets(1).is_empty());
    }

    #[test]
    fn hosts_answer_and_are_listed_once() {
        let a = fake_host("zentrale", 1, 3);
        let b = fake_host("buero", 2, 3);
        // Nobody listens here: the "unreachable" must not end the search.
        let silent = UdpSocket::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        let found = discover(&[a, b, silent], Duration::from_millis(300)).unwrap();
        let names: Vec<&str> = found.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["buero", "zentrale"], "sorted, once each, no stale");
        assert_eq!(found[1].addr, a);
        assert_eq!(found[1].key, PublicKey([1; 32]));
        assert!(found[1].pairing && !found[1].busy);
        assert_eq!(
            (found[1].os.as_str(), found[1].gpu.as_str()),
            ("Bazzite", "Radeon · H.264")
        );
    }

    #[test]
    fn paired_hosts_are_asked_by_address_and_by_name() {
        let peer = |key: u8, address: Option<&str>| fernsicht_secure::Peer {
            name: "zentrale".into(),
            key: PublicKey([key; 32]),
            address: address.map(Into::into),
            mac: None,
            tailnet: None,
            view_only: false,
            paired_at: 0,
        };
        let trusted = Trusted {
            peers: vec![
                peer(1, Some("192.0.2.1:47800")),
                // As typed when pairing, e.g. a Tailscale name.
                peer(2, Some("localhost:47801")),
                // No such host (RFC 6761), and one never seen.
                peer(3, Some("nobody.invalid:47800")),
                peer(4, None),
            ],
        };
        let targets = paired_targets(&trusted);
        assert_eq!(targets[0], "192.0.2.1:47800".parse().unwrap());
        assert!(targets.len() > 1, "{targets:?}");
        assert!(
            targets[1..]
                .iter()
                .all(|t| t.ip().is_loopback() && t.port() == 47801),
            "{targets:?}"
        );
    }

    #[test]
    fn nobody_there_is_an_empty_list() {
        let silent = UdpSocket::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        let t0 = Instant::now();
        assert!(
            discover(&[silent], Duration::from_millis(100))
                .unwrap()
                .is_empty()
        );
        assert!(t0.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn broadcast_targets_are_ipv4_broadcasts() {
        let targets = broadcast_targets(47800);
        assert!(!targets.is_empty());
        for t in targets {
            assert_eq!(t.port(), 47800);
            assert!(t.is_ipv4());
            assert!(!t.ip().is_loopback());
        }
    }
}
