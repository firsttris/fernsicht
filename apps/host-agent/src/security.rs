//! The host's keys, the paired clients, pairing with a PIN and the
//! handshakes that start secure sessions.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use fernsicht_proto::RejectReason;
use fernsicht_secure::browser::{self, Browser, Challenges};
use fernsicht_secure::pairing::HostPairing;
use fernsicht_secure::{Identity, Peer, PublicKey, Trusted};

/// Where the handshake times live: next to the paired list.
fn handshakes_path(trusted: &Path) -> PathBuf {
    trusted.with_file_name("handshakes.json")
}

/// Where the remembered browsers live: next to the paired list.
fn browsers_path(trusted: &Path) -> PathBuf {
    trusted.with_file_name("browsers.json")
}

/// How long pairing mode stays open, and how many wrong PINs it takes.
pub const PAIRING_OPEN_FOR: Duration = Duration::from_secs(300);
pub const PAIRING_ATTEMPTS: u8 = 3;

/// Attempts a pairing window allows from all addresses together; then it
/// closes. One address alone cannot close it for the others.
pub const PAIRING_ATTEMPTS_TOTAL: u8 = 10;

struct PairingWindow {
    pin: String,
    until: Instant,
    /// Attempts left from all addresses together.
    attempts_left: u8,
    /// Attempts used per address ([`PAIRING_ATTEMPTS`] each).
    used: HashMap<std::net::IpAddr, u8>,
    /// Which opening this is: a device pairing that began in one window
    /// must finish in it (see [`HostSecurity::pairing_generation`]).
    generation: u64,
}

/// Counts pairing windows across the host's life.
static PAIRING_GENERATION: AtomicU64 = AtomicU64::new(0);

/// Who this host is and whom it lets in. Without it (library default, for
/// tests) sessions are not encrypted and anyone may connect.
pub struct HostSecurity {
    pub(crate) identity: Identity,
    pub(crate) name: String,
    trusted: Mutex<Trusted>,
    /// Browsers that connect without a PIN.
    browsers: Mutex<Vec<Browser>>,
    pub(crate) challenges: Challenges,
    /// Where the paired list is saved (none: kept in memory, tests).
    trusted_path: Option<PathBuf>,
    pairing: Mutex<Option<PairingWindow>>,
    /// The newest handshake time (the client's clock, ms) per device: an
    /// older or equal one is a replay. Kept next to the paired list, so a
    /// restart does not forget it.
    handshakes: Mutex<HashMap<PublicKey, u64>>,
    /// Counts changes of who may do what (unpaired, other rights): the running session
    /// checks its client when it changes.
    revocations: AtomicU64,
    /// Someone asked to end the running session (control socket).
    end_requested: AtomicBool,
}

impl std::fmt::Debug for HostSecurity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "HostSecurity({}, {:?})", self.name, self.identity.public)
    }
}

impl HostSecurity {
    pub fn new(
        identity: Identity,
        name: &str,
        trusted: Trusted,
        trusted_path: Option<PathBuf>,
    ) -> Self {
        let handshakes = trusted_path
            .as_deref()
            .map(handshakes_path)
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|t| serde_json::from_str::<Vec<(PublicKey, u64)>>(&t).ok())
            .map(|v| v.into_iter().collect())
            .unwrap_or_default();
        let browsers = trusted_path
            .as_deref()
            .map(browsers_path)
            .map_or(Ok(Vec::new()), |p| browser::load(&p))
            .unwrap_or_else(|e| {
                log::error!("loading the remembered browsers: {e}");
                Vec::new()
            });
        Self {
            identity,
            name: name.to_owned(),
            trusted: Mutex::new(trusted),
            browsers: Mutex::new(browsers),
            challenges: Challenges::default(),
            trusted_path,
            pairing: Mutex::new(None),
            handshakes: Mutex::new(handshakes),
            revocations: AtomicU64::new(0),
            end_requested: AtomicBool::new(false),
        }
    }

    /// Ends the running session (whoever it is), from the control socket.
    pub fn end_session(&self) {
        self.end_requested.store(true, Ordering::Release);
    }

    pub(crate) fn take_end_request(&self) -> bool {
        self.end_requested.swap(false, Ordering::AcqRel)
    }

    pub(crate) fn revocations(&self) -> u64 {
        self.revocations.load(Ordering::Acquire)
    }

    /// Whether a handshake of `key` sent at `sent_ms` (its clock) is newer
    /// than the last one accepted: older or equal ones are replays.
    pub(crate) fn handshake_is_new(&self, key: &PublicKey, sent_ms: u64) -> bool {
        let times = self.handshakes.lock().unwrap_or_else(|e| e.into_inner());
        times.get(key).is_none_or(|&t| sent_ms > t)
    }

    /// Notes an accepted handshake, also on disk.
    pub(crate) fn note_handshake(&self, key: PublicKey, sent_ms: u64) {
        let mut times = self.handshakes.lock().unwrap_or_else(|e| e.into_inner());
        times.insert(key, sent_ms);
        self.save_handshakes(&times);
    }

    fn save_handshakes(&self, times: &HashMap<PublicKey, u64>) {
        let Some(path) = self.trusted_path.as_deref().map(handshakes_path) else {
            return;
        };
        let list: Vec<(&PublicKey, &u64)> = times.iter().collect();
        let tmp = path.with_extension("json.tmp");
        let saved = serde_json::to_string(&list)
            .map_err(std::io::Error::other)
            .and_then(|t| std::fs::write(&tmp, t))
            .and_then(|()| std::fs::rename(&tmp, &path));
        if let Err(e) = saved {
            log::warn!("saving handshake times: {e}");
        }
    }

    /// Key and paired clients from `dir` (`host.json`, `clients.json`),
    /// created on first use.
    pub fn load(dir: &Path, name: &str) -> anyhow::Result<Self> {
        let identity =
            Identity::load_or_create(&dir.join("host.json")).map_err(anyhow::Error::msg)?;
        let path = dir.join("clients.json");
        let trusted = Trusted::load(&path).map_err(anyhow::Error::msg)?;
        Ok(Self::new(identity, name, trusted, Some(path)))
    }

    pub fn public_key(&self) -> PublicKey {
        self.identity.public
    }

    /// Lets one client pair with `pin` within [`PAIRING_OPEN_FOR`].
    pub fn open_pairing(&self, pin: &str) {
        *self.pairing.lock().unwrap_or_else(|e| e.into_inner()) = Some(PairingWindow {
            pin: pin.to_owned(),
            until: Instant::now() + PAIRING_OPEN_FOR,
            attempts_left: PAIRING_ATTEMPTS_TOTAL,
            used: HashMap::new(),
            generation: PAIRING_GENERATION.fetch_add(1, Ordering::Relaxed) + 1,
        });
    }

    /// The pairing window open now (not closed, not expired), if any. A
    /// device pairing finishes only in the window it began in: once a
    /// browser used the PIN (it travels in clear over HTTP) or the window
    /// closed, a pairing someone began with that PIN is refused. Used-up
    /// attempts don't count here: SPAKE2 tells a wrong PIN only at the
    /// end, so the last allowed attempt must still be able to finish.
    pub(crate) fn pairing_generation(&self) -> Option<u64> {
        self.pairing
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .filter(|p| p.until > Instant::now())
            .map(|p| p.generation)
    }

    pub fn paired(&self) -> Vec<Peer> {
        self.trusted
            .lock()
            .map(|t| t.peers.clone())
            .unwrap_or_default()
    }

    pub(crate) fn is_paired(&self, key: &PublicKey) -> Option<Peer> {
        self.trusted.lock().ok()?.get(key).cloned()
    }

    pub(crate) fn add(&self, peer: Peer) {
        // Paired anew: its clock may have been set back meanwhile.
        {
            let mut times = self.handshakes.lock().unwrap_or_else(|e| e.into_inner());
            if times.remove(&peer.key).is_some() {
                self.save_handshakes(&times);
            }
        }
        let mut t = self.trusted.lock().unwrap_or_else(|e| e.into_inner());
        t.add(peer);
        self.save_trusted(&t);
    }

    /// The PIN and the window's generation if pairing is open; uses up an
    /// attempt.
    pub(crate) fn pairing_attempt(
        &self,
        from: std::net::IpAddr,
    ) -> Result<(String, u64), RejectReason> {
        let mut w = self.pairing.lock().unwrap_or_else(|e| e.into_inner());
        match w.as_mut() {
            // This address used its attempts: turned away, the window stays
            // open for the others.
            Some(p)
                if p.until > Instant::now()
                    && p.used.get(&from).is_some_and(|&n| n >= PAIRING_ATTEMPTS) =>
            {
                Err(RejectReason::TooManyAttempts)
            }
            Some(p) if p.until > Instant::now() && p.attempts_left > 0 => {
                p.attempts_left -= 1;
                *p.used.entry(from).or_default() += 1;
                Ok((p.pin.clone(), p.generation))
            }
            Some(p) if p.attempts_left == 0 => {
                *w = None;
                Err(RejectReason::TooManyAttempts)
            }
            _ => {
                *w = None;
                Err(RejectReason::PairingClosed)
            }
        }
    }

    pub fn close_pairing(&self) {
        *self.pairing.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// How long pairing stays open, if it is.
    pub fn pairing_remaining(&self) -> Option<Duration> {
        let w = self.pairing.lock().unwrap_or_else(|e| e.into_inner());
        w.as_ref()
            .filter(|p| p.attempts_left > 0)
            .and_then(|p| p.until.checked_duration_since(Instant::now()))
    }

    /// The browsers that connect without a PIN.
    pub fn browsers(&self) -> Vec<Browser> {
        self.lock_browsers().clone()
    }

    pub(crate) fn browser(&self, id: &str) -> Option<Browser> {
        self.lock_browsers().iter().find(|b| b.id == id).cloned()
    }

    /// Lets a browser connect without a PIN from now on.
    pub(crate) fn remember_browser(&self, name: &str) -> Browser {
        let b = Browser::new(name);
        let mut list = self.lock_browsers();
        list.push(b.clone());
        self.save_browsers(&list);
        b
    }

    fn lock_browsers(&self) -> std::sync::MutexGuard<'_, Vec<Browser>> {
        self.browsers.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn save_browsers(&self, list: &[Browser]) {
        if let Some(path) = self.trusted_path.as_deref().map(browsers_path)
            && let Err(e) = browser::save(&path, list)
        {
            log::error!("saving the remembered browsers: {e}");
        }
    }

    /// Whether a paired device or a remembered browser (by name or key) may
    /// only watch. A session it has now ends, for the next to start with
    /// the new rights.
    pub fn set_view_only(&self, device: &str, on: bool) -> Result<(), &'static str> {
        let mut t = self.trusted.lock().unwrap_or_else(|e| e.into_inner());
        let mut browsers = self.lock_browsers();
        let key = find_device(&everyone(&t, &browsers), device)?.to_owned();
        if let Some(b) = browsers.iter_mut().find(|b| b.id == key) {
            b.view_only = on;
            self.save_browsers(&browsers);
        } else {
            t.peers
                .iter_mut()
                .filter(|p| p.key.fingerprint() == key)
                .for_each(|p| p.view_only = on);
            self.save_trusted(&t);
        }
        self.revocations.fetch_add(1, Ordering::AcqRel);
        Ok(())
    }

    fn save_trusted(&self, t: &Trusted) {
        if let Some(path) = &self.trusted_path
            && let Err(e) = t.save(path)
        {
            log::error!("saving the paired clients: {e}");
        }
    }

    /// Forgets a paired device or a remembered browser, by name or key.
    pub fn unpair(&self, device: &str) -> Result<(), &'static str> {
        let mut t = self.trusted.lock().unwrap_or_else(|e| e.into_inner());
        let mut browsers = self.lock_browsers();
        let key = find_device(&everyone(&t, &browsers), device)?.to_owned();
        if browsers.iter().any(|b| b.id == key) {
            browsers.retain(|b| b.id != key);
            self.save_browsers(&browsers);
        } else {
            t.peers.retain(|p| p.key.fingerprint() != key);
            self.save_trusted(&t);
        }
        // A session of that device ends with it.
        self.revocations.fetch_add(1, Ordering::AcqRel);
        Ok(())
    }
}

/// Name and key of every device that may connect, paired ones first.
fn everyone<'a>(t: &'a Trusted, browsers: &'a [Browser]) -> Vec<(&'a str, String)> {
    t.peers
        .iter()
        .map(|p| (p.name.as_str(), p.key.fingerprint()))
        .chain(browsers.iter().map(|b| (b.name.as_str(), b.id.clone())))
        .collect()
}

/// The key of `device` among `all` (name, key): the key itself, or a name
/// only one has, as names are chosen by the devices themselves.
fn find_device<'a>(all: &'a [(&str, String)], device: &str) -> Result<&'a str, &'static str> {
    if let Some((_, key)) = all.iter().find(|(_, key)| key == device) {
        return Ok(key);
    }
    let mut named = all.iter().filter(|(name, _)| *name == device);
    match (named.next(), named.next()) {
        (Some((_, key)), None) => Ok(key),
        (Some(_), Some(_)) => Err("several devices have that name; use the key"),
        (None, _) => Err("no such paired device"),
    }
}

/// A pairing in progress with one client (retransmissions get the same
/// answers).
pub(crate) struct PairingExchange {
    /// The pairing window it began in.
    pub(crate) generation: u64,
    pub(crate) from: SocketAddr,
    pub(crate) msg1: Vec<u8>,
    pub(crate) msg2: Vec<u8>,
    pub(crate) state: Option<HostPairing>,
    /// Message 3 and our answer, once paired.
    pub(crate) done: Option<(Vec<u8>, Vec<u8>)>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(path: Option<PathBuf>) -> HostSecurity {
        HostSecurity::new(Identity::generate(), "zentrale", Trusted::default(), path)
    }

    #[test]
    fn devices_are_found_by_key_or_a_name_only_one_has() {
        let all = [
            ("pc", "a".to_owned()),
            ("pc", "b".into()),
            ("tv", "c".into()),
        ];
        assert_eq!(find_device(&all, "tv"), Ok("c"));
        assert_eq!(find_device(&all, "b"), Ok("b"));
        assert!(find_device(&all, "pc").unwrap_err().contains("several"));
        assert!(find_device(&all, "x").unwrap_err().contains("no such"));
    }

    #[test]
    fn browsers_are_remembered_across_a_restart_until_unpaired() {
        let dir = std::env::temp_dir().join(format!("fernsicht-sec-{}", std::process::id()));
        let path = dir.join("clients.json");
        let sec = host(Some(path.clone()));
        let (a, b) = (
            sec.remember_browser("Firefox"),
            sec.remember_browser("Firefox"),
        );
        assert!(sec.unpair("Firefox").is_err(), "two of that name");
        sec.unpair(&a.id).unwrap();
        assert_eq!(sec.revocations(), 1);
        sec.set_view_only("Firefox", true).unwrap();
        assert_eq!(sec.revocations(), 2, "its session ends");
        let again = host(Some(path));
        assert!(again.browser(&b.id).unwrap().view_only);
        assert!(again.browser(&a.id).is_none() && again.browser(&b.id).is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
