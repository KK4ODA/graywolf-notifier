//! The shapes Graywolf's REST API sends and takes, as its own DTOs define them
//! (`pkg/webapi/dto/messages.go` in Graywolf 0.14.14). Fields Graywolf leaves out when empty
//! (`omitempty`) are optional here, so an older or newer Graywolf that drops or adds a field
//! still parses.

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

/// One message row, inbound or outbound.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Message {
    /// Graywolf's row id.
    pub id: u64,
    /// `in` or `out`.
    pub direction: String,
    /// Derived by Graywolf: `received`, `queued`, `tx_submitted`, `sent_rf`, `sent_is`,
    /// `awaiting_ack`, `acked`, `rejected`, `timeout`, `sent` (a group message), `failed`.
    #[serde(default)]
    pub status: String,
    /// The station's callsign when the row was made.
    #[serde(default)]
    pub our_call: String,
    /// The other station of a direct conversation.
    #[serde(default)]
    pub peer_call: String,
    /// Who sent it.
    #[serde(default)]
    pub from_call: String,
    /// Who it was addressed to: the station, another station, or a group label.
    #[serde(default)]
    pub to_call: String,
    /// The message text.
    #[serde(default)]
    pub text: String,
    /// The APRS message number, when it had one.
    #[serde(default)]
    pub msg_id: Option<String>,
    /// When Graywolf stored the row.
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    /// When an inbound message arrived.
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub received_at: Option<OffsetDateTime>,
    /// When an outbound message last went out.
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub sent_at: Option<OffsetDateTime>,
    /// When an outbound message was acknowledged.
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub acked_at: Option<OffsetDateTime>,
    /// `rf` or `is`: how an inbound message reached the station.
    #[serde(default)]
    pub source: Option<String>,
    /// The digipeater path it came by, when heard on RF.
    #[serde(default)]
    pub path: Option<String>,
    /// Whether Graywolf still counts it unread.
    #[serde(default)]
    pub unread: bool,
    /// How many times an outbound message has gone out.
    #[serde(default)]
    pub attempts: u32,
    /// Why an outbound message failed.
    #[serde(default)]
    pub failure_reason: Option<String>,
    /// An acknowledgement, not a message.
    #[serde(default)]
    pub is_ack: bool,
    /// A bulletin (`BLN…`).
    #[serde(default)]
    pub is_bulletin: bool,
    /// `dm` or `tactical`.
    #[serde(default)]
    pub thread_kind: String,
    /// The other station's callsign for `dm`, the group label for `tactical`.
    #[serde(default)]
    pub thread_key: String,
    /// `text` or `invite` (an invitation to a Graywolf group).
    #[serde(default)]
    pub kind: String,
}

/// One entry of a message list or one event of the stream. `kind` is `created`, `updated`
/// or `deleted`; a deletion carries no message.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MessageChange {
    /// The message's row id.
    pub id: u64,
    /// `created`, `updated` or `deleted`.
    pub kind: String,
    /// The row as it stands now, absent for a deletion.
    #[serde(default)]
    pub message: Option<Message>,
}

/// The answer to `GET /api/messages`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct MessageList {
    /// Pass back to get the next page; empty when there is none.
    #[serde(default)]
    pub cursor: String,
    /// The messages, each wrapped as a change.
    #[serde(default)]
    pub changes: Vec<MessageChange>,
}

/// One conversation in Graywolf's list.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Conversation {
    /// `dm` or `tactical`.
    pub thread_kind: String,
    /// The other station's callsign, or the group label.
    pub thread_key: String,
    /// A group's display name.
    #[serde(default)]
    pub alias: Option<String>,
    /// When the last message came or went.
    #[serde(with = "time::serde::rfc3339")]
    pub last_at: OffsetDateTime,
    /// The start of the last message.
    #[serde(default)]
    pub last_snippet: String,
    /// Who sent the last message.
    #[serde(default)]
    pub last_sender_call: String,
    /// Unread messages in it.
    #[serde(default)]
    pub unread_count: u32,
    /// All messages in it.
    #[serde(default)]
    pub total_count: u32,
    /// Stations heard in a group.
    #[serde(default)]
    pub participant_count: Option<u32>,
    /// Archived in Graywolf's web UI.
    #[serde(default)]
    pub archived: bool,
}

/// A group label (Graywolf calls it a tactical callsign). Graywolf keeps a message to a group
/// only while its label is listed here and enabled.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tactical {
    /// Graywolf's row id.
    pub id: u32,
    /// The label, such as `AMIGOS`.
    pub callsign: String,
    /// A display name.
    #[serde(default)]
    pub alias: Option<String>,
    /// Whether Graywolf files messages to it.
    pub enabled: bool,
}

/// What `POST` and `PUT /api/messages/tactical` take.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TacticalRequest {
    /// The label.
    pub callsign: String,
    /// A display name; left out when empty.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
    /// Whether Graywolf files messages to it.
    pub enabled: bool,
}

/// How Graywolf sends in one conversation: its `send_path` setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Route {
    /// The station-wide setting (Graywolf's default is RF first, APRS-IS when RF fails).
    #[serde(rename = "")]
    Default,
    /// RF only.
    #[serde(rename = "rf_only")]
    RfOnly,
    /// APRS-IS only.
    #[serde(rename = "is_only")]
    IsOnly,
    /// RF and APRS-IS both.
    #[serde(rename = "both")]
    Both,
}

/// A conversation's own settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConversationPrefs {
    /// `dm` or `tactical`.
    #[serde(default)]
    pub thread_kind: String,
    /// The other station's callsign, or the group label.
    #[serde(default)]
    pub thread_key: String,
    /// How messages in it go out.
    pub send_path: Route,
    /// False for a station that never acknowledges: messages go once, without retries.
    pub wait_for_ack: bool,
}

/// What `PUT /api/messages/conversations/{kind}/{key}/prefs` takes.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ConversationPrefsRequest {
    /// How messages in the conversation go out.
    pub send_path: Route,
    /// Whether direct messages wait for an acknowledgement and are retried.
    pub wait_for_ack: bool,
}

/// The station-wide message settings that matter here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MessagePreferences {
    /// `rf_only`, `is_fallback`, `is_only` or `both`.
    #[serde(default)]
    pub fallback_policy: String,
    /// The longest text the station sends: 0 means APRS's 67 characters.
    #[serde(default)]
    pub max_message_text_override: u32,
}

impl MessagePreferences {
    /// The longest message text the station will send.
    #[must_use]
    pub fn max_text(&self) -> u32 {
        if self.max_message_text_override == 0 {
            crate::MAX_MESSAGE_TEXT
        } else {
            self.max_message_text_override
        }
    }
}

/// What `POST /api/messages` takes. Graywolf decides from the addressee whether it is a direct
/// message or a group message.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SendRequest {
    /// A callsign or a group label.
    pub to: String,
    /// The text.
    pub text: String,
}

/// `GET /api/station/config`: the station's callsign, the one direct messages are addressed to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StationConfig {
    /// Such as `KK4ODA-10`; empty until the operator sets it.
    #[serde(default)]
    pub callsign: String,
}

/// `GET /api/version`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Version {
    /// Such as `0.14.14`.
    #[serde(default)]
    pub version: String,
    /// The build's commit.
    #[serde(default)]
    pub commit: String,
}

/// One event of the message stream: its name, such as `message.received`, and the change.
#[derive(Debug, Clone, PartialEq)]
pub struct MessageEvent {
    /// `message.received`, `message.sent_rf`, `message.sent_is`, `message.acked`,
    /// `message.rejected`, `message.failed`, `message.updated`, `message.deleted`,
    /// `message.reply_ack_received`, or a name a later Graywolf adds.
    pub name: String,
    /// The message as it stands now.
    pub change: MessageChange,
}

impl MessageEvent {
    /// A message that has just arrived.
    #[must_use]
    pub fn is_arrival(&self) -> bool {
        self.name == "message.received"
    }
}
