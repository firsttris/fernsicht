//! The small HTTP/1.1 server the web viewer needs: its page, `GET
//! /api/info`, `POST /api/connect`. It runs in a root service and faces
//! the LAN, so everything is bounded: the request head, the body, the time
//! a connection may take and how many run at once. One request per
//! connection (`Connection: close`), over TLS if the browser starts that
//! way ([`crate::tls`]).

use std::io::{self, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::tls::Tls;

/// Largest request head (request line and headers).
pub const MAX_HEAD: usize = 8 * 1024;
/// Most headers in a request.
pub const MAX_HEADERS: usize = 32;
/// Largest request body (an SDP offer is a few KiB).
pub const MAX_BODY: usize = 64 * 1024;
/// How long a connection may take to send its request.
pub const REQUEST_TIME: Duration = Duration::from_secs(10);
/// Connections served at once; more wait in the kernel's backlog.
pub const MAX_CONNECTIONS: usize = 32;
/// Of those, one address's: a browser opens six to a host. One device that
/// holds its connections open leaves room for the others.
pub const MAX_PER_ADDRESS: usize = 8;
/// How long a connection lives at most: the request, a session's start
/// (fifteen seconds) and a page over a slow link.
const ANSWER_TIME: Duration = Duration::from_secs(90);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Head,
    Post,
}

/// A request's head.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Head {
    pub method: Method,
    /// The path without the query.
    pub path: String,
    /// Header names in lower case.
    pub headers: Vec<(String, String)>,
}

impl Head {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
}

/// Why a request is refused; each maps to a status.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// Malformed.
    BadRequest,
    /// Head or body too large.
    TooLarge,
    /// A method other than GET, HEAD, POST.
    Method,
    /// Chunked bodies are not taken.
    LengthRequired,
}

impl Refused {
    pub fn status(self) -> u16 {
        match self {
            Refused::BadRequest => 400,
            Refused::TooLarge => 413,
            Refused::Method => 405,
            Refused::LengthRequired => 411,
        }
    }
}

/// The head at the start of `buf`, and its length with the blank line;
/// `Ok(None)` while it is incomplete (and still within the limits).
pub fn parse_head(buf: &[u8]) -> Result<Option<(Head, usize)>, Refused> {
    let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") else {
        return if buf.len() > MAX_HEAD {
            Err(Refused::TooLarge)
        } else {
            Ok(None)
        };
    };
    if end + 4 > MAX_HEAD {
        return Err(Refused::TooLarge);
    }
    let text = std::str::from_utf8(&buf[..end]).map_err(|_| Refused::BadRequest)?;
    let mut lines = text.split("\r\n");
    let mut parts = lines.next().unwrap_or_default().split(' ');
    let (Some(method), Some(target), Some(version), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(Refused::BadRequest);
    };
    if !matches!(version, "HTTP/1.1" | "HTTP/1.0") || !target.starts_with('/') {
        return Err(Refused::BadRequest);
    }
    let method = match method {
        "GET" => Method::Get,
        "HEAD" => Method::Head,
        "POST" => Method::Post,
        _ => return Err(Refused::Method),
    };
    let mut headers = Vec::new();
    for line in lines {
        if headers.len() == MAX_HEADERS {
            return Err(Refused::TooLarge);
        }
        let (name, value) = line.split_once(':').ok_or(Refused::BadRequest)?;
        if name.is_empty() || name.contains(|c: char| c.is_whitespace()) {
            return Err(Refused::BadRequest);
        }
        headers.push((name.to_ascii_lowercase(), value.trim().to_owned()));
    }
    let path = target.split('?').next().unwrap_or("/").to_owned();
    Ok(Some((
        Head {
            method,
            path,
            headers,
        },
        end + 4,
    )))
}

/// The body length a head announces: none for GET/HEAD, a bounded
/// `Content-Length` for POST.
pub fn body_length(head: &Head) -> Result<usize, Refused> {
    if head.header("transfer-encoding").is_some() {
        return Err(Refused::LengthRequired);
    }
    match (head.method, head.header("content-length")) {
        (Method::Post, None) => Err(Refused::LengthRequired),
        (_, None) => Ok(0),
        (_, Some(v)) => {
            let n: usize = v.parse().map_err(|_| Refused::BadRequest)?;
            if n > MAX_BODY {
                Err(Refused::TooLarge)
            } else {
                Ok(n)
            }
        }
    }
}

/// A response: status, headers, body (`Body::File` is streamed).
pub struct Response {
    pub status: u16,
    pub headers: Vec<(&'static str, String)>,
    pub body: Body,
}

pub enum Body {
    Bytes(Vec<u8>),
    File(std::fs::File, u64),
}

impl Response {
    pub fn new(status: u16, content_type: &str, body: Vec<u8>) -> Self {
        Self {
            status,
            headers: vec![("Content-Type", content_type.to_owned())],
            body: Body::Bytes(body),
        }
    }

    pub fn with(mut self, name: &'static str, value: &str) -> Self {
        self.headers.push((name, value.to_owned()));
        self
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        411 => "Length Required",
        413 => "Content Too Large",
        415 => "Unsupported Media Type",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "",
    }
}

/// Writes `r`; for HEAD without its body.
fn write_response(stream: &mut impl Write, r: Response, head_only: bool) -> io::Result<()> {
    let len = match &r.body {
        Body::Bytes(b) => b.len() as u64,
        Body::File(_, n) => *n,
    };
    let mut out = format!("HTTP/1.1 {} {}\r\n", r.status, reason(r.status));
    for (name, value) in &r.headers {
        out.push_str(&format!("{name}: {value}\r\n"));
    }
    out.push_str(&format!(
        "Content-Length: {len}\r\nConnection: close\r\n\r\n"
    ));
    stream.write_all(out.as_bytes())?;
    if head_only {
        return Ok(());
    }
    match r.body {
        Body::Bytes(b) => stream.write_all(&b),
        Body::File(mut f, n) => io::copy(&mut (&mut f).take(n), stream).map(|_| ()),
    }
}

/// A connection whose request must arrive by a deadline: every read waits
/// only for what is left, so a client that drips bytes (of a TLS handshake,
/// too) gets no more time.
/// The answer must be taken by one, too: one who reads a page a byte at a
/// time holds a thread no longer than that.
pub struct Timed {
    stream: TcpStream,
    deadline: Instant,
    answered_by: Instant,
}

impl Timed {
    fn new(stream: TcpStream, time: Duration) -> io::Result<Self> {
        stream.set_nonblocking(false)?;
        let now = Instant::now();
        Ok(Self {
            stream,
            deadline: now + time,
            answered_by: now + ANSWER_TIME,
        })
    }

    fn wait_at_most_the_rest(&self) -> io::Result<()> {
        let left = self.deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        self.stream.set_read_timeout(Some(left))
    }

    /// The first byte the client sent, left where it is.
    pub fn first_byte(&self) -> io::Result<u8> {
        self.wait_at_most_the_rest()?;
        let mut first = [0u8];
        match self.stream.peek(&mut first)? {
            0 => Err(io::ErrorKind::UnexpectedEof.into()),
            _ => Ok(first[0]),
        }
    }
}

impl Read for Timed {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.wait_at_most_the_rest()?;
        self.stream.read(buf)
    }
}

impl Write for Timed {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let left = self.answered_by.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        self.stream
            .set_write_timeout(Some(left.min(REQUEST_TIME)))?;
        self.stream.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

/// Reads one request within the limits.
fn read_request(stream: &mut impl Read) -> Result<(Head, Vec<u8>), Refused> {
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 4096];
    let mut more = |to: &mut Vec<u8>| match stream.read(&mut chunk) {
        Ok(0) | Err(_) => Err(Refused::BadRequest),
        Ok(n) => {
            to.extend_from_slice(&chunk[..n]);
            Ok(())
        }
    };
    let (head, used) = loop {
        if let Some(h) = parse_head(&buf)? {
            break h;
        }
        more(&mut buf)?;
    };
    let len = body_length(&head)?;
    let mut body = buf.split_off(used);
    while body.len() < len {
        more(&mut body)?;
    }
    body.truncate(len);
    Ok((head, body))
}

/// Answers the one request of a connection.
fn answer(
    stream: TcpStream,
    from: SocketAddr,
    tls: &Tls,
    handle: impl Fn(&Head, &[u8], SocketAddr) -> Response,
) -> io::Result<()> {
    let mut conn = tls.accept(Timed::new(stream, REQUEST_TIME)?)?;
    let (response, head_only) = match read_request(&mut conn) {
        Ok((head, body)) => (handle(&head, &body, from), head.method == Method::Head),
        Err(e) => (Response::new(e.status(), "text/plain", Vec::new()), false),
    };
    write_response(&mut conn, response, head_only)?;
    conn.finish();
    Ok(())
}

/// The connections being answered, by address.
type Open = Arc<Mutex<Vec<IpAddr>>>;

/// A connection's place among them, given back when it is dropped, however
/// its thread ends.
struct Place(Open, IpAddr);

impl Place {
    /// `None` when all are taken, or all of `from`'s.
    fn take(open: &Open, from: IpAddr) -> Option<Self> {
        let mut o = open.lock().unwrap_or_else(PoisonError::into_inner);
        let its = o.iter().filter(|a| **a == from).count();
        if o.len() >= MAX_CONNECTIONS || its >= MAX_PER_ADDRESS {
            return None;
        }
        o.push(from);
        Some(Self(open.clone(), from))
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut o = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(i) = o.iter().position(|a| *a == self.1) {
            o.swap_remove(i);
        }
    }
}

/// Serves `handle` on `listener` until `stop`, each connection on its own
/// thread, at most [`MAX_CONNECTIONS`] at once.
pub fn serve(
    listener: TcpListener,
    tls: Tls,
    stop: Arc<AtomicBool>,
    handle: impl Fn(&Head, &[u8], SocketAddr) -> Response + Send + Sync + 'static,
) -> io::Result<JoinHandle<()>> {
    listener.set_nonblocking(true)?;
    let (handle, tls) = (Arc::new(handle), Arc::new(tls));
    let open = Open::default();
    std::thread::Builder::new()
        .name("web".into())
        .spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                let (mut stream, from) = match listener.accept() {
                    Ok(c) => c,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(20));
                        continue;
                    }
                    Err(e) => {
                        // Out of files, say: again at once would only burn
                        // a core.
                        log::debug!("web: accept: {e}");
                        std::thread::sleep(Duration::from_millis(100));
                        continue;
                    }
                };
                let Some(place) = Place::take(&open, from.ip()) else {
                    // Busy: told so instead of piling up threads.
                    let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
                    let _ = write_response(
                        &mut stream,
                        Response::new(503, "text/plain", Vec::new()),
                        false,
                    );
                    continue;
                };
                let (handle, tls) = (handle.clone(), tls.clone());
                let spawned =
                    std::thread::Builder::new()
                        .name("web-conn".into())
                        .spawn(move || {
                            let _place = place;
                            if let Err(e) = answer(stream, from, &tls, &*handle) {
                                log::debug!("web: {from}: {e}");
                            }
                        });
                if let Err(e) = spawned {
                    log::warn!("web: {e}");
                }
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_head_is_read() {
        let req = b"POST /api/connect?x=1 HTTP/1.1\r\nHost: zentrale:47800\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{}";
        let (head, used) = parse_head(req).unwrap().unwrap();
        assert_eq!(head.method, Method::Post);
        assert_eq!(head.path, "/api/connect");
        assert_eq!(head.header("content-type"), Some("application/json"));
        assert_eq!(head.header("host"), Some("zentrale:47800"));
        assert_eq!(&req[used..], b"{}");
        assert_eq!(body_length(&head), Ok(2));
    }

    #[test]
    fn an_incomplete_head_waits_within_the_limit() {
        assert_eq!(parse_head(b"GET / HTTP/1.1\r\nHost: x"), Ok(None));
        // A header line that never ends: refused once past the limit.
        let mut endless = b"GET / HTTP/1.1\r\nX-Long: ".to_vec();
        endless.resize(MAX_HEAD + 1, b'a');
        assert_eq!(parse_head(&endless), Err(Refused::TooLarge));
    }

    #[test]
    fn too_many_headers_and_bad_lines_are_refused() {
        let many: String = (0..=MAX_HEADERS).map(|i| format!("X-{i}: y\r\n")).collect();
        let req = format!("GET / HTTP/1.1\r\n{many}\r\n");
        assert_eq!(parse_head(req.as_bytes()), Err(Refused::TooLarge));
        for bad in [
            &b"GET / HTTP/1.1 extra\r\n\r\n"[..],
            b"GET http://x/ HTTP/1.1\r\n\r\n",
            b"GET / HTTP/2\r\n\r\n",
            b"GET / HTTP/1.1\r\nno colon\r\n\r\n",
            b"GET / HTTP/1.1\r\nbad name: x\r\n\r\n",
            b"\xff / HTTP/1.1\r\n\r\n",
        ] {
            assert_eq!(parse_head(bad), Err(Refused::BadRequest), "{bad:?}");
        }
        assert_eq!(parse_head(b"PUT / HTTP/1.1\r\n\r\n"), Err(Refused::Method));
    }

    #[test]
    fn bodies_are_bounded_and_must_have_a_length() {
        let head = |extra: &str| {
            parse_head(format!("POST /api/connect HTTP/1.1\r\n{extra}\r\n").as_bytes())
                .unwrap()
                .unwrap()
                .0
        };
        assert_eq!(body_length(&head("")), Err(Refused::LengthRequired));
        assert_eq!(
            body_length(&head("Transfer-Encoding: chunked\r\n")),
            Err(Refused::LengthRequired)
        );
        assert_eq!(
            body_length(&head(&format!("Content-Length: {}\r\n", MAX_BODY + 1))),
            Err(Refused::TooLarge)
        );
        assert_eq!(
            body_length(&head("Content-Length: x\r\n")),
            Err(Refused::BadRequest)
        );
    }

    #[test]
    fn the_same_port_speaks_https() {
        use rustls::pki_types::CertificateDer;
        use rustls::pki_types::pem::PemObject;
        let dir = std::env::temp_dir().join(format!("fernsicht-https-{}", std::process::id()));
        let tls = Tls::new(crate::Certificate::Kept(dir.clone()), "zentrale").unwrap();
        let cert = CertificateDer::from_pem_file(dir.join("web-cert.pem")).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        // Larger than one TLS record.
        let page = vec![b'x'; 100_000];
        let t = serve(listener, tls, stop.clone(), move |_, _, _| {
            Response::new(200, "text/plain", page.clone())
        })
        .unwrap();
        let mut roots = rustls::RootCertStore::empty();
        roots.add(cert).unwrap();
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let config = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth();
        let name = "zentrale.local".try_into().unwrap();
        let client = rustls::ClientConnection::new(Arc::new(config), name).unwrap();
        let mut s = rustls::StreamOwned::new(client, TcpStream::connect(addr).unwrap());
        s.write_all(b"GET / HTTP/1.1\r\n\r\n").unwrap();
        let mut answer = String::new();
        // An end without `close_notify` would be an error here.
        s.read_to_string(&mut answer).unwrap();
        assert!(answer.starts_with("HTTP/1.1 200 OK\r\n"));
        assert_eq!(answer.split_once("\r\n\r\n").unwrap().1.len(), 100_000);
        stop.store(true, Ordering::Relaxed);
        t.join().unwrap();
    }

    #[test]
    fn dripping_bytes_gains_no_time() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut slow = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (ours, _) = listener.accept().unwrap();
        let dripper = std::thread::spawn(move || {
            // The start of a TLS record that never completes.
            let record = [22u8, 3, 1, 1, 0].into_iter().chain(std::iter::repeat(0));
            for b in record.take(100) {
                if slow.write_all(&[b]).is_err() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        let tls = Tls::new(crate::Certificate::Fresh, "zentrale").unwrap();
        let began = Instant::now();
        let timed = Timed::new(ours, Duration::from_millis(300)).unwrap();
        let mut conn = tls.accept(timed).unwrap();
        assert!(read_request(&mut conn).is_err());
        assert!(began.elapsed() < Duration::from_secs(3));
        drop(conn);
        dripper.join().unwrap();
    }

    #[test]
    fn a_slow_client_is_cut_off_and_others_are_served() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let tls = Tls::new(crate::Certificate::Fresh, "zentrale").unwrap();
        let t = serve(listener, tls, stop.clone(), |head, _, _| {
            Response::new(200, "text/plain", head.path.clone().into_bytes())
        })
        .unwrap();
        // One that sends half a head and waits.
        let mut slow = TcpStream::connect(addr).unwrap();
        slow.write_all(b"GET /slow HTTP/1.1\r\n").unwrap();
        // Another is answered meanwhile.
        let mut fast = TcpStream::connect(addr).unwrap();
        fast.write_all(b"GET /fast HTTP/1.1\r\n\r\n").unwrap();
        let mut answer = String::new();
        fast.read_to_string(&mut answer).unwrap();
        assert!(answer.starts_with("HTTP/1.1 200 OK\r\n"), "{answer}");
        assert!(answer.ends_with("/fast"));
        stop.store(true, Ordering::Relaxed);
        t.join().unwrap();
    }

    #[test]
    fn one_address_leaves_room_for_the_others() {
        let open = Open::default();
        let ip = |n| IpAddr::from([192, 168, 1, n]);
        let mut its: Vec<_> = (0..MAX_PER_ADDRESS)
            .map(|_| Place::take(&open, ip(1)).unwrap())
            .collect();
        assert!(Place::take(&open, ip(1)).is_none());
        assert!(Place::take(&open, ip(2)).is_some());
        its.pop();
        assert!(Place::take(&open, ip(1)).is_some(), "given back");
        let _all: Vec<_> = (3..).map_while(|n| Place::take(&open, ip(n))).collect();
        assert_eq!(open.lock().unwrap().len(), MAX_CONNECTIONS);
    }
}
