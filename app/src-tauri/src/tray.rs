//! The tray icon: its tooltip says the connection and the unread count, its menu opens the
//! window or Graywolf, mutes the sound, or quits. A left click opens the window.

use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, Wry};

use crate::state::{App, Status, lock, show_window};

/// The parts of the tray that change.
pub struct Tray {
    icon: TrayIcon<Wry>,
    mute: MenuItem<Wry>,
}

/// Builds the tray.
///
/// # Errors
/// Tauri's, when the tray cannot be made.
pub fn build(app: &AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Open", true, None::<&str>)?;
    let mute = MenuItem::with_id(app, "mute", "Mute for 1 hour", true, None::<&str>)?;
    let graywolf = MenuItem::with_id(app, "graywolf", "Open Graywolf in the browser", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let separator = PredefinedMenuItem::separator(app)?;
    let menu = Menu::with_items(app, &[&open, &mute, &graywolf, &separator, &quit])?;
    let mut builder = TrayIconBuilder::with_id("main")
        .tooltip("Graywolf Notifier")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => show_window(app),
            "mute" => {
                let muted = app.state::<App>().status().muted_for_s > 0;
                crate::watcher::mute(app, if muted { 0 } else { 60 });
            }
            "graywolf" => crate::commands::open_graywolf_in_browser(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                show_window(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    let icon = builder.build(app)?;
    *lock(&app.state::<App>().tray) = Some(Tray { icon, mute });
    Ok(())
}

/// Brings the tooltip and the Mute item up to date.
pub fn refresh(app: &AppHandle, status: &Status) {
    let state = app.state::<App>();
    let tray = lock(&state.tray);
    let Some(tray) = tray.as_ref() else { return };
    let mut tip = String::from("Graywolf Notifier");
    match status.state.as_str() {
        "connected" if status.unread > 0 => tip.push_str(&format!(": {} unread", status.unread)),
        "connected" => tip.push_str(": watching"),
        "unconfigured" => tip.push_str(": not set up"),
        _ => tip.push_str(": not connected"),
    }
    if status.muted_for_s > 0 {
        tip.push_str(&format!(", muted {} min", status.muted_for_s.div_ceil(60)));
    }
    let _ = tray.icon.set_tooltip(Some(tip));
    let _ = tray.mute.set_text(if status.muted_for_s > 0 { "Unmute" } else { "Mute for 1 hour" });
}
