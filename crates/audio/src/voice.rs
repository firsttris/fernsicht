//! The voice from a browser: Opus packets as long as the browser makes them
//! (10 or 20 ms, RFC 7587) with their RTP time, not our 5 ms frames. They
//! are decoded as they come and kept as samples; the output takes frames
//! from there.

use std::collections::VecDeque;
use std::sync::Arc;

use crossbeam_channel::{Receiver, TryRecvError};

use crate::drift::{DriftControl, stretch};
use crate::opus::{Decoder, MAX_SAMPLES};
use crate::stream::{REOPEN_AFTER, reopen};
use crate::{AudioSink, CHANNELS, FRAME_SAMPLES, Frame, SAMPLE_RATE};

/// One packet of the browser's voice.
pub struct VoicePacket {
    /// Its first sample's RTP time (48 kHz).
    pub time: u64,
    pub data: Arc<[u8]>,
}

const MS: usize = SAMPLE_RATE as usize / 1000;
/// Kept ahead: a packet of 10 or 20 ms, and the network's jitter.
const AHEAD: usize = 30 * MS;
/// More than this is a burst after a hole: the oldest goes.
const MOST: usize = 120 * MS;
/// A longer gap is a pause, not lost packets.
const LONGEST_LOSS: u64 = 60 * MS as u64;
/// The decoder bridges losses in steps of 2.5 ms (opus.h, `frame_size`).
const STEP: u64 = 5 * MS as u64 / 2;
/// Frames of silence (half a second) after which it waits for the voice.
const QUIET: u32 = 100;

/// What was said and not played yet.
struct Said {
    decoder: Decoder,
    pcm: VecDeque<i16>,
    /// The RTP time that follows what is there.
    next: Option<u64>,
    scratch: Box<[i16; MAX_SAMPLES * CHANNELS]>,
}

/// The samples to bridge before a packet at `time` when `next` was due;
/// `None`: it is too late.
fn lost_before(next: Option<u64>, time: u64) -> Option<usize> {
    let Some(next) = next else { return Some(0) };
    match time.checked_sub(next) {
        Some(gap) if gap <= LONGEST_LOSS => Some((gap - gap % STEP) as usize),
        Some(_) => Some(0),
        // A second back: the times began anew.
        None if next - time > u64::from(SAMPLE_RATE) => Some(0),
        None => None,
    }
}

impl Said {
    fn new() -> Result<Self, String> {
        Ok(Self {
            decoder: Decoder::new()?,
            pcm: VecDeque::with_capacity((MOST + MAX_SAMPLES) * CHANNELS),
            next: None,
            scratch: Box::new([0; MAX_SAMPLES * CHANNELS]),
        })
    }

    /// Samples there, per channel.
    fn ahead(&self) -> usize {
        self.pcm.len() / CHANNELS
    }

    fn decode(&mut self, data: Option<&[u8]>, room: usize) -> Result<usize, String> {
        let pcm = &mut self.scratch[..room * CHANNELS];
        let n = self.decoder.decode_into(data, pcm)?;
        self.pcm.extend(&pcm[..n * CHANNELS]);
        Ok(n)
    }

    fn push(&mut self, p: &VoicePacket) -> Result<(), String> {
        let Some(lost) = lost_before(self.next, p.time) else {
            return Ok(());
        };
        if lost > 0 {
            self.decode(None, lost)?;
        }
        let n = self.decode(Some(&p.data), MAX_SAMPLES)?;
        self.next = Some(p.time + n as u64);
        if self.ahead() > MOST {
            self.pcm.drain(..(self.ahead() - AHEAD) * CHANNELS);
        }
        Ok(())
    }

    /// The next frame into `out`, if it is there whole.
    fn take(&mut self, out: &mut Frame) -> bool {
        if self.pcm.len() < out.len() {
            return false;
        }
        for (o, s) in out
            .iter_mut()
            .zip(self.pcm.drain(..FRAME_SAMPLES * CHANNELS))
        {
            *o = s;
        }
        true
    }
}

/// Plays what the browser says until the other side hangs up. `open` gives
/// the output with the first packet, and again when it failed; its
/// blocking writes pace the loop. Returns how many frames were played.
pub fn play(
    rx: &Receiver<VoicePacket>,
    mut open: impl FnMut() -> Option<Box<dyn AudioSink>>,
) -> u64 {
    let Ok(first) = rx.recv() else { return 0 };
    let mut said = match Said::new() {
        Ok(s) => s,
        Err(e) => {
            log::warn!("no voice: {e}");
            return 0;
        }
    };
    let Some(mut sink) = open() else {
        // Until the other side is gone: it must never wait.
        rx.iter().for_each(drop);
        return 0;
    };
    let keep = |said: &mut Said, p: &VoicePacket| {
        if let Err(e) = said.push(p) {
            log::debug!("voice: {e}");
        }
    };
    keep(&mut said, &first);
    let ahead_us = |samples: usize| (samples * 1000 / MS) as u64;
    let mut drift = DriftControl::new(ahead_us(AHEAD));
    let mut frame: Frame = [0; FRAME_SAMPLES * CHANNELS];
    let mut stretched = Vec::with_capacity(frame.len() + CHANNELS);
    let (mut playing, mut quiet, mut played) = (false, 0, 0);
    loop {
        // Not before some is ahead, and not while nobody speaks (the
        // browser sends nothing with its microphone off).
        if !playing {
            match rx.recv() {
                Ok(p) => keep(&mut said, &p),
                Err(_) => return played,
            }
            playing = said.ahead() >= AHEAD;
            quiet = 0;
            continue;
        }
        loop {
            match rx.try_recv() {
                Ok(p) => keep(&mut said, &p),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return played,
            }
        }
        let ahead = ahead_us(said.ahead());
        let delta = if said.take(&mut frame) {
            quiet = 0;
            played += 1;
            drift.step(ahead)
        } else {
            frame.fill(0);
            quiet += 1;
            playing = quiet < QUIET;
            0
        };
        stretch(&frame, CHANNELS, delta, &mut stretched);
        if let Err(e) = sink.play(&stretched) {
            log::warn!("voice: {e}");
            let Some(again) = reopen(rx, REOPEN_AFTER, &mut open) else {
                return played;
            };
            sink = again;
            said.pcm.clear();
            said.next = None;
            playing = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;
    use crate::{AudioSource, Recorder, Tone};

    #[test]
    fn gaps_are_losses_or_pauses() {
        assert_eq!(lost_before(None, 5), Some(0));
        assert_eq!(lost_before(Some(960), 960), Some(0));
        assert_eq!(lost_before(Some(960), 1920), Some(960));
        assert_eq!(lost_before(Some(0), 121), Some(120), "in steps");
        assert_eq!(lost_before(Some(0), 48_000), Some(0), "a pause");
        assert_eq!(lost_before(Some(960), 0), None, "late");
        assert_eq!(lost_before(Some(96_000), 0), Some(0), "begun anew");
    }

    /// 20 ms packets as a browser sends them: four of our 5 ms frames in
    /// one (RFC 6716, 3.2.5: code 3, constant bitrate).
    fn packets(n: usize) -> Vec<VoicePacket> {
        let mut encoder = crate::opus::Encoder::new(96_000).unwrap();
        let mut tone = Tone::new(1000.0);
        let mut pcm: Frame = [0; FRAME_SAMPLES * CHANNELS];
        (0..n)
            .map(|i| {
                let mut data = Vec::new();
                for part in 0..4 {
                    tone.next_frame(&mut pcm).unwrap();
                    let mut buf = [0; 400];
                    let len = encoder.encode(&pcm, &mut buf).unwrap();
                    if part == 0 {
                        data.extend([buf[0] | 3, 4]);
                    }
                    data.extend(&buf[1..len]);
                }
                VoicePacket {
                    time: 7 + i as u64 * 960,
                    data: data.into(),
                }
            })
            .collect()
    }

    #[test]
    fn a_browsers_packets_become_samples_and_losses_are_bridged() {
        if crate::opus::available().is_err() {
            eprintln!("skipped: no libopus");
            return;
        }
        let all = packets(6);
        let mut said = Said::new().unwrap();
        // The third is lost, the fourth comes twice.
        for i in [0, 1, 3, 3, 4] {
            said.push(&all[i]).unwrap();
        }
        assert_eq!(said.ahead(), 5 * 960);
        let middle: Vec<i16> = said.pcm.iter().skip(960 * 2 * 3).copied().collect();
        assert!(middle.iter().any(|s| s.abs() > 6000), "the tone goes on");
        // Too much at once: the oldest goes.
        for (i, p) in packets(4).into_iter().enumerate() {
            let time = all[5].time + i as u64 * 960;
            said.push(&VoicePacket { time, ..p }).unwrap();
        }
        assert!(said.ahead() <= MOST, "{}", said.ahead());
    }

    #[test]
    fn the_voice_plays_pauses_and_goes_on() {
        if crate::opus::available().is_err() {
            eprintln!("skipped: no libopus");
            return;
        }
        let recorder = Recorder::default();
        let (tx, rx) = crossbeam_channel::unbounded();
        let sink = recorder.clone();
        let player = std::thread::spawn(move || {
            play(&rx, || Some(Box::new(sink.clone()) as Box<dyn AudioSink>))
        });
        for p in packets(5) {
            tx.send(p).unwrap();
        }
        // Waits for the voice again after half a second of silence.
        std::thread::sleep(Duration::from_millis(1200));
        let first = recorder.played().len();
        for (i, p) in packets(5).into_iter().enumerate() {
            let time = 500_000 + i as u64 * 960;
            tx.send(VoicePacket { time, ..p }).unwrap();
        }
        let until = Instant::now() + Duration::from_secs(20);
        let second = 20 * FRAME_SAMPLES * CHANNELS - 100;
        while recorder.played().len() < first + second {
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(5));
        }
        drop(tx);
        let played = player.join().unwrap();
        assert!((39..=40).contains(&played), "100 ms twice: {played}");
        let pcm = recorder.played();
        let loud = |s: &[i16]| s.iter().any(|v| v.abs() > 6000);
        assert!(loud(&pcm[..first / 2]) && loud(&pcm[first..]));
    }
}
