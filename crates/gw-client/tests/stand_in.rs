//! The client against a stand-in for Graywolf that answers as Graywolf 0.14.14's source does:
//! the session cookie (`Secure` on, as when Graywolf listens beyond loopback), a 401 with a JSON
//! error once the session is gone, paged message lists with a cursor, the event stream's comments
//! and events, conversation routes and group labels.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Json;
use axum::Router;
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, Response, StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::{get, post, put};
use gw_client::{Client, Error, Route, StreamItem};
use serde_json::{Value, json};
use tokio::sync::mpsc;

#[derive(Default)]
struct Graywolf {
    token: String,
    logins: u32,
    messages: Vec<Value>,
    tacticals: Vec<Value>,
    prefs: Value,
    sent: Vec<Value>,
    stream: Option<mpsc::UnboundedSender<String>>,
}

type Shared = Arc<Mutex<Graywolf>>;

fn error(status: StatusCode, message: &str) -> Response<Body> {
    (status, Json(json!({ "error": message }))).into_response()
}

fn authed(s: &Shared, headers: &HeaderMap) -> bool {
    let want = format!("graywolf_session={}", s.lock().unwrap().token);
    headers.get(header::COOKIE).and_then(|v| v.to_str().ok()) == Some(want.as_str())
}

fn message(id: u64, minute: u32, kind: &str, key: &str, text: &str) -> Value {
    json!({
        "id": id, "direction": "in", "status": "received", "our_call": "KK4ODA-10",
        "peer_call": key, "from_call": if kind == "dm" { key } else { "W4TGA" },
        "to_call": if kind == "dm" { "KK4ODA-10" } else { key }, "text": text,
        "created_at": format!("2026-12-08T14:{minute:02}:00.123456789Z"),
        "received_at": format!("2026-12-08T14:{minute:02}:00.123456789Z"),
        "source": "rf", "unread": true, "attempts": 0, "thread_kind": kind, "thread_key": key,
        "kind": "text",
    })
}

async fn login(State(s): State<Shared>, Json(body): Json<Value>) -> Response<Body> {
    if body["username"] != "kk4oda" || body["password"] != "secret" {
        return error(StatusCode::UNAUTHORIZED, "invalid credentials");
    }
    let mut g = s.lock().unwrap();
    g.logins += 1;
    g.token = format!("token{}", g.logins);
    let cookie = format!(
        "graywolf_session={}; Path=/; Max-Age=604800; HttpOnly; Secure; SameSite=Strict",
        g.token
    );
    ([(header::SET_COOKIE, cookie)], Json(json!({ "status": "ok" }))).into_response()
}

async fn list(State(s): State<Shared>, headers: HeaderMap, Query(q): Query<Vec<(String, String)>>) -> Response<Body> {
    if !authed(&s, &headers) {
        return error(StatusCode::UNAUTHORIZED, "authentication required");
    }
    let get = |k: &str| q.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
    let g = s.lock().unwrap();
    let mut rows: Vec<&Value> = g
        .messages
        .iter()
        .filter(|m| {
            get("since").is_none_or(|since| {
                time::macros_free_datetime(m["created_at"].as_str().unwrap()) >= time::macros_free_datetime(&since)
            })
        })
        .filter(|m| get("thread_key").is_none_or(|k| m["thread_key"] == k.as_str()))
        .collect();
    rows.sort_by_key(|m| m["id"].as_u64());
    // Pages of two, so the client has to follow the cursor.
    let start: usize = get("cursor").map_or(0, |c| c.parse().unwrap());
    let page: Vec<Value> = rows
        .iter()
        .skip(start)
        .take(2)
        .map(|m| json!({ "id": m["id"], "kind": "created", "message": m }))
        .collect();
    let cursor = if start + 2 < rows.len() { (start + 2).to_string() } else { String::new() };
    Json(json!({ "cursor": cursor, "changes": page })).into_response()
}

async fn send(State(s): State<Shared>, headers: HeaderMap, Json(body): Json<Value>) -> Response<Body> {
    if !authed(&s, &headers) {
        return error(StatusCode::UNAUTHORIZED, "authentication required");
    }
    if body["text"].as_str().unwrap().len() > 67 {
        return error(StatusCode::BAD_REQUEST, "message text exceeds 67 characters");
    }
    let mut g = s.lock().unwrap();
    g.sent.push(body.clone());
    let mut row = message(100, 30, "dm", body["to"].as_str().unwrap(), body["text"].as_str().unwrap());
    row["direction"] = json!("out");
    row["status"] = json!("queued");
    (StatusCode::ACCEPTED, Json(row)).into_response()
}

async fn events(State(s): State<Shared>, headers: HeaderMap) -> Response<Body> {
    if !authed(&s, &headers) {
        return error(StatusCode::UNAUTHORIZED, "authentication required");
    }
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    tx.send(": connected\n\n".into()).unwrap();
    s.lock().unwrap().stream = Some(tx);
    let chunks = futures_util::stream::poll_fn(move |cx| {
        rx.poll_recv(cx).map(|chunk| chunk.map(Ok::<_, std::io::Error>))
    });
    Response::builder()
        .header(header::CONTENT_TYPE, "text/event-stream")
        .body(Body::from_stream(chunks))
        .unwrap()
}

async fn tacticals(State(s): State<Shared>, headers: HeaderMap) -> Response<Body> {
    if !authed(&s, &headers) {
        return error(StatusCode::UNAUTHORIZED, "authentication required");
    }
    Json(s.lock().unwrap().tacticals.clone()).into_response()
}

async fn add_tactical(State(s): State<Shared>, headers: HeaderMap, Json(body): Json<Value>) -> Response<Body> {
    if !authed(&s, &headers) {
        return error(StatusCode::UNAUTHORIZED, "authentication required");
    }
    let mut g = s.lock().unwrap();
    if body["callsign"].as_str().unwrap().starts_with("KK4ODA") {
        return error(StatusCode::BAD_REQUEST, "tactical callsign must differ from the primary operator callsign");
    }
    let row = json!({ "id": g.tacticals.len() as u64 + 1, "callsign": body["callsign"], "enabled": body["enabled"],
        "created_at": "2026-12-08T14:00:00Z", "updated_at": "2026-12-08T14:00:00Z" });
    g.tacticals.push(row.clone());
    (StatusCode::CREATED, Json(row)).into_response()
}

async fn update_tactical(
    State(s): State<Shared>,
    headers: HeaderMap,
    Path(id): Path<u64>,
    Json(body): Json<Value>,
) -> Response<Body> {
    if !authed(&s, &headers) {
        return error(StatusCode::UNAUTHORIZED, "authentication required");
    }
    let mut g = s.lock().unwrap();
    let row = g.tacticals.iter_mut().find(|t| t["id"] == id).unwrap();
    row["enabled"] = body["enabled"].clone();
    Json(row.clone()).into_response()
}

async fn get_prefs(State(s): State<Shared>, headers: HeaderMap, Path((kind, key)): Path<(String, String)>) -> Response<Body> {
    if !authed(&s, &headers) {
        return error(StatusCode::UNAUTHORIZED, "authentication required");
    }
    let mut p = s.lock().unwrap().prefs.clone();
    p["thread_kind"] = json!(kind);
    p["thread_key"] = json!(key);
    Json(p).into_response()
}

async fn put_prefs(
    State(s): State<Shared>,
    headers: HeaderMap,
    Path((kind, key)): Path<(String, String)>,
    Json(body): Json<Value>,
) -> Response<Body> {
    if !authed(&s, &headers) {
        return error(StatusCode::UNAUTHORIZED, "authentication required");
    }
    let mut g = s.lock().unwrap();
    g.prefs = json!({ "thread_kind": kind, "thread_key": key, "send_path": body["send_path"], "wait_for_ack": body["wait_for_ack"] });
    Json(g.prefs.clone()).into_response()
}

async fn start() -> (Shared, String) {
    let shared: Shared = Arc::new(Mutex::new(Graywolf {
        prefs: json!({ "send_path": "", "wait_for_ack": false }),
        tacticals: vec![json!({ "id": 1, "callsign": "NET", "enabled": false,
            "created_at": "2026-12-08T14:00:00Z", "updated_at": "2026-12-08T14:00:00Z" })],
        ..Graywolf::default()
    }));
    {
        let mut g = shared.lock().unwrap();
        g.messages = vec![
            message(1, 1, "dm", "W4TGA", "old"),
            message(2, 5, "dm", "W4TGA", "one"),
            message(3, 6, "tactical", "AMIGOS", "two"),
            message(4, 7, "dm", "ND1J", "three"),
            message(5, 8, "dm", "ND1J", "four"),
        ];
    }
    let app = Router::new()
        .route("/api/auth/login", post(login))
        .route("/api/messages", get(list).post(send))
        .route("/api/messages/events", get(events))
        .route("/api/messages/tactical", get(tacticals).post(add_tactical))
        .route("/api/messages/tactical/{id}", put(update_tactical))
        .route("/api/messages/conversations/{kind}/{key}/prefs", get(get_prefs).put(put_prefs))
        .with_state(shared.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (shared, address)
}

#[tokio::test]
async fn logs_in_once_and_again_after_the_session_is_gone() {
    let (g, address) = start().await;
    let client = Client::new(&address, "kk4oda", "secret").unwrap();
    let since = time::macros_free_datetime("2026-12-08T14:05:00Z");
    let first = client.inbox_since(since).await.unwrap();
    assert_eq!(first.iter().map(|m| m.id).collect::<Vec<_>>(), vec![2, 3, 4, 5], "all pages, nothing older");
    assert_eq!(g.lock().unwrap().logins, 1, "one login for three pages");
    // Graywolf restarted with a fresh session store: the old cookie now draws a 401.
    g.lock().unwrap().token = "rotated".into();
    let again = client.inbox_since(since).await.unwrap();
    assert_eq!(again.len(), 4);
    assert_eq!(g.lock().unwrap().logins, 2, "logged in again once");
}

#[tokio::test]
async fn a_wrong_password_says_so() {
    let (_g, address) = start().await;
    let client = Client::new(&address, "kk4oda", "wrong").unwrap();
    assert!(matches!(client.conversations().await, Err(Error::Login)));
}

#[tokio::test]
async fn nothing_listening_is_reported_as_unreachable() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let client = Client::new(&address, "kk4oda", "secret").unwrap();
    assert!(matches!(client.version().await, Err(Error::Unreachable { .. })));
    assert!(matches!(Client::new("127.0.0.1:8080", "a", "b"), Err(Error::Address(_))));
}

#[tokio::test]
async fn the_stream_gives_keepalives_and_events() {
    let (g, address) = start().await;
    let client = Client::new(&address, "kk4oda", "secret").unwrap();
    let mut stream = client.events().await.unwrap();
    assert_eq!(stream.next().await.unwrap(), Some(StreamItem::Alive), ": connected");
    let row = message(9, 40, "tactical", "AMIGOS", "net at 8");
    let frame = format!("event: message.received\ndata: {}\n\n", json!({ "id": 9, "kind": "created", "message": row }));
    let tx = g.lock().unwrap().stream.clone().unwrap();
    // Cut the frame in two, as TCP may.
    let (a, b) = frame.split_at(frame.len() / 2);
    tx.send(a.to_owned()).unwrap();
    tx.send(format!("{b}: keepalive\n\nevent: message.deleted\ndata: {{\"id\":9,\"kind\":\"deleted\"}}\n\n")).unwrap();
    let Some(StreamItem::Event(e)) = tokio::time::timeout(Duration::from_secs(5), stream.next()).await.unwrap().unwrap() else {
        panic!("expected an event");
    };
    assert!(e.is_arrival());
    let m = e.change.message.unwrap();
    assert_eq!((m.thread_kind.as_str(), m.thread_key.as_str(), m.text.as_str()), ("tactical", "AMIGOS", "net at 8"));
    assert_eq!(stream.next().await.unwrap(), Some(StreamItem::Alive));
    let Some(StreamItem::Event(d)) = stream.next().await.unwrap() else { panic!("expected the deletion") };
    assert_eq!((d.name.as_str(), d.change.message), ("message.deleted", None));
}

#[tokio::test]
async fn sends_and_reports_graywolfs_refusal_in_its_words() {
    let (g, address) = start().await;
    let client = Client::new(&address, "kk4oda", "secret").unwrap();
    let row = client.send_message("W4TGA", "73 and thanks").await.unwrap();
    assert_eq!((row.direction.as_str(), row.status.as_str()), ("out", "queued"));
    assert_eq!(g.lock().unwrap().sent, vec![json!({ "to": "W4TGA", "text": "73 and thanks" })]);
    let long = "x".repeat(68);
    match client.send_message("W4TGA", &long).await {
        Err(Error::Status { status: 400, message }) => assert_eq!(message, "message text exceeds 67 characters"),
        other => panic!("expected Graywolf's refusal, got {other:?}"),
    }
}

#[tokio::test]
async fn a_route_change_keeps_the_acknowledgement_setting() {
    let (g, address) = start().await;
    let client = Client::new(&address, "kk4oda", "secret").unwrap();
    let p = client.set_route("dm", "W4TGA", Route::IsOnly).await.unwrap();
    assert_eq!((p.send_path, p.wait_for_ack), (Route::IsOnly, false));
    assert_eq!(g.lock().unwrap().prefs["send_path"], "is_only");
    let p = client.set_route("dm", "W4TGA", Route::Default).await.unwrap();
    assert_eq!(p.send_path, Route::Default);
    assert_eq!(g.lock().unwrap().prefs["send_path"], "");
}

#[tokio::test]
async fn a_watched_group_is_added_or_enabled_in_graywolf() {
    let (g, address) = start().await;
    let client = Client::new(&address, "kk4oda", "secret").unwrap();
    let net = client.ensure_tactical("net").await.unwrap();
    assert!(net.enabled, "the disabled label was enabled");
    let amigos = client.ensure_tactical("amigos").await.unwrap();
    assert_eq!((amigos.callsign.as_str(), amigos.enabled), ("AMIGOS", true));
    assert_eq!(g.lock().unwrap().tacticals.len(), 2);
    let again = client.ensure_tactical("AMIGOS").await.unwrap();
    assert_eq!(again.id, amigos.id, "an enabled label is left alone");
    assert!(matches!(client.ensure_tactical("KK4ODA").await, Err(Error::Status { status: 400, .. })));
}

/// Parses an RFC 3339 time for the tests without the `macros` feature.
mod time {
    pub fn macros_free_datetime(s: &str) -> ::time::OffsetDateTime {
        ::time::OffsetDateTime::parse(s, &::time::format_description::well_known::Rfc3339).unwrap()
    }
}
