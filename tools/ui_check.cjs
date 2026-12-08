// Renders the notifier's page in headless Chromium with made-up answers in place of the notifier's
// commands, checks for script errors and a few behaviours, and saves two screenshots.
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
  const settings = { settings: { address: "http://127.0.0.1:8080", username: "kk4oda", direct: true, groups: ["AMIGOS", "NET"], sound: "chime", sound_file: "", device: "", volume: 0.8, repeat_minutes: 5, toasts: true, raise_window: false, start_with_windows: true },
    has_password: true, outputs: ["Speakers (Realtek(R) Audio)", "Speakers (USB Audio CODEC)"], default_output: "Speakers (USB Audio CODEC)" };
  window.__calls = [];
  const answers = { status, conversations, thread, settings, route: "rf_only", mark_read: null };
  window.__TAURI__ = {
    core: { invoke: async (cmd, args) => { window.__calls.push([cmd, args]); if (cmd in answers) return answers[cmd]; return null; } },
    event: { listen: async () => () => {} },
  };
})();`;

(async () => {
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
  await page.click('#conversations li');
  await page.waitForSelector('.msg');
  await page.fill('#text', 'Copy, see you on the net');
  await page.screenshot({ path: `${OUT}/messages.png` });
  const count = await page.textContent('#count');
  const route = await page.inputValue('#route');
  const sendEnabled = !(await page.isDisabled('#btn-send'));
  await page.fill('#text', 'x'.repeat(68));
  const overDisabled = await page.isDisabled('#btn-send');
  await page.click('#btn-settings');
  await page.waitForSelector('#view-settings:not([hidden])');
  await page.screenshot({ path: `${OUT}/settings.png`, fullPage: true });
  const chips = await page.$$eval('#s-groups li', (l) => l.map((x) => [x.firstChild.textContent, x.className]));
  const calls = await page.evaluate(() => window.__calls.map((c) => c[0]));
  console.log(JSON.stringify({ errors, count, route, sendEnabled, overDisabled, chips, calls }, null, 1));
  await browser.close();
})();
