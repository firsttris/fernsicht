//! A browser the host remembers: the secret comes over WebRTC, and the
//! next session needs no PIN, until the host forgets the browser.

use std::net::{SocketAddr, UdpSocket};
use std::sync::Arc;
use std::time::{Duration, Instant};

use fernsicht_client::{Identity, Trusted};
use fernsicht_e2e::http::{http, json_of};
use fernsicht_e2e::{Host, exclusive};
use fernsicht_host_agent::{HostConfig, HostSecurity};
use fernsicht_secure::browser::Browser;
use serde_json::{Value, json};
use str0m::change::{SdpAnswer, SdpPendingOffer};
use str0m::channel::ChannelId;
use str0m::media::{Direction, MediaKind};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, Input, Output, Rtc, RtcConfig};

/// The browser's WebRTC side.
struct Peer {
    rtc: Rtc,
    socket: UdpSocket,
    channel: ChannelId,
    pending: Option<SdpPendingOffer>,
    offer: Value,
}

fn peer() -> Peer {
    let mut rtc = RtcConfig::new().build(Instant::now());
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    rtc.add_local_candidate(Candidate::host(socket.local_addr().unwrap(), "udp").unwrap());
    let mut change = rtc.sdp_api();
    change.add_media(MediaKind::Video, Direction::RecvOnly, None, None, None);
    let channel = change.add_channel("fernsicht".into());
    let (offer, pending) = change.apply().unwrap();
    Peer {
        rtc,
        socket,
        channel,
        pending: Some(pending),
        offer: serde_json::to_value(&offer).unwrap(),
    }
}

impl Peer {
    fn accept(&mut self, reply: &Value) {
        let answer: SdpAnswer = serde_json::from_value(reply["answer"].clone()).unwrap();
        let pending = self.pending.take().unwrap();
        self.rtc.sdp_api().accept_answer(pending, answer).unwrap();
    }

    /// Says `say` once the channel is open and runs the connection until
    /// the host sends a text of the type `until`.
    fn run(&mut self, say: Option<&Value>, until: &str) -> Value {
        let local = self.socket.local_addr().unwrap();
        let mut buf = vec![0u8; 2048];
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            assert!(Instant::now() < deadline, "no {until:?} from the host");
            let timeout = loop {
                match self.rtc.poll_output().unwrap() {
                    Output::Timeout(t) => break t,
                    Output::Transmit(t) => {
                        let _ = self.socket.send_to(&t.contents, t.destination);
                    }
                    Output::Event(Event::ChannelOpen(..)) => {
                        if let Some(say) = say {
                            let mut c = self.rtc.channel(self.channel).unwrap();
                            c.write(false, say.to_string().as_bytes()).unwrap();
                        }
                    }
                    Output::Event(Event::ChannelData(d)) if !d.binary => {
                        let v: Value = serde_json::from_slice(&d.data).unwrap();
                        if v["type"] == until {
                            return v;
                        }
                    }
                    Output::Event(_) => {}
                }
            };
            let wait = timeout.saturating_duration_since(Instant::now());
            let wait = wait.clamp(Duration::from_millis(1), Duration::from_millis(100));
            self.socket.set_read_timeout(Some(wait)).unwrap();
            let input = match self.socket.recv_from(&mut buf) {
                Ok((n, source)) => Input::Receive(
                    Instant::now(),
                    Receive {
                        proto: Protocol::Udp,
                        source,
                        destination: local,
                        contents: buf[..n].try_into().unwrap(),
                    },
                ),
                Err(_) => Input::Timeout(Instant::now()),
            };
            self.rtc.handle_input(input).unwrap();
        }
    }
}

fn connect(web: SocketAddr, request: &Value) -> (u16, Value) {
    let (status, body) = http(web, "POST", "/api/connect", Some(request));
    (status, json_of(&body))
}

fn challenge(web: SocketAddr) -> String {
    let v = json_of(&http(web, "GET", "/api/challenge", None).1);
    v["challenge"].as_str().unwrap().to_owned()
}

/// Waits until the host's session is over.
fn until_free(web: SocketAddr) {
    let asked = Instant::now();
    while json_of(&http(web, "GET", "/api/info", None).1)["busy"] == true {
        assert!(asked.elapsed() < Duration::from_secs(5), "still running");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The request of a remembered browser, proved as the viewer does.
fn proved(web: SocketAddr, b: &Browser, offer: &Value, take_over: bool) -> Value {
    let challenge = challenge(web);
    let proof = b.proof(&challenge, take_over, offer["sdp"].as_str().unwrap());
    json!({
        "browser": {"id": b.id, "challenge": challenge, "proof": proof},
        "offer": offer,
        "takeOver": take_over,
    })
}

#[test]
fn a_remembered_browser_needs_no_pin_until_it_is_forgotten() {
    let _serial = exclusive();
    let sec = Arc::new(HostSecurity::new(
        Identity::generate(),
        "zentrale",
        Trusted::default(),
        None,
    ));
    let host = Host::start(HostConfig {
        security: Some(sec.clone()),
        web: Some("127.0.0.1:0".into()),
        ..HostConfig::default()
    });
    let web = host.web_addr().expect("web server");

    // The PIN once, and the wish to be remembered: the secret comes over
    // the data channel.
    sec.open_pairing("482913");
    let mut first = peer();
    let (status, reply) = connect(web, &json!({"pin": "482913", "offer": first.offer}));
    assert_eq!(status, 200, "{reply}");
    first.accept(&reply);
    let ask = json!({"t": "remember", "name": "Firefox · Linux"});
    let got = first.run(Some(&ask), "remembered");
    let known = sec.browsers();
    assert_eq!(
        (known.len(), known[0].name.as_str()),
        (1, "Firefox · Linux")
    );
    let browser: Browser = serde_json::from_value(json!({
        "id": got["id"], "name": "", "secret": got["secret"], "paired_at": 0
    }))
    .unwrap();

    // Another browser. That a session is in the way costs the PIN nothing;
    // it opens one session.
    sec.open_pairing("111111");
    let mut other = peer();
    let mut ask = json!({"pin": "111111", "offer": other.offer});
    assert_eq!(connect(web, &ask), (403, json!({"error": "busy"})));
    ask["takeOver"] = json!(true);
    let (status, reply) = connect(web, &ask);
    assert_eq!(status, 200, "{reply}");
    let closed = (403, json!({"error": "pairing-closed"}));
    assert_eq!(connect(web, &ask), closed);
    other.accept(&reply);
    other.run(None, "stats");

    // Without a PIN. The session that runs ends only if its user said so.
    let mut second = peer();
    let ask = proved(web, &browser, &second.offer, false);
    assert_eq!(connect(web, &ask), (403, json!({"error": "busy"})));
    // What it proved holds for that request only.
    let mut changed = proved(web, &browser, &second.offer, false);
    changed["takeOver"] = json!(true);
    let unknown = (403, json!({"error": "unknown-browser"}));
    assert_eq!(connect(web, &changed), unknown);
    let mut others = proved(web, &browser, &second.offer, true);
    others["offer"] = peer().offer;
    assert_eq!(connect(web, &others), unknown);

    let ask = proved(web, &browser, &second.offer, true);
    let (status, reply) = connect(web, &ask);
    assert_eq!(status, 200, "{reply}");
    // Someone who listened sends it again: it was used.
    assert_eq!(connect(web, &ask), (400, json!({"error": "bad-request"})));
    second.accept(&reply);
    second.run(None, "stats");

    // Only watching: this session ends, the next one says so.
    assert_eq!(reply["viewOnly"], false);
    sec.set_view_only(&browser.id, true).unwrap();
    until_free(web);
    let mut third = peer();
    let (status, reply) = connect(web, &proved(web, &browser, &third.offer, false));
    assert_eq!((status, &reply["viewOnly"]), (200, &json!(true)), "{reply}");
    third.accept(&reply);
    third.run(None, "stats");
    // Its own session from before is not in its way.
    let mut again = peer();
    let (status, reply) = connect(web, &proved(web, &browser, &again.offer, false));
    assert_eq!(status, 200, "{reply}");
    again.accept(&reply);
    again.run(None, "stats");

    // Forgotten on the host: its session ends, and it is a stranger.
    sec.unpair(&browser.id).unwrap();
    until_free(web);
    let ask = proved(web, &browser, &peer().offer, true);
    assert_eq!(connect(web, &ask), unknown);
    host.stop();
}
