// The tuning panel, the apply results and the question dialog. Like the dashboard, each takes the
// part of the view the GUI core built and only places it (ADR 0005): the bounds, the words and
// which buttons to offer all come from the core. A control asks the core through a `command`
// event; app.js sends it and hands the new view back.
//
// Controls are updated in place, and a control the user is in is never overwritten by the poll,
// so a drag or a half-typed number survives it.

import { button, command, el, focusTrail, icon, restoreFocus, setText, setValue, uniqueId } from "./components.js";
import { FanEditor } from "./fan.js";

/** One slider with its number box: the power limit, or a clock offset. */
class Slider {
  constructor({ legend, setLabel, unitLabel, onSet, onUnit }) {
    this.onSet = onSet;
    this.root = el("fieldset", "control");
    const legendEl = el("legend", "", legend);
    const setId = uniqueId("set");
    this.set = el("input");
    this.set.type = "checkbox";
    this.set.id = setId;
    const setLabelEl = el("label", "inline", setLabel);
    setLabelEl.htmlFor = setId;
    this.set.addEventListener("change", () => onSet(this.set.checked ? Number(this.range.value) : null));

    this.units = null;
    if (onUnit) {
      this.units = el("div", "units");
      this.units.setAttribute("role", "radiogroup");
      this.units.setAttribute("aria-label", "Unit");
      const name = uniqueId("unit");
      this.unitInputs = {};
      for (const [unit, text] of [
        ["percent", "% of stock"],
        ["watts", "watts"],
      ]) {
        const id = uniqueId("unit");
        const input = el("input");
        Object.assign(input, { type: "radio", name, id, value: unit });
        input.addEventListener("change", () => input.checked && onUnit(unit));
        const label = el("label", "inline", text);
        label.htmlFor = id;
        this.units.append(input, label);
        this.unitInputs[unit] = input;
      }
    }

    const rangeId = uniqueId("range");
    this.range = el("input");
    Object.assign(this.range, { type: "range", id: rangeId, step: "1" });
    this.range.setAttribute("aria-label", legend);
    this.number = el("input", "number");
    Object.assign(this.number, { type: "number", step: "1" });
    this.number.setAttribute("aria-label", `${legend}, exact value`);
    this.unit = el("span", "unit", unitLabel);
    // Sent when the user lets go of the slider or leaves the box, not on every step of a drag.
    this.range.addEventListener("input", () => (this.number.value = this.range.value));
    this.range.addEventListener("change", () => onSet(Number(this.range.value)));
    this.number.addEventListener("change", () => {
      if (this.number.value !== "") onSet(Number(this.number.value));
    });
    const row = el("div", "slider-row");
    row.append(this.range, this.number, this.unit);

    this.bounds = el("p", "quiet");
    this.warning = el("p", "warning");
    this.range.setAttribute("aria-describedby", `${(this.bounds.id = uniqueId("bounds"))} ${(this.warning.id = uniqueId("warn"))}`);
    this.number.setAttribute("aria-describedby", this.range.getAttribute("aria-describedby"));

    const setRow = el("div", "set-row");
    setRow.append(this.set, setLabelEl);
    this.root.append(legendEl, setRow);
    if (this.units) this.root.append(this.units);
    this.root.append(row, this.bounds, this.warning);
  }

  update(c, enabled, unitLabel) {
    const usable = enabled && c.available;
    this.set.checked = c.set;
    this.set.disabled = !usable && !c.set;
    for (const input of [this.range, this.number]) {
      input.disabled = !usable || !c.set;
      input.min = String(c.min);
      input.max = String(c.max);
    }
    setValue(this.range, c.value);
    setValue(this.number, c.value);
    if (unitLabel !== undefined) setText(this.unit, unitLabel);
    if (this.units) {
      for (const [unit, input] of Object.entries(this.unitInputs)) {
        input.checked = c.unit === unit;
        input.disabled = !usable;
      }
    }
    setText(this.bounds, c.bounds);
    this.warning.hidden = c.warning === null;
    setText(this.warning, c.warning ?? "");
  }
}

/** The tuning panel: which profile, its controls, Apply and Save. */
class TuningPanel extends HTMLElement {
  connectedCallback() {
    if (this.picker) return;
    this.setAttribute("role", "region");
    this.setAttribute("aria-label", "Tuning");

    // Open a draft or a saved profile, or start a new one.
    const bar = el("div", "profile-bar");
    const pickId = uniqueId("pick");
    const pickLabel = el("label", "", "Profile");
    pickLabel.htmlFor = pickId;
    this.picker = el("select");
    this.picker.id = pickId;
    this.open = button("Open", () => {
      const [kind, value] = this.picker.value.split(":", 2);
      if (kind === "draft") command(this, "select_draft", { index: Number(value) });
      if (kind === "file") command(this, "open_profile", { file: this.picker.value.slice(5) });
    });
    const openGroup = el("div", "field");
    openGroup.append(pickLabel, this.picker, this.open);

    const newId = uniqueId("new");
    const newLabel = el("label", "", "New profile");
    newLabel.htmlFor = newId;
    this.newName = el("input");
    Object.assign(this.newName, { id: newId, type: "text", placeholder: "Its name" });
    this.create = button("Start", () => command(this, "new_draft", { name: this.newName.value }));
    this.newName.addEventListener("keydown", (e) => e.key === "Enter" && this.create.click());
    this.newHint = el("p", "quiet", "A new profile targets the GPU selected above.");
    const newGroup = el("div", "field");
    newGroup.append(newLabel, this.newName, this.create);
    bar.append(openGroup, newGroup);

    this.empty = el("p", "quiet", "Open a profile or start a new one to tune a GPU.");

    // The draft.
    this.draftBox = el("div", "draft");
    const headingId = uniqueId("draft");
    this.name = el("h3");
    this.name.id = headingId;
    // Focused, not tabbed to: a profile made on the Profiles tab opens here on its name.
    this.name.tabIndex = -1;
    this.draftBox.setAttribute("role", "group");
    this.draftBox.setAttribute("aria-labelledby", headingId);
    this.state = el("p", "quiet");
    this.appliesTo = el("p");
    this.power = new Slider({
      legend: "Power limit",
      setLabel: "Set the power limit",
      unitLabel: "%",
      onSet: (value) => command(this, "set_power", { value }),
      onUnit: (unit) => command(this, "set_power_unit", { unit }),
    });
    this.core = new Slider({
      legend: "Core clock offset",
      setLabel: "Set a core clock offset",
      unitLabel: "MHz",
      onSet: (mhz) => command(this, "set_offset", { domain: "core", mhz }),
    });
    this.memory = new Slider({
      legend: "Memory clock offset",
      setLabel: "Set a memory clock offset",
      unitLabel: "MHz",
      onSet: (mhz) => command(this, "set_offset", { domain: "memory", mhz }),
    });
    this.fans = new FanEditor(this);
    const actions = el("div", "actions");
    this.apply = button("Apply", () => command(this, "apply"), "tuning");
    // The window's one main action, and so its only Signal orange button.
    this.apply.classList.add("primary");
    this.save = button("Save", () => command(this, "save"));
    this.close = button("Close profile", () => command(this, "close_draft"));
    this.close.title = "Close it, discarding changes that aren't saved. Its file stays as it is.";
    actions.append(this.apply, this.save, this.close);
    this.draftBox.append(
      this.name,
      this.state,
      this.appliesTo,
      this.power.root,
      this.core.root,
      this.memory.root,
      this.fans.root,
      actions,
    );

    this.append(bar, this.newHint, this.empty, this.draftBox);
  }

  update(t) {
    const enabled = t.enabled;
    this.updatePicker(t);
    this.create.disabled = !enabled || t.selected === null;
    this.newName.disabled = !enabled;

    const d = t.draft;
    // The name box empties once its profile has started.
    if (d && document.activeElement !== this.newName && d.name === this.newName.value.trim()) this.newName.value = "";
    this.empty.hidden = d !== null;
    this.draftBox.hidden = d === null;
    if (!d) return;
    setText(this.name, d.name);
    setText(this.state, d.state);
    const matches = d.matches.length ? `Applies to: ${d.matches.join(", ")}.` : "It applies to no GPU the service manages.";
    setText(this.appliesTo, `Targets: ${d.applies_to}. ${matches}`);
    this.power.update(d.power, enabled, d.power.unit === "watts" ? "W" : "%");
    this.core.update(d.core_offset, enabled);
    this.memory.update(d.memory_offset, enabled);
    this.fans.update(d.fan, enabled);
    this.apply.disabled = !t.can_apply;
    this.save.disabled = false;
  }

  /** Focus the open draft's name, which a screen reader reads with the group it heads. */
  focusDraft() {
    if (!this.draftBox.hidden) this.name.focus();
  }

  /** The drafts first, then the saved profiles that aren't open. */
  updatePicker(t) {
    // A draft shows its file too: a saved copy has the same name as its original.
    const options = t.drafts.map((d) => {
      const where = d.file ? `${d.name} (${d.file})` : `${d.name} (new)`;
      return [`draft:${d.index}`, d.unsaved ? `${where}, unsaved` : where];
    });
    // A file already open as a draft is listed as the draft.
    const open = new Set(t.drafts.map((d) => d.file).filter((f) => f !== null));
    for (const p of t.profiles) {
      if (open.has(p.file)) continue;
      options.push([`file:${p.file}`, p.name ? `${p.name} (${p.file})` : `${p.file}: ${p.problem}`]);
    }
    const key = options.map((o) => o.join("=")).join("\n");
    if (this.picker.dataset.key !== key) {
      const was = this.picker.value;
      this.picker.replaceChildren(...options.map(([value, text]) => Object.assign(el("option", "", text), { value })));
      if (options.some(([value]) => value === was)) this.picker.value = was;
      this.picker.dataset.key = key;
    }
    const current = t.drafts.find((d) => d.current);
    if (current && document.activeElement !== this.picker) this.picker.value = `draft:${current.index}`;
    this.picker.disabled = options.length === 0;
    this.open.disabled = options.length === 0;
  }
}

/** Each outcome's icon. Its colour is the stylesheet's, by the item's class. */
const OUTCOME_ICONS = {
  applied: "verified",
  not_enforced: "warning",
  rejected: "blocked",
  blocked: "blocked",
  failed: "warning",
};

/** The last apply's or return to stock's result, item by item (GUI-3). */
class ResultPanel extends HTMLElement {
  connectedCallback() {
    if (this.title_) return;
    this.className = "result";
    const headingId = uniqueId("result");
    this.setAttribute("role", "region");
    this.setAttribute("aria-labelledby", headingId);
    this.title_ = el("h2");
    this.title_.id = headingId;
    this.summary = el("p");
    this.devices = el("div");
    this.dismiss = button("Dismiss", () => command(this, "dismiss_result"));
    this.append(this.title_, this.summary, this.devices, this.dismiss);
    this.hidden = true;
  }

  update(r, enabled) {
    this.hidden = r === null;
    if (!r) return;
    this.classList.toggle("result-partial", !r.all_applied);
    setText(this.title_, r.title);
    setText(this.summary, r.summary);
    const key = JSON.stringify(r.devices) + enabled;
    if (this.devices.dataset.key === key) return;
    this.devices.dataset.key = key;
    this.devices.replaceChildren(...r.devices.map((d) => this.device(d, enabled)));
  }

  device(d, enabled) {
    const box = el("div", "result-device");
    box.append(el("h3", "", d.label));
    const list = el("ul", "items");
    for (const i of d.items) {
      const li = el("li", `item item-${i.outcome}`);
      const head = el("p", "item-head");
      const status = el("strong", "status", `${i.label}: `);
      status.prepend(icon(OUTCOME_ICONS[i.outcome]));
      head.append(status, document.createTextNode(i.item));
      li.append(head, el("p", "", i.explanation));
      if (i.wanted !== null) {
        const pairs = el("dl", "pairs");
        for (const [label, value] of [
          ["Wanted", i.wanted],
          ["Reads back", i.reads_back],
        ]) {
          const row = el("div", "pair");
          row.append(el("dt", "", label), el("dd", "", value));
          pairs.append(row);
        }
        li.append(pairs);
      }
      if (i.detail) li.append(el("p", "quiet", `The service said: ${i.detail}`));
      list.append(li);
    }
    box.append(list);
    // Once per GPU, however many of its items were blocked.
    if (d.items.some((i) => i.hardware_report)) {
      box.append(button("Open the hardware-report guide", () => command(this, "open_hardware_report_guide"), "gpu"));
    }
    if (d.apply_anyway) {
      const anyway = button("Apply anyway…", () => command(this, "apply_anyway", { device: d.device }), "warning");
      anyway.disabled = !enabled;
      box.append(anyway);
    }
    return box;
  }
}

/** The core's question, as a modal dialog: nothing else happens until it is answered. */
class QuestionDialog extends HTMLElement {
  connectedCallback() {
    if (this.dialog) return;
    this.dialog = el("dialog");
    const headingId = uniqueId("question");
    this.dialog.setAttribute("aria-labelledby", headingId);
    this.title_ = el("h2");
    this.title_.id = headingId;
    this.text = el("p");
    // Read with the title when the dialog opens: the focus lands on Cancel, not on the text.
    this.text.id = uniqueId("question-text");
    this.dialog.setAttribute("aria-describedby", this.text.id);
    this.choices = el("div", "actions");
    this.dialog.append(this.title_, this.text, this.choices);
    // Escape is Cancel.
    this.dialog.addEventListener("cancel", (e) => {
      e.preventDefault();
      command(this, "answer", { number: this.number, answer: "cancel" });
    });
    this.append(this.dialog);
    this.key = null;
    /** Where the focus was when the dialog opened: see `focusTrail`. */
    this.opener = [];
  }

  update(q) {
    const key = q ? JSON.stringify(q) : null;
    if (key === this.key) return;
    this.key = key;
    if (!q) {
      if (this.dialog.open) {
        // The dialog gives the focus back to what opened it, unless the answer removed or hid
        // that (a deleted profile, a closed draft): then near it.
        this.dialog.close();
        restoreFocus(this.opener);
      }
      return;
    }
    this.number = q.number;
    setText(this.title_, q.title);
    setText(this.text, q.text);
    const buttons = q.choices.map((c) =>
      button(c.label, () => command(this, "answer", { number: q.number, answer: c.answer })),
    );
    this.choices.replaceChildren(...buttons);
    if (!this.dialog.open) {
      this.opener = focusTrail();
      this.dialog.showModal();
    }
    // Cancel, which every question has, has the focus: Enter never confirms by accident.
    buttons[q.choices.findIndex((c) => c.answer === "cancel")]?.focus();
  }
}

customElements.define("sol-tuning-panel", TuningPanel);
customElements.define("sol-result", ResultPanel);
customElements.define("sol-question", QuestionDialog);
