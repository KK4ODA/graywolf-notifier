//! The HTTP side: login, the requests the notifier makes, and the event stream.
//!
//! Graywolf's desktop build takes a session cookie, `graywolf_session`, from
//! `POST /api/auth/login`, and answers 401 when it has expired (seven days) or Graywolf has
//! restarted with a fresh database. The client keeps the cookie itself and sends it by hand: a
//! cookie jar would refuse it over plain HTTP once Graywolf marks it `Secure`, which it does when
//! it listens beyond loopback. On a 401 it logs in again once and repeats the request.

use std::time::Duration;

use futures_util::StreamExt;
use reqwest::header::{COOKIE, SET_COOKIE};
use reqwest::{Method, RequestBuilder, Response, StatusCode};
use serde::Serialize;
use serde::de::DeserializeOwned;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use tokio::sync::Mutex;
use url::Url;

use crate::sse::{SseItem, SseParser};
use crate::types::{
    Conversation, ConversationPrefs, ConversationPrefsRequest, Message, MessageChange,
    MessageEvent, MessageList, MessagePreferences, Route, SendRequest, StationConfig, Tactical,
    TacticalRequest, Version,
};

const SESSION_COOKIE: &str = "graywolf_session";

/// What went wrong talking to Graywolf, in words an operator can act on.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The address in the settings is not a usable URL.
    #[error("the Graywolf address {0:?} is not a web address (for example http://127.0.0.1:8080)")]
    Address(String),
    /// Graywolf did not answer at all.
    #[error("Graywolf does not answer at {address}: {reason}")]
    Unreachable {
        /// Where it was asked.
        address: String,
        /// What the network said.
        reason: String,
    },
    /// Graywolf refused the username or the password.
    #[error("Graywolf refused the username or password")]
    Login,
    /// Graywolf answered with an error.
    #[error("Graywolf answered {status}: {message}")]
    Status {
        /// The HTTP status.
        status: u16,
        /// Graywolf's own words, from its `{"error": …}` body when it sent one.
        message: String,
    },
    /// Graywolf answered something this client cannot read.
    #[error("Graywolf's answer could not be read: {0}")]
    Decode(String),
}

/// Talks to one Graywolf as one user.
#[derive(Debug)]
pub struct Client {
    base: Url,
    http: reqwest::Client,
    username: String,
    password: String,
    session: Mutex<Option<String>>,
}

impl Client {
    /// A client for Graywolf at `address` (such as `http://127.0.0.1:8080`). Nothing is sent
    /// until the first request.
    ///
    /// # Errors
    /// [`Error::Address`] when `address` is not an http or https URL.
    pub fn new(address: &str, username: &str, password: &str) -> Result<Self, Error> {
        let trimmed = address.trim().trim_end_matches('/');
        let base = Url::parse(&format!("{trimmed}/")).map_err(|_| Error::Address(address.into()))?;
        if !matches!(base.scheme(), "http" | "https") || base.host().is_none() {
            return Err(Error::Address(address.into()));
        }
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .build()
            .map_err(|e| Error::Decode(e.to_string()))?;
        Ok(Self {
            base,
            http,
            username: username.to_owned(),
            password: password.to_owned(),
            session: Mutex::new(None),
        })
    }

    /// The address this client talks to.
    #[must_use]
    pub fn address(&self) -> &str {
        self.base.as_str()
    }

    fn url(&self, path: &str) -> Url {
        // Paths are this module's own constants and escaped keys, so joining cannot fail.
        self.base.join(path.trim_start_matches('/')).unwrap_or_else(|_| self.base.clone())
    }

    fn unreachable(&self, e: &reqwest::Error) -> Error {
        let mut reason = e.to_string();
        let mut source = std::error::Error::source(e);
        while let Some(s) = source {
            reason = s.to_string();
            source = s.source();
        }
        Error::Unreachable { address: self.base.to_string(), reason }
    }

    /// Logs in and keeps the session cookie.
    ///
    /// # Errors
    /// [`Error::Login`] when Graywolf refuses the username or password.
    pub async fn login(&self) -> Result<(), Error> {
        let body = serde_json::json!({ "username": self.username, "password": self.password });
        let response = self
            .http
            .post(self.url("/api/auth/login"))
            .timeout(Duration::from_secs(15))
            .json(&body)
            .send()
            .await
            .map_err(|e| self.unreachable(&e))?;
        if response.status() == StatusCode::UNAUTHORIZED {
            return Err(Error::Login);
        }
        let response = checked(response).await?;
        let cookie = response
            .headers()
            .get_all(SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .find_map(|v| {
                let pair = v.split(';').next()?.trim();
                let (name, value) = pair.split_once('=')?;
                (name == SESSION_COOKIE && !value.is_empty()).then(|| value.to_owned())
            })
            .ok_or_else(|| Error::Decode("the login answer set no session cookie".into()))?;
        *self.session.lock().await = Some(cookie);
        Ok(())
    }

    async fn cookie(&self) -> Result<String, Error> {
        if let Some(c) = self.session.lock().await.clone() {
            return Ok(c);
        }
        self.login().await?;
        self.session.lock().await.clone().ok_or(Error::Login)
    }

    /// Sends a request with the session, logging in first or again as needed.
    async fn send(
        &self,
        build: impl Fn() -> RequestBuilder,
    ) -> Result<Response, Error> {
        for attempt in 0..2 {
            let cookie = self.cookie().await?;
            let response = build()
                .header(COOKIE, format!("{SESSION_COOKIE}={cookie}"))
                .send()
                .await
                .map_err(|e| self.unreachable(&e))?;
            if response.status() == StatusCode::UNAUTHORIZED && attempt == 0 {
                *self.session.lock().await = None;
                continue;
            }
            return checked(response).await;
        }
        Err(Error::Login)
    }

    async fn get<T: DeserializeOwned>(&self, path: &str, query: &[(&str, String)]) -> Result<T, Error> {
        let url = self.url(path);
        let response = self
            .send(|| self.http.get(url.clone()).query(query).timeout(Duration::from_secs(15)))
            .await?;
        decode(response).await
    }

    async fn call<B: Serialize + Sync, T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: &B,
    ) -> Result<T, Error> {
        let url = self.url(path);
        let response = self
            .send(|| {
                self.http.request(method.clone(), url.clone()).json(body).timeout(Duration::from_secs(15))
            })
            .await?;
        decode(response).await
    }

    /// Graywolf's version.
    ///
    /// # Errors
    /// Any [`Error`].
    pub async fn version(&self) -> Result<Version, Error> {
        self.get("/api/version", &[]).await
    }

    /// The station's callsign.
    ///
    /// # Errors
    /// Any [`Error`].
    pub async fn station(&self) -> Result<StationConfig, Error> {
        self.get("/api/station/config", &[]).await
    }

    /// The station-wide message settings: the longest text it sends, and its RF/APRS-IS policy.
    ///
    /// # Errors
    /// Any [`Error`].
    pub async fn message_preferences(&self) -> Result<MessagePreferences, Error> {
        self.get("/api/messages/preferences", &[]).await
    }

    /// Graywolf's conversations, newest first.
    ///
    /// # Errors
    /// Any [`Error`].
    pub async fn conversations(&self) -> Result<Vec<Conversation>, Error> {
        self.get("/api/messages/conversations", &[("limit", "500".into())]).await
    }

    /// The last `limit` messages of one conversation (`dm` and a callsign, or `tactical` and a
    /// label), oldest first.
    ///
    /// # Errors
    /// Any [`Error`].
    pub async fn thread(&self, kind: &str, key: &str, limit: u32) -> Result<Vec<Message>, Error> {
        let query = [
            ("folder", "all".to_owned()),
            ("thread_kind", kind.to_owned()),
            ("thread_key", key.to_owned()),
            ("limit", limit.clamp(1, 500).to_string()),
        ];
        let list: MessageList = self.get("/api/messages", &query).await?;
        let mut messages = messages_of(list.changes);
        messages.sort_by_key(|m| (m.created_at, m.id));
        Ok(messages)
    }

    /// Every received message stored at or after `since`, oldest first, following Graywolf's
    /// pages.
    ///
    /// # Errors
    /// Any [`Error`].
    pub async fn inbox_since(&self, since: OffsetDateTime) -> Result<Vec<Message>, Error> {
        let since = since.format(&Rfc3339).map_err(|e| Error::Decode(e.to_string()))?;
        let mut out = Vec::new();
        let mut cursor = String::new();
        // A bound on pages, so a server that keeps handing back a cursor cannot hold the
        // notifier here: 40 pages of 500 is more than any station's backlog.
        for _ in 0..40 {
            let mut query = vec![
                ("folder", "inbox".to_owned()),
                ("since", since.clone()),
                ("limit", "500".to_owned()),
            ];
            if !cursor.is_empty() {
                query.push(("cursor", cursor.clone()));
            }
            let list: MessageList = self.get("/api/messages", &query).await?;
            let done = list.cursor.is_empty() || list.changes.is_empty();
            cursor = list.cursor;
            out.extend(messages_of(list.changes));
            if done {
                break;
            }
        }
        out.sort_by_key(|m| (m.created_at, m.id));
        out.dedup_by_key(|m| m.id);
        Ok(out)
    }

    /// Sends a message to a callsign or a group label. Graywolf answers at once with the new
    /// row; whether it went out by RF or APRS-IS, and whether it was acknowledged, arrives
    /// later on the event stream.
    ///
    /// # Errors
    /// Any [`Error`]; Graywolf's 400 says why it refused (too long, no station callsign, …).
    pub async fn send_message(&self, to: &str, text: &str) -> Result<Message, Error> {
        let body = SendRequest { to: to.to_owned(), text: text.to_owned() };
        self.call(Method::POST, "/api/messages", &body).await
    }

    /// One message as it stands now; `None` once it has been deleted.
    ///
    /// # Errors
    /// Any [`Error`] but a 404.
    pub async fn message(&self, id: u64) -> Result<Option<Message>, Error> {
        match self.get(&format!("/api/messages/{id}"), &[]).await {
            Ok(m) => Ok(Some(m)),
            Err(Error::Status { status: 404, .. }) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Marks a message read in Graywolf, which clears its unread badge there too.
    ///
    /// # Errors
    /// Any [`Error`].
    pub async fn mark_read(&self, id: u64) -> Result<(), Error> {
        let url = self.url(&format!("/api/messages/{id}/read"));
        self.send(|| self.http.post(url.clone()).timeout(Duration::from_secs(15))).await?;
        Ok(())
    }

    /// A conversation's own settings: its route and whether it waits for acknowledgements.
    ///
    /// # Errors
    /// Any [`Error`].
    pub async fn conversation_prefs(&self, kind: &str, key: &str) -> Result<ConversationPrefs, Error> {
        self.get(&prefs_path(kind, key), &[]).await
    }

    /// Sets how one conversation's messages go out, keeping its acknowledgement setting.
    /// Graywolf keeps it and its own web UI shows the same choice.
    ///
    /// # Errors
    /// Any [`Error`].
    pub async fn set_route(&self, kind: &str, key: &str, route: Route) -> Result<ConversationPrefs, Error> {
        let current = self.conversation_prefs(kind, key).await?;
        let body = ConversationPrefsRequest { send_path: route, wait_for_ack: current.wait_for_ack };
        self.call(Method::PUT, &prefs_path(kind, key), &body).await
    }

    /// Graywolf's group labels.
    ///
    /// # Errors
    /// Any [`Error`].
    pub async fn tacticals(&self) -> Result<Vec<Tactical>, Error> {
        self.get("/api/messages/tactical", &[]).await
    }

    /// Makes sure Graywolf files messages to `label`: adds it, or enables it if it is listed
    /// but disabled. Returns the label as Graywolf holds it.
    ///
    /// # Errors
    /// Any [`Error`]; Graywolf refuses a label with the station's own base callsign.
    pub async fn ensure_tactical(&self, label: &str) -> Result<Tactical, Error> {
        let listed = self.tacticals().await?;
        if let Some(t) = listed.iter().find(|t| t.callsign.eq_ignore_ascii_case(label)) {
            if t.enabled {
                return Ok(t.clone());
            }
            let body = TacticalRequest { callsign: t.callsign.clone(), alias: t.alias.clone(), enabled: true };
            return self.call(Method::PUT, &format!("/api/messages/tactical/{}", t.id), &body).await;
        }
        let body = TacticalRequest { callsign: label.to_ascii_uppercase(), alias: None, enabled: true };
        self.call(Method::POST, "/api/messages/tactical", &body).await
    }

    /// Opens the message event stream.
    ///
    /// # Errors
    /// Any [`Error`] opening it.
    pub async fn events(&self) -> Result<EventStream, Error> {
        let url = self.url("/api/messages/events");
        // No overall timeout: the stream stays open for hours. The caller watches its keepalives.
        let response = self
            .send(|| self.http.get(url.clone()).header("Accept", "text/event-stream"))
            .await?;
        Ok(EventStream {
            body: Box::pin(response.bytes_stream()),
            parser: SseParser::new(),
            pending: std::collections::VecDeque::new(),
        })
    }
}

fn prefs_path(kind: &str, key: &str) -> String {
    let kind: String = url::form_urlencoded::byte_serialize(kind.as_bytes()).collect();
    let key: String = url::form_urlencoded::byte_serialize(key.as_bytes()).collect();
    format!("/api/messages/conversations/{kind}/{key}/prefs")
}

fn messages_of(changes: Vec<MessageChange>) -> Vec<Message> {
    changes.into_iter().filter_map(|c| c.message).collect()
}

async fn checked(response: Response) -> Result<Response, Error> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let text = response.text().await.unwrap_or_default();
    let message = serde_json::from_str::<serde_json::Value>(&text)
        .ok()
        .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(str::to_owned))
        .unwrap_or_else(|| text.trim().chars().take(200).collect());
    Err(Error::Status { status: status.as_u16(), message })
}

async fn decode<T: DeserializeOwned>(response: Response) -> Result<T, Error> {
    let bytes = response.bytes().await.map_err(|e| Error::Decode(e.to_string()))?;
    serde_json::from_slice(&bytes).map_err(|e| Error::Decode(e.to_string()))
}

/// What the stream gave next.
#[derive(Debug, Clone, PartialEq)]
pub enum StreamItem {
    /// A comment: the connection is alive.
    Alive,
    /// A change to a message.
    Event(Box<MessageEvent>),
}

type Body = std::pin::Pin<Box<dyn futures_util::Stream<Item = reqwest::Result<bytes::Bytes>> + Send>>;

/// The open message stream. Graywolf sends a comment every 15 seconds, so a caller that hears
/// nothing for much longer should drop it and open another.
pub struct EventStream {
    body: Body,
    parser: SseParser,
    pending: std::collections::VecDeque<StreamItem>,
}

impl std::fmt::Debug for EventStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EventStream").field("pending", &self.pending.len()).finish_non_exhaustive()
    }
}

impl EventStream {
    /// The next comment or event; `None` when Graywolf closed the stream.
    ///
    /// # Errors
    /// [`Error::Unreachable`] when the connection broke. An event whose data cannot be read is
    /// skipped, so one odd event from a later Graywolf does not end the stream.
    pub async fn next(&mut self) -> Result<Option<StreamItem>, Error> {
        loop {
            if let Some(item) = self.pending.pop_front() {
                return Ok(Some(item));
            }
            let Some(chunk) = self.body.next().await else {
                return Ok(None);
            };
            let chunk = chunk.map_err(|e| Error::Unreachable {
                address: "the message stream".into(),
                reason: e.to_string(),
            })?;
            for item in self.parser.feed(&chunk) {
                match item {
                    SseItem::Comment(_) => self.pending.push_back(StreamItem::Alive),
                    SseItem::Event { name, data } => {
                        if let Ok(change) = serde_json::from_str::<MessageChange>(&data) {
                            self.pending.push_back(StreamItem::Event(Box::new(MessageEvent { name, change })));
                        } else {
                            self.pending.push_back(StreamItem::Alive);
                        }
                    }
                }
            }
        }
    }
}
