//! The operator's settings (`settings.json`), the notifier's own memory (`state.json`), and the
//! Graywolf password, which lives in Windows Credential Manager, never in a file.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

/// Which sound the alert plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SoundChoice {
    /// Two falling notes.
    Chime,
    /// Three short rising notes, harder to miss.
    Bell,
    /// A WAV, MP3, FLAC or Ogg file the operator chose.
    File,
    /// No sound; the toast and the tray still say it.
    Off,
}

/// Everything the operator sets.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Where Graywolf's web server answers.
    pub address: String,
    /// The Graywolf web login.
    pub username: String,
    /// Alert on direct messages to the station's callsign.
    pub direct: bool,
    /// Only from these stations, upper case; empty is from every station.
    pub direct_from: Vec<String>,
    /// Alert on messages to these group labels (Graywolf's tactical callsigns), upper case.
    pub groups: Vec<String>,
    /// The alert sound.
    pub sound: SoundChoice,
    /// The file for [`SoundChoice::File`].
    pub sound_file: String,
    /// The output to play it on; empty is Windows' default output.
    pub device: String,
    /// 0 to 1.
    pub volume: f32,
    /// Before an alert, unmute the output and raise its volume to 70 % if lower, and the same for
    /// the notifier's own line in Windows' Volume Mixer. It stays so afterwards.
    pub unmute: bool,
    /// Play the sound again every this many seconds while an alerted message is unread; 0 never,
    /// otherwise 30 to 3600.
    pub repeat_seconds: u32,
    /// What 0.1.0 and 0.2.0 kept in minutes; read once into `repeat_seconds`, never written.
    #[serde(rename = "repeat_minutes", skip_serializing)]
    pub old_repeat_minutes: Option<u32>,
    /// Read new messages aloud on this computer, on the output and at the volume of the sound.
    pub speak: bool,
    /// The Windows voice to read them in, by name; empty is Windows' default voice.
    pub voice: String,
    /// The network speaker (Google Cast) that reads new messages aloud: its id as it announces
    /// itself, or an address typed by hand; empty for none.
    pub speaker: String,
    /// The speaker's name when it was chosen, to show while it is not on the network.
    pub speaker_name: String,
    /// Show a toast in the Windows notification centre.
    pub toasts: bool,
    /// On a new message, put the window in front of the others (without taking the keyboard)
    /// with its conversation open. A new name, so a file written by 0.1.0, which had this off
    /// by default as `raise_window`, gets it on.
    pub bring_to_front: bool,
    /// Start with Windows, into the tray.
    pub start_with_windows: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            address: "http://127.0.0.1:8080".into(),
            username: String::new(),
            direct: true,
            direct_from: Vec::new(),
            groups: Vec::new(),
            sound: SoundChoice::Chime,
            sound_file: String::new(),
            device: String::new(),
            volume: 0.8,
            unmute: true,
            repeat_seconds: 0,
            old_repeat_minutes: None,
            speak: false,
            voice: String::new(),
            speaker: String::new(),
            speaker_name: String::new(),
            toasts: true,
            bring_to_front: true,
            start_with_windows: false,
        }
    }
}

impl Settings {
    /// Whether there is enough to log in with.
    pub fn configured(&self) -> bool {
        !self.address.trim().is_empty() && !self.username.trim().is_empty()
    }

    /// A file written before 0.3.0 kept the repeat in minutes.
    pub fn upgraded(mut self) -> Self {
        if let Some(minutes) = self.old_repeat_minutes.take()
            && self.repeat_seconds == 0
        {
            self.repeat_seconds = minutes.saturating_mul(60);
        }
        self
    }

    /// The settings with the fields an operator types cleaned up: group labels upper case,
    /// checked against APRS's addressee pattern and without repeats; the volume in range.
    ///
    /// # Errors
    /// Says which group label cannot be an APRS addressee.
    pub fn tidied(mut self) -> Result<Self, String> {
        let mut groups: Vec<String> = Vec::new();
        for g in &self.groups {
            if g.trim().is_empty() {
                continue;
            }
            let g = gw_client::addressee(g)?;
            if !groups.contains(&g) {
                groups.push(g);
            }
        }
        self.groups = groups;
        let mut stations: Vec<String> = Vec::new();
        for s in &self.direct_from {
            if s.trim().is_empty() {
                continue;
            }
            let s = gw_client::station(s)?;
            if !stations.contains(&s) {
                stations.push(s);
            }
        }
        self.direct_from = stations;
        self.address = self.address.trim().trim_end_matches('/').to_owned();
        self.username = self.username.trim().to_owned();
        self.volume = if self.volume.is_finite() { self.volume.clamp(0.0, 1.0) } else { 0.8 };
        self = self.upgraded();
        self.repeat_seconds = match self.repeat_seconds {
            0 => 0,
            s => s.clamp(30, 3600),
        };
        self.speaker = self.speaker.trim().to_owned();
        if self.speaker.is_empty() {
            self.speaker_name.clear();
        }
        Ok(self)
    }

    /// The alert rules these settings ask for.
    pub fn rules(&self) -> gw_client::WatchRules {
        gw_client::WatchRules {
            direct: self.direct,
            direct_from: self.direct_from.clone(),
            groups: self.groups.clone(),
        }
    }
}

/// What the notifier remembers between runs.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Memory {
    /// Messages Graywolf stored before this time have been looked at; a start reads the inbox
    /// from here, so a message that came while the notifier was closed still alerts, once.
    #[serde(with = "time::serde::rfc3339::option")]
    pub seen_until: Option<OffsetDateTime>,
}

/// Reads a JSON file, or the default when it is missing or unreadable (a damaged file must not
/// keep the notifier from starting; the operator sets it again).
pub fn read_json<T: Default + for<'de> Deserialize<'de>>(path: &Path) -> T {
    std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// Writes a JSON file through a temporary one, so a crash leaves the old file or the new one.
///
/// # Errors
/// The file system's.
pub fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    }
    let tmp: PathBuf = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, bytes).map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("cannot replace {}: {e}", path.display()))
}

const KEYRING_SERVICE: &str = "graywolf-notifier";

fn entry(settings: &Settings) -> Result<keyring::Entry, String> {
    let user = format!("{}@{}", settings.username, settings.address);
    keyring::Entry::new(KEYRING_SERVICE, &user).map_err(|e| format!("Credential Manager: {e}"))
}

/// The stored Graywolf password; empty when none was saved.
pub fn password(settings: &Settings) -> String {
    entry(settings).and_then(|e| e.get_password().map_err(|e| e.to_string())).unwrap_or_default()
}

/// Stores the Graywolf password for this address and username.
///
/// # Errors
/// Credential Manager's.
pub fn set_password(settings: &Settings, password: &str) -> Result<(), String> {
    entry(settings)?.set_password(password).map_err(|e| format!("Credential Manager: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tidying_normalises_what_was_typed() {
        let s = Settings {
            address: " http://127.0.0.1:8080/ ".into(),
            groups: vec!["amigos".into(), " ".into(), "AMIGOS".into(), "ares-net".into()],
            direct_from: vec!["nd1j".into(), "ND1J".into(), "wc4y-7".into()],
            volume: 3.0,
            repeat_seconds: 5,
            speaker: " 192.168.1.40 ".into(),
            ..Settings::default()
        };
        let t = s.tidied().unwrap();
        assert_eq!(t.address, "http://127.0.0.1:8080");
        assert_eq!(t.groups, vec!["AMIGOS", "ARES-NET"]);
        assert_eq!(t.direct_from, vec!["ND1J", "WC4Y-7"]);
        assert!((t.volume - 1.0).abs() < f32::EPSILON);
        assert_eq!(t.repeat_seconds, 30);
        assert_eq!(t.speaker, "192.168.1.40");
        let long = Settings { repeat_seconds: 7200, ..Settings::default() }.tidied().unwrap();
        assert_eq!(long.repeat_seconds, 3600);
        let bad = Settings { groups: vec!["NOT A LABEL".into()], ..Settings::default() };
        assert!(bad.tidied().is_err());
        let bad = Settings { direct_from: vec!["AMIGOS-NET".into()], ..Settings::default() };
        assert!(bad.tidied().is_err());
    }

    #[test]
    fn a_missing_or_damaged_file_reads_as_the_defaults() {
        let dir = std::env::temp_dir().join(format!("gwn-test-{}", std::process::id()));
        let path = dir.join("settings.json");
        assert_eq!(read_json::<Settings>(&path), Settings::default());
        write_json(&path, &Settings { username: "kk4oda".into(), ..Settings::default() }).unwrap();
        assert_eq!(read_json::<Settings>(&path).username, "kk4oda");
        std::fs::write(&path, b"{ not json").unwrap();
        assert_eq!(read_json::<Settings>(&path), Settings::default());
        // An older file without a newer field keeps the field's default.
        std::fs::write(&path, br#"{"username":"kk4oda"}"#).unwrap();
        let s = read_json::<Settings>(&path);
        assert!(s.direct && s.toasts);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_file_from_0_1_0_brings_the_window_forward() {
        // 0.1.0 wrote `raise_window`, off by default, into every saved file.
        let old = r#"{"username":"kk4oda","raise_window":false,"toasts":true}"#;
        let s: Settings = serde_json::from_str(old).unwrap();
        assert!(s.bring_to_front);
        assert_eq!(s.username, "kk4oda");
    }

    #[test]
    fn a_repeat_in_minutes_reads_as_seconds_and_is_written_as_seconds() {
        let old = r#"{"username":"kk4oda","repeat_minutes":2}"#;
        let s = serde_json::from_str::<Settings>(old).unwrap().upgraded();
        assert_eq!(s.repeat_seconds, 120);
        let written = serde_json::to_value(&s).unwrap();
        assert_eq!(written["repeat_seconds"], 120);
        assert!(written.get("repeat_minutes").is_none());
        assert!(!s.speak && s.speaker.is_empty());
        // A file from 0.3.0 or before gets unmuting on.
        assert!(s.unmute);
    }
}
