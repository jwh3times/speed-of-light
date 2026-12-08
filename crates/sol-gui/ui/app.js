// The window: asks the GUI core for its latest view once a second and hands each part to its
// component. The core polls the service whether the window is open or not; this only reads what
// it found, so the window never waits on the pipe.

import "./components.js";

const invoke = window.__TAURI__.core.invoke;
const POLL_MS = 1000;

const $ = (selector) => document.querySelector(selector);
const announcer = $("#announce");
const serviceBanner = $("sol-service-banner");
const guardBanner = $("sol-guard-banner");
const startupProfile = $("sol-startup-profile");
const backends = $("sol-backends");
const gpus = $("#gpus");

/** The core's status line, announced when it changes: never the readings. */
let lastStatusLine = null;

function announce(view) {
  if (view.status_line === lastStatusLine) return;
  // Not on the first view: the page itself says that much.
  if (lastStatusLine !== null) announcer.textContent = view.status_line;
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
  guardBanner.update(view.guard, view.controls_enabled);
  renderGpus(view.devices, connected);
  startupProfile.update(view.startup_profile);
  backends.update(view.backends);
  announce(view);
}

function setVersion(text) {
  const p = $("#service-version");
  if (p.textContent !== text) p.textContent = text;
}

async function refresh() {
  try {
    render(await invoke("view"));
  } catch (e) {
    console.error("view", e);
  }
}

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
  announcer.textContent = said;
});

refresh();
setInterval(refresh, POLL_MS);
