// Renders the notifier's page in headless Chromium with made-up answers in place of the notifier's
// commands, checks for script errors and a few behaviours (an alert among them), and saves
// screenshots. It prints what it found and exits 1 when a check fails.
// Run: node tools/ui_check.cjs app/ui <output folder>   (needs Playwright with Chromium)
const { chromium } = require('playwright');
const fs = require('fs');
const path = require('path');
const UI = process.argv[2];
const OUT = process.argv[3];

const stub = `
(() => {
  const now = new Date();
  const ago = (min) => new Date(now - min * 60000).toISOString();
  const status = { state: "connected", message: "Connected to Graywolf 0.14.14 as KK4ODA-10", graywolf: "0.14.14",
    station: "KK4ODA-10", max_text: 67, group_errors: ["NET: tactical callsign must differ from the primary operator callsign"], unread: 2, muted_for_s: 0 };
  const conversations = [
    { thread_kind: "tactical", thread_key: "AMIGOS", alias: null, last_at: ago(2), last_snippet: "Net starts at 2000 on 146.52", last_sender_call: "W4TGA", unread_count: 1, total_count: 6, participant_count: 4, archived: false, watched: true },
    { thread_kind: "dm", thread_key: "ND1J", alias: null, last_at: ago(30), last_snippet: "QSL, 73", last_sender_call: "ND1J", unread_count: 1, total_count: 3, archived: false, watched: true },
    { thread_kind: "dm", thread_key: "WC4Y-7", alias: null, last_at: ago(60*30), last_snippet: "Testing from the mobile", last_sender_call: "WC4Y-7", unread_count: 0, total_count: 2, archived: false, watched: true },
  ];
  const thread = [
    { id: 1, direction: "in", status: "received", from_call: "KE4QCM", to_call: "AMIGOS", text: "Anyone on tonight?", created_at: ago(50), source: "rf", path: "WIDE1-1", unread: false, thread_kind: "tactical", thread_key: "AMIGOS", attempts: 0 },
    { id: 2, direction: "out", status: "sent", from_call: "KK4ODA-10", to_call: "AMIGOS", text: "Yes, from the shack", created_at: ago(48), unread: false, thread_kind: "tactical", thread_key: "AMIGOS", attempts: 1 },
    { id: 3, direction: "in", status: "received", from_call: "W4TGA", to_call: "AMIGOS", text: "Net starts at 2000 on 146.52", created_at: ago(2), source: "is", unread: true, thread_kind: "tactical", thread_key: "AMIGOS", attempts: 0 },
  ];
  const nd1j = [
    { id: 7, direction: "out", status: "acked", from_call: "KK4ODA-10", to_call: "ND1J", text: "Are you on 40 tonight?", created_at: ago(40), unread: false, thread_kind: "dm", thread_key: "ND1J", attempts: 1 },
    { id: 8, direction: "in", status: "received", from_call: "ND1J", to_call: "KK4ODA-10", text: "QSL, 73", created_at: ago(1), source: "rf", path: "WIDE1-1", unread: true, thread_kind: "dm", thread_key: "ND1J", attempts: 0 },
  ];
  const settings = { settings: { address: "http://127.0.0.1:8080", username: "kk4oda", direct: true, groups: ["AMIGOS", "NET"], sound: "chime", sound_file: "", device: "", volume: 0.8, unmute: true, repeat_seconds: 300, speak: false, voice: "", speaker: "office-id", speaker_name: "Office display", toasts: true, bring_to_front: true, start_with_windows: true, direct_from: ["ND1J"] },
    has_password: true, outputs: ["Speakers (Realtek(R) Audio)", "Speakers (USB Audio CODEC)"], default_output: "Speakers (USB Audio CODEC)" };
  window.__calls = [];
  const update = { current: "0.2.0", available: "0.2.1", notes: "Fixes", checking: false, installing: false, checked_at: Math.floor(now / 1000), error: null };
  const answers = { status, conversations, thread: (a) => (a.key === "ND1J" ? nd1j : thread), settings, route: "rf_only", mark_read: null,
    update_status: update, check_update: { ...update, available: null },
    voices: ["Microsoft David Desktop - English (United States)", "Microsoft Zira Desktop - English (United States)"],
    speakers: [{ id: "kitchen-id", name: "Kitchen speaker", model: "Google Nest Mini", addr: "192.168.1.31:8009" }],
    test_voice: null, test_speaker: null };
  const listeners = {};
  window.__emit = (name, payload) => (listeners[name] || []).forEach((f) => f({ payload }));
  window.__TAURI__ = {
    core: { invoke: async (cmd, args) => { window.__calls.push([cmd, args]); const a = answers[cmd]; return typeof a === "function" ? a(args) : a ?? null; } },
    event: { listen: async (name, f) => { (listeners[name] ||= []).push(f); return () => {}; } },
  };
})();`;

async function main() {
  const browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 960, height: 640 }, deviceScaleFactor: 1 });
  const errors = [];
  page.on('pageerror', (e) => errors.push(String(e)));
  page.on('console', (m) => { if (m.type() === 'error') errors.push(m.text()); });
  await page.route('http://notifier.test/**', (route) => {
    const file = path.join(UI, new URL(route.request().url()).pathname);
    const type = file.endsWith('.js') ? 'text/javascript' : file.endsWith('.css') ? 'text/css' : 'text/html';
    route.fulfill({ body: fs.readFileSync(file), contentType: type });
  });
  await page.addInitScript(stub);
  await page.goto('http://notifier.test/index.html');
  await page.waitForSelector('#conversations li');
  const checks = {};
  const settle = () => page.waitForTimeout(150);
  const reads = () => page.evaluate(() => window.__calls.filter((c) => c[0] === 'mark_read').length);
  const state = () => page.evaluate(() => ({
    title: document.getElementById('thread-title').textContent,
    flashingMessages: [...document.querySelectorAll('.msg.flash .msg-text')].map((e) => e.textContent),
    flashingRows: [...document.querySelectorAll('#conversations li.flash .conv-name')].map((e) => e.textContent),
    hint: document.getElementById('reply-hint').hidden ? null : document.getElementById('reply-hint').textContent,
    invite: document.getElementById('composer').classList.contains('invite'),
    banner: document.getElementById('alert-banner').hidden ? null : document.getElementById('alert-banner-text').textContent,
    focused: document.activeElement ? document.activeElement.id || document.activeElement.tagName : null,
    text: document.getElementById('text').value,
  }));

  // 1. A group message arrives with nothing open: its conversation opens, it flashes, the
  //    keyboard stays out of the reply box, and nothing is marked read until a click.
  const amigos = { id: 3, direction: 'in', from_call: 'W4TGA', to_call: 'AMIGOS', text: 'Net starts at 2000 on 146.52', thread_kind: 'tactical', thread_key: 'AMIGOS', unread: true };
  const readsBefore = await reads();
  await page.evaluate((m) => window.__emit('gw-alert', [m]), amigos);
  await settle();
  const a1 = await state();
  checks.alertOpens = a1.title.startsWith('AMIGOS');
  checks.alertFlashes = a1.flashingMessages.length === 1 && a1.flashingRows.join() === 'AMIGOS';
  checks.alertSaysHow = Boolean(a1.hint && a1.hint.includes('everyone in AMIGOS')) && a1.invite;
  checks.alertKeepsKeyboard = a1.focused !== 'text';
  checks.alertWaitsToMarkRead = (await reads()) === readsBefore;
  await page.screenshot({ path: `${OUT}/alert.png` });
  await page.click('#messages');
  await settle();
  const a2 = await state();
  checks.clickStopsFlashing = a2.flashingMessages.length === 0 && a2.flashingRows.length === 0 && !a2.invite && a2.hint !== null;
  checks.clickMarksRead = (await reads()) > readsBefore;

  // 2. The operator is typing a reply when a direct message from another station arrives:
  //    the conversation stays, a banner offers the new one, and the draft is kept for AMIGOS.
  await page.click('#text');
  await page.type('#text', 'Copy, I will be there');
  const nd = { id: 8, direction: 'in', from_call: 'ND1J', to_call: 'KK4ODA-10', text: 'QSL, 73', thread_kind: 'dm', thread_key: 'ND1J', unread: true };
  await page.evaluate((m) => window.__emit('gw-alert', [m]), nd);
  await settle();
  const b1 = await state();
  checks.typingStays = b1.title.startsWith('AMIGOS') && b1.text === 'Copy, I will be there' && b1.focused === 'text';
  checks.bannerOffers = b1.banner === 'New message from ND1J' && b1.flashingRows.join() === 'ND1J';
  await page.screenshot({ path: `${OUT}/banner.png` });
  if (b1.banner) await page.click('#alert-banner-show');
  await settle();
  const b2 = await state();
  checks.bannerOpens = b2.title.startsWith('ND1J') && b2.banner === null && b2.text === '' && Boolean(b2.hint && b2.hint.includes('ND1J'));
  await page.click('#conversations li');
  await settle();
  checks.draftKept = (await state()).text === 'Copy, I will be there';

  await page.click('#conversations li');
  await page.waitForSelector('.msg');
  await page.fill('#text', 'Copy, see you on the net');
  await page.screenshot({ path: `${OUT}/messages.png` });
  const count = await page.textContent('#count');
  const route = await page.inputValue('#route');
  const sendEnabled = !(await page.isDisabled('#btn-send'));
  await page.fill('#text', 'x'.repeat(68));
  const overDisabled = await page.isDisabled('#btn-send');
  // 3. A newer version: the banner offers it. Settings names the version running.
  checks.updateOffered = (await page.textContent('#update-banner-text')).includes('0.2.1') && !(await page.isHidden('#update-banner'));

  await page.click('#btn-settings');
  await page.waitForSelector('#view-settings:not([hidden])');
  checks.versionShown = (await page.textContent('#s-version')) === 'Version 0.2.0';

  // 4. The stations whose direct messages alert.
  const stations = () => page.$$eval('#s-stations li', (l) => l.map((x) => x.firstChild.textContent));
  checks.stationsListed = (await stations()).join() === 'ND1J' && (await page.isHidden('#s-stations-any'));
  await page.fill('#s-station-new', 'wc4y-7');
  await page.press('#s-station-new', 'Enter');
  await page.fill('#s-station-new', 'TOOLONG1');
  await page.click('#s-station-add');
  checks.stationsChecked = (await stations()).join() === 'ND1J,WC4Y-7' && (await page.textContent('#s-error')).includes('not a callsign');
  await page.fill('#s-station-new', '');
  await page.screenshot({ path: `${OUT}/settings.png`, fullPage: true });
  await page.click('#s-direct');
  checks.stationsGreyWithoutDirect = await page.$eval('#s-from-row', (e) => e.classList.contains('off'));
  await page.click('#s-direct');
  await page.click('#s-check');
  await settle();
  checks.checkSaysUpToDate = (await page.textContent('#s-update')).startsWith('Up to date') && (await page.isHidden('#update-banner'));

  // 5. Repeat, reading aloud and the network speaker.
  checks.repeatShown = (await page.inputValue('#s-repeat')) === '300';
  const options = (id) => page.$$eval(`#${id} option`, (l) => l.map((o) => o.textContent));
  checks.voicesListed = (await options('s-voice')).length === 3 && (await page.inputValue('#s-voice')) === '';
  const speakerOptions = await options('s-speaker');
  checks.speakersListed = speakerOptions.includes('Kitchen speaker (Google Nest Mini)')
    && speakerOptions.includes('Office display (not found now)') && (await page.inputValue('#s-speaker')) === 'office-id'
    && (await page.textContent('#s-speaker-said')) === '1 speaker found.';
  await page.selectOption('#s-speaker', 'kitchen-id');
  await page.click('#s-speaker-test');
  await settle();
  const tested = await page.evaluate(() => window.__calls.filter((c) => c[0] === 'test_speaker').map((c) => c[1].speaker));
  checks.speakerTested = tested.join() === 'kitchen-id' && (await page.textContent('#s-speaker-said')) === 'Kitchen speaker read the sample.';
  checks.unmuteShown = await page.isChecked('#s-unmute');
  await page.click('#s-test');
  await settle();
  const soundTest = await page.evaluate(() => window.__calls.filter((c) => c[0] === 'test_sound').map((c) => c[1].spec.unmute));
  checks.unmuteTested = soundTest.join() === 'true';
  await page.uncheck('#s-unmute');
  await page.selectOption('#s-repeat', '30');
  await page.check('#s-speak');
  await page.selectOption('#s-voice', 'Microsoft Zira Desktop - English (United States)');
  checks.addressHidden = await page.isHidden('#s-speaker-address-row');
  await page.selectOption('#s-speaker', 'address');
  checks.addressShown = !(await page.isHidden('#s-speaker-address-row'));
  await page.fill('#s-speaker-address', 'kitchen');
  await page.click('#settings-form button[type=submit]');
  await settle();
  const saves = () => page.evaluate(() => window.__calls.filter((c) => c[0] === 'save_settings').map((c) => c[1].settings));
  checks.addressChecked = (await saves()).length === 0 && (await page.textContent('#s-error')).includes('not an IP address');
  await page.fill('#s-speaker-address', '192.168.1.40');
  await page.screenshot({ path: `${OUT}/settings-speech.png`, fullPage: true });
  await page.click('#settings-form button[type=submit]');
  await settle();
  const saved = await saves();
  checks.stationsSaved = JSON.stringify(saved.map((x) => x.direct_from)) === JSON.stringify([['ND1J', 'WC4Y-7']]);
  const last = saved[saved.length - 1] || {};
  checks.speechSaved = last.repeat_seconds === 30 && last.speak === true && last.speaker === '192.168.1.40'
    && last.voice === 'Microsoft Zira Desktop - English (United States)' && !('repeat_minutes' in last)
    && last.unmute === false;
  await page.click('#btn-settings');
  await page.waitForSelector('#view-settings:not([hidden])');
  const chips = await page.$$eval('#s-groups li', (l) => l.map((x) => [x.firstChild.textContent, x.className]));
  const calls = await page.evaluate(() => window.__calls.map((c) => c[0]));
  console.log(JSON.stringify({ errors, checks, count, route, sendEnabled, overDisabled, chips, calls }, null, 1));
  await browser.close();
  const failed = Object.entries(checks).filter(([, ok]) => !ok).map(([name]) => name);
  if (errors.length || failed.length) {
    console.log(`FAILED: ${[...failed, ...errors].join(', ')}`);
    process.exit(1);
  }
}

main().catch((e) => {
  console.log(`FAILED: the check stopped: ${String(e).split('\n')[0]}`);
  process.exit(1);
});
