# Testing

The bet this project makes is that disciplined testing is how a community tool beats an
established one. One person can't own every combination of GPU × VBIOS × driver × laptop and
desktop, so the strategy is layered. Each layer catches what the one below can't.

## Layer 1: unit and property tests (hermetic, every PR)

`cargo test --workspace`. No GPU, no network, no admin rights.

- `sol-core`: fan curve math and controller (including `proptest` properties), profile parsing,
  the compat matrix, the tuner's plan/gate/verify logic, the crash guard, simulator physics.
- `sol-ipc`: protocol round trips, a pinned wire format, framing (malformed and oversized
  input), and a real named-pipe round trip including the anti-squatting check.
- `sol-nvidia`: error and throttle-reason mapping.
- `sol-service`: the Windows service's registration (account, start type, recovery actions, a
  command line holding only the simulation, and uninstall reading simulated registrations from
  this version and earlier ones), the service config (strict parsing, ranges and defaults, and
  loading a missing, invalid or untrusted file), the console's flags winning over the config,
  which backend states are retried, the rule behind `run`'s refusal while the installed service
  owns the GPUs, the startup-profile trust check against real ACLs on temporary files, and
  staging a startup profile in a temporary state folder (a good file stored where only
  administrators can change it, a missing or invalid one changing nothing, clearing).
- `sol-cli`, by running the real `sol` binary: what it prints when nothing serves the pipe (an
  unserved pipe name), and that its text output through a pipe is UTF-8. Unit tests in
  `format.rs` pin the text `sol status` prints for the startup profile and the policy caps.

## Layer 2: closed-loop simulation (hermetic, every PR)

`crates/sol-service/tests/service.rs` runs the real `Service` against `SimulatedGpu`. That
covers the thermal model, firmware auto-fan, the power cap and fault injection (ignored writes,
permission errors, dead sensors, failing fan writes, lost device), a driver that is still
loading when the service starts, a tuning tool that starts later, policy caps binding the
startup profile and every request, a rejected service config blocking every write but a return
to stock, what `status` reports about the startup profile in each state and the caps in force,
and uninstall's return to stock. Simulated time advances in
1 s steps, so a 10-minute load test runs in milliseconds. These tests assert outcomes ("the
GPU never reaches slowdown"), not implementation details.

To add a fault, add a flag to `sim::Faults`, implement it in `SimulatedGpu`, and write a
service test that asserts the safe outcome.

`crates/sol-gui/tests/core.rs` runs the GUI core against the same real `Service` on
`SimulatedGpu`, over in-memory duplex streams served by `sol-ipc`'s `serve_connection`: the
pipe's framing, with no pipe, so it runs on any OS. A test connector can take the service down
for a given reason, which ends every open connection. That covers the poll and what the
dashboard and the tray tooltip show (`n/a` for a sensor the driver doesn't expose, limiters as
reasons, notices, the startup profile and backends), the crash-guard banner and Clear, and the
unreachable states: not installed, stopped, a development pipe nothing serves, a service that
stops mid-session and comes back, and one that speaks another protocol version, which gets
nothing but the handshake. `crates/sol-gui/tests/tuning.rs` covers the tuning panel the same
way, with a temporary profile folder: drafts (unsaved marking, outliving the service, the
questions before Close and Quit), the sliders' bounds at the driver's range and the policy caps, saving and opening
profiles with the question before overwriting a hand-edited file, every apply outcome (Not
enforced and Failed from the simulator's faults, Rejected from a cap, Blocked from the
matrix), the one-shot unverified opt-in that broken never gets, several GPUs, and Return to
stock. `crates/sol-gui/tests/fan.rs` covers the fan-curve editor the same way: the fan modes,
each keeping its settings across a switch; a curve, a fixed duty and firmware control applying
as the GPU's fan mode; points dragged within their bounds and added with the mouse or the
keyboard; refusals in `sol-core`'s own words that change nothing, matching what the service
refuses; the driver's minimum duty drawn as a floor; the critical band the service enforces,
the lowest of every GPU a curve applies to; the live marker; a GPU without fan control; and
the Advanced section's tuning fields. `crates/sol-gui/tests/profiles.rs` covers the profile
manager the same way, with a fake per-OS module that records the elevated commands and
autostart changes it is asked for and answers with the exit code, refusal or failure a test
gives it, so nothing runs elevated: creating, renaming (case-only, a name another profile or an
unsaved draft has, the question before rewriting a hand-edited file and its renamed copy),
duplicating and deleting files; applying a saved file rather than its draft; the tray's *Apply
profile* and when it opens the window; *Use at startup* and *Clear* reaching the installed
service's `set-startup-profile` with the full path, the policy-caps warning, a failed or
declined prompt, and one prompt at a time; the dashboard naming the startup profile's file;
*Install the service* only while it isn't installed, and `--install-simulate`; and autostart,
off by default. All four files share `tests/common`. The Windows per-OS module's command-line
quoting has unit tests in `crates/sol-gui/src/windows.rs`. The Tauri shell, the Windows
connector, the rest of the Windows per-OS module (the UAC prompt, the `Run` key) and the
frontend aren't automated: each GUI change carries a manual smoke checklist run against
`sol-service run --simulate 2 --pipe …` with `sol-gui --pipe …`, and *Install the service* is
tried with `sol-gui --install-simulate 1`, which registers a real Windows service on a simulated
GPU, so it is asked for like `sol-service install --simulate`. Without `--allow-unverified`,
every write to a simulated GPU comes back Blocked as unverified; `--sim-ignore-writes` makes
the simulated GPUs keep their power limit and offsets, so those writes come back Not enforced.

The window can be read and driven without looking at the screen, through WebView2's remote
debugger (the Chrome DevTools Protocol), as #64's and #67's checks were (#72):

- From PowerShell, set `$env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = "--remote-debugging-port=9333"`,
  and point `$env:APPDATA` at a scratch folder so the profiles stay out of your real
  `%APPDATA%\SpeedOfLight\profiles`. Then start `sol-gui --pipe \\.\pipe\<name>` against a console
  `sol-service run --simulate N --pipe \\.\pipe\<name>`. PowerShell returns at once for a GUI
  app while it keeps running (`Get-Process sol-gui`).
- `http://127.0.0.1:9333/json/list` lists the targets (the first answer can take a few seconds
  while WebView2 starts). The `type: "page"` target's `webSocketDebuggerUrl` takes the protocol
  over a WebSocket: `Runtime.enable`, then `Runtime.evaluate` with `awaitPromise` and
  `returnByValue` reads the page and drives it (query elements, click buttons), and
  `Runtime.exceptionThrown` and `Runtime.consoleAPICalled` (errors and warnings) catch the
  frontend's errors. Node 22 or later needs nothing installed: its built-in `fetch` and
  `WebSocket` are enough.
- It doesn't reach the tray menu, the UAC prompts, the `Run` key at login or Narrator, which stay
  on the manual checklist.

### Service acceptance run (manual, elevated, simulated GPUs)

Some of the Windows service can't run in the hermetic suite: the Service Control Manager's stop
and shutdown requests reaching the graceful stop, the restart after the process is killed, the
owner change on the state folder (it needs elevation), the log files, `run`'s refusal while the
service runs, and `sol`'s "not installed / stopped" message. Those are checked by hand from an
elevated terminal with `sol-service install --simulate 1`, so no real GPU is touched: `sol
status`, kill the process and see Windows restart it (`sol status` answers again, and the log has
a second `service started`), check that `sol-service run` refuses while it runs, stop and start it
from the Services console, check the folder's owner and ACL and the log files, change and clear
the startup profile with `sol-service set-startup-profile` (a bad file changing nothing),
`sol-service uninstall`, then check `sol`'s "not installed" message. The steps are on the wiki
page [Service-Acceptance-Run-2026-11-26](https://github.com/jwh3times/speed-of-light/wiki/Service-Acceptance-Run-2026-11-26);
the first run passed every step (#35). That run predates `set-startup-profile`, whose steps are
on [Startup-Profile-Acceptance-Run-2026-12-08](https://github.com/jwh3times/speed-of-light/wiki/Startup-Profile-Acceptance-Run-2026-12-08)
(#78).

## Layer 3: live read-only probes (manual, on real hardware)

`cargo test -p sol-nvidia -- --ignored --nocapture` enumerates devices and reads capabilities,
telemetry and tuning state, and sanity-checks the values. It never writes. Run it on every GPU
you can get access to, on every new driver.

## Layer 4: hardware selftest (manual, opt-in, writes)

`sol selftest --write` (elevated, other tuning tools closed) nudges each control: power limit
−10 %, core +15 MHz, memory +50 MHz, fans to 60 %. It reads each one back, restores the
original values, and confirms the restore. It prints ready-to-paste `compat/matrix.toml` entries.
This is how the matrix grows. See [compat-matrix.md](compat-matrix.md).

## Layer 5: community hardware reports

`sol doctor` produces a redacted JSON report. Reports come in through the hardware-report
issue template and feed the matrix. The project's real test lab is its users. The job of
the tooling is to make reporting take two minutes.

## Planned

- **Record/replay devices**: capture real NVML telemetry and errors to fixtures, then replay
  them in CI, so a bug seen on a user's laptop becomes a permanent regression test.
- **Driver-update canary**: a self-hosted runner with real GPUs that runs layers 3 and 4 on
  every new driver release, and opens a PR that updates the matrix.
- **Stability testing as a feature**: an automated undervolt/offset search that runs a stress
  load and watches for errors, so stability isn't left to "run a game for an hour".
