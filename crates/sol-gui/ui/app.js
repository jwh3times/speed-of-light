// The window: asks the GUI core for its latest views once a second and hands each part to its
// component. The core polls the service whether the window is open or not; this only reads what
// it found, so the window never waits on the pipe. A control's `command` event runs one core
// command, and the view it returns is shown at once.

import { focusTrail, restoreFocus, setText } from "./components.js";
import "./tuning.js";
import "./profiles.js";
import "./history.js";

const invoke = window.__TAURI__.core.invoke;
const POLL_MS = 1000;

const $ = (selector) => document.querySelector(selector);
const announcer = $("#announce");
const serviceBanner = $("sol-service-banner");
const policyWarning = $("#policy-warning");
const policySummary = $("#policy-summary");
const guardBanner = $("sol-guard-banner");
const startupProfile = $("sol-startup-profile");
const backends = $("sol-backends");
const gpus = $("#gpus");
const devicePicker = $("#device");
const stock = $("#stock");
const returnFans = $("#return-fans");
const error = $("#error");
const result = $("sol-result");
const panel = $("sol-tuning-panel");
const manager = $("sol-profile-manager");
const notice = $("sol-notice");
const question = $("sol-question");
const historyGraphs = $("sol-history");
const historyPanel = $("#history");

/** The core's status line, announced when it changes: never the readings. */
let lastStatusLine = null;
/**
 * The number of the last result announced, so a screen reader hears each apply's outcome once,
 * and a second apply that comes out the same is heard too.
 */
let lastResult = null;

/** What `say` is about to put in the live region, and its timer. */
let saying = null;

/**
 * Say `text` through the live region. It is emptied first and filled a moment later, so the same
 * words said again (the same result twice) are a change a screen reader announces: set at once,
 * the browser would see no change. Words said in that moment (the service's state and a result
 * in the same poll) are said together, not one over the other.
 */
function say(text) {
  if (saying) {
    clearTimeout(saying.timer);
    text = `${saying.text} ${text}`;
  }
  announcer.textContent = "";
  const timer = setTimeout(() => {
    announcer.textContent = text;
    saying = null;
  }, 100);
  saying = { text, timer };
}

function announce(view) {
  if (view.status_line === lastStatusLine) return;
  // Announce warnings even when the first poll already found them.
  if (lastStatusLine !== null || view.policy_warning || view.guard) say(view.status_line);
  lastStatusLine = view.status_line;
}

function renderGpus(devices, connected) {
  const none = $("#no-gpus");
  none.hidden = devices.length > 0;
  const why = connected ? "The service has no GPU to show." : "No GPU to show until the service answers.";
  if (none.textContent !== why) none.textContent = why;
  const cards = new Map([...gpus.children].map((c) => [c.dataset.device, c]));
  const wanted = devices.map((d) => {
    let card = cards.get(d.id);
    if (!card) {
      card = document.createElement("sol-gpu-card");
      card.dataset.device = d.id;
    }
    return [card, d];
  });
  const order = wanted.map(([card]) => card);
  if (order.length !== gpus.children.length || order.some((card, i) => gpus.children[i] !== card)) {
    gpus.replaceChildren(...order);
  }
  for (const [card, d] of wanted) card.update(d);
}

function render(view) {
  if (view === null) return; // the first poll hasn't finished
  const connected = view.service.state === "connected";
  setVersion(connected ? `Service ${view.service.service_version}` : "");
  serviceBanner.update(view.service);
  setText(policySummary, view.policy_summary);
  policyWarning.hidden = !view.policy_warning;
  setText(policyWarning.querySelector(".banner-fix"), view.policy_warning ?? "");
  guardBanner.update(view.guard, view.controls_enabled);
  renderGpus(view.devices, connected);
  startupProfile.update(view.startup_profile);
  backends.update(view.backends);
  announce(view);
}

function renderDevices(t) {
  const key = t.devices.map((d) => `${d.id}=${d.label}`).join("\n");
  if (devicePicker.dataset.key !== key) {
    devicePicker.replaceChildren(
      ...t.devices.map((d) => Object.assign(document.createElement("option"), { value: d.id, textContent: d.label })),
    );
    devicePicker.dataset.key = key;
  }
  if (t.selected !== null && document.activeElement !== devicePicker) devicePicker.value = t.selected;
  devicePicker.disabled = !t.enabled || t.devices.length === 0;
  stock.disabled = !t.enabled || t.selected === null;
  returnFans.disabled = stock.disabled;
}

function renderTuning(t) {
  if (t === null) return; // the first poll hasn't finished
  renderDevices(t);
  panel.update(t);
  manager.update(t);
  notice.update(t.notice);
  result.update(t.result, t.can_apply);
  question.update(t.question);
  const number = t.result?.number ?? null;
  if (number !== lastResult) {
    if (t.result) say(`${t.result.title}. ${t.result.summary}`);
    lastResult = number;
  }
}

function setVersion(text) {
  const p = $("#service-version");
  if (p.textContent !== text) p.textContent = text;
}

function showError(message) {
  error.hidden = !message;
  if (error.textContent !== (message ?? "")) error.textContent = message ?? "";
}

async function refresh() {
  const trail = focusTrail();
  try {
    render(await invoke("view"));
    renderTuning(await invoke("tuning"));
  } catch (e) {
    console.error("view", e);
  }
  restoreFocus(trail);
  try {
    await refreshHistory();
  } catch (e) {
    console.error("history", e);
  }
}

/** The history graphs, only while their screen shows: an hour of readings is a lot to send. */
async function refreshHistory() {
  if (historyPanel.hidden) return;
  historyGraphs.update(await invoke("history"));
}

/** Run one core command and show the panel it returns, or why it didn't happen. */
async function run(name, args = {}) {
  const trail = focusTrail();
  try {
    const t = await invoke(name, args);
    showError(null);
    if (t) renderTuning(t);
    // A new profile opens in the tuning panel, to set it up, with the focus on its name.
    if (name === "create_profile") {
      selectTab($("#tab-tuning"));
      panel.focusDraft();
    }
    // The graphs follow the GPU the picker selects.
    if (name === "select_device") await refreshHistory();
  } catch (e) {
    showError(String(e));
    renderTuning(await invoke("tuning"));
  }
  restoreFocus(trail);
}

document.addEventListener("command", (e) => run(e.detail.name, e.detail.args));
devicePicker.addEventListener("change", () => run("select_device", { id: devicePicker.value }));
// The core checks the displayed ID against its latest selection before recovery.
stock.addEventListener("click", () => run("reset", { device: devicePicker.value }));
returnFans.addEventListener("click", () => run("return_fans", { device: devicePicker.value }));

// The service's reply is announced: the banner it would sit in goes once the guard is clear.
document.addEventListener("clear-guard", async () => {
  let said;
  try {
    said = await invoke("clear_guard");
  } catch (e) {
    said = `Not cleared: ${e}`;
    guardBanner.showResult(said);
  }
  // After the refresh, so the status line it announces doesn't replace the reply.
  await refresh();
  say(said);
});

// The screens: Dashboard, History, Tuning and Profiles, as tabs. The arrow keys move between
// them, and Home and End go to the first and the last.
const tabs = [...document.querySelectorAll('[role="tab"]')];
function selectTab(tab) {
  for (const t of tabs) {
    const selected = t === tab;
    t.setAttribute("aria-selected", String(selected));
    t.tabIndex = selected ? 0 : -1;
    document.getElementById(t.getAttribute("aria-controls")).hidden = !selected;
  }
  refreshHistory().catch((e) => console.error("history", e));
}
for (const tab of tabs) {
  tab.addEventListener("click", () => selectTab(tab));
  tab.addEventListener("keydown", (e) => {
    const here = tabs.indexOf(tab);
    const to = { ArrowRight: here + 1, ArrowLeft: here - 1, Home: 0, End: tabs.length - 1 }[e.key];
    if (to === undefined) return;
    e.preventDefault();
    const next = tabs[(to + tabs.length) % tabs.length];
    selectTab(next);
    next.focus();
  });
}

refresh();
setInterval(refresh, POLL_MS);
