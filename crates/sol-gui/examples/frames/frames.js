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
      <fieldset id="targets" disabled>
        <legend>Scripted windows</legend>
        <label>Foreground <select id="foreground"></select></label>
        <p class="quiet">Orbit is a game. Puzzle needs Always include. Splash only presents briefly.</p>
        <label>Running instance <select id="instance"></select></label>
        <label>Automatic targeting for this executable
          <select id="rule">
            <option value="Default">Default</option>
            <option value="Include">Always include</option>
            <option value="Exclude">Always exclude</option>
          </select>
        </label>
        <div class="actions">
          <button id="lock">Lock instance</button>
          <button id="release">Return to automatic</button>
          <button id="restart">Restart instance</button>
        </div>
        <p id="preference-warning" role="alert" hidden></p>
      </fieldset>
      <section class="gpu" aria-label="Scripted game">
        <strong id="frame-target"></strong>
        <p role="status" id="frame-state"></p>
        <div class="actions">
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
      <p class="quiet">Try a problem during active monitoring. Exhausting retries takes 36 simulated seconds.</p>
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

  const buttons = [...$("frames").querySelectorAll("button[data-action]")];
  const key = (id) => id ? JSON.stringify(id) : "";
  let catalog = [];
  function showRule() {
    const current = catalog[$("instance").selectedIndex];
    if (current && $("rule").value !== current.rule) $("rule").value = current.rule;
  }
  function showWindows(windows, foreground) {
    // Leave native selects intact while the user navigates them between polls.
    if (windows.some((w, i) => key(w.id) !== key(catalog[i]?.id))) {
      const index = Math.max(0, $("instance").selectedIndex);
      const options = () => windows.map(w => new Option(w.label, key(w.id)));
      $("foreground").replaceChildren(new Option("No game in focus", ""), ...options());
      $("instance").replaceChildren(...options());
      $("instance").selectedIndex = index;
    }
    catalog = windows;
    if ($("foreground").value !== key(foreground)) $("foreground").value = key(foreground);
    showRule();
  }
  function paint({enabled, state, reason, values, time, retry, windows, foreground,
                  locked, gaps, target, preference_warning}) {
    const focused = document.activeElement;
    if (!enabled && $("targets").contains(focused)) $("monitor").focus();
    else if (!locked && focused === $("release")) $("lock").focus();
    showWindows(windows, foreground);
    $("targets").disabled = !enabled;
    $("release").disabled = !locked;
    const warning = $("preference-warning");
    if (warning.textContent !== (preference_warning ?? "")) {
      warning.hidden = !preference_warning;
      warning.textContent = preference_warning ?? "";
    }
    const selection = (locked ? "Locked" : "Automatic") + (target ? " · " + target : "")
      + (gaps ? " · Gaps: " + gaps : "");
    $("frame-target").textContent = selection;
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
      ? " · " + selection + " · " + state + (time ? " · " + values.displayed + " · " + values.mean + " · " + measured : "")
      : "";
    for (const button of buttons) {
      switch (button.dataset.action) {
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
  const instance = () => JSON.parse($("instance").value);
  $("foreground").onchange = () => update({Focus: JSON.parse($("foreground").value || "null")});
  $("instance").onchange = showRule;
  $("rule").onchange = () => update({SetRule: [instance(), $("rule").value]});
  $("lock").onclick = () => update({Lock: instance()});
  $("release").onclick = () => update("Release");
  $("restart").onclick = () => update({Restart: instance()});
  update();
  setInterval(() => update(), 250);
});
