//! Where the host is right now: in this network, or reached from outside
//! through the user's Tailscale. Every address known is asked at once
//! (Discover); the first in the list that answers soon wins, so the LAN
//! comes before the VPN. An answer proves nothing (anyone can give it): the
//! handshake does.

use std::net::{Ipv6Addr, SocketAddr, SocketAddrV4, ToSocketAddrs, UdpSocket};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use fernsicht_proto::{Discover, MAX_DATAGRAM, Packet};
use fernsicht_secure::PublicKey;

use crate::config::ClientConfig;

/// How long to look; then the first address is taken, and connecting to it
/// says what is wrong.
const LOOK_FOR: Duration = Duration::from_secs(1);
/// After an answer from a later address, how long a better one may take.
/// The LAN answers in a few ms, Wi-Fi asleep in some 100.
const BETTER_WITHIN: Duration = Duration::from_millis(150);
const ASK_EVERY: Duration = Duration::from_millis(100);

/// `first`, then the others, each once.
pub(crate) fn each_once<'a>(
    first: &'a str,
    others: impl IntoIterator<Item = &'a str>,
) -> Vec<String> {
    others
        .into_iter()
        .fold(vec![first.to_owned()], |mut all, a| {
            if !all.iter().any(|known| known == a) {
                all.push(a.to_owned());
            }
            all
        })
}

/// The answers so far: the best (lowest) place in the list, and since when
/// there is one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Best(Option<(usize, Instant)>);

impl Best {
    fn answered(self, place: usize, now: Instant) -> Self {
        match self.0 {
            None => Self(Some((place, now))),
            Some((best, since)) => Self(Some((best.min(place), since))),
        }
    }

    /// The place to take, once waiting longer brings nothing.
    fn settled(self, now: Instant) -> Option<usize> {
        let (place, since) = self.0?;
        (place == 0 || now >= since + BETTER_WITHIN).then_some(place)
    }
}

/// Which of `addresses` (`host:port`, the preferred first) the host with
/// `key` answers at now. With only one, or no answer, the first.
pub(crate) fn choose(addresses: &[String], key: &PublicKey) -> String {
    let place = match addresses {
        [] | [_] => 0,
        _ => look(addresses, key, LOOK_FOR).unwrap_or_else(|e| {
            log::debug!("looking for the host: {e}");
            0
        }),
    };
    addresses.get(place).cloned().unwrap_or_default()
}

/// Where to connect to for `cfg` now; `elsewhere`: what the host said
/// during the run.
pub(crate) fn now(cfg: &ClientConfig, elsewhere: Option<SocketAddrV4>) -> String {
    let Some(security) = &cfg.security else {
        return cfg.host.clone();
    };
    let elsewhere = elsewhere.map(|a| a.to_string());
    let first = cfg.addresses.first().unwrap_or(&cfg.host);
    let others = cfg.addresses.iter().chain(&elsewhere).map(String::as_str);
    choose(&each_once(first, others), &security.host)
}

/// One socket for IPv4 and IPv6 where the system has both. Said explicitly:
/// Windows' IPv6 sockets otherwise leave IPv4 out (IPV6_V6ONLY is on there),
/// and only before they are bound.
fn any_socket() -> std::io::Result<(UdpSocket, bool)> {
    let both = || {
        let socket = socket2::Socket::new(socket2::Domain::IPV6, socket2::Type::DGRAM, None)?;
        socket.set_only_v6(false)?;
        socket.bind(&SocketAddr::from((Ipv6Addr::UNSPECIFIED, 0)).into())?;
        Ok::<_, std::io::Error>(UdpSocket::from(socket))
    };
    both()
        .map(|s| (s, true))
        .or_else(|_| UdpSocket::bind("0.0.0.0:0").map(|s| (s, false)))
}

fn look(addresses: &[String], key: &PublicKey, wait: Duration) -> std::io::Result<usize> {
    let (socket, v6) = any_socket()?;
    let resolved = resolve_each(addresses);
    let mut nonce = [0u8; 8];
    fernsicht_secure::random(&mut nonce);
    let nonce = u64::from_le_bytes(nonce);
    let mut question = [0u8; Discover::LEN];
    Discover { nonce }.encode(&mut question);

    let start = Instant::now();
    let mut asked: Vec<(usize, SocketAddr)> = Vec::new();
    let mut last_ask: Option<Instant> = None;
    let mut best = Best::default();
    let mut buf = [0u8; MAX_DATAGRAM];
    while start.elapsed() < wait {
        let new: Vec<_> = resolved.try_iter().collect();
        if !new.is_empty() || last_ask.is_none_or(|t| t.elapsed() >= ASK_EVERY) {
            asked.extend(new);
            for (_, to) in &asked {
                let to = match to {
                    SocketAddr::V4(a) if v6 => (a.ip().to_ipv6_mapped(), a.port()).into(),
                    other => *other,
                };
                // One without a route must not stop the others.
                let _ = socket.send_to(&question, to);
            }
            last_ask = Some(Instant::now());
        }
        if let Some(place) = best.settled(Instant::now()) {
            return Ok(place);
        }
        socket.set_read_timeout(Some(Duration::from_millis(10)))?;
        let Ok((n, from)) = socket.recv_from(&mut buf) else {
            continue;
        };
        let from = SocketAddr::new(from.ip().to_canonical(), from.port());
        if let Ok(Packet::Announce(a)) = Packet::decode(&buf[..n])
            && a.nonce == nonce
            && a.key == key.0
        {
            let place = (asked.iter().filter(|(_, to)| *to == from))
                .map(|(place, _)| *place)
                .min();
            best = place.map_or(best, |p| best.answered(p, Instant::now()));
        }
    }
    Ok(best.0.map_or(0, |(place, _)| place))
}

/// The socket addresses of `addresses` with their places, as they resolve;
/// a name server that does not answer holds up none of the others.
fn resolve_each(addresses: &[String]) -> mpsc::Receiver<(usize, SocketAddr)> {
    let (tx, rx) = mpsc::channel();
    for (place, address) in addresses.iter().enumerate() {
        if let Ok(a) = address.parse() {
            let _ = tx.send((place, a));
            continue;
        }
        let (tx, name) = (tx.clone(), address.clone());
        std::thread::spawn(move || {
            for a in name.to_socket_addrs().into_iter().flatten() {
                let _ = tx.send((place, a));
            }
        });
    }
    rx
}

#[cfg(test)]
mod tests {
    use super::*;
    use fernsicht_proto::Announce;

    /// A host on localhost that answers after `delay` with `key`.
    fn host(key: PublicKey, delay: Duration) -> String {
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        let addr = socket.local_addr().unwrap().to_string();
        std::thread::spawn(move || {
            let mut buf = [0u8; MAX_DATAGRAM];
            while let Ok((n, from)) = socket.recv_from(&mut buf) {
                let Ok(Packet::Discover(d)) = Packet::decode(&buf[..n]) else {
                    continue;
                };
                std::thread::sleep(delay);
                let mut out = [0u8; MAX_DATAGRAM];
                let n = Announce {
                    nonce: d.nonce,
                    key: key.0,
                    pairing: false,
                    busy: false,
                    name: "zentrale",
                    os: "",
                    gpu: "",
                }
                .encode(&mut out);
                let _ = socket.send_to(&out[..n], from);
            }
        });
        addr
    }

    /// An address where nobody answers.
    fn nobody() -> (UdpSocket, String) {
        let s = UdpSocket::bind("127.0.0.1:0").unwrap();
        let addr = s.local_addr().unwrap().to_string();
        (s, addr)
    }

    #[test]
    fn the_host_is_taken_where_it_answers() {
        let key = PublicKey([7; 32]);
        let (_quiet, lan) = nobody();
        let vpn = host(key, Duration::ZERO);
        // Out of the house: only the VPN answers.
        assert_eq!(choose(&[lan.clone(), vpn.clone()], &key), vpn);
        // Someone else at the old address does not count.
        let other = host(PublicKey([8; 32]), Duration::ZERO);
        assert_eq!(choose(&[other, vpn.clone()], &key), vpn);
        // Nobody at all: the first, whose failure tells the user.
        let (_quiet, nowhere) = nobody();
        assert_eq!(choose(&[lan.clone(), nowhere], &key), lan);
        // Only one: no question asked.
        assert_eq!(choose(std::slice::from_ref(&lan), &key), lan);
    }

    #[test]
    fn a_name_counts_as_its_address() {
        let key = PublicKey([7; 32]);
        let (_quiet, lan) = nobody();
        let port = host(key, Duration::ZERO)
            .rsplit_once(':')
            .unwrap()
            .1
            .to_owned();
        let name = format!("localhost:{port}");
        assert_eq!(choose(&[lan, name.clone()], &key), name);
    }

    #[test]
    fn the_lan_goes_before_a_faster_vpn() {
        let t = Instant::now();
        let vpn = Best::default().answered(1, t);
        assert_eq!(vpn.settled(t), None, "the LAN may still answer");
        assert_eq!(vpn.answered(0, t).settled(t), Some(0));
        assert_eq!(vpn.settled(t + BETTER_WITHIN), Some(1));
        // More answers do not make it wait longer.
        let again = vpn.answered(1, t + BETTER_WITHIN / 2);
        assert_eq!(again.settled(t + BETTER_WITHIN), Some(1));
        assert_eq!(Best::default().settled(t), None);
    }

    #[test]
    fn addresses_are_asked_once_each() {
        assert_eq!(each_once("a", ["b", "a", "b", "c"]), ["a", "b", "c"]);
    }
}
