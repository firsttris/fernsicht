//! Pairing and encrypted sessions between the real host agent and client.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use fernsicht_client::{
    ClientConfig, ClientSecurity, Identity, InputEvent, InputHandle, Trusted, pair, run,
};
use fernsicht_e2e::{Host, ImpairedLink, Impairment, exclusive};
use fernsicht_host_agent::{HostConfig, HostSecurity, InputKind};
use fernsicht_input::Recorder;

fn host_security() -> Arc<HostSecurity> {
    Arc::new(HostSecurity::new(
        Identity::generate(),
        "zentrale",
        Trusted::default(),
        None,
    ))
}

fn client_cfg(addr: String, security: Option<Arc<ClientSecurity>>, secs: f32) -> ClientConfig {
    ClientConfig {
        host: addr,
        width: 640,
        height: 360,
        duration: Some(Duration::from_secs_f32(secs)),
        host_timeout: Duration::from_secs(2),
        security,
        ..ClientConfig::default()
    }
}

#[test]
fn pair_then_stream_and_type_encrypted() {
    let _serial = exclusive();
    let sec = host_security();
    sec.open_pairing("246810");
    let recorder = Recorder::default();
    let host = Host::start(HostConfig {
        security: Some(sec.clone()),
        input: InputKind::Record(recorder.clone()),
        ..HostConfig::default()
    });
    let me = Identity::generate();
    let peer = pair(&host.addr().to_string(), "246810", &me, "bazzite").unwrap();
    assert_eq!(peer.key, sec.public_key());
    assert_eq!(peer.name, "zentrale");
    assert_eq!(
        peer.address.as_deref(),
        Some(host.addr().to_string().as_str())
    );
    assert_eq!(sec.paired().len(), 1);

    let input = Arc::new(InputHandle::default());
    let typing = input.clone();
    let type_two_keys = move |_| {
        for (code, pressed) in [(30, true), (30, false), (48, true), (48, false)] {
            typing.push(InputEvent::Key { code, pressed });
        }
    };
    let mut cfg = client_cfg(
        host.addr().to_string(),
        Some(Arc::new(ClientSecurity {
            identity: me,
            host: peer.key,
        })),
        2.0,
    );
    cfg.input = Some(input);
    cfg.hud.on_session(type_two_keys);
    let s = run(cfg, Arc::new(AtomicBool::new(false))).unwrap();
    assert!(s.frames_presented > 60, "{s:?}");
    assert!(s.cursor_shapes >= 1 && s.cursor_positions > 60, "{s:?}");
    assert!(s.rtt_us.is_some(), "sealed clock pings work");
    host.stop();
    assert_eq!(recorder.0.lock().unwrap().len(), 4, "all keys arrived once");
}

#[test]
fn a_device_that_may_only_watch_gets_the_picture_and_controls_nothing() {
    let _serial = exclusive();
    let sec = host_security();
    let recorder = Recorder::default();
    let host = Host::start(HostConfig {
        security: Some(sec.clone()),
        input: InputKind::Record(recorder.clone()),
        ..HostConfig::default()
    });
    let addr = host.addr().to_string();
    let paired = |name: &str| {
        sec.open_pairing("246810");
        let identity = Identity::generate();
        let key = identity.public;
        let host = pair(&addr, "246810", &identity, name).unwrap().key;
        (key, Arc::new(ClientSecurity { identity, host }))
    };
    let ((_, tablet), (_, pc)) = (paired("tablet"), paired("pc"));
    sec.set_view_only("tablet", true).unwrap();

    // A key pressed on the watching device, and what its session was told.
    let session = |who: &Arc<ClientSecurity>, secs: f32, take_over: bool| {
        let input = Arc::new(InputHandle::default());
        let typing = input.clone();
        let mut cfg = client_cfg(addr.clone(), Some(who.clone()), secs);
        cfg.input = Some(input);
        cfg.take_over = take_over;
        let told = Arc::new(AtomicBool::new(false));
        let tell = told.clone();
        cfg.hud.on_session(move |view_only| {
            tell.store(view_only, Ordering::Relaxed);
            typing.push(InputEvent::Key {
                code: 30,
                pressed: true,
            });
        });
        (run(cfg, Arc::new(AtomicBool::new(false))), told)
    };
    let typed = || recorder.0.lock().unwrap().len();

    let (s, told) = session(&tablet, 1.0, false);
    assert!(s.unwrap().frames_presented > 20);
    assert!(told.load(Ordering::Relaxed), "the client is told");
    assert_eq!(typed(), 0, "nothing reaches the desktop");

    std::thread::scope(|scope| {
        // It cannot end the session of another device either.
        let other = scope.spawn(|| session(&pc, 3.0, false));
        while typed() == 0 {
            std::thread::sleep(Duration::from_millis(20));
        }
        let refused = session(&tablet, 1.0, true).0.unwrap_err().to_string();
        assert!(refused.contains("using the host"), "{refused}");
        assert!(!other.is_finished());
        // Taking the rights away ends a running session.
        let began = std::time::Instant::now();
        sec.set_view_only("pc", true).unwrap();
        let _ = other.join().unwrap();
        assert!(began.elapsed() < Duration::from_millis(1500));
    });
    host.stop();
}

#[test]
fn a_wrong_pin_and_an_unpaired_client_get_clear_errors() {
    let _serial = exclusive();
    let sec = host_security();
    let host = Host::start(HostConfig {
        security: Some(sec.clone()),
        ..HostConfig::default()
    });
    let addr = host.addr().to_string();
    let me = Identity::generate();
    let e = pair(&addr, "111111", &me, "c").unwrap_err().to_string();
    assert!(e.contains("not in pairing mode"), "{e}");
    sec.open_pairing("111111");
    let e = pair(&addr, "111112", &me, "c").unwrap_err().to_string();
    assert!(e.contains("wrong PIN"), "{e}");

    // Knows the host's key but was never paired.
    let cfg = client_cfg(
        addr,
        Some(Arc::new(ClientSecurity {
            identity: me,
            host: sec.public_key(),
        })),
        2.0,
    );
    let e = run(cfg, Arc::new(AtomicBool::new(false)))
        .unwrap_err()
        .to_string();
    assert!(e.contains("not paired"), "{e}");
    host.stop();
}

#[test]
fn an_impostor_host_cannot_take_the_session() {
    let _serial = exclusive();
    // The client expects one host key; a host with another key cannot
    // even read the handshake, so the client gets nothing and gives up.
    let host = Host::start(HostConfig {
        security: Some(host_security()),
        ..HostConfig::default()
    });
    let cfg = client_cfg(
        host.addr().to_string(),
        Some(Arc::new(ClientSecurity {
            identity: Identity::generate(),
            host: Identity::generate().public,
        })),
        3.0,
    );
    let e = run(cfg, Arc::new(AtomicBool::new(false)))
        .unwrap_err()
        .to_string();
    assert!(e.contains("no packets"), "{e}");
    host.stop();
}

#[test]
fn pairing_and_a_secure_session_survive_loss() {
    let _serial = exclusive();
    let sec = host_security();
    sec.open_pairing("135790");
    let host = Host::start(HostConfig {
        security: Some(sec.clone()),
        ..HostConfig::default()
    });
    // 30 % lost both ways: every step is resent until it gets through.
    let link = ImpairedLink::start(host.addr(), Impairment::loss(0.3), Impairment::loss(0.3), 9);
    let me = Identity::generate();
    let peer = pair(&link.addr().to_string(), "135790", &me, "laptop").unwrap();
    let s = run(
        client_cfg(
            link.addr().to_string(),
            Some(Arc::new(ClientSecurity {
                identity: me,
                host: peer.key,
            })),
            3.0,
        ),
        Arc::new(AtomicBool::new(false)),
    )
    .unwrap();
    assert!(s.session_id.is_some() && s.frames_presented > 0, "{s:?}");
    drop(link);
    host.stop();
}

/// Sends forged packets "from the host" every `every` until `stop`.
fn forging(
    link: &Arc<ImpairedLink>,
    every: Duration,
    stop: &Arc<AtomicBool>,
    packets: Vec<Vec<u8>>,
) -> std::thread::JoinHandle<()> {
    let (link, stop) = (link.clone(), stop.clone());
    std::thread::spawn(move || {
        while !stop.load(std::sync::atomic::Ordering::Relaxed) {
            for p in &packets {
                link.forge_to_client(p);
            }
            std::thread::sleep(every);
        }
    })
}

#[test]
fn forged_packets_neither_stop_nor_end_a_secure_session() {
    use fernsicht_proto::{Bye, Handshake, RejectReason};
    let _serial = exclusive();
    let sec = host_security();
    sec.open_pairing("112233");
    let host = Host::start(HostConfig {
        security: Some(sec.clone()),
        ..HostConfig::default()
    });
    let link = Arc::new(ImpairedLink::start(
        host.addr(),
        Impairment::none(),
        Impairment::none(),
        3,
    ));
    let me = Identity::generate();
    let peer = pair(&link.addr().to_string(), "112233", &me, "laptop").unwrap();
    // From the start: forged handshake answers, rejections and goodbyes
    // with the host's address, as someone on the LAN could send them.
    let mut buf = [0u8; 256];
    let packet = |n: usize, buf: &[u8; 256]| buf[..n].to_vec();
    let n = Handshake {
        reply: true,
        message: &[7u8; 96],
    }
    .encode(&mut buf);
    let forged_answer = packet(n, &buf);
    let n = RejectReason::NotPaired.encode(&mut buf);
    let reject = packet(n, &buf);
    let n = Bye {
        session_id: 0,
        reason: None,
    }
    .encode(&mut buf);
    let bye = packet(n, &buf);
    let stop = Arc::new(AtomicBool::new(false));
    // The link learns the client's address from its first packet.
    let forger = {
        let link = link.clone();
        let stop = stop.clone();
        std::thread::spawn(move || {
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                link.forge_to_client(&forged_answer);
                std::thread::sleep(Duration::from_millis(1));
            }
        })
    };
    let rejecter = forging(&link, Duration::from_millis(50), &stop, vec![reject, bye]);
    let s = run(
        client_cfg(
            link.addr().to_string(),
            Some(Arc::new(ClientSecurity {
                identity: me,
                host: peer.key,
            })),
            2.5,
        ),
        Arc::new(AtomicBool::new(false)),
    );
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    forger.join().unwrap();
    rejecter.join().unwrap();
    let s = s.expect("the forged packets ended the session");
    assert!(s.frames_presented > 100, "{s:?}");
    drop(link);
    host.stop();
}

#[test]
fn garbage_does_not_keep_a_silent_host_alive() {
    let _serial = exclusive();
    let sec = host_security();
    sec.open_pairing("445566");
    let host = Host::start(HostConfig {
        security: Some(sec.clone()),
        ..HostConfig::default()
    });
    // The host's packets stop after a second; garbage keeps coming.
    let down = Impairment {
        blackout: Some((Duration::from_secs(1), Duration::from_secs(30))),
        ..Impairment::none()
    };
    let link = Arc::new(ImpairedLink::start(
        host.addr(),
        down,
        Impairment::none(),
        5,
    ));
    let me = Identity::generate();
    let peer = {
        // Pairing straight to the host (the blackout would stop it).
        pair(&host.addr().to_string(), "445566", &me, "laptop").unwrap()
    };
    let stop = Arc::new(AtomicBool::new(false));
    let noise = forging(
        &link,
        Duration::from_millis(50),
        &stop,
        vec![vec![0xf5, 1, 99, 0, 1, 2, 3]],
    );
    let started = std::time::Instant::now();
    let r = run(
        client_cfg(
            link.addr().to_string(),
            Some(Arc::new(ClientSecurity {
                identity: me,
                host: peer.key,
            })),
            10.0,
        ),
        Arc::new(AtomicBool::new(false)),
    );
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    noise.join().unwrap();
    let e = r.expect_err("garbage kept the session alive");
    assert!(e.to_string().contains("no packets from"), "{e:#}");
    assert!(started.elapsed() < Duration::from_secs(6));
    drop(link);
    host.stop();
}

#[test]
fn hosts_are_found_and_tell_about_themselves() {
    use fernsicht_client::discover::discover;
    use fernsicht_host_agent::HostDescription;
    let _serial = exclusive();
    let sec = host_security();
    let host = Host::start(HostConfig {
        security: Some(sec.clone()),
        description: HostDescription {
            os: "Bazzite".into(),
            gpu: "Radeon RX 7700 XT / 7800 XT · H.264".into(),
        },
        ..HostConfig::default()
    });
    let look = || discover(&[host.addr()], Duration::from_millis(300)).unwrap();
    let found = look();
    assert_eq!(found.len(), 1, "{found:?}");
    let f = &found[0];
    assert_eq!(
        (f.name.as_str(), f.key, f.addr),
        ("zentrale", sec.public_key(), host.addr())
    );
    assert_eq!(f.os, "Bazzite");
    assert_eq!(f.gpu, "Radeon RX 7700 XT / 7800 XT · H.264");
    assert!(!f.pairing && !f.busy);

    // Pairing open shows; so does a connected client.
    sec.open_pairing("135790");
    assert!(look()[0].pairing);
    let me = Identity::generate();
    let peer = pair(&host.addr().to_string(), "135790", &me, "bazzite").unwrap();
    assert!(!look()[0].pairing, "closed after pairing");
    let cfg = client_cfg(
        host.addr().to_string(),
        Some(Arc::new(ClientSecurity {
            identity: me,
            host: peer.key,
        })),
        2.0,
    );
    let client = std::thread::spawn(move || run(cfg, Arc::new(AtomicBool::new(false))));
    std::thread::sleep(Duration::from_millis(700));
    assert!(look()[0].busy, "a session is running");
    assert!(client.join().unwrap().unwrap().frames_presented > 30);
    host.stop();

    // The library's insecure test host has no key and stays silent.
    let open = Host::start(HostConfig::default());
    assert!(
        discover(&[open.addr()], Duration::from_millis(200))
            .unwrap()
            .is_empty()
    );
    open.stop();
}

/// Away from home: the host told its Tailscale address in a session, and
/// the next one finds it there when nobody answers at the old address.
#[test]
fn a_host_is_found_again_at_the_address_it_told() {
    use std::io::{Read, Write};
    let _serial = exclusive();
    let sec = host_security();
    // The machine's own address stands in for the one in the tailnet (the
    // host answers from it, as it would there).
    let away = std::net::UdpSocket::bind("0.0.0.0:0").unwrap();
    let away = match away.connect("192.0.2.1:9") {
        Ok(()) => away.local_addr().unwrap().ip().to_string(),
        Err(_) => "127.0.0.1".into(),
    };
    let status = format!(
        r#"{{"BackendState":"Running","CertDomains":null,
            "Self":{{"DNSName":"zentrale.tail1.ts.net.","TailscaleIPs":["{away}"]}}}}"#
    );
    let socket = std::env::temp_dir().join(format!("fs-e2e-ts-{}", std::process::id()));
    let _ = std::fs::remove_file(&socket);
    let tailscale = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    std::thread::spawn(move || {
        for mut s in tailscale.incoming().map_while(Result::ok) {
            let _ = s.read(&mut [0u8; 1024]);
            let _ = write!(s, "HTTP/1.0 200 OK\r\n\r\n{status}");
        }
    });
    let host = Host::start_at(
        "0.0.0.0:0",
        HostConfig {
            security: Some(sec.clone()),
            tailscale: Some(socket.clone()),
            ..HostConfig::default()
        },
    );
    let port = host.addr().port();
    let home = format!("localhost:{port}");
    sec.open_pairing("246810");
    let me = Identity::generate();
    let peer = pair(&home, "246810", &me, "laptop").unwrap();
    let security = Arc::new(ClientSecurity {
        identity: me,
        host: peer.key,
    });
    let session = |addresses: Vec<String>, secs: f32| {
        let cfg = ClientConfig {
            addresses,
            ..client_cfg(home.clone(), Some(security.clone()), secs)
        };
        run(cfg, Arc::new(AtomicBool::new(false))).unwrap()
    };
    // Long enough for the address to be sent again, should one get lost.
    let first = session(Vec::new(), 5.0);
    let vpn = format!("{away}:{port}");
    assert_eq!(first.elsewhere.map(|a| a.to_string()), Some(vpn.clone()));
    assert_eq!(first.host, home);

    let nobody = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let gone = nobody.local_addr().unwrap().to_string();
    let second = session(vec![gone, vpn.clone()], 1.5);
    assert_eq!(second.host, vpn);
    assert!(second.frames_presented > 0, "{second:?}");
    host.stop();
    let _ = std::fs::remove_file(&socket);
}
