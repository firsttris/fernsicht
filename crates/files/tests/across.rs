//! Files through both threads, over a link that loses packets.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use fernsicht_core::clock::now_us;
use fernsicht_files::inbox::{Inbox, Into, refuse};
use fernsicht_files::outbox::Outbox;
use fernsicht_files::pictures::Pictures;
use fernsicht_files::place::Folder;
use fernsicht_files::{Progress, State, Why};
use fernsicht_proto::Packet;

type Told = Arc<Mutex<Vec<Progress>>>;

struct Link {
    out: Arc<Outbox>,
    sent: Told,
    received: Told,
    dir: PathBuf,
}

/// Loses about one packet in `lose` (0: none), the same ones each time.
fn dice(lose: u32) -> impl Fn() -> bool {
    let n = Mutex::new(0x9E37_79B9_7F4A_7C15u64);
    move || {
        let mut n = n.lock().unwrap();
        *n ^= *n << 13;
        *n ^= *n >> 7;
        *n ^= *n << 17;
        lose != 0 && (*n >> 20).is_multiple_of(u64::from(lose))
    }
}

fn link(name: &str, lose: u32, takes: bool) -> Link {
    let dir = std::env::temp_dir().join(format!("fs-across-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("from")).unwrap();
    let (sent, received) = (Told::default(), Told::default());
    let out: Arc<OnceLock<Arc<Outbox>>> = Arc::default();

    let (back, lost) = (out.clone(), dice(lose));
    let answers = move |p: &[u8]| {
        if let (false, Ok(Packet::FileAck(a)), Some(out)) = (lost(), Packet::decode(p), back.get())
        {
            out.heard(a);
        }
    };
    let told = received.clone();
    let to = Into::Folder(Folder::At(dir.join("to")));
    let answers = Arc::new(answers);
    let answer = answers.clone();
    let inbox = Inbox::start(
        1,
        to,
        move |p: &[u8]| answer(p),
        move |p| told.lock().unwrap().push(p),
    )
    .unwrap();

    let lost = dice(lose);
    let there = move |p: &[u8]| {
        if lost() {
            return;
        }
        match Packet::decode(p).unwrap() {
            Packet::FileOffer(o) if !takes => refuse(&o, |p| answers(p)),
            Packet::FileOffer(o) => inbox.offered(&o),
            Packet::FileChunk(c, data) => inbox.piece(c, data, now_us()),
            Packet::FileCancel(c) => inbox.cancelled(&c),
            p => panic!("{p:?}"),
        }
    };
    let told = sent.clone();
    let outbox = Arc::new(
        Outbox::start(
            1,
            there,
            move |p| told.lock().unwrap().push(p),
            || f64::INFINITY,
        )
        .unwrap(),
    );
    assert!(out.set(outbox.clone()).is_ok());
    Link {
        out: outbox,
        sent,
        received,
        dir,
    }
}

fn bytes(n: usize) -> Vec<u8> {
    (0..n).map(|i| (i * 31 + i / 1024) as u8).collect()
}

fn ends(t: &Told) -> Vec<(String, State)> {
    let t = t.lock().unwrap();
    t.iter()
        .filter(|p| p.state != State::Moving)
        .map(|p| (p.name.clone(), p.state))
        .collect()
}

fn wait_for_ends(t: &Told, n: usize) -> Vec<(String, State)> {
    let until = Instant::now() + Duration::from_secs(40);
    while ends(t).len() < n {
        assert!(Instant::now() < until, "{:?}", t.lock().unwrap().last());
        std::thread::sleep(Duration::from_millis(5));
    }
    ends(t)
}

fn put(l: &Link, name: &str, data: &[u8]) -> PathBuf {
    let p = l.dir.join("from").join(name);
    std::fs::write(&p, data).unwrap();
    p
}

fn files_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map(|d| {
            d.map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

#[test]
fn files_arrive_whole_one_after_the_other_despite_losses() {
    let l = link("loss", 30, true);
    let (big, empty) = (bytes(1_500_001), Vec::new());
    let path = put(&l, "groß.bin", &big);
    l.out.add(path.clone());
    l.out.add(put(&l, "leer", &empty));
    l.out.add(path);
    let done = |n: &str| (n.to_owned(), State::Done);
    assert_eq!(
        wait_for_ends(&l.sent, 3),
        [done("groß.bin"), done("leer"), done("groß.bin")]
    );
    assert_eq!(wait_for_ends(&l.received, 3)[2], done("groß (1).bin"));
    let to = l.dir.join("to");
    assert_eq!(files_in(&to), ["groß (1).bin", "groß.bin", "leer"]);
    assert_eq!(std::fs::read(to.join("groß.bin")).unwrap(), big);
    assert_eq!(std::fs::read(to.join("groß (1).bin")).unwrap(), big);
    let last = l.sent.lock().unwrap().last().cloned().unwrap();
    assert_eq!((last.done, last.size), (1_500_001, 1_500_001));
    std::fs::remove_dir_all(&l.dir).unwrap();
}

#[test]
fn what_cannot_be_sent_is_said() {
    let l = link("refused", 0, false);
    l.out.add(put(&l, "a", b"x"));
    std::fs::create_dir(l.dir.join("empty")).unwrap();
    l.out.add(l.dir.join("empty"));
    l.out.add("/dev/null".into());
    l.out.add(l.dir.join("nothing"));
    let why: Vec<State> = wait_for_ends(&l.sent, 4).into_iter().map(|e| e.1).collect();
    let unreadable = State::Failed(Why::Unreadable);
    assert_eq!(
        why,
        [
            State::Failed(Why::Refused),
            unreadable,
            unreadable,
            unreadable
        ]
    );
    assert!(files_in(&l.dir.join("to")).is_empty());
    std::fs::remove_dir_all(&l.dir).unwrap();
}

#[test]
fn a_folder_arrives_with_its_folders() {
    let l = link("folder", 30, true);
    std::fs::create_dir_all(l.dir.join("from/Fotos/März")).unwrap();
    put(&l, "Fotos/a.jpg", b"a");
    put(&l, "Fotos/März/b.jpg", &bytes(100_000));
    l.out.add(l.dir.join("from/Fotos"));
    let done = |n: &str| (n.to_owned(), State::Done);
    let all = [done("Fotos/März/b.jpg"), done("Fotos/a.jpg")];
    assert_eq!(wait_for_ends(&l.sent, 2), all);
    assert_eq!(wait_for_ends(&l.received, 2), all);
    let to = l.dir.join("to/Fotos");
    assert_eq!(files_in(&to), ["März", "a.jpg"]);
    assert_eq!(
        std::fs::read(to.join("März/b.jpg")).unwrap(),
        bytes(100_000)
    );
    std::fs::remove_dir_all(&l.dir).unwrap();
}

#[test]
fn a_refused_folder_is_refused_once() {
    let l = link("refused-folder", 0, false);
    std::fs::create_dir_all(l.dir.join("from/many")).unwrap();
    for n in ["many/a", "many/b", "many/c"] {
        put(&l, n, b"x");
    }
    l.out.add(l.dir.join("from/many"));
    l.out.add(put(&l, "last", b"x"));
    let refused = |n: &str| (n.to_owned(), State::Failed(Why::Refused));
    let ends = wait_for_ends(&l.sent, 2);
    assert_eq!(ends, [refused("many/a"), refused("last")]);
    std::fs::remove_dir_all(&l.dir).unwrap();
}

#[test]
fn a_file_cut_off_leaves_nothing_behind() {
    let l = link("cut", 0, true);
    let Link {
        out,
        sent,
        received,
        dir,
    } = l;
    let path = dir.join("from/a");
    // Larger than what goes in the moment before the session ends.
    let f = std::fs::File::create(&path).unwrap();
    f.set_len(20_000_000_000).unwrap();
    out.add(path);
    let until = Instant::now() + Duration::from_secs(20);
    while received.lock().unwrap().is_empty() {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(5));
    }
    // The file gets shorter while it goes: the sender gives up.
    f.set_len(0).unwrap();
    drop(f);
    let end = |why| [("a".to_owned(), State::Failed(why))];
    assert_eq!(wait_for_ends(&sent, 1), end(Why::Changed));
    assert_eq!(wait_for_ends(&received, 1), end(Why::Cancelled));
    assert!(files_in(&dir.join("to")).is_empty());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Two sides' clipboards, joined by two threads' worth of packets.
fn clipboards() -> (Arc<Mutex<Pictures>>, Arc<Mutex<Pictures>>) {
    type Side = Arc<OnceLock<Arc<Mutex<Pictures>>>>;
    let (left, right) = (Side::default(), Side::default());
    // Handed over by a thread each: a side's own packets must not take its
    // lock while it holds it.
    let to = |side: &Side| {
        let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
        let side = side.clone();
        std::thread::spawn(move || {
            for p in rx {
                if let Some(s) = side.get() {
                    let packet = Packet::decode(&p).unwrap();
                    assert!(s.lock().unwrap().on_packet(&packet, now_us()));
                }
            }
        });
        move |p: &[u8]| drop(tx.send(p.to_vec()))
    };
    let start = |send| Pictures::start(1, send, || f64::INFINITY).unwrap();
    let a = Arc::new(Mutex::new(start(to(&right))));
    let b = Arc::new(Mutex::new(start(to(&left))));
    assert!(left.set(a.clone()).is_ok() && right.set(b.clone()).is_ok());
    (a, b)
}

fn picture_at(side: &Mutex<Pictures>) -> Vec<u8> {
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(p) = side.lock().unwrap().arrived() {
            return p;
        }
        assert!(Instant::now() < until, "no picture");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_copied_picture_goes_across_and_does_not_come_back() {
    let (a, b) = clipboards();
    let png = bytes(700_001);
    assert!(a.lock().unwrap().copied(png.clone()));
    assert!(!a.lock().unwrap().copied(png.clone()), "announced again");
    assert_eq!(picture_at(&b), png);
    // The desktop there offers it again, as other bytes too.
    assert!(!b.lock().unwrap().copied(png.clone()));
    assert!(!b.lock().unwrap().copied(bytes(5)));
    // Something else was copied since: the same picture is news again.
    b.lock().unwrap().outdated();
    assert!(b.lock().unwrap().copied(png.clone()));
    assert_eq!(picture_at(&a), png);
}

#[test]
fn only_the_newest_picture_arrives() {
    let (a, b) = clipboards();
    let (old, new) = (bytes(30_000_000), bytes(2_000));
    assert!(a.lock().unwrap().copied(old));
    assert!(a.lock().unwrap().copied(new.clone()));
    assert_eq!(picture_at(&b), new);
    assert!(!a.lock().unwrap().copied(vec![0; 33 << 20]), "too large");
}
