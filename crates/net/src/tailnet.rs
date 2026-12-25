//! Tailscale's addresses.

use std::net::IpAddr;

/// Whether `ip` is one Tailscale gives out: 100.64.0.0/10 or
/// fd7a:115c:a1e0::/48 (`net/tsaddr/tsaddr.go` in its sources).
pub fn is_tailnet(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => ip.octets()[0] == 100 && ip.octets()[1] & 0xC0 == 64,
        IpAddr::V6(ip) => ip.segments()[..3] == [0xfd7a, 0x115c, 0xa1e0],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tailscale_addresses_are_told_from_others() {
        for ip in [
            "100.64.0.1",
            "100.127.255.254",
            "::ffff:100.64.0.1",
            "fd7a:115c:a1e0:ab12::1",
        ] {
            assert!(is_tailnet(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["100.63.0.1", "100.128.0.1", "192.168.1.1", "fd7a::1"] {
            assert!(!is_tailnet(ip.parse().unwrap()), "{ip}");
        }
    }
}
