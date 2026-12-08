//! New versions of the notifier. The newest release on GitHub is checked a minute after start and
//! every six hours, and installed only when the operator asks: from the window's banner, Settings
//! or the tray. An update never restarts the notifier by itself, since it may be in the middle of
//! a net. The release's `latest.json` names the installer and its signature, and the updater
//! refuses an installer that the key in `tauri.conf.json` did not sign.

use std::sync::Mutex;
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::{Update, Updater, UpdaterExt};

use crate::log;
use crate::state::lock;

/// The first check waits until the notifier has connected and settled.
const FIRST_CHECK: Duration = Duration::from_secs(60);
const CHECK_EVERY: Duration = Duration::from_secs(6 * 3600);

/// What the window and the tray show of updates.
#[derive(Debug, Clone, Serialize)]
pub struct UpdateView {
    /// The running version.
    pub current: String,
    /// A newer version the last check found.
    pub available: Option<String>,
    /// That version's release notes.
    pub notes: Option<String>,
    /// A check is under way.
    pub checking: bool,
    /// The newer version is downloading; the notifier closes when its installer starts.
    pub installing: bool,
    /// When the last check ended, seconds since 1970.
    pub checked_at: Option<i64>,
    /// Why the last check or installation failed.
    pub error: Option<String>,
}

/// The updates' state.
pub struct Updates {
    view: Mutex<UpdateView>,
    found: Mutex<Option<Update>>,
}

impl Default for Updates {
    fn default() -> Self {
        Self {
            view: Mutex::new(UpdateView {
                current: env!("CARGO_PKG_VERSION").to_owned(),
                available: None,
                notes: None,
                checking: false,
                installing: false,
                checked_at: None,
                error: None,
            }),
            found: Mutex::new(None),
        }
    }
}

impl Updates {
    /// What the window and the tray show.
    pub fn view(&self) -> UpdateView {
        lock(&self.view).clone()
    }
}

/// Checks now, and again every six hours.
pub async fn run(app: AppHandle) {
    tokio::time::sleep(FIRST_CHECK).await;
    loop {
        check(&app).await;
        tokio::time::sleep(CHECK_EVERY).await;
    }
}

/// Asks GitHub for the newest release's `latest.json`.
pub async fn check(app: &AppHandle) -> UpdateView {
    let updates = app.state::<Updates>();
    {
        let mut view = lock(&updates.view);
        if view.checking || view.installing {
            return view.clone();
        }
        view.checking = true;
        view.error = None;
    }
    announce(app);
    let found = match updater(app) {
        Ok(updater) => updater.check().await.map_err(|e| e.to_string()),
        Err(e) => Err(e),
    };
    {
        let mut view = lock(&updates.view);
        view.checking = false;
        view.checked_at = Some(time::OffsetDateTime::now_utc().unix_timestamp());
        match &found {
            Ok(Some(update)) => {
                view.available = Some(update.version.clone());
                view.notes = update.body.clone();
            }
            Ok(None) => {
                view.available = None;
                view.notes = None;
            }
            Err(e) => view.error = Some(format!("Could not check for updates: {e}")),
        }
    }
    match found {
        Ok(Some(update)) => {
            log::line(&format!("update: version {} is available", update.version));
            *lock(&updates.found) = Some(update);
        }
        Ok(None) => *lock(&updates.found) = None,
        Err(e) => log::line(&format!("update: the check failed: {e}")),
    }
    announce(app);
    updates.view()
}

/// Downloads the version the last check found, checks its signature and starts its installer.
/// On Windows this does not return when it works: the notifier closes for the installer, which
/// starts it again when it is done.
///
/// # Errors
/// Why nothing was installed, in words for the operator.
pub async fn install(app: &AppHandle) -> Result<(), String> {
    let updates = app.state::<Updates>();
    let Some(update) = lock(&updates.found).clone() else {
        return Err("No newer version is known; check again.".into());
    };
    {
        let mut view = lock(&updates.view);
        if view.installing {
            return Ok(());
        }
        view.installing = true;
        view.error = None;
    }
    announce(app);
    log::line(&format!("update: installing version {}", update.version));
    let result = update.download_and_install(|_, _| {}, || {}).await.map_err(|e| e.to_string());
    {
        let mut view = lock(&updates.view);
        view.installing = false;
        if let Err(e) = &result {
            view.error = Some(format!("Version {} was not installed: {e}", update.version));
        }
    }
    if let Err(e) = &result {
        log::line(&format!("update: installing failed: {e}"));
    }
    announce(app);
    result
}

/// The updater, set to take the tray icon away before the notifier closes for the installer
/// (an icon left behind stays in the tray until the mouse passes over it).
fn updater(app: &AppHandle) -> Result<Updater, String> {
    let handle = app.clone();
    app.updater_builder()
        .on_before_exit(move || {
            log::line("update: closing for the installer");
            handle.cleanup_before_exit();
        })
        .build()
        .map_err(|e| e.to_string())
}

/// Tells the window and the tray.
fn announce(app: &AppHandle) {
    let view = app.state::<Updates>().view();
    let _ = app.emit("gw-update", &view);
    crate::tray::refresh_update(app, &view);
}

#[cfg(test)]
mod tests {
    use tauri_plugin_updater::RemoteRelease;

    /// The release workflow writes latest.json with tools/latest_json.py; the updater must read
    /// the installer's address and signature from it for 64-bit Windows.
    #[test]
    fn latest_json_is_what_the_updater_reads() {
        let dir = std::env::temp_dir().join(format!("gwn-latest-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let sig = dir.join("setup.exe.sig");
        std::fs::write(&sig, "dW50cnVzdGVkIGNvbW1lbnQ=\n").unwrap();
        let out = dir.join("latest.json");
        let script = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/latest_json.py");
        let url = "https://github.com/KK4ODA/graywolf-notifier/releases/download/v9.8.7/graywolf-notifier_9.8.7_x64-setup.exe";
        let ran = ["python3", "python"].iter().any(|python| {
            std::process::Command::new(python)
                .args([script, "--version", "v9.8.7", "--url", url, "--notes", "Test"])
                .arg("--signature")
                .arg(&sig)
                .arg("--out")
                .arg(&out)
                .status()
                .is_ok_and(|s| s.success())
        });
        assert!(ran, "tools/latest_json.py did not run (is Python installed?)");
        let release: RemoteRelease = serde_json::from_slice(&std::fs::read(&out).unwrap()).unwrap();
        assert_eq!(release.version.to_string(), "9.8.7");
        assert_eq!(release.download_url("windows-x86_64").unwrap().as_str(), url);
        assert_eq!(release.signature("windows-x86_64").unwrap(), "dW50cnVzdGVkIGNvbW1lbnQ=");
        assert_eq!(release.notes.as_deref(), Some("Test"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
