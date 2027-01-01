// The profile manager and the notice line. Like the other screens, each takes the part of the view
// the GUI core built and only places it (ADR 0005): which profiles there are, which one is the
// startup profile, and what came of an administrator prompt all come from the core. A control asks
// the core through a `command` event; app.js sends it and hands the new view back.
//
// There are no browser dialogs: renaming happens in the row, and a question the core asks (delete,
// rename a hand-edited file, a startup profile past the caps) is the shared question dialog.

import { button, command, el, setCommandText, setText, uniqueId } from "./components.js";

/** The user's profiles: create, rename, duplicate, delete, apply, use at startup; and autostart. */
class ProfileManager extends HTMLElement {
  connectedCallback() {
    if (this.list) return;
    this.setAttribute("role", "region");
    this.setAttribute("aria-label", "Profiles");

    // Create.
    const create = el("div", "field");
    const nameId = uniqueId("create");
    const nameLabel = el("label", "", "New profile");
    nameLabel.htmlFor = nameId;
    this.newName = el("input");
    Object.assign(this.newName, { id: nameId, type: "text", placeholder: "Its name" });
    this.create = button("Create", () => command(this, "create_profile", { name: this.newName.value }));
    this.newName.addEventListener("keydown", (e) => e.key === "Enter" && this.create.click());
    create.append(nameLabel, this.newName, this.create);
    const createHint = el(
      "p",
      "quiet",
      "A new profile targets the GPU selected above, and opens in the Tuning tab to set it up. Apply and Use at startup use the saved file: save a draft first to include its changes.",
    );

    // The list.
    this.empty = el("p", "quiet", "No profiles yet. Profiles are TOML files in your profile folder, in the format sol apply reads.");
    this.list = el("ul", "profiles");
    this.renaming = null;

    // The startup profile.
    const startup = el("div", "startup-actions");
    const startupHeading = el("h3", "", "Startup profile");
    const startupHelp = el(
      "p",
      "quiet",
      "Use at startup makes a profile the one the service applies every time the PC starts. The service keeps its own copy, so a later edit to the file needs Use at startup again. It and Clear each ask for administrator rights once, and take effect at the next service start.",
    );
    this.clear = button("Clear startup profile", () => command(this, "clear_startup_profile"));
    startup.append(startupHeading, startupHelp, this.clear);

    // Autostart.
    const auto = el("div", "set-row");
    const autoId = uniqueId("autostart");
    this.autostart = el("input");
    Object.assign(this.autostart, { id: autoId, type: "checkbox" });
    this.autostart.addEventListener("change", () => command(this, "set_autostart", { on: this.autostart.checked }));
    const autoLabel = el("label", "inline", "Start Speed of Light in the tray when I log in");
    autoLabel.htmlFor = autoId;
    this.autostartNote = el("p", "warning");
    auto.append(this.autostart, autoLabel);

    this.apps = document.createElement("sol-app-rules");

    this.append(create, createHint, this.empty, this.list, startup, auto, this.autostartNote, this.apps);
  }

  update(t) {
    // Kept, so opening or closing a rename redraws without waiting for the poll.
    this.last = t;
    const m = t.manager;
    const enabled = t.enabled;
    this.newName.disabled = !enabled;
    this.create.disabled = !enabled || t.selected === null;
    // The name box empties once its profile is made.
    if (document.activeElement !== this.newName && m.profiles.some((p) => p.name === this.newName.value.trim())) {
      this.newName.value = "";
    }

    this.empty.hidden = m.profiles.length > 0;
    // Rebuilt only when what it shows changes, so focus and an open rename survive the poll.
    const key = JSON.stringify([m.profiles, enabled, t.can_apply, this.renaming]);
    if (this.list.dataset.key !== key) {
      const focused = document.activeElement?.dataset?.action;
      const focusedFile = document.activeElement?.closest?.("li")?.dataset.file;
      this.list.replaceChildren(...m.profiles.map((p) => this.row(p, enabled, t.can_apply)));
      this.list.dataset.key = key;
      if (focused && focusedFile !== undefined) {
        [...this.list.children]
          .find((li) => li.dataset.file === focusedFile)
          ?.querySelector(`[data-action="${focused}"]`)
          ?.focus();
      }
    }
    // A rename is over once no question about it is open (a hand-edited file asks first).
    if (this.renamed && t.question === null) {
      const { file, files } = this.renamed;
      this.renamed = null;
      // After this redraw and the dialog's closing: the focus can't leave an open dialog.
      queueMicrotask(() => {
        // Its file while that is still there (refused, cancelled, kept as a copy, or the same
        // file name), or else the one file that is new: the renamed one.
        const rows = [...this.list.children];
        const row = rows.find((li) => li.dataset.file === file) ?? rows.find((li) => !files.has(li.dataset.file));
        row?.querySelector('[data-action="rename"]')?.focus();
      });
    }

    this.clear.disabled = !enabled || !m.clear_offered;
    if (document.activeElement !== this.autostart) this.autostart.checked = m.autostart.on;
    this.autostartNote.hidden = m.autostart.note === null;
    setText(this.autostartNote, m.autostart.note ?? "");
    this.apps.update(m.apps, m.profiles);
  }

  row(p, enabled, canApply) {
    const li = el("li", "profile");
    li.dataset.file = p.file;
    const headingId = uniqueId("profile");
    li.setAttribute("role", "group");
    li.setAttribute("aria-labelledby", headingId);
    const head = el("p", "profile-head");
    head.id = headingId;
    head.append(el("strong", "", p.name ?? p.file));
    if (p.name !== null) head.append(document.createTextNode(` (${p.file})`));
    if (p.startup) head.append(el("span", "badge", "Startup profile"));
    li.append(head);
    if (p.problem) li.append(el("p", "warning", p.problem));

    if (this.renaming === p.file) {
      li.append(this.renameForm(p));
      return li;
    }
    const actions = el("div", "actions");
    const act = (text, name, args, usable, iconName) => {
      const b = button(text, () => command(this, name, args), iconName);
      b.dataset.action = name;
      b.disabled = !usable;
      return b;
    };
    const valid = p.name !== null;
    const rename = button("Rename…", () => {
      this.renaming = p.file;
      this.list.dataset.key = "";
      this.update(this.last);
      this.list.querySelector("input.rename")?.focus();
    });
    rename.dataset.action = "rename";
    rename.disabled = !valid;
    actions.append(
      act("Apply", "apply_profile", { file: p.file }, canApply && valid, "tuning"),
      rename,
      act("Duplicate", "duplicate_profile", { file: p.file }, valid),
      act("Delete…", "delete_profile", { file: p.file }, true),
      act("Use at startup…", "use_at_startup", { file: p.file }, enabled && valid),
    );
    li.append(actions);
    return li;
  }

  renameForm(p) {
    const form = el("div", "field");
    const id = uniqueId("rename");
    const label = el("label", "", "New name");
    label.htmlFor = id;
    const input = el("input", "rename");
    Object.assign(input, { id, type: "text", value: p.name ?? "" });
    const done = () => {
      this.renaming = null;
      this.list.dataset.key = "";
      this.update(this.last);
      this.list.querySelector(`li[data-file="${CSS.escape(p.file)}"] [data-action="rename"]`)?.focus();
    };
    const save = button("Rename", () => {
      const name = input.value;
      this.renaming = null;
      // Its row is drawn again, under its new file name: the focus goes back to its Rename.
      this.renamed = { file: p.file, files: new Set(this.last.manager.profiles.map((q) => q.file)) };
      command(this, "rename_profile", { file: p.file, name });
    });
    const cancel = button("Cancel", done);
    input.addEventListener("keydown", (e) => {
      if (e.key === "Enter") save.click();
      if (e.key === "Escape") done();
    });
    form.append(label, input, save, cancel);
    return form;
  }
}

/**
 * App rules (#19): an application paired with the profile to apply while it runs. The core does
 * the switching and says what it is doing; this only lists the rules and sends the changes.
 */
class AppRules extends HTMLElement {
  connectedCallback() {
    if (this.list) return;
    this.setAttribute("role", "region");
    this.setAttribute("aria-label", "App rules");
    const heading = el("h3", "", "App rules");
    const help = el(
      "p",
      "quiet",
      "While Speed of Light runs in the tray, an application with a rule gets its profile when it starts, and the GPUs go back to what they had when it exits. Applying a profile or returning to stock by hand ends a switch. Nothing switches while the tray isn't running.",
    );

    const toggle = el("div", "set-row");
    const toggleId = uniqueId("switching");
    this.switching = el("input");
    Object.assign(this.switching, { id: toggleId, type: "checkbox" });
    this.switching.addEventListener("change", () => command(this, "set_switching", { on: this.switching.checked }));
    const toggleLabel = el("label", "inline", "Automatic switching");
    toggleLabel.htmlFor = toggleId;
    toggle.append(this.switching, toggleLabel);

    this.problem = el("p", "warning");
    this.line = el("p", "quiet");
    this.empty = el("p", "quiet", "No app rules yet.");
    this.list = el("ul", "profiles");

    // Add: an executable's name, typed, picked from those running now, or browsed for.
    const add = el("div", "field");
    const appId = uniqueId("app");
    const appLabel = el("label", "", "Application");
    appLabel.htmlFor = appId;
    this.app = el("input");
    const runningId = uniqueId("running");
    Object.assign(this.app, { id: appId, type: "text", placeholder: "game.exe" });
    this.app.setAttribute("list", runningId);
    this.running = el("datalist");
    this.running.id = runningId;
    // The applications running now, offered as the box is used.
    this.app.addEventListener("focus", async () => {
      try {
        const apps = await window.__TAURI__.core.invoke("running_apps");
        this.running.replaceChildren(...apps.map((a) => Object.assign(el("option"), { value: a })));
      } catch {
        this.running.replaceChildren();
      }
    });
    this.browse = el("input");
    // The browser gives a file's name, never its folder: the name is all a rule keeps.
    Object.assign(this.browse, { type: "file", accept: ".exe" });
    this.browse.setAttribute("aria-label", "Browse for the application");
    this.browse.addEventListener("change", () => {
      if (this.browse.files.length > 0) this.app.value = this.browse.files[0].name;
      this.browse.value = "";
      this.app.focus();
    });
    const profileId = uniqueId("rule-profile");
    const profileLabel = el("label", "", "Profile");
    profileLabel.htmlFor = profileId;
    this.profile = el("select");
    this.profile.id = profileId;
    this.add = button("Add", () =>
      command(this, "add_app_rule", { exe: this.app.value, profile: this.profile.value }),
    );
    this.app.addEventListener("keydown", (e) => e.key === "Enter" && this.add.click());
    add.append(appLabel, this.app, this.running, this.browse, profileLabel, this.profile, this.add);

    this.append(heading, help, toggle, this.problem, this.line, this.empty, this.list, add);
  }

  update(a, profiles) {
    if (document.activeElement !== this.switching) this.switching.checked = a.switching;
    this.switching.disabled = a.problem !== null;
    this.problem.hidden = a.problem === null;
    setText(this.problem, a.problem ?? "");
    this.line.hidden = a.line === null;
    setText(this.line, a.line ?? "");
    this.empty.hidden = a.rules.length > 0 || a.problem !== null;

    const names = profiles.filter((p) => p.name !== null).map((p) => p.name);
    const key = JSON.stringify([a.rules, names, a.problem]);
    if (this.list.dataset.key === key) return;
    this.list.dataset.key = key;
    const focused = document.activeElement?.closest?.("li")?.dataset.app;
    const focusedAction = document.activeElement?.dataset?.action;
    this.list.replaceChildren(...a.rules.map((r) => this.row(r, names)));
    if (focused !== undefined) {
      [...this.list.children]
        .find((li) => li.dataset.app === focused)
        ?.querySelector(`[data-action="${focusedAction}"]`)
        ?.focus();
    }

    const chosen = this.profile.value;
    this.profile.replaceChildren(...names.map((n) => Object.assign(el("option", "", n), { value: n })));
    if (names.includes(chosen)) this.profile.value = chosen;
    this.add.disabled = names.length === 0 || a.problem !== null;
    // The box empties once its rule is made: the core said yes by listing one more.
    if (this.ruleCount !== undefined && a.rules.length > this.ruleCount) this.app.value = "";
    this.ruleCount = a.rules.length;
  }

  row(r, names) {
    const li = el("li", "profile");
    li.dataset.app = r.app;
    const headingId = uniqueId("rule");
    li.setAttribute("role", "group");
    li.setAttribute("aria-labelledby", headingId);
    const head = el("p", "profile-head");
    head.id = headingId;
    head.append(el("strong", "", r.app));
    if (r.active) head.append(el("span", "badge", "Switched now"));
    li.append(head);
    if (r.missing) li.append(el("p", "warning", `There's no profile named "${r.profile}" in your profile folder, so this rule can't switch.`));

    const actions = el("div", "actions");
    const id = uniqueId("rule-choice");
    const label = el("label", "inline", "Profile");
    label.htmlFor = id;
    const choice = el("select");
    choice.id = id;
    choice.dataset.action = "profile";
    const options = r.missing ? [r.profile, ...names] : names;
    choice.replaceChildren(...options.map((n) => Object.assign(el("option", "", n), { value: n })));
    choice.value = r.profile;
    choice.addEventListener("change", () => command(this, "set_app_rule_profile", { exe: r.app, profile: choice.value }));
    const remove = button("Remove", () => command(this, "remove_app_rule", { exe: r.app }));
    remove.dataset.action = "remove";
    actions.append(label, choice, remove);
    li.append(actions);
    return li;
  }
}

/**
 * One line above every screen: an administrator prompt being waited on, what came of it, or why
 * a tray action didn't happen. The window has no pop-ups of its own; a screen reader hears it.
 */
class Notice extends HTMLElement {
  connectedCallback() {
    if (this.text) return;
    this.className = "banner";
    this.setAttribute("role", "status");
    this.text = el("p", "banner-title");
    this.dismiss = button("Dismiss", () => command(this, "dismiss_notice"));
    this.append(this.text, this.dismiss);
    this.hidden = true;
  }

  update(n) {
    this.hidden = n === null;
    if (!n) return;
    this.classList.toggle("banner-error", n.kind === "failed");
    this.classList.toggle("banner-warning", n.kind === "waiting");
    setCommandText(this.text, n.text);
    // The core says when it can be put away: not while a prompt waits.
    this.dismiss.hidden = !n.dismissable;
  }
}

customElements.define("sol-app-rules", AppRules);
customElements.define("sol-profile-manager", ProfileManager);
customElements.define("sol-notice", Notice);
