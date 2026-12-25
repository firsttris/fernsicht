//! Windows' sound (WASAPI, shared mode): playback to the default output and
//! the default microphone, in 48 kHz stereo, which Windows converts from and
//! to what the device runs at.
//!
//! Both follow the default device: when the user picks another (a headset
//! goes in), the stream moves there. Checked against Microsoft's
//! `RenderSharedEventDriven` sample and the `AUDCLNT_STREAMFLAGS_*` page.

use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::{
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, EDataFlow,
    IAudioCaptureClient, IAudioClient, IAudioRenderClient, IMMDevice, IMMDeviceEnumerator,
    MMDeviceEnumerator, WAVE_FORMAT_PCM, WAVEFORMATEX, eCapture, eConsole, eRender,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::PCWSTR;

use crate::{AudioSink, AudioSource, CHANNELS, FRAME_SAMPLES, Frame, SAMPLE_RATE};

/// How often the default device is looked at.
const LOOK: Duration = Duration::from_secs(1);
/// A device that says nothing for so long is gone.
const SILENT_MS: u32 = 2000;

fn said(what: &str) -> impl Fn(windows::core::Error) -> String + '_ {
    move |e| format!("{what}: {e}")
}

/// An event Windows sets when the stream wants or has sound.
struct Event(HANDLE);

impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: ours, closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// A stream on the default device of its direction.
struct Stream {
    flow: EDataFlow,
    client: IAudioClient,
    ready: Event,
    /// The device's id, and when the default was last compared with it.
    device: String,
    looked: Instant,
}

/// The default device, and its id.
fn default_device(flow: EDataFlow) -> windows::core::Result<(IMMDevice, String)> {
    // SAFETY: COM is initialised on this thread (`Stream::open`); the id is
    // a text COM allocated, freed once it is copied.
    unsafe {
        let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = all.GetDefaultAudioEndpoint(flow, eConsole)?;
        let text = device.GetId()?;
        let id = text.to_string().unwrap_or_default();
        CoTaskMemFree(Some(text.0.cast()));
        Ok((device, id))
    }
}

impl Stream {
    fn open(flow: EDataFlow) -> Result<Self, String> {
        const BYTES: u16 = CHANNELS as u16 * 2;
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: CHANNELS as u16,
            nSamplesPerSec: SAMPLE_RATE,
            nAvgBytesPerSec: SAMPLE_RATE * u32::from(BYTES),
            nBlockAlign: BYTES,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        // SAFETY: plain COM calls with pointers alive for each call. That
        // COM is initialised already, also in another way, is no error
        // here; it stays so for the thread's life.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let (device, id) = default_device(flow).map_err(said("no sound device"))?;
            let client: IAudioClient = device
                .Activate(CLSCTX_ALL, None)
                .map_err(said("sound device"))?;
            // 0: the smallest buffer the device's engine works with.
            client
                .Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    AUDCLNT_STREAMFLAGS_EVENTCALLBACK
                        | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                        | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                    0,
                    0,
                    &format,
                    None,
                )
                .map_err(said("sound stream"))?;
            let ready = CreateEventW(None, false, false, PCWSTR::null())
                .map(Event)
                .map_err(said("sound event"))?;
            client
                .SetEventHandle(ready.0)
                .map_err(said("sound event"))?;
            Ok(Self {
                flow,
                client,
                ready,
                device: id,
                looked: Instant::now(),
            })
        }
    }

    fn start(&self) -> Result<(), String> {
        // SAFETY: an initialised client.
        unsafe { self.client.Start() }.map_err(said("sound start"))
    }

    /// Waits until the device wants or has more.
    fn wait(&self) -> Result<(), String> {
        // SAFETY: a valid event.
        match unsafe { WaitForSingleObject(self.ready.0, SILENT_MS) } {
            WAIT_OBJECT_0 => Ok(()),
            _ => Err("the sound device does not answer".into()),
        }
    }

    /// The user picked another device since. One that is gone altogether
    /// shows as an error of the stream.
    fn moved(&mut self) -> bool {
        if self.looked.elapsed() < LOOK {
            return false;
        }
        self.looked = Instant::now();
        default_device(self.flow).is_ok_and(|(_, id)| id != self.device)
    }

    /// Samples (per channel) between the device's looks into the buffer.
    fn period(&self) -> Result<u32, String> {
        let mut hundred_ns = 0;
        // SAFETY: an out-pointer alive for the call.
        unsafe { self.client.GetDevicePeriod(Some(&mut hundred_ns), None) }
            .map_err(said("sound period"))?;
        let samples = hundred_ns * i64::from(SAMPLE_RATE) / 10_000_000;
        Ok(samples.clamp(1, i64::from(SAMPLE_RATE)) as u32)
    }

    fn queued(&self) -> Result<u32, String> {
        // SAFETY: an initialised client.
        unsafe { self.client.GetCurrentPadding() }.map_err(said("sound output"))
    }
}

/// Playback to the default output.
pub struct Playback {
    out: IAudioRenderClient,
    stream: Stream,
    started: bool,
    /// Samples (per channel) the buffer holds, and how many are kept in it:
    /// what the device takes at once, and a frame for our own lateness.
    room: u32,
    keep: u32,
}

// SAFETY: WASAPI's objects are free-threaded; this one is used by one thread
// at a time (`&mut self`), whose first use of COM is ours.
unsafe impl Send for Playback {}

impl Playback {
    pub fn open() -> Result<Self, String> {
        let stream = Stream::open(eRender)?;
        // SAFETY: an initialised render client.
        let (out, room) = unsafe {
            let out = stream.client.GetService().map_err(said("sound output"))?;
            let room = stream
                .client
                .GetBufferSize()
                .map_err(said("sound output"))?;
            (out, room)
        };
        let keep = (stream.period()? + FRAME_SAMPLES as u32).min(room);
        log::debug!("WASAPI: {keep} of {room} samples kept queued");
        Ok(Self {
            out,
            stream,
            started: false,
            room,
            keep,
        })
    }
}

impl AudioSink for Playback {
    fn play(&mut self, pcm: &[i16]) -> Result<(), String> {
        if self.stream.moved() {
            log::info!("sound goes to the new default output");
            *self = Self::open()?;
        }
        let mut rest = pcm;
        while !rest.is_empty() {
            let queued = self.stream.queued()?;
            if queued >= self.keep {
                if !self.started {
                    self.stream.start()?;
                    self.started = true;
                }
                self.stream.wait()?;
                continue;
            }
            let n = (self.room - queued).min((rest.len() / CHANNELS) as u32);
            let (now, later) = rest.split_at(n as usize * CHANNELS);
            // SAFETY: the buffer handed out has room for `n` samples a
            // channel, and is given back filled.
            unsafe {
                let to = self.out.GetBuffer(n).map_err(said("sound output"))?;
                std::ptr::copy_nonoverlapping(now.as_ptr().cast::<u8>(), to, size_of_val(now));
                self.out.ReleaseBuffer(n, 0).map_err(said("sound output"))?;
            }
            rest = later;
        }
        Ok(())
    }

    fn buffered_us(&mut self) -> u64 {
        let queued = self.stream.queued().unwrap_or(0);
        // SAFETY: an initialised client. What the device itself holds.
        let device = unsafe { self.stream.client.GetStreamLatency() }.unwrap_or(0);
        u64::from(queued) * 1_000_000 / u64::from(SAMPLE_RATE) + device.max(0) as u64 / 10
    }
}

/// The default microphone.
pub struct Capture {
    from: IAudioCaptureClient,
    stream: Stream,
    /// Interleaved samples that no frame took yet.
    kept: Vec<i16>,
}

// SAFETY: as for Playback.
unsafe impl Send for Capture {}

impl Capture {
    pub fn microphone() -> Result<Self, String> {
        let stream = Stream::open(eCapture)?;
        // SAFETY: an initialised capture client.
        let from = unsafe { stream.client.GetService() }.map_err(said("microphone"))?;
        stream.start()?;
        Ok(Self {
            from,
            stream,
            kept: Vec::with_capacity(SAMPLE_RATE as usize / 10 * CHANNELS),
        })
    }

    /// Takes over what the device has.
    fn collect(&mut self) -> Result<(), String> {
        const SILENT: u32 = windows::Win32::Media::Audio::AUDCLNT_BUFFERFLAGS_SILENT.0 as u32;
        loop {
            let (mut data, mut n, mut flags) = (std::ptr::null_mut(), 0, 0);
            // SAFETY: the buffer handed out holds `n` samples a channel and
            // is given back once they are copied; with nothing there `n` is
            // 0 and nothing is to give back.
            unsafe {
                self.from
                    .GetBuffer(&mut data, &mut n, &mut flags, None, None)
                    .map_err(said("microphone"))?;
                if n == 0 {
                    return Ok(());
                }
                let samples = n as usize * CHANNELS;
                if flags & SILENT != 0 || data.is_null() {
                    self.kept.resize(self.kept.len() + samples, 0);
                } else {
                    let data = std::slice::from_raw_parts(data.cast::<i16>(), samples);
                    self.kept.extend_from_slice(data);
                }
                self.from.ReleaseBuffer(n).map_err(said("microphone"))?;
            }
        }
    }
}

impl AudioSource for Capture {
    fn next_frame(&mut self, pcm: &mut Frame) -> Result<u64, String> {
        if self.stream.moved() {
            log::info!("the microphone is the new default one");
            *self = Self::microphone()?;
        }
        while self.kept.len() < pcm.len() {
            self.stream.wait()?;
            self.collect()?;
        }
        let behind = (self.kept.len() / CHANNELS) as u64;
        let frame = pcm.len();
        pcm.copy_from_slice(&self.kept[..frame]);
        self.kept.drain(..frame);
        Ok(fernsicht_core::now_us().saturating_sub(behind * 1_000_000 / u64::from(SAMPLE_RATE)))
    }
}
