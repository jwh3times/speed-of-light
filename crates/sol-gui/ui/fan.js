// The fans part of the tuning panel: the mode (FAN-1), the fixed duty, and a hand-written SVG
// curve editor with its Advanced section. Like the rest of the window it only places what the GUI
// core sends (ADR 0005): the points, how far each may be dragged, the floor, the critical band and
// the live marker all come from the core, and every edit is a core command that sol-core checks.
// A refused edit comes back as the error line, in the service's words, and the curve as it was.
//
// Mouse: drag a point, click empty space to add one there. Keyboard: Tab to a point, arrow keys
// move it (Shift for 5), Insert adds a point after it, Delete removes it.

import { button, command, el, setText, setValue, uniqueId } from "./components.js";

const SVG = "http://www.w3.org/2000/svg";
// The drawing's own units; it scales to the panel's width.
const W = 600;
const H = 280;
const PAD = { left: 44, right: 26, top: 12, bottom: 30 };

function svg(tag, className, attrs = {}) {
  const e = document.createElementNS(SVG, tag);
  if (className) e.setAttribute("class", className);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, String(v));
  return e;
}

function attrs(e, values) {
  for (const [k, v] of Object.entries(values)) {
    const text = String(v);
    if (e.getAttribute(k) !== text) e.setAttribute(k, text);
  }
}

const clamp = (v, lo, hi) => Math.min(hi, Math.max(lo, v));

export class FanEditor {
  /** `host` is the element whose `command` events app.js runs. */
  constructor(host) {
    this.host = host;
    this.root = el("fieldset", "control fan");
    this.root.append(el("legend", "", "Fans"));

    // The mode: the radios are made from the core's list on the first update.
    this.modes = el("div", "units");
    this.modes.setAttribute("role", "radiogroup");
    this.modes.setAttribute("aria-label", "Who drives the fans");
    this.modeName = uniqueId("fanmode");
    this.modeInputs = {};
    this.summary = el("p", "quiet");
    this.note = el("p", "quiet");
    this.warning = el("p", "warning");

    // A fixed duty.
    this.fixedBox = el("div", "slider-row");
    this.fixedRange = el("input");
    Object.assign(this.fixedRange, { type: "range", step: "1" });
    this.fixedRange.setAttribute("aria-label", "Fixed duty");
    this.fixedNumber = el("input", "number");
    Object.assign(this.fixedNumber, { type: "number", step: "1" });
    this.fixedNumber.setAttribute("aria-label", "Fixed duty, exact value");
    this.fixedRange.addEventListener("input", () => (this.fixedNumber.value = this.fixedRange.value));
    this.fixedRange.addEventListener("change", () => this.send("set_fan_duty", { duty: Number(this.fixedRange.value) }));
    this.fixedNumber.addEventListener("change", () => {
      if (this.fixedNumber.value !== "") this.send("set_fan_duty", { duty: Number(this.fixedNumber.value) });
    });
    this.fixedBox.append(this.fixedRange, this.fixedNumber, el("span", "unit", "%"));

    // The curve.
    this.curveBox = el("div", "fan-curve");
    this.buildChart();
    const help = el(
      "p",
      "quiet",
      "Drag a point, or click empty space to add one there. With the keyboard, Tab to a point and move it with the arrow keys (Shift moves 5); Insert adds a point after it and Delete removes it.",
    );
    help.id = uniqueId("fanhelp");
    this.chart.setAttribute("aria-describedby", help.id);
    const actions = el("div", "actions");
    this.addButton = button("Add a point after the selected one", () => this.addAfter(this.selected ?? 0));
    this.removeButton = button("Remove the selected point", () => this.remove(this.selected ?? 0));
    actions.append(this.addButton, this.removeButton);
    this.floorText = el("p", "quiet");
    this.criticalText = el("p", "quiet");
    this.markerText = el("p", "quiet");

    // Advanced.
    this.advanced = el("details", "fan-advanced");
    this.advanced.append(el("summary", "", "Advanced"));
    this.fields = new Map();

    this.curveBox.append(this.chart, help, actions, this.floorText, this.criticalText, this.markerText, this.advanced);
    this.fixedFloor = el("p", "quiet");
    this.root.append(this.modes, this.summary, this.note, this.warning, this.fixedBox, this.fixedFloor, this.curveBox);

    /** The point the keyboard and the buttons act on, by index. */
    this.selected = null;
    /** The point being dragged: `{ index, temp, duty }`. The poll doesn't redraw it meanwhile. */
    this.drag = null;
    this.view = null;
  }

  send(name, args) {
    command(this.host, name, args);
  }

  buildChart() {
    this.chart = svg("svg", "fan-chart", { viewBox: `0 0 ${W} ${H}`, role: "group" });
    this.chart.setAttribute("aria-label", "Fan curve: temperature across, fan duty up");
    this.grid = svg("g", "fan-grid");
    this.critical = svg("rect", "fan-critical");
    this.criticalLabel = svg("text", "fan-band-label");
    this.floor = svg("rect", "fan-floor");
    this.floorLine = svg("line", "fan-floor-line");
    // Empty space: a click there adds a point.
    this.plot = svg("rect", "fan-plot", {
      x: PAD.left,
      y: PAD.top,
      width: W - PAD.left - PAD.right,
      height: H - PAD.top - PAD.bottom,
    });
    this.line = svg("polyline", "fan-line");
    this.markerLine = svg("line", "fan-marker-line");
    this.markerDot = svg("circle", "fan-marker", { r: 5 });
    this.points = svg("g", "fan-points");
    this.chart.append(
      this.grid,
      this.critical,
      this.criticalLabel,
      this.floor,
      this.floorLine,
      this.plot,
      this.line,
      this.markerLine,
      this.markerDot,
      this.points,
    );
    // Hidden from a screen reader: the points and the text below say the same.
    for (const e of [this.grid, this.critical, this.criticalLabel, this.floor, this.floorLine, this.line, this.markerLine, this.markerDot]) {
      e.setAttribute("aria-hidden", "true");
    }
    this.plot.setAttribute("aria-hidden", "true");
    this.plot.addEventListener("click", (e) => {
      if (!this.usable) return;
      const { temp, duty } = this.toValue(e);
      this.send("add_curve_point", { temp: Math.round(temp), duty: Math.round(duty) });
    });
  }

  // Scales, from the core's axis.
  x(temp) {
    const c = this.view.curve;
    return PAD.left + ((temp - c.min_temp) / (c.max_temp - c.min_temp)) * (W - PAD.left - PAD.right);
  }

  y(duty) {
    return PAD.top + ((100 - duty) / 100) * (H - PAD.top - PAD.bottom);
  }

  /** A pointer event's position in degrees and percent. */
  toValue(e) {
    const p = this.chart.createSVGPoint();
    p.x = e.clientX;
    p.y = e.clientY;
    const at = p.matrixTransform(this.chart.getScreenCTM().inverse());
    const c = this.view.curve;
    return {
      temp: c.min_temp + ((at.x - PAD.left) / (W - PAD.left - PAD.right)) * (c.max_temp - c.min_temp),
      duty: 100 - ((at.y - PAD.top) / (H - PAD.top - PAD.bottom)) * 100,
    };
  }

  update(f, enabled) {
    this.view = f;
    this.usable = enabled && f.available;
    for (const m of f.modes) {
      let input = this.modeInputs[m.mode];
      if (!input) {
        const id = uniqueId("fanmode");
        input = el("input");
        Object.assign(input, { type: "radio", name: this.modeName, id, value: m.mode });
        input.addEventListener("change", () => input.checked && this.send("set_fan_mode", { mode: m.mode }));
        const label = el("label", "inline", m.label);
        label.htmlFor = id;
        this.modes.append(input, label);
        this.modeInputs[m.mode] = input;
      }
      input.checked = f.mode === m.mode;
      input.disabled = !m.enabled;
    }
    setText(this.summary, f.summary);
    this.note.hidden = f.note === null;
    setText(this.note, f.note ?? "");
    this.warning.hidden = f.warning === null;
    setText(this.warning, f.warning ?? "");

    this.fixedBox.hidden = f.fixed === null;
    this.fixedFloor.hidden = f.fixed === null || f.floor === null;
    if (f.fixed) {
      for (const input of [this.fixedRange, this.fixedNumber]) {
        input.min = String(f.fixed.min);
        input.max = String(f.fixed.max);
        input.disabled = !this.usable;
        setValue(input, f.fixed.value);
      }
      setText(this.fixedFloor, f.floor?.text ?? "");
    }

    this.curveBox.hidden = f.curve === null;
    if (f.curve && !this.drag) this.drawCurve(f);
  }

  drawCurve(f) {
    const c = f.curve;
    this.drawGrid(c);
    // The critical band: from the critical temperature to the right edge, at 100 %.
    const cx = clamp(this.x(c.critical.temp), PAD.left, W - PAD.right);
    attrs(this.critical, { x: cx, y: PAD.top, width: W - PAD.right - cx, height: H - PAD.top - PAD.bottom });
    attrs(this.criticalLabel, { x: (cx + W - PAD.right) / 2, y: PAD.top + 14, "text-anchor": "middle" });
    setText(this.criticalLabel, "100 %");
    // The floor: the driver's minimum duty, which raises anything below it.
    const fy = f.floor ? this.y(f.floor.duty) : this.y(0);
    this.floor.toggleAttribute("hidden", !f.floor);
    this.floorLine.toggleAttribute("hidden", !f.floor);
    attrs(this.floor, { x: PAD.left, y: fy, width: W - PAD.left - PAD.right, height: this.y(0) - fy });
    attrs(this.floorLine, { x1: PAD.left, x2: W - PAD.right, y1: fy, y2: fy });
    this.drawPoints(c.points);
    // The live marker.
    const m = f.marker;
    const shown = m !== null && m.temp >= c.min_temp && m.temp <= c.max_temp;
    this.markerLine.toggleAttribute("hidden", !shown);
    this.markerDot.toggleAttribute("hidden", !shown || m.duty === null);
    if (shown) {
      const mx = this.x(m.temp);
      attrs(this.markerLine, { x1: mx, x2: mx, y1: PAD.top, y2: H - PAD.bottom });
      if (m.duty !== null) attrs(this.markerDot, { cx: mx, cy: this.y(m.duty) });
    }
    setText(this.floorText, f.floor?.text ?? "");
    this.floorText.hidden = !f.floor;
    setText(this.criticalText, c.critical.text);
    setText(this.markerText, f.now);
    this.updateFields(c.tuning);
    const n = c.points.length;
    if (this.selected !== null && this.selected >= n) this.selected = n - 1;
    this.addButton.disabled = !this.usable;
    this.removeButton.disabled = !this.usable;
  }

  drawGrid(c) {
    const key = `${c.min_temp}:${c.max_temp}`;
    if (this.grid.dataset.key === key) return;
    this.grid.dataset.key = key;
    const parts = [];
    for (let d = 0; d <= 100; d += 25) {
      parts.push(svg("line", "fan-gridline", { x1: PAD.left, x2: W - PAD.right, y1: this.y(d), y2: this.y(d) }));
      const t = svg("text", "fan-axis", { x: PAD.left - 6, y: this.y(d) + 4, "text-anchor": "end" });
      t.textContent = `${d} %`;
      parts.push(t);
    }
    for (let temp = Math.ceil(c.min_temp / 10) * 10; temp <= c.max_temp; temp += 10) {
      parts.push(svg("line", "fan-gridline", { x1: this.x(temp), x2: this.x(temp), y1: PAD.top, y2: H - PAD.bottom }));
      const t = svg("text", "fan-axis", { x: this.x(temp), y: H - PAD.bottom + 18, "text-anchor": "middle" });
      t.textContent = `${temp} °C`;
      parts.push(t);
    }
    this.grid.replaceChildren(...parts);
  }

  /** The points, kept in place so the one with the focus keeps it. */
  drawPoints(points) {
    while (this.points.children.length < points.length) this.points.append(this.makePoint());
    while (this.points.children.length > points.length) this.points.lastChild.remove();
    [...this.points.children].forEach((circle, i) => {
      const p = points[i];
      circle.dataset.index = String(i);
      attrs(circle, {
        cx: this.x(p.temp),
        cy: this.y(p.duty),
        "aria-valuetext": p.label,
        "aria-valuenow": p.duty,
        "aria-valuemin": p.min_duty,
        "aria-valuemax": p.max_duty,
        "aria-disabled": String(!this.usable),
        class: `fan-point${p.raised ? " fan-point-raised" : ""}${i === this.selected ? " fan-point-selected" : ""}`,
      });
      circle.setAttribute("aria-label", `Point ${i + 1}`);
    });
    this.line.setAttribute("points", points.map((p) => `${this.x(p.temp)},${this.y(p.duty)}`).join(" "));
  }

  makePoint() {
    const c = svg("circle", "fan-point", { r: 7, tabindex: 0, role: "slider" });
    c.setAttribute("aria-roledescription", "curve point");
    c.addEventListener("focus", () => this.select(Number(c.dataset.index)));
    c.addEventListener("keydown", (e) => this.onKey(e, Number(c.dataset.index)));
    c.addEventListener("pointerdown", (e) => this.startDrag(e, c));
    c.addEventListener("pointermove", (e) => this.moveDrag(e, c));
    c.addEventListener("pointerup", (e) => this.endDrag(e, c));
    c.addEventListener("pointercancel", () => this.cancelDrag());
    // A click on a point never reaches the empty space behind it.
    c.addEventListener("click", (e) => e.stopPropagation());
    return c;
  }

  select(index) {
    this.selected = index;
    [...this.points.children].forEach((c, i) => c.classList.toggle("fan-point-selected", i === index));
  }

  point(index) {
    return this.view.curve.points[index];
  }

  onKey(e, index) {
    if (!this.usable) return;
    const step = e.shiftKey ? 5 : 1;
    const move = {
      ArrowLeft: [-step, 0],
      ArrowRight: [step, 0],
      ArrowUp: [0, step],
      ArrowDown: [0, -step],
    }[e.key];
    if (move) {
      e.preventDefault();
      const p = this.point(index);
      // Not stopped at the neighbours: moving past one is refused in the service's words.
      this.send("set_curve_point", { index, temp: p.temp + move[0], duty: p.duty + move[1] });
    } else if (e.key === "Delete" || e.key === "Backspace") {
      e.preventDefault();
      this.remove(index);
    } else if (e.key === "Insert" || e.key === "+") {
      e.preventDefault();
      this.addAfter(index);
    }
  }

  addAfter(index) {
    // The core decides where the new point goes; the focus stays where it was.
    this.focusAfterUpdate(index);
    this.send("add_curve_point_after", { index });
  }

  remove(index) {
    this.focusAfterUpdate(Math.max(0, index - 1));
    this.send("remove_curve_point", { index });
  }

  /** Select point `index` once the core's next view has drawn it. */
  focusAfterUpdate(index) {
    const hadFocus = this.points.contains(document.activeElement);
    this.selected = index;
    queueMicrotask(() =>
      requestAnimationFrame(() => {
        const c = this.points.children[Math.min(index, this.points.children.length - 1)];
        if (c && hadFocus) c.focus();
      }),
    );
  }

  startDrag(e, circle) {
    if (!this.usable || e.button !== 0) return;
    const index = Number(circle.dataset.index);
    const p = this.point(index);
    this.select(index);
    circle.focus();
    circle.setPointerCapture(e.pointerId);
    this.drag = { index, temp: p.temp, duty: p.duty, moved: false };
    e.preventDefault();
  }

  moveDrag(e, circle) {
    if (!this.drag) return;
    const p = this.point(this.drag.index);
    const v = this.toValue(e);
    // Stopped at the bounds the core gives: between the neighbours, in whole numbers.
    const temp = clamp(Math.round(v.temp), p.min_temp, p.max_temp);
    const duty = clamp(Math.round(v.duty), p.min_duty, p.max_duty);
    if (temp === this.drag.temp && duty === this.drag.duty) return;
    Object.assign(this.drag, { temp, duty, moved: true });
    attrs(circle, { cx: this.x(temp), cy: this.y(duty) });
    const pts = this.view.curve.points.map((q, i) => (i === this.drag.index ? { temp, duty } : q));
    this.line.setAttribute("points", pts.map((q) => `${this.x(q.temp)},${this.y(q.duty)}`).join(" "));
  }

  endDrag(e, circle) {
    if (!this.drag) return;
    const d = this.drag;
    this.drag = null;
    circle.releasePointerCapture(e.pointerId);
    if (d.moved) this.send("set_curve_point", { index: d.index, temp: d.temp, duty: d.duty });
    else this.drawCurve(this.view);
  }

  cancelDrag() {
    this.drag = null;
    if (this.view?.curve) this.drawCurve(this.view);
  }

  /** The Advanced section: one number box per tuning field. */
  updateFields(fields) {
    for (const f of fields) {
      let row = this.fields.get(f.field);
      if (!row) {
        row = this.makeField(f);
        this.fields.set(f.field, row);
        this.advanced.append(row.root);
      }
      setText(row.label, f.label);
      setText(row.unit, f.unit);
      setText(row.help, f.help);
      row.input.disabled = !this.usable;
      setValue(row.input, f.value ?? "");
    }
  }

  makeField(f) {
    const root = el("div", "fan-field");
    const id = uniqueId("fanfield");
    const label = el("label", "", f.label);
    label.htmlFor = id;
    const input = el("input", "number");
    Object.assign(input, { id, type: "number", step: "any" });
    if (f.optional) input.placeholder = "unlimited";
    const unit = el("span", "unit", f.unit);
    const help = el("p", "quiet", f.help);
    help.id = uniqueId("fanhelp");
    input.setAttribute("aria-describedby", help.id);
    input.addEventListener("change", () => {
      const value = input.value === "" ? null : Number(input.value);
      this.send("set_fan_tuning", { field: f.field, value });
    });
    const line = el("div", "slider-row");
    line.append(label, input, unit);
    root.append(line, help);
    return { root, label, input, unit, help };
  }
}
