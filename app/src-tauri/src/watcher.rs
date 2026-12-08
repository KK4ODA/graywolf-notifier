//! The watch loop: keeps Graywolf's message stream open and sounds the alert.
//!
//! Graywolf's stream carries no event ids and replays nothing, and it drops events for a
//! subscriber that falls behind. So the loop also reads the inbox from where it last looked:
//! when the stream opens (what came while the notifier was closed or disconnected) and once a
//! minute after (what a dropped event would have said). [`gw_client::Seen`] makes each message
//! alert once whichever way it came.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gw_client::{Client, Error, Message, MessageEvent, StreamItem};
use tauri::{AppHandle, Emitter, Manager};
use time::OffsetDateTime;

use crate::log;
use crate::settings::{self, Settings};
use crate::state::{App, announce, bring_forward, lock, set_status};

/// Graywolf writes a keepalive every 15 s; three missed means the connection is dead.
const SILENCE: Duration = Duration::from_secs(45);
/// How often the inbox is read to catch what a dropped event would have said.
const RECONCILE: Duration = Duration::from_secs(60);
/// How far back of the last look the inbox is read: a message stored in the same second as
/// the last read must not slip between. [`gw_client::Seen`] keeps the overlap from alerting.
const OVERLAP: time::Duration = time::Duration::minutes(1);

/// Runs for the life of the program.
pub async fn run(app: AppHandle) {
    let state = app.state::<App>();
    let mut restart = state.restart.subscribe();
    let mut failures: u32 = 0;
    loop {
        restart.borrow_and_update();
        let settings = state.settings();
        if !settings.configured() {
            *state.client.write().await = None;
            set_status(&app, |s| {
                s.state = "unconfigured".into();
                s.message = "Enter Graywolf's address, username and password in Settings.".into();
            });
            let _ = restart.changed().await;
            continue;
        }
        let client = match Client::new(&settings.address, &settings.username, &settings::password(&settings)) {
            Ok(c) => Arc::new(c),
            Err(e) => {
                set_status(&app, |s| {
                    s.state = "error".into();
                    s.message = e.to_string();
                });
                let _ = restart.changed().await;
                continue;
            }
        };
        *state.client.write().await = Some(client.clone());
        set_status(&app, |s| {
            s.state = "connecting".into();
            s.message = format!("Connecting to Graywolf at {}", settings.address);
        });

        let mut connected = false;
        let ended = tokio::select! {
            e = session(&app, &client, &settings, &mut connected) => Some(e),
            _ = restart.changed() => None,
        };
        let Some(error) = ended else {
            failures = 0;
            continue;
        };
        failures = if connected { 1 } else { failures + 1 };
        // A refused password will not start working by itself: wait for new settings, but look
        // again every five minutes in case Graywolf's user was being set up.
        let wait = if matches!(error, Error::Login) {
            Duration::from_secs(300)
        } else {
            Duration::from_secs(2u64.saturating_pow(failures.min(5)).min(30))
        };
        log::line(&format!("connection: {error}; again in {} s", wait.as_secs()));
        set_status(&app, |s| {
            s.state = "error".into();
            s.message = format!("{error}. Trying again in {} s.", wait.as_secs());
        });
        tokio::select! {
            () = tokio::time::sleep(wait) => {}
            _ = restart.changed() => failures = 0,
        }
    }
}

/// One connection, from login to the stream's end. Returns why it ended.
async fn session(app: &AppHandle, client: &Client, settings: &Settings, connected: &mut bool) -> Error {
    match session_inner(app, client, settings, connected).await {
        Ok(never) => match never {},
        Err(e) => e,
    }
}

enum Never {}

async fn session_inner(
    app: &AppHandle,
    client: &Client,
    settings: &Settings,
    connected: &mut bool,
) -> Result<Never, Error> {
    let version = client.version().await?;
    let station = client.station().await.map(|s| s.callsign).unwrap_or_default();
    let max_text = client
        .message_preferences()
        .await
        .map_or(gw_client::MAX_MESSAGE_TEXT, |p| p.max_text());
    // Graywolf files a message to a group only while the group's label is listed and enabled.
    let mut group_errors = Vec::new();
    for group in &settings.groups {
        if let Err(e) = client.ensure_tactical(group).await {
            log::line(&format!("group {group}: {e}"));
            group_errors.push(format!("{group}: {e}"));
        }
    }
    // The stream opens before the inbox is read, so nothing falls between the two.
    let mut stream = client.events().await?;
    *connected = true;
    log::line(&format!("connected to Graywolf {} at {} as {}", version.version, client.address(), settings.username));
    set_status(app, |s| {
        s.state = "connected".into();
        s.message = if station.is_empty() {
            format!("Connected to Graywolf {}", version.version)
        } else {
            format!("Connected to Graywolf {} as {station}", version.version)
        };
        s.graywolf.clone_from(&version.version);
        s.station.clone_from(&station);
        s.max_text = max_text;
        s.group_errors.clone_from(&group_errors);
    });
    catch_up(app, client, settings).await?;
    let _ = app.emit("gw-refresh", ());

    let mut reconcile = tokio::time::interval(RECONCILE);
    reconcile.tick().await;
    // Every 5 s, so a 30 s repeat comes 30 to 35 s after the last sound.
    let mut repeat = tokio::time::interval(Duration::from_secs(5));
    loop {
        tokio::select! {
            item = tokio::time::timeout(SILENCE, stream.next()) => match item {
                Err(_) => return Err(Error::Unreachable {
                    address: client.address().to_owned(),
                    reason: format!("the message stream was silent for {} s", SILENCE.as_secs()),
                }),
                Ok(Err(e)) => return Err(e),
                Ok(Ok(None)) => return Err(Error::Unreachable {
                    address: client.address().to_owned(),
                    reason: "Graywolf closed the message stream".into(),
                }),
                Ok(Ok(Some(StreamItem::Alive))) => {}
                Ok(Ok(Some(StreamItem::Event(e)))) => event(app, settings, &e),
            },
            _ = reconcile.tick() => {
                catch_up(app, client, settings).await?;
                check_pending(app, client).await?;
            }
            _ = repeat.tick() => repeat_sound(app, settings),
        }
    }
}

/// Reads the inbox from where the notifier last looked, and alerts what it has not seen.
async fn catch_up(app: &AppHandle, client: &Client, settings: &Settings) -> Result<(), Error> {
    let state = app.state::<App>();
    let since = lock(&state.memory).seen_until;
    let Some(since) = since else {
        // The first run: what is in the inbox already is not news.
        lock(&state.memory).seen_until = Some(OffsetDateTime::now_utc());
        state.save_memory();
        return Ok(());
    };
    let messages = client.inbox_since(since - OVERLAP).await?;
    let rules = settings.rules();
    let mut fresh = Vec::new();
    let mut newest = since;
    {
        let mut alerts = lock(&state.alerts);
        for m in messages {
            newest = newest.max(m.created_at);
            if alerts.seen.first(m.id) && m.unread && rules.alerts_for(&m) {
                fresh.push(m);
            }
        }
    }
    advance(app, newest);
    alert(app, settings, &fresh);
    Ok(())
}

/// Moves the point the inbox is read from.
fn advance(app: &AppHandle, to: OffsetDateTime) {
    let state = app.state::<App>();
    let moved = {
        let mut memory = lock(&state.memory);
        if memory.seen_until.is_none_or(|s| to > s) {
            memory.seen_until = Some(to);
            true
        } else {
            false
        }
    };
    if moved {
        state.save_memory();
    }
}

/// One event of the stream.
fn event(app: &AppHandle, settings: &Settings, e: &MessageEvent) {
    let state = app.state::<App>();
    let _ = app.emit(
        "gw-change",
        serde_json::json!({ "name": e.name, "id": e.change.id, "kind": e.change.kind, "message": e.change.message }),
    );
    let read = match &e.change.message {
        Some(m) if e.is_arrival() => {
            advance(app, m.created_at);
            let first = lock(&state.alerts).seen.first(m.id);
            if first && m.unread && settings.rules().alerts_for(m) {
                alert(app, settings, std::slice::from_ref(m));
            }
            false
        }
        Some(m) => !m.unread,
        None => true, // deleted
    };
    if read && lock(&state.alerts).pending.remove(&e.change.id).is_some() {
        announce(app);
    }
}

/// Asks Graywolf about the alerted messages still counted unread, in case the event that said
/// they were read was dropped.
async fn check_pending(app: &AppHandle, client: &Client) -> Result<(), Error> {
    let state = app.state::<App>();
    let ids: Vec<u64> = lock(&state.alerts).pending.keys().copied().collect();
    let mut changed = false;
    for id in ids {
        let still_unread = client.message(id).await?.is_some_and(|m| m.unread);
        if !still_unread {
            lock(&state.alerts).pending.remove(&id);
            changed = true;
        }
    }
    if changed {
        announce(app);
    }
    Ok(())
}

/// The sound again (only the sound: a message is read aloud once), when the operator asked for
/// repeats and an alerted message is unread.
fn repeat_sound(app: &AppHandle, settings: &Settings) {
    if settings.repeat_seconds == 0 {
        return;
    }
    let state = app.state::<App>();
    let due = {
        let alerts = lock(&state.alerts);
        let every = Duration::from_secs(u64::from(settings.repeat_seconds));
        !alerts.pending.is_empty() && alerts.last_sound.is_none_or(|t| t.elapsed() >= every)
    };
    if due {
        state.sound(settings);
    }
}

/// Sounds, shows and counts new messages.
fn alert(app: &AppHandle, settings: &Settings, fresh: &[Message]) {
    if fresh.is_empty() {
        return;
    }
    let state = app.state::<App>();
    {
        let mut alerts = lock(&state.alerts);
        for m in fresh {
            alerts.pending.insert(m.id, (m.thread_kind.clone(), m.thread_key.clone()));
        }
    }
    for m in fresh {
        log::line(&format!(
            "alert: message {} from {} to {} by {}",
            m.id,
            m.from_call,
            m.to_call,
            m.source.as_deref().unwrap_or("?")
        ));
    }
    // Muted is quiet everywhere: no sound, no reading aloud here or on the speaker.
    if state.sound(settings) {
        state.read_aloud(settings, fresh);
    }
    if settings.toasts {
        let (title, body) = toast_text(fresh);
        use tauri_plugin_notification::NotificationExt;
        if let Err(e) = app.notification().builder().title(title).body(body).show() {
            log::line(&format!("toast: {e}"));
        }
    }
    // The page opens the conversation first, so the window comes up showing it.
    let _ = app.emit("gw-alert", fresh);
    if let Some(window) = app.get_webview_window("main") {
        if settings.bring_to_front {
            bring_forward(&window);
        } else if !window.is_focused().unwrap_or(false) {
            let _ = window.request_user_attention(Some(tauri::UserAttentionType::Informational));
        }
    }
    announce(app);
}

/// The toast's title and text: one message as it is, several as a count and their first lines.
fn toast_text(fresh: &[Message]) -> (String, String) {
    let who = |m: &Message| {
        if m.thread_kind == "tactical" {
            format!("{} to {}", m.from_call, m.thread_key)
        } else {
            m.from_call.clone()
        }
    };
    match fresh {
        [m] => (who(m), m.text.clone()),
        _ => {
            let lines: Vec<String> = fresh.iter().take(3).map(|m| format!("{}: {}", who(m), m.text)).collect();
            (format!("{} new APRS messages", fresh.len()), lines.join("\n"))
        }
    }
}

/// Mutes the sound for a while; 0 unmutes.
pub fn mute(app: &AppHandle, minutes: u32) {
    let state = app.state::<App>();
    lock(&state.alerts).muted_until =
        (minutes > 0).then(|| Instant::now() + Duration::from_secs(u64::from(minutes) * 60));
    announce(app);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(id: u64, kind: &str, key: &str, from: &str, text: &str) -> Message {
        serde_json::from_value(serde_json::json!({
            "id": id, "direction": "in", "created_at": "2026-12-08T14:00:00Z",
            "thread_kind": kind, "thread_key": key, "from_call": from, "text": text,
        }))
        .unwrap()
    }

    #[test]
    fn toasts_name_the_sender_and_the_group() {
        let dm = message(1, "dm", "W4TGA", "W4TGA", "73");
        assert_eq!(toast_text(std::slice::from_ref(&dm)), ("W4TGA".into(), "73".into()));
        let net = message(2, "tactical", "AMIGOS", "ND1J", "net at 8");
        assert_eq!(toast_text(std::slice::from_ref(&net)).0, "ND1J to AMIGOS");
        let (title, body) = toast_text(&[dm, net]);
        assert_eq!(title, "2 new APRS messages");
        assert_eq!(body, "W4TGA: 73\nND1J to AMIGOS: net at 8");
    }
}
