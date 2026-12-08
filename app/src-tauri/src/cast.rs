//! Network speakers that speak Google Cast (Nest speakers, Chromecasts, Cast-capable speakers and
//! TVs): finding them on the local network, and having one play a spoken message.
//!
//! A Cast speaker fetches what it plays from a web address, so the notifier serves the speech
//! itself: a small web server on this computer that answers only for a clip's random address,
//! and only for two minutes. The Cast protocol is JSON messages in a small protobuf envelope,
//! over TLS on port 8009. Cast devices present certificates of Google's own device authority,
//! not the web's, so the notifier does not check them, as every Cast sender does.

use std::collections::{BTreeMap, HashMap};
use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use serde::Serialize;
use serde_json::{Value, json};

use crate::state::lock;

/// How Cast devices announce themselves by mDNS.
const SERVICE: &str = "_googlecast._tcp.local.";
/// Google's standard player, on every Cast device.
const DEFAULT_MEDIA_RECEIVER: &str = "CC1AD845";
const NS_CONNECTION: &str = "urn:x-cast:com.google.cast.tp.connection";
const NS_HEARTBEAT: &str = "urn:x-cast:com.google.cast.tp.heartbeat";
const NS_RECEIVER: &str = "urn:x-cast:com.google.cast.receiver";
const NS_MEDIA: &str = "urn:x-cast:com.google.cast.media";
const SENDER: &str = "sender-0";
const RECEIVER: &str = "receiver-0";
/// A clip is served this long, long enough for a speaker to fetch it.
const CLIP_LIFE: Duration = Duration::from_secs(120);
/// The longest frame accepted from a speaker.
const LONGEST_FRAME: usize = 64 * 1024;

// --- the envelope ----------------------------------------------------------

/// One Cast message: its envelope's addresses and namespace, and its JSON payload as text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Envelope {
    pub source: String,
    pub destination: String,
    pub namespace: String,
    pub payload: String,
}

impl Envelope {
    /// The protobuf `CastMessage`: protocol version 0, the three names, payload type 0 (text),
    /// the text.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        varint(&mut out, 1 << 3);
        varint(&mut out, 0);
        bytes_field(&mut out, 2, self.source.as_bytes());
        bytes_field(&mut out, 3, self.destination.as_bytes());
        bytes_field(&mut out, 4, self.namespace.as_bytes());
        varint(&mut out, 5 << 3);
        varint(&mut out, 0);
        bytes_field(&mut out, 6, self.payload.as_bytes());
        out
    }

    /// Reads a `CastMessage`; fields it does not use (a binary payload among them) are skipped.
    ///
    /// # Errors
    /// Says what is malformed.
    pub fn decode(mut b: &[u8]) -> Result<Self, String> {
        let mut e = Self { source: String::new(), destination: String::new(), namespace: String::new(), payload: String::new() };
        while !b.is_empty() {
            let key = read_varint(&mut b)?;
            match key & 7 {
                0 => {
                    read_varint(&mut b)?;
                }
                2 => {
                    let len = usize::try_from(read_varint(&mut b)?).map_err(|_| "a field is too long")?;
                    if len > b.len() {
                        return Err("a field runs past the message".into());
                    }
                    let (value, rest) = b.split_at(len);
                    b = rest;
                    let text = || String::from_utf8(value.to_vec()).map_err(|_| "a name is not UTF-8".to_owned());
                    match key >> 3 {
                        2 => e.source = text()?,
                        3 => e.destination = text()?,
                        4 => e.namespace = text()?,
                        6 => e.payload = text()?,
                        _ => {}
                    }
                }
                1 if b.len() >= 8 => b = &b[8..],
                5 if b.len() >= 4 => b = &b[4..],
                _ => return Err(format!("field {} has a wire type the message cannot have", key >> 3)),
            }
        }
        Ok(e)
    }

    /// The payload as JSON, `Null` when it is not.
    fn json(&self) -> Value {
        serde_json::from_str(&self.payload).unwrap_or(Value::Null)
    }
}

fn varint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        #[allow(clippy::cast_possible_truncation)]
        out.push((v as u8 & 0x7f) | 0x80);
        v >>= 7;
    }
    #[allow(clippy::cast_possible_truncation)]
    out.push(v as u8);
}

fn bytes_field(out: &mut Vec<u8>, number: u64, value: &[u8]) {
    varint(out, (number << 3) | 2);
    varint(out, value.len() as u64);
    out.extend_from_slice(value);
}

fn read_varint(b: &mut &[u8]) -> Result<u64, String> {
    let mut v = 0u64;
    for shift in (0..64).step_by(7) {
        let (&byte, rest) = b.split_first().ok_or("a number runs past the message")?;
        *b = rest;
        v |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Ok(v);
        }
    }
    Err("a number is longer than ten bytes".into())
}

/// A frame on the wire: the envelope's length in four bytes, big-endian, then the envelope.
pub fn frame(e: &Envelope) -> Vec<u8> {
    let body = e.encode();
    let mut out = u32::try_from(body.len()).unwrap_or(u32::MAX).to_be_bytes().to_vec();
    out.extend(body);
    out
}

/// Takes one whole frame off the front of `buf`, if it holds one.
///
/// # Errors
/// A frame longer than any a speaker sends, or one that does not decode.
pub fn take_frame(buf: &mut Vec<u8>) -> Result<Option<Envelope>, String> {
    if buf.len() < 4 {
        return Ok(None);
    }
    let len = u32::from_be_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
    if len > LONGEST_FRAME {
        return Err(format!("the speaker sent a frame of {len} bytes"));
    }
    if buf.len() < 4 + len {
        return Ok(None);
    }
    let e = Envelope::decode(&buf[4..4 + len]);
    buf.drain(..4 + len);
    e.map(Some)
}

// --- a session with a speaker ----------------------------------------------

/// Cast devices' certificates come from Google's device authority, so none is checked; the
/// handshake's signatures still are.
#[derive(Debug)]
struct CastCertificate(Arc<CryptoProvider>);

impl ServerCertVerifier for CastCertificate {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

struct Session {
    tls: rustls::StreamOwned<rustls::ClientConnection, TcpStream>,
    buf: Vec<u8>,
    last_ping: Instant,
}

impl Session {
    fn open(addr: SocketAddr) -> Result<Self, String> {
        let unreachable = |e: std::io::Error| format!("cannot reach the speaker at {addr}: {e}");
        // ring, as the updater uses: no C toolchain beyond the one the build has. Its provider is
        // marked deprecated for lacking post-quantum key exchange, which no Cast device offers.
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let config = rustls::ClientConfig::builder_with_provider(Arc::clone(&provider))
            .with_safe_default_protocol_versions()
            .map_err(|e| e.to_string())?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(CastCertificate(provider)))
            .with_no_client_auth();
        let mut tcp = TcpStream::connect_timeout(&addr, Duration::from_secs(5)).map_err(unreachable)?;
        tcp.set_read_timeout(Some(Duration::from_secs(5))).map_err(unreachable)?;
        tcp.set_write_timeout(Some(Duration::from_secs(5))).map_err(unreachable)?;
        let _ = tcp.set_nodelay(true);
        let mut conn = rustls::ClientConnection::new(Arc::new(config), ServerName::IpAddress(addr.ip().into()))
            .map_err(|e| e.to_string())?;
        while conn.is_handshaking() {
            conn.complete_io(&mut tcp).map_err(|e| format!("the speaker at {addr} refused the connection: {e}"))?;
        }
        // From here reads return every fifth of a second, so heartbeats and deadlines are kept.
        tcp.set_read_timeout(Some(Duration::from_millis(200))).map_err(unreachable)?;
        Ok(Self { tls: rustls::StreamOwned::new(conn, tcp), buf: Vec::new(), last_ping: Instant::now() })
    }

    fn send(&mut self, destination: &str, namespace: &str, payload: &Value) -> Result<(), String> {
        let e = Envelope {
            source: SENDER.into(),
            destination: destination.into(),
            namespace: namespace.into(),
            payload: payload.to_string(),
        };
        self.tls.write_all(&frame(&e)).and_then(|()| self.tls.flush()).map_err(|e| format!("the speaker stopped answering: {e}"))
    }

    /// The next message other than a heartbeat, answering the speaker's pings and sending ours;
    /// `None` at the deadline.
    fn next(&mut self, deadline: Instant) -> Result<Option<Envelope>, String> {
        let mut chunk = [0u8; 4096];
        loop {
            while let Some(m) = take_frame(&mut self.buf)? {
                if m.namespace == NS_HEARTBEAT {
                    if m.json()["type"] == "PING" {
                        let to = m.source.clone();
                        self.send(&to, NS_HEARTBEAT, &json!({"type": "PONG"}))?;
                    }
                    continue;
                }
                return Ok(Some(m));
            }
            if self.last_ping.elapsed() >= Duration::from_secs(5) {
                self.send(RECEIVER, NS_HEARTBEAT, &json!({"type": "PING"}))?;
                self.last_ping = Instant::now();
            }
            if Instant::now() >= deadline {
                return Ok(None);
            }
            match self.tls.read(&mut chunk) {
                Ok(0) => return Err("the speaker closed the connection".into()),
                Ok(n) => self.buf.extend_from_slice(&chunk[..n]),
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                Err(e) => return Err(format!("the speaker stopped answering: {e}")),
            }
        }
    }
}

/// Has the speaker at `addr` play the audio at `url` with Google's standard player, and waits
/// until it has played it, at most `limit` after asking. Whatever the speaker was playing stops.
///
/// # Errors
/// Why it did not play, in words for the operator.
pub fn play(addr: SocketAddr, url: &str, limit: Duration) -> Result<(), String> {
    let mut s = Session::open(addr)?;
    s.send(RECEIVER, NS_CONNECTION, &json!({"type": "CONNECT"}))?;
    s.send(RECEIVER, NS_RECEIVER, &json!({"type": "LAUNCH", "appId": DEFAULT_MEDIA_RECEIVER, "requestId": 1}))?;
    let started = Instant::now() + Duration::from_secs(20);
    let (transport, session) = loop {
        let m = s.next(started)?.ok_or("the speaker did not start its player")?;
        if m.namespace != NS_RECEIVER {
            continue;
        }
        let v = m.json();
        match v["type"].as_str() {
            Some("RECEIVER_STATUS") => {
                let apps = v["status"]["applications"].as_array().cloned().unwrap_or_default();
                if let Some(app) = apps.iter().find(|a| a["appId"] == DEFAULT_MEDIA_RECEIVER)
                    && let (Some(t), Some(id)) = (app["transportId"].as_str(), app["sessionId"].as_str())
                {
                    break (t.to_owned(), id.to_owned());
                }
            }
            Some("LAUNCH_ERROR") => return Err(format!("the speaker would not start its player: {}", v["reason"])),
            _ => {}
        }
    };
    s.send(&transport, NS_CONNECTION, &json!({"type": "CONNECT"}))?;
    s.send(
        &transport,
        NS_MEDIA,
        &json!({
            "type": "LOAD", "requestId": 2, "sessionId": session, "autoplay": true, "currentTime": 0,
            "media": {
                "contentId": url, "contentType": "audio/wav", "streamType": "BUFFERED",
                "metadata": {"metadataType": 0, "title": "Graywolf Notifier"},
            },
        }),
    )?;
    let deadline = Instant::now() + limit;
    let mut playing = false;
    let result = loop {
        let Some(m) = s.next(deadline)? else {
            break if playing { Ok(()) } else { Err("the speaker did not play the message".into()) };
        };
        if m.namespace != NS_MEDIA {
            continue;
        }
        let v = m.json();
        match v["type"].as_str() {
            Some("MEDIA_STATUS") => {
                let mut ended = None;
                for status in v["status"].as_array().map(Vec::as_slice).unwrap_or_default() {
                    match (status["playerState"].as_str(), status["idleReason"].as_str()) {
                        (Some("PLAYING" | "BUFFERING"), _) => playing = true,
                        (Some("IDLE"), Some("FINISHED")) => ended = Some(Ok(())),
                        (Some("IDLE"), Some("ERROR")) => {
                            ended = Some(Err("the speaker could not play the message".to_owned()));
                        }
                        // Someone cast something else, or stopped it at the speaker.
                        (Some("IDLE"), Some(reason)) => {
                            ended = Some(Err(format!("the speaker stopped the message ({reason})")));
                        }
                        _ => {}
                    }
                }
                if let Some(result) = ended {
                    break result;
                }
            }
            Some(kind @ ("LOAD_FAILED" | "LOAD_CANCELLED" | "INVALID_REQUEST")) => {
                break Err(format!("the speaker refused the message ({kind})"));
            }
            _ => {}
        }
    };
    // Back to idle, so the speaker does not sit with the player open.
    let _ = s.send(RECEIVER, NS_RECEIVER, &json!({"type": "STOP", "sessionId": session, "requestId": 3}));
    result
}

// --- finding speakers --------------------------------------------------------

/// A Cast speaker the notifier has heard announce itself.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Speaker {
    /// The device's own id, which stays when it is renamed.
    pub id: String,
    /// The name its owner gave it, such as "Kitchen speaker".
    pub name: String,
    /// Its model, such as "Google Nest Mini".
    pub model: String,
    /// Where it answers.
    #[serde(skip)]
    pub addr: SocketAddr,
}

/// Listens for Cast speakers' mDNS announcements for as long as it lives.
pub struct Finder {
    _daemon: mdns_sd::ServiceDaemon,
    found: Arc<Mutex<BTreeMap<String, Speaker>>>,
}

impl Finder {
    /// Starts listening. The first speakers answer within a second or two.
    ///
    /// # Errors
    /// When mDNS cannot start on this computer.
    pub fn start() -> Result<Self, String> {
        let daemon = mdns_sd::ServiceDaemon::new().map_err(|e| format!("cannot look for speakers: {e}"))?;
        let events = daemon.browse(SERVICE).map_err(|e| format!("cannot look for speakers: {e}"))?;
        let found: Arc<Mutex<BTreeMap<String, Speaker>>> = Arc::default();
        let list = Arc::clone(&found);
        std::thread::Builder::new()
            .name("speaker-finder".into())
            .spawn(move || {
                while let Ok(event) = events.recv() {
                    match event {
                        mdns_sd::ServiceEvent::ServiceResolved(info) => {
                            let Some(ip) = info.get_addresses_v4().into_iter().min() else { continue };
                            let speaker = Speaker {
                                id: info.get_property_val_str("id").unwrap_or(info.get_fullname()).to_owned(),
                                name: info.get_property_val_str("fn").unwrap_or("Cast speaker").to_owned(),
                                model: info.get_property_val_str("md").unwrap_or("").to_owned(),
                                addr: SocketAddr::new(IpAddr::V4(ip), info.get_port()),
                            };
                            lock(&list).insert(info.get_fullname().to_owned(), speaker);
                        }
                        mdns_sd::ServiceEvent::ServiceRemoved(_, fullname) => {
                            lock(&list).remove(&fullname);
                        }
                        _ => {}
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self { _daemon: daemon, found })
    }

    /// The speakers heard, by name.
    pub fn speakers(&self) -> Vec<Speaker> {
        let mut list: Vec<Speaker> = lock(&self.found).values().cloned().collect();
        list.sort_by_key(|s| s.name.to_lowercase());
        list.dedup_by(|a, b| a.id == b.id);
        list
    }

    /// The speaker with this id, waiting up to `wait` for it to announce itself.
    pub fn find(&self, id: &str, wait: Duration) -> Option<Speaker> {
        let until = Instant::now() + wait;
        loop {
            if let Some(s) = lock(&self.found).values().find(|s| s.id == id) {
                return Some(s.clone());
            }
            if Instant::now() >= until {
                return None;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

// --- serving the clip --------------------------------------------------------

/// The clips on offer, by their random address, with when each was offered.
type Clips = Mutex<HashMap<String, (Arc<Vec<u8>>, Instant)>>;

/// The web server a speaker fetches a clip from. It answers on every network of this computer
/// (a speaker is on another device), but only for a clip's random address, and only for
/// [`CLIP_LIFE`].
pub struct ClipServer {
    port: u16,
    clips: Arc<Clips>,
}

impl ClipServer {
    /// Starts the server on a port Windows picks.
    ///
    /// # Errors
    /// When no port can be opened.
    pub fn start() -> Result<Self, String> {
        let listener = TcpListener::bind(("0.0.0.0", 0)).map_err(|e| format!("cannot serve the message: {e}"))?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let clips: Arc<Clips> = Arc::default();
        let served = Arc::clone(&clips);
        std::thread::Builder::new()
            .name("clip-server".into())
            .spawn(move || {
                for stream in listener.incoming().flatten() {
                    let clips = Arc::clone(&served);
                    let _ = std::thread::Builder::new().name("clip".into()).spawn(move || answer(stream, &clips));
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self { port, clips })
    }

    /// Serves a clip, and gives the address a device at `listener` reaches it by.
    ///
    /// # Errors
    /// When this computer has no address toward that device.
    pub fn offer(&self, wav: Vec<u8>, listener: IpAddr) -> Result<String, String> {
        let here = local_address_toward(listener)?;
        let token = token();
        let mut clips = lock(&self.clips);
        clips.retain(|_, (_, at)| at.elapsed() < CLIP_LIFE);
        clips.insert(token.clone(), (Arc::new(wav), Instant::now()));
        Ok(format!("http://{here}:{}/clip/{token}.wav", self.port))
    }
}

/// Answers one request: the clip for its address, or 404.
fn answer(mut stream: TcpStream, clips: &Clips) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut request = Vec::new();
    let mut chunk = [0u8; 1024];
    while !request.windows(4).any(|w| w == b"\r\n\r\n") && request.len() < 8192 {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return,
            Ok(n) => request.extend_from_slice(&chunk[..n]),
        }
    }
    let line = String::from_utf8_lossy(&request);
    let mut words = line.split_whitespace();
    let (method, path) = (words.next().unwrap_or(""), words.next().unwrap_or(""));
    let clip = path
        .strip_prefix("/clip/")
        .and_then(|p| p.strip_suffix(".wav"))
        .and_then(|token| lock(clips).get(token).filter(|(_, at)| at.elapsed() < CLIP_LIFE).map(|(wav, _)| Arc::clone(wav)));
    let _ = match (method, clip) {
        ("GET" | "HEAD", Some(wav)) => {
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: audio/wav\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
                wav.len()
            );
            stream.write_all(head.as_bytes()).and_then(|()| if method == "GET" { stream.write_all(&wav) } else { Ok(()) })
        }
        _ => stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
    };
}

/// This computer's address on the network that reaches `device`: the one a speaker can fetch from.
fn local_address_toward(device: IpAddr) -> Result<IpAddr, String> {
    let socket = UdpSocket::bind(("0.0.0.0", 0)).map_err(|e| e.to_string())?;
    socket.connect((device, 9)).map_err(|e| format!("no route to the speaker at {device}: {e}"))?;
    Ok(socket.local_addr().map_err(|e| e.to_string())?.ip())
}

/// 128 random bits as hex: the keys of std's hasher are drawn from the operating system.
fn token() -> String {
    use std::hash::{BuildHasher, Hasher};
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let n = COUNT.fetch_add(1, Ordering::Relaxed);
    let half = |salt: u64| {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(n);
        h.write_u64(salt);
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()));
        h.finish()
    };
    format!("{:016x}{:016x}", half(1), half(2))
}

/// How long a WAV file plays, from its header; `None` when the header cannot be read.
pub fn wav_seconds(wav: &[u8]) -> Option<f32> {
    if wav.len() < 12 || &wav[..4] != b"RIFF" || &wav[8..12] != b"WAVE" {
        return None;
    }
    let mut at = 12;
    let mut byte_rate = None;
    while at + 8 <= wav.len() {
        let id = &wav[at..at + 4];
        let size = u32::from_le_bytes(wav[at + 4..at + 8].try_into().ok()?) as usize;
        if id == b"fmt " && at + 20 <= wav.len() {
            byte_rate = Some(u32::from_le_bytes(wav[at + 16..at + 20].try_into().ok()?));
        }
        if id == b"data" {
            #[allow(clippy::cast_precision_loss)]
            return byte_rate.filter(|&r| r > 0).map(|r| size as f32 / r as f32);
        }
        at += 8 + size + (size & 1);
    }
    None
}

#[cfg(test)]
mod tests;
