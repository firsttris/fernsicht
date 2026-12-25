//! End-to-end test harness.
//!
//! [`ImpairedLink`] is a UDP proxy between client and host that injects
//! the faults real networks have: random loss, bursts of it, duplication,
//! reordering, delay with jitter, blackouts, and a bottleneck whose queue
//! grows (and marks congestion, ECN). [`Scenario`] runs a real host agent and
//! a real client (in-process, same code as the binaries) through it.

pub mod http;

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use fernsicht_client::{ClientConfig, RunSummary};
use fernsicht_host_agent::{HostAgent, HostConfig, HostStats};
use fernsicht_net::socket::{self, bind_udp};
use fernsicht_proto::Packet;

/// Faults applied to one direction of the link.
#[derive(Clone, Copy, Debug, Default)]
pub struct Impairment {
    /// Probability of dropping a datagram.
    pub loss: f64,
    /// Probability of delivering a datagram twice.
    pub duplicate: f64,
    /// Probability of holding a datagram back so later ones overtake it.
    pub reorder: f64,
    /// Fixed one-way delay.
    pub delay: Duration,
    /// Extra random delay, uniform in `0..=jitter`.
    pub jitter: Duration,
    /// Drop everything from `start` (after the first datagram) for `length`.
    pub blackout: Option<(Duration, Duration)>,
    /// Every `period`, drop the next `count` datagrams in a row: more of a
    /// frame than FEC repairs.
    pub burst: Option<(Duration, u32)>,
    /// A bottleneck of this many kbit/s (0: none): datagrams queue for it.
    pub rate_kbps: u32,
    /// Its queue holds this long; beyond, it drops (tail drop).
    pub queue_limit: Option<Duration>,
    /// It marks datagrams CE that waited longer than this, instead of
    /// dropping them (an ECN-capable AQM).
    pub mark_ce_above: Option<Duration>,
}

impl Impairment {
    pub fn none() -> Self {
        Self::default()
    }

    pub fn loss(p: f64) -> Self {
        Self {
            loss: p,
            ..Self::default()
        }
    }

    fn is_transparent(&self) -> bool {
        self.loss == 0.0
            && self.duplicate == 0.0
            && self.reorder == 0.0
            && self.delay.is_zero()
            && self.jitter.is_zero()
            && self.blackout.is_none()
            && self.rate_kbps == 0
    }
}

/// One direction's state: the bottleneck, the bursts.
#[derive(Default)]
struct Path {
    /// When the bottleneck has sent everything queued so far.
    busy_until: Option<Instant>,
    /// When the next burst starts, and datagrams it still drops.
    next_burst: Option<Instant>,
    burst_left: u32,
}

/// Counters for one direction.
#[derive(Debug, Default)]
pub struct DirectionStats {
    pub forwarded: AtomicU64,
    pub dropped: AtomicU64,
    pub duplicated: AtomicU64,
    pub reordered: AtomicU64,
    /// Marked CE by the bottleneck.
    pub ce_marked: AtomicU64,
    /// How long datagrams waited for the bottleneck: all together, µs.
    pub waited_us: AtomicU64,
}

/// What the link observed.
#[derive(Debug, Default)]
pub struct LinkStats {
    /// Host → client.
    pub down: DirectionStats,
    /// Client → host.
    pub up: DirectionStats,
    /// Highest FEC redundancy (recovery/data, in ‰) seen on video groups
    /// with at least 10 data shards.
    pub max_redundancy_permille: AtomicU64,
    /// Video keyframe shards seen (first shard of each keyframe).
    pub keyframes: AtomicU64,
    /// Keyframe requests the client sent (plain sessions).
    pub keyframe_requests: AtomicU64,
}

/// xorshift64*, deterministic per seed.
struct Rng(u64);

impl Rng {
    fn chance(&mut self, p: f64) -> bool {
        p > 0.0 && self.unit() < p
    }

    fn unit(&mut self) -> f64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1u64 << 53) as f64
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Pending {
    due: Instant,
    seq: u64,
    to_client: bool,
    /// Arrives marked CE.
    ce: bool,
    data: Vec<u8>,
}

#[derive(Default)]
struct Queue {
    heap: Mutex<BinaryHeap<Reverse<Pending>>>,
    ready: Condvar,
}

/// A UDP proxy with independent impairments per direction.
pub struct ImpairedLink {
    addr: SocketAddr,
    stats: Arc<LinkStats>,
    stop: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
    /// For forging packets "from the host" (see [`Self::forge_to_client`]).
    client_side: Arc<UdpSocket>,
    client_addr: Arc<Mutex<Option<SocketAddr>>>,
}

impl ImpairedLink {
    /// Proxies to `host`. Clients connect to [`addr`](Self::addr).
    pub fn start(host: SocketAddr, down: Impairment, up: Impairment, seed: u64) -> Self {
        // Large buffers like the real endpoints, so the proxy itself never
        // drops keyframe bursts.
        let client_side = bind_udp("127.0.0.1:0").unwrap();
        let host_side = bind_udp("127.0.0.1:0").unwrap();
        host_side.connect(host).unwrap();
        for s in [&client_side, &host_side] {
            s.set_read_timeout(Some(Duration::from_millis(20))).unwrap();
        }
        let addr = client_side.local_addr().unwrap();
        let client_side = Arc::new(client_side);
        let host_side = Arc::new(host_side);
        let client_addr = Arc::new(Mutex::new(None::<SocketAddr>));
        let stats = Arc::new(LinkStats::default());
        let stop = Arc::new(AtomicBool::new(false));
        let queue = Arc::new(Queue::default());
        let epoch = Arc::new(Mutex::new(None::<Instant>));
        let seq = Arc::new(AtomicU64::new(0));

        let mut threads = Vec::new();
        // client → host
        {
            let (src, dst) = (client_side.clone(), host_side.clone());
            let (stats, stop, queue, client_addr, epoch, seq) = (
                stats.clone(),
                stop.clone(),
                queue.clone(),
                client_addr.clone(),
                epoch.clone(),
                seq.clone(),
            );
            threads.push(std::thread::spawn(move || {
                let mut rng = Rng(seed | 1);
                let mut path = Path::default();
                let mut buf = [0u8; 2048];
                while !stop.load(Ordering::Relaxed) {
                    let Ok((n, from)) = src.recv_from(&mut buf) else {
                        continue;
                    };
                    *client_addr.lock().unwrap() = Some(from);
                    observe(&buf[..n], &stats);
                    let t0 = *epoch.lock().unwrap().get_or_insert_with(Instant::now);
                    forward(
                        &buf[..n],
                        false,
                        &up,
                        &mut rng,
                        &mut path,
                        t0,
                        &stats.up,
                        &queue,
                        &seq,
                        &|d: &[u8]| {
                            let _ = dst.send(d);
                        },
                    );
                }
            }));
        }
        // host → client
        {
            let (src, dst) = (host_side.clone(), client_side.clone());
            let (stats, stop, queue, client_addr, epoch, seq) = (
                stats.clone(),
                stop.clone(),
                queue.clone(),
                client_addr.clone(),
                epoch.clone(),
                seq.clone(),
            );
            threads.push(std::thread::spawn(move || {
                let mut rng = Rng(seed.rotate_left(17) | 1);
                let mut path = Path::default();
                let mut buf = [0u8; 2048];
                while !stop.load(Ordering::Relaxed) {
                    let Ok(n) = src.recv(&mut buf) else {
                        continue;
                    };
                    observe(&buf[..n], &stats);
                    let Some(to) = *client_addr.lock().unwrap() else {
                        continue;
                    };
                    let t0 = *epoch.lock().unwrap().get_or_insert_with(Instant::now);
                    forward(
                        &buf[..n],
                        true,
                        &down,
                        &mut rng,
                        &mut path,
                        t0,
                        &stats.down,
                        &queue,
                        &seq,
                        &|d: &[u8]| {
                            let _ = dst.send_to(d, to);
                        },
                    );
                }
            }));
        }
        // delayed delivery
        {
            let (queue, stop) = (queue.clone(), stop.clone());
            let (client_side, host_side, client_addr) =
                (client_side.clone(), host_side.clone(), client_addr.clone());
            threads.push(std::thread::spawn(move || {
                loop {
                    let mut heap = queue.heap.lock().unwrap();
                    if stop.load(Ordering::Relaxed) {
                        return;
                    }
                    let now = Instant::now();
                    match heap.peek() {
                        Some(Reverse(p)) if p.due <= now => {
                            let Reverse(p) = heap.pop().unwrap();
                            drop(heap);
                            if p.to_client {
                                if let Some(to) = *client_addr.lock().unwrap() {
                                    // What a router marking congestion
                                    // forwards: the video's DSCP, ECN CE.
                                    let _ = if p.ce {
                                        let tos = socket::Marking::VIDEO_ECN.tos() | socket::CE;
                                        socket::send_tos(&client_side, to, &p.data, tos)
                                    } else {
                                        client_side.send_to(&p.data, to)
                                    };
                                }
                            } else {
                                let _ = host_side.send(&p.data);
                            }
                        }
                        Some(Reverse(p)) => {
                            let wait = p.due - now;
                            let _ = queue.ready.wait_timeout(heap, wait).unwrap();
                        }
                        None => {
                            let _ = queue
                                .ready
                                .wait_timeout(heap, Duration::from_millis(20))
                                .unwrap();
                        }
                    }
                }
            }));
        }

        Self {
            addr,
            stats,
            stop,
            threads,
            client_side,
            client_addr,
        }
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// Sends `data` to the client as if from the host: an attacker who can
    /// forge the host's address. False before the client sent anything.
    pub fn forge_to_client(&self, data: &[u8]) -> bool {
        let Some(to) = *self.client_addr.lock().unwrap() else {
            return false;
        };
        self.client_side.send_to(data, to).is_ok()
    }

    pub fn stats(&self) -> &LinkStats {
        &self.stats
    }
}

impl Drop for ImpairedLink {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

/// Records protocol facts the tests assert on (FEC redundancy, keyframes,
/// keyframe requests).
fn observe(datagram: &[u8], stats: &LinkStats) {
    match Packet::decode(datagram) {
        Ok(Packet::Video(h, _)) => {
            if h.data_shards >= 10 {
                let permille = u64::from(h.recovery_shards) * 1000 / u64::from(h.data_shards);
                stats
                    .max_redundancy_permille
                    .fetch_max(permille, Ordering::Relaxed);
            }
            if h.keyframe && h.group_index == 0 && h.shard_index == 0 {
                stats.keyframes.fetch_add(1, Ordering::Relaxed);
            }
        }
        Ok(Packet::KeyframeRequest(_)) => {
            stats.keyframe_requests.fetch_add(1, Ordering::Relaxed);
        }
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn forward(
    data: &[u8],
    to_client: bool,
    imp: &Impairment,
    rng: &mut Rng,
    path: &mut Path,
    t0: Instant,
    stats: &DirectionStats,
    queue: &Queue,
    seq: &AtomicU64,
    send_now: &dyn Fn(&[u8]),
) {
    if let Some((start, len)) = imp.blackout {
        let t = t0.elapsed();
        if t >= start && t < start + len {
            stats.dropped.fetch_add(1, Ordering::Relaxed);
            return;
        }
    }
    if rng.chance(imp.loss) || in_burst(imp, path, Instant::now()) {
        stats.dropped.fetch_add(1, Ordering::Relaxed);
        return;
    }
    // The bottleneck: a datagram waits for those before it, then takes its
    // own time on the wire.
    let now = Instant::now();
    let (mut queued, mut ce) = (Duration::ZERO, false);
    if imp.rate_kbps > 0 {
        let start = path.busy_until.map_or(now, |t| t.max(now));
        let wait = start - now;
        if imp.queue_limit.is_some_and(|limit| wait > limit) {
            stats.dropped.fetch_add(1, Ordering::Relaxed);
            return;
        }
        let wire = Duration::from_micros(data.len() as u64 * 8_000 / u64::from(imp.rate_kbps));
        path.busy_until = Some(start + wire);
        queued = wait + wire;
        let us = queued.as_micros() as u64;
        stats.waited_us.fetch_add(us, Ordering::Relaxed);
        ce = imp.mark_ce_above.is_some_and(|above| wait > above);
        if ce {
            stats.ce_marked.fetch_add(1, Ordering::Relaxed);
        }
    }
    let copies = if rng.chance(imp.duplicate) {
        stats.duplicated.fetch_add(1, Ordering::Relaxed);
        2
    } else {
        1
    };
    for _ in 0..copies {
        stats.forwarded.fetch_add(1, Ordering::Relaxed);
        if imp.is_transparent() {
            send_now(data);
            continue;
        }
        let mut delay = queued + imp.delay + imp.jitter.mul_f64(rng.unit());
        if rng.chance(imp.reorder) {
            stats.reordered.fetch_add(1, Ordering::Relaxed);
            delay += Duration::from_millis(3);
        }
        let mut heap = queue.heap.lock().unwrap();
        heap.push(Reverse(Pending {
            due: Instant::now() + delay,
            seq: seq.fetch_add(1, Ordering::Relaxed),
            to_client,
            ce,
            data: data.to_vec(),
        }));
        drop(heap);
        queue.ready.notify_one();
    }
}

/// Whether a burst drops this datagram: one starts every period (the
/// first a period after the first datagram).
fn in_burst(imp: &Impairment, path: &mut Path, now: Instant) -> bool {
    let Some((period, count)) = imp.burst else {
        return false;
    };
    let next = *path.next_burst.get_or_insert(now + period);
    if now >= next {
        path.next_burst = Some(next + period);
        path.burst_left = count;
    }
    let dropping = path.burst_left > 0;
    path.burst_left = path.burst_left.saturating_sub(1);
    dropping
}

/// A running host agent on an ephemeral localhost port.
pub struct Host {
    addr: SocketAddr,
    web_addr: Option<SocketAddr>,
    stats: Arc<HostStats>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Host {
    pub fn start(cfg: HostConfig) -> Self {
        Self::start_at("127.0.0.1:0", cfg)
    }

    /// A host that listens on `bind`.
    pub fn start_at(bind: &str, cfg: HostConfig) -> Self {
        let agent = HostAgent::bind(HostConfig {
            bind: bind.into(),
            ..cfg
        })
        .expect("bind host");
        let addr = agent.local_addr().unwrap();
        let web_addr = agent.web_addr();
        let stats = agent.stats();
        let stop = Arc::new(AtomicBool::new(false));
        let s = stop.clone();
        let thread = std::thread::spawn(move || agent.run(s).expect("host failed"));
        Self {
            addr,
            web_addr,
            stats,
            stop,
            thread: Some(thread),
        }
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn stats(&self) -> Arc<HostStats> {
        self.stats.clone()
    }

    /// The web viewer's address (with `HostConfig::web`).
    pub fn web_addr(&self) -> Option<SocketAddr> {
        self.web_addr
    }

    /// Stops the host (it says `Bye` to its client) and waits for it.
    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            t.join().expect("host thread panicked");
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// One streaming run: host, impaired link, client.
#[derive(Clone, Debug)]
pub struct Scenario {
    pub width: u16,
    pub height: u16,
    pub fps: u16,
    pub bitrate_kbps: u32,
    pub duration: Duration,
    pub down: Impairment,
    pub up: Impairment,
    pub seed: u64,
}

impl Default for Scenario {
    fn default() -> Self {
        Self {
            width: 1280,
            height: 720,
            fps: 60,
            bitrate_kbps: 10_000,
            duration: Duration::from_secs(3),
            down: Impairment::none(),
            up: Impairment::none(),
            seed: 0x5EED,
        }
    }
}

pub struct Outcome {
    pub summary: RunSummary,
    pub link: Arc<LinkStats>,
    pub host: Arc<HostStats>,
}

impl Outcome {
    /// Frames the host dropped itself because it fell behind (CPU overload
    /// on a busy test machine). These are not network losses.
    pub fn host_overflows(&self) -> u64 {
        HostStats::get(&self.host.send_overflows)
    }

    /// Frames lost that the host did not drop itself: the network's share.
    pub fn network_frame_drops(&self) -> u64 {
        u64::from(self.summary.receiver.frames_dropped).saturating_sub(self.host_overflows())
    }

    /// Frames a perfect run would have shown.
    pub fn expected_frames(scenario: &Scenario) -> u64 {
        (scenario.duration.as_secs_f64() * f64::from(scenario.fps)) as u64
    }
}

/// Streaming runs measure timing, so they must not compete for the CPU.
/// Every run in this process takes this lock (see also [`exclusive`]).
static STREAMING: Mutex<()> = Mutex::new(());

/// Holds the streaming lock for tests that drive host and client directly.
pub fn exclusive() -> std::sync::MutexGuard<'static, ()> {
    STREAMING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Scenario {
    pub fn run(&self) -> Outcome {
        let _serial = exclusive();
        let host = Host::start(HostConfig::default());
        let link = ImpairedLink::start(host.addr(), self.down, self.up, self.seed);
        let summary = fernsicht_client::run(
            ClientConfig {
                host: link.addr().to_string(),
                width: self.width,
                height: self.height,
                fps: self.fps,
                bitrate_kbps: self.bitrate_kbps,
                duration: Some(self.duration),
                ..ClientConfig::default()
            },
            Arc::new(AtomicBool::new(false)),
        )
        .expect("client run failed");
        let stats = link.stats.clone();
        let host_stats = host.stats();
        drop(link);
        host.stop();
        Outcome {
            summary,
            link: stats,
            host: host_stats,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::UdpSocket;

    fn echo_server() -> (SocketAddr, Arc<AtomicBool>) {
        let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
        sock.set_read_timeout(Some(Duration::from_millis(20)))
            .unwrap();
        let addr = sock.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let s = stop.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 2048];
            while !s.load(Ordering::Relaxed) {
                if let Ok((n, from)) = sock.recv_from(&mut buf) {
                    let _ = sock.send_to(&buf[..n], from);
                }
            }
        });
        (addr, stop)
    }

    fn roundtrips(link: &ImpairedLink, n: u32) -> (u32, Duration) {
        let c = UdpSocket::bind("127.0.0.1:0").unwrap();
        c.connect(link.addr()).unwrap();
        c.set_read_timeout(Some(Duration::from_millis(200)))
            .unwrap();
        let mut got = 0;
        let start = Instant::now();
        for i in 0..n {
            c.send(&i.to_le_bytes()).unwrap();
        }
        let mut buf = [0u8; 16];
        while c.recv(&mut buf).is_ok() {
            got += 1;
        }
        (got, start.elapsed())
    }

    #[test]
    fn transparent_link_forwards_everything() {
        let (echo, stop) = echo_server();
        let link = ImpairedLink::start(echo, Impairment::none(), Impairment::none(), 1);
        let (got, _) = roundtrips(&link, 100);
        assert_eq!(got, 100);
        stop.store(true, Ordering::Relaxed);
    }

    #[test]
    fn loss_and_duplication_change_counts() {
        let (echo, stop) = echo_server();
        let down = Impairment {
            loss: 0.3,
            ..Impairment::none()
        };
        let up = Impairment {
            duplicate: 1.0,
            ..Impairment::none()
        };
        let link = ImpairedLink::start(echo, down, up, 7);
        let (got, _) = roundtrips(&link, 200);
        // 200 sent, all duplicated upstream (400), ~30 % lost downstream.
        let st = link.stats();
        assert_eq!(st.up.duplicated.load(Ordering::Relaxed), 200);
        assert_eq!(st.up.forwarded.load(Ordering::Relaxed), 400);
        let dropped = st.down.dropped.load(Ordering::Relaxed) as f64;
        let forwarded = st.down.forwarded.load(Ordering::Relaxed) as f64;
        let ratio = dropped / (dropped + forwarded);
        assert!((0.2..0.4).contains(&ratio), "loss ratio {ratio}");
        assert!(got as f64 <= forwarded, "{got} > {forwarded}");
        stop.store(true, Ordering::Relaxed);
    }

    #[test]
    fn delay_is_applied() {
        let (echo, stop) = echo_server();
        let d = Impairment {
            delay: Duration::from_millis(30),
            ..Impairment::none()
        };
        let link = ImpairedLink::start(echo, d, d, 3);
        let c = UdpSocket::bind("127.0.0.1:0").unwrap();
        c.connect(link.addr()).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        let start = Instant::now();
        c.send(b"x").unwrap();
        let mut buf = [0u8; 4];
        c.recv(&mut buf).unwrap();
        assert!(start.elapsed() >= Duration::from_millis(60));
        stop.store(true, Ordering::Relaxed);
    }

    #[test]
    fn blackout_drops_a_window() {
        let (echo, stop) = echo_server();
        let b = Impairment {
            blackout: Some((Duration::ZERO, Duration::from_secs(10))),
            ..Impairment::none()
        };
        let link = ImpairedLink::start(echo, b, Impairment::none(), 3);
        let (got, _) = roundtrips(&link, 20);
        assert_eq!(got, 0);
        stop.store(true, Ordering::Relaxed);
    }
}
