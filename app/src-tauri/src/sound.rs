//! The alert sound and the spoken message, played one after the other on a thread of their own,
//! on the output the operator picked.
//!
//! A station computer usually has two outputs: its speakers and the radio's sound card. Windows'
//! default output can be either, and a chime sent to the radio's sound card goes on the air, or
//! keys a VOX-keyed transmitter. So a named output that has gone (unplugged speakers) is an error,
//! never a quiet fall back to the default.

use std::fs::File;
use std::io::BufReader;
use std::sync::mpsc;
use std::time::Duration;

use rodio::cpal::traits::HostTrait;
use rodio::{DeviceTrait, OutputStream, Sink, Source};

use crate::settings::SoundChoice;

const RATE: u32 = 44_100;
/// A chosen file plays at most this long, so a song picked by mistake does not play for minutes.
const LONGEST_FILE: Duration = Duration::from_secs(10);

/// What to play, and where.
#[derive(Debug, Clone, PartialEq)]
pub struct Spec {
    /// Which sound.
    pub choice: SoundChoice,
    /// The file for [`SoundChoice::File`].
    pub file: String,
    /// The output's name; empty for Windows' default.
    pub device: String,
    /// 0 to 1.
    pub volume: f32,
    /// Unmute the output first, and raise it to [`crate::volume::FLOOR`] if lower.
    pub unmute: bool,
}

/// Speech: a WAV file in memory, and where to play it.
#[derive(Debug, Clone, PartialEq)]
pub struct Clip {
    /// The WAV file.
    pub wav: Vec<u8>,
    /// The output's name; empty for Windows' default.
    pub device: String,
    /// 0 to 1.
    pub volume: f32,
    /// Unmute the output first, and raise it to [`crate::volume::FLOOR`] if lower.
    pub unmute: bool,
}

enum Job {
    Sound(Spec),
    Clip(Clip),
}

struct Request {
    job: Job,
    reply: Option<mpsc::Sender<Result<(), String>>>,
}

/// Hands sounds to the playing thread. Sounds asked for while one plays wait their turn, so the
/// speech of a message follows its alert sound.
#[derive(Debug, Clone)]
pub struct Player {
    tx: mpsc::Sender<Request>,
}

impl Player {
    /// Starts the playing thread.
    pub fn start() -> Self {
        let (tx, rx) = mpsc::channel::<Request>();
        std::thread::Builder::new()
            .name("alert-sound".into())
            .spawn(move || {
                for request in rx {
                    let result = match &request.job {
                        Job::Sound(spec) => play(spec),
                        Job::Clip(clip) => play_clip(clip),
                    };
                    if let Err(e) = &result {
                        crate::log::line(&format!("sound: {e}"));
                    }
                    if let Some(reply) = request.reply {
                        let _ = reply.send(result);
                    }
                }
            })
            .expect("the sound thread starts");
        Self { tx }
    }

    /// Plays without waiting.
    pub fn play(&self, spec: Spec) {
        let _ = self.tx.send(Request { job: Job::Sound(spec), reply: None });
    }

    /// Plays speech without waiting.
    pub fn clip(&self, clip: Clip) {
        let _ = self.tx.send(Request { job: Job::Clip(clip), reply: None });
    }

    /// Plays and waits for it to finish, for the Test button: its error is the operator's to see.
    ///
    /// # Errors
    /// Why it could not play.
    pub fn play_and_wait(&self, spec: Spec) -> Result<(), String> {
        self.wait(Job::Sound(spec), Duration::from_secs(20))
    }

    /// Plays speech and waits for it to finish, for the Test button.
    ///
    /// # Errors
    /// Why it could not play.
    pub fn clip_and_wait(&self, clip: Clip) -> Result<(), String> {
        let seconds = crate::cast::wav_seconds(&clip.wav).unwrap_or(60.0);
        self.wait(Job::Clip(clip), Duration::from_secs_f32(seconds + 20.0))
    }

    fn wait(&self, job: Job, limit: Duration) -> Result<(), String> {
        let (reply, answer) = mpsc::channel();
        self.tx.send(Request { job, reply: Some(reply) }).map_err(|_| "the sound thread has stopped".to_owned())?;
        answer.recv_timeout(limit).map_err(|_| "the sound did not finish".to_owned())?
    }
}

/// The outputs Windows lists, and which one is its default now.
pub fn outputs() -> (Vec<String>, Option<String>) {
    let host = rodio::cpal::default_host();
    let default = host.default_output_device().and_then(|d| d.name().ok());
    let names = host
        .output_devices()
        .map(|devices| devices.filter_map(|d| d.name().ok()).collect())
        .unwrap_or_default();
    (names, default)
}

fn device(name: &str) -> Result<rodio::Device, String> {
    let host = rodio::cpal::default_host();
    if name.is_empty() {
        return host.default_output_device().ok_or_else(|| "Windows has no default sound output".to_owned());
    }
    host.output_devices()
        .map_err(|e| e.to_string())?
        .find(|d| d.name().is_ok_and(|n| n == name))
        .ok_or_else(|| format!("the sound output \"{name}\" is not connected"))
}

fn play(spec: &Spec) -> Result<(), String> {
    if spec.choice == SoundChoice::Off {
        return Ok(());
    }
    let device = device(&spec.device)?;
    if spec.unmute {
        audible(&spec.device, false);
    }
    let (_stream, handle) = OutputStream::try_from_device(&device).map_err(|e| e.to_string())?;
    if spec.unmute {
        audible(&spec.device, true);
    }
    let sink = Sink::try_new(&handle).map_err(|e| e.to_string())?;
    sink.set_volume(spec.volume.clamp(0.0, 1.0));
    match spec.choice {
        SoundChoice::Chime => sink.append(rodio::buffer::SamplesBuffer::new(1, RATE, chime())),
        SoundChoice::Bell => sink.append(rodio::buffer::SamplesBuffer::new(1, RATE, bell())),
        SoundChoice::File => {
            let file = File::open(&spec.file).map_err(|e| format!("cannot open {}: {e}", spec.file))?;
            let decoder = rodio::Decoder::new(BufReader::new(file))
                .map_err(|e| format!("cannot play {}: {e}", spec.file))?;
            sink.append(decoder.take_duration(LONGEST_FILE).convert_samples::<f32>());
        }
        SoundChoice::Off => {}
    }
    sink.sleep_until_end();
    // The stream is dropped here; let its last buffer reach the speakers first.
    std::thread::sleep(Duration::from_millis(150));
    Ok(())
}

fn play_clip(clip: &Clip) -> Result<(), String> {
    let device = device(&clip.device)?;
    if clip.unmute {
        audible(&clip.device, false);
    }
    let (_stream, handle) = OutputStream::try_from_device(&device).map_err(|e| e.to_string())?;
    if clip.unmute {
        audible(&clip.device, true);
    }
    let sink = Sink::try_new(&handle).map_err(|e| e.to_string())?;
    sink.set_volume(clip.volume.clamp(0.0, 1.0));
    let decoder = rodio::Decoder::new(std::io::Cursor::new(clip.wav.clone()))
        .map_err(|e| format!("cannot play the speech: {e}"))?;
    sink.append(decoder);
    sink.sleep_until_end();
    std::thread::sleep(Duration::from_millis(150));
    Ok(())
}

/// Makes the output audible, or with `own` the notifier's own line on it, and logs what changed.
/// A failure is logged and the sound plays anyway.
fn audible(name: &str, own: bool) {
    let output = if name.is_empty() { "Windows' default output".to_owned() } else { format!("\"{name}\"") };
    let (what, result) = if own {
        (format!("the notifier's own volume on {output}"), crate::volume::own_audible(name))
    } else {
        (output, crate::volume::output_audible(name))
    };
    match result {
        Ok(changed) => {
            if let Some(said) = changed.said(&what) {
                crate::log::line(&format!("sound: {said}"));
            }
        }
        Err(e) => crate::log::line(&format!("sound: could not make {what} audible: {e}")),
    }
}

/// A struck note: a sine and its octave, dying away.
#[allow(clippy::cast_precision_loss)]
fn note(out: &mut Vec<f32>, hz: f32, seconds: f32, level: f32) {
    let n = (seconds * RATE as f32) as usize;
    for i in 0..n {
        let t = i as f32 / RATE as f32;
        let attack = (t / 0.005).min(1.0);
        let decay = (-t * 5.0).exp();
        let w = std::f32::consts::TAU * hz * t;
        out.push(level * attack * decay * (0.8 * w.sin() + 0.2 * (2.0 * w).sin()));
    }
}

/// Two falling notes, E6 then C6.
fn chime() -> Vec<f32> {
    let mut s = Vec::new();
    note(&mut s, 1318.5, 0.45, 0.6);
    note(&mut s, 1046.5, 0.9, 0.6);
    s
}

/// Three short rising notes, twice.
fn bell() -> Vec<f32> {
    let mut s = Vec::new();
    for _ in 0..2 {
        for hz in [880.0, 1108.7, 1318.5] {
            note(&mut s, hz, 0.16, 0.6);
        }
        note(&mut s, 0.0, 0.25, 0.0);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_built_in_sounds_stay_in_range_and_end() {
        for (name, s) in [("chime", chime()), ("bell", bell())] {
            let peak = s.iter().fold(0.0_f32, |m, x| m.max(x.abs()));
            assert!(peak > 0.3 && peak <= 1.0, "{name} peak {peak}");
            #[allow(clippy::cast_precision_loss)]
            let seconds = s.len() as f32 / RATE as f32;
            assert!((1.0..3.0).contains(&seconds), "{name} lasts {seconds} s");
        }
    }
}
