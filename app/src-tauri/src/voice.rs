//! Reading new messages aloud, on this computer and on a network speaker, on a thread of its own:
//! Windows makes the speech once, the sound thread plays it after the alert sound, and a Cast
//! speaker fetches the same file. Readings wait their turn, so a speaker reading one message is
//! not cut off by the next.

use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use crate::cast::{self, ClipServer, Finder, Speaker};
use crate::sound::{Clip, Player};
use crate::state::lock;

/// Cast devices answer on this port.
const CAST_PORT: u16 = 8009;
/// How long a speaker found once is waited for when it has not announced itself yet.
const FIND_WAIT: Duration = Duration::from_secs(5);

/// One reading of new messages.
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    /// The words.
    pub text: String,
    /// The Windows voice; empty for the default.
    pub voice: String,
    /// Where to play it here, if it is read here.
    pub here: Option<Here>,
    /// The network speaker: an id from the list, or an address; empty for none.
    pub speaker: String,
}

/// Where a reading plays on this computer: the alert sound's output and volume.
#[derive(Debug, Clone, PartialEq)]
pub struct Here {
    /// The output's name; empty for Windows' default.
    pub device: String,
    /// 0 to 1.
    pub volume: f32,
    /// Unmute the output first.
    pub unmute: bool,
}

/// The reading thread, and what finds and feeds network speakers.
pub struct Voice {
    tx: mpsc::Sender<Reading>,
    net: Arc<Network>,
}

/// The speaker finder and the clip server, each started the first time it is needed.
#[derive(Default)]
struct Network {
    finder: Mutex<Option<Arc<Finder>>>,
    clips: Mutex<Option<Arc<ClipServer>>>,
}

impl Voice {
    /// Starts the reading thread.
    pub fn start(player: Player) -> Self {
        let (tx, rx) = mpsc::channel::<Reading>();
        let net = Arc::new(Network::default());
        let shared = Arc::clone(&net);
        std::thread::Builder::new()
            .name("read-aloud".into())
            .spawn(move || {
                for reading in rx {
                    let wav = match crate::speech::synthesize(&reading.text, &reading.voice) {
                        Ok(wav) => wav,
                        Err(e) => {
                            crate::log::line(&format!("speech: {e}"));
                            continue;
                        }
                    };
                    if let Some(here) = &reading.here {
                        player.clip(Clip {
                            wav: wav.clone(),
                            device: here.device.clone(),
                            volume: here.volume,
                            unmute: here.unmute,
                        });
                    }
                    if !reading.speaker.is_empty()
                        && let Err(e) = shared.cast(wav, &reading.speaker)
                    {
                        crate::log::line(&format!("network speaker: {e}"));
                    }
                }
            })
            .expect("the reading thread starts");
        Self { tx, net }
    }

    /// Reads new messages aloud without waiting.
    pub fn read(&self, reading: Reading) {
        let _ = self.tx.send(reading);
    }

    /// The network speakers heard so far; the first call starts listening and waits two seconds
    /// for answers.
    ///
    /// # Errors
    /// When this computer cannot listen for them.
    pub fn speakers(&self) -> Result<Vec<Speaker>, String> {
        let (finder, fresh) = self.net.finder()?;
        if fresh {
            std::thread::sleep(Duration::from_secs(2));
        }
        Ok(finder.speakers())
    }

    /// Has the speaker play a WAV file and waits until it has, for the Test button.
    ///
    /// # Errors
    /// Why it did not play.
    pub fn cast_now(&self, wav: Vec<u8>, speaker: &str) -> Result<(), String> {
        self.net.cast(wav, speaker)
    }
}

impl Network {
    /// The finder, and whether it was started just now.
    fn finder(&self) -> Result<(Arc<Finder>, bool), String> {
        let mut slot = lock(&self.finder);
        if let Some(f) = slot.as_ref() {
            return Ok((Arc::clone(f), false));
        }
        let f = Arc::new(Finder::start()?);
        *slot = Some(Arc::clone(&f));
        Ok((f, true))
    }

    fn clips(&self) -> Result<Arc<ClipServer>, String> {
        let mut slot = lock(&self.clips);
        if let Some(c) = slot.as_ref() {
            return Ok(Arc::clone(c));
        }
        let c = Arc::new(ClipServer::start()?);
        *slot = Some(Arc::clone(&c));
        Ok(c)
    }

    /// Where the speaker answers: an address as typed, or the one it last announced.
    fn locate(&self, speaker: &str) -> Result<SocketAddr, String> {
        if let Some(addr) = address(speaker) {
            return Ok(addr);
        }
        let (finder, _) = self.finder()?;
        finder
            .find(speaker, FIND_WAIT)
            .map(|s| s.addr)
            .ok_or_else(|| "the speaker did not answer on the network; is it on, and on the same network as this computer?".to_owned())
    }

    fn cast(&self, wav: Vec<u8>, speaker: &str) -> Result<(), String> {
        let addr = self.locate(speaker)?;
        let seconds = cast::wav_seconds(&wav).unwrap_or(60.0);
        let url = self.clips()?.offer(wav, addr.ip())?;
        cast::play(addr, &url, Duration::from_secs_f32(seconds + 20.0))
    }
}

/// A speaker given by address: `192.168.1.40`, or with a port, `192.168.1.40:8009`.
pub fn address(speaker: &str) -> Option<SocketAddr> {
    let s = speaker.trim();
    s.parse::<SocketAddr>().ok().or_else(|| s.parse::<IpAddr>().ok().map(|ip| SocketAddr::new(ip, CAST_PORT)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_speaker_is_an_address_or_an_id() {
        assert_eq!(address("192.168.1.40"), Some("192.168.1.40:8009".parse().unwrap()));
        assert_eq!(address(" 10.0.0.7:8010 "), Some("10.0.0.7:8010".parse().unwrap()));
        assert_eq!(address("3f1c2a9e0b7d4e6f8a1b2c3d4e5f6a7b"), None);
    }
}
