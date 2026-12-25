//! Session lifecycle across real host and client.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use fernsicht_client::{AudioOutput, ClientConfig, InputEvent, InputHandle, MicrophoneInput, run};
use fernsicht_e2e::{Host, ImpairedLink, Impairment};
use fernsicht_host_agent::{AudioKind, HostConfig, InputKind, MicrophoneKind};
use fernsicht_input::Recorder;

fn client(host: &Host, secs: f32) -> fernsicht_client::RunSummary {
    run(
        ClientConfig {
            host: host.addr().to_string(),
            width: 640,
            height: 360,
            duration: Some(Duration::from_secs_f32(secs)),
            ..ClientConfig::default()
        },
        Arc::new(AtomicBool::new(false)),
    )
    .expect("client failed")
}

#[test]
fn sequential_clients_get_separate_sessions() {
    let _serial = fernsicht_e2e::exclusive();
    let host = Host::start(HostConfig::default());
    let a = client(&host, 1.0);
    let b = client(&host, 1.0);
    assert!(a.frames_presented > 30 && b.frames_presented > 30);
    assert_ne!(a.session_id, b.session_id);
    // Both sessions start with their own keyframe.
    assert!(a.keyframes_decoded >= 1 && b.keyframes_decoded >= 1);
}

#[test]
fn host_shutdown_ends_the_client_and_says_so() {
    let _serial = fernsicht_e2e::exclusive();
    let host = Host::start(HostConfig::default());
    let addr = host.addr().to_string();
    let c = std::thread::spawn(move || {
        run(
            ClientConfig {
                host: addr,
                width: 640,
                height: 360,
                duration: Some(Duration::from_secs(20)),
                ..ClientConfig::default()
            },
            Arc::new(AtomicBool::new(false)),
        )
    });
    std::thread::sleep(Duration::from_millis(800));
    let stopped = Instant::now();
    host.stop();
    let e = c.join().unwrap().unwrap_err().to_string();
    assert!(stopped.elapsed() < Duration::from_secs(3));
    assert!(e.contains("the host stopped it"), "{e}");
}

#[test]
fn client_requested_settings_are_honoured() {
    let _serial = fernsicht_e2e::exclusive();
    let host = Host::start(HostConfig::default());
    let s = run(
        ClientConfig {
            host: host.addr().to_string(),
            width: 800,
            height: 600,
            fps: 30,
            bitrate_kbps: 2_000,
            duration: Some(Duration::from_secs(2)),
            ..ClientConfig::default()
        },
        Arc::new(AtomicBool::new(false)),
    )
    .unwrap();
    // ~30 fps, not 60.
    assert!((40..=75).contains(&s.frames_presented), "{s:?}");
}

#[test]
fn the_pointer_reaches_the_client() {
    let _serial = fernsicht_e2e::exclusive();
    let host = Host::start(HostConfig::default());
    let s = client(&host, 1.5);
    // The test pattern's arrow: one image, a position with every frame.
    assert_eq!(s.cursor_shapes, 1, "{s:?}");
    assert!(s.cursor_positions > 60, "{s:?}");
}

#[test]
fn the_pointer_image_heals_after_loss() {
    let _serial = fernsicht_e2e::exclusive();
    let host = Host::start(HostConfig::default());
    // Half of all packets to the client lost, the image's included: the
    // repeat every 2 s brings it eventually.
    let link = ImpairedLink::start(host.addr(), Impairment::loss(0.5), Impairment::none(), 11);
    let s = run(
        ClientConfig {
            host: link.addr().to_string(),
            width: 640,
            height: 360,
            duration: Some(Duration::from_secs(5)),
            ..ClientConfig::default()
        },
        Arc::new(AtomicBool::new(false)),
    )
    .expect("client failed");
    assert!(s.cursor_shapes >= 1, "{s:?}");
    assert!(s.cursor_positions > 60, "{s:?}");
}

#[test]
fn keys_arrive_once_and_in_order_through_loss() {
    let _serial = fernsicht_e2e::exclusive();
    let recorder = Recorder::default();
    let host = Host::start(HostConfig {
        input: InputKind::Record(recorder.clone()),
        ..HostConfig::default()
    });
    // 30 % of the packets lost both ways: input and acks.
    let link = ImpairedLink::start(host.addr(), Impairment::loss(0.3), Impairment::loss(0.3), 5);
    let input = std::sync::Arc::new(InputHandle::default());
    let typed: Vec<InputEvent> = (0..40u16)
        .map(|i| InputEvent::Key {
            code: 16 + i / 2,
            pressed: i % 2 == 0,
        })
        .collect();
    let feeder = {
        let (input, typed) = (input.clone(), typed.clone());
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(500));
            for e in typed {
                input.push(e);
                std::thread::sleep(Duration::from_millis(20));
            }
        })
    };
    run(
        ClientConfig {
            host: link.addr().to_string(),
            width: 640,
            height: 360,
            duration: Some(Duration::from_secs(4)),
            input: Some(input),
            ..ClientConfig::default()
        },
        Arc::new(AtomicBool::new(false)),
    )
    .expect("client failed");
    feeder.join().unwrap();
    drop(link);
    host.stop();
    assert_eq!(*recorder.0.lock().unwrap(), typed);
}

#[test]
fn keys_held_when_the_client_closes_are_released_on_the_host() {
    let _serial = fernsicht_e2e::exclusive();
    let recorder = Recorder::default();
    let host = Host::start(HostConfig {
        input: InputKind::Record(recorder.clone()),
        ..HostConfig::default()
    });
    let input = std::sync::Arc::new(InputHandle::default());
    let stop = Arc::new(AtomicBool::new(false));
    let closer = {
        let (input, stop) = (input.clone(), stop.clone());
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(500));
            // Ctrl+Alt+Shift held (the quit chord), then the window closes:
            // it lets go of everything and stops the session at once.
            for code in [29, 56, 42] {
                input.push(InputEvent::Key {
                    code,
                    pressed: true,
                });
            }
            std::thread::sleep(Duration::from_millis(100));
            input.release_all();
            stop.store(true, Ordering::Release);
        })
    };
    run(
        ClientConfig {
            host: host.addr().to_string(),
            width: 640,
            height: 360,
            input: Some(input),
            ..ClientConfig::default()
        },
        stop,
    )
    .expect("client failed");
    closer.join().unwrap();
    host.stop();
    let mut ups: Vec<u16> = recorder
        .0
        .lock()
        .unwrap()
        .iter()
        .filter_map(|e| match *e {
            InputEvent::Key {
                code,
                pressed: false,
            } => Some(code),
            _ => None,
        })
        .collect();
    ups.sort_unstable();
    assert_eq!(ups, [29, 42, 56], "released on the host before the goodbye");
}

fn opus() -> bool {
    match fernsicht_audio::opus::available() {
        Ok(()) => true,
        Err(e) if std::env::var_os("FERNSICHT_REQUIRE_OPUS").is_none() => {
            eprintln!("skipped: {e}");
            false
        }
        Err(e) => panic!("FERNSICHT_REQUIRE_OPUS is set but: {e}"),
    }
}

/// Plays the host's test tone for `secs` through `down` and returns the
/// summary and what was played.
fn tone(down: Impairment, secs: u64) -> (fernsicht_client::RunSummary, Vec<i16>) {
    let host = Host::start(HostConfig {
        audio: AudioKind::Tone,
        ..HostConfig::default()
    });
    let link = ImpairedLink::start(host.addr(), down, Impairment::none(), 3);
    let recorder = fernsicht_audio::Recorder::default();
    let s = run(
        ClientConfig {
            host: link.addr().to_string(),
            width: 640,
            height: 360,
            duration: Some(Duration::from_secs(secs)),
            audio: AudioOutput::Record(recorder.clone()),
            ..ClientConfig::default()
        },
        Arc::new(AtomicBool::new(false)),
    )
    .expect("client failed");
    drop(link);
    host.stop();
    let pcm = recorder.played();
    eprintln!("{down:?}: {:?}", s.audio);
    (s, pcm)
}

/// Share of the left channel's energy at `hz`, measured in 50 ms blocks
/// (Goertzel per block). One filter over the whole recording would be
/// under 1 Hz wide: a single phase jump where a lost packet was concealed
/// would smear the tone's energy and make a clean tone look broken.
fn share_at(pcm: &[i16], hz: f64) -> f64 {
    // 2400 samples: a whole number of cycles at 440 Hz (22), no leakage.
    const BLOCK: usize = 2400;
    let w = std::f64::consts::TAU * hz / 48_000.0;
    let (mut power, mut total) = (0.0, 0.0);
    for block in pcm.as_chunks::<{ 2 * BLOCK }>().0 {
        let x: Vec<f64> = block.iter().step_by(2).map(|&v| f64::from(v)).collect();
        let (mut s1, mut s2) = (0.0, 0.0);
        for &v in &x {
            let s = v + 2.0 * w.cos() * s1 - s2;
            s2 = s1;
            s1 = s;
        }
        power += s1 * s1 + s2 * s2 - 2.0 * w.cos() * s1 * s2;
        total += x.iter().map(|v| v * v).sum::<f64>() * BLOCK as f64 / 2.0;
    }
    power / total.max(1.0)
}

#[test]
fn the_hosts_sound_is_played() {
    if !opus() {
        return;
    }
    let _serial = fernsicht_e2e::exclusive();
    let (s, pcm) = tone(Impairment::none(), 3);
    // 200 frames a second; start-up takes a moment.
    assert!(s.audio.played > 400, "{:?}", s.audio);
    assert!(s.audio.concealed <= 2, "{:?}", s.audio);
    let middle = &pcm[pcm.len() / 4..pcm.len() * 3 / 4];
    let share = share_at(middle, 440.0);
    assert!(
        share > 0.8,
        "440 Hz is {share:.2} of what was played: {:?}",
        s.audio
    );
    // Buffers: 15 ms jitter + 10 ms output + transport; generous bound.
    assert!(s.audio.delay_us < 80_000, "{:?}", s.audio);
}

#[test]
fn lost_sound_packets_are_mostly_repaired() {
    if !opus() {
        return;
    }
    let _serial = fernsicht_e2e::exclusive();
    // A second more than without loss: at 20 % loss the session itself
    // takes longer to start (lost handshake packets are sent again), which
    // cost the 3 s version more than a second on busy CI runners.
    let (s, pcm) = tone(Impairment::loss(0.2), 4);
    assert!(s.audio.played > 400, "{:?}", s.audio);
    // Each packet repeats the previous frame: only two losses in a row
    // (4 % of the time at 20 % loss) need concealment.
    let concealed = s.audio.concealed as f64 / (s.audio.played + s.audio.concealed) as f64;
    assert!(concealed < 0.1, "{concealed:.3} concealed: {:?}", s.audio);
    let middle = &pcm[pcm.len() / 4..pcm.len() * 3 / 4];
    let share = share_at(middle, 440.0);
    assert!(
        share > 0.9,
        "440 Hz is {share:.2} of what was played: {:?}",
        s.audio
    );
}

/// The client's microphone is heard on the host while it is on; from a
/// device that may only watch, never.
#[test]
fn the_host_hears_the_microphone_while_it_is_on() {
    if !opus() {
        return;
    }
    let _serial = fernsicht_e2e::exclusive();
    let voice = |input, on: bool| {
        let recorder = fernsicht_audio::Recorder::default();
        let host = Host::start(HostConfig {
            input,
            microphone: MicrophoneKind::Record(recorder.clone()),
            ..HostConfig::default()
        });
        run(
            ClientConfig {
                host: host.addr().to_string(),
                width: 640,
                height: 360,
                duration: Some(Duration::from_secs(3)),
                input: Some(Arc::default()),
                microphone: MicrophoneInput::Tone,
                talking: Arc::new(AtomicBool::new(on)),
                ..ClientConfig::default()
            },
            Arc::new(AtomicBool::new(false)),
        )
        .expect("client failed");
        host.stop();
        recorder.played()
    };
    let typing = || InputKind::Record(Recorder::default());
    let heard = voice(typing(), true);
    let share = share_at(&heard, 440.0);
    assert!(
        heard.len() > 48_000,
        "a second of it at least: {}",
        heard.len()
    );
    assert!(share > 0.9, "440 Hz is {share:.2} of what the host heard");
    assert!(voice(typing(), false).is_empty(), "switched off");
    assert!(voice(InputKind::Off, true).is_empty(), "only watching");
}
