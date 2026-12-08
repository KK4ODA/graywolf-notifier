//! The alert sound, played on a thread of its own on the output the operator picked.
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
}

struct Request {
    spec: Spec,
    reply: Option<mpsc::Sender<Result<(), String>>>,
}

/// Hands sounds to the playing thread. Sounds asked for while one plays wait their turn.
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
                    let result = play(&request.spec);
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
        let _ = self.tx.send(Request { spec, reply: None });
    }

    /// Plays and waits for it to finish, for the Test button: its error is the operator's to see.
    ///
    /// # Errors
    /// Why it could not play.
    pub fn play_and_wait(&self, spec: Spec) -> Result<(), String> {
        let (reply, answer) = mpsc::channel();
        self.tx.send(Request { spec, reply: Some(reply) }).map_err(|_| "the sound thread has stopped".to_owned())?;
        answer.recv_timeout(Duration::from_secs(20)).map_err(|_| "the sound did not finish".to_owned())?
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
    let (_stream, handle) = OutputStream::try_from_device(&device).map_err(|e| e.to_string())?;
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
