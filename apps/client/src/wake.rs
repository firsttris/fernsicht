//! Wake-on-LAN: the hardware address of a host, learnt while it is there,
//! and the packet that wakes it later.

use std::net::{IpAddr, SocketAddr, UdpSocket};

use crate::discover::broadcast_targets;

/// A network card's address.
pub type Mac = [u8; 6];

/// The discard port: a magic packet may go to any, this one is usual.
const PORT: u16 = 9;

/// Sent a few times: broadcasts over Wi-Fi get lost now and then.
const TIMES: usize = 3;

pub fn parse_mac(s: &str) -> Option<Mac> {
    let mut mac = [0u8; 6];
    let mut parts = s.split(':');
    for b in &mut mac {
        let p = parts.next().filter(|p| p.len() == 2)?;
        *b = u8::from_str_radix(p, 16).ok()?;
    }
    parts.next().is_none().then_some(mac)
}

fn format_mac(mac: Mac) -> String {
    mac.map(|b| format!("{b:02x}")).join(":")
}

/// `ip`'s hardware address in `/proc/net/arp` (proc_net(5): IP address, HW
/// type, flags, HW address, mask, device). An entry the kernel could not
/// resolve has flags 0 and no address.
#[cfg_attr(windows, cfg(test))]
fn in_arp_table(table: &str, ip: IpAddr) -> Option<Mac> {
    table.lines().skip(1).find_map(|l| {
        let mut f = l.split_whitespace();
        (f.next()?.parse::<IpAddr>().ok()? == ip).then_some(())?;
        parse_mac(f.nth(2)?).filter(|m| *m != [0; 6])
    })
}

/// The hardware address of `addr`, if this machine talked to it directly
/// (IPv4, same network) a moment ago.
pub fn mac_of(addr: SocketAddr) -> Option<String> {
    neighbour(addr.ip()).map(format_mac)
}

#[cfg(not(windows))]
fn neighbour(ip: IpAddr) -> Option<Mac> {
    in_arp_table(&std::fs::read_to_string("/proc/net/arp").ok()?, ip)
}

/// SendARP answers from the system's table, and asks the network if the
/// address is not there.
#[cfg(windows)]
fn neighbour(ip: IpAddr) -> Option<Mac> {
    use windows_sys::Win32::NetworkManagement::IpHelper::SendARP;
    let IpAddr::V4(ip) = ip.to_canonical() else {
        return None;
    };
    let mut mac: Mac = [0; 6];
    let mut len = mac.len() as u32;
    // Its addresses are in network order in memory.
    let to = u32::from_ne_bytes(ip.octets());
    // SAFETY: `len` is the size of `mac`; both live through the call.
    let error = unsafe { SendARP(to, 0, mac.as_mut_ptr().cast(), &mut len) };
    (error == 0 && len == 6 && mac != [0; 6]).then_some(mac)
}

/// Six bytes of ones, then the address sixteen times (AMD's "Magic Packet
/// Technology" white paper).
fn magic_packet(mac: Mac) -> Vec<u8> {
    [[0xff; 6]].into_iter().chain([mac; 16]).flatten().collect()
}

fn send(mac: Mac, targets: &[SocketAddr]) -> std::io::Result<()> {
    let socket = UdpSocket::bind("0.0.0.0:0")?;
    socket.set_broadcast(true)?;
    let packet = magic_packet(mac);
    // One unreachable network must not stop the others.
    let sent = (0..TIMES)
        .flat_map(|_| targets)
        .filter(|t| socket.send_to(&packet, t).is_ok())
        .count();
    if sent == 0 {
        return Err(std::io::ErrorKind::NetworkUnreachable.into());
    }
    Ok(())
}

/// Wakes the machine with this hardware address, in every network this one
/// is in. Whether it wakes up, only its answering later tells.
pub fn wake(mac: &str) -> anyhow::Result<()> {
    let mac = parse_mac(mac).ok_or_else(|| anyhow::anyhow!("not a hardware address: {mac}"))?;
    Ok(send(mac, &broadcast_targets(PORT))?)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ARP: &str = "\
IP address       HW type     Flags       HW address            Mask     Device
192.168.178.1    0x1         0x2         2c:91:ab:00:11:22     *        enp5s0
192.168.178.87   0x1         0x2         B4:2E:99:0a:0b:0c     *        enp5s0
192.168.178.90   0x1         0x0         00:00:00:00:00:00     *        enp5s0
";

    #[test]
    fn a_neighbours_address_is_found() {
        let mac = |ip: &str| in_arp_table(ARP, ip.parse().unwrap()).map(format_mac);
        assert_eq!(mac("192.168.178.87").as_deref(), Some("b4:2e:99:0a:0b:0c"));
        assert_eq!(mac("192.168.178.90"), None, "not resolved");
        assert_eq!(mac("192.168.178.8"), None);
        assert_eq!(in_arp_table("", "10.0.0.1".parse().unwrap()), None);
    }

    #[test]
    fn hardware_addresses_are_checked() {
        assert_eq!(parse_mac("00:1a:ff:00:00:01"), Some([0, 26, 255, 0, 0, 1]));
        for bad in [
            "",
            "00:1a:ff:00:00",
            "00:1a:ff:00:00:01:02",
            "0:1:2:3:4:5",
            "zz:1a:ff:00:00:01",
        ] {
            assert_eq!(parse_mac(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_magic_packet_arrives() {
        let there = UdpSocket::bind("127.0.0.1:0").unwrap();
        there
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        let mac = [1, 2, 3, 4, 5, 6];
        send(mac, &[there.local_addr().unwrap()]).unwrap();
        let mut buf = [0u8; 256];
        let n = there.recv(&mut buf).unwrap();
        assert_eq!(n, 102);
        assert_eq!(buf[..6], [0xff; 6]);
        assert!(buf[6..n].chunks(6).all(|c| c == mac));
        assert!(send(mac, &[]).is_err(), "nowhere to send it");
    }
}
