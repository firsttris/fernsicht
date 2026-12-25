//! Browsers the host remembers: a shared secret instead of a PIN each
//! time.
//!
//! The web viewer's page comes over plain HTTP in the LAN, so the secret
//! must never cross it. The host makes it and hands it over inside a
//! WebRTC session a PIN opened (DTLS). Later the browser proves that it
//! has it: an HMAC (RFC 2104, SHA-256) over the host's challenge, what it
//! asks for and its WebRTC offer. The offer holds the fingerprint of the
//! browser's DTLS certificate, so an answer to it is of no use to anyone
//! who only listened.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;

use crate::{hex32, keep_private, random, unix_now, write_private};

/// How long a challenge may be answered.
const CHALLENGE_FOR: Duration = Duration::from_secs(60);

/// Bytes of a browser's name kept: the browser chooses it.
const MAX_NAME: usize = 40;

/// A browser that may connect without a PIN.
#[derive(Clone, Serialize, Deserialize)]
pub struct Browser {
    /// Names it in requests and lists; not secret.
    pub id: String,
    pub name: String,
    #[serde(with = "hex32")]
    secret: [u8; 32],
    /// It may watch the host, not control it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub view_only: bool,
    /// Unix time it was remembered.
    pub paired_at: u64,
}

impl std::fmt::Debug for Browser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Browser({}, {})", self.id, self.name)
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    (s.len().is_multiple_of(2) && s.is_ascii()).then_some(())?;
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
        .collect()
}

/// A browser's name as it is kept: printable, and not longer than
/// [`MAX_NAME`].
fn tidy(name: &str) -> String {
    let mut kept = String::new();
    for c in name.trim().chars().filter(|c| !c.is_control()) {
        if kept.len() + c.len_utf8() > MAX_NAME {
            break;
        }
        kept.push(c);
    }
    if kept.is_empty() {
        "Browser".to_owned()
    } else {
        kept
    }
}

fn mac(key: &[u8]) -> Hmac<Sha256> {
    Hmac::new_from_slice(key).expect("HMAC takes keys of any length")
}

/// What a browser proves with its secret: this request, answering this
/// challenge.
fn request(key: &[u8], challenge: &str, take_over: bool, offer: &str) -> Hmac<Sha256> {
    let head = format!(
        "fernsicht browser v1\n{challenge}\n{}\n",
        u8::from(take_over)
    );
    mac(key)
        .chain_update(head.as_bytes())
        .chain_update(offer.as_bytes())
}

impl Browser {
    pub fn new(name: &str) -> Self {
        let (mut id, mut secret) = ([0u8; 8], [0u8; 32]);
        random(&mut id);
        random(&mut secret);
        Self {
            id: format!("web-{}", hex(&id)),
            name: tidy(name),
            secret,
            view_only: false,
            paired_at: unix_now(),
        }
    }

    /// The secret as the browser gets it (once, over an encrypted channel).
    pub fn secret_hex(&self) -> String {
        hex(&self.secret)
    }

    /// The proof the browser sends with a request.
    pub fn proof(&self, challenge: &str, take_over: bool, offer: &str) -> String {
        hex(&request(&self.secret, challenge, take_over, offer)
            .finalize()
            .into_bytes())
    }

    /// Whether `proof` was made with this browser's secret for this
    /// request (compared in constant time).
    pub fn proves(&self, proof: &str, challenge: &str, take_over: bool, offer: &str) -> bool {
        unhex(proof).is_some_and(|p| {
            request(&self.secret, challenge, take_over, offer)
                .verify_slice(&p)
                .is_ok()
        })
    }
}

/// The browsers remembered, as `path` has them.
pub fn load(path: &Path) -> Result<Vec<Browser>, String> {
    keep_private(path);
    match std::fs::read_to_string(path) {
        Ok(json) => serde_json::from_str(&json).map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

pub fn save(path: &Path, browsers: &[Browser]) -> Result<(), String> {
    let json = serde_json::to_string_pretty(browsers).expect("serializable");
    write_private(path, &json)
}

/// Challenges for browsers. Handing one out keeps nothing here, so asking
/// for many costs the host no memory; only those answered rightly are
/// kept, until they expire, so that none works twice.
pub struct Challenges {
    key: [u8; 32],
    start: Instant,
    used: Mutex<HashMap<String, u64>>,
}

impl Default for Challenges {
    fn default() -> Self {
        let mut key = [0u8; 32];
        random(&mut key);
        Self {
            key,
            start: Instant::now(),
            used: Mutex::default(),
        }
    }
}

impl Challenges {
    fn ms(&self, now: Instant) -> u64 {
        now.saturating_duration_since(self.start).as_millis() as u64
    }

    /// `<ms>.<nonce>.<HMAC of both>`.
    pub fn issue(&self, now: Instant) -> String {
        let mut nonce = [0u8; 8];
        random(&mut nonce);
        let head = format!("{}.{}", self.ms(now), hex(&nonce));
        let tag = mac(&self.key).chain_update(head.as_bytes()).finalize();
        format!("{head}.{}", hex(&tag.into_bytes()))
    }

    /// Whether `challenge` is one of ours and still good.
    pub fn is_open(&self, challenge: &str, now: Instant) -> bool {
        let Some((head, tag)) = challenge.rsplit_once('.') else {
            return false;
        };
        let ours = unhex(tag).is_some_and(|t| {
            let m = mac(&self.key).chain_update(head.as_bytes());
            m.verify_slice(&t).is_ok()
        });
        ours && issued_ms(challenge).is_some_and(|t| self.is_fresh(t, now))
            && !self.lock().contains_key(challenge)
    }

    /// Uses `challenge` up; false if someone did before.
    pub fn use_up(&self, challenge: &str, now: Instant) -> bool {
        let Some(at) = issued_ms(challenge) else {
            return false;
        };
        let mut used = self.lock();
        used.retain(|_, t| self.is_fresh(*t, now));
        used.insert(challenge.to_owned(), at).is_none()
    }

    fn is_fresh(&self, issued_ms: u64, now: Instant) -> bool {
        self.ms(now).saturating_sub(issued_ms) <= CHALLENGE_FOR.as_millis() as u64
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, u64>> {
        self.used.lock().unwrap_or_else(|e| e.into_inner())
    }
}

fn issued_ms(challenge: &str) -> Option<u64> {
    challenge.split('.').next()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_proof_is_good_for_its_request_only() {
        let b = Browser::new("Firefox · Linux");
        let p = b.proof("c1", false, "v=0 offer");
        assert!(b.proves(&p, "c1", false, "v=0 offer"));
        assert!(!b.proves(&p, "c2", false, "v=0 offer"));
        assert!(!b.proves(&p, "c1", true, "v=0 offer"));
        assert!(!b.proves(&p, "c1", false, "v=0 other"));
        assert!(!Browser::new("x").proves(&p, "c1", false, "v=0 offer"));
        for bad in ["", "00", &p[2..], "é", "zz"] {
            assert!(!b.proves(bad, "c1", false, "v=0 offer"), "{bad}");
        }
    }

    /// The viewer makes the same proof (web/viewer/src/lib/browser.test.ts
    /// has the same values).
    #[test]
    fn the_proof_is_what_the_viewer_computes() {
        let b = Browser {
            id: "web-1".into(),
            name: "x".into(),
            secret: [7; 32],
            view_only: false,
            paired_at: 0,
        };
        assert_eq!(b.proof("12.ab.cd", true, "v=0 offer"), PROOF);
    }
    const PROOF: &str = "95c4191222fe73d6efd00bd6267f274e17bf7cd757518998ea52a5e8268e9065";

    #[test]
    fn a_challenge_works_once_and_for_a_minute() {
        let c = Challenges::default();
        let now = Instant::now();
        let one = c.issue(now);
        assert!(c.is_open(&one, now) && c.is_open(&one, now + CHALLENGE_FOR / 2));
        assert!(!c.is_open(&one, now + CHALLENGE_FOR * 2));
        assert_ne!(one, c.issue(now));
        assert!(c.use_up(&one, now) && !c.use_up(&one, now));
        assert!(!c.is_open(&one, now), "used");
        // Not ours: another host's, or changed.
        assert!(!c.is_open(&Challenges::default().issue(now), now));
        let later = format!("9{}", c.issue(now));
        for bad in ["", "1", "1.2.3", "a.b", &later] {
            assert!(!c.is_open(bad, now), "{bad}");
        }
        // Expired ones are not kept.
        c.use_up(&c.issue(now + CHALLENGE_FOR * 3), now + CHALLENGE_FOR * 3);
        assert_eq!(c.lock().len(), 1);
    }

    #[test]
    fn names_are_tidied() {
        assert_eq!(tidy(" Firefox\n · Linux "), "Firefox · Linux");
        assert_eq!(tidy("\u{7}"), "Browser");
        assert!(tidy(&"ä".repeat(100)).len() <= MAX_NAME);
    }

    #[test]
    fn the_list_survives_in_a_private_file() {
        let dir = std::env::temp_dir().join(format!("fernsicht-browsers-{}", std::process::id()));
        let path = dir.join("browsers.json");
        assert!(load(&path).unwrap().is_empty());
        let b = Browser::new("Firefox");
        save(&path, std::slice::from_ref(&b)).unwrap();
        let back = load(&path).unwrap();
        assert_eq!((&back[0].id, back[0].secret), (&b.id, b.secret));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        assert!(!format!("{b:?}").contains(&b.secret_hex()));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
