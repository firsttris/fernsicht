//! HTTPS for the web viewer, on the same port as HTTP: a TLS connection
//! starts with a handshake record (type 22, RFC 8446 section 5.1), which no
//! HTTP request does.
//!
//! The certificate is the user's own (`--web-cert`), or one the host signs
//! itself and keeps. Browsers warn once about the latter; the page is a
//! secure context all the same. Asked for by its Tailscale name, the host
//! shows the certificate Tailscale got for it ([`crate::tailscale`]).

use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use anyhow::Context;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use rustls::{ServerConfig, ServerConnection, StreamOwned};

use crate::http::Timed;

/// The first byte of a TLS connection.
const HANDSHAKE: u8 = 22;
/// The host's own certificate and its key, in the state directory.
const OWN: &str = "web-cert.pem";

/// Where the web viewer's certificate comes from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Certificate {
    /// A new one with every start (tests).
    #[default]
    Fresh,
    /// The host's own, made once and kept in this directory.
    Kept(PathBuf),
    /// The user's: chain and key as PEM, read anew when the file changes.
    Files { cert: PathBuf, key: PathBuf },
}

/// A certificate for one more name the host is reached by.
#[derive(Debug, Default)]
pub struct Named(Mutex<Option<(String, Arc<CertifiedKey>)>>);

impl Named {
    fn known(&self) -> std::sync::MutexGuard<'_, Option<(String, Arc<CertifiedKey>)>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn get(&self, name: &str) -> Option<Arc<CertifiedKey>> {
        let known = self.known();
        let (n, key) = known.as_ref()?;
        n.eq_ignore_ascii_case(name).then(|| key.clone())
    }

    pub fn has(&self, name: &str) -> bool {
        self.get(name).is_some()
    }

    /// From now on `pem` (chain and key) is shown to who asks for `name`.
    pub fn set(&self, name: &str, pem: &[u8]) -> anyhow::Result<()> {
        let key = certified(pem, pem)?;
        *self.known() = Some((name.to_owned(), Arc::new(key)));
        Ok(())
    }
}

/// The certificate by the name the browser asks for (SNI).
#[derive(Debug)]
struct ByName {
    own: Arc<CertifiedKey>,
    named: Arc<Named>,
}

impl ResolvesServerCert for ByName {
    fn resolve(&self, hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        let named = hello.server_name().and_then(|n| self.named.get(n));
        Some(named.unwrap_or_else(|| self.own.clone()))
    }
}

struct Loaded {
    config: Arc<ServerConfig>,
    changed: Option<SystemTime>,
}

pub struct Tls {
    source: Certificate,
    loaded: Mutex<Loaded>,
    named: Arc<Named>,
    /// SHA-256 of the certificate, as browsers show it.
    pub fingerprint: String,
}

/// A certificate for this machine's names, with its key, as PEM.
pub(crate) fn self_signed(name: &str) -> anyhow::Result<String> {
    let names = [
        name.to_owned(),
        format!("{name}.local"),
        "localhost".to_owned(),
    ];
    // A name that fits no certificate does no harm: browsers warn anyway.
    let names: Vec<String> = names.into_iter().filter(|n| n.is_ascii()).collect();
    let made = rcgen::generate_simple_self_signed(names)?;
    Ok(format!(
        "{}{}",
        made.cert.pem(),
        made.signing_key.serialize_pem()
    ))
}

/// A certificate chain and its key from PEM.
fn certified(cert: &[u8], key: &[u8]) -> anyhow::Result<CertifiedKey> {
    let chain = CertificateDer::pem_slice_iter(cert)
        .collect::<Result<Vec<_>, _>>()
        .context("certificate")?;
    anyhow::ensure!(!chain.is_empty(), "no certificate in the file");
    let key = PrivateKeyDer::from_pem_slice(key).context("private key")?;
    let provider = rustls::crypto::aws_lc_rs::default_provider();
    CertifiedKey::from_der(chain, key, &provider).context("certificate and key")
}

/// The server's configuration from PEM, and the certificate's fingerprint.
fn configure(
    cert: &[u8],
    key: &[u8],
    named: &Arc<Named>,
) -> anyhow::Result<(Arc<ServerConfig>, String)> {
    let own = Arc::new(certified(cert, key)?);
    let first = own.end_entity_cert()?;
    let digest = rustls::crypto::aws_lc_rs::cipher_suite::TLS13_AES_128_GCM_SHA256
        .tls13()
        .map(|s| s.common.hash_provider.hash(first))
        .context("no SHA-256")?;
    let hex: Vec<String> = digest.as_ref().iter().map(|b| format!("{b:02X}")).collect();
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let mut config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_cert_resolver(Arc::new(ByName {
            own,
            named: named.clone(),
        }));
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok((Arc::new(config), hex.join(":")))
}

fn read(path: &Path) -> anyhow::Result<Vec<u8>> {
    std::fs::read(path).with_context(|| path.display().to_string())
}

fn from_files(
    cert: &Path,
    key: &Path,
    named: &Arc<Named>,
) -> anyhow::Result<(Arc<ServerConfig>, String)> {
    configure(&read(cert)?, &read(key)?, named)
}

fn changed(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

impl Tls {
    /// `name`: this machine's, for a certificate of its own.
    pub fn new(source: Certificate, name: &str) -> anyhow::Result<Self> {
        let named = Arc::<Named>::default();
        let mut seen = None;
        let (config, fingerprint) = match &source {
            Certificate::Fresh => {
                let pem = self_signed(name)?;
                configure(pem.as_bytes(), pem.as_bytes(), &named)?
            }
            Certificate::Kept(dir) => {
                let path = dir.join(OWN);
                from_files(&path, &path, &named).or_else(|e| {
                    if path.exists() {
                        log::warn!("web viewer: a new certificate, the old one is broken: {e:#}");
                    }
                    let pem = self_signed(name)?;
                    fernsicht_secure::write_private(&path, &pem).map_err(anyhow::Error::msg)?;
                    configure(pem.as_bytes(), pem.as_bytes(), &named)
                })?
            }
            Certificate::Files { cert, key } => {
                seen = changed(cert);
                from_files(cert, key, &named)?
            }
        };
        Ok(Self {
            source,
            loaded: Mutex::new(Loaded {
                config,
                changed: seen,
            }),
            named,
            fingerprint,
        })
    }

    /// Where the certificate for one more name goes; `None` with the
    /// user's own, which is shown for every name.
    pub fn named(&self) -> Option<Arc<Named>> {
        (!matches!(self.source, Certificate::Files { .. })).then(|| self.named.clone())
    }

    /// The configuration for a new connection. The user's certificate is
    /// read again once renewed (Let's Encrypt's last 90 days); while the new
    /// one does not load, the old one stays.
    fn config(&self) -> Arc<ServerConfig> {
        let mut loaded = self.loaded.lock().unwrap_or_else(|e| e.into_inner());
        if let Certificate::Files { cert, key } = &self.source {
            let now = changed(cert);
            if now.is_some() && now != loaded.changed {
                match from_files(cert, key, &self.named) {
                    Ok((config, _)) => {
                        log::info!("web viewer: certificate renewed");
                        *loaded = Loaded {
                            config,
                            changed: now,
                        };
                    }
                    // Its key may not be written yet: tried again with
                    // the next connection.
                    Err(e) => log::warn!("web viewer: the new certificate: {e:#}"),
                }
            }
        }
        loaded.config.clone()
    }

    /// The connection, as TLS if its first byte says so.
    pub fn accept(&self, stream: Timed) -> io::Result<Conn> {
        if stream.first_byte()? != HANDSHAKE {
            return Ok(Conn::Plain(stream));
        }
        let tls = ServerConnection::new(self.config()).map_err(io::Error::other)?;
        Ok(Conn::Tls(Box::new(StreamOwned::new(tls, stream))))
    }
}

/// A browser's connection.
pub enum Conn {
    Plain(Timed),
    Tls(Box<StreamOwned<ServerConnection, Timed>>),
}

impl Conn {
    /// Says that the answer is complete (TLS: `close_notify`).
    pub fn finish(&mut self) {
        if let Conn::Tls(s) = self {
            s.conn.send_close_notify();
            let _ = s.flush();
        }
    }
}

impl Read for Conn {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Conn::Plain(s) => s.read(buf),
            Conn::Tls(s) => s.read(buf),
        }
    }
}

impl Write for Conn {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Conn::Plain(s) => s.write(buf),
            Conn::Tls(s) => s.write(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Conn::Plain(s) => s.flush(),
            Conn::Tls(s) => s.flush(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("fernsicht-tls-{name}-{}", std::process::id()))
    }

    #[test]
    fn the_hosts_own_certificate_stays_the_same() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp("own");
        let open = || Tls::new(Certificate::Kept(dir.clone()), "zentrale").unwrap();
        let first = open().fingerprint;
        assert_eq!(first.len(), 32 * 3 - 1, "{first}");
        assert_eq!(open().fingerprint, first);
        let path = dir.join(OWN);
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "it holds the key");
        // A broken file is replaced instead of ending the viewer.
        std::fs::write(&path, "x").unwrap();
        assert_ne!(open().fingerprint, first);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The certificate a client that asks for `name` is shown.
    fn shown(tls: &Tls, name: &str) -> Vec<u8> {
        #[derive(Debug)]
        struct Any(rustls::crypto::CryptoProvider);
        use rustls::client::danger as d;
        impl d::ServerCertVerifier for Any {
            fn verify_server_cert(
                &self,
                _: &CertificateDer<'_>,
                _: &[CertificateDer<'_>],
                _: &rustls::pki_types::ServerName<'_>,
                _: &[u8],
                _: rustls::pki_types::UnixTime,
            ) -> Result<d::ServerCertVerified, rustls::Error> {
                Ok(d::ServerCertVerified::assertion())
            }
            fn verify_tls12_signature(
                &self,
                _: &[u8],
                _: &CertificateDer<'_>,
                _: &rustls::DigitallySignedStruct,
            ) -> Result<d::HandshakeSignatureValid, rustls::Error> {
                Ok(d::HandshakeSignatureValid::assertion())
            }
            fn verify_tls13_signature(
                &self,
                _: &[u8],
                _: &CertificateDer<'_>,
                _: &rustls::DigitallySignedStruct,
            ) -> Result<d::HandshakeSignatureValid, rustls::Error> {
                Ok(d::HandshakeSignatureValid::assertion())
            }
            fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
                self.0.signature_verification_algorithms.supported_schemes()
            }
        }
        let provider = rustls::crypto::aws_lc_rs::default_provider();
        let config = rustls::ClientConfig::builder_with_provider(Arc::new(provider.clone()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(Any(provider)))
            .with_no_client_auth();
        let name = name.to_owned().try_into().unwrap();
        let mut client = rustls::ClientConnection::new(Arc::new(config), name).unwrap();
        let mut server = ServerConnection::new(tls.config()).unwrap();
        while client.is_handshaking() {
            let mut wire = Vec::new();
            client.write_tls(&mut wire).unwrap();
            server.read_tls(&mut wire.as_slice()).unwrap();
            server.process_new_packets().unwrap();
            wire.clear();
            server.write_tls(&mut wire).unwrap();
            client.read_tls(&mut wire.as_slice()).unwrap();
            client.process_new_packets().unwrap();
        }
        client.peer_certificates().unwrap()[0].to_vec()
    }

    #[test]
    fn the_certificate_goes_by_the_name_asked_for() {
        let name = "zentrale.tail1234.ts.net";
        let tls = Tls::new(Certificate::Fresh, "zentrale").unwrap();
        let own = shown(&tls, "zentrale");
        assert_eq!(shown(&tls, name), own, "none for that name yet");
        let named = tls.named().unwrap();
        assert!(named.set(name, b"no certificate").is_err());
        assert!(!named.has(name));
        let pem = self_signed(name).unwrap();
        named.set(name, pem.as_bytes()).unwrap();
        let der = CertificateDer::from_pem_slice(pem.as_bytes()).unwrap();
        assert_eq!(shown(&tls, name), der.to_vec());
        assert_eq!(shown(&tls, "zentrale"), own);
        assert_eq!(shown(&tls, "192.168.1.5"), own, "no name asked for");
    }

    #[test]
    fn a_renewed_certificate_is_taken_and_a_broken_one_is_not() {
        let dir = temp("files");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("c.pem");
        let source = Certificate::Files {
            cert: path.clone(),
            key: path.clone(),
        };
        assert!(Tls::new(source.clone(), "x").is_err(), "no such file");
        let write = |text: &str, at: u64| {
            std::fs::write(&path, text).unwrap();
            let at = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(at);
            let f = std::fs::File::options().write(true).open(&path).unwrap();
            f.set_modified(at).unwrap();
        };
        write(&self_signed("x").unwrap(), 1000);
        let tls = Tls::new(source, "x").unwrap();
        let first = tls.config();
        assert!(Arc::ptr_eq(&first, &tls.config()), "read once");
        write("half", 2000);
        assert!(Arc::ptr_eq(&first, &tls.config()));
        write(&self_signed("x").unwrap(), 3000);
        assert!(!Arc::ptr_eq(&first, &tls.config()));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
