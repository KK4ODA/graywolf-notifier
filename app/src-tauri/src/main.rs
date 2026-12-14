//! Graywolf Notifier: sounds an alert when Graywolf APRS receives a message for the station or a
//! watched group, and replies through Graywolf by RF or APRS-IS.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod cast;
mod commands;
mod log;
mod settings;
mod sound;
mod speech;
mod state;
mod tray;
mod updates;
mod voice;
mod volume;
mod watcher;

use tauri::{Manager, WindowEvent};

use crate::settings::{Memory, Settings, read_json};
use crate::state::{App, show_window};

fn main() {
    tauri::Builder::default()
        // First: a second start hands over to the running copy and brings its window up.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show_window(app)))
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec!["--hidden"]),
        ))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            let dir = app.path().app_config_dir()?;
            std::fs::create_dir_all(&dir)?;
            log::open(dir.join("notifier.log"));
            log::line(&format!("start: version {}", env!("CARGO_PKG_VERSION")));
            let settings = read_json::<Settings>(&dir.join("settings.json")).upgraded();
            let memory: Memory = read_json(&dir.join("state.json"));
            app.manage(App::new(dir, settings, memory));
            app.manage(updates::Updates::default());
            tray::build(app.handle())?;
            // Started with Windows it goes straight to the tray; started by hand it shows itself.
            if !std::env::args().any(|a| a == "--hidden") {
                show_window(app.handle());
            }
            tauri::async_runtime::spawn(watcher::run(app.handle().clone()));
            tauri::async_runtime::spawn(updates::run(app.handle().clone()));
            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing the window leaves the notifier watching in the tray; Quit is in the tray menu.
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::status,
            commands::settings,
            commands::save_settings,
            commands::conversations,
            commands::thread,
            commands::send,
            commands::route,
            commands::set_route,
            commands::mark_read,
            commands::test_sound,
            commands::voices,
            commands::test_voice,
            commands::speakers,
            commands::test_speaker,
            commands::mute,
            commands::open_graywolf,
            commands::open_folder,
            commands::update_status,
            commands::check_update,
            commands::install_update,
        ])
        .run(tauri::generate_context!())
        .expect("the notifier could not start");
}
