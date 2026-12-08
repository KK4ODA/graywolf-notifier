use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::time::Duration;

use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use serde_json::{Value, json};

use super::*;

/// A WAV file of `samples` 16-bit mono samples at 16 kHz.
fn wav(samples: usize) -> Vec<u8> {
    let data = samples * 2;
    let mut w = Vec::new();
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&u32::try_from(36 + data).unwrap().to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes()); // PCM
    w.extend_from_slice(&1u16.to_le_bytes()); // mono
    w.extend_from_slice(&16_000u32.to_le_bytes());
    w.extend_from_slice(&32_000u32.to_le_bytes());
    w.extend_from_slice(&2u16.to_le_bytes());
    w.extend_from_slice(&16u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&u32::try_from(data).unwrap().to_le_bytes());
    w.extend(std::iter::repeat_n(0u8, data));
    w
}

#[test]
fn an_envelope_is_the_cast_message_protobuf() {
    let e = Envelope {
        source: "sender-0".into(),
        destination: "receiver-0".into(),
        namespace: NS_HEARTBEAT.into(),
        payload: r#"{"type":"PING"}"#.into(),
    };
    let bytes = e.encode();
    // protocol_version CASTV2_1_0, then source_id.
    assert_eq!(&bytes[..4], &[0x08, 0x00, 0x12, 8]);
    assert_eq!(&bytes[4..12], b"sender-0");
    assert_eq!(Envelope::decode(&bytes).unwrap(), e);
    // An unknown varint field and a binary payload (field 7) are skipped.
    let mut more = bytes.clone();
    more.extend_from_slice(&[0x38, 0x96, 0x01, 0x3a, 2, 0xff, 0xfe]);
    assert_eq!(Envelope::decode(&more).unwrap(), e);
    assert!(Envelope::decode(&bytes[..bytes.len() - 3]).is_err());
}

#[test]
fn frames_are_taken_whole_from_a_stream() {
    let e = Envelope { source: "a".into(), destination: "b".into(), namespace: "c".into(), payload: "{}".into() };
    let mut buf = frame(&e);
    buf.extend(frame(&e));
    let tail = buf.split_off(buf.len() - 3);
    assert_eq!(take_frame(&mut buf).unwrap(), Some(e.clone()));
    assert_eq!(take_frame(&mut buf).unwrap(), None);
    buf.extend(tail);
    assert_eq!(take_frame(&mut buf).unwrap(), Some(e));
    assert!(buf.is_empty());
    let mut huge = 1_000_000u32.to_be_bytes().to_vec();
    assert!(take_frame(&mut huge).is_err());
}

#[test]
fn a_wav_file_says_how_long_it_plays() {
    let seconds = wav_seconds(&wav(24_000)).unwrap();
    assert!((seconds - 1.5).abs() < 1e-6, "{seconds}");
    assert_eq!(wav_seconds(b"not a wav file"), None);
}

#[test]
fn a_clip_is_served_only_at_its_own_address() {
    let server = ClipServer::start().unwrap();
    let clip = wav(800);
    let url = server.offer(clip.clone(), "127.0.0.1".parse().unwrap()).unwrap();
    assert!(url.starts_with("http://127.0.0.1:") && url.ends_with(".wav"), "{url}");
    let (status, body) = fetch(&url);
    assert_eq!(status, 200);
    assert_eq!(body, clip);
    let (status, _) = fetch(&url.replace("/clip/", "/clip/0"));
    assert_eq!(status, 404);
    let (status, _) = fetch(&format!("{}/", url.rsplit_once('/').unwrap().0.rsplit_once('/').unwrap().0));
    assert_eq!(status, 404);
}

/// GET over plain HTTP: the status and the body.
fn fetch(url: &str) -> (u16, Vec<u8>) {
    let rest = url.strip_prefix("http://").unwrap();
    let (host, path) = rest.split_once('/').unwrap();
    let mut s = TcpStream::connect(host).unwrap();
    write!(s, "GET /{path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n").unwrap();
    let mut response = Vec::new();
    s.read_to_end(&mut response).unwrap();
    let split = response.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8_lossy(&response[..split]).into_owned();
    let status = head.split_whitespace().nth(1).unwrap().parse().unwrap();
    (status, response[split + 4..].to_vec())
}

/// A stand-in Cast device: TLS with a certificate of its own on a local port, run by `script`.
fn fake_device<T: Send + 'static>(
    script: impl FnOnce(&mut Device) -> T + Send + 'static,
) -> (SocketAddr, std::thread::JoinHandle<T>) {
    let rcgen::CertifiedKey { cert, key_pair } = rcgen::generate_simple_self_signed(vec!["Kitchen".into()]).unwrap();
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(cert.der().to_vec())],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key_pair.serialize_der())),
        )
        .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = std::thread::spawn(move || {
        let (tcp, _) = listener.accept().unwrap();
        tcp.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let conn = rustls::ServerConnection::new(Arc::new(config)).unwrap();
        let mut device = Device { tls: rustls::StreamOwned::new(conn, tcp) };
        script(&mut device)
    });
    (addr, handle)
}

struct Device {
    tls: rustls::StreamOwned<rustls::ServerConnection, TcpStream>,
}

impl Device {
    /// The next message from the sender: its destination, namespace and payload.
    fn read(&mut self) -> (String, String, Value) {
        let mut len = [0u8; 4];
        self.tls.read_exact(&mut len).unwrap();
        let mut body = vec![0u8; u32::from_be_bytes(len) as usize];
        self.tls.read_exact(&mut body).unwrap();
        let e = Envelope::decode(&body).unwrap();
        assert_eq!(e.source, SENDER);
        (e.destination, e.namespace, serde_json::from_str(&e.payload).unwrap())
    }

    fn write(&mut self, source: &str, namespace: &str, payload: &Value) {
        let e = Envelope {
            source: source.into(),
            destination: SENDER.into(),
            namespace: namespace.into(),
            payload: payload.to_string(),
        };
        self.tls.write_all(&frame(&e)).unwrap();
        self.tls.flush().unwrap();
    }

    /// Answers CONNECT and LAUNCH as a device starting its standard player; returns the LOAD.
    fn start_player(&mut self, log: &mut Vec<String>) -> Value {
        let mut note = |(to, ns, v): (String, String, Value)| {
            log.push(format!("{to} {} {}", ns.rsplit('.').next().unwrap(), v["type"].as_str().unwrap()));
            v
        };
        note(self.read());
        let launch = note(self.read());
        assert_eq!(launch["appId"], "CC1AD845");
        // A ping before the answer: the sender must answer it and carry on.
        self.write(RECEIVER, NS_HEARTBEAT, &json!({"type": "PING"}));
        self.write(
            RECEIVER,
            NS_RECEIVER,
            &json!({"type": "RECEIVER_STATUS", "requestId": 1, "status": {"applications": [
                {"appId": "CC1AD845", "transportId": "web-5", "sessionId": "s-1"}
            ]}}),
        );
        note(self.read());
        note(self.read());
        note(self.read())
    }
}

#[test]
fn a_speaker_is_asked_to_play_the_clip_and_left_idle() {
    let clip = wav(1600);
    let server = ClipServer::start().unwrap();
    let url = server.offer(clip.clone(), "127.0.0.1".parse().unwrap()).unwrap();
    let (addr, device) = fake_device(|d| {
        let mut log = Vec::new();
        let load = d.start_player(&mut log);
        let media = &load["media"];
        assert_eq!(media["contentType"], "audio/wav");
        assert_eq!(load["sessionId"], "s-1");
        // The speaker fetches the clip itself.
        let fetched = fetch(media["contentId"].as_str().unwrap());
        for state in [json!({"playerState": "BUFFERING"}), json!({"playerState": "PLAYING"})] {
            d.write("web-5", NS_MEDIA, &json!({"type": "MEDIA_STATUS", "status": [state]}));
        }
        d.write(
            "web-5",
            NS_MEDIA,
            &json!({"type": "MEDIA_STATUS", "status": [{"playerState": "IDLE", "idleReason": "FINISHED"}]}),
        );
        let (to, ns, stop) = d.read();
        log.push(format!("{to} {} {}", ns.rsplit('.').next().unwrap(), stop["type"].as_str().unwrap()));
        (log, fetched)
    });
    play(addr, &url, Duration::from_secs(10)).unwrap();
    let (log, (status, body)) = device.join().unwrap();
    assert_eq!(
        log,
        [
            "receiver-0 connection CONNECT",
            "receiver-0 receiver LAUNCH",
            "receiver-0 heartbeat PONG",
            "web-5 connection CONNECT",
            "web-5 media LOAD",
            "receiver-0 receiver STOP",
        ]
    );
    assert_eq!(status, 200);
    assert_eq!(body, clip);
}

#[test]
fn a_speaker_that_refuses_the_clip_says_so() {
    let (addr, device) = fake_device(|d| {
        d.start_player(&mut Vec::new());
        d.write("web-5", NS_MEDIA, &json!({"type": "LOAD_FAILED", "requestId": 2}));
        d.read().2["type"].as_str().unwrap().to_owned()
    });
    let e = play(addr, "http://127.0.0.1:9/clip/x.wav", Duration::from_secs(10)).unwrap_err();
    assert!(e.contains("refused the message"), "{e}");
    assert_eq!(device.join().unwrap(), "STOP");
}

#[test]
fn no_speaker_at_the_address_is_said_in_words() {
    let free = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    let e = play(free, "http://127.0.0.1:9/clip/x.wav", Duration::from_secs(2)).unwrap_err();
    assert!(e.starts_with("cannot reach the speaker at 127.0.0.1:"), "{e}");
}
