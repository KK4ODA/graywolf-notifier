//! What the notifier holds while it runs, shared by the watch loop, the tray and the window.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use gw_client::{Client, Seen};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::{RwLock, watch};

use crate::settings::{Memory, Settings, write_json};
use crate::sound::{Player, Spec};

/// The connection as the window and the tray show it.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Status {
    /// `unconfigured`, `connecting`, `connected` or `error`.
    pub state: String,
    /// What is happening, in words.
    pub message: String,
    /// Graywolf's version, once connected.
    pub graywolf: String,
    /// The station's callsign, the one direct messages are addressed to.
    pub station: String,
    /// The longest message text the station sends.
    pub max_text: u32,
    /// Watched groups Graywolf would not add or enable, with its reason.
    pub group_errors: Vec<String>,
    /// Alerted messages still unread.
    pub unread: usize,
    /// Seconds of mute left; 0 when not muted.
    pub muted_for_s: u64,
}

/// The alerts' bookkeeping.
#[derive(Debug)]
pub struct Alerts {
    /// Messages already looked at, so each alerts once.
    pub seen: Seen,
    /// Alerted messages still unread: id, conversation kind and key. Their count is the tray's,
    /// and while any remain the sound repeats if the operator asked for that.
    pub pending: BTreeMap<u64, (String, String)>,
    /// When the sound last played.
    pub last_sound: Option<Instant>,
    /// No sound until then.
    pub muted_until: Option<Instant>,
}

/// The notifier's state.
pub struct App {
    /// Where `settings.json`, `state.json` and the log live.
    pub dir: PathBuf,
    /// The operator's settings.
    pub settings: Mutex<Settings>,
    /// What the notifier remembers between runs.
    pub memory: Mutex<Memory>,
    /// The client for the Graywolf the settings name, once there is one.
    pub client: RwLock<Option<Arc<Client>>>,
    /// The connection's state.
    pub status: Mutex<Status>,
    /// The alerts' bookkeeping.
    pub alerts: Mutex<Alerts>,
    /// The alert sound's thread.
    pub player: Player,
    /// Reads new messages aloud, here and on a network speaker.
    pub voice: crate::voice::Voice,
    /// Bumped to make the watch loop start again with new settings.
    pub restart: watch::Sender<u64>,
    /// The tray's icon and its Mute item, once built.
    pub tray: Mutex<Option<crate::tray::Tray>>,
}

/// Locks a mutex, taking it over if a thread panicked while holding it: a notifier that stops
/// alerting over one bad message is worse than one that carries on.
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl App {
    /// The state's starting values.
    pub fn new(dir: PathBuf, settings: Settings, memory: Memory) -> Self {
        let player = Player::start();
        Self {
            dir,
            settings: Mutex::new(settings),
            memory: Mutex::new(memory),
            client: RwLock::new(None),
            status: Mutex::new(Status { state: "connecting".into(), max_text: gw_client::MAX_MESSAGE_TEXT, ..Status::default() }),
            alerts: Mutex::new(Alerts { seen: Seen::new(5000), pending: BTreeMap::new(), last_sound: None, muted_until: None }),
            player: player.clone(),
            voice: crate::voice::Voice::start(player),
            restart: watch::channel(0).0,
            tray: Mutex::new(None),
        }
    }

    /// The settings now.
    pub fn settings(&self) -> Settings {
        lock(&self.settings).clone()
    }

    /// Makes the watch loop start again, with the settings as they are now.
    pub fn restart(&self) {
        self.restart.send_modify(|n| *n += 1);
    }

    /// Writes `state.json`.
    pub fn save_memory(&self) {
        let memory = lock(&self.memory).clone();
        if let Err(e) = write_json(&self.dir.join("state.json"), &memory) {
            crate::log::line(&format!("state: {e}"));
        }
    }

    /// The status with the alert counts filled in.
    pub fn status(&self) -> Status {
        let mut status = lock(&self.status).clone();
        let alerts = lock(&self.alerts);
        status.unread = alerts.pending.len();
        status.muted_for_s = alerts.muted_until.map_or(0, |u| u.saturating_duration_since(Instant::now()).as_secs());
        status
    }

    /// Plays the alert sound unless muted; false when muted.
    pub fn sound(&self, settings: &Settings) -> bool {
        let mut alerts = lock(&self.alerts);
        if alerts.muted_until.is_some_and(|u| u > Instant::now()) {
            return false;
        }
        alerts.last_sound = Some(Instant::now());
        drop(alerts);
        self.player.play(spec(settings));
        true
    }

    /// Reads new messages aloud where the settings ask, after the alert sound.
    pub fn read_aloud(&self, settings: &Settings, fresh: &[gw_client::Message]) {
        if !settings.speak && settings.speaker.is_empty() {
            return;
        }
        self.voice.read(crate::voice::Reading {
            text: crate::speech::words(fresh),
            voice: settings.voice.clone(),
            here: settings.speak.then(|| crate::voice::Here {
                device: settings.device.clone(),
                volume: settings.volume,
                unmute: settings.unmute,
            }),
            speaker: settings.speaker.clone(),
        });
    }
}

/// The sound the settings choose.
pub fn spec(settings: &Settings) -> Spec {
    Spec {
        choice: settings.sound,
        file: settings.sound_file.clone(),
        device: settings.device.clone(),
        volume: settings.volume,
        unmute: settings.unmute,
    }
}

/// Changes the status and tells the window and the tray.
pub fn set_status(app: &AppHandle, change: impl FnOnce(&mut Status)) {
    let state = app.state::<App>();
    change(&mut lock(&state.status));
    announce(app);
}

/// Sends the status to the window and refreshes the tray.
pub fn announce(app: &AppHandle) {
    let status = app.state::<App>().status();
    let _ = app.emit("gw-status", &status);
    crate::tray::refresh(app, &status);
}

/// Puts the window in front of every other window for a new message without asking to be the
/// active one, so what the operator types in another program stays there. It is above the
/// others for a moment and then an ordinary window again, still in front; its taskbar button
/// flashes until it is clicked. `set_focus` is not used: on Windows it takes the keyboard by
/// force (a simulated Alt key). Showing a hidden or minimized window can still make it active
/// when Windows allows it; the page then keeps every key out of the reply box until the
/// operator clicks or types in the window.
pub fn bring_forward(window: &tauri::WebviewWindow) {
    if !window.is_visible().unwrap_or(false) {
        let _ = window.show();
    }
    if window.is_minimized().unwrap_or(false) {
        let _ = window.unminimize();
    }
    let _ = window.set_always_on_top(true);
    let window = window.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        let _ = window.set_always_on_top(false);
        let _ = window.request_user_attention(Some(tauri::UserAttentionType::Critical));
    });
}

/// Brings the window up and makes it the active one, when the operator asked for it (the tray,
/// a second start).
pub fn show_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}
