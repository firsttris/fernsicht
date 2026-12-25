//! The client against a scripted fake host: handshake, clock sync,
//! feedback, timeouts and corrupt streams.

use std::net::UdpSocket;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use fernsicht_capture::{Frame, PixelFormat};
use fernsicht_client::{
    ClientConfig, CodecChoice, FailureCode, MonitorRequest, PresenterFactory, RunSummary,
    failure_of, run, run_with,
};
use fernsicht_codec::synthetic::SyntheticEncoder;
use fernsicht_codec::{DecodedFrame, EncodedFrame, Encoder, Picture, PictureKind};
use fernsicht_core::latency::Stage;
use fernsicht_core::now_us;
use fernsicht_net::{FecConfig, FrameMeta, Packetizer};
use fernsicht_proto::*;
use fernsicht_render::{Over, Panel, Presenter};

/// How the fake host behaves.
#[derive(Clone)]
struct Script {
    /// Ignore this many Hellos before answering.
    ignore_hellos: u32,
    /// Host clock = client clock + this (same process, same epoch).
    clock_offset_us: i64,
    /// Send video at ~60 fps once the session is up.
    stream: bool,
    /// Flip a byte in every n-th frame (0 = never).
    corrupt_every: u32,
    /// Send `Bye` after this many frames.
    bye_after: Option<u32>,
    bye_reason: Option<ByeReason>,
    /// Stop answering anything after this long.
    go_silent_after: Option<Duration>,
    /// Be back after this long, as a new process: another session, its
    /// frames counted from 0.
    back_after: Option<Duration>,
    /// Announce two monitors after the ack.
    monitors: bool,
    /// Rumble pad 2 after the ack (and send one of another session).
    rumble: bool,
}

impl Default for Script {
    fn default() -> Self {
        Self {
            ignore_hellos: 0,
            clock_offset_us: 0,
            stream: true,
            corrupt_every: 0,
            bye_after: None,
            bye_reason: None,
            go_silent_after: None,
            back_after: None,
            monitors: false,
            rumble: false,
        }
    }
}

#[derive(Default)]
struct Observed {
    hellos: u32,
    /// The codecs offered in the last Hello.
    codecs: Option<CodecSet>,
    selected: Vec<SelectMonitor>,
    pings: u32,
    feedback: Vec<Feedback>,
    byes: Vec<Bye>,
}

struct FakeHost {
    addr: String,
    stop: Arc<AtomicBool>,
    seen: Arc<Mutex<Observed>>,
    thread: Option<JoinHandle<()>>,
}

const SESSION: u32 = 0xABCD_0001;

impl FakeHost {
    fn start(script: Script) -> Self {
        let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
        sock.set_read_timeout(Some(Duration::from_millis(2)))
            .unwrap();
        let addr = sock.local_addr().unwrap().to_string();
        let stop = Arc::new(AtomicBool::new(false));
        let seen = Arc::new(Mutex::new(Observed::default()));
        let thread = {
            let (stop, seen) = (stop.clone(), seen.clone());
            std::thread::spawn(move || serve(sock, script, &stop, &seen))
        };
        Self {
            addr,
            stop,
            seen,
            thread: Some(thread),
        }
    }

    fn finish(mut self) -> Observed {
        self.stop.store(true, Ordering::Relaxed);
        self.thread.take().unwrap().join().unwrap();
        std::mem::take(&mut *self.seen.lock().unwrap())
    }
}

fn serve(sock: UdpSocket, script: Script, stop: &AtomicBool, seen: &Mutex<Observed>) {
    let started = Instant::now();
    let host_now = || (now_us() as i64 + script.clock_offset_us) as u64;
    let mut buf = [0u8; 2048];
    let mut out = [0u8; MAX_DATAGRAM];
    let mut peer = None;
    let mut encoder = SyntheticEncoder::new(4_000, 60);
    let mut packetizer = Packetizer::new(FecConfig::default()).unwrap();
    let mut encoded = EncodedFrame::default();
    let mut frame = Frame::new(320, 240, PixelFormat::Nv12);
    let mut frame_id = 0u32;
    let mut next_frame = Instant::now();
    let mut session = SESSION;

    while !stop.load(Ordering::Relaxed) {
        let silent = script
            .go_silent_after
            .is_some_and(|d| started.elapsed() > d)
            && script.back_after.is_none_or(|d| started.elapsed() < d);
        if session == SESSION && script.back_after.is_some_and(|d| started.elapsed() >= d) {
            session += 1;
            peer = None;
            frame_id = 0;
            next_frame = Instant::now();
            encoder = SyntheticEncoder::new(4_000, 60);
        }
        if let Ok((n, from)) = sock.recv_from(&mut buf)
            && !silent
        {
            let recv = host_now();
            let mut seen = seen.lock().unwrap();
            match Packet::decode(&buf[..n]) {
                Ok(Packet::Hello(hello)) => {
                    seen.hellos += 1;
                    seen.codecs = Some(hello.codecs);
                    if seen.hellos > script.ignore_hellos {
                        peer = Some(from);
                        let ack = HelloAck {
                            session_id: session,
                            width: 320,
                            height: 240,
                            fps: 60,
                            codec: Codec::Synthetic,
                            refresh: false,
                            view_only: false,
                        };
                        let n = ack.encode(&mut out);
                        sock.send_to(&out[..n], from).unwrap();
                        if script.monitors {
                            let list = [
                                Monitor {
                                    name: "DP-2",
                                    width: 2560,
                                    height: 1440,
                                },
                                Monitor {
                                    name: "DP-1",
                                    width: 2560,
                                    height: 1440,
                                },
                            ];
                            let current = seen.selected.last().map_or(0, |m| m.index);
                            let n = Monitors::encode(session, current, &list, &mut out);
                            sock.send_to(&out[..n], from).unwrap();
                        }
                        if script.rumble {
                            for session_id in [session ^ 1, session] {
                                let r = Rumble {
                                    session_id,
                                    pad: 1,
                                    low: 0xc000,
                                    high: 0x3000,
                                    duration_ms: 250,
                                };
                                let n = r.encode(&mut out);
                                sock.send_to(&out[..n], from).unwrap();
                            }
                        }
                    }
                }
                Ok(Packet::SelectMonitor(m)) => seen.selected.push(m),
                Ok(Packet::ClockPing(p)) => {
                    seen.pings += 1;
                    let pong = ClockPong {
                        seq: p.seq,
                        client_send_us: p.client_send_us,
                        host_recv_us: recv,
                        host_send_us: host_now(),
                    };
                    let n = pong.encode(&mut out);
                    sock.send_to(&out[..n], from).unwrap();
                }
                Ok(Packet::Feedback(f)) => {
                    if f.request_keyframe {
                        encoder.request_keyframe();
                    }
                    seen.feedback.push(f);
                }
                Ok(Packet::Bye(b)) => seen.byes.push(b),
                _ => {}
            }
        }

        let Some(peer) = peer else { continue };
        if silent || !script.stream || Instant::now() < next_frame {
            continue;
        }
        if script.bye_after.is_some_and(|n| frame_id >= n) {
            let n = Bye {
                session_id: session,
                reason: script.bye_reason,
            }
            .encode(&mut out);
            sock.send_to(&out[..n], peer).unwrap();
            return;
        }
        next_frame += Duration::from_micros(16_667);
        frame.seq = u64::from(frame_id);
        frame.capture_us = host_now();
        frame.ready_us = frame.capture_us + 500;
        encoder.encode(&frame, &mut encoded).unwrap();
        if script.corrupt_every > 0 && frame_id % script.corrupt_every == script.corrupt_every - 1 {
            let mid = encoded.data.len() / 2;
            encoded.data[mid] ^= 0xFF;
        }
        let meta = FrameMeta {
            session_id: session,
            frame_id,
            keyframe: encoded.keyframe,
            capture_us: frame.capture_us,
            capture_ready_delta_us: 500,
            encoded_delta_us: 1_500,
        };
        for pkt in packetizer.packetize(&meta, &encoded.data).unwrap() {
            sock.send_to(pkt, peer).unwrap();
        }
        frame_id += 1;
    }

    // The client's last datagrams (its Bye) may still be queued when the
    // test stops us; record them instead of racing the shutdown.
    sock.set_nonblocking(true).unwrap();
    while let Ok(n) = sock.recv(&mut buf) {
        let mut seen = seen.lock().unwrap();
        match Packet::decode(&buf[..n]) {
            Ok(Packet::Feedback(f)) => seen.feedback.push(f),
            Ok(Packet::Bye(b)) => seen.byes.push(b),
            _ => {}
        }
    }
}

fn client(host: &FakeHost, secs: f32) -> anyhow::Result<RunSummary> {
    run(
        ClientConfig {
            host: host.addr.clone(),
            duration: Some(Duration::from_secs_f32(secs)),
            host_timeout: Duration::from_millis(600),
            ..ClientConfig::default()
        },
        Arc::new(AtomicBool::new(false)),
    )
}

#[test]
fn monitors_are_listed_and_switched() {
    let host = FakeHost::start(Script {
        monitors: true,
        ..Script::default()
    });
    let cfg = ClientConfig {
        host: host.addr.clone(),
        duration: Some(Duration::from_millis(800)),
        host_timeout: Duration::from_millis(600),
        ..ClientConfig::default()
    };
    let monitors = cfg.monitors.clone();
    let stop = Arc::new(AtomicBool::new(false));
    let client = std::thread::spawn(move || run(cfg, stop));
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while monitors.list().is_none() {
        assert!(std::time::Instant::now() < deadline, "no monitor list");
        std::thread::sleep(Duration::from_millis(10));
    }
    let list = monitors.list().unwrap();
    assert_eq!(list.current, 0);
    assert_eq!(
        list.list[1],
        fernsicht_client::Monitor {
            name: "DP-1".into(),
            width: 2560,
            height: 1440
        }
    );
    monitors.request(MonitorRequest::Next);
    client.join().unwrap().unwrap();
    let seen = host.finish();
    assert_eq!(
        seen.selected,
        [SelectMonitor {
            session_id: SESSION,
            index: 1
        }]
    );
}

#[test]
fn the_hosts_rumble_reaches_the_pads() {
    use fernsicht_client::InputHandle;
    let host = FakeHost::start(Script {
        rumble: true,
        ..Script::default()
    });
    let input = Arc::new(InputHandle::default());
    let got = Arc::new(Mutex::new(Vec::new()));
    let to = got.clone();
    input.set_rumble(Arc::new(move |r| to.lock().unwrap().push(r)));
    run(
        ClientConfig {
            host: host.addr.clone(),
            duration: Some(Duration::from_millis(400)),
            host_timeout: Duration::from_millis(600),
            input: Some(input),
            ..ClientConfig::default()
        },
        Arc::new(AtomicBool::new(false)),
    )
    .unwrap();
    host.finish();
    // The other session's rumble is not ours.
    assert_eq!(
        *got.lock().unwrap(),
        [fernsicht_input::Rumble {
            pad: 1,
            low: 0xc000,
            high: 0x3000,
            ms: 250
        }]
    );
}

#[test]
fn the_client_offers_the_codecs_it_was_asked_for() {
    for (choice, want) in [
        (CodecChoice::H264, CodecSet::H264),
        (CodecChoice::Hevc, CodecSet::of(&[Codec::Hevc])),
    ] {
        let host = FakeHost::start(Script::default());
        run(
            ClientConfig {
                host: host.addr.clone(),
                duration: Some(Duration::from_millis(300)),
                host_timeout: Duration::from_millis(600),
                codec: choice,
                ..ClientConfig::default()
            },
            Arc::new(AtomicBool::new(false)),
        )
        .unwrap();
        assert_eq!(host.finish().codecs, Some(want), "{choice:?}");
    }
}

#[test]
fn handshake_and_stream() {
    let host = FakeHost::start(Script::default());
    let s = client(&host, 1.5).unwrap();
    let seen = host.finish();
    assert_eq!(s.session_id, Some(SESSION));
    assert_eq!(s.codec, Some(Codec::Synthetic));
    assert!(s.frames_presented >= 45, "{s:?}");
    // The first feedback may still ask for a keyframe before the first one
    // was decoded; the fake host then sends a second.
    assert!((1..=2).contains(&s.keyframes_decoded), "{s:?}");
    assert_eq!(s.decode_errors, 0);
    assert_eq!(
        seen.hellos, 1,
        "client must stop sending Hello after the ack"
    );
    // On a clean run the client says goodbye with the right session, more
    // than once (one may get lost).
    assert_eq!(seen.byes.len(), 3);
    assert!(seen.byes.iter().all(|b| b.session_id == SESSION));
}

#[test]
fn received_stream_is_recorded() {
    let host = FakeHost::start(Script::default());
    let path = std::env::temp_dir().join(format!("fernsicht-record-{}.bin", std::process::id()));
    let s = run(
        ClientConfig {
            host: host.addr.clone(),
            duration: Some(Duration::from_secs(1)),
            host_timeout: Duration::from_millis(600),
            record: Some(path.clone()),
            ..ClientConfig::default()
        },
        Arc::new(AtomicBool::new(false)),
    )
    .unwrap();
    host.finish();
    let data = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    // Synthetic frames start with their magic; every decoded frame is in
    // the file, in order.
    assert!(
        data.starts_with(b"FSYN"),
        "{:?}",
        &data[..data.len().min(8)]
    );
    let frames = data.windows(4).filter(|w| w == b"FSYN").count() as u64;
    assert!(frames >= s.frames_presented, "{frames} recorded, {s:?}");

    let bad = run(
        ClientConfig {
            host: "127.0.0.1:9".into(),
            record: Some("/does/not/exist/x.h264".into()),
            ..ClientConfig::default()
        },
        Arc::new(AtomicBool::new(false)),
    );
    assert!(bad.unwrap_err().to_string().contains("/does/not/exist"));
}

#[test]
fn hello_is_retried_until_acked() {
    let host = FakeHost::start(Script {
        ignore_hellos: 2,
        ..Script::default()
    });
    let s = client(&host, 1.5).unwrap();
    let seen = host.finish();
    assert_eq!(seen.hellos, 3);
    assert_eq!(s.session_id, Some(SESSION));
    assert!(s.frames_presented > 0);
}

#[test]
fn clock_offset_is_estimated_and_used_for_latency() {
    // Host clock runs 5 s ahead. Without sync, every stage would be ~5 s.
    let host = FakeHost::start(Script {
        clock_offset_us: 5_000_000,
        ..Script::default()
    });
    let s = client(&host, 1.5).unwrap();
    let seen = host.finish();
    assert!(seen.pings >= 10, "fast pings while syncing");
    assert!(
        (s.clock_offset_us - 5_000_000).abs() < 2_000,
        "{}",
        s.clock_offset_us
    );
    assert!(s.rtt_us.unwrap() < 5_000);
    // Fake host stamps capture_ready = +0.5 ms and encoded = +1.5 ms.
    let capture = s.stage(Stage::Capture);
    assert!((400..=2_500).contains(&capture.avg), "{capture:?}");
    let encode = s.stage(Stage::Encode);
    assert!((900..=3_000).contains(&encode.avg), "{encode:?}");
    assert!(s.total.avg < 50_000, "{:?}", s.total);
}

#[test]
fn feedback_reports_the_session_and_asks_for_a_keyframe_until_one_arrives() {
    let host = FakeHost::start(Script::default());
    client(&host, 1.0).unwrap();
    let seen = host.finish();
    assert!(seen.feedback.len() >= 5, "{}", seen.feedback.len());
    assert!(seen.feedback.iter().all(|f| f.session_id == SESSION));
    let last = seen.feedback.last().unwrap();
    assert!(
        !last.request_keyframe,
        "keyframe arrived, request must stop"
    );
    let received: u32 = seen.feedback.iter().map(|f| f.packets_received).sum();
    assert!(received > 0);
    assert_eq!(
        seen.feedback.iter().map(|f| f.frames_dropped).sum::<u32>(),
        0
    );
}

#[test]
fn corrupt_frames_are_counted_not_shown() {
    let host = FakeHost::start(Script {
        corrupt_every: 5,
        ..Script::default()
    });
    let s = client(&host, 1.5).unwrap();
    host.finish();
    assert!(s.decode_errors >= 3, "{s:?}");
    // After each corrupt frame the client waits for a keyframe it requests.
    assert!(s.keyframes_decoded >= 3, "{s:?}");
    assert!(s.frames_presented > 0);
    assert_eq!(
        s.frames_presented
            + s.frames_skipped
            + s.decode_errors
            + s.frames_awaiting_keyframe
            + s.frames_overflowed,
        u64::from(s.receiver.frames_completed),
        "every completed frame is accounted for exactly once: {s:?}"
    );
}

#[test]
fn host_bye_ends_the_run_early() {
    let host = FakeHost::start(Script {
        bye_after: Some(10),
        ..Script::default()
    });
    let started = Instant::now();
    let s = client(&host, 10.0).unwrap();
    host.finish();
    assert!(started.elapsed() < Duration::from_secs(3));
    assert!(s.frames_presented >= 5, "{s:?}");
}

/// Why the host ended it decides whether the client tries again.
#[test]
fn a_goodbye_with_a_reason_is_a_failure_that_says_it() {
    for (reason, code) in [
        (ByeReason::TakenOver, FailureCode::TakenOver),
        (ByeReason::EndedHere, FailureCode::EndedByHost),
        (ByeReason::Unpaired, FailureCode::NotPaired),
    ] {
        let host = FakeHost::start(Script {
            bye_after: Some(3),
            bye_reason: Some(reason),
            ..Script::default()
        });
        let cfg = ClientConfig {
            host: host.addr.clone(),
            reconnect_for: Some(Duration::from_secs(20)),
            ..ClientConfig::default()
        };
        let started = Instant::now();
        let err = run(cfg, Arc::new(AtomicBool::new(false))).unwrap_err();
        assert_eq!(failure_of(&err).code, code);
        assert!(started.elapsed() < Duration::from_secs(10), "tried again");
        host.finish();
    }
}

#[test]
fn silent_host_is_an_error() {
    let host = FakeHost::start(Script {
        go_silent_after: Some(Duration::from_millis(300)),
        ..Script::default()
    });
    let err = client(&host, 10.0).unwrap_err();
    host.finish();
    assert!(err.to_string().contains("no packets"), "{err}");
}

#[test]
fn a_host_that_comes_back_gets_its_client_back() {
    let host = FakeHost::start(Script {
        go_silent_after: Some(Duration::from_millis(700)),
        back_after: Some(Duration::from_millis(2_600)),
        ..Script::default()
    });
    let cfg = ClientConfig {
        host: host.addr.clone(),
        duration: Some(Duration::from_secs(5)),
        host_timeout: Duration::from_millis(600),
        reconnect_for: Some(Duration::from_secs(20)),
        ..ClientConfig::default()
    };
    let told = Arc::new(Mutex::new(Vec::new()));
    let t2 = told.clone();
    cfg.hud.on_away(move |away| t2.lock().unwrap().push(away));
    let s = run(cfg, Arc::new(AtomicBool::new(false))).unwrap();
    let seen = host.finish();
    assert_eq!(s.session_id, Some(SESSION + 1));
    assert_eq!(*told.lock().unwrap(), [true, false]);
    // Both sessions' frames: the second starts with a keyframe of its own.
    assert!(s.keyframes_decoded >= 2, "{s:?}");
    assert!(s.frames_presented >= 40, "{s:?}");
    assert!(seen.byes.iter().all(|b| b.session_id == SESSION + 1));
}

#[test]
fn a_host_that_stays_away_ends_the_session() {
    let host = FakeHost::start(Script {
        go_silent_after: Some(Duration::from_millis(300)),
        ..Script::default()
    });
    let t = Instant::now();
    let cfg = ClientConfig {
        host: host.addr.clone(),
        host_timeout: Duration::from_millis(300),
        reconnect_for: Some(Duration::from_millis(800)),
        ..ClientConfig::default()
    };
    let err = run(cfg, Arc::new(AtomicBool::new(false))).unwrap_err();
    assert_eq!(failure_of(&err).code, FailureCode::HostSilent);
    assert!(t.elapsed() >= Duration::from_millis(1_300));
    host.finish();
}

#[test]
fn closing_the_window_ends_the_tries_to_reconnect() {
    let host = FakeHost::start(Script {
        go_silent_after: Some(Duration::from_millis(300)),
        ..Script::default()
    });
    let stop = Arc::new(AtomicBool::new(false));
    let cfg = ClientConfig {
        host: host.addr.clone(),
        host_timeout: Duration::from_millis(300),
        reconnect_for: Some(Duration::from_secs(60)),
        ..ClientConfig::default()
    };
    let s2 = stop.clone();
    let client = std::thread::spawn(move || run(cfg, s2));
    std::thread::sleep(Duration::from_millis(1_200));
    let t = Instant::now();
    stop.store(true, Ordering::Relaxed);
    let s = client.join().unwrap().unwrap();
    assert!(t.elapsed() < Duration::from_secs(5));
    assert_eq!(s.session_id, Some(SESSION), "what ran before is reported");
    host.finish();
}

#[test]
fn unreachable_host_times_out() {
    // Bound but never answers.
    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    let err = run(
        ClientConfig {
            host: sock.local_addr().unwrap().to_string(),
            host_timeout: Duration::from_millis(300),
            ..ClientConfig::default()
        },
        Arc::new(AtomicBool::new(false)),
    )
    .unwrap_err();
    assert!(err.to_string().contains("no packets"));
}

#[test]
fn stop_flag_ends_the_run() {
    let host = FakeHost::start(Script::default());
    let stop = Arc::new(AtomicBool::new(false));
    let handle = {
        let (stop, addr) = (stop.clone(), host.addr.clone());
        std::thread::spawn(move || {
            run(
                ClientConfig {
                    host: addr,
                    ..ClientConfig::default()
                },
                stop,
            )
        })
    };
    std::thread::sleep(Duration::from_millis(500));
    stop.store(true, Ordering::Relaxed);
    let s = handle.join().unwrap().unwrap();
    host.finish();
    assert!(s.frames_presented > 0);
}

#[test]
fn invalid_host_address_is_an_error() {
    let err = run(
        ClientConfig {
            host: "not a host".into(),
            ..ClientConfig::default()
        },
        Arc::new(AtomicBool::new(false)),
    )
    .unwrap_err();
    assert!(format!("{err:#}").contains("connect"));
}

/// Records what the client hands to a presenter.
#[derive(Default)]
struct Seen {
    frames: u64,
    pictures: u64,
    pointers: u64,
    /// The panels over the last frame.
    panels: Vec<Option<Panel>>,
    overlays: Vec<String>,
}

struct Recording(Arc<Mutex<Seen>>);

impl Presenter for Recording {
    fn wants(&self) -> Option<PictureKind> {
        Some(PictureKind::Nv12)
    }

    fn present(
        &mut self,
        _: &DecodedFrame,
        picture: Option<&Picture<'_>>,
        over: Over<'_>,
    ) -> Result<(), String> {
        let mut s = self.0.lock().unwrap();
        s.frames += 1;
        s.pictures += u64::from(picture.is_some());
        s.pointers += u64::from(over.pointer.is_some());
        s.panels = over.panels.to_vec();
        Ok(())
    }

    fn overlay(&mut self, lines: &[String]) {
        self.0
            .lock()
            .unwrap()
            .overlays
            .extend(lines.iter().cloned());
    }
}

/// A window whose GPU stops responding after a few frames.
struct Failing(u64);

impl Presenter for Failing {
    fn present(
        &mut self,
        _: &DecodedFrame,
        _: Option<&Picture<'_>>,
        _: Over<'_>,
    ) -> Result<(), String> {
        self.0 += 1;
        if self.gpu_lost() {
            Err("the GPU stopped responding".into())
        } else {
            Ok(())
        }
    }

    fn gpu_lost(&self) -> bool {
        self.0 > 10
    }
}

#[test]
fn a_gpu_that_stops_responding_ends_the_session_with_a_reason() {
    let host = FakeHost::start(Script::default());
    let t = Instant::now();
    let err = run_with(
        ClientConfig {
            host: host.addr.clone(),
            duration: Some(Duration::from_secs(10)),
            host_timeout: Duration::from_millis(600),
            ..ClientConfig::default()
        },
        Arc::new(AtomicBool::new(false)),
        Box::new(|| Ok(Box::new(Failing(0)) as Box<dyn Presenter>)),
    )
    .unwrap_err();
    host.finish();
    assert_eq!(failure_of(&err).code, FailureCode::GpuLost, "{err:#}");
    // Ended right away, not at the end of the session's ten seconds.
    assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());
}

fn client_with(host: &FakeHost, secs: f32, factory: PresenterFactory) -> RunSummary {
    run_with(
        ClientConfig {
            host: host.addr.clone(),
            duration: Some(Duration::from_secs_f32(secs)),
            host_timeout: Duration::from_millis(600),
            ..ClientConfig::default()
        },
        Arc::new(AtomicBool::new(false)),
        factory,
    )
    .unwrap()
}

#[test]
fn presenter_gets_frames_and_the_overlay() {
    let host = FakeHost::start(Script::default());
    let seen = Arc::new(Mutex::new(Seen::default()));
    let s2 = seen.clone();
    let s = client_with(
        &host,
        2.2,
        Box::new(move || Ok(Box::new(Recording(s2)) as Box<dyn Presenter>)),
    );
    host.finish();
    let seen = seen.lock().unwrap();
    assert_eq!(seen.frames, s.frames_presented);
    assert!(seen.frames >= 60, "{s:?}");
    // Synthetic frames have no picture to show.
    assert_eq!(seen.pictures, 0);
    assert!(
        seen.overlays
            .iter()
            .any(|l| l.starts_with("Glass-to-Glass")),
        "{:?}",
        seen.overlays
    );
}

#[test]
fn a_changed_panel_shows_without_a_new_frame() {
    // A host that answers but sends no picture.
    let host = FakeHost::start(Script {
        stream: false,
        ..Script::default()
    });
    let seen = Arc::new(Mutex::new(Seen::default()));
    let cfg = ClientConfig {
        host: host.addr.clone(),
        duration: Some(Duration::from_secs(1)),
        ..ClientConfig::default()
    };
    let panel = Panel {
        serial: 1,
        image: Arc::new(fernsicht_capture::CursorImage {
            width: 1,
            height: 1,
            pixels: vec![255; 4],
        }),
        x: 0,
        y: 0,
    };
    cfg.hud.show([Some(panel.clone()), None, None]);
    let s2 = seen.clone();
    let s = run_with(
        cfg,
        Arc::new(AtomicBool::new(false)),
        Box::new(move || Ok(Box::new(Recording(s2)) as Box<dyn Presenter>)),
    )
    .unwrap();
    host.finish();
    let seen = seen.lock().unwrap();
    assert_eq!(seen.frames, 1, "drawn once for the change");
    assert_eq!(seen.panels, [Some(panel), None, None]);
    assert_eq!(s.frames_presented, 0, "and not counted as a frame");
}

#[test]
fn failing_window_falls_back_to_headless() {
    let host = FakeHost::start(Script::default());
    let s = client_with(&host, 1.0, Box::new(|| Err("no display".into())));
    host.finish();
    assert!(s.frames_presented > 0, "{s:?}");
}
