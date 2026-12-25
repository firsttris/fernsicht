//! Files between the real client and host during a session, both ways:
//! encrypted, on paths that lose packets and on a narrow one.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use fernsicht_client::files::{FileProgress, FileStep};
use fernsicht_client::{ClientConfig, ClientSecurity, Identity, InputHandle, RunSummary, Trusted};
use fernsicht_e2e::{Host, ImpairedLink, Impairment, exclusive};
use fernsicht_files::place::Folder;
use fernsicht_host_agent::control::send_path;
use fernsicht_host_agent::{HostConfig, HostSecurity, InputKind};
use fernsicht_input::Recorder;

/// A host with an empty download folder, and a device paired with it.
struct Setup {
    host: Host,
    dir: PathBuf,
    security: Arc<ClientSecurity>,
}

impl Setup {
    fn new(name: &str, view_only: bool) -> Self {
        let dir = std::env::temp_dir().join(format!("fs-e2e-files-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let sec = Arc::new(HostSecurity::new(
            Identity::generate(),
            "zentrale",
            Trusted::default(),
            None,
        ));
        let host = Host::start(HostConfig {
            security: Some(sec.clone()),
            input: InputKind::Record(Recorder::default()),
            files: Folder::At(dir.join("Downloads")),
            control: Some(dir.join("control.sock")),
            ..HostConfig::default()
        });
        sec.open_pairing("246810");
        let identity = Identity::generate();
        let addr = host.addr().to_string();
        let peer = fernsicht_client::pair(&addr, "246810", &identity, "laptop").unwrap();
        sec.set_view_only("laptop", view_only).unwrap();
        Self {
            host,
            dir,
            security: Arc::new(ClientSecurity {
                identity,
                host: peer.key,
            }),
        }
    }

    /// Sends `files` in a session through `up` until the last is over.
    fn send(
        &self,
        files: &[&Path],
        up: Impairment,
    ) -> (Vec<FileProgress>, RunSummary, ImpairedLink) {
        self.session(files.len(), (Impairment::none(), up), |cfg| {
            let share = cfg.files.clone();
            files.iter().for_each(|f| share.send(f.to_path_buf()));
        })
    }

    /// The host sends `file` to the client through `down`.
    fn send_back(
        &self,
        file: &Path,
        down: Impairment,
    ) -> (Vec<FileProgress>, RunSummary, ImpairedLink) {
        self.session(1, (down, Impairment::none()), |_| {
            send_path(&self.dir.join("control.sock"), file).unwrap();
        })
    }

    /// A session with files, started by `go` once there is a picture, until
    /// `count` of them are over.
    fn session(
        &self,
        count: usize,
        (down, up): (Impairment, Impairment),
        go: impl FnOnce(&ClientConfig),
    ) -> (Vec<FileProgress>, RunSummary, ImpairedLink) {
        let link = ImpairedLink::start(self.host.addr(), down, up, 7);
        let cfg = ClientConfig {
            host: link.addr().to_string(),
            width: 640,
            height: 360,
            security: Some(self.security.clone()),
            input: Some(Arc::new(InputHandle::default())),
            downloads: Folder::At(self.dir.join("Here")),
            ..ClientConfig::default()
        };
        let (stats_tx, stats) = channel();
        cfg.hud.on_stats(move |_| {
            let _ = stats_tx.send(());
        });
        let (tx, rx) = channel();
        cfg.files.on_progress(move |p| drop(tx.send(p.clone())));
        let stop = Arc::new(AtomicBool::new(false));
        let (running, ended) = (cfg.clone(), stop.clone());
        let session = std::thread::spawn(move || fernsicht_client::run(running, ended));
        stats
            .recv_timeout(Duration::from_secs(20))
            .expect("a picture");
        go(&cfg);
        let ends = (0..count).map(|_| end(&rx)).collect();
        stop.store(true, Ordering::Release);
        (ends, session.join().unwrap().unwrap(), link)
    }

    fn arrived(&self, name: &str) -> std::io::Result<Vec<u8>> {
        std::fs::read(self.dir.join("Downloads").join(name))
    }

    fn done(self) {
        self.host.stop();
        std::fs::remove_dir_all(&self.dir).unwrap();
    }
}

/// How the next file ends.
fn end(rx: &Receiver<FileProgress>) -> FileProgress {
    std::iter::repeat_with(|| {
        rx.recv_timeout(Duration::from_secs(30))
            .expect("it goes on")
    })
    .find(|p| p.state != FileStep::Moving)
    .unwrap()
}

fn file(s: &Setup, name: &str, len: usize) -> (PathBuf, Vec<u8>) {
    let data: Vec<u8> = (0..len).map(|i| (i * 7 + i / 999) as u8).collect();
    let path = s.dir.join(name);
    std::fs::write(&path, &data).unwrap();
    (path, data)
}

#[test]
fn dropped_files_arrive_in_the_hosts_folder_despite_losses() {
    let _serial = exclusive();
    let s = Setup::new("loss", false);
    let (photo, photo_data) = file(&s, "Foto März.jpg", 1_200_000);
    let (note, note_data) = file(&s, "notiz.txt", 5);
    let (ends, summary, _) = s.send(&[&photo, &note], Impairment::loss(0.02));
    let of = |name: &str, size| FileProgress {
        name: name.into(),
        size,
        done: size,
        state: FileStep::Done,
        incoming: false,
    };
    assert_eq!(ends, [of("Foto März.jpg", 1_200_000), of("notiz.txt", 5)]);
    assert!(s.arrived("Foto März.jpg").unwrap() == photo_data);
    assert!(s.arrived("notiz.txt").unwrap() == note_data);
    assert!(summary.frames_presented > 30, "{summary:?}");
    s.done();
}

#[test]
fn a_file_leaves_a_narrow_path_to_the_input() {
    let _serial = exclusive();
    let s = Setup::new("narrow", false);
    let (path, data) = file(&s, "a.bin", 3_000_000);
    // 16 Mbit/s with a second of queue: a sender that fills it would make
    // every key wait that long.
    let narrow = Impairment {
        rate_kbps: 16_000,
        queue_limit: Some(Duration::from_secs(1)),
        ..Impairment::none()
    };
    let began = Instant::now();
    let (ends, _, link) = s.send(&[&path], narrow);
    let took = began.elapsed();
    assert_eq!(ends[0].state, FileStep::Done);
    assert!(s.arrived("a.bin").unwrap() == data);
    let up = &link.stats().up;
    let waited = up.waited_us.load(Ordering::Relaxed) / up.forwarded.load(Ordering::Relaxed);
    println!("{took:?}, waited {waited} µs on average");
    assert!(waited < 100_000, "{waited} µs in the queue on average");
    s.done();
}

#[test]
fn the_host_sends_a_file_beside_the_picture() {
    let _serial = exclusive();
    let s = Setup::new("back", false);
    let (path, data) = file(&s, "Bericht.pdf", 1_500_000);
    // Room for the picture and as much again.
    let down = Impairment {
        loss: 0.01,
        rate_kbps: 40_000,
        queue_limit: Some(Duration::from_secs(1)),
        ..Impairment::none()
    };
    let (ends, summary, link) = s.send_back(&path, down);
    assert!(ends[0].incoming && ends[0].state == FileStep::Done);
    assert!(std::fs::read(s.dir.join("Here/Bericht.pdf")).unwrap() == data);
    let way = &link.stats().down;
    let waited = way.waited_us.load(Ordering::Relaxed) / way.forwarded.load(Ordering::Relaxed);
    println!("waited {waited} µs on average; {summary:?}");
    assert!(waited < 100_000, "{waited} µs in the queue on average");
    assert!(summary.frames_presented > 20, "{summary:?}");
    s.done();
}

/// More files than may wait at the host: whoever hands them in waits.
#[test]
fn folders_go_both_ways() {
    let _serial = exclusive();
    let s = Setup::new("folder", false);
    for (dir, count) in [("Fotos", 1), ("Fotos/2024", 80)] {
        std::fs::create_dir_all(s.dir.join(dir)).unwrap();
        for i in 0..count {
            std::fs::write(
                s.dir.join(dir).join(format!("{i}.txt")),
                format!("{dir}{i}"),
            )
            .unwrap();
        }
    }
    let folder = s.dir.join("Fotos");
    let there = (Impairment::none(), Impairment::none());
    let (sent, ..) = s.session(81, there, |cfg| cfg.files.send(folder.clone()));
    let control = s.dir.join("control.sock");
    let (got, ..) = s.session(81, there, |_| {
        assert_eq!(send_path(&control, &folder).unwrap(), 81);
    });
    for (ends, to) in [(sent, "Downloads"), (got, "Here")] {
        assert!(ends.iter().all(|e| e.state == FileStep::Done), "{ends:?}");
        assert!(ends.iter().any(|e| e.name == "Fotos/2024/79.txt"));
        let read = |f: &str| std::fs::read_to_string(s.dir.join(to).join(f)).unwrap();
        assert_eq!(read("Fotos/0.txt"), "Fotos0");
        assert_eq!(read("Fotos/2024/79.txt"), "Fotos/202479");
    }
    s.done();
}

#[test]
fn a_device_that_may_only_watch_sends_no_files() {
    let _serial = exclusive();
    let s = Setup::new("watch", true);
    let (path, _) = file(&s, "a.txt", 10);
    let (ends, ..) = s.send(&[&path], Impairment::none());
    assert_eq!(ends[0].state, FileStep::Refused);
    assert!(!s.dir.join("Downloads").exists());
    s.done();
}
