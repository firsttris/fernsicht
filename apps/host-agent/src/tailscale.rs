//! The host in the user's Tailscale network: its name and address there,
//! asked from the Tailscale running on this machine, and the certificate
//! it gets for that name.
//!
//! Tailscale answers HTTP on a Unix socket (its "LocalAPI", what the
//! `tailscale` program itself uses): `ipn/localapi/localapi.go`,
//! `ipn/localapi/cert.go` and `ipn/ipnstate/ipnstate.go` in its sources.
//! Anyone on the machine may ask for the status; the certificate needs root
//! (as the service runs) or `tailscale set --operator`.

use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::Context;
use fernsicht_net::tailnet::is_tailnet;
use serde::Deserialize;

use crate::control::{Tailnet, Viewer};
use crate::tls::Named;

/// Where Tailscale listens on Linux (`paths.DefaultTailscaledSocket`).
pub const DEFAULT_SOCKET: &str = "/run/tailscale/tailscaled.sock";
/// The machine may join or leave a network, or change its name.
const ASK_EVERY: Duration = Duration::from_secs(30);
/// Tailscale answers from memory.
const STATUS_WITHIN: Duration = Duration::from_secs(5);
/// The first certificate is made while we wait: DNS challenge and all.
const CERT_WITHIN: Duration = Duration::from_secs(180);
/// Tailscale renews its certificate when asked for it late in its life
/// (`ipnlocal/cert.go`): asking twice a day is enough.
const CERT_EVERY: Duration = Duration::from_secs(12 * 3600);
/// After a failure; the authority behind it limits tries.
const CERT_AGAIN: Duration = Duration::from_secs(3600);
/// Longest answer read.
const MAX_ANSWER: u64 = 1024 * 1024;

/// What is known about the ways to this host, for the control socket, the
/// web server and the clients.
#[derive(Debug, Default)]
pub struct Reach {
    /// This machine in its Tailscale network.
    pub tailnet: Mutex<Option<Tailnet>>,
    /// The web viewer's address, if it serves the page.
    pub web: OnceLock<SocketAddr>,
    /// The UDP port of the app's sessions, where they are answered on every
    /// address of the machine.
    pub port: Option<u16>,
}

impl Reach {
    pub fn tailnet(&self) -> Option<Tailnet> {
        self.tailnet
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Where a client outside the LAN finds this host.
    pub(crate) fn elsewhere(&self) -> Option<SocketAddrV4> {
        let ip = self.tailnet()?.address.parse().ok()?;
        Some(SocketAddrV4::new(ip, self.port?))
    }

    /// The addresses to open the web viewer at.
    pub fn viewer(&self) -> Option<Viewer> {
        let web = *self.web.get()?;
        let viewer = viewer_at(web, lan_address(), self.tailnet().as_ref());
        (viewer.lan.is_some() || viewer.tailnet.is_some()).then_some(viewer)
    }
}

/// The viewer's addresses, served at `web`, on a machine that is `lan` in
/// its network. With a certificate it is the name, over HTTPS; without, the
/// address, which needs no name service.
fn viewer_at(web: SocketAddr, lan: Option<Ipv4Addr>, tailnet: Option<&Tailnet>) -> Viewer {
    let port = web.port();
    let everywhere = web.ip().is_unspecified();
    let serves = |ip: IpAddr| everywhere || web.ip() == ip;
    Viewer {
        lan: match web.ip() {
            ip if everywhere || is_tailnet(ip) => lan.map(IpAddr::V4).filter(|l| serves(*l)),
            ip => Some(ip).filter(|ip| !ip.is_loopback()),
        }
        .map(|ip| format!("http://{}", SocketAddr::new(ip, port))),
        tailnet: tailnet
            .filter(|t| t.address.parse().is_ok_and(serves))
            .map(|t| match t.https {
                true => format!("https://{}:{port}", t.name),
                false => format!("http://{}:{port}", t.address),
            }),
    }
}

/// This machine's address in its own network: the one the default route
/// leaves with. Nothing is sent (connecting a UDP socket only looks the
/// route up); 192.0.2.1 is no one's (RFC 5737).
fn lan_address() -> Option<Ipv4Addr> {
    let towards = IpAddr::from([192, 0, 2, 1]);
    match crate::web::local_ip_towards(towards).ok()? {
        // Everything may go through an exit node.
        ip if is_tailnet(ip) || ip.is_loopback() => None,
        IpAddr::V4(ip) => Some(ip),
        IpAddr::V6(_) => None,
    }
}

/// The part of `ipnstate.Status` used here.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Status {
    backend_state: String,
    #[serde(rename = "Self")]
    me: Option<Me>,
    /// The names it may get a certificate for (HTTPS is on in the admin
    /// console).
    #[serde(default)]
    cert_domains: Option<Vec<String>>,
}

#[derive(Debug, Deserialize)]
struct Me {
    /// With a dot at the end.
    #[serde(rename = "DNSName", default)]
    dns_name: String,
    #[serde(rename = "TailscaleIPs", default)]
    ips: Option<Vec<IpAddr>>,
}

/// This machine in its tailnet, from Tailscale's status, and whether it may
/// have a certificate. `None`: signed out, stopped or not understood.
fn parse_status(json: &[u8]) -> Option<(Tailnet, bool)> {
    let s: Status = serde_json::from_slice(json).ok()?;
    let me = s.me.filter(|_| s.backend_state == "Running")?;
    let address = me.ips?.into_iter().find(IpAddr::is_ipv4)?;
    let name = me.dns_name.trim_end_matches('.').to_owned();
    let certified = !name.is_empty() && s.cert_domains.unwrap_or_default().contains(&name);
    let tailnet = Tailnet {
        name,
        address: address.to_string(),
        https: false,
    };
    Some((tailnet, certified))
}

/// The body of an HTTP answer, if it says 200; else what it says.
fn body(answer: &[u8]) -> anyhow::Result<&[u8]> {
    let split = answer
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .context("no HTTP answer")?;
    let (head, body) = (&answer[..split], &answer[split + 4..]);
    let status = head
        .split(|b| *b == b' ')
        .nth(1)
        .map(String::from_utf8_lossy)
        .unwrap_or_default();
    if status != "200" {
        let says: String = String::from_utf8_lossy(body).chars().take(300).collect();
        anyhow::bail!("{status} {}", says.trim());
    }
    Ok(body)
}

/// Asks Tailscale at `socket`. HTTP/1.0: the answer ends with the
/// connection and never comes in chunks (RFC 9112 section 6.1).
fn get(socket: &Path, path: &str, within: Duration) -> anyhow::Result<Vec<u8>> {
    let mut stream = UnixStream::connect(socket)?;
    stream.set_read_timeout(Some(within))?;
    stream.set_write_timeout(Some(within))?;
    let ask = format!("GET {path} HTTP/1.0\r\nHost: local-tailscaled.sock\r\n\r\n");
    stream.write_all(ask.as_bytes())?;
    let mut answer = Vec::new();
    stream.take(MAX_ANSWER).read_to_end(&mut answer)?;
    body(&answer).map(<[u8]>::to_vec)
}

/// When a certificate is asked for next.
struct Certified {
    name: String,
    again: Instant,
}

/// Keeps `reach` and the viewer's certificate for the tailnet's name up to
/// date until `stop`. `named`: where the certificate goes; `None` when the
/// user brought their own.
pub(crate) fn watch(
    socket: PathBuf,
    reach: Arc<Reach>,
    named: Option<Arc<Named>>,
    stop: Arc<AtomicBool>,
) -> std::io::Result<()> {
    // Left alone at the end: it may wait minutes for a certificate.
    std::thread::Builder::new()
        .name("tailscale".into())
        .spawn(move || {
            let mut certified = None;
            while !stop.load(Ordering::Relaxed) {
                step(&socket, &reach, named.as_deref(), &mut certified);
                let next = Instant::now() + ASK_EVERY;
                while Instant::now() < next && !stop.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(500));
                }
            }
        })
        .map(drop)
}

/// Asks once, and gets the certificate when it is time.
fn step(socket: &Path, reach: &Reach, named: Option<&Named>, certified: &mut Option<Certified>) {
    let status = get(socket, "/localapi/v0/status?peers=false", STATUS_WITHIN);
    let (tailnet, may_certify) = match status.ok().as_deref().and_then(parse_status) {
        Some((t, may)) => (Some(t), may),
        None => (None, false),
    };
    let publish = |https: bool| {
        let now = tailnet.clone().map(|t| Tailnet { https, ..t });
        let mut known = reach.tailnet.lock().unwrap_or_else(|e| e.into_inner());
        if *known != now {
            match &now {
                Some(t) => log::info!(
                    "Tailscale: this host is {} ({}){}",
                    t.name,
                    t.address,
                    if t.https { ", with a certificate" } else { "" }
                ),
                None => log::info!("Tailscale: not connected"),
            }
            *known = now;
        }
    };
    let (Some(t), Some(named), true) = (&tailnet, named, may_certify) else {
        publish(false);
        return;
    };
    if certified.as_ref().is_some_and(|c| c.name != t.name) {
        *certified = None;
    }
    publish(named.has(&t.name));
    if certified.as_ref().is_some_and(|c| Instant::now() < c.again) {
        return;
    }
    let path = format!("/localapi/v0/cert/{}?type=pair", t.name);
    let got = get(socket, &path, CERT_WITHIN).and_then(|pem| named.set(&t.name, &pem));
    if let Err(e) = &got {
        log::warn!("Tailscale: no certificate for {}: {e:#}", t.name);
    }
    *certified = Some(Certified {
        name: t.name.clone(),
        again: Instant::now() + if got.is_ok() { CERT_EVERY } else { CERT_AGAIN },
    });
    publish(named.has(&t.name));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    const STATUS: &str = r#"{"Version":"1.90.0","BackendState":"Running",
        "TailscaleIPs":["100.101.102.103"],
        "Self":{"HostName":"zentrale","DNSName":"zentrale.tail1234.ts.net.",
                "TailscaleIPs":["fd7a:115c:a1e0::1","100.101.102.103"]},
        "CertDomains":["zentrale.tail1234.ts.net"],"Peer":null}"#;

    fn tailnet(https: bool) -> Tailnet {
        Tailnet {
            name: "zentrale.tail1234.ts.net".into(),
            address: "100.101.102.103".into(),
            https,
        }
    }

    #[test]
    fn the_status_tells_name_and_address() {
        let (t, certified) = parse_status(STATUS.as_bytes()).unwrap();
        assert_eq!(t, tailnet(false));
        assert!(certified);
        let off = STATUS.replace(r#"["zentrale.tail1234.ts.net"]"#, "null");
        assert!(!parse_status(off.as_bytes()).unwrap().1, "HTTPS is off");
        let stopped = STATUS.replace("Running", "Stopped");
        assert!(parse_status(stopped.as_bytes()).is_none());
        let signed_out = r#"{"BackendState":"NeedsLogin","TailscaleIPs":null,"Self":{"DNSName":"","TailscaleIPs":null},"CertDomains":null}"#;
        assert!(parse_status(signed_out.as_bytes()).is_none());
        assert!(parse_status(b"404").is_none());
    }

    #[test]
    fn an_answer_that_is_no_200_is_an_error_with_its_reason() {
        assert_eq!(body(b"HTTP/1.0 200 OK\r\nA: b\r\n\r\nhi").unwrap(), b"hi");
        let e = body(b"HTTP/1.0 403 Forbidden\r\n\r\ncert access denied\n").unwrap_err();
        assert_eq!(e.to_string(), "403 cert access denied");
        assert!(body(b"nonsense").is_err());
    }

    #[test]
    fn the_viewer_is_shown_where_it_is_served() {
        let at = |web: &str, lan: Option<&str>, t: Option<Tailnet>| {
            let lan = lan.map(|l| l.parse().unwrap());
            let v = viewer_at(web.parse().unwrap(), lan, t.as_ref());
            (v.lan, v.tailnet)
        };
        let home = Some("192.168.178.87");
        let s = |v: &str| Some(v.to_owned());
        assert_eq!(
            at("0.0.0.0:47800", home, Some(tailnet(true))),
            (
                s("http://192.168.178.87:47800"),
                s("https://zentrale.tail1234.ts.net:47800")
            )
        );
        assert_eq!(
            at("0.0.0.0:47800", home, Some(tailnet(false))),
            (
                s("http://192.168.178.87:47800"),
                s("http://100.101.102.103:47800")
            )
        );
        assert_eq!(
            at("100.101.102.103:80", home, Some(tailnet(false))),
            (None, s("http://100.101.102.103:80"))
        );
        assert_eq!(
            at("192.168.178.87:80", home, Some(tailnet(true))),
            (s("http://192.168.178.87:80"), None)
        );
        assert_eq!(at("127.0.0.1:80", home, Some(tailnet(true))), (None, None));
    }

    /// A Tailscale that answers each path with what `answers` says.
    fn fake(name: &str, answers: Vec<(&'static str, String)>) -> PathBuf {
        let path = std::env::temp_dir().join(format!("fs-ts-{name}-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).unwrap();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().map_while(Result::ok) {
                let mut buf = [0u8; 1024];
                let n = stream.read(&mut buf).unwrap();
                let asked = String::from_utf8_lossy(&buf[..n]).into_owned();
                let answer = answers
                    .iter()
                    .find(|(p, _)| asked.contains(p))
                    .map_or("HTTP/1.0 404 Not Found\r\n\r\n".into(), |(_, a)| {
                        format!("HTTP/1.0 200 OK\r\n\r\n{a}")
                    });
                let _ = stream.write_all(answer.as_bytes());
            }
        });
        path
    }

    #[test]
    fn name_address_and_certificate_come_from_the_local_tailscale() {
        let pem = crate::tls::self_signed("zentrale.tail1234.ts.net").unwrap();
        let socket = fake(
            "ok",
            vec![
                ("/localapi/v0/status", STATUS.into()),
                ("/localapi/v0/cert/zentrale.tail1234.ts.net", pem),
            ],
        );
        let reach = Reach {
            port: Some(47800),
            ..Reach::default()
        };
        let named = Named::default();
        let mut certified = None;
        step(&socket, &reach, Some(&named), &mut certified);
        assert_eq!(reach.tailnet(), Some(tailnet(true)));
        assert_eq!(
            reach.elsewhere(),
            Some("100.101.102.103:47800".parse().unwrap())
        );
        assert!(certified.is_some_and(|c| c.again > Instant::now() + CERT_AGAIN));
        // With the user's own certificate, none is asked for.
        step(&socket, &reach, None, &mut None);
        assert_eq!(reach.tailnet(), Some(tailnet(false)));
        std::fs::remove_file(&socket).unwrap();
        // Tailscale is gone.
        step(&socket, &reach, Some(&named), &mut None);
        assert_eq!((reach.tailnet(), reach.elsewhere()), (None, None));
    }

    #[test]
    fn without_a_certificate_the_rest_still_works() {
        let socket = fake("no-cert", vec![("/localapi/v0/status", STATUS.into())]);
        let (reach, named, mut certified) = (Reach::default(), Named::default(), None);
        step(&socket, &reach, Some(&named), &mut certified);
        assert_eq!(reach.tailnet(), Some(tailnet(false)));
        let again = certified.map(|c| c.again).unwrap();
        assert!(again <= Instant::now() + CERT_AGAIN, "tried again later");
        std::fs::remove_file(&socket).unwrap();
    }
}
