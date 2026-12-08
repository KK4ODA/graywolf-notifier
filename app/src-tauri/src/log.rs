//! A small log, `notifier.log` beside the settings: what the notifier did and what failed,
//! for the operator to read or send. Never a message's text: only ids, callsigns and errors.

use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

static PATH: OnceLock<PathBuf> = OnceLock::new();
static WRITE: Mutex<()> = Mutex::new(());
/// Past this the log starts again, keeping the last one as `notifier.old.log`.
const MAX_BYTES: u64 = 1_000_000;

/// Sets where the log goes; called once at start.
pub fn open(path: PathBuf) {
    let _ = PATH.set(path);
}

/// Adds a line, stamped in UTC.
pub fn line(text: &str) {
    let Some(path) = PATH.get() else { return };
    let _guard = WRITE.lock();
    if std::fs::metadata(path).is_ok_and(|m| m.len() > MAX_BYTES) {
        let _ = std::fs::rename(path, path.with_extension("old.log"));
    }
    let stamp = OffsetDateTime::now_utc().format(&Rfc3339).unwrap_or_default();
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{stamp} {text}");
    }
}
