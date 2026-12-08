//! Reading a new message aloud: the words, and Windows' own voices to make them sound.
//!
//! Windows' speech synthesizer writes the speech into a WAV file in memory rather than playing
//! it, so the notifier plays it on the output the operator chose for the alert sound (never by
//! accident into the radio's sound card) and can hand the same file to a network speaker.

use gw_client::Message;

/// At most this many messages are read out at once; the rest are counted.
const READ_AT_ONCE: usize = 3;

/// The words for new messages: who sent each, to which group if any, and the text.
pub fn words(fresh: &[Message]) -> String {
    let mut parts: Vec<String> = fresh
        .iter()
        .take(READ_AT_ONCE)
        .map(|m| {
            let who = spell(&m.from_call);
            let to = if m.thread_kind == "tactical" {
                format!(" to {}", m.thread_key.to_lowercase())
            } else {
                String::new()
            };
            format!("Message from {who}{to}. {}", m.text.trim())
        })
        .collect();
    if fresh.len() > READ_AT_ONCE {
        let more = fresh.len() - READ_AT_ONCE;
        parts.push(format!("And {more} more {}.", if more == 1 { "message" } else { "messages" }));
    }
    parts.join(" ")
}

/// A callsign read one character at a time, its SSID as a number: `KK4ODA-10` is
/// "K K 4 O D A dash 10". Read whole, voices say callsigns as words.
pub fn spell(call: &str) -> String {
    let (base, ssid) = call.split_once('-').map_or((call, None), |(b, s)| (b, Some(s)));
    let mut out: Vec<String> = base.chars().map(|c| c.to_ascii_uppercase().to_string()).collect();
    if let Some(ssid) = ssid {
        out.push(format!("dash {ssid}"));
    }
    out.join(" ")
}

/// The sample the Test buttons speak.
pub fn sample(station: &str) -> String {
    let who = if station.is_empty() { "your station".to_owned() } else { spell(station) };
    format!("Message from {who}. This is how Graywolf Notifier reads a new message.")
}

/// The voices installed in Windows, by name.
#[cfg(windows)]
pub fn voices() -> Result<Vec<String>, String> {
    use windows::Media::SpeechSynthesis::SpeechSynthesizer;
    let all = SpeechSynthesizer::AllVoices().map_err(|e| e.message())?;
    let mut names = Vec::new();
    for i in 0..all.Size().map_err(|e| e.message())? {
        names.push(all.GetAt(i).and_then(|v| v.DisplayName()).map_err(|e| e.message())?.to_string_lossy());
    }
    Ok(names)
}

/// The words as a WAV file, in the voice named (Windows' default when empty or not installed).
///
/// # Errors
/// Windows' own, in words.
#[cfg(windows)]
pub fn synthesize(text: &str, voice: &str) -> Result<Vec<u8>, String> {
    use windows::Media::SpeechSynthesis::SpeechSynthesizer;
    use windows::Storage::Streams::DataReader;
    use windows::core::HSTRING;
    let fail = |e: windows::core::Error| format!("Windows could not speak: {}", e.message());
    let synth = SpeechSynthesizer::new().map_err(fail)?;
    if !voice.is_empty() {
        let all = SpeechSynthesizer::AllVoices().map_err(fail)?;
        for i in 0..all.Size().map_err(fail)? {
            let v = all.GetAt(i).map_err(fail)?;
            if v.DisplayName().map_err(fail)?.to_string_lossy() == voice {
                synth.SetVoice(&v).map_err(fail)?;
                break;
            }
        }
    }
    let stream = synth.SynthesizeTextToStreamAsync(&HSTRING::from(text)).map_err(fail)?.get().map_err(fail)?;
    let size = u32::try_from(stream.Size().map_err(fail)?).map_err(|_| "the speech is too long".to_owned())?;
    let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0).map_err(fail)?).map_err(fail)?;
    reader.LoadAsync(size).map_err(fail)?.get().map_err(fail)?;
    let mut bytes = vec![0; size as usize];
    reader.ReadBytes(&mut bytes).map_err(fail)?;
    Ok(bytes)
}

/// Speech needs Windows' voices.
#[cfg(not(windows))]
pub fn voices() -> Result<Vec<String>, String> {
    Ok(Vec::new())
}

/// Speech needs Windows' voices.
///
/// # Errors
/// Always, off Windows.
#[cfg(not(windows))]
pub fn synthesize(_text: &str, _voice: &str) -> Result<Vec<u8>, String> {
    Err("reading aloud needs Windows' voices".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(kind: &str, key: &str, from: &str, text: &str) -> Message {
        serde_json::from_value(serde_json::json!({
            "id": 1, "direction": "in", "created_at": "2026-12-08T14:00:00Z",
            "thread_kind": kind, "thread_key": key, "from_call": from, "text": text,
        }))
        .unwrap()
    }

    #[test]
    fn callsigns_are_spelled() {
        assert_eq!(spell("KK4ODA-10"), "K K 4 O D A dash 10");
        assert_eq!(spell("nd1j"), "N D 1 J");
    }

    #[test]
    fn messages_say_who_and_which_group() {
        let dm = message("dm", "ND1J", "ND1J", " QSL, 73 ");
        assert_eq!(words(std::slice::from_ref(&dm)), "Message from N D 1 J. QSL, 73");
        let net = message("tactical", "AMIGOS", "W4TGA-7", "net at 8");
        assert_eq!(words(std::slice::from_ref(&net)), "Message from W 4 T G A dash 7 to amigos. net at 8");
        let five = vec![dm.clone(), dm.clone(), dm.clone(), dm.clone(), dm];
        assert!(words(&five).ends_with("QSL, 73 And 2 more messages."));
    }
}
