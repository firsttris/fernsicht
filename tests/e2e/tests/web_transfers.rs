//! The web viewer's clipboard and files against a WebRTC peer that plays
//! the browser (str0m), a host with a folder and, where
//! `FERNSICHT_WAYLAND_SOCKET` names a compositor with data control, a
//! desktop's clipboard.

use std::fs::File;
use std::net::UdpSocket;
use std::sync::Arc;
use std::time::{Duration, Instant};

use fernsicht_client::{Identity, Trusted};
use fernsicht_clipboard::{Clipboard, Content, Current, Place};
use fernsicht_e2e::http::{http, json_of};
use fernsicht_e2e::{Host, exclusive};
use fernsicht_files::place::Folder;
use fernsicht_host_agent::control::{Request, request_with};
use fernsicht_host_agent::{HostConfig, HostSecurity, InputKind, MicrophoneKind};
use fernsicht_input::Recorder;
use serde_json::{Value, json};
use str0m::change::SdpAnswer;
use str0m::channel::ChannelId;
use str0m::media::{Direction, Frequency, MediaKind, MediaTime, Mid};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, Input, Output, Rtc, RtcConfig};

/// A browser with its three channels open.
struct Browser {
    rtc: Rtc,
    socket: UdpSocket,
    clipboard: ChannelId,
    files: ChannelId,
    voice: Mid,
    microphone: bool,
    got: Vec<(ChannelId, Got)>,
}

#[derive(Debug, PartialEq)]
enum Got {
    Text(Value),
    Bytes(Vec<u8>),
}

impl Browser {
    fn connect(host: &Host, pin: &str) -> Self {
        let mut rtc = RtcConfig::new().build(Instant::now());
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        rtc.add_local_candidate(Candidate::host(socket.local_addr().unwrap(), "udp").unwrap());
        let mut change = rtc.sdp_api();
        change.add_media(MediaKind::Video, Direction::RecvOnly, None, None, None);
        let voice = change.add_media(MediaKind::Audio, Direction::SendRecv, None, None, None);
        change.add_channel("fernsicht".into());
        let clipboard = change.add_channel("clipboard".into());
        let files = change.add_channel("files".into());
        let (offer, pending) = change.apply().unwrap();
        let body = json!({"pin": pin, "offer": offer});
        let web = host.web_addr().expect("web server");
        let (status, reply) = http(web, "POST", "/api/connect", Some(&body));
        assert_eq!(status, 200, "{}", String::from_utf8_lossy(&reply));
        let reply = json_of(&reply);
        let answer: SdpAnswer = serde_json::from_value(reply["answer"].clone()).unwrap();
        let microphone = reply["microphone"] == true;
        rtc.sdp_api().accept_answer(pending, answer).unwrap();
        let mut b = Self {
            rtc,
            socket,
            clipboard,
            files,
            voice,
            microphone,
            got: Vec::new(),
        };
        b.until("the channels", |b| {
            [clipboard, files]
                .into_iter()
                .all(|id| b.rtc.channel(id).is_some())
                .then_some(())
        });
        b
    }

    /// Serves the connection until `done` finds what it waits for.
    fn until<T>(&mut self, what: &str, mut done: impl FnMut(&mut Self) -> Option<T>) -> T {
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut buf = vec![0u8; 2048];
        loop {
            if let Some(t) = done(self) {
                return t;
            }
            assert!(Instant::now() < deadline, "timed out: {what}");
            let timeout = loop {
                match self.rtc.poll_output().unwrap() {
                    Output::Timeout(t) => break t,
                    Output::Transmit(t) => {
                        self.socket.send_to(&t.contents, t.destination).unwrap();
                    }
                    Output::Event(Event::ChannelData(d)) => {
                        let got = if d.binary {
                            Got::Bytes(d.data)
                        } else {
                            Got::Text(serde_json::from_slice(&d.data).unwrap())
                        };
                        self.got.push((d.id, got));
                    }
                    Output::Event(_) => {}
                }
            };
            let wait = timeout
                .saturating_duration_since(Instant::now())
                .clamp(Duration::from_millis(1), Duration::from_millis(5));
            self.socket.set_read_timeout(Some(wait)).unwrap();
            let input = match self.socket.recv_from(&mut buf) {
                Ok((n, source)) => Input::Receive(
                    Instant::now(),
                    Receive {
                        proto: Protocol::Udp,
                        source,
                        destination: self.socket.local_addr().unwrap(),
                        contents: buf[..n].try_into().unwrap(),
                    },
                ),
                Err(_) => Input::Timeout(Instant::now()),
            };
            self.rtc.handle_input(input).unwrap();
        }
    }

    /// Sends `data` and returns the host's answer.
    fn send(&mut self, id: ChannelId, kind: &str, name: &str, data: &[u8]) -> Value {
        let begin = json!({"t": "begin", "kind": kind, "name": name, "size": data.len()});
        self.write(id, false, begin.to_string().as_bytes());
        for piece in data.chunks(16 * 1024) {
            self.write(id, true, piece);
        }
        self.until("an answer", |b| {
            let at = b
                .got
                .iter()
                .position(|(on, g)| matches!(g, Got::Text(t) if *on == id && t["t"] == "end"))?;
            match b.got.remove(at).1 {
                Got::Text(t) => Some(t["state"].clone()),
                Got::Bytes(_) => None,
            }
        })
    }

    fn write(&mut self, id: ChannelId, binary: bool, data: &[u8]) {
        self.until("room", |b| {
            let sent = b.rtc.channel(id)?.write(binary, data);
            matches!(sent, Ok(true)).then_some(())
        });
    }

    /// The next transfer from the host on `id`: its begin and its bytes.
    fn receive(&mut self, id: ChannelId) -> (Value, Vec<u8>) {
        let all = self.until("a transfer", |b| {
            let on = b.got.iter().filter(|(on, _)| *on == id);
            let begin = on.clone().find_map(|(_, g)| match g {
                Got::Text(t) if t["t"] == "begin" => Some(t.clone()),
                _ => None,
            })?;
            let bytes: Vec<u8> = on
                .filter_map(|(_, g)| match g {
                    Got::Bytes(d) => Some(d.as_slice()),
                    Got::Text(_) => None,
                })
                .collect::<Vec<_>>()
                .concat();
            (bytes.len() as u64 == begin["size"].as_u64()?).then_some((begin, bytes))
        });
        self.got.retain(|(on, _)| *on != id);
        self.write(id, false, br#"{"t":"end","state":"done"}"#);
        all
    }
}

fn bytes(n: u32) -> Vec<u8> {
    (0..n).map(|i| (i * 7 + i / 1000) as u8).collect()
}

#[test]
fn a_browser_shares_files_and_the_clipboard() {
    let _serial = exclusive();
    let dir = std::env::temp_dir().join(format!("fs-web-transfers-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let desktop = std::env::var_os("FERNSICHT_WAYLAND_SOCKET").map(std::path::PathBuf::from);
    let control = dir.join("control.sock");
    let sec = Arc::new(HostSecurity::new(
        Identity::generate(),
        "zentrale",
        Trusted::default(),
        None,
    ));
    let host = Host::start(HostConfig {
        security: Some(sec.clone()),
        web: Some("127.0.0.1:0".into()),
        input: InputKind::Record(Recorder::default()),
        control: Some(control.clone()),
        files: Folder::At(dir.join("to")),
        clipboard: desktop.clone().map_or(Place::Off, Place::At),
        ..HostConfig::default()
    });
    sec.open_pairing("482913");
    let mut b = Browser::connect(&host, "482913");

    // Into the folder, under a harmless name, beside what is there.
    let data = bytes(1_500_001);
    let files = b.files;
    assert_eq!(b.send(files, "file", "../böse.bin", &data), "done");
    assert_eq!(b.send(files, "file", "böse.bin", b""), "done");
    assert_eq!(std::fs::read(dir.join("to/böse.bin")).unwrap(), data);
    assert_eq!(std::fs::read(dir.join("to/böse (1).bin")).unwrap(), b"");

    assert_eq!(b.send(files, "file", "Fotos/2024/a.jpg", b"a"), "done");
    assert_eq!(
        std::fs::read(dir.join("to/Fotos/2024/a.jpg")).unwrap(),
        b"a"
    );

    // From the host, as `fernsicht-host-agent send` hands it in.
    let path = dir.join("bericht.pdf");
    std::fs::write(&path, &data).unwrap();
    let open = File::open(&path).unwrap();
    request_with(&control, &Request::Send { path, name: None }, Some(&open)).unwrap();
    let (begin, got) = b.receive(files);
    assert_eq!(
        begin,
        json!({"t": "begin", "kind": "file", "name": "bericht.pdf", "size": data.len()})
    );
    assert!(got == data, "the file arrived changed");

    let clipboard = b.clipboard;
    if let Some(socket) = desktop {
        let user = Clipboard::at(&socket, Current::Skip).unwrap();
        let copied = |want: Content| {
            let until = Instant::now() + Duration::from_secs(5);
            while let Ok(c) = user.changes().recv_timeout(Duration::from_secs(5)) {
                if c == want {
                    return true;
                }
                assert!(Instant::now() < until);
            }
            false
        };
        assert_eq!(b.send(clipboard, "text", "", "Grüße".as_bytes()), "done");
        assert!(copied("Grüße".into()));
        assert_eq!(b.send(clipboard, "picture", "", &data), "done");
        assert!(copied(Content::Picture(data.clone())));
        user.set("vom Host".into());
        let (begin, got) = b.receive(clipboard);
        assert_eq!(
            (&begin["kind"], got.as_slice()),
            (&json!("text"), &b"vom Host"[..])
        );
        user.set(Content::Picture(data.clone()));
        let (begin, got) = b.receive(clipboard);
        assert_eq!(begin["kind"], "picture");
        assert!(got == data);
    } else {
        eprintln!("the clipboard is skipped: set FERNSICHT_WAYLAND_SOCKET");
        assert_eq!(b.send(clipboard, "text", "", b"x"), "refused");
    }
    host.stop();
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The browser's microphone: Opus over WebRTC, heard by the programs on the
/// host.
#[test]
fn the_browsers_microphone_is_heard_on_the_host() {
    use fernsicht_audio::{AudioSource, CHANNELS, FRAME_SAMPLES, Recorder as Heard, Tone};
    if fernsicht_audio::opus::available().is_err() {
        eprintln!("skipped: no libopus");
        return;
    }
    let _serial = exclusive();
    let sec = Arc::new(HostSecurity::new(
        Identity::generate(),
        "zentrale",
        Trusted::default(),
        None,
    ));
    let heard = Heard::default();
    let host = Host::start(HostConfig {
        security: Some(sec.clone()),
        web: Some("127.0.0.1:0".into()),
        input: InputKind::Record(Recorder::default()),
        microphone: MicrophoneKind::Record(heard.clone()),
        ..HostConfig::default()
    });
    sec.open_pairing("482913");
    let mut b = Browser::connect(&host, "482913");
    assert!(b.microphone);
    let mut encoder = fernsicht_audio::opus::Encoder::new(96_000).unwrap();
    let mut tone = Tone::new(1000.0);
    let mut pcm = [0i16; FRAME_SAMPLES * CHANNELS];
    let mut packet = [0u8; 400];
    let mut samples = 0;
    // The tone keeps a sound card's pace.
    b.until("the tone on the host", |b| {
        tone.next_frame(&mut pcm).unwrap();
        let n = encoder.encode(&pcm, &mut packet).unwrap();
        let w = b.rtc.writer(b.voice).unwrap();
        let pt = w.payload_params().next().unwrap().pt();
        let time = MediaTime::new(samples, Frequency::FORTY_EIGHT_KHZ);
        w.write(pt, Instant::now(), time, packet[..n].to_vec())
            .unwrap();
        samples += FRAME_SAMPLES as u64;
        let loud = heard.played().iter().filter(|s| s.abs() > 6000).count();
        (loud > 10_000).then_some(())
    });
    host.stop();
}
