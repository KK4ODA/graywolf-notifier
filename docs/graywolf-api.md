# How the notifier uses Graywolf

The notifier talks to Graywolf APRS only through Graywolf's own REST API and its message event
stream. Graywolf keeps doing the APRS work: it decides which messages are for the station, sends
the acknowledgements, drops repeated copies, retries what it sends, and chooses RF or APRS-IS. The
notifier plays the alert and hands Graywolf the replies. It never keys the radio and never
acknowledges a message itself.

Everything below was read from the source of Graywolf 0.14.14 (commit `bde16a1`,
2026-10-30, <https://github.com/chrissnell/graywolf>). File references are to that tree. The
notifier has not yet been run against a live Graywolf.

## Login and session

Graywolf's desktop build takes a session cookie. `POST /api/auth/login` with
`{"username", "password"}` answers 200 and sets `graywolf_session`, valid for 7 days
(`pkg/webauth/handlers.go`). Any API request without a valid cookie gets 401 and
`{"error": "authentication required"}`. A bearer token exists only in the Android build
(`pkg/webauth/bearer.go`).

Graywolf marks the cookie `Secure` when it listens beyond loopback. A cookie jar then refuses to
send it back over plain HTTP, so the notifier keeps the cookie itself and sends it in a `Cookie`
header. On a 401 it logs in once more and repeats the request.

Graywolf listens on `127.0.0.1:8080` by default (`pkg/app/config.go`) and has no TLS listener.
The notifier runs on the same computer and needs nothing more.

## Endpoints used

| Request | Use |
|---|---|
| `POST /api/auth/login` | The session cookie |
| `GET /api/version` | Graywolf's version, shown in the header |
| `GET /api/station/config` | The station's callsign, the one direct messages are addressed to |
| `GET /api/messages/preferences` | The longest text the station sends (`max_message_text_override`, 0 means 67) |
| `GET /api/messages/events` | The event stream (below) |
| `GET /api/messages?folder=inbox&since=…&cursor=…&limit=500` | The inbox since a time, page by page |
| `GET /api/messages?folder=all&thread_kind=…&thread_key=…` | One conversation |
| `GET /api/messages/{id}` | One message, to see whether it was read; 404 once deleted |
| `POST /api/messages/{id}/read` | Marks a message read; Graywolf's unread badge clears too |
| `GET /api/messages/conversations?limit=500` | The conversation list with unread counts |
| `POST /api/messages` | Sends `{"to", "text"}`; answers 202 with the new row |
| `GET`, `PUT /api/messages/conversations/{kind}/{key}/prefs` | A conversation's route (`send_path`) and `wait_for_ack` |
| `GET`, `POST /api/messages/tactical`, `PUT /api/messages/tactical/{id}` | Group labels: list, add, enable |

## The event stream

`GET /api/messages/events` is a server-sent event stream (`pkg/webapi/messages.go`). It starts
with the comment `: connected` and sends `: keepalive` every 15 seconds. Each change is an
`event:` line with its name and one `data:` line with
`{"id", "kind": "created"|"updated"|"deleted", "message": {…}}`. The message is the whole row,
absent for a deletion. The names are `message.received`, `message.acked`, `message.rejected`,
`message.reply_ack_received`, `message.sent_rf`, `message.sent_is`, `message.failed`,
`message.deleted` and `message.updated` (`pkg/messages/event_hub.go`).

The stream carries no event ids and replays nothing after a reconnect. Graywolf also drops an
event for a subscriber whose buffer is full (`EventHub.Publish`). The notifier therefore reads
the inbox from where it last looked when the stream opens and once a minute after. It keeps the
ids it has seen, so a message that arrives both ways alerts once. A stream silent for 45
seconds counts as dead and is opened again.

No event announces an outbound message when it is created. The notifier takes the new row from
the `POST` answer; the events that follow report its progress.

## What Graywolf keeps as a message for the station

The router (`pkg/messages/router.go`, `classify`) keeps an incoming message only when one of
these holds:

- It is addressed to the station's own callsign. The match counts the SSID: a station set to
  KK4ODA-10 does not keep messages for KK4ODA-7. A bare base callsign matches.
- It is addressed to a group label (Graywolf calls it a tactical callsign) that is listed and
  enabled.

Everything else is dropped as "not for us", bulletins included. So a watched group has to be in
Graywolf's tactical list: the notifier adds it, or enables it, when it connects. Graywolf refuses a
label with the station's own base callsign, so another SSID of the operator's cannot be watched
this way. Messages that Graywolf does not keep can only be found by polling `GET /api/packets`,
which the notifier does not do.

Graywolf acknowledges direct messages itself and drops repeated copies for 5 minutes. A group
message is not acknowledged.

## How replies go out

A direct message is retried until it is acknowledged, up to `retry_max_attempts`. A message to a
group goes out once, with no acknowledgement (status `sent`). Text is limited to 67 characters
unless the operator raised the limit (68 to 200).

The route is chosen in this order (`pkg/messages/service.go`): a one-time override used only
inside Graywolf (Actions replies), then the conversation's `send_path` (`rf_only`, `is_only`,
`both`, or empty), then the station-wide `fallback_policy` (`is_fallback` by default: RF first,
APRS-IS when RF fails). The conversation's route is saved on each message, so retries go the same
way. The notifier's **Send by** list reads and sets that `send_path`, which Graywolf's own
conversation menu also shows.

`SendRequest` has a `prefer_is` field, but no code in 0.14.14 reads it. The notifier does not
send it.

Sending by APRS-IS needs Graywolf's iGate set up with a real passcode. With `-1` the send fails
with "igate passcode is read-only".

## Ways in that the notifier does not use

| Way in | Reason |
|---|---|
| KISS TCP or AGWPE | Raw RF frames: every retry copy arrives, nothing tells which are for the station, and a reply sent this way skips Graywolf's acknowledgement handling and its message history. APRS-IS traffic was not checked. |
| Actions (webhooks) | They fire only for messages that start with `@@<otp>#<action>`. |
| A login of its own to APRS-IS | No RF, and a second login under the station's callsign. |

## Changes in Graywolf that would simplify this

- A per-message route in `POST /api/messages`, or `prefer_is` honoured.
- An API token for desktop installs, in place of a password stored for a session cookie.
- Event ids and replay from `Last-Event-ID` on the stream, in place of reading the inbox again.

None of them is needed for the notifier to work.
