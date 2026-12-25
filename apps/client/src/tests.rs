use std::net::UdpSocket;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use fernsicht_net::ReceiverStats;
use fernsicht_proto::{Codec, CodecSet, InputHeader, MAX_DATAGRAM, Packet, PadAxis, PadModel};
use fernsicht_render::overlay::StreamInfo;

use super::*;
use crate::config::{CodecChoice, offered_codecs};
use crate::failure::{Failure, FailureCode, failure_of};
use crate::hosts::{
    default_state_dir, find_host, is_address, known_addresses, printable, remember_address,
    with_default_port,
};
use crate::input::{
    InputHandle, InputLink, chord_events, pad_events_while_focused, parse_keys_command,
    window_to_stream,
};
use crate::monitors::{Monitor, MonitorList, MonitorRequest, parse_monitor_command};
use crate::network::{RateWindow, ReceivedFrame, ratio};
use crate::present::{AppLine, AppStats, timings};

#[test]
fn gamepads_follow_the_focus() {
    let input = Arc::new(InputHandle::default());
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    socket.connect(socket.local_addr().unwrap()).unwrap();
    let link = InputLink {
        socket: Arc::new(socket),
        session_id: 7,
        crypto: None,
    };
    let focused = Arc::new(AtomicBool::new(false));
    let mut send = pad_events_while_focused(input.clone(), focused.clone());
    let a = |pressed| InputEvent::PadButton {
        pad: 0,
        code: 0x130,
        pressed,
    };
    let model = InputEvent::PadModel {
        pad: 0,
        model: PadModel::DualSense,
    };
    let stick = |value| InputEvent::PadAxis {
        pad: 0,
        axis: PadAxis::LeftX,
        value,
    };
    // Said before the window has the focus, and before the session.
    send(model);
    input.connect(Some(link.clone()));
    send(a(true));
    send(stick(900));
    let later = Instant::now() + Duration::from_secs(1);
    let events = |input: &InputHandle| -> Vec<InputEvent> {
        let mut q = input.queue.lock().unwrap();
        let all = q.due(later).unwrap_or_default();
        all.iter().map(|(_, e)| *e).collect()
    };
    assert_eq!(events(&input), [model]);
    focused.store(true, Ordering::Release);
    send(a(true));
    assert_eq!(events(&input), [model, stick(900), a(true)]);
    // The next session's host does not know the pad.
    input.lost();
    input.connect(Some(link));
    assert_eq!(events(&input), [model]);
}

#[test]
fn monitor_requests_are_resolved_against_the_list() {
    let l = MonitorList {
        current: 1,
        list: [
            ("DP-2", 2560, 1440),
            ("DP-1", 2560, 1440),
            ("HDMI-A-1", 1920, 1080),
        ]
        .map(|(name, width, height)| Monitor {
            name: name.into(),
            width,
            height,
        })
        .into(),
    };
    assert_eq!(l.resolve(MonitorRequest::Next), Some(2));
    assert_eq!(l.resolve(MonitorRequest::Previous), Some(0));
    assert_eq!(l.resolve(MonitorRequest::Index(2)), Some(2));
    assert_eq!(l.resolve(MonitorRequest::Index(3)), None);
    let last = MonitorList {
        current: 2,
        ..l.clone()
    };
    assert_eq!(last.resolve(MonitorRequest::Next), Some(0), "wraps around");
    assert_eq!(MonitorList::default().resolve(MonitorRequest::Next), None);
    let v = serde_json::to_value(&l).unwrap();
    assert_eq!(v["current"], 1);
    assert_eq!(v["list"][2]["name"], "HDMI-A-1");
    assert_eq!(v["list"][0]["width"], 2560);

    assert_eq!(
        parse_monitor_command("monitor 2"),
        Some(MonitorRequest::Index(2))
    );
    assert_eq!(
        parse_monitor_command("monitor next"),
        Some(MonitorRequest::Next)
    );
    assert_eq!(
        parse_monitor_command("monitor previous"),
        Some(MonitorRequest::Previous)
    );
    for bad in ["monitor", "monitor 8", "monitor -1", "monitor x", "keys 1"] {
        assert_eq!(parse_monitor_command(bad), None, "{bad:?}");
    }
}

#[test]
fn key_combinations_from_the_menu() {
    // Ctrl+Alt+Del
    assert_eq!(
        parse_keys_command("keys 29,56,111"),
        Some(vec![29, 56, 111])
    );
    assert_eq!(parse_keys_command("keys 125"), Some(vec![125]));
    for bad in [
        "keys",
        "keys ",
        "keys 0",
        "keys 99999",
        "keys 29,29",
        "keys 1,2,3,4,5,6,7",
        // Mouse buttons are no keys: the host would refuse them.
        "keys 272",
        "keys 29,273",
        "keys a",
        "mute",
    ] {
        assert_eq!(parse_keys_command(bad), None, "{bad:?}");
    }
    let key = |code, pressed| InputEvent::Key { code, pressed };
    assert_eq!(
        chord_events(&[29, 56, 111]),
        [
            key(29, true),
            key(56, true),
            key(111, true),
            key(111, false),
            key(56, false),
            key(29, false)
        ]
    );
}

#[test]
fn auto_offers_hevc_only_where_it_is_decoded() {
    let none = |_: Codec| false;
    let hevc = |c: Codec| c == Codec::Hevc;
    let all = |_: Codec| true;
    let both = CodecSet::of(&[Codec::H264, Codec::Hevc]);
    // The GTX 1080: HEVC in hardware, no AV1.
    assert_eq!(offered_codecs(CodecChoice::Auto, hevc), both);
    assert_eq!(offered_codecs(CodecChoice::Auto, none), CodecSet::H264);
    assert_eq!(
        offered_codecs(CodecChoice::Auto, all),
        CodecSet::of(&[Codec::H264, Codec::Hevc, Codec::Av1])
    );
    assert_eq!(
        offered_codecs(CodecChoice::Av1, none),
        CodecSet::of(&[Codec::Av1])
    );
    // A choice is passed on as it is.
    assert_eq!(offered_codecs(CodecChoice::H264, hevc), CodecSet::H264);
    assert_eq!(
        offered_codecs(CodecChoice::Hevc, none),
        CodecSet::of(&[Codec::Hevc])
    );
}

#[test]
fn host_addresses_get_the_default_port() {
    assert_eq!(with_default_port("zentrale"), "zentrale:47800");
    assert_eq!(with_default_port("192.168.178.87"), "192.168.178.87:47800");
    assert_eq!(
        with_default_port("192.168.178.87:1234"),
        "192.168.178.87:1234"
    );
    assert_eq!(with_default_port("[fe80::1]:47800"), "[fe80::1]:47800");
    assert_eq!(with_default_port("[fe80::1]"), "[fe80::1]:47800");
    assert_eq!(with_default_port("fe80::1"), "fe80::1:47800");
}

#[test]
fn hosts_are_found_by_name_or_address() {
    let mut t = Trusted::default();
    t.add(Peer {
        name: "zentrale".into(),
        key: Identity::generate().public,
        address: Some("192.168.178.87:47800".into()),
        mac: None,
        tailnet: None,
        view_only: false,
        paired_at: 0,
    });
    assert!(find_host(&t, "zentrale").is_some());
    assert!(find_host(&t, "192.168.178.87").is_some());
    assert!(find_host(&t, "192.168.178.87:47800").is_some());
    assert!(find_host(&t, "192.168.178.88").is_none());
    assert!(find_host(&t, "bazzite").is_none());
}

#[test]
fn a_name_cannot_pose_as_an_address_or_another_device() {
    let peer = |name: &str, address: &str| Peer {
        name: name.into(),
        key: Identity::generate().public,
        address: Some(address.into()),
        mac: None,
        tailnet: None,
        view_only: false,
        paired_at: 0,
    };
    let mut t = Trusted::default();
    // Paired first: a host that calls itself like the other's address.
    t.add(peer("192.168.178.87:47800", "192.168.178.66:47800"));
    t.add(peer("zentrale", "192.168.178.87:47800"));
    let zentrale = t.peers[1].key;
    assert_eq!(
        find_host(&t, "192.168.178.87:47800").map(|p| p.key),
        Some(zentrale)
    );
    // The key picks for sure.
    assert_eq!(
        find_host(&t, &zentrale.fingerprint()).map(|p| p.key),
        Some(zentrale)
    );
    // Two devices with one name: neither, rather than the wrong one.
    t.add(peer("zentrale", "192.168.178.90:47800"));
    assert!(find_host(&t, "zentrale").is_none());
    assert!(is_address("192.168.178.87") && is_address("[fe80::1]:47800"));
    assert!(!is_address("zentrale.local"));
    assert_eq!(printable("ze\u{1b}[2Jntrale"), "ze\u{fffd}[2Jntrale");
}

#[test]
fn an_address_is_kept_only_after_a_session_with_it() {
    let key = Identity::generate().public;
    let mut t = Trusted::default();
    t.add(Peer {
        name: "zentrale".into(),
        key,
        address: Some("192.168.178.87:47800".into()),
        mac: None,
        tailnet: None,
        view_only: false,
        paired_at: 0,
    });
    // Nothing new, or not a paired host: nothing to keep.
    assert!(remember_address(&t, &key, "192.168.178.87:47800", None, None).is_none());
    let other = Identity::generate().public;
    assert!(remember_address(&t, &other, "192.168.178.66:47800", None, None).is_none());
    // A session at a new address (DHCP) went through: that one is kept.
    let mac = Some("b4:2e:99:0a:0b:0c".to_owned());
    let t = remember_address(&t, &key, "192.168.178.90:47800", mac.clone(), None).unwrap();
    assert_eq!(t.peers[0].address.as_deref(), Some("192.168.178.90:47800"));
    assert_eq!(t.peers[0].mac, mac);
    // Through a VPN its network card is not seen: the one known stays.
    let t = remember_address(&t, &key, "10.0.0.2:47800", None, None).unwrap();
    assert_eq!(t.peers[0].mac, mac);
}

#[test]
fn the_tailscale_address_is_kept_beside_the_one_at_home() {
    let key = Identity::generate().public;
    let mut t = Trusted::default();
    t.add(Peer {
        name: "zentrale".into(),
        key,
        address: Some("192.168.178.87:47800".into()),
        tailnet: None,
        mac: None,
        view_only: false,
        paired_at: 0,
    });
    let vpn = "100.101.102.103:47800";
    let told = |t: &Trusted, at: &str| {
        remember_address(t, &key, at, None, Some(vpn.into())).unwrap_or(t.clone())
    };
    let t = told(&t, "192.168.178.87:47800");
    assert_eq!(t.peers[0].tailnet.as_deref(), Some(vpn));
    // A session from outside: where it is at home stays.
    assert_eq!(told(&t, vpn), t);
    // Tailscale is off now: its address is kept for later.
    let home = "192.168.178.90:47800";
    let t = remember_address(&t, &key, home, None, None).unwrap();
    let peer = &t.peers[0];
    assert_eq!(peer.tailnet.as_deref(), Some(vpn));
    assert_eq!(find_host(&t, "100.101.102.103").map(|p| p.key), Some(key));
    // The LAN is tried first, whichever way the host was found.
    assert_eq!(known_addresses(home, peer), [home, vpn]);
    assert_eq!(known_addresses(vpn, peer), [home, vpn]);
    assert_eq!(
        known_addresses("192.168.178.91:47800", peer),
        ["192.168.178.91:47800", home, vpn]
    );
}

#[test]
fn the_state_dir_follows_xdg() {
    let d = default_state_dir();
    let name = if cfg!(windows) {
        "Fernsicht"
    } else {
        "fernsicht"
    };
    assert!(d.ends_with(name), "{d:?}");
}

#[test]
fn window_positions_map_onto_the_stream() {
    // Same aspect: corners are corners.
    assert_eq!(
        window_to_stream((0.0, 0.0), (1280, 720), (2560, 1440)),
        Some((0, 0))
    );
    assert_eq!(
        window_to_stream((1280.0, 720.0), (1280, 720), (2560, 1440)),
        Some((65535, 65535))
    );
    assert_eq!(
        window_to_stream((640.0, 360.0), (1280, 720), (2560, 1440)),
        Some((32768, 32768))
    );
    // 16:9 stream in a square window: bars above and below.
    let sq = (1000, 1000);
    assert_eq!(
        window_to_stream((500.0, 100.0), sq, (1920, 1080)),
        None,
        "on the bar"
    );
    assert_eq!(
        window_to_stream((500.0, 218.75), sq, (1920, 1080)),
        Some((32768, 0))
    );
    assert_eq!(
        window_to_stream((500.0, 781.25), sq, (1920, 1080)),
        Some((32768, 65535))
    );
    assert_eq!(window_to_stream((-1.0, 500.0), sq, (1920, 1080)), None);
}

#[test]
fn input_goes_out_the_moment_it_is_pushed() {
    let host = UdpSocket::bind("127.0.0.1:0").unwrap();
    host.set_read_timeout(Some(Duration::from_millis(500)))
        .unwrap();
    let client = UdpSocket::bind("127.0.0.1:0").unwrap();
    client.connect(host.local_addr().unwrap()).unwrap();
    let input = InputHandle::default();
    let key = InputEvent::Key {
        code: 30,
        pressed: true,
    };
    // Before the session: nothing sent, now or later.
    input.push(key);
    let mut buf = [0u8; MAX_DATAGRAM];
    host.set_nonblocking(true).unwrap();
    assert!(host.recv(&mut buf).is_err());
    host.set_nonblocking(false).unwrap();
    // With the session: it goes at once.
    input.connect(Some(InputLink {
        socket: Arc::new(client),
        session_id: 7,
        crypto: None,
    }));
    input.push(key);
    let n = host.recv(&mut buf).expect("sent without the network loop");
    let Ok(Packet::Input(h, body)) = Packet::decode(&buf[..n]) else {
        panic!("not input")
    };
    assert_eq!(h.session_id, 7);
    assert_eq!(InputHeader::events(body).count(), 1);
    // After the session: nothing goes out any more.
    input.connect(None);
    input.push(key);
    host.set_nonblocking(true).unwrap();
    assert!(host.recv(&mut buf).is_err());
}

#[test]
fn the_input_handle_waits_for_the_stream_size() {
    let h = InputHandle::default();
    assert_eq!(h.pointer_at((10.0, 10.0), (100, 100)), None);
    h.set_stream((100, 100));
    assert!(matches!(
        h.pointer_at((50.0, 50.0), (100, 100)),
        Some(InputEvent::MouseAbs { .. })
    ));
}

#[test]
fn rate_window_publishes_ratios() {
    let mut w = RateWindow::new();
    w.bytes = 1_000_000;
    w.frames = 60;
    w.add(&ReceiverStats {
        packets_received: 990,
        packets_lost: 10,
        frames_completed: 59,
        frames_dropped: 1,
        ..ReceiverStats::default()
    });
    let mut info = StreamInfo::default();
    w.publish(&mut info, Codec::H264, Some(500));
    assert_eq!(info.codec, Codec::H264);
    assert!((info.loss_before_fec - 0.01).abs() < 1e-6);
    assert!((info.loss_after_fec - 1.0 / 60.0).abs() < 1e-6);
    assert_eq!(info.rtt_us, Some(500));
    assert!(info.fps > 0.0 && info.bitrate_bps > 0);
    assert_eq!(ratio(1, 0), 0.0);
}

#[test]
fn frame_timings_are_put_on_the_clients_clock() {
    let mut rf = ReceivedFrame::empty();
    rf.header.capture_us = 10_000;
    rf.header.capture_ready_delta_us = 1_000;
    rf.header.encoded_delta_us = 3_000;
    rf.completed_us = 9_000;
    // The host's clock runs 4 ms ahead of ours.
    rf.offset_us = 4_000;
    let t = timings(&rf, 11_000, 12_500);
    assert_eq!(
        (t.captured, t.capture_ready, t.encoded),
        (6_000, 7_000, 9_000)
    );
    assert_eq!(
        (t.received, t.decoded, t.presented),
        (9_000, 11_000, 12_500)
    );
}

#[test]
fn the_app_gets_the_overlay_and_the_monitors_in_one_object() {
    let line = AppStats {
        overlay: fernsicht_render::overlay::Stats {
            codec: "AV1".into(),
            fps: 60.0,
            ..Default::default()
        },
        monitors: None,
        gaming: false,
        muted: false,
    };
    let v = serde_json::to_value(&line).unwrap();
    assert_eq!(v["codec"], "AV1");
    assert_eq!(v["stagesUs"]["network"], 0);
    assert!(
        v.get("monitors").is_none(),
        "left out until the host lists them"
    );
    let with = AppStats {
        monitors: Some(MonitorList {
            current: 0,
            list: vec![Monitor {
                name: "DP-1".into(),
                width: 2560,
                height: 1440,
            }],
        }),
        ..line
    };
    let text = serde_json::to_string(&with).unwrap();
    assert!(text.contains(r#""monitors":{"current":0,"list":[{"name":"DP-1""#));
    assert_eq!(serde_json::from_str::<AppStats>(&text).unwrap(), with);
}

#[test]
fn failures_keep_their_code_through_context_and_the_app_line() {
    let e = anyhow::Error::new(
        Failure::rejected(fernsicht_proto::RejectReason::NotPaired).at("192.0.2.1:47800"),
    )
    .context("streaming");
    let f = failure_of(&e);
    assert_eq!(f.code, FailureCode::NotPaired);
    assert!(
        f.message
            .starts_with("streaming: 192.0.2.1:47800: this device is not paired"),
        "{f}"
    );
    assert_eq!(failure_of(&anyhow::anyhow!("odd")).code, FailureCode::Other);

    let line = serde_json::to_string(&AppLine::Failed { failure: f.clone() }).unwrap();
    assert!(
        line.starts_with(r#"{"failure":{"code":"not-paired","#),
        "{line}"
    );
    assert_eq!(
        serde_json::from_str::<AppLine>(&line).unwrap(),
        AppLine::Failed { failure: f }
    );
    let stats = serde_json::to_string(&AppStats {
        overlay: Default::default(),
        monitors: None,
        gaming: false,
        muted: false,
    })
    .unwrap();
    assert!(matches!(
        serde_json::from_str::<AppLine>(&stats).unwrap(),
        AppLine::Stats(_)
    ));
}

#[test]
fn the_picture_scale_is_window_pixels_per_host_pixel() {
    use crate::input::picture_scale;
    // A 2560×1440 screen streamed at 1920×1080 into a 1280×720 window.
    assert!((picture_scale((1280, 720), (1920, 1080), (2560, 1440)) - 0.5).abs() < 1e-9);
    // Letterboxed: a tall window, the width decides.
    assert!((picture_scale((1920, 2000), (1920, 1080), (1920, 1080)) - 1.0).abs() < 1e-9);
    // Not known yet: as it is.
    assert_eq!(picture_scale((800, 600), (0, 0), (1920, 1080)), 1.0);
}

#[test]
fn nacks_go_out_where_the_answer_comes_within_two_frames() {
    use crate::congestion::{MAX_NACKS_PER_FRAME, nack_hold, nacks};
    let frame = Duration::from_micros(16_667);
    let hold = |rtt, refresh| nack_hold(rtt, frame, refresh);
    assert_eq!(hold(Some(400), false), Some(500 + 8_333), "a LAN");
    assert!(hold(Some(20_000), false).is_some(), "the next town");
    assert!(hold(Some(20_000), true).is_none(), "the refresh is sooner");
    assert!(hold(Some(40_000), false).is_none(), "across the internet");
    assert!(hold(None, false).is_none(), "before the clock is synced");

    let shards: Vec<_> = (0..300)
        .map(|i| fernsicht_proto::ShardRef {
            group: i / 100,
            shard: i % 100,
        })
        .collect();
    let sent: Vec<_> = nacks(9, 41, &shards).collect();
    assert_eq!(
        sent.len(),
        MAX_NACKS_PER_FRAME,
        "a blackout is a keyframe's job"
    );
    assert_eq!(
        sent[0].shards(),
        &shards[..fernsicht_proto::MAX_NACK_SHARDS]
    );
    assert!(sent.iter().all(|n| (n.session_id, n.frame_id) == (9, 41)));
    assert_eq!(nacks(9, 41, &shards[..3]).count(), 1);
}

#[test]
fn a_frames_queue_sample_spans_encoder_to_first_packet() {
    let h = fernsicht_proto::VideoHeader {
        capture_us: 10_000,
        encoded_delta_us: 2_500,
        ..Default::default()
    };
    // The clocks' offset stays in the sample (QueueDelay takes it out):
    // here the client's clock is behind, the sample negative.
    assert_eq!(crate::congestion::queue_sample(&h, 3_000), 3_000 - 12_500);
}

#[test]
fn ten_bit_is_offered_for_what_the_chosen_decoder_takes() {
    use crate::network::ten_bit_codecs;
    let offered = CodecSet::of(&[Codec::H264, Codec::Hevc, Codec::Av1]);
    // A GTX 1080: HEVC Main 10, no AV1 at all.
    let gtx = ten_bit_codecs(CodecSet::of(&[Codec::H264, Codec::Hevc]), |c| {
        c == Codec::Hevc
    });
    assert_eq!(gtx, CodecSet::of(&[Codec::Hevc]));
    // H.264 never, whatever the decoder says; nothing not offered.
    assert_eq!(
        ten_bit_codecs(offered, |_| true),
        CodecSet::of(&[Codec::Hevc, Codec::Av1])
    );
    assert_eq!(ten_bit_codecs(CodecSet::H264, |_| true), CodecSet::EMPTY);
}

#[test]
fn what_is_typed_without_a_session_is_never_sent() {
    let input = InputHandle::default();
    let key = |code| InputEvent::Key {
        code,
        pressed: true,
    };
    let waiting = || input.queue.lock().unwrap().due(Instant::now()).is_some();
    input.push(key(17));
    assert!(!waiting(), "before the first session");
    input.queue.lock().unwrap().push(key(17));
    input.lost();
    assert!(!waiting(), "from the lost session");
    input.push(key(18));
    assert!(!waiting(), "while the host is away");
}

#[test]
fn the_app_is_told_when_the_host_is_away() {
    let line = serde_json::to_string(&AppLine::Away { away: true }).unwrap();
    assert_eq!(line, r#"{"away":true}"#);
    assert_eq!(
        serde_json::from_str::<AppLine>(&line).unwrap(),
        AppLine::Away { away: true }
    );
}
