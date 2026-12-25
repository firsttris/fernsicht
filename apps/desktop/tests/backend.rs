//! The app's logic against a real host (in this process) and the real
//! client program (headless): find, pair, connect, overlay, disconnect,
//! forget, and the host on "this machine".

// With the host, which is for Linux.
#![cfg(not(windows))]

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use fernsicht_client::files::FileStep;
use fernsicht_desktop::backend::Backend;
use fernsicht_files::place::Folder;
use fernsicht_host_agent::{HostAgent, HostConfig, HostDescription, HostSecurity, InputKind};
use fernsicht_secure::{Identity, Trusted};

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("fernsicht-app-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn client_program() -> PathBuf {
    escargot::CargoBuild::new()
        .manifest_path(concat!(env!("CARGO_MANIFEST_DIR"), "/../client/Cargo.toml"))
        .bin("fernsicht-client")
        .run()
        .expect("building fernsicht-client")
        .path()
        .to_path_buf()
}

fn wait_for(what: &str, mut f: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !f() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn find_pair_connect_and_forget() {
    let dir = temp("state");
    let control = dir.join("host-control.sock");
    let sec = Arc::new(HostSecurity::new(
        Identity::generate(),
        "zentrale",
        Trusted::default(),
        None,
    ));
    let agent = HostAgent::bind(HostConfig {
        bind: "127.0.0.1:0".into(),
        security: Some(sec.clone()),
        control: Some(control.clone()),
        description: HostDescription {
            os: "Bazzite".into(),
            gpu: "Testbild".into(),
        },
        input: InputKind::Record(Default::default()),
        files: Folder::At(dir.join("Downloads")),
        ..HostConfig::default()
    })
    .unwrap();
    let addr = agent.local_addr().unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let host = {
        let stop = stop.clone();
        std::thread::spawn(move || agent.run(stop))
    };
    wait_for("the control socket", || control.exists());

    let mut app = Backend::new(dir.join("client"));
    app.client = client_program();
    app.client_args = [
        "--headless",
        "--no-audio",
        "--no-files",
        "--width",
        "640",
        "--height",
        "360",
    ]
    .map(String::from)
    .to_vec();
    app.control = Some(control);
    app.extra_targets = vec![addr];
    app.discovery_wait = Duration::from_millis(300);

    // A second computer, where the host is not "this machine".
    let mut remote = Backend::new(dir.join("remote"));
    remote.client = app.client.clone();
    remote.client_args = app.client_args.clone();
    remote.control = Some(dir.join("no-host-here.sock"));
    remote.extra_targets = vec![addr];
    remote.discovery_wait = app.discovery_wait;

    // This computer does not list its own host.
    let id = sec.public_key().fingerprint();
    assert!(!app.devices().unwrap().iter().any(|d| d.id == id));

    // Found, not paired yet. By key: a real host in the LAN may be called
    // "zentrale" too.
    let list = remote.devices().unwrap();
    let zentrale = list.iter().find(|d| d.id == id).expect("found");
    assert_eq!(zentrale.name, "zentrale");
    assert!(zentrale.online && !zentrale.paired && !zentrale.pairing);
    assert_eq!(zentrale.os, "Bazzite");

    // "This machine" runs the host: the app opens pairing there.
    let me = app.this_machine();
    let status = me.host.expect("host status");
    assert_eq!(status.name, "zentrale");
    // The GPU setting goes to the host and comes back in its status.
    app.set_gpu_boost(false).unwrap();
    assert!(!app.this_machine().host.unwrap().gpu_boost);
    app.set_gpu_boost(true).unwrap();
    assert!(app.this_machine().host.unwrap().gpu_boost);
    let pin = app.open_pairing().unwrap().pin;
    assert!(
        remote
            .devices()
            .unwrap()
            .iter()
            .any(|d| d.id == id && d.pairing)
    );
    // A wrong PIN is told apart by its code, not its words.
    let wrong = if pin == "000000" { "000001" } else { "000000" };
    let e = remote.pair(&addr.to_string(), wrong).unwrap_err();
    assert_eq!(
        fernsicht_client::failure_of(&e).code,
        fernsicht_client::FailureCode::WrongPin,
        "{e:#}"
    );
    let paired = remote.pair(&addr.to_string(), &pin).unwrap();
    assert_eq!((paired.id.as_str(), paired.paired), (id.as_str(), true));
    assert_eq!(sec.paired().len(), 1);
    let list = remote.devices().unwrap();
    assert!(list[0].id == id && list[0].paired && list[0].online);
    // Paired or not, this computer still does not list itself.
    assert!(!app.devices().unwrap().iter().any(|d| d.id == id));

    // Paired by its name, like a host behind a VPN: no broadcast finds it,
    // the paired address alone does.
    let hosts = dir.join("remote/hosts.json");
    let mut trusted = Trusted::load(&hosts).unwrap();
    trusted.peers[0].address = Some(format!("localhost:{}", addr.port()));
    trusted.save(&hosts).unwrap();
    remote.extra_targets.clear();
    let list = remote.devices().unwrap();
    assert!(
        list.iter().any(|d| d.id == id && d.paired && d.online),
        "{list:?}"
    );
    remote.extra_targets = vec![addr];

    // A session from the other computer: the overlay comes in, the host
    // shows it, then it ends.
    assert!(remote.command("mute").is_err(), "no session yet");
    let settings = fernsicht_desktop::backend::StreamSettings {
        fps: 30,
        ..Default::default()
    };
    let s = remote.connect(&id, &settings).unwrap();
    assert!(s.active);
    assert_eq!(s.device_name.as_deref(), Some("zentrale"));
    wait_for("overlay stats", || remote.session().stats.is_some());
    // The session's controls reach the client.
    remote.command("mute").unwrap();
    remote.command("gaming").unwrap();
    assert!(remote.session().active, "commands do not end the session");
    let photo = dir.join("mein Foto.jpg");
    std::fs::write(&photo, [7; 3000]).unwrap();
    let none: [&str; 0] = [];
    assert_eq!(remote.send_files(&[photo]), none);
    wait_for("the file", || {
        (remote.session().file).is_some_and(|f| f.state == FileStep::Done && f.done == 3000)
    });
    let there = std::fs::read(dir.join("Downloads/mein Foto.jpg")).unwrap();
    assert_eq!(there, [7; 3000]);
    // The other way: dropped on the app of the computer that is watched.
    // The client takes none here (`--no-files`): it is asked, and says no.
    let note = dir.join("notiz.txt");
    std::fs::write(&note, "hallo").unwrap();
    std::fs::create_dir(dir.join("leer")).unwrap();
    std::fs::create_dir(dir.join("Ordner")).unwrap();
    std::fs::write(dir.join("Ordner/a.txt"), "a").unwrap();
    let refused =
        app.send_files(&["fehlt.txt", "notiz.txt", "leer", "Ordner"].map(|n| dir.join(n)));
    assert_eq!(refused, ["fehlt.txt", "leer"]);
    let stats = remote.session().stats.unwrap();
    assert!(stats.overlay.glass_to_glass_us.avg > 0, "{stats:?}");
    assert!(app.this_machine().host.unwrap().session.is_some());
    remote.disconnect();
    let s = remote.session();
    assert!(!s.active && s.error.is_none(), "{s:?}");

    // The host forgets this device: it is turned away, and the app says why.
    let device_name = sec.paired()[0].name.clone();
    app.unpair_from_host(&device_name).unwrap();
    remote.connect(&id, &Default::default()).unwrap();
    wait_for("the client to give up", || !remote.session().active);
    let err = remote.session().error.unwrap();
    assert_eq!(err.code, fernsicht_client::FailureCode::NotPaired, "{err}");

    // Forgotten here as well: listed as not paired.
    remote.forget(&id).unwrap();
    assert!(remote.forget(&id).is_err());
    assert!(
        remote
            .devices()
            .unwrap()
            .iter()
            .any(|d| d.id == id && !d.paired)
    );
    assert!(
        remote.connect(&id, &Default::default()).is_err(),
        "not paired"
    );

    stop.store(true, Ordering::Relaxed);
    host.join().unwrap().unwrap();
    // No host here any more.
    assert!(app.this_machine().host.is_none());
    assert!(app.open_pairing().is_err());
    let _ = std::fs::remove_dir_all(&dir);
}
