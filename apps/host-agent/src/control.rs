//! The host's local control socket: pairing, status, unpairing while the
//! host runs (as a service there is no terminal to type `--pair` into).
//!
//! One JSON request per connection, one JSON answer:
//!
//! ```text
//! {"cmd":"status"}               → name, key, paired devices, session, pairing
//! {"cmd":"pair"}                 → {"ok":true,"pin":"123456","expires_in_s":300}
//! {"cmd":"stop_pairing"}         → {"ok":true}
//! {"cmd":"unpair","device":"x"}  → {"ok":true} (name or key fingerprint;
//!                                  ends that device's session)
//! {"cmd":"access","device":"x","view_only":true} → {"ok":true} (that device
//!                                  may only watch; ends its session)
//! {"cmd":"disconnect"}           → {"ok":true} (ends the running session)
//! {"cmd":"set","gpu_boost":true} → {"ok":true} (kept in the state directory)
//! {"cmd":"send","path":"/home/x/a.pdf"} → {"ok":true} (that file goes to the
//!                                  connected device; the caller opened it
//!                                  and hands it over: SCM_RIGHTS, unix(7))
//! ```
//!
//! Who may ask: root, the user the host runs as, and the user at the
//! desktop (the kernel tells the caller's uid, SO_PEERCRED). The person in
//! front of the screen may pair devices; other local users may not.

use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::files::Outgoing;
use crate::handover;
use crate::tailscale::Reach;
use crate::{HostSecurity, HostSettings};

/// A request on the control socket.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Request {
    Status,
    Pair,
    StopPairing,
    Disconnect,
    /// By name or key fingerprint.
    Unpair {
        device: Option<String>,
    },
    /// Whether a device, by name or key fingerprint, may only watch.
    Access {
        device: String,
        view_only: bool,
    },
    Set {
        gpu_boost: Option<bool>,
    },
    /// Send a file to the connected device; the open file comes with it.
    Send {
        path: PathBuf,
        /// What it is called there: with its folders, for one of a folder.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
}

/// The answer to `status`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Status {
    pub name: String,
    /// The host key's fingerprint.
    pub key: String,
    pub paired: Vec<PairedDevice>,
    pub session: Option<SessionStatus>,
    /// Seconds pairing stays open, if it is.
    pub pairing: Option<u64>,
    /// The GPU is clocked up during sessions.
    pub gpu_boost: bool,
    /// This computer in the user's Tailscale network, if it is in one.
    #[serde(default)]
    pub tailnet: Option<Tailnet>,
    /// Where browsers open the web viewer, if the host serves it.
    #[serde(default)]
    pub viewer: Option<Viewer>,
}

/// A computer in a Tailscale network.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Tailnet {
    /// Its full name there, `zentrale.tail1234.ts.net`.
    pub name: String,
    /// Its address there, `100.101.102.103`.
    pub address: String,
    /// The web viewer has a certificate for the name: HTTPS without a
    /// warning.
    pub https: bool,
}

/// The web viewer's addresses.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Viewer {
    /// In the host's own network.
    pub lan: Option<String>,
    /// From any device in the Tailscale network.
    pub tailnet: Option<String>,
}

/// A device paired with the host, or a browser it remembers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PairedDevice {
    pub name: String,
    /// Its key's fingerprint; `web-…` for a browser.
    pub key: String,
    /// It may watch, not control.
    #[serde(default)]
    pub view_only: bool,
    /// Unix time it paired.
    pub paired_at: u64,
}

/// The answer to `pair`: the PIN the host shows now.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PairingOpened {
    pub pin: String,
    pub expires_in_s: u64,
}

/// The session as the control socket reports it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SessionStatus {
    pub client: String,
    pub address: String,
    pub width: u16,
    pub height: u16,
    pub fps: u16,
    pub encrypted: bool,
    /// Unix time it started.
    pub since: u64,
}

/// Shared between the host's loop (writes) and the socket (reads).
pub type StatusCell = Arc<Mutex<Option<SessionStatus>>>;

/// What the control socket reports and reaches, besides the paired devices.
#[derive(Clone, Default)]
pub struct Running {
    pub session: StatusCell,
    pub settings: Arc<HostSettings>,
    pub reach: Arc<Reach>,
    pub files: Arc<Outgoing>,
}

/// Where the control socket goes by default: `/run/fernsicht` as root,
/// the user's runtime directory otherwise.
pub fn default_path() -> PathBuf {
    // SAFETY: geteuid has no preconditions.
    if unsafe { libc::geteuid() } == 0 {
        return "/run/fernsicht/control.sock".into();
    }
    // Not /tmp without it: another user could create the directory there
    // first. The runtime directory is the user's own.
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        // SAFETY: getuid has no preconditions.
        .unwrap_or_else(|| PathBuf::from(format!("/run/user/{}", unsafe { libc::getuid() })));
    runtime.join("fernsicht/control.sock")
}

/// The control socket of the host running on this machine: the system
/// service's if it runs, else the one a host started by this user uses.
pub fn running_host_path() -> PathBuf {
    let service = PathBuf::from("/run/fernsicht/control.sock");
    if service.exists() {
        service
    } else {
        default_path()
    }
}

/// Answers one request from a caller with `uid`.
pub fn handle(
    request: &str,
    uid: u32,
    allowed: &[u32],
    sec: &HostSecurity,
    run: &Running,
    file: Option<File>,
) -> Value {
    if !allowed.contains(&uid) {
        return failed("not allowed: only root and the desktop's user");
    }
    let Ok(req) = serde_json::from_str::<Value>(request) else {
        return failed("not JSON");
    };
    let Ok(req) = serde_json::from_value::<Request>(req) else {
        return failed("unknown command");
    };
    match req {
        Request::Status => ok(Status {
            name: sec.name().to_owned(),
            key: sec.public_key().fingerprint(),
            paired: sec
                .paired()
                .iter()
                .map(|p| PairedDevice {
                    name: p.name.clone(),
                    key: p.key.fingerprint(),
                    view_only: p.view_only,
                    paired_at: p.paired_at,
                })
                .chain(sec.browsers().into_iter().map(|b| PairedDevice {
                    name: b.name,
                    key: b.id,
                    view_only: b.view_only,
                    paired_at: b.paired_at,
                }))
                .collect(),
            session: run.session.lock().ok().and_then(|s| s.clone()),
            pairing: sec.pairing_remaining().map(|d| d.as_secs()),
            gpu_boost: run.settings.gpu_boost(),
            tailnet: run.reach.tailnet(),
            viewer: run.reach.viewer(),
        }),
        Request::Pair => {
            let pin = fernsicht_secure::pairing::new_pin();
            sec.open_pairing(&pin);
            ok(PairingOpened {
                pin,
                expires_in_s: crate::PAIRING_OPEN_FOR.as_secs(),
            })
        }
        Request::Set {
            gpu_boost: Some(on),
        } => match run.settings.set_gpu_boost(on) {
            Ok(()) => done(),
            Err(e) => failed(&format!("saving the setting: {e}")),
        },
        Request::Set { gpu_boost: None } => failed("which setting?"),
        Request::StopPairing => {
            sec.close_pairing();
            done()
        }
        Request::Disconnect => {
            sec.end_session();
            done()
        }
        Request::Unpair { device: Some(d) } => match sec.unpair(&d) {
            Ok(()) => done(),
            Err(e) => failed(&format!("{d}: {e}")),
        },
        Request::Access { device, view_only } => match sec.set_view_only(&device, view_only) {
            Ok(()) => done(),
            Err(e) => failed(&format!("{device}: {e}")),
        },
        Request::Send { path, name } => match run.files.send(path, name, file) {
            Ok(()) => done(),
            Err(e) => failed(e),
        },
        Request::Unpair { device: None } => failed("which device?"),
    }
}

/// `{"ok": true}` with the answer's fields.
fn ok(answer: impl Serialize) -> Value {
    let mut v = serde_json::to_value(answer).expect("plain data");
    v["ok"] = Value::Bool(true);
    v
}

fn done() -> Value {
    json!({"ok": true})
}

fn failed(error: &str) -> Value {
    json!({"ok": false, "error": error})
}

/// The caller's uid (SO_PEERCRED).
fn peer_uid(stream: &UnixStream) -> Option<u32> {
    use std::os::fd::AsRawFd;
    let mut cred = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: valid socket and out-pointers of the right size.
    let r = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut cred as *mut libc::ucred).cast(),
            &mut len,
        )
    };
    (r == 0).then_some(cred.uid)
}

/// Who may use the socket: root, us, and the desktop's user.
pub fn allowed_uids() -> Vec<u32> {
    // SAFETY: geteuid has no preconditions.
    let mut uids = vec![0, unsafe { libc::geteuid() }];
    if let Some(u) = fernsicht_core::desktop::desktop_user() {
        uids.push(u.uid);
    }
    uids
}

/// Serves the socket at `path` until `stop`. Replaces a stale socket.
pub fn serve(
    path: &Path,
    sec: Arc<HostSecurity>,
    run: Running,
    stop: Arc<AtomicBool>,
) -> std::io::Result<std::thread::JoinHandle<()>> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let _ = std::fs::remove_file(path);
    let listener = UnixListener::bind(path)?;
    // Anyone may connect; the uid check decides (a root service's socket
    // must be reachable for the desktop's user).
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o666))?;
    listener.set_nonblocking(true)?;
    let path = path.to_owned();
    std::thread::Builder::new()
        .name("control".into())
        .spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let allowed = allowed_uids();
                        answer(stream, &allowed, &sec, &run, REQUEST_TIME);
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                    Err(e) => {
                        log::warn!("control socket: {e}");
                        std::thread::sleep(Duration::from_millis(200));
                    }
                }
            }
            let _ = std::fs::remove_file(&path);
        })
}

/// How long a caller has for its request, in total: one connection at a
/// time is served, so a slow one must not hold up the others.
const REQUEST_TIME: Duration = Duration::from_secs(2);
/// Longest request line.
const MAX_REQUEST: usize = 4096;

fn answer(
    stream: UnixStream,
    allowed: &[u32],
    sec: &HostSecurity,
    run: &Running,
    within: Duration,
) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_write_timeout(Some(within));
    let Some(uid) = peer_uid(&stream) else { return };
    let mut w = &stream;
    // Who it is comes first: a caller who may not ask is answered without
    // reading anything.
    if !allowed.contains(&uid) {
        let _ = writeln!(w, "{}", handle("", uid, allowed, sec, run, None));
        return;
    }
    let Some((line, file)) = read_line_within(&stream, within) else {
        return;
    };
    let reply = handle(line.trim(), uid, allowed, sec, run, file);
    let _ = writeln!(w, "{reply}");
}

/// One line of at most [`MAX_REQUEST`] bytes, within `within` in total
/// (not per read: a caller dripping a byte at a time is cut off too), and
/// the open file that came with it, if one did.
fn read_line_within(stream: &UnixStream, within: Duration) -> Option<(String, Option<File>)> {
    let deadline = std::time::Instant::now() + within;
    let mut buf = Vec::new();
    let mut byte = [0u8; 256];
    let mut file = None;
    while !buf.contains(&b'\n') {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() || buf.len() > MAX_REQUEST || stream.set_read_timeout(Some(left)).is_err()
        {
            return None;
        }
        match handover::receive(stream, &mut byte) {
            Ok((0, _)) => break,
            Ok((n, f)) => {
                buf.extend_from_slice(&byte[..n]);
                file = f.or(file);
            }
            Err(_) => return None,
        }
    }
    let end = buf.iter().position(|&b| b == b'\n').unwrap_or(buf.len());
    Some((String::from_utf8(buf[..end].to_vec()).ok()?, file))
}

/// Asks the host at `path` and reads its answer as `T`.
pub fn ask<T: DeserializeOwned>(path: &Path, req: &Request) -> anyhow::Result<T> {
    use anyhow::Context;
    serde_json::from_value(request(path, req)?).context("odd answer from the host")
}

/// Sends one request to a host's control socket and returns the answer.
pub fn request(path: &Path, req: &impl Serialize) -> anyhow::Result<Value> {
    request_with(path, req, None)
}

/// The same, and hands over an open file.
pub fn request_with(
    path: &Path,
    req: &impl Serialize,
    file: Option<&File>,
) -> anyhow::Result<Value> {
    use anyhow::Context;
    let stream = UnixStream::connect(path)
        .with_context(|| format!("no host at {} (is the host running?)", path.display()))?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut w = &stream;
    let line = format!("{}\n", serde_json::to_string(req)?);
    let sent = match file {
        Some(f) => handover::send(&stream, line.as_bytes(), f)?,
        None => 0,
    };
    w.write_all(&line.as_bytes()[sent..])?;
    let mut line = String::new();
    BufReader::new(&stream).read_line(&mut line)?;
    let v: Value = serde_json::from_str(line.trim()).context("odd answer from the host")?;
    if v.get("ok") != Some(&Value::Bool(true)) {
        anyhow::bail!(
            "{}",
            v.get("error").and_then(Value::as_str).unwrap_or("failed")
        );
    }
    Ok(v)
}

/// How long to wait before a file is handed over again that had to wait.
const AGAIN_AFTER: Duration = Duration::from_millis(100);

/// Hands the file at `path`, or each in the folder there, to the host at
/// `socket` for the connected device: opened here, by a user who may read
/// it. Returns how many; waits while too many are before them.
pub fn send_path(socket: &Path, path: &Path) -> anyhow::Result<usize> {
    use anyhow::Context;
    let path = std::path::absolute(path)?;
    let mut count = 0;
    for found in fernsicht_files::tree::files_at(&path) {
        let found = found.map_err(|(f, e)| anyhow::anyhow!("{}: {e}", f.path.display()))?;
        // Looked at before: opening a pipe waits for its other end.
        anyhow::ensure!(
            found.path.is_file(),
            "{} is not a file",
            found.path.display()
        );
        let open = File::open(&found.path).with_context(|| found.path.display().to_string())?;
        let request = Request::Send {
            path: found.path,
            name: Some(found.name),
        };
        while let Err(e) = request_with(socket, &request, Some(&open)) {
            if e.to_string() != crate::files::LATER {
                return Err(e);
            }
            std::thread::sleep(AGAIN_AFTER);
        }
        count += 1;
    }
    anyhow::ensure!(count > 0, "{} has no files in it", path.display());
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fernsicht_secure::{Identity, Peer, Trusted};

    fn sec() -> HostSecurity {
        let mut t = Trusted::default();
        t.add(Peer {
            name: "bazzite".into(),
            key: Identity::generate().public,
            address: None,
            mac: None,
            tailnet: None,
            view_only: false,
            paired_at: 5,
        });
        HostSecurity::new(Identity::generate(), "zentrale", t, None)
    }

    #[test]
    fn a_caller_who_may_not_ask_is_turned_away_without_reading() {
        let (ours, theirs) = UnixStream::pair().unwrap();
        // Our own uid is not in the list; nothing is ever sent.
        let started = std::time::Instant::now();
        answer(
            ours,
            &[],
            &sec(),
            &Running::default(),
            Duration::from_secs(5),
        );
        assert!(started.elapsed() < Duration::from_secs(1));
        let mut reply = String::new();
        BufReader::new(&theirs).read_line(&mut reply).unwrap();
        assert!(reply.contains("not allowed"), "{reply}");
    }

    #[test]
    fn a_dripping_caller_is_cut_off_in_time() {
        let (ours, theirs) = UnixStream::pair().unwrap();
        // SAFETY: geteuid has no preconditions.
        let me = unsafe { libc::geteuid() };
        let dripper = std::thread::spawn(move || {
            let mut w = &theirs;
            for b in br#"{"cmd":"status"}"# {
                if w.write_all(&[*b]).is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        let started = std::time::Instant::now();
        answer(
            ours,
            &[me],
            &sec(),
            &Running::default(),
            Duration::from_millis(200),
        );
        assert!(started.elapsed() < Duration::from_millis(600));
        dripper.join().unwrap();
    }

    #[test]
    fn disconnect_asks_the_host_to_end_the_session() {
        let s = sec();
        let r = handle(
            r#"{"cmd":"disconnect"}"#,
            1000,
            &[1000],
            &s,
            &Running::default(),
            None,
        );
        assert_eq!(r["ok"], true);
        assert!(s.take_end_request());
        assert!(!s.take_end_request(), "once");
    }

    #[test]
    fn status_pair_and_unpair() {
        let s = sec();
        let run = Running::default();
        let st = handle(r#"{"cmd":"status"}"#, 1000, &[1000], &s, &run, None);
        assert_eq!(st["ok"], true);
        assert_eq!(st["name"], "zentrale");
        assert_eq!(st["paired"][0]["name"], "bazzite");
        assert_eq!(st["session"], Value::Null);
        assert_eq!(st["pairing"], Value::Null);

        let p = handle(r#"{"cmd":"pair"}"#, 1000, &[1000], &s, &run, None);
        assert_eq!(p["pin"].as_str().unwrap().len(), 6);
        assert!(
            handle(r#"{"cmd":"status"}"#, 1000, &[1000], &s, &run, None)["pairing"]
                .as_u64()
                .unwrap()
                > 290
        );
        handle(r#"{"cmd":"stop_pairing"}"#, 1000, &[1000], &s, &run, None);
        assert_eq!(
            handle(r#"{"cmd":"status"}"#, 1000, &[1000], &s, &run, None)["pairing"],
            Value::Null
        );

        *run.session.lock().unwrap() = Some(SessionStatus {
            client: "bazzite".into(),
            address: "192.168.178.20:5000".into(),
            width: 2560,
            height: 1440,
            fps: 60,
            encrypted: true,
            since: 7,
        });
        let st = handle(r#"{"cmd":"status"}"#, 0, &[0], &s, &run, None);
        assert_eq!(st["session"]["width"], 2560);

        let u = handle(
            r#"{"cmd":"unpair","device":"bazzite"}"#,
            1000,
            &[1000],
            &s,
            &run,
            None,
        );
        assert_eq!(u["ok"], true);
        assert!(s.paired().is_empty());
        let again = handle(
            r#"{"cmd":"unpair","device":"bazzite"}"#,
            1000,
            &[1000],
            &s,
            &run,
            None,
        );
        assert_eq!(again["ok"], false);
    }

    #[test]
    fn the_gpu_boost_setting_is_kept() {
        let s = sec();
        let dir = std::env::temp_dir().join(format!("fernsicht-settings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("settings.json");
        let set = Arc::new(HostSettings::load(file.clone()));
        let run = Running {
            settings: set.clone(),
            ..Running::default()
        };
        assert!(set.gpu_boost(), "on unless switched off");
        let st = handle(r#"{"cmd":"status"}"#, 1000, &[1000], &s, &run, None);
        assert_eq!(st["gpu_boost"], true);
        let r = handle(
            r#"{"cmd":"set","gpu_boost":false}"#,
            1000,
            &[1000],
            &s,
            &run,
            None,
        );
        assert_eq!(r["ok"], true);
        assert!(!set.gpu_boost());
        assert!(
            !HostSettings::load(file.clone()).gpu_boost(),
            "kept on disk"
        );
        let bad = handle(r#"{"cmd":"set"}"#, 1000, &[1000], &s, &run, None);
        assert_eq!(bad["ok"], false);
        // A stranger may not change it.
        let r = handle(
            r#"{"cmd":"set","gpu_boost":true}"#,
            1001,
            &[1000],
            &s,
            &run,
            None,
        );
        assert_eq!(r["ok"], false);
        assert!(!set.gpu_boost());
        // A broken file: the default.
        std::fs::write(&file, "{nonsense").unwrap();
        assert!(HostSettings::load(file).gpu_boost());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn strangers_and_nonsense_are_turned_away() {
        let s = sec();
        let run = Running::default();
        let r = handle(r#"{"cmd":"pair"}"#, 1001, &[0, 1000], &s, &run, None);
        assert_eq!(r["ok"], false);
        assert!(s.pairing_remaining().is_none(), "no pairing for strangers");
        assert_eq!(handle("hello", 1000, &[1000], &s, &run, None)["ok"], false);
        assert_eq!(
            handle(r#"{"cmd":"rm -rf"}"#, 1000, &[1000], &s, &run, None)["ok"],
            false
        );
        assert_eq!(
            handle(r#"{"cmd":"unpair"}"#, 1000, &[1000], &s, &run, None)["ok"],
            false
        );
    }

    #[test]
    fn a_file_needs_a_session_and_its_whole_path() {
        let file = || std::env::current_exe().and_then(File::open).ok();
        let ask = |request| handle(request, 1000, &[1000], &sec(), &Running::default(), file());
        let r = ask(r#"{"cmd":"send","path":"/tmp/a.txt"}"#);
        assert_eq!(r["error"], crate::files::NOBODY);
        let r = ask(r#"{"cmd":"send","path":"a.txt"}"#);
        assert_eq!(r["error"], crate::files::NOT_WHOLE);
    }

    #[test]
    fn a_file_is_handed_over_open() {
        use std::io::{Read, Seek};
        let (here, there) = UnixStream::pair().unwrap();
        let path = std::env::temp_dir().join(format!("fernsicht-fd-{}", std::process::id()));
        std::fs::write(&path, b"what it says").unwrap();
        let f = File::open(&path).unwrap();
        // Gone from the file system: only the open file is left.
        std::fs::remove_file(&path).unwrap();
        assert_eq!(handover::send(&here, b"{}\n", &f).unwrap(), 3);
        let (line, got) = read_line_within(&there, Duration::from_secs(1)).unwrap();
        assert_eq!(line, "{}");
        let (mut got, mut text) = (got.unwrap(), String::new());
        got.rewind().unwrap();
        got.read_to_string(&mut text).unwrap();
        assert_eq!(text, "what it says");
        // One without a file.
        (&here).write_all(b"x\n").unwrap();
        let (line, got) = read_line_within(&there, Duration::from_secs(1)).unwrap();
        assert_eq!((line.as_str(), got.is_none()), ("x", true));
    }

    #[test]
    fn the_socket_serves_requests() {
        let dir = std::env::temp_dir().join(format!("fernsicht-control-{}", std::process::id()));
        let path = dir.join("control.sock");
        let s = Arc::new(sec());
        let stop = Arc::new(AtomicBool::new(false));
        let t = serve(&path, s.clone(), Running::default(), stop.clone()).unwrap();
        let st: Status = ask(&path, &Request::Status).unwrap();
        assert_eq!(st.name, "zentrale");
        assert_eq!(st.paired[0].name, "bazzite");
        let opened: PairingOpened = ask(&path, &Request::Pair).unwrap();
        assert_eq!(opened.pin.len(), 6);
        let e = request(&path, &json!({"cmd": "nope"}))
            .unwrap_err()
            .to_string();
        assert!(e.contains("unknown command"), "{e}");
        stop.store(true, Ordering::Relaxed);
        t.join().unwrap();
        assert!(!path.exists(), "socket removed on exit");
        let e = request(&path, &Request::Status).unwrap_err().to_string();
        assert!(e.contains("is the host running"), "{e}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
