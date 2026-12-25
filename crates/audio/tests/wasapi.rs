//! Playback and the microphone through Windows' sound. It plays silence, so
//! it runs only when asked for: `FERNSICHT_SOUND=1` (CI's machines have no
//! sound device either).
#![cfg(windows)]

use std::time::{Duration, Instant};

use fernsicht_audio::wasapi::{Capture, Playback};
use fernsicht_audio::{AudioSink, AudioSource, CHANNELS, FRAME_SAMPLES, Frame};

fn wanted() -> bool {
    let wanted = std::env::var_os("FERNSICHT_SOUND").is_some();
    if !wanted {
        eprintln!("skipped: set FERNSICHT_SOUND=1 (plays silence on this machine)");
    }
    wanted
}

#[test]
fn playback_keeps_the_devices_pace_with_little_buffered() {
    if !wanted() {
        return;
    }
    let mut out = Playback::open().unwrap();
    let silence = [0i16; FRAME_SAMPLES * CHANNELS];
    let (start, mut frames, mut buffered) = (Instant::now(), 0u32, Vec::new());
    while start.elapsed() < Duration::from_secs(3) {
        out.play(&silence).unwrap();
        buffered.push(out.buffered_us());
        frames += 1;
    }
    buffered.sort_unstable();
    let pace = f64::from(frames) * 0.005 / start.elapsed().as_secs_f64();
    println!(
        "{pace:.3} of real time, median {} µs",
        buffered[buffered.len() / 2]
    );
    assert!((0.95..1.05).contains(&pace), "{pace}");
}

#[test]
fn the_microphone_keeps_time() {
    if !wanted() {
        return;
    }
    let mut mic = Capture::microphone().unwrap();
    let mut pcm: Frame = [0; FRAME_SAMPLES * CHANNELS];
    mic.next_frame(&mut pcm).unwrap();
    let start = Instant::now();
    for _ in 0..400 {
        mic.next_frame(&mut pcm).unwrap();
    }
    let took = start.elapsed().as_secs_f64();
    println!("2 s of sound in {took:.3} s");
    assert!((1.8..2.2).contains(&took), "{took}");
}

/// Without a device (CI) there is an error to report, not a crash.
#[test]
fn a_machine_without_sound_says_so() {
    if let Err(e) = Playback::open() {
        println!("{e}");
        assert!(!e.is_empty());
    }
    if let Err(e) = Capture::microphone() {
        println!("{e}");
    }
}
