// The notifier's window. Every request to Graywolf goes through the notifier's commands; the
// page only shows what they return and what the notifier announces.

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const $ = (id) => document.getElementById(id);

const view = {
  status: null,
  conversations: [],
  open: null, // { kind, key }
  writingNew: false,
  settings: null,
  groups: [],
  // Unsent text per conversation, so a reply typed for one station never goes to another.
  drafts: new Map(),
  // When the operator last typed in the reply box or the To box.
  lastTyped: 0,
  // Set while a conversation an alert opened waits for the operator to click in the window:
  // nothing is marked read and nothing takes the keyboard until then.
  waitingForLook: false,
  // The alert that put the reply line above the box: { kind, key, from }.
  hint: null,
  // The conversation the banner offers: { kind, key, from }.
  banner: null,
  // The stations whose direct messages alert, as the Settings form holds them.
  stations: [],
  // The network speakers found, and the saved speaker's name for when it is not among them.
  speakers: [],
  speakerName: "",
  // What the notifier knows of newer versions.
  update: null,
};

// Messages an alert announced, by id, with their conversation's key. They and their
// conversation's row flash until the operator clicks in the window while it is shown.
const flashing = new Map();

const convKey = (kind, key) => `${kind}\u0000${key}`;
const isOpen = (kind, key) => Boolean(view.open && view.open.kind === kind && view.open.key === key);

const STATUS_WORDS = {
  received: "",
  queued: "Queued",
  tx_submitted: "Going out",
  sent_rf: "Sent by RF, waiting for an acknowledgement",
  sent_is: "Sent by APRS-IS, waiting for an acknowledgement",
  awaiting_ack: "Waiting for an acknowledgement",
  acked: "Acknowledged",
  rejected: "Rejected by the other station",
  timeout: "No acknowledgement",
  sent: "Sent to the group",
  failed: "Failed",
};

function el(tag, cls, text) {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text !== undefined) e.textContent = text;
  return e;
}

function clock(iso) {
  const d = new Date(iso);
  const now = new Date();
  const hm = d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  if (d.toDateString() === now.toDateString()) return hm;
  return `${d.toLocaleDateString([], { month: "short", day: "numeric" })} ${hm}`;
}

function debounce(fn, ms) {
  let t = null;
  return (...args) => {
    clearTimeout(t);
    t = setTimeout(() => fn(...args), ms);
  };
}

function bytes(s) {
  return new TextEncoder().encode(s).length;
}

// --- status ---------------------------------------------------------------

function showStatus(status) {
  view.status = status;
  $("lamp").className = `lamp ${status.state}`;
  let text = status.message || status.state;
  if (status.state === "connected" && status.unread > 0) text += ` · ${status.unread} unread`;
  $("status-text").textContent = text;
  $("status-text").title = text;
  const muted = status.muted_for_s > 0;
  $("btn-mute").classList.toggle("on", muted);
  $("btn-mute").textContent = muted ? `Muted ${Math.ceil(status.muted_for_s / 60)} min` : "Mute 1 h";
  const notice = $("notice");
  if (status.group_errors && status.group_errors.length) {
    notice.textContent = `Graywolf would not watch a group: ${status.group_errors.join("; ")}`;
    notice.hidden = false;
  } else {
    notice.hidden = true;
  }
  updateCount();
  const ready = status.state === "connected";
  $("text").disabled = !ready || (!view.open && !view.writingNew);
  $("route").disabled = !ready || !view.open;
  updateCount();
}

// --- conversations --------------------------------------------------------

async function loadConversations() {
  try {
    view.conversations = await invoke("conversations");
  } catch {
    view.conversations = [];
  }
  renderConversations();
}
const loadConversationsSoon = debounce(loadConversations, 400);

function renderConversations() {
  const list = $("conversations");
  list.replaceChildren();
  for (const c of view.conversations) {
    const li = el("li");
    if (isOpen(c.thread_kind, c.thread_key)) li.classList.add("open");
    if ([...flashing.values()].includes(convKey(c.thread_kind, c.thread_key))) li.classList.add("flash");
    const top = el("div", "conv-top");
    top.append(el("span", "conv-name", c.alias || c.thread_key));
    top.append(el("span", "conv-kind", c.thread_kind === "tactical" ? "group" : "direct"));
    if (c.watched) {
      const bell = el("span", "conv-bell", "alert");
      bell.title = "The notifier sounds for new messages here";
      top.append(bell);
    }
    if (c.unread_count > 0) top.append(el("span", "badge", String(c.unread_count)));
    top.append(el("span", "conv-time", clock(c.last_at)));
    li.append(top);
    const who = c.thread_kind === "tactical" && c.last_sender_call ? `${c.last_sender_call}: ` : "";
    li.append(el("div", "conv-snippet", who + (c.last_snippet || "")));
    li.addEventListener("click", () => openThread(c.thread_kind, c.thread_key));
    list.append(li);
  }
  $("conversations-empty").hidden = view.conversations.length > 0;
}

// --- one conversation -----------------------------------------------------

// Opens a conversation. One an alert opened (byAlert) waits for the operator: the keyboard stays
// where it was, so keys typed for another program cannot reach the reply box.
async function openThread(kind, key, { byAlert = false } = {}) {
  keepDraft();
  view.open = { kind, key };
  view.writingNew = false;
  view.waitingForLook = byAlert;
  if (!byAlert) stopFlashing(kind, key);
  if (view.hint && !isOpen(view.hint.kind, view.hint.key)) view.hint = null;
  if (view.banner && isOpen(view.banner.kind, view.banner.key)) view.banner = null;
  $("new-to-row").hidden = true;
  $("thread-title").hidden = false;
  const conv = view.conversations.find((c) => c.thread_kind === kind && c.thread_key === key);
  $("thread-title").textContent = `${conv && conv.alias ? conv.alias : key} · ${kind === "tactical" ? "group" : "direct"}`;
  $("text").value = view.drafts.get(convKey(kind, key)) || "";
  $("text").placeholder = kind === "tactical" ? `Message to everyone in ${key}` : `Reply to ${key}`;
  if (byAlert && document.activeElement && document.activeElement !== document.body) document.activeElement.blur();
  renderConversations();
  renderAlert();
  showStatus(view.status || { state: "connecting" });
  await loadThread();
  try {
    $("route").value = await invoke("route", { kind, key });
  } catch {
    $("route").value = "";
  }
  if (!byAlert) $("text").focus();
}

// Keeps what was typed for the conversation being left.
function keepDraft() {
  const text = $("text").value;
  const k = view.writingNew ? "new" : view.open ? convKey(view.open.kind, view.open.key) : null;
  if (!k) return;
  if (text.trim()) view.drafts.set(k, text);
  else view.drafts.delete(k);
  if (view.writingNew) view.drafts.set("new-to", $("new-to").value);
}

async function loadThread() {
  if (!view.open) return;
  const { kind, key } = view.open;
  let messages = [];
  try {
    messages = await invoke("thread", { kind, key });
  } catch (e) {
    $("messages").replaceChildren(el("li", "empty", String(e)));
    return;
  }
  if (!view.open || view.open.kind !== kind || view.open.key !== key) return;
  renderThread(messages);
  markRead(messages);
}
const loadThreadSoon = debounce(loadThread, 300);

function renderThread(messages) {
  const list = $("messages");
  const atBottom = list.scrollHeight - list.scrollTop - list.clientHeight < 40;
  list.replaceChildren();
  for (const m of messages) {
    if (m.is_ack) continue;
    const li = el("li", `msg ${m.direction === "out" ? "out" : "in"}`);
    if (m.direction === "in" && m.unread) li.classList.add("unread");
    if (flashing.has(m.id)) {
      li.classList.add("flash");
      li.title = "New. Click anywhere in this window to stop the flashing.";
      li.addEventListener("click", () => $("text").focus());
    }
    const meta = el("div", "msg-meta");
    meta.append(el("span", "", m.direction === "out" ? "You" : m.from_call));
    meta.append(el("span", "", clock(m.received_at || m.created_at)));
    if (m.direction === "in" && m.source) {
      const via = el("span", "", m.source === "is" ? "APRS-IS" : "RF");
      if (m.path) via.title = `Path: ${m.path}`;
      meta.append(via);
    }
    li.append(meta);
    li.append(el("div", "msg-text", m.text));
    if (m.direction === "out") {
      let words = STATUS_WORDS[m.status] ?? m.status;
      if (m.status === "failed" && m.failure_reason) words += `: ${m.failure_reason}`;
      if (m.attempts > 1 && !["acked", "sent"].includes(m.status)) words += ` (${m.attempts} tries)`;
      li.append(el("div", `msg-meta msg-status ${m.status}`, words));
    }
    list.append(li);
  }
  if (atBottom || messages.length < 30 || view.waitingForLook) list.scrollTop = list.scrollHeight;
}

async function markRead(messages) {
  if (!document.hasFocus() || view.waitingForLook) return;
  const ids = messages.filter((m) => m.direction === "in" && m.unread).map((m) => m.id);
  if (!ids.length) return;
  try {
    await invoke("mark_read", { ids });
    loadConversationsSoon();
  } catch {
    // Graywolf will be asked again the next time the conversation is shown.
  }
}

function startNew() {
  keepDraft();
  view.open = null;
  view.writingNew = true;
  view.waitingForLook = false;
  view.hint = null;
  renderConversations();
  renderAlert();
  $("thread-title").hidden = true;
  $("new-to-row").hidden = false;
  $("messages").replaceChildren();
  $("route").value = "";
  $("text").value = view.drafts.get("new") || "";
  $("text").placeholder = "Message";
  showStatus(view.status || { state: "connecting" });
  $("new-to").value = view.drafts.get("new-to") || "";
  $("new-to").focus();
}

// --- alerts ---------------------------------------------------------------

// The notifier announces watched messages as they arrive (after the sound). The newest one's
// conversation opens, unless the operator is typing or in Settings: then a banner offers it.
async function onAlert(fresh) {
  if (!Array.isArray(fresh) || fresh.length === 0) return;
  for (const m of fresh) flashing.set(m.id, convKey(m.thread_kind, m.thread_key));
  const last = fresh[fresh.length - 1];
  const alert = { kind: last.thread_kind, key: last.thread_key, from: last.from_call };
  await loadConversations();
  const typing =
    Date.now() - view.lastTyped < 30000 &&
    [$("text"), $("new-to")].includes(document.activeElement) &&
    ($("text").value.trim() !== "" || $("new-to").value.trim() !== "");
  if (isOpen(alert.kind, alert.key)) {
    view.hint = alert;
    if (!typing) {
      view.waitingForLook = true;
      if (document.activeElement && document.activeElement !== document.body) document.activeElement.blur();
    }
    renderAlert();
    await loadThread();
  } else if ($("view-settings").hidden && !typing) {
    view.hint = alert;
    await openThread(alert.kind, alert.key, { byAlert: true });
  } else {
    view.banner = alert;
    renderAlert();
  }
}

function who(a) {
  return a.kind === "tactical" ? `${a.from} to the group ${a.key}` : a.from;
}

// The line above the reply box, the reply box's ring, and the banner.
function renderAlert() {
  const hint = $("reply-hint");
  if (view.hint && isOpen(view.hint.kind, view.hint.key)) {
    hint.textContent =
      view.hint.kind === "tactical"
        ? `New message from ${who(view.hint)}. Your reply goes to everyone in ${view.hint.key}: click the box below, type it and press Enter.`
        : `New message from ${view.hint.from}. To answer, click the box below, type your reply and press Enter.`;
    hint.hidden = false;
  } else {
    hint.hidden = true;
  }
  $("composer").classList.toggle("invite", view.waitingForLook);
  const banner = $("alert-banner");
  if (view.banner) {
    $("alert-banner-text").textContent = `New message from ${who(view.banner)}`;
    banner.hidden = false;
  } else {
    banner.hidden = true;
  }
}

function stopFlashing(kind, key) {
  const k = convKey(kind, key);
  for (const [id, c] of flashing) if (c === k) flashing.delete(id);
}

// The operator clicked in the window, or moved into the reply box: the shown conversation's
// messages stop flashing and are marked read. A key alone does not count, since the window can
// come up active while the operator types into another program.
function looked() {
  if ($("view-messages").hidden || !view.open) return;
  const k = convKey(view.open.kind, view.open.key);
  const wasFlashing = [...flashing.values()].includes(k);
  if (!wasFlashing && !view.waitingForLook) return;
  view.waitingForLook = false;
  stopFlashing(view.open.kind, view.open.key);
  renderConversations();
  renderAlert();
  loadThread();
}

async function showBannered() {
  const a = view.banner;
  if (!a) return;
  view.banner = null;
  if (!$("view-settings").hidden) closeSettings();
  view.hint = a;
  await openThread(a.kind, a.key);
}

// --- sending --------------------------------------------------------------

function maxText() {
  return (view.status && view.status.max_text) || 67;
}

function updateCount() {
  const n = bytes($("text").value);
  const max = maxText();
  $("count").textContent = `${n}/${max}`;
  $("count").classList.toggle("over", n > max);
  $("btn-send").disabled = $("text").disabled || n === 0 || n > max;
}

async function send(event) {
  event.preventDefault();
  const text = $("text").value.replace(/\s+/g, " ").trim();
  if (!text) return;
  const to = view.writingNew ? $("new-to").value.trim().toUpperCase() : view.open && view.open.key;
  if (!to) {
    $("new-to").focus();
    return;
  }
  $("btn-send").disabled = true;
  try {
    const row = await invoke("send", { to, text });
    $("text").value = "";
    if (view.writingNew) {
      view.drafts.delete("new");
      view.drafts.delete("new-to");
    } else if (view.open) {
      view.drafts.delete(convKey(view.open.kind, view.open.key));
    }
    view.hint = null;
    updateCount();
    await loadConversations();
    await openThread(row.thread_kind, row.thread_key);
  } catch (e) {
    alertLine(String(e));
  } finally {
    updateCount();
  }
}

function alertLine(text) {
  const li = el("li", "msg out");
  li.append(el("div", "msg-meta msg-status failed", text));
  $("messages").append(li);
  $("messages").scrollTop = $("messages").scrollHeight;
}

async function changeRoute() {
  if (!view.open) return;
  const { kind, key } = view.open;
  try {
    $("route").value = await invoke("set_route", { kind, key, route: $("route").value });
  } catch (e) {
    alertLine(`The route was not changed: ${e}`);
  }
}

// --- settings -------------------------------------------------------------

async function openSettings() {
  const v = await invoke("settings");
  view.settings = v.settings;
  view.groups = [...v.settings.groups];
  const s = v.settings;
  $("s-address").value = s.address;
  $("s-username").value = s.username;
  $("s-password").value = "";
  $("s-password").placeholder = v.has_password ? "Stored; type to replace" : "";
  $("s-direct").checked = s.direct;
  view.stations = [...(s.direct_from || [])];
  renderStations();
  $("s-station").textContent = (view.status && view.status.station) || "the station";
  $("s-sound").value = s.sound;
  $("s-file").value = s.sound_file;
  $("s-file-row").hidden = s.sound !== "file";
  const device = $("s-device");
  device.replaceChildren();
  const def = el("option", "", `Windows default${v.default_output ? ` (${v.default_output})` : ""}`);
  def.value = "";
  device.append(def);
  for (const name of v.outputs) {
    const o = el("option", "", name);
    o.value = name;
    device.append(o);
  }
  if (s.device && !v.outputs.includes(s.device)) {
    const o = el("option", "", `${s.device} (not connected)`);
    o.value = s.device;
    device.append(o);
  }
  device.value = s.device;
  $("s-volume").value = s.volume;
  $("s-unmute").checked = s.unmute;
  $("s-repeat").value = String(s.repeat_seconds);
  if ($("s-repeat").value !== String(s.repeat_seconds)) $("s-repeat").value = "0";
  $("s-speak").checked = s.speak;
  fillVoices(s.voice);
  view.speakers = [];
  fillSpeakers(s.speaker, s.speaker_name);
  findSpeakers();
  $("s-toasts").checked = s.toasts;
  $("s-front").checked = s.bring_to_front;
  $("s-autostart").checked = s.start_with_windows;
  $("s-error").textContent = "";
  renderGroups();
  $("view-messages").hidden = true;
  $("view-settings").hidden = false;
}

function renderGroups() {
  const list = $("s-groups");
  list.replaceChildren();
  const problems = (view.status && view.status.group_errors) || [];
  for (const g of view.groups) {
    const li = el("li", "", g);
    const problem = problems.find((p) => p.startsWith(`${g}:`));
    if (problem) {
      li.classList.add("problem");
      li.title = problem;
    }
    const x = el("button", "", "×");
    x.type = "button";
    x.title = `Stop alerting on ${g}`;
    x.addEventListener("click", () => {
      view.groups = view.groups.filter((n) => n !== g);
      renderGroups();
    });
    li.append(x);
    list.append(li);
  }
}

function renderStations() {
  const list = $("s-stations");
  list.replaceChildren();
  for (const call of view.stations) {
    const li = el("li", "", call);
    const x = el("button", "", "×");
    x.type = "button";
    x.title = `Stop alerting on direct messages from ${call}`;
    x.addEventListener("click", () => {
      view.stations = view.stations.filter((n) => n !== call);
      renderStations();
    });
    li.append(x);
    list.append(li);
  }
  $("s-stations-any").hidden = view.stations.length > 0;
  $("s-from-row").classList.toggle("off", !$("s-direct").checked);
}

function addStation() {
  const call = $("s-station-new").value.trim().toUpperCase();
  if (!call) return true;
  if (!/^[A-Z0-9]{1,6}(-[A-Z0-9]{1,2})?$/.test(call)) {
    $("s-error").textContent = `${call} is not a callsign: up to six letters and digits, and an SSID after a dash.`;
    return false;
  }
  if (!view.stations.includes(call)) view.stations.push(call);
  $("s-station-new").value = "";
  $("s-error").textContent = "";
  renderStations();
  return true;
}

function addGroup() {
  const g = $("s-group-new").value.trim().toUpperCase();
  if (!g) return;
  if (!/^[A-Z0-9-]{1,9}$/.test(g)) {
    $("s-error").textContent = `${g} is not a group label: up to nine letters, digits and dashes.`;
    return;
  }
  if (!view.groups.includes(g)) view.groups.push(g);
  $("s-group-new").value = "";
  $("s-error").textContent = "";
  renderGroups();
}

function formSettings() {
  return {
    ...view.settings,
    address: $("s-address").value,
    username: $("s-username").value,
    direct: $("s-direct").checked,
    direct_from: view.stations,
    groups: view.groups,
    sound: $("s-sound").value,
    sound_file: $("s-file").value,
    device: $("s-device").value,
    volume: Number($("s-volume").value),
    unmute: $("s-unmute").checked,
    repeat_seconds: Number($("s-repeat").value),
    speak: $("s-speak").checked,
    voice: $("s-voice").value,
    ...chosenSpeaker(),
    toasts: $("s-toasts").checked,
    bring_to_front: $("s-front").checked,
    start_with_windows: $("s-autostart").checked,
  };
}

async function saveSettings(event) {
  event.preventDefault();
  addGroup();
  if (!addStation()) return;
  if (!speakerAddressOk()) return;
  const password = $("s-password").value;
  try {
    await invoke("save_settings", { settings: formSettings(), password: password || null });
    closeSettings();
  } catch (e) {
    $("s-error").textContent = String(e);
  }
}

function closeSettings() {
  $("view-settings").hidden = true;
  $("view-messages").hidden = false;
}

async function testSound() {
  const s = formSettings();
  $("s-error").textContent = "";
  $("s-test").disabled = true;
  try {
    await invoke("test_sound", { spec: { choice: s.sound, file: s.sound_file, device: s.device, volume: s.volume, unmute: s.unmute } });
  } catch (e) {
    $("s-error").textContent = String(e);
  } finally {
    $("s-test").disabled = false;
  }
}

// --- reading aloud ---------------------------------------------------------

// The voices Windows has; the one saved stays listed even if it was removed from Windows.
async function fillVoices(chosen) {
  const select = $("s-voice");
  let voices = [];
  try {
    voices = await invoke("voices");
  } catch (e) {
    voices = [];
  }
  select.replaceChildren();
  const def = el("option", "", "Windows default voice");
  def.value = "";
  select.append(def);
  for (const name of voices) {
    const o = el("option", "", name);
    o.value = name;
    select.append(o);
  }
  if (chosen && !voices.includes(chosen)) {
    const o = el("option", "", `${chosen} (not installed)`);
    o.value = chosen;
    select.append(o);
  }
  select.value = chosen || "";
}

// A speaker given by its IP address rather than picked from those that announce themselves.
const isAddress = (speaker) => /^[0-9a-fA-F:.[\]]+$/.test(speaker) && /[.:]/.test(speaker);

// None, the speakers found, the one saved if it is not among them, and "By address".
function fillSpeakers(chosen, chosenName) {
  const select = $("s-speaker");
  select.replaceChildren();
  const add = (value, text) => {
    const o = el("option", "", text);
    o.value = value;
    select.append(o);
  };
  add("", "None");
  for (const sp of view.speakers) add(sp.id, sp.model ? `${sp.name} (${sp.model})` : sp.name);
  const address = isAddress(chosen || "");
  if (chosen && !address && !view.speakers.some((sp) => sp.id === chosen)) add(chosen, `${chosenName || "The speaker chosen"} (not found now)`);
  add("address", "By address\u2026");
  select.value = address ? "address" : chosen || "";
  if (address) $("s-speaker-address").value = chosen;
  $("s-speaker-address-row").hidden = select.value !== "address";
  view.speakerName = chosenName || "";
}

async function findSpeakers() {
  const said = $("s-speaker-said");
  said.classList.remove("error");
  said.textContent = "Looking for speakers on the network\u2026";
  $("s-speaker-find").disabled = true;
  const { speaker, speaker_name } = chosenSpeaker();
  try {
    view.speakers = await invoke("speakers");
    fillSpeakers(speaker, speaker_name);
    const n = view.speakers.length;
    said.textContent = n ? `${n} speaker${n === 1 ? "" : "s"} found.` : "No speaker answered. Pick By address to type one's IP address.";
  } catch (e) {
    said.classList.add("error");
    said.textContent = String(e);
  } finally {
    $("s-speaker-find").disabled = false;
  }
}

// What the Speaker row says: the speaker's id or address, and its name for when it is away.
function chosenSpeaker() {
  const select = $("s-speaker");
  if (select.value === "address") {
    const address = $("s-speaker-address").value.trim();
    return { speaker: address, speaker_name: address };
  }
  const found = view.speakers.find((sp) => sp.id === select.value);
  if (found) return { speaker: found.id, speaker_name: found.name };
  return { speaker: select.value, speaker_name: select.value ? view.speakerName : "" };
}

function speakerAddressOk() {
  const { speaker } = chosenSpeaker();
  if ($("s-speaker").value !== "address" || !speaker || isAddress(speaker)) return true;
  $("s-error").textContent = `${speaker} is not an IP address, such as 192.168.1.40.`;
  return false;
}

async function testVoice() {
  const s = formSettings();
  $("s-error").textContent = "";
  $("s-voice-test").disabled = true;
  try {
    await invoke("test_voice", { voice: s.voice, device: s.device, volume: s.volume, unmute: s.unmute });
  } catch (e) {
    $("s-error").textContent = String(e);
  } finally {
    $("s-voice-test").disabled = false;
  }
}

async function testSpeaker() {
  if (!speakerAddressOk()) return;
  const { speaker, speaker_name } = chosenSpeaker();
  const said = $("s-speaker-said");
  said.classList.remove("error");
  if (!speaker) {
    said.textContent = "Choose a speaker first.";
    return;
  }
  said.textContent = `Sending a sample to ${speaker_name || speaker}\u2026`;
  $("s-speaker-test").disabled = true;
  try {
    await invoke("test_speaker", { speaker, voice: $("s-voice").value });
    said.textContent = `${speaker_name || speaker} read the sample.`;
  } catch (e) {
    said.classList.add("error");
    said.textContent = String(e);
  } finally {
    $("s-speaker-test").disabled = false;
  }
}

// --- updates --------------------------------------------------------------

// The banner offers a newer version once a check has found one; Settings says the version
// running and how the last check went.
function showUpdate(u) {
  if (!u) return;
  view.update = u;
  $("s-version").textContent = `Version ${u.current}`;
  const state = $("s-update");
  state.classList.toggle("error", Boolean(u.error));
  if (u.installing) state.textContent = `Installing version ${u.available}`;
  else if (u.checking) state.textContent = "Checking";
  else if (u.error) state.textContent = u.error;
  else if (u.available) state.textContent = `Version ${u.available} is available`;
  else if (u.checked_at) state.textContent = `Up to date, checked ${clock(new Date(u.checked_at * 1000).toISOString())}`;
  else state.textContent = "";
  $("s-check").disabled = u.checking || u.installing;
  const banner = $("update-banner");
  if (u.installing) {
    $("update-banner-text").textContent = `Installing version ${u.available}. The notifier closes and starts again by itself.`;
    $("update-install").hidden = true;
    banner.hidden = false;
  } else if (u.available) {
    $("update-banner-text").textContent = u.error
      ? u.error
      : `Version ${u.available} of the notifier is ready to install.`;
    $("update-banner-text").title = u.notes || "";
    $("update-install").hidden = false;
    banner.hidden = false;
  } else {
    banner.hidden = true;
  }
}

async function installUpdate() {
  $("update-install").disabled = true;
  try {
    await invoke("install_update");
  } catch (e) {
    showUpdate({ ...view.update, error: String(e) });
  } finally {
    $("update-install").disabled = false;
  }
}

// --- wiring ---------------------------------------------------------------

function wire() {
  $("btn-settings").addEventListener("click", openSettings);
  $("btn-graywolf").addEventListener("click", () => invoke("open_graywolf"));
  $("btn-mute").addEventListener("click", () => {
    const muted = view.status && view.status.muted_for_s > 0;
    invoke("mute", { minutes: muted ? 0 : 60 });
  });
  $("btn-new").addEventListener("click", startNew);
  $("composer").addEventListener("submit", send);
  $("text").addEventListener("input", () => {
    view.lastTyped = Date.now();
    updateCount();
  });
  $("new-to").addEventListener("input", () => {
    view.lastTyped = Date.now();
  });
  document.addEventListener("pointerdown", looked, true);
  $("text").addEventListener("focus", looked);
  $("reply-hint").addEventListener("click", () => $("text").focus());
  $("alert-banner-show").addEventListener("click", showBannered);
  $("new-to").addEventListener("keydown", (e) => {
    if (e.key === "Enter") {
      e.preventDefault();
      $("text").focus();
    }
  });
  $("route").addEventListener("change", changeRoute);
  $("settings-form").addEventListener("submit", saveSettings);
  $("s-cancel").addEventListener("click", closeSettings);
  $("s-folder").addEventListener("click", () => invoke("open_folder"));
  $("s-group-add").addEventListener("click", addGroup);
  $("s-station-add").addEventListener("click", addStation);
  $("s-station-new").addEventListener("keydown", (e) => {
    if (e.key === "Enter") {
      e.preventDefault();
      addStation();
    }
  });
  $("s-direct").addEventListener("change", renderStations);
  $("s-check").addEventListener("click", async () => showUpdate(await invoke("check_update")));
  $("update-install").addEventListener("click", installUpdate);
  $("s-group-new").addEventListener("keydown", (e) => {
    if (e.key === "Enter") {
      e.preventDefault();
      addGroup();
    }
  });
  $("s-sound").addEventListener("change", () => {
    $("s-file-row").hidden = $("s-sound").value !== "file";
  });
  $("s-test").addEventListener("click", testSound);
  $("s-voice-test").addEventListener("click", testVoice);
  $("s-speaker-find").addEventListener("click", findSpeakers);
  $("s-speaker-test").addEventListener("click", testSpeaker);
  $("s-speaker").addEventListener("change", () => {
    $("s-speaker-address-row").hidden = $("s-speaker").value !== "address";
    $("s-speaker-said").textContent = "";
    $("s-error").textContent = "";
  });
  window.addEventListener("focus", () => loadThreadSoon());
}

async function start() {
  wire();
  await listen("gw-status", (e) => showStatus(e.payload));
  await listen("gw-refresh", () => {
    loadConversations();
    loadThreadSoon();
  });
  await listen("gw-alert", (e) => onAlert(e.payload));
  await listen("gw-update", (e) => showUpdate(e.payload));
  showUpdate(await invoke("update_status"));
  await listen("gw-change", (e) => {
    loadConversationsSoon();
    const m = e.payload.message;
    // Read in Graywolf's own page, or deleted there: nothing left to flash for.
    if ((!m || !m.unread) && flashing.delete(e.payload.id)) {
      if (view.banner && ![...flashing.values()].includes(convKey(view.banner.kind, view.banner.key))) view.banner = null;
      renderAlert();
    }
    if (!view.open) return;
    if (!m || (m.thread_kind === view.open.kind && m.thread_key === view.open.key)) loadThreadSoon();
  });
  showStatus(await invoke("status"));
  if (view.status.state === "unconfigured") {
    openSettings();
  } else {
    loadConversations();
  }
  // Mute's countdown in the header.
  setInterval(async () => {
    if (view.status && view.status.muted_for_s > 0) showStatus(await invoke("status"));
  }, 30000);
}

start();
