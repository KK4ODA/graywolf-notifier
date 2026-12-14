//! What the window asks of the notifier. Every request to Graywolf goes through here, so the
//! session cookie never reaches the web page.

use std::sync::Arc;

use gw_client::{Client, Conversation, Message, Route};
use serde::Serialize;
use tauri::{AppHandle, Manager, State};

use crate::settings::{self, Settings};
use crate::sound::{self, Spec};
use crate::state::{App, Status, announce, lock};

async fn client(state: &State<'_, App>) -> Result<Arc<Client>, String> {
    state.client.read().await.clone().ok_or_else(|| "The notifier is not connected to Graywolf.".to_owned())
}

/// The connection's state.
#[tauri::command]
pub fn status(state: State<'_, App>) -> Status {
    state.status()
}

/// The settings, and whether a password is stored for them.
#[derive(Debug, Serialize)]
pub struct SettingsView {
    settings: Settings,
    has_password: bool,
    outputs: Vec<String>,
    default_output: Option<String>,
}

/// The settings as the Settings page shows them.
#[tauri::command]
pub fn settings(state: State<'_, App>) -> SettingsView {
    let settings = state.settings();
    let has_password = !settings::password(&settings).is_empty();
    let (outputs, default_output) = sound::outputs();
    SettingsView { settings, has_password, outputs, default_output }
}

/// Saves the settings; a password that is not empty replaces the stored one. The watch loop
/// starts again with them.
#[tauri::command]
pub fn save_settings(app: AppHandle, state: State<'_, App>, settings: Settings, password: Option<String>) -> Result<(), String> {
    let settings = settings.tidied()?;
    if gw_client::Client::new(&settings.address, &settings.username, "").is_err() {
        return Err(format!("{} is not a web address (for example http://127.0.0.1:8080)", settings.address));
    }
    if let Some(p) = password.filter(|p| !p.is_empty()) {
        settings::set_password(&settings, &p)?;
    }
    {
        use tauri_plugin_autostart::ManagerExt;
        let autolaunch = app.autolaunch();
        let result = if settings.start_with_windows { autolaunch.enable() } else { autolaunch.disable() };
        if let Err(e) = result {
            crate::log::line(&format!("start with Windows: {e}"));
        }
    }
    settings::write_json(&state.dir.join("settings.json"), &settings)?;
    *lock(&state.settings) = settings;
    state.restart();
    Ok(())
}

/// A conversation, and whether the settings watch it.
#[derive(Debug, Serialize)]
pub struct ConversationView {
    #[serde(flatten)]
    conversation: Conversation,
    watched: bool,
}

/// Graywolf's conversations, newest first.
#[tauri::command]
pub async fn conversations(state: State<'_, App>) -> Result<Vec<ConversationView>, String> {
    let list = client(&state).await?.conversations().await.map_err(|e| e.to_string())?;
    let rules = state.settings().rules();
    Ok(list
        .into_iter()
        .filter(|c| !c.archived)
        .map(|c| {
            let watched = rules.covers(&c.thread_kind, &c.thread_key);
            ConversationView { conversation: c, watched }
        })
        .collect())
}

/// The last 200 messages of one conversation, oldest first.
#[tauri::command]
pub async fn thread(state: State<'_, App>, kind: String, key: String) -> Result<Vec<Message>, String> {
    client(&state).await?.thread(&kind, &key, 200).await.map_err(|e| e.to_string())
}

/// Sends a message to a callsign or a group label.
#[tauri::command]
pub async fn send(state: State<'_, App>, to: String, text: String) -> Result<Message, String> {
    let to = gw_client::addressee(&to)?;
    let text = text.trim().to_owned();
    if text.is_empty() {
        return Err("The message is empty.".into());
    }
    let row = client(&state).await?.send_message(&to, &text).await.map_err(|e| e.to_string())?;
    crate::log::line(&format!("sent: message {} to {to}", row.id));
    Ok(row)
}

/// How one conversation's messages go out.
#[tauri::command]
pub async fn route(state: State<'_, App>, kind: String, key: String) -> Result<Route, String> {
    let prefs = client(&state).await?.conversation_prefs(&kind, &key).await.map_err(|e| e.to_string())?;
    Ok(prefs.send_path)
}

/// Sets how one conversation's messages go out. Graywolf keeps it; its own web UI shows it too.
#[tauri::command]
pub async fn set_route(state: State<'_, App>, kind: String, key: String, route: Route) -> Result<Route, String> {
    let prefs = client(&state).await?.set_route(&kind, &key, route).await.map_err(|e| e.to_string())?;
    Ok(prefs.send_path)
}

/// Marks messages read in Graywolf and stops their alert.
#[tauri::command]
pub async fn mark_read(app: AppHandle, state: State<'_, App>, ids: Vec<u64>) -> Result<(), String> {
    let client = client(&state).await?;
    for id in &ids {
        client.mark_read(*id).await.map_err(|e| e.to_string())?;
    }
    {
        let mut alerts = lock(&state.alerts);
        for id in &ids {
            alerts.pending.remove(id);
        }
    }
    announce(&app);
    Ok(())
}

/// Plays a sound as the Settings page has it now, and says why if it cannot.
#[tauri::command]
pub async fn test_sound(state: State<'_, App>, spec: TestSpec) -> Result<(), String> {
    let player = state.player.clone();
    let spec = Spec { choice: spec.choice, file: spec.file, device: spec.device, volume: spec.volume, unmute: spec.unmute };
    tauri::async_runtime::spawn_blocking(move || player.play_and_wait(spec))
        .await
        .map_err(|e| e.to_string())?
}

/// The sound fields of the Settings page.
#[derive(Debug, serde::Deserialize)]
pub struct TestSpec {
    choice: settings::SoundChoice,
    file: String,
    device: String,
    volume: f32,
    unmute: bool,
}

/// The voices installed in Windows.
#[tauri::command]
pub fn voices() -> Result<Vec<String>, String> {
    crate::speech::voices()
}

/// Reads a sample in the voice and on the output the Settings page has now.
#[tauri::command]
pub async fn test_voice(state: State<'_, App>, voice: String, device: String, volume: f32, unmute: bool) -> Result<(), String> {
    let player = state.player.clone();
    let text = crate::speech::sample(&state.status().station);
    tauri::async_runtime::spawn_blocking(move || {
        let wav = crate::speech::synthesize(&text, &voice)?;
        player.clip_and_wait(sound::Clip { wav, device, volume, unmute })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The network speakers on the local network.
#[tauri::command]
pub async fn speakers(app: AppHandle) -> Result<Vec<crate::cast::Speaker>, String> {
    tauri::async_runtime::spawn_blocking(move || app.state::<App>().voice.speakers())
        .await
        .map_err(|e| e.to_string())?
}

/// Has a network speaker read a sample, and says why if it cannot.
#[tauri::command]
pub async fn test_speaker(app: AppHandle, speaker: String, voice: String) -> Result<(), String> {
    if speaker.trim().is_empty() {
        return Err("Choose a speaker first.".into());
    }
    let text = crate::speech::sample(&app.state::<App>().status().station);
    tauri::async_runtime::spawn_blocking(move || {
        let wav = crate::speech::synthesize(&text, &voice)?;
        app.state::<App>().voice.cast_now(wav, speaker.trim())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Mutes the alert sound for some minutes; 0 unmutes.
#[tauri::command]
pub fn mute(app: AppHandle, minutes: u32) {
    crate::watcher::mute(&app, minutes.min(24 * 60));
}

/// Opens Graywolf's own web UI in the default browser.
#[tauri::command]
pub fn open_graywolf(app: AppHandle) {
    open_graywolf_in_browser(&app);
}

/// Opens Graywolf's own web UI in the default browser.
pub fn open_graywolf_in_browser(app: &AppHandle) {
    use tauri_plugin_opener::OpenerExt;
    let address = app.state::<App>().settings().address;
    if let Err(e) = app.opener().open_url(address, None::<&str>) {
        crate::log::line(&format!("browser: {e}"));
    }
}

/// Opens the folder that holds the settings and the log.
#[tauri::command]
pub fn open_folder(app: AppHandle) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let dir = app.state::<App>().dir.clone();
    app.opener().open_path(dir.to_string_lossy(), None::<&str>).map_err(|e| e.to_string())
}

/// What the window shows of updates.
#[tauri::command]
pub fn update_status(app: AppHandle) -> crate::updates::UpdateView {
    app.state::<crate::updates::Updates>().view()
}

/// Checks for a newer version now.
#[tauri::command]
pub async fn check_update(app: AppHandle) -> crate::updates::UpdateView {
    crate::updates::check(&app).await
}

/// Installs the newer version the last check found; the notifier closes for its installer.
#[tauri::command]
pub async fn install_update(app: AppHandle) -> Result<(), String> {
    crate::updates::install(&app).await
}
