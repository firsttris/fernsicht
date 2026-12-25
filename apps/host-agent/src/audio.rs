//! Sound: the host's output to the client, and the client's microphone to
//! the programs here.

use std::sync::atomic::{AtomicBool, Ordering};

use crossbeam_channel::{Receiver, Sender};
use fernsicht_audio::jitter::Encoded;
use fernsicht_audio::stream::AudioPacket;
use fernsicht_audio::voice::VoicePacket;
use fernsicht_audio::{AudioSink, AudioSource, Tone};
use fernsicht_proto::AudioHeader;

use crate::config::{AudioKind, MicrophoneKind};
use crate::link::Link;
use crate::shared::{HostStats, Shared};

/// Opus bitrate for the desktop's sound: transparent for music.
const AUDIO_BITRATE: u32 = 128_000;

pub(crate) fn make_audio(kind: AudioKind) -> Result<Option<Box<dyn AudioSource>>, String> {
    match kind {
        AudioKind::Off => Ok(None),
        AudioKind::Tone => Ok(Some(Box::new(Tone::new(440.0)))),
        AudioKind::Desktop => Ok(Some(Box::new(fernsicht_audio::pulse::Capture::open()?))),
    }
}

/// Captures, encodes and sends 5 ms frames until the session ends.
pub(crate) fn audio_loop(
    mut source: Box<dyn AudioSource>,
    shared: &Shared,
    link: &Link,
    session_id: u32,
) -> Result<(), String> {
    fernsicht_audio::stream::send(
        source.as_mut(),
        AUDIO_BITRATE,
        0,
        || shared.running.load(Ordering::Acquire),
        |seq, capture_us, frame, previous| {
            let header = AudioHeader {
                session_id,
                seq,
                capture_us,
            };
            link.send_audio(header, frame, previous);
            HostStats::bump(&shared.stats.audio_frames_sent);
        },
    )
    .map(drop)
}

/// Frames kept ahead of the program that listens (5 ms).
const AHEAD_FRAMES: usize = 1;

fn microphone(kind: &MicrophoneKind) -> Option<Box<dyn AudioSink>> {
    match kind {
        MicrophoneKind::Off => None,
        MicrophoneKind::Record(r) => Some(Box::new(r.clone())),
        MicrophoneKind::Desktop => {
            match fernsicht_audio::pipewire::Microphone::open(AHEAD_FRAMES) {
                Ok(m) => {
                    log::info!("the client's microphone is a microphone here");
                    Some(Box::new(m))
                }
                Err(e) => {
                    log::warn!("no microphone for the client's voice: {e}");
                    None
                }
            }
        }
    }
}

/// Gives the client's voice to the programs here, as a microphone that is
/// there from its first sound to the session's end.
pub(crate) fn microphone_loop(rx: &Receiver<AudioPacket>, kind: &MicrophoneKind) {
    let never_muted = AtomicBool::new(false);
    let s = fernsicht_audio::stream::play(rx, || microphone(kind), &never_muted);
    if s.played > 0 {
        log::info!(
            "microphone: {} frames, {} bridged, {} dropped",
            s.played,
            s.concealed,
            s.dropped
        );
    }
}

/// The same for a browser's voice.
pub(crate) fn voice_loop(rx: &Receiver<VoicePacket>, kind: &MicrophoneKind) {
    let played = fernsicht_audio::voice::play(rx, || microphone(kind));
    if played > 0 {
        log::info!("microphone: {played} frames from the browser");
    }
}

/// A packet of the client's voice for [`microphone_loop`].
pub(crate) fn on_voice(tx: &Sender<AudioPacket>, h: &AudioHeader, frame: &[u8], previous: &[u8]) {
    // The parser bounds both; no allocation per frame.
    if let (Some(frame), Some(previous)) = (Encoded::new(frame), Encoded::new(previous)) {
        // Full only if the sound server stalls; then dropping is right.
        let _ = tx.try_send(AudioPacket {
            session_id: h.session_id,
            seq: h.seq,
            frame,
            previous,
            // Its delay is not measured: nobody looks at it here.
            captured_local: fernsicht_core::now_us() as i64,
        });
    }
}
