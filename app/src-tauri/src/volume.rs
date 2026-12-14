//! Making the alert's output audible: before an alert the notifier unmutes the output the
//! operator chose and raises its volume to [`FLOOR`] if it is lower, and does the same for its
//! own line in Windows' Volume Mixer. Both stay so afterwards, for the next message.
//!
//! Windows offers this only through its Core Audio COM interfaces, whose calls Rust marks
//! unsafe; this module is the one place the project allows that. Each call is a plain query or
//! setting on an interface Windows handed over, with no pointer of our own but a null event
//! context, which Core Audio documents as allowed.

#![cfg_attr(windows, allow(unsafe_code))]

/// The lowest volume an alert leaves an output or the notifier's own line at: 20 %.
pub const FLOOR: f32 = 0.2;

/// What making something audible changed, for the log.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Changed {
    /// It was muted and is not now.
    pub unmuted: bool,
    /// Its volume was this (0 to 1), and is [`FLOOR`] now.
    pub raised_from: Option<f32>,
}

impl Changed {
    /// The change in words, or `None` when nothing changed.
    pub fn said(&self, what: &str) -> Option<String> {
        match (self.unmuted, self.raised_from) {
            (false, None) => None,
            (true, None) => Some(format!("unmuted {what}")),
            (unmuted, Some(from)) => Some(format!(
                "{}raised {what} from {:.0} % to {:.0} %",
                if unmuted { "unmuted and " } else { "" },
                from * 100.0,
                FLOOR * 100.0
            )),
        }
    }
}

/// What to change for a mute state and a volume.
#[cfg(any(windows, test))]
pub fn plan(muted: bool, level: f32) -> Changed {
    Changed { unmuted: muted, raised_from: (level < FLOOR).then_some(level) }
}

#[cfg(windows)]
mod windows_audio {
    use std::cell::Cell;

    use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{
        DEVICE_STATE_ACTIVE, IAudioSessionControl2, IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator,
        ISimpleAudioVolume, MMDeviceEnumerator, eConsole, eRender,
    };
    use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToBSTR};
    use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, STGM_READ};
    use windows::core::Interface;

    use super::{Changed, FLOOR, plan};

    thread_local! {
        static COM_READY: Cell<bool> = const { Cell::new(false) };
    }

    /// COM on this thread, once. Already set up in another mode (cpal sets up its own) is fine:
    /// Core Audio's objects work in either.
    fn com() {
        COM_READY.with(|ready| {
            if !ready.get() {
                // SAFETY: no reserved pointer; the result only says which mode the thread has.
                let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
                ready.set(true);
            }
        });
    }

    fn fail(e: &windows::core::Error) -> String {
        format!("Windows' volume control: {}", e.message())
    }

    /// The active output with this name as Windows lists it; empty is Windows' default.
    fn device(name: &str) -> Result<IMMDevice, String> {
        com();
        // SAFETY: each call takes only values or interfaces Windows returned, and returns a
        // result that is checked.
        unsafe {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(|e| fail(&e))?;
            if name.is_empty() {
                return enumerator.GetDefaultAudioEndpoint(eRender, eConsole).map_err(|e| fail(&e));
            }
            let all = enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE).map_err(|e| fail(&e))?;
            for i in 0..all.GetCount().map_err(|e| fail(&e))? {
                let device = all.Item(i).map_err(|e| fail(&e))?;
                let Ok(store) = device.OpenPropertyStore(STGM_READ) else { continue };
                let Ok(mut value) = store.GetValue(&PKEY_Device_FriendlyName) else { continue };
                let found = PropVariantToBSTR(&value).is_ok_and(|n| n == name);
                // The value holds a string Windows allocated; it has no Drop of its own.
                let _ = PropVariantClear(&mut value);
                if found {
                    return Ok(device);
                }
            }
        }
        Err(format!("the sound output \"{name}\" is not connected"))
    }

    pub fn output_audible(name: &str) -> Result<Changed, String> {
        let device = device(name)?;
        // SAFETY: as in `device`; the event context may be null.
        unsafe {
            let volume: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None).map_err(|e| fail(&e))?;
            let change = plan(
                volume.GetMute().map_err(|e| fail(&e))?.as_bool(),
                volume.GetMasterVolumeLevelScalar().map_err(|e| fail(&e))?,
            );
            if change.unmuted {
                volume.SetMute(false, std::ptr::null()).map_err(|e| fail(&e))?;
            }
            if change.raised_from.is_some() {
                volume.SetMasterVolumeLevelScalar(FLOOR, std::ptr::null()).map_err(|e| fail(&e))?;
            }
            Ok(change)
        }
    }

    pub fn own_audible(name: &str) -> Result<Changed, String> {
        let device = device(name)?;
        let me = std::process::id();
        let mut changed = Changed::default();
        // SAFETY: as in `device`; the event context may be null.
        unsafe {
            let manager: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None).map_err(|e| fail(&e))?;
            let sessions = manager.GetSessionEnumerator().map_err(|e| fail(&e))?;
            for i in 0..sessions.GetCount().map_err(|e| fail(&e))? {
                let Ok(session) = sessions.GetSession(i) else { continue };
                let Ok(session) = session.cast::<IAudioSessionControl2>() else { continue };
                if session.GetProcessId().ok() != Some(me) {
                    continue;
                }
                let volume: ISimpleAudioVolume = session.cast().map_err(|e| fail(&e))?;
                let change = plan(
                    volume.GetMute().map_err(|e| fail(&e))?.as_bool(),
                    volume.GetMasterVolume().map_err(|e| fail(&e))?,
                );
                if change.unmuted {
                    volume.SetMute(false, std::ptr::null()).map_err(|e| fail(&e))?;
                }
                if change.raised_from.is_some() {
                    volume.SetMasterVolume(FLOOR, std::ptr::null()).map_err(|e| fail(&e))?;
                }
                changed.unmuted |= change.unmuted;
                changed.raised_from = changed.raised_from.or(change.raised_from);
            }
        }
        Ok(changed)
    }
}

/// Unmutes the output (empty: Windows' default) and raises its volume to [`FLOOR`] if lower.
///
/// # Errors
/// Windows', in words; the alert plays anyway.
#[cfg(windows)]
pub fn output_audible(name: &str) -> Result<Changed, String> {
    windows_audio::output_audible(name)
}

/// Unmutes the notifier's own line on the output in Windows' Volume Mixer, and raises it to
/// [`FLOOR`] if lower. The line exists only while a sound is open on the output, so this is
/// called once one is.
///
/// # Errors
/// Windows', in words; the alert plays anyway.
#[cfg(windows)]
pub fn own_audible(name: &str) -> Result<Changed, String> {
    windows_audio::own_audible(name)
}

/// Only Windows' volume is handled.
///
/// # Errors
/// Never.
#[cfg(not(windows))]
pub fn output_audible(_name: &str) -> Result<Changed, String> {
    Ok(Changed::default())
}

/// Only Windows' volume is handled.
///
/// # Errors
/// Never.
#[cfg(not(windows))]
pub fn own_audible(_name: &str) -> Result<Changed, String> {
    Ok(Changed::default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_muted_or_quiet_output_is_made_audible_and_said() {
        assert_eq!(plan(false, 0.5), Changed::default());
        assert_eq!(plan(false, 0.5).said("Speakers"), None);
        assert_eq!(plan(true, 0.5).said("Speakers").unwrap(), "unmuted Speakers");
        assert_eq!(plan(false, 0.05).said("Speakers").unwrap(), "raised Speakers from 5 % to 20 %");
        assert_eq!(plan(true, 0.0).said("Speakers").unwrap(), "unmuted and raised Speakers from 0 % to 20 %");
        assert_eq!(plan(false, FLOOR), Changed::default());
    }
}
