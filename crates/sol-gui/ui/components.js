// The dashboard's parts, as web components in the light DOM, so the one stylesheet and the
// system's forced colours reach them. Each takes the part of the view the GUI core built and only
// places it: every value is already words (ADR 0005). Text is set with textContent, never as HTML.
//
// Parts are updated in place rather than rebuilt each second, so keyboard focus and a screen
// reader's position survive the poll.

/** Make an element with a class and text. */
export function el(tag, className, text) {
  const e = document.createElement(tag);
  if (className) e.className = className;
  if (text !== undefined) e.textContent = text;
  return e;
}

/** Set an element's text only when it changed. */
export function setText(e, text) {
  if (e.textContent !== text) e.textContent = text;
}

/** Set text in which `backticked` spans are commands, shown as code the user can copy. */
export function setCommandText(e, text) {
  if (e.dataset.text === text) return;
  e.replaceChildren(...text.split("`").map((part, i) => (i % 2 ? el("code", "", part) : document.createTextNode(part))));
  e.dataset.text = text;
}

/** Ask app.js to run a core command, from any element in the page. */
export function command(from, name, args = {}) {
  from.dispatchEvent(new CustomEvent("command", { bubbles: true, detail: { name, args } }));
}

/** One of the brand kit's icons, from index.html's symbols. Decorative: the text beside it says it. */
export function icon(name) {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("class", "icon");
  svg.setAttribute("aria-hidden", "true");
  const use = document.createElementNS("http://www.w3.org/2000/svg", "use");
  use.setAttribute("href", `#icon-${name}`);
  svg.append(use);
  return svg;
}

/** A button with its text and, where the kit has one that fits, an icon before it. */
export function button(text, onClick, iconName) {
  const b = el("button", "", text);
  b.type = "button";
  if (iconName) b.prepend(icon(iconName));
  b.addEventListener("click", onClick);
  return b;
}

/** Set an input's value, unless the user is in it. */
export function setValue(input, value) {
  if (document.activeElement === input) return;
  const text = String(value);
  if (input.value !== text) input.value = text;
}

/**
 * The control with the focus and the parts of the page around it, innermost first, each with its
 * place among its parent's children then: once it is gone, that place says where "next" is.
 */
export function focusTrail() {
  const trail = [];
  for (let e = document.activeElement; e && e !== document.body; e = e.parentElement) {
    trail.push({ element: e, place: e.parentElement ? [...e.parentElement.children].indexOf(e) : 0 });
  }
  return trail;
}

const FOCUSABLE = 'button, input, select, textarea, summary, [tabindex]:not([tabindex="-1"])';
const shown = (e) => e.isConnected && e.checkVisibility();

/** `e` itself if it takes the focus now, or else the first control inside it that does. */
function firstControl(e) {
  const usable = (c) => c.matches(FOCUSABLE) && !c.disabled && shown(c);
  return usable(e) ? e : [...e.querySelectorAll(FOCUSABLE)].find(usable);
}

/**
 * Put the focus back near where it was when a redraw removed or hid the control that had it
 * (Close profile, Dismiss, a deleted or renamed profile). In the nearest part of the page still
 * shown, it goes to the first control from the place the lost part held onwards (the next profile
 * after a deleted one, the screen below a dismissed result), else the nearest before it; failing
 * all, the selected tab. Left alone, it would fall to the page itself, and a keyboard or
 * screen-reader user would start again from the top.
 */
export function restoreFocus(trail) {
  if (trail.length === 0) return;
  const was = trail[0].element;
  // The focus is on something shown. A control just hidden can keep it until the browser's next
  // style pass, so that counts as lost too.
  const active = document.activeElement;
  if (active && active !== document.body && shown(active)) return;
  // Still there: the focus left it some other way, such as a click on empty space.
  if (shown(was)) return;
  for (let i = 1; i < trail.length; i++) {
    const part = trail[i].element;
    if (!shown(part)) continue;
    const children = [...part.children];
    const at = trail[i - 1].place;
    for (const child of [...children.slice(at), ...children.slice(0, at).reverse()]) {
      const target = firstControl(child);
      if (target) {
        target.focus();
        return;
      }
    }
  }
  document.querySelector('[role="tab"][aria-selected="true"]')?.focus();
}

let nextId = 0;
export function uniqueId(prefix) {
  nextId += 1;
  return `${prefix}-${nextId}`;
}

/**
 * A `<dl>` of label and value pairs, kept in place: values change each poll, and the list is
 * rebuilt only when its labels do.
 */
function updatePairs(dl, pairs) {
  const labels = pairs.map(([label]) => label).join("\n");
  if (dl.dataset.labels !== labels) {
    dl.replaceChildren(
      ...pairs.map(([label]) => {
        const row = el("div", "pair");
        row.append(el("dt", "", label), el("dd"));
        return row;
      }),
    );
    dl.dataset.labels = labels;
  }
  dl.querySelectorAll("dd").forEach((dd, i) => {
    setText(dd, pairs[i][1]);
    // The core's word for a sensor the driver doesn't expose.
    dd.classList.toggle("unavailable", pairs[i][1] === "n/a");
  });
}

/** A `<ul>` of lines, rebuilt only when they change. */
function updateList(ul, lines) {
  const joined = lines.join("\n");
  if (ul.dataset.lines === joined) return;
  ul.replaceChildren(...lines.map((line) => el("li", "", line)));
  ul.dataset.lines = joined;
}

/** Why the service can't be reached, and the fix. Hidden while it answers. */
class ServiceBanner extends HTMLElement {
  connectedCallback() {
    if (this.title_) return;
    this.className = "banner banner-error";
    this.setAttribute("role", "alert");
    this.title_ = el("p", "banner-title");
    this.fix = el("p", "banner-fix");
    // Only while the service isn't installed: one administrator prompt, then the GUI connects.
    this.install = button("Install the service…", () => command(this, "install_service"), "service");
    this.install.title = "Runs sol-service.exe install, from beside the GUI, with administrator rights.";
    this.append(this.title_, this.fix, this.install);
    this.hidden = true;
  }

  update(service) {
    const down = service.state === "unreachable";
    this.hidden = !down;
    if (down) {
      setCommandText(this.title_, service.title);
      setCommandText(this.fix, service.fix);
    }
    this.install.hidden = !(down && service.install);
  }
}

/** A tripped crash guard, with Clear. */
class GuardBanner extends HTMLElement {
  connectedCallback() {
    if (this.message) return;
    this.className = "banner banner-warning";
    this.setAttribute("role", "region");
    this.setAttribute("aria-label", "Crash guard");
    this.message = el("p", "banner-title");
    this.result = el("p", "banner-fix");
    this.clear = el("button", "", "Clear the crash guard");
    this.clear.type = "button";
    this.clear.addEventListener("click", () => this.dispatchEvent(new CustomEvent("clear-guard", { bubbles: true })));
    this.append(this.message, this.clear, this.result);
    this.hidden = true;
  }

  update(guard, controlsEnabled) {
    this.hidden = guard === null;
    if (guard) setText(this.message, guard.message);
    else this.showResult("");
    this.clear.disabled = !controlsEnabled;
  }

  showResult(text) {
    setText(this.result, text);
  }
}

/** One GPU: its telemetry, what limits it, its fan mode, profile and notices. */
class GpuCard extends HTMLElement {
  connectedCallback() {
    if (this.heading) return;
    this.className = "gpu";
    const headingId = uniqueId("gpu");
    this.setAttribute("role", "region");
    this.setAttribute("aria-labelledby", headingId);
    this.heading = el("h3");
    this.heading.id = headingId;
    this.deviceId = el("p", "quiet");
    this.telemetryNote = el("p", "quiet");
    this.readings = el("dl", "pairs readings");
    this.state = el("dl", "pairs");
    const noticesHeading = el("h4", "", "Notices from the service");
    this.notices = el("ul", "notices");
    this.noticesSection = el("div");
    this.noticesSection.append(noticesHeading, this.notices);
    this.append(this.heading, this.deviceId, this.telemetryNote, this.readings, this.state, this.noticesSection);
  }

  update(d) {
    setText(this.heading, d.name);
    setText(this.deviceId, d.id);
    this.telemetryNote.hidden = d.telemetry_note === null;
    setText(this.telemetryNote, d.telemetry_note ?? "");
    this.readings.hidden = d.readings.length === 0;
    updatePairs(this.readings, d.readings.map((r) => [r.label, r.value]));
    updatePairs(this.state, [
      ["Limited by", d.limited_by],
      ["Fan mode", d.fan_mode],
      ["Active profile", d.active_profile],
    ]);
    this.noticesSection.hidden = d.notices.length === 0;
    updateList(this.notices, d.notices);
  }
}

/** The startup profile, what the service did with it at this start, and any change since. */
class StartupProfile extends HTMLElement {
  connectedCallback() {
    if (this.pairs) return;
    const headingId = uniqueId("startup");
    this.setAttribute("role", "region");
    this.setAttribute("aria-labelledby", headingId);
    const heading = el("h2", "", "Startup profile");
    heading.id = headingId;
    this.pairs = el("dl", "pairs");
    this.append(heading, this.pairs);
    this.hidden = true;
  }

  update(s) {
    this.hidden = s === null;
    if (s) {
      const profile = s.label;
      const pairs = [
        ["Profile", profile],
        ["At this start", s.summary],
      ];
      // Set or cleared since this start: what the service applies when it next starts.
      if (s.next) pairs.push(["At the next start", s.next]);
      updatePairs(this.pairs, pairs);
    }
  }
}

/** What opening each vendor backend found. */
class Backends extends HTMLElement {
  connectedCallback() {
    if (this.pairs) return;
    const headingId = uniqueId("backends");
    this.setAttribute("role", "region");
    this.setAttribute("aria-labelledby", headingId);
    const heading = el("h2", "", "Backends");
    heading.id = headingId;
    this.pairs = el("dl", "pairs");
    this.append(heading, this.pairs);
    this.hidden = true;
  }

  update(backends) {
    this.hidden = backends.length === 0;
    updatePairs(
      this.pairs,
      backends.map((b) => [b.backend, b.detail ? `${b.state}: ${b.detail}` : b.state]),
    );
  }
}

customElements.define("sol-service-banner", ServiceBanner);
customElements.define("sol-guard-banner", GuardBanner);
customElements.define("sol-gpu-card", GpuCard);
customElements.define("sol-startup-profile", StartupProfile);
customElements.define("sol-backends", Backends);
