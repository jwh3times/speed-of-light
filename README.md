![](assets/brand/kit/campaign/readme.png)

# Speed of Light

[![CI](https://github.com/jwh3times/speed-of-light/actions/workflows/ci.yml/badge.svg)](https://github.com/jwh3times/speed-of-light/actions/workflows/ci.yml)
[![License: AGPL-3.0](https://img.shields.io/badge/license-AGPL--3.0-blue.svg)](LICENSE)

**Open, vendor-neutral GPU tuning, fan control and monitoring for Windows. It's built to be the
safe default that replaces MSI Afterburner.**

> **Status: pre-alpha.** NVIDIA monitoring works and is verified on real hardware. The service
> installs as a Windows service. Power limit, clock offsets and fan control are verified on one
> driver so far, 621.47 on Ampere cards (from an RTX 3080 Ti's self-test). Anything unverified
> stays blocked unless you opt in with `--allow-unverified`. The tray GUI (`sol-gui`) shows a dashboard and the last hour as graphs,
> and tunes the power limit, clock offsets and fans, with a fan-curve editor and a profile
> manager; an in-game overlay is still to come.
> See the [PRD](docs/PRD.md) and [ROADMAP](ROADMAP.md).

## Why

Afterburner is maintained by essentially one developer, and its stable releases arrive years
apart. The newer tools are single-vendor, and they break whenever a driver changes underneath
them. Speed of Light competes on **trust**:

| | |
| --- | --- |
| **Verified writes** | Every setting is read back after it's applied. If the driver accepts a value but ignores it, you see `NOT ENFORCED`, not "Applied". |
| **Proven driver support** | A [compatibility matrix](docs/compat-matrix.md) built from community hardware reports. Unverified driver/GPU combinations are opt-in. Known-broken ones are blocked with the reason. |
| **Fails toward cooling** | Fan curves hand control back to the GPU firmware if the sensor dies, if writes fail, or if the service stops. A fixed fan speed is overridden before thermal slowdown. [Every guarantee has a test.](docs/safety.md) |
| **Crash guard** | A profile that crashed your PC isn't re-applied at the next boot. |
| **Honest readings** | A sensor your card doesn't have shows `n/a`, never `0 °C`. |
| **No kernel driver** | Only vendor-supported user-mode APIs, so there's nothing for Defender or anti-cheat to flag. |
| **Vendor-neutral** | NVIDIA today. AMD (ADLX) and Intel (IGCL) plug into the same interface. |

## Features

| Area | Now | Planned |
| --- | --- | --- |
| Monitoring | Temps, clocks, power, utilization, VRAM, fans, throttle reasons (NVIDIA); the last hour as graphs in the GUI; timed JSON recordings with `sol record` | Hotspot/memory temps, CSV logging, logging from the service or the GUI |
| Tuning | Power limit, core/memory offsets (opt-in until verified), reset to stock | V/F curve editor, undervolt assistant |
| Fans | Auto, fixed, curves with hysteresis, ramp limits, critical override, watchdogs | Per-fan curves, other temperature sources |
| Profiles | Strict TOML, device targeting, startup profile, app rules (a profile while an application runs) | Hotkeys |
| Overlay | n/a | PresentMon frame metrics, RTSS integration, native overlay |
| Interfaces | `sol` CLI, JSON-lines IPC, tray GUI with a dashboard, history graphs, a tuning panel, a fan-curve editor and a profile manager | n/a |
| Vendors | NVIDIA (NVML) | AMD (ADLX), Intel (IGCL) |

## Quick start

Needs Windows 10/11 (x64). NVIDIA monitoring uses the NVML library that ships with the driver,
so there's nothing else to install.

### Download a release

Every merge to `main` is a release. Each [GitHub Release](https://github.com/jwh3times/speed-of-light/releases)
has `speed-of-light-v<version>-windows-x64.zip`, built by CI from that release's tagged commit,
and a `SHA256SUMS.txt` beside it. The zip holds `sol.exe`, `sol-service.exe`, `sol-gui.exe`,
`examples\profiles\`, `examples\config.toml`, this README, the license, `SECURITY.md` and the
release notes.

```powershell
# In the folder you downloaded both files to
(Get-FileHash .\speed-of-light-v<version>-windows-x64.zip -Algorithm SHA256).Hash.ToLower()   # compare with SHA256SUMS.txt
Expand-Archive .\speed-of-light-v<version>-windows-x64.zip -DestinationPath .
cd .\speed-of-light-v<version>-windows-x64
$env:Path = "$PWD;$env:Path"
```

### Or build from source

Needs [rustup](https://rustup.rs). `rust-toolchain.toml` pins Rust 1.88, which rustup installs on
the first build.

```powershell
git clone https://github.com/jwh3times/speed-of-light
cd speed-of-light
cargo build --release
$env:Path = "$PWD\target\release;$env:Path"
```

### Try it

```powershell
# Read-only, no service needed
sol probe                    # GPUs, capabilities, live readings, conflicting tools
sol doctor -o report.json    # redacted hardware report
sol record --out samples.json  # one minute of read-only observations
sol recording inspect samples.json  # check a recording and summarise what it holds

# Try everything safely against a simulated GPU
sol-service run --simulate 1 --pipe \\.\pipe\sol-dev    # in one terminal
sol --pipe \\.\pipe\sol-dev status                      # in another
sol --pipe \\.\pipe\sol-dev apply --allow-unverified examples\profiles\quiet-curve.toml
sol --pipe \\.\pipe\sol-dev watch
sol --pipe \\.\pipe\sol-dev reset
```

A service you run unelevated needs its own pipe name: on the default pipe, `sol` and the GUI
trust only a service running as an administrator or SYSTEM, and refuse anything else as an
impostor.

### Record an intermittent problem

Choose a new output file. `sol record` reads the GPUs directly, without the service or any
change to GPU settings. For example, to capture two minutes at half-second intervals, run
`sol record --out readings.json --duration 120 --interval-ms 500`. To try it without hardware,
add `--simulate 2`.

The default is 60 seconds at 1,000 ms intervals. Use a positive whole number of seconds and
an interval from 250 to 5,000 ms. A slow poll skips missed deadlines. The recording includes
backend startup and discovery, GPU capabilities, then telemetry, tuning settings and fan
targets. It keeps relative timings and error categories. Each recording gives GPUs fresh
identifiers. If a GPU drops off the bus, it keeps reading every GPU and looks for the lost one
again after 2, 4, 8 and 16 seconds and then every 30 seconds; a GPU that comes back keeps its
identifier, and one that appears only then is noted but not read. Nothing is uploaded.

Review a recording before sharing it. `sol recording inspect readings.json` summarises the
hardware, whether it was simulated, the timing, which reads failed and how often discovery ran
again after a GPU was lost. `sol recording validate
readings.json` checks the file as a maintainer would, and both refuse a file that fails. The
checks cover the schema, the 32 MiB limit, unknown fields, references, timings and anything
redaction wouldn't have written. Each problem gives its location without repeating the file's
text. The file ends with a SHA-256 checksum of its content, so re-indenting it or changing its
line endings is fine, but changing a value is not. Anyone can recompute a checksum, so a match
shows the file is intact, not who made it. Recordings made with v0.15 or v0.16 have no checksum,
those made with v0.17 aren't split into segments, and those made with v0.18 can't hold a search
for a lost GPU. All of them are refused, so record them again.

`inspect` and `validate` also read the recording `sol selftest --write --record` makes (see
[Help verify your GPU](#help-verify-your-gpu)), one file on its own, never as a segment.
`inspect` shows the GPU, how many calls the selftest made, each change with whether the driver
accepted it, the reads that failed, and how the selftest ended: complete, interrupted, stopped
at the recording's 1,000-call limit, or aborted because the GPU couldn't be read.

A long recording rotates into numbered segments of at most 32 MiB beside the file you named:
`readings.json`, then `readings.2.json`, `readings.3.json` and so on. Every segment carries the
recording's identifier and its number, and each one after the first carries the checksum of the
segment before it and a copy of discovery marked as inherited, so any segment can be inspected,
validated and replayed on its own. Give several segments to `inspect` or `validate` to check
them as one recording: `sol recording validate readings.json readings.2.json readings.3.json`.
That also checks that they are consecutive segments of the same recording, and refuses a gap or
a segment from another recording. A single segment, or a run that misses the start or the end,
is reported as part of a recording, never as the whole run. When `sol record` ends normally
or on Ctrl+C with several segments left, it prints the command that checks them. Name each
file explicitly because `sol`, PowerShell and Command Prompt don't expand wildcards here.

Ctrl+C (or Ctrl+Break) ends a recording early: the segment being written is saved, marked as
interrupted, and `sol record` prints what it saved. Until a segment is finished, `sol record`
writes it as a `.partial` file beside it (`readings.json.partial`, `readings.3.json.partial`),
getting each sample onto the disk before it reads the next. It publishes each segment under its
own name once it's full, and the last one at the end, and never overwrites an existing file. A
second Ctrl+C stops it at once, for a capture stuck waiting on the driver, and leaves the segment
being written as its `.partial` file. So does a crash of `sol` or of Windows, with every sample
written before it. If the disk fills, the storage error names the first and last completed
segments still on disk and any nonempty `.partial` file. It refuses to start if any file
is already named as one of the recording's segments or their `.partial` files, such as one left
from an earlier run.

To share a shorter interval, run
`sol recording extract readings.json --from 10 --to 15 --out clip.json`. Give one timed
segment or several consecutive ones. Elapsed seconds count from the start of the recording.
The new file keeps whole polls starting in seconds 10 through 14 and the discovery details
needed to replay them. Inspect it before sharing. The interval must contain a poll and the
fixture must fit in 32 MiB. Extract from original or recovered segments. Selftest recordings
and existing selections stand alone.

When reporting a fault, include what you expected, what happened, and the elapsed second
when it happened. Keep enough of the lead-up to show the change. Run
`sol recording validate clip.json` and `sol recording inspect clip.json`, then review the
JSON yourself for identifying details. Share only a reviewed clip, keeping the original
local. No selftest is needed. A maintainer can [turn the clip into a regression
test](docs/testing.md#regression-fixtures). A replay alone cannot verify a driver.

To get the samples back from a `.partial` file, recover them into a new file:
`sol recording recover readings.3.json.partial --out readings.3.recovered.json`. It copies the
complete samples that pass every check into a new segment of the same recording, marked
recovered, and says what it left out: it stops at the first sample cut short, damaged or failing
the checks. It never replaces a file and leaves the `.partial` file as it was; move it away or
delete it before recording to that name again. `inspect` and `validate` report a recovered
segment as the end of a recording whose real end was lost, and refuse a segment after it. A
finished segment needs no recovering, and `recover` refuses it: if a file took a finished
segment's name while it was being written, the segment stays whole as its `.partial` file, so
check it with `sol recording validate` and give it a name of its own.

To catch a problem that turns up overnight, record until you stop it, and cap the disk it may
use: `sol record --out readings.json --continuous --max-storage-mib 2048`. Every segment is kept
unless you give `--max-storage-mib`. With it, `sol record` deletes this recording's oldest
segments, never any other file, so that what's left and the segment being written stay within
the budget, which must hold two full segments (64 MiB). Each segment notes the budget and how
many segments had been discarded when it began, so `inspect` and `validate` report the missing
start of what's left as discarded by rolling retention rather than lost. They read one segment at
a time, so checking a night's segments needs no more memory than checking one.

### The GUI

`sol-gui` is a tray client for the service. It needs nothing installed beyond the WebView2
runtime, which Windows 11 and most Windows 10 machines already have. Like `sol`, it is an
ordinary unelevated client: it never runs a service of its own and never touches the GPU, and
quitting it changes nothing the service is doing. The three things that need an administrator
(**Install the service**, **Use at startup** and **Clear startup profile**, below) each run one
`sol-service` command through one administrator prompt; the GUI itself never runs elevated.

```powershell
sol-gui                                         # talks to the installed service
sol-gui --background                            # starts in the tray, with no window
sol-gui --pipe \\.\pipe\sol-dev                 # or to a console session:
sol-service run --simulate 2 --pipe \\.\pipe\sol-dev
```

It lives in the system tray: the tooltip shows each GPU's temperature and fan mode, and the
menu has **Open Speed of Light**, **Apply profile** (each of your saved profiles), **Return to
stock** (every GPU, at once), **Automatic switching** (below) and **Quit**. Applying from the
tray opens the window only when there is something to see: a question (a profile for several GPUs asks first), a result that isn't
fully applied, or why it couldn't apply. Closing the window
leaves it in the tray, using no GPU and a few MiB of memory, and launching it again opens the
window it already has. The dashboard shows each GPU's telemetry (a sensor the driver doesn't expose reads `n/a`), what is limiting its clocks,
its fan mode and active profile, and the service's notices. It also shows the startup profile
(and which of your profile files has its name) and what the service did with it, what the
service applies at its next start once the startup profile was set or cleared since, each
backend's state, and a tripped crash guard as a banner with **Clear**. When the service isn't
installed, is stopped, or comes from a different release, the GUI says which and shows the
command that fixes it; when an impostor holds the pipe, it names that process and how to end it.
Either way, its controls stay disabled. While the service isn't installed, it
also offers **Install the service**: one administrator prompt, then `install` of the
`sol-service.exe` beside the GUI, with no service config or startup profile (the defaults, with
no caps). The window has the project's colours, light or dark with the system, and uses your own
colours in Windows high contrast. The one orange button is the main action: **Apply**, in the
Tuning screen.

The **History** screen graphs the picked GPU's last hour: temperature, core and memory clocks,
power draw, utilization and each fan's duty. The GUI records a reading every second while it
runs, with the window open or closed, so the graphs show what happened while you played. It keeps
them in memory only, so quitting the GUI loses them. A sensor the driver doesn't expose, a failed
read, or a time nothing was read (the service unreachable, the PC asleep) is a gap in the line,
never a zero. Below each graph, each line's latest value and its range over the hour are written
out for screen readers.

The **Tuning** screen edits a named profile: one of yours, or a new one, which targets the GPU
picked at the top of the window. Its sliders set the power limit (as a percentage of stock or in
watts) and the core and memory clock offsets, and stop at the driver's range and your service
config's policy caps. Its **Fans** section sets who drives the fans: leave them as they are,
firmware control, a fixed duty or a curve. The curve editor draws the curve's points to drag
(or Tab to one and move it with the arrow keys; click empty space or press Insert to add a point,
Delete to remove one), the driver's minimum duty as a floor, the band from the critical
temperature up where the fans run at 100 % (lowered to the GPU's slowdown temperature, as the
service does), and a marker at the picked GPU's temperature now. Its **Advanced** section sets
the curve's hysteresis, ramp rates, critical temperature and sensor-failure threshold. An edit
the service would refuse is refused there, in the service's words, and the curve stays as it
was. **Apply** sends it to the service, and **Save** writes it to your profile
folder, `%APPDATA%\SpeedOfLight\profiles\`, as the same TOML `sol apply` reads. Before it first
overwrites a file you edited by hand, it asks, and offers **Save as copy**. Edits you haven't
saved stay when you close the window, and closing a profile or **Quit** asks before discarding
them. After an apply, each item says whether it took effect, in plain words: Applied, Not
enforced (with the value set and the one the driver reads back), Rejected, Blocked or Failed, each
with an icon and a colour (green for Applied, red for Failed, amber for the rest). An item blocked
because nobody has verified it on your driver offers **Apply anyway**, for that one apply, after a
warning that names the risk; one known to be broken never does. A profile that applies to more
than one GPU asks before it applies. If the service rejects its config or sends an invalid
write policy, you can still monitor the GPU and edit and save profiles locally. The sliders
show driver limits while policy limits are unavailable. Applying a profile is disabled.

The Dashboard shows the **Effective write policy** from the running service, even without
a GPU. It lists the service config origin, console overrides, unverified write rule and
policy caps. A rejected service config leaves a warning on every tab and in the tray.
Clearing the crash guard does not clear that warning. If the connection drops or the
policy becomes unreadable, the GUI marks the rejection as last known until the service
reports a healthy policy.

Two recovery buttons at the top of every screen work on the selected GPU even when tuning
is blocked. **Return fans to firmware** leaves power and clocks alone. **Return to stock**
also restores the default power limit and clears clock offsets. If the service connection
breaks during a write, the GUI reports **Write outcome unknown** and asks for fresh status.
Check the settings before trying again. The GUI won't resend your manual request on reconnect.

The **Profiles** screen lists every file in your profile folder, with why a file can't be used
when it isn't a valid profile, and marks the one whose name the service's startup profile has:
the one the installed service applies at its next start, so the mark moves as soon as **Use at
startup** or **Clear startup profile** succeeds.
**Create** makes a profile for the picked GPU and opens it in Tuning. **Rename**, **Duplicate**
and **Delete** work on the files; delete asks first, and renaming a file you edited by hand asks
before rewriting it, offering **Save a renamed copy** to keep the original. **Apply** applies the
saved file, not an unsaved draft of it. **Use at startup** makes a profile the one the service
applies at every start, through one administrator prompt (`sol-service set-startup-profile`,
below). It warns first if the policy caps would block part of the profile or the service
has rejected its config and would skip the entire profile. The
service keeps its own copy, so a later edit to the file needs **Use at startup** again, and it
takes effect at the next service start. **Clear startup profile** removes it the same way. A
checkbox starts the GUI in the tray when you log in (`sol-gui --background`, for your user only);
it is off until you turn it on.

**App rules**, at the bottom of the Profiles tab, pair an application with a profile: while
`Cyberpunk2077.exe` runs, apply `gaming`, say. Pick the application from those running now, type
its executable's name or browse for it; a rule matches the file name, whatever its folder or case.
When an application starts, the tray GUI applies the profile without opting in to unverified
writes. When it exits, the GUI normally restores the previous profile (or stock if the profile
is gone or the GPUs had different ones). Turning off **Automatic switching** or quitting the GUI
also tries to restore it. Applying a profile by hand or using either recovery button ends a switch.

The status line explains when switching pauses. A rejected service config, invalid policy or tripped
crash guard blocks automatic changes, including restoration. The rules stay saved. After a
disconnect or policy change, the GUI discards the previous restoration and checks which
applications are still running once the service allows tuning again. If a write loses its
reply, check the GPU settings and close the matched applications before switching again.

Renaming a profile carries its rules along, and deleting it says which rules go with it.
If the GUI is killed, the application's profile stays applied. The rules are in
`%APPDATA%\SpeedOfLight\app-rules.toml`.

To control a real GPU, install the service from an **elevated** terminal (or with the GUI's
**Install the service**, which takes no service config or startup profile). Close Afterburner,
Fan Control and other tuning tools first: two tools driving the same fans fight each other.
`sol probe` lists any that are still running, and the service warns while one is.

```powershell
# Elevated. Installs (or upgrades) the Windows service and starts it.
sol-service install --config examples\config.toml --startup-profile examples\profiles\quiet-curve.toml
sol status                            # from any terminal

# Elevated. Stops it, returns every GPU to stock, and removes it.
sol-service uninstall                 # --purge also deletes the logs and crash guard
```

The service starts at boot and Windows restarts it within seconds if it dies. Each start hands
the fans back to firmware control before anything else. It runs from a copy in
`%ProgramFiles%\SpeedOfLight`. Its service config and startup profile are copies kept in
`%ProgramData%\SpeedOfLight` (with the logs), so editing your file changes nothing by itself. To
change the service config, run `install` again. To change or remove the startup profile without
reinstalling, run `sol-service set-startup-profile <file>` or `sol-service set-startup-profile
--clear`, elevated (the GUI's **Use at startup** and **Clear startup profile** run them for
you): it checks the file as `install` does, a bad one changes nothing, and the new profile
applies when the service next starts. `sol status` shows the change at once, as what the next
start applies.

The service config (`examples\config.toml` shows every key) holds your policy caps (the highest
power limit and clock offsets the service will ever apply, whoever asks), the tick rate, the
crash guard's stability window, the log level and `allow_unverified`. Without `--config` the
service runs on the defaults, with no caps. If the service can't trust, read or validate the
installed copy, it keeps monitoring and refuses every write except `sol reset` and `sol fan auto`.
Each GPU's notice in `sol status` and each refused write explain which check failed. Check the
service log for details, especially if no GPU is present. Have an administrator correct the
file and repeat the install command with the corrected `--config` file and the same startup
profile and simulation options.

Until your GPU and driver are in the compatibility matrix, the startup profile's power, clock and fan
settings (all but `mode = "auto"`) stay blocked unless the config sets `allow_unverified = true`,
and the service log shows the profile as not fully applied. `sol status` (and `sol --json status`)
starts with the startup profile and what happened to it at this start (applied, applied in part,
waiting for a GPU, skipped because the crash guard tripped, writes are blocked or no GPU was
found, or rejected and why), then, once the startup profile was set or cleared since, what the
installed service's next start applies (`at the next start: ...`; the JSON always carries it as
`next_startup_profile`, `null` in a console session), and the effective write policy.

Even with no GPUs, `sol status` shows where the settings came from, whether the console
command specified `--allow-unverified` and whether unverified writes need per-request
consent. If the service rejected its config, `sol status` explains how to recover and
exits with code 0.
In `sol --json status`, `policy_caps: null` means the caps are unavailable. Within a caps
object, a `null` limit means uncapped and a zero offset cap means no offset is allowed.
See the [protocol v6 fields](docs/architecture.md#state). Upgrade the service and clients
together. If the policy in the reply is missing or inconsistent, tuning is blocked and
`sol status` exits with code 1. Text output still shows the readings. JSON status leaves
standard output empty. `sol watch --json` keeps streaming telemetry samples and sends
the warning to standard error.

To try the service without touching your GPU, install with `--simulate 1`. For a console session instead,
use `sol-service run` from an elevated terminal while the service isn't running; it takes
`--config` too, plus `--tick-ms`, `--stability-secs`, `--log-level` and `--allow-unverified`,
which win over the file.

### Profiles

```toml
schema = 1
name = "Quiet curve"

[power]
percent = 90                 # of the card's stock limit (or: watts = 300)

[clocks]
memory_offset_mhz = 500

[fan]
mode = "curve"               # "auto" | "fixed" | "curve"
points = [[40, 30], [55, 38], [65, 50], [75, 75], [83, 100]]
```

`sol profile check <file>` validates a profile without applying it. Unknown keys are errors,
so a typo can't silently do nothing.

### Scripts

Scripts should use `--json`, which every command takes: it carries temperatures, clocks and power
as numbers. The text output is UTF-8. A PowerShell console on its default code page decodes
captured text with that code page, so `88 °C` comes out as `88 ┬░C`. Set
`[Console]::OutputEncoding = [Text.Encoding]::UTF8` before capturing it.

## Help verify your GPU

Hardware reports are the most valuable contribution, and they don't need any code:

1. Close other tuning tools.
2. `sol doctor -o report.json` (read-only; GPU IDs are hashed).
3. Optional, from an elevated terminal: `sol selftest --write`. It nudges each control for a
   few seconds (power −10 %, core +15 MHz, memory +50 MHz, fans 60 %, or 75 % when they
   already run near 60 %), verifies it, and restores the original. Ctrl+C stops it early, once
   the test under way has put its setting back; closing the window instead could leave a test
   setting applied. Only a finished run prints the compatibility-matrix entries.
   Add `--record selftest.json` to also save every call the selftest makes to the GPU: each
   change and its exact value, each read-back, what the driver returned and how long it took.
   That shows a maintainer whether the driver refused a change or accepted one it didn't
   apply. Recording needs `--write` and changes nothing itself; it's redacted like
   `sol record`'s files. Before you share it, run `sol recording inspect selftest.json` for a
   summary, and look through the file itself to check it holds nothing private.
   The file must be new: the selftest stops before its first change if it isn't.
   The report on screen is the same with or without it. The recording is saved however the
   selftest ends, even when it stops at once because the driver refused to be read. If the
   recording can't be saved, the selftest still puts every setting back and says why on stderr,
   and exits 3 when no test or restore failed; a file that couldn't take the recording's name is
   kept beside it, under the name stderr gives.
4. [Open a hardware report](https://github.com/jwh3times/speed-of-light/issues/new?template=hardware-report.yml)
   with both outputs, and the selftest's recording if you made one.

## How it's built

```
sol CLI / GUI / scripts ──JSON lines over a named pipe──► sol-service (elevated) ──► sol-core ──► vendor backends
```

| Crate | Role |
| --- | --- |
| [`sol-core`](crates/sol-core) | Domain model, safety gate (plan, compatibility check, write, verify), fan-curve engine, profiles, compatibility matrix, crash guard, GPU simulator. No hardware access. |
| [`sol-nvidia`](crates/sol-nvidia) | NVIDIA backend over NVML |
| [`sol-amd`](crates/sol-amd), [`sol-intel`](crates/sol-intel) | Detection only, for now |
| [`sol-ipc`](crates/sol-ipc) | Versioned protocol over a locked-down named pipe |
| [`sol-service`](crates/sol-service) | Owns the hardware: control loop, watchdogs, IPC server |
| [`sol-cli`](crates/sol-cli) | The `sol` command |
| [`sol-gui`](crates/sol-gui) | The tray client: a Tauri shell over a tested, transport-free core, with a plain HTML, CSS and JavaScript frontend embedded at build time |

Documentation:

- [Product requirements](docs/PRD.md)
- [Architecture](docs/architecture.md)
- [Safety invariants](docs/safety.md)
- [Testing strategy](docs/testing.md)
- [Vendor APIs](docs/vendor-apis.md)
- [Landscape](docs/landscape.md)

## Development

```powershell
cargo test --workspace                                # hermetic: no GPU or admin needed
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
cargo test -p sol-nvidia -- --ignored --nocapture     # read-only live probe on an NVIDIA GPU
```

See [CONTRIBUTING.md](CONTRIBUTING.md) and [AGENTS.md](AGENTS.md). Security issues: see
[SECURITY.md](SECURITY.md).

## License

[GNU Affero General Public License v3.0 only](LICENSE) (`AGPL-3.0-only`). You may use, study,
modify and share this software. If you distribute it, or make a modified version available to
users over a network, you must release your source under the same license.

## Disclaimer

Changing GPU power, clocks and fan behaviour can cause instability, data loss or hardware
damage. You use this software at your own risk. It comes with no warranty (see sections 15–16 of
the license). Speed of Light isn't affiliated with or endorsed by NVIDIA, AMD, Intel or MSI.
"MSI Afterburner" is a trademark of Micro-Star International.
