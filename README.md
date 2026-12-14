# Graywolf Notifier

A Windows companion for [Graywolf APRS](https://github.com/chrissnell/graywolf). It plays a sound
and shows a Windows notification when Graywolf receives an APRS message for your station or for a
group you watch. You can reply from its window, and choose whether the reply goes by RF, by
APRS-IS, or both.

It runs on the computer that runs Graywolf and talks only to Graywolf's own web API. Graywolf keeps
doing the APRS work: acknowledgements, retries, dropping repeated copies, and choosing RF or
APRS-IS. The notifier never keys the radio. It is an unofficial companion, not part of Graywolf.

Status: written against Graywolf 0.14.14. Version 0.1.0 ran on a station with Graywolf 0.14.14 on
Windows; the tests run the client against a stand-in that answers as Graywolf's source does.
Reading aloud and the network speaker (0.3.0) are tested against a stand-in Cast speaker, not yet
against a real Nest or Chromecast.
Unmuting the output for an alert is compiled for Windows but not yet tried on a Windows computer.

## Install

Download the installer from this repository's **Releases**, or from the **Actions** run that built
it, and run it. It installs for your Windows user only and needs no administrator rights. You can
also build it yourself (below).

## Set it up

The first start opens **Settings**:

1. **Address**: where Graywolf's web page answers. On the same computer this is
   `http://127.0.0.1:8080`, Graywolf's default.
2. **Username** and **Password**: the login of Graywolf's web page. The password is kept in
   Windows Credential Manager, not in a file.
3. **Alert on**: tick **Direct messages** for messages to your station's callsign. Under **From**,
   add the stations you want to hear: then only their direct messages sound the alert, and the
   others still show in the window, silently. A callsign without an SSID covers all of its SSIDs
   (`ND1J` covers `ND1J-7`); one with an SSID covers only itself. With no station listed, every
   station's direct messages alert. Add the **Groups** you want to hear about, such as `AMIGOS`. When you save, the notifier adds each group
   to Graywolf's tactical callsign list (Graywolf keeps a group's messages only while its label is
   listed). If Graywolf refuses one, the group is outlined in red and the reason shows at the top.
4. **Sound**: Chime, Bell, a sound file of your own (WAV, MP3, FLAC or Ogg, 10 seconds at most), or
   none. **Output**: pick your computer's speakers. Do not pick the radio's sound card: a sound
   played into it goes on the air, and keys a radio keyed by VOX. The notifier never switches to
   another output by itself, so the sound stays off the radio even if your speakers are unplugged.
   Press **Test** to hear it. **If this output is muted or below 20 %, unmute it and raise it to 20 %
   for an alert** is on unless you turn it off: before each alert the notifier unmutes the output
   chosen above (and its own line in Windows' Volume Mixer) and raises a lower volume to 20 %. It
   leaves them so afterwards, for the next message. It touches only that output, never the radio's
   sound card unless you chose it, and cannot move a knob on the speakers themselves.
5. **Repeat**: play the sound again every 30 seconds, or every few minutes, until you read the
   message. Only the sound repeats; a message is read aloud once.
6. **Read aloud** (optional): tick **Read new messages aloud on this computer** to hear each new
   message after the sound, on the same output: who sent it (the callsign letter by letter), to
   which group, and the text. Three messages are read at once at most; the rest are counted.
   **Voice** lists the voices installed in Windows; Windows' **Settings** > **Time & language** >
   **Speech** adds more. **Test** reads a sample.
7. **Speaker** (optional): a speaker elsewhere in the house that reads each new message aloud: a
   Google Nest speaker or display, a Chromecast, or a speaker or TV with Chromecast built in, on
   the same network as this computer. The list shows the speakers that answer; **Look again**
   asks again. If yours is not listed (some routers and guest networks keep speakers from
   answering), pick **By address** and type its IP address, which the Google Home app shows in
   the speaker's settings under **Device information**. Press **Test** once after choosing it:
   the first time, Windows may ask whether Graywolf Notifier may use the network. Allow it on
   private networks, or the speaker cannot fetch the message. The speaker reads at its own volume
   and stops whatever it was playing. An Amazon Echo is not supported: it has no way for a
   program on the network to make it speak without Amazon's cloud.
8. **Start with Windows**: the notifier starts in the tray when you log in.

Under **Window**, **On a new message, bring this window to the front with its conversation
open** is on unless you turn it off.

## Use it

The notifier lives in the tray. The tray tooltip says whether it is connected and how many alerted
messages are unread. Closing the window keeps it running in the tray; **Quit** is in the tray menu.

When a watched message arrives, the notifier plays the sound, shows a notification, and comes to
the front over your other windows with the message's conversation open. The conversation's row
and the new message flash, and a line above the reply box says how to answer: click the box, type
the reply and press **Enter**. In a group, the reply goes to everyone in the group.

The window comes forward without taking the keyboard, so what you are typing in another program
stays there. The flashing stops when you click anywhere in the window, and the message is then
marked read in Graywolf too, which stops the sound repeating. If you are typing a reply when
another message arrives, the conversation stays where it is and a banner offers the new one;
**Show it** opens it, and what you typed is kept for the conversation you typed it in.

To reply, type in the box at the bottom and press **Enter**. The counter shows how many of the 67
characters APRS allows you have used (more if your Graywolf allows longer messages). **Send by**
sets how Graywolf sends in this conversation:

- **Graywolf's default**: Graywolf's station-wide setting. Out of the box it tries RF first and
  falls back to APRS-IS.
- **RF only**, **APRS-IS only**, or **RF and APRS-IS**.

Graywolf keeps this choice per conversation, and its own web page shows the same setting. Sending
by APRS-IS needs Graywolf's iGate to be set up with your APRS-IS passcode.

Under each message you sent, the notifier shows what Graywolf reports: queued, sent by RF or
APRS-IS, acknowledged, or no acknowledgement after its retries. A message to a group is sent once
and is never acknowledged.

A conversation marked **alert** in the list is one whose new messages sound the alert.

**Mute 1 h** silences the sound and reading aloud, here and on the speaker, for an hour;
notifications still show. Muting Windows does not silence an alert while the unmute box is ticked:
the next alert, or its repeat, unmutes the output again. Use **Mute 1 h**, or read the message. **New** starts a
conversation with any callsign or group label.

## Updates

The notifier checks GitHub for a newer version a minute after it starts and every six hours. When
there is one, a blue banner offers it: **Install and restart** downloads it, checks its signature,
and runs its installer, which closes the notifier and starts it again. It never installs by
itself, so an update cannot interrupt a net. **Settings** > **Version** shows the version running
and checks now; the tray menu has **Check for updates**, which reads **Install version …** once
one is found. The first version with the updater, 0.2.0, is installed by hand.

## What it cannot do

Graywolf keeps only messages addressed to your station's exact callsign, SSID included, and to
group labels in its list. Messages to another SSID of yours, bulletins, and other stations'
traffic never reach the notifier. Graywolf will not take a group label that matches your own base
callsign.

## When something is wrong

The header says what is happening: connecting, connected, or why the connection failed. The
notifier keeps trying, every few seconds at first and every 30 seconds after. After a refused
password it waits for new settings. **Settings** > **Log folder** opens the folder with
`notifier.log`. The log records connections, alerts (message number and callsigns, never the
text) and errors.

## Build it

On Windows, with [Rust](https://rustup.rs) (the MSVC toolchain and Visual Studio's C++ build
tools) and [Node.js](https://nodejs.org):

```powershell
npx.cmd --yes @tauri-apps/cli@2.12.3 build --bundles nsis
```

The installer lands in `target\release\bundle\nsis\`. In PowerShell, `npx.cmd` runs where `npx`
is refused because running scripts is disabled; it changes no setting. `cargo test --workspace` runs the tests.

The **Windows installer** workflow does the same on GitHub when started by hand. A version tag
`v*` also publishes a release.

## Release it

A release needs the updater's signing key, made once on the maintainer's computer. Installed copies
trust only the public half, `plugins.updater.pubkey` in `app/src-tauri/tauri.conf.json`, and refuse
an installer it did not sign. Keep the private key and its password safe: without them no update
can be published to installed copies.

```powershell
New-Item -ItemType Directory -Force $env:USERPROFILE\.tauri
npx.cmd --yes @tauri-apps/cli@2.12.3 signer generate -w $env:USERPROFILE\.tauri\graywolf-notifier.key
```

Put the key file's contents and its password in the repository's secrets
`TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` (**Settings** > **Secrets and
variables** > **Actions**), and the `.key.pub` file's contents in `pubkey`.

To release, set the version in `Cargo.toml` and `app/src-tauri/tauri.conf.json`, commit, and push
a tag `v` plus that version. The workflow refuses a tag that differs from the version, a
configuration with no public key, and a repository with no key secret. It publishes the installer,
its signature and `latest.json` (written by `tools/latest_json.py`), which installed copies read
from the newest release.

## How it is built

- `crates/gw-client/`: the Graywolf client: login, the event stream, messages, groups and routes.
  `tests/stand_in.rs` runs it against a stand-in Graywolf.
- `app/src-tauri/`: the Tauri app: the watch loop (`watcher.rs`), sound (`sound.rs`), reading
  aloud (`speech.rs` for the words and Windows' voices, `voice.rs` for where they play), network
  speakers (`cast.rs`: finding them, the Cast protocol, and the small web server a speaker fetches
  the speech from), updates (`updates.rs`), tray, settings, and the commands the window calls. `windows/hooks.nsh` makes an
  update's installer wait for the old notifier to finish closing.
- `app/ui/`: the window's page, plain HTML and JavaScript with no build step.
  `tools/ui_check.cjs` renders it in headless Chromium with made-up data.
- `docs/graywolf-api.md`: every Graywolf endpoint the notifier uses and what Graywolf does behind
  it.
