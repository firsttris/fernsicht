//! What the app's commands do, without Tauri (so it is testable): devices
//! from LAN discovery and the paired list, pairing, sessions as child
//! processes of the native client, and the host on this machine.
//!
//! State lives where the command-line client keeps it (`~/.config/fernsicht`),
//! so pairings made in a terminal show up in the app and the other way
//! round.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Context;
use fernsicht_client::discover::{FoundHost, broadcast_targets, discover, paired_targets};
use fernsicht_client::files::{FileProgress, send_command};
use fernsicht_client::{
    AppLine, AppStats, DEFAULT_PORT, Failure, FailureCode, Identity, Trusted, pair,
};
use serde::{Deserialize, Serialize};

use crate::own_host;

/// A device as the UI's `Device` type has it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[derive(ts_rs::TS)]
pub struct Device {
    /// The host key's fingerprint.
    pub id: String,
    pub name: String,
    pub online: bool,
    pub os: String,
    pub gpu: String,
    pub paired: bool,
    /// Pairing is open there.
    pub pairing: bool,
    /// Someone is connected.
    pub busy: bool,
    /// It is off or asleep, and its network card is known: Wake-on-LAN may
    /// bring it back.
    pub wakeable: bool,
    pub address: Option<String>,
    /// Found through Tailscale only: it, or this computer, is not at home.
    pub remote: bool,
}

/// How a session should look, from the settings page.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[derive(ts_rs::TS)]
pub struct StreamSettings {
    /// Stream size; 0 = the host's screen.
    pub width: u16,
    pub height: u16,
    /// Frames per second; 0 = as many as this device's monitor shows.
    pub fps: u16,
    /// Mbit/s; 0 = the host's choice for the size.
    pub bitrate_mbit: u32,
    /// Start in gaming mode (a click captures the pointer).
    pub gaming: bool,
    /// Video codec; automatic picks HEVC where both sides can.
    pub codec: CodecSetting,
    /// After a loss, keep the picture going (intra refresh, NVIDIA hosts)
    /// instead of waiting for a keyframe.
    pub smooth: bool,
    /// Start with this computer's microphone on (programs on the host hear
    /// it).
    pub microphone: bool,
    /// End another device's session with the host.
    pub take_over: bool,
    /// What the video window speaks; the system's language if left out.
    pub language: Option<LanguageSetting>,
}

/// A language of the interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
#[derive(ts_rs::TS)]
pub enum LanguageSetting {
    De,
    En,
}

/// The settings page's video codec choice.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
#[derive(ts_rs::TS)]
pub enum CodecSetting {
    #[default]
    Auto,
    H264,
    Hevc,
    Av1,
}

impl StreamSettings {
    /// The client's arguments for these settings.
    pub fn args(&self) -> Vec<String> {
        let mut a = Vec::new();
        if self.width > 0 && self.height > 0 {
            a.extend([
                "--width".into(),
                self.width.to_string(),
                "--height".into(),
                self.height.to_string(),
            ]);
        }
        if self.fps > 0 {
            a.extend(["--fps".into(), self.fps.to_string()]);
        }
        if self.bitrate_mbit > 0 {
            a.extend([
                "--bitrate".into(),
                (self.bitrate_mbit.saturating_mul(1000)).to_string(),
            ]);
        }
        match self.codec {
            CodecSetting::Auto => {}
            CodecSetting::H264 => a.extend(["--codec".into(), "h264".into()]),
            CodecSetting::Hevc => a.extend(["--codec".into(), "hevc".into()]),
            CodecSetting::Av1 => a.extend(["--codec".into(), "av1".into()]),
        }
        if self.gaming {
            a.push("--gaming".into());
        }
        if self.smooth {
            a.push("--smooth".into());
        }
        if self.microphone {
            a.push("--microphone".into());
        }
        if self.take_over {
            a.push("--take-over".into());
        }
        if let Some(language) = self.language {
            let language = match language {
                LanguageSetting::De => "de",
                LanguageSetting::En => "en",
            };
            a.extend(["--language".into(), language.into()]);
        }
        a
    }
}

/// The client's command for a key combination from the "send keys" menu
/// (Linux key codes, at most 6).
pub fn keys_command(codes: &[u16]) -> anyhow::Result<String> {
    anyhow::ensure!(
        (1..=6).contains(&codes.len()),
        "1 to 6 keys, not {}",
        codes.len()
    );
    let list: Vec<String> = codes.iter().map(u16::to_string).collect();
    Ok(format!("keys {}", list.join(",")))
}

/// The session as the UI polls it.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[derive(ts_rs::TS)]
#[ts(optional_fields = nullable)]
pub struct SessionState {
    /// The client still runs.
    pub active: bool,
    pub device_id: Option<String>,
    pub device_name: Option<String>,
    /// The client's latest overlay and the host's monitors.
    pub stats: Option<AppStats>,
    /// The host went away; the client tries to get it back.
    pub away: bool,
    /// The last file sent to the host or by it, and how it goes.
    pub file: Option<FileProgress>,
    /// Why it ended, if it failed.
    pub error: Option<Failure>,
}

/// This computer: its name and, if a host runs here, the host's status
/// (the control socket's answer).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[derive(ts_rs::TS)]
pub struct ThisMachine {
    pub name: String,
    pub host: Option<own_host::Status>,
    /// The host service: installed, running, which version, and whether
    /// this app can install it. `None` where there is no host for the
    /// system (Windows).
    pub service: Option<own_host::HostService>,
}

/// A running client process.
struct Running {
    device_id: String,
    device_name: String,
    child: Child,
    /// Closing it ends the client (it runs with `--app`).
    stdin: Option<ChildStdin>,
    stats: Arc<Mutex<Option<AppStats>>>,
    away: Arc<AtomicBool>,
    file: Arc<Mutex<Option<FileProgress>>>,
    /// Why it failed, as the client said on its last line.
    failure: Arc<Mutex<Option<Failure>>>,
    log: Arc<Mutex<VecDeque<String>>>,
}

/// stderr lines kept for error messages.
const LOG_LINES: usize = 40;

impl Running {
    /// Asks the client to stop, then makes sure it does.
    fn stop(&mut self) {
        drop(self.stdin.take());
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            if !matches!(self.child.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    /// Why the client failed: as it said, else the line of its log that
    /// says it best.
    fn error(&self) -> Failure {
        if let Some(f) = self
            .failure
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            return f;
        }
        let log = self.log.lock().unwrap_or_else(|e| e.into_inner());
        let line = log
            .iter()
            .rev()
            .find_map(|l| l.strip_prefix("Error: "))
            .or_else(|| {
                log.iter()
                    .rev()
                    .find(|l| l.contains("ERROR"))
                    .map(String::as_str)
            })
            .or_else(|| log.back().map(String::as_str))
            .unwrap_or("the client ended unexpectedly");
        Failure::new(FailureCode::Other, line)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop();
    }
}

pub struct Backend {
    /// Key and paired hosts.
    pub dir: PathBuf,
    /// The `fernsicht-client` program.
    pub client: PathBuf,
    /// Extra arguments for it (tests: `--headless`).
    pub client_args: Vec<String>,
    /// The local host's control socket; `None`: the usual places.
    pub control: Option<PathBuf>,
    /// Asked besides the broadcast addresses (tests: localhost).
    pub extra_targets: Vec<SocketAddr>,
    /// How long discovery waits for answers.
    pub discovery_wait: Duration,
    /// This device's name for hosts it pairs with.
    pub name: String,
    session: Mutex<Option<Running>>,
    /// Where discovery last found each host (by key fingerprint): tried
    /// first when connecting, but not stored. Anyone can answer in a
    /// host's name; the client keeps an address once a session with it
    /// went through.
    found: Mutex<std::collections::HashMap<String, SocketAddr>>,
}

/// The machine's hostname.
pub fn hostname() -> String {
    fernsicht_core::sysinfo::hostname().unwrap_or_else(|| "fernsicht".into())
}

/// The client program: `$FERNSICHT_CLIENT`, else next to this program,
/// else from `PATH`.
pub fn find_client() -> PathBuf {
    if let Some(p) = std::env::var_os("FERNSICHT_CLIENT") {
        return p.into();
    }
    let name = format!("fernsicht-client{}", std::env::consts::EXE_SUFFIX);
    std::env::current_exe()
        .map(|e| e.with_file_name(&name))
        .ok()
        .filter(|p| p.exists())
        .unwrap_or_else(|| name.into())
}

/// A command for a program that works in the background or opens a window of
/// its own: on Windows a console program started by one without a console
/// would get a console window.
fn quiet_command(program: &Path) -> Command {
    #[cfg_attr(not(windows), expect(unused_mut))]
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    }
    command
}

impl Backend {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            client: find_client(),
            client_args: Vec::new(),
            control: None,
            extra_targets: Vec::new(),
            discovery_wait: Duration::from_millis(800),
            name: hostname(),
            session: Mutex::new(None),
            found: Mutex::default(),
        }
    }

    fn hosts_path(&self) -> PathBuf {
        self.dir.join("hosts.json")
    }

    fn trusted(&self) -> anyhow::Result<Trusted> {
        Trusted::load(&self.hosts_path()).map_err(anyhow::Error::msg)
    }

    fn save(&self, t: &Trusted) -> anyhow::Result<()> {
        t.save(&self.hosts_path()).map_err(anyhow::Error::msg)
    }

    /// Paired hosts and hosts in the LAN: paired ones first, then by name.
    /// Paired hosts that moved are shown (and tried) at their new address.
    pub fn devices(&self) -> anyhow::Result<Vec<Device>> {
        let trusted = self.trusted()?;
        let mut targets = broadcast_targets(DEFAULT_PORT);
        targets.extend(self.extra_targets.iter().copied());
        targets.extend(paired_targets(&trusted));
        let mut found = discover(&targets, self.discovery_wait).context("looking for hosts")?;
        self.found
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .extend(found.iter().map(|f| (f.key.fingerprint(), f.addr)));
        // The host on this computer answers too; it is "Dieser Rechner",
        // not a device to connect to.
        let own = self.own_host_key();
        found.retain(|f| own.as_deref() != Some(f.key.fingerprint().as_str()));
        let mut devices = merge(&trusted, &found);
        devices.retain(|d| own.as_deref() != Some(d.id.as_str()));
        Ok(devices)
    }

    /// The fingerprint of the host running on this computer, if one runs.
    fn own_host_key(&self) -> Option<String> {
        self.host_status().map(own_host::key)
    }

    /// Pairs with the host at `address` (or of that name in the LAN) with
    /// the PIN it shows.
    pub fn pair(&self, address: &str, pin: &str) -> anyhow::Result<Device> {
        let identity =
            Identity::load_or_create(&self.dir.join("client.json")).map_err(anyhow::Error::msg)?;
        let addr = fernsicht_client::with_default_port(address.trim());
        let peer = pair(&addr, pin, &identity, &self.name)?;
        let mut trusted = self.trusted()?;
        trusted.add(peer.clone());
        self.save(&trusted)?;
        Ok(Device {
            id: peer.key.fingerprint(),
            name: peer.name,
            online: true,
            os: String::new(),
            gpu: String::new(),
            paired: true,
            pairing: false,
            busy: false,
            wakeable: false,
            address: peer.address,
            remote: false,
        })
    }

    /// Asks a paired host's network card to switch the computer on. The
    /// device list tells whether it did.
    pub fn wake(&self, id: &str) -> anyhow::Result<()> {
        let trusted = self.trusted()?;
        let mac = trusted
            .peers
            .iter()
            .find(|p| p.key.fingerprint() == id)
            .and_then(|p| p.mac.as_deref())
            .with_context(|| format!("no known network card for {id}"))?;
        fernsicht_client::wake::wake(mac)
    }

    /// Forgets a paired host.
    pub fn forget(&self, id: &str) -> anyhow::Result<()> {
        let mut trusted = self.trusted()?;
        let key = trusted
            .peers
            .iter()
            .find(|p| p.key.fingerprint() == id)
            .map(|p| p.key)
            .with_context(|| format!("no paired device {id}"))?;
        trusted.remove(&key);
        self.save(&trusted)
    }

    /// Starts a session with a paired host: the client's window opens.
    /// A running session ends first.
    pub fn connect(&self, id: &str, settings: &StreamSettings) -> anyhow::Result<SessionState> {
        let trusted = self.trusted()?;
        let peer = trusted
            .peers
            .iter()
            .find(|p| p.key.fingerprint() == id)
            .with_context(|| format!("not paired with {id}"))?;
        // Where discovery just found it (a new address from DHCP), else
        // where it was last, else its name.
        let found = self
            .found
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
            .map(SocketAddr::to_string);
        let target = found
            .or_else(|| peer.address.clone())
            .unwrap_or_else(|| peer.name.clone());
        // Stopped outside the lock: it may take seconds, and the UI asks
        // for the session state meanwhile.
        let old = self
            .session
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(mut old) = old {
            old.stop();
        }
        let mut child = quiet_command(&self.client)
            .arg(&target)
            // The device the user chose, for sure: names are the devices'
            // own choice, addresses may be shared.
            .arg("--key")
            .arg(id)
            .arg("--app")
            .arg("--state-dir")
            .arg(&self.dir)
            .args(settings.args())
            .args(&self.client_args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("starting {}", self.client.display()))?;
        let stats = Arc::new(Mutex::new(None));
        let failure = Arc::new(Mutex::new(None));
        let log = Arc::new(Mutex::new(VecDeque::new()));
        let stdout = child.stdout.take().expect("piped");
        let away = Arc::new(AtomicBool::new(false));
        let file = Arc::new(Mutex::new(None));
        let (into, failed, gone) = (stats.clone(), failure.clone(), away.clone());
        let sent = file.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                match serde_json::from_str::<AppLine>(&line) {
                    Ok(AppLine::Stats(s)) => {
                        *into.lock().unwrap_or_else(|e| e.into_inner()) = Some(s);
                    }
                    Ok(AppLine::Failed { failure }) => {
                        *failed.lock().unwrap_or_else(|e| e.into_inner()) = Some(failure);
                    }
                    Ok(AppLine::File { file }) => {
                        *sent.lock().unwrap_or_else(|e| e.into_inner()) = Some(file);
                    }
                    Ok(AppLine::Away { away }) => gone.store(away, Ordering::Relaxed),
                    Err(_) => {}
                }
            }
        });
        let stderr = child.stderr.take().expect("piped");
        let into = log.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                let mut log = into.lock().unwrap_or_else(|e| e.into_inner());
                if log.len() == LOG_LINES {
                    log.pop_front();
                }
                log.push_back(line);
            }
        });
        let replaced = self
            .session
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .replace(Running {
                device_id: id.to_owned(),
                device_name: peer.name.clone(),
                stdin: child.stdin.take(),
                child,
                stats,
                away,
                file,
                failure,
                log,
            });
        // A connect that raced this one: its session goes.
        if let Some(mut other) = replaced {
            other.stop();
        }
        Ok(self.session())
    }

    /// The running (or last) session.
    pub fn session(&self) -> SessionState {
        let mut session = self.session.lock().unwrap_or_else(|e| e.into_inner());
        let Some(r) = session.as_mut() else {
            return SessionState::default();
        };
        let exited = r.child.try_wait().ok().flatten();
        SessionState {
            active: exited.is_none(),
            device_id: Some(r.device_id.clone()),
            device_name: Some(r.device_name.clone()),
            stats: r.stats.lock().unwrap_or_else(|e| e.into_inner()).clone(),
            away: exited.is_none() && r.away.load(Ordering::Relaxed),
            file: r.file.lock().unwrap_or_else(|e| e.into_inner()).clone(),
            error: exited.filter(|s| !s.success()).map(|_| r.error()),
        }
    }

    /// Tells the running client something (a line on its stdin): "mute",
    /// "unmute", "gaming", "desktop", "keys 29,56,111".
    pub fn command(&self, line: &str) -> anyhow::Result<()> {
        let mut session = self.session.lock().unwrap_or_else(|e| e.into_inner());
        let stdin = session
            .as_mut()
            .and_then(|r| r.stdin.as_mut())
            .context("no session")?;
        writeln!(stdin, "{line}")?;
        stdin.flush()?;
        Ok(())
    }

    /// Sends files and folders, one after the other: to the host of the running session,
    /// else to the device connected with this computer's host. The names of
    /// those that do not go; one that cannot holds up no other.
    pub fn send_files(&self, paths: &[PathBuf]) -> Vec<String> {
        let to_host = self.session().active;
        let refused = |p: &&PathBuf| {
            self.send_file(p, to_host)
                .inspect_err(|e| log::warn!("{} not sent: {e:#}", p.display()))
                .is_err()
        };
        let name = |p: &PathBuf| p.file_name().unwrap_or(p.as_os_str()).to_owned();
        paths
            .iter()
            .filter(refused)
            .map(|p| name(p).to_string_lossy().into_owned())
            .collect()
    }

    fn send_file(&self, path: &Path, to_host: bool) -> anyhow::Result<()> {
        if to_host {
            anyhow::ensure!(path.is_file() || path.is_dir(), "not a file");
            let path = path.to_str().context("a file name that is not UTF-8")?;
            return self.command(&send_command(path));
        }
        own_host::send(&self.control_path(), path)
    }

    /// Ends the session (the client's window closes).
    pub fn disconnect(&self) {
        let running = self
            .session
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        drop(running);
    }

    fn control_path(&self) -> PathBuf {
        self.control.clone().unwrap_or_else(own_host::control_path)
    }

    /// This computer, and its host if one runs.
    pub fn this_machine(&self) -> ThisMachine {
        ThisMachine {
            name: self.name.clone(),
            host: self.host_status(),
            service: own_host::service(),
        }
    }

    /// The status of this computer's host, if one runs.
    fn host_status(&self) -> Option<own_host::Status> {
        own_host::status(&self.control_path())
    }

    /// Opens pairing on this computer's host: the PIN for the new device.
    pub fn open_pairing(&self) -> anyhow::Result<own_host::PairingOpened> {
        own_host::open_pairing(&self.control_path())
    }

    /// Switches the GPU boost of this computer's host (see the host's
    /// `power` module).
    pub fn set_gpu_boost(&self, on: bool) -> anyhow::Result<()> {
        own_host::set_gpu_boost(&self.control_path(), on)
    }

    /// Whether a device paired with this computer's host may only watch.
    pub fn set_view_only(&self, device: &str, on: bool) -> anyhow::Result<()> {
        own_host::set_view_only(&self.control_path(), device, on)
    }

    /// Removes a device paired with this computer's host.
    pub fn unpair_from_host(&self, device: &str) -> anyhow::Result<()> {
        own_host::unpair(&self.control_path(), device)
    }
}

/// The device list from the paired hosts and the answers.
pub fn merge(trusted: &Trusted, found: &[FoundHost]) -> Vec<Device> {
    let mut devices: Vec<Device> = trusted
        .peers
        .iter()
        .map(|p| {
            let f = found.iter().find(|f| f.key == p.key);
            Device {
                id: p.key.fingerprint(),
                name: p.name.clone(),
                online: f.is_some(),
                os: f.map(|f| f.os.clone()).unwrap_or_default(),
                gpu: f.map(|f| f.gpu.clone()).unwrap_or_default(),
                paired: true,
                pairing: f.is_some_and(|f| f.pairing),
                busy: f.is_some_and(|f| f.busy),
                wakeable: f.is_none() && p.mac.is_some(),
                address: f.map(|f| f.addr.to_string()).or_else(|| p.address.clone()),
                remote: f
                    .is_some_and(|f| fernsicht_client::is_tailnet_address(&f.addr.to_string())),
            }
        })
        .collect();
    for f in found {
        if trusted.get(&f.key).is_none() {
            devices.push(Device {
                id: f.key.fingerprint(),
                name: f.name.clone(),
                online: true,
                os: f.os.clone(),
                gpu: f.gpu.clone(),
                paired: false,
                pairing: f.pairing,
                busy: f.busy,
                wakeable: false,
                address: Some(f.addr.to_string()),
                remote: false,
            });
        }
    }
    devices.sort_by(|a, b| {
        (!a.paired, !a.online, &a.name, &a.id).cmp(&(!b.paired, !b.online, &b.name, &b.id))
    });
    devices
}

/// The default state directory (as the command-line client's).
pub fn default_dir() -> PathBuf {
    fernsicht_client::default_state_dir()
}

#[cfg(test)]
mod tests {
    use super::*;
    use fernsicht_secure::{Peer, PublicKey};

    fn found(name: &str, key: u8, addr: &str) -> FoundHost {
        FoundHost {
            addr: addr.parse().unwrap(),
            name: name.into(),
            key: PublicKey([key; 32]),
            pairing: key == 3,
            busy: key == 1,
            os: "Bazzite".into(),
            gpu: "Radeon · H.264".into(),
        }
    }

    fn peer(name: &str, key: u8, addr: &str) -> Peer {
        Peer {
            name: name.into(),
            key: PublicKey([key; 32]),
            address: Some(addr.into()),
            mac: None,
            tailnet: None,
            view_only: false,
            paired_at: 0,
        }
    }

    #[test]
    fn the_list_merges_paired_and_found() {
        let mut t = Trusted::default();
        t.add(peer("zentrale", 1, "192.168.178.87:47800"));
        t.add(Peer {
            mac: Some("b4:2e:99:0a:0b:0c".into()),
            tailnet: None,
            ..peer("buero", 2, "192.168.178.50:47800")
        });
        let list = merge(
            &t,
            &[
                found("zentrale", 1, "192.168.178.87:47800"),
                found("neu", 3, "192.168.178.66:47800"),
            ],
        );
        let names: Vec<&str> = list.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, ["zentrale", "buero", "neu"], "paired, online first");
        assert!(list[0].online && list[0].paired && list[0].busy);
        assert_eq!(list[0].gpu, "Radeon · H.264");
        assert!(!list[1].online && list[1].paired && list[1].wakeable);
        assert!(!list[0].wakeable && !list[2].wakeable);
        assert_eq!(list[1].address.as_deref(), Some("192.168.178.50:47800"));
        assert!(list[2].online && !list[2].paired && list[2].pairing);
        assert_eq!(list[2].id, PublicKey([3; 32]).fingerprint());
    }

    #[test]
    fn key_combinations_become_a_client_command() {
        assert_eq!(keys_command(&[29, 56, 111]).unwrap(), "keys 29,56,111");
        assert!(keys_command(&[]).is_err());
        assert!(keys_command(&[1; 7]).is_err());
    }

    #[test]
    fn settings_become_client_arguments() {
        assert!(StreamSettings::default().args().is_empty());
        let s = StreamSettings {
            width: 1920,
            height: 1080,
            fps: 120,
            bitrate_mbit: 50,
            gaming: true,
            codec: CodecSetting::Hevc,
            smooth: true,
            microphone: true,
            take_over: true,
            language: Some(LanguageSetting::En),
        };
        assert_eq!(
            s.args(),
            [
                "--width",
                "1920",
                "--height",
                "1080",
                "--fps",
                "120",
                "--bitrate",
                "50000",
                "--codec",
                "hevc",
                "--gaming",
                "--smooth",
                "--microphone",
                "--take-over",
                "--language",
                "en"
            ]
        );
        // Half a size is no size.
        let odd = StreamSettings {
            width: 1920,
            ..StreamSettings::default()
        };
        assert!(odd.args().is_empty());
        let parsed: StreamSettings = serde_json::from_str(r#"{"fps":30,"bitrateMbit":8}"#).unwrap();
        assert_eq!(parsed.args(), ["--fps", "30", "--bitrate", "8000"]);
        // Older UIs send no codec: automatic, no argument.
        let h264: StreamSettings = serde_json::from_str(r#"{"codec":"h264"}"#).unwrap();
        assert_eq!(h264.args(), ["--codec", "h264"]);
        let av1: StreamSettings = serde_json::from_str(r#"{"codec":"av1"}"#).unwrap();
        assert_eq!(av1.args(), ["--codec", "av1"]);
        assert!(serde_json::from_str::<StreamSettings>(r#"{"codec":"vp9"}"#).is_err());
    }

    #[test]
    fn the_client_is_found() {
        // SAFETY: tests in this binary do not read this variable concurrently.
        unsafe { std::env::set_var("FERNSICHT_CLIENT", "/opt/x/fernsicht-client") };
        assert_eq!(find_client(), PathBuf::from("/opt/x/fernsicht-client"));
        unsafe { std::env::remove_var("FERNSICHT_CLIENT") };
        let c = find_client();
        let name = format!("fernsicht-client{}", std::env::consts::EXE_SUFFIX);
        assert!(c.ends_with(name), "{c:?}");
        assert!(!hostname().is_empty());
    }
}
