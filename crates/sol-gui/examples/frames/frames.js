// Install the development screens before app.js wires up tab navigation.
document.addEventListener("readystatechange", () => {
  if (document.readyState !== "interactive") return;
  const $ = (id) => document.getElementById(id);
  // Keep the real Dashboard and its keyboard navigation. This example has no
  // profile folder, tuning commands or service installation controls.
  for (const name of ["history", "tuning", "profiles"]) $("tab-" + name).remove();
  document.querySelector(".header-tools").hidden = true;
  document.querySelector("h1").textContent = "Speed of Light · Simulation";
  $("tab-dashboard").insertAdjacentHTML("afterend", `
    <button id="tab-frames" type="button" role="tab" aria-controls="frames"
      aria-selected="false" tabindex="-1">Frames</button>`);
  $("dashboard").insertAdjacentHTML("afterbegin", `
    <section id="frame-summary" class="gpu" hidden aria-label="Simulated frames">
      <strong>Simulation · Frames</strong>
      <span id="summary-text"></span>
    </section>`);
  $("dashboard").insertAdjacentHTML("afterend", `
    <section id="frames" role="tabpanel" aria-labelledby="tab-frames" hidden>
      <h2>Frames · Simulation</h2>
      <label class="inline"><input id="monitor" type="checkbox" data-action="Toggle">
        Monitor simulated frames</label>
      <section class="gpu" aria-label="Scripted game">
        <strong>Orbit.exe · PID 258</strong>
        <p role="status" id="frame-state"></p>
        <div class="actions">
          <button data-action="Play">Start game</button>
          <button data-action="Pause">Pause</button>
          <button data-action="Retry" hidden>Retry</button>
        </div>
        <p id="measured" class="quiet"></p>
        <dl id="metrics" class="pairs"></dl>
      </section>
      <h3>Simulate a capture problem</h3>
      <div class="actions">
        <button data-action="Interrupt">Lose frames</button>
        <button data-action="Exhaust">Exhaust retries</button>
        <button data-action="Unavailable">Missing component</button>
      </div>
      <p class="quiet">Start the game to try a problem. Exhausting retries takes 36 simulated seconds.</p>
    </section>`);
  const labels = {
    displayed: "Displayed FPS",
    mean: "Mean frame time",
    low: "1% low",
    very_low: "0.1% low",
    application: "Application FPS",
  };
  const readings = Object.entries(labels).map(([key, label]) => {
    const pair = document.createElement("div");
    pair.className = "pair";
    const term = document.createElement("dt");
    term.textContent = label;
    const value = document.createElement("dd");
    pair.append(term, value);
    $("metrics").append(pair);
    return {key, value};
  });

  const buttons = [...$("frames").querySelectorAll("button")];
  function paint({enabled, state, reason, values, time, retry}) {
    $("monitor").checked = enabled;
    const status = state + " · " + reason;
    if ($("frame-state").textContent !== status) $("frame-state").textContent = status;
    const measured = time ? (state === "Paused" ? "Last measured" : "Measured") + " at " + time + " (simulation)" : "";
    $("measured").textContent = measured;
    readings.forEach(({key, value}) => {
      if (value.textContent !== values[key]) value.textContent = values[key];
    });
    $("frame-summary").hidden = !enabled;
    $("summary-text").textContent = enabled
      ? " · Orbit.exe · " + state + (time ? " · " + values.displayed + " · " + values.mean + " · " + measured : "")
      : "";
    const focused = document.activeElement;
    for (const button of buttons) {
      switch (button.dataset.action) {
        case "Play":
          button.disabled = state !== "Waiting" && state !== "Paused";
          button.textContent = state === "Paused" ? "Resume" : "Start game";
          break;
        case "Retry":
          button.hidden = !retry;
          break;
        default:
          button.disabled = state !== "Active";
      }
    }
    if (buttons.includes(focused) && (focused.disabled || focused.hidden)) {
      (buttons.find((b) => !b.disabled && !b.hidden) ?? $("monitor")).focus();
    }
  }

  // Serialize commands and refreshes so an earlier poll cannot undo a toggle.
  let pending = Promise.resolve();
  function update(action) {
    pending = pending.then(async () => {
      paint(await window.__TAURI__.core.invoke("frames", { action }));
    }).catch((error) => {
      $("frame-summary").hidden = true;
      $("measured").textContent = "";
      readings.forEach(({value}) => { value.textContent = "n/a"; });
      $("frame-state").textContent = "Simulation disconnected. Reopen the example. " + error;
    });
  }
  for (const control of [$("monitor"), ...buttons]) {
    control.addEventListener("click", () => update(control.dataset.action));
  }
  update();
  setInterval(() => update(), 250);
});
