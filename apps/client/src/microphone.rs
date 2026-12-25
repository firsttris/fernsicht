//! This computer's microphone to the host, while it is switched on. The
//! microphone is open only then: the desktop shows it as in use, and it is.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

#[cfg(not(windows))]
use fernsicht_audio::pulse as desktop;
#[cfg(windows)]
use fernsicht_audio::wasapi as desktop;
use fernsicht_audio::{AudioSource, Tone, stream};
use fernsicht_net::socket::Dscp;
use fernsicht_proto::{AudioHeader, MAX_PLAIN};

use crate::config::MicrophoneInput;
use crate::files::FileLink;

/// Opus bitrate: clear speech in stereo.
const BITRATE: u32 = 96_000;
/// How long until the switch is noticed.
const LOOK: Duration = Duration::from_millis(50);
/// How long a microphone that failed is left alone.
const AGAIN: Duration = Duration::from_secs(3);

/// Sends the microphone until it is dropped.
pub(crate) struct Microphone(Arc<AtomicBool>);

impl Drop for Microphone {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Relaxed);
    }
}

/// Starts the thread for a session that may control its host.
pub(crate) fn start(
    input: MicrophoneInput,
    on: Arc<AtomicBool>,
    link: FileLink,
) -> Option<Microphone> {
    if input == MicrophoneInput::Off {
        return None;
    }
    let running = Arc::new(AtomicBool::new(true));
    let runs = running.clone();
    // Not waited for: a sound server may let a read hang.
    std::thread::Builder::new()
        .name("microphone".into())
        .spawn(move || talk(input, &on, &runs, &link))
        .map_err(|e| log::warn!("microphone: {e}"))
        .ok()?;
    Some(Microphone(running))
}

fn open(input: MicrophoneInput) -> Result<Box<dyn AudioSource>, String> {
    Ok(match input {
        MicrophoneInput::Tone => Box::new(Tone::new(440.0)),
        _ => Box::new(desktop::Capture::microphone()?),
    })
}

fn talk(input: MicrophoneInput, on: &AtomicBool, runs: &AtomicBool, link: &FileLink) {
    let running = || runs.load(Ordering::Relaxed);
    let talking = || running() && on.load(Ordering::Relaxed);
    // Counted on when it is switched on again: the host goes on, too.
    let mut seq = 0;
    let mut buf = [0u8; MAX_PLAIN];
    while running() {
        if !talking() {
            std::thread::sleep(LOOK);
            continue;
        }
        let sent = open(input).and_then(|mut source| {
            log::info!("the microphone is on");
            stream::send(
                source.as_mut(),
                BITRATE,
                seq,
                talking,
                |n, at, now, before| {
                    seq = n.wrapping_add(1);
                    let header = AudioHeader {
                        session_id: link.session_id,
                        seq: n,
                        capture_us: at,
                    };
                    let len = header.encode(now, before, &mut buf);
                    link.send_as(&buf[..len], Dscp::Interactive);
                },
            )
        });
        match sent {
            Ok(_) => log::info!("the microphone is off"),
            Err(e) => {
                log::warn!("microphone: {e}");
                std::thread::sleep(AGAIN);
            }
        }
    }
}
