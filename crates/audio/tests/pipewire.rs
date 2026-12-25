//! Playback through a native PipeWire stream, on the machine's real sound
//! server. It plays silence, so it runs only when asked for:
//! `FERNSICHT_SOUND=1` (no sound server in CI either).
#![cfg(not(windows))]

use std::time::{Duration, Instant};

use fernsicht_audio::pipewire::{Microphone, Playback};
use fernsicht_audio::pulse::Capture;
use fernsicht_audio::{AudioSink, AudioSource, CHANNELS, FRAME_SAMPLES, Frame, Tone};

#[test]
fn a_native_stream_keeps_little_buffered_and_never_runs_dry() {
    if std::env::var_os("FERNSICHT_SOUND").is_none() {
        eprintln!("skipped: set FERNSICHT_SOUND=1 (plays silence on this machine)");
        return;
    }
    let mut out = Playback::open(1).expect("a PipeWire stream");
    let silence = [0i16; FRAME_SAMPLES * CHANNELS];
    let start = Instant::now();
    let mut buffered = Vec::new();
    while start.elapsed() < Duration::from_secs(3) {
        out.play(&silence).unwrap();
        buffered.push(out.buffered_us());
    }
    buffered.sort_unstable();
    let median = buffered[buffered.len() / 2];
    let (quantum, starved) = out.graph_stats();
    println!("median {median} µs after the client, quantum {quantum}, {starved} frames silent");
    // pipewire-pulse held about 21 ms here.
    assert!(median < 15_000, "{median} µs buffered");
    assert!(quantum > 0, "the graph never asked for sound");
    assert_eq!(starved, 0, "the stream ran dry");
}

/// What is played into the microphone reaches a program that records from
/// it, and playing goes on while nobody does.
#[test]
fn a_program_hears_the_microphone() {
    if std::env::var_os("FERNSICHT_SOUND").is_none() {
        eprintln!("skipped: set FERNSICHT_SOUND=1 (makes a microphone on this machine)");
        return;
    }
    let mut mic = Microphone::open(1).expect("a virtual microphone");
    let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let over = done.clone();
    let talker = std::thread::spawn(move || {
        let mut tone = Tone::new(440.0);
        let mut pcm: Frame = [0; FRAME_SAMPLES * CHANNELS];
        let start = Instant::now();
        let mut frames = 0u32;
        while !over.load(std::sync::atomic::Ordering::Relaxed) {
            tone.next_frame(&mut pcm).unwrap();
            mic.play(&pcm).unwrap();
            frames += 1;
        }
        f64::from(frames) * 0.005 / start.elapsed().as_secs_f64()
    });
    std::thread::sleep(Duration::from_millis(700));
    // libpulse's own variable for the source to take: never this machine's
    // real microphone.
    // SAFETY: the other thread reads no environment.
    unsafe { std::env::set_var("PULSE_SOURCE", "fernsicht-microphone") };
    let mut heard = Vec::new();
    let mut pcm: Frame = [0; FRAME_SAMPLES * CHANNELS];
    let mut capture = Capture::microphone().expect("record");
    for _ in 0..200 {
        capture.next_frame(&mut pcm).unwrap();
        heard.push(pcm);
    }
    drop(capture);
    std::thread::sleep(Duration::from_millis(700));
    done.store(true, std::sync::atomic::Ordering::Relaxed);
    let pace = talker.join().unwrap();
    assert!(
        (0.95..1.05).contains(&pace),
        "played at {pace:.2} times the pace"
    );
    // The tone's peak in the second half: whole, not silence or noise.
    let peak = heard[100..]
        .iter()
        .flatten()
        .map(|v| v.abs())
        .max()
        .unwrap();
    assert!((7000..9000).contains(&peak), "peak {peak}");
}
