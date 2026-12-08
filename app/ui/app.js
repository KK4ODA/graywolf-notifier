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
};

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
    if (view.open && view.open.kind === c.thread_kind && view.open.key === c.thread_key) li.classList.add("open");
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

async function openThread(kind, key) {
  view.open = { kind, key };
  view.writingNew = false;
  $("new-to-row").hidden = true;
  $("thread-title").hidden = false;
  const conv = view.conversations.find((c) => c.thread_kind === kind && c.thread_key === key);
  $("thread-title").textContent = `${conv && conv.alias ? conv.alias : key} · ${kind === "tactical" ? "group" : "direct"}`;
  renderConversations();
  showStatus(view.status || { state: "connecting" });
  await loadThread();
  try {
    $("route").value = await invoke("route", { kind, key });
  } catch {
    $("route").value = "";
  }
  $("text").focus();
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
  if (atBottom || messages.length < 30) list.scrollTop = list.scrollHeight;
}

async function markRead(messages) {
  if (!document.hasFocus()) return;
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
  view.open = null;
  view.writingNew = true;
  renderConversations();
  $("thread-title").hidden = true;
  $("new-to-row").hidden = false;
  $("messages").replaceChildren();
  $("route").value = "";
  showStatus(view.status || { state: "connecting" });
  $("new-to").value = "";
  $("new-to").focus();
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
  $("s-repeat").value = String(s.repeat_minutes);
  if ($("s-repeat").value !== String(s.repeat_minutes)) $("s-repeat").value = "0";
  $("s-toasts").checked = s.toasts;
  $("s-raise").checked = s.raise_window;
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
    groups: view.groups,
    sound: $("s-sound").value,
    sound_file: $("s-file").value,
    device: $("s-device").value,
    volume: Number($("s-volume").value),
    repeat_minutes: Number($("s-repeat").value),
    toasts: $("s-toasts").checked,
    raise_window: $("s-raise").checked,
    start_with_windows: $("s-autostart").checked,
  };
}

async function saveSettings(event) {
  event.preventDefault();
  addGroup();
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
    await invoke("test_sound", { spec: { choice: s.sound, file: s.sound_file, device: s.device, volume: s.volume } });
  } catch (e) {
    $("s-error").textContent = String(e);
  } finally {
    $("s-test").disabled = false;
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
  $("text").addEventListener("input", updateCount);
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
  window.addEventListener("focus", () => loadThreadSoon());
}

async function start() {
  wire();
  await listen("gw-status", (e) => showStatus(e.payload));
  await listen("gw-refresh", () => {
    loadConversations();
    loadThreadSoon();
  });
  await listen("gw-alert", () => loadConversationsSoon());
  await listen("gw-change", (e) => {
    loadConversationsSoon();
    const m = e.payload.message;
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
