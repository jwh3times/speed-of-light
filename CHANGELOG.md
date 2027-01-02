# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project
adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html) via the
`v<major>.<minor>.<build>` tags minted by `.github/workflows/release.yml`. Branches never edit this
file: each writes its entries to `changelog.d/`, and the workflow stamps them into the section for
the version its merge mints ([ADR 0001](docs/adr/0001-stamp-changelog-on-tag.md)).

_`v0.0.0` marks the initial commit, which predates this scheme and has no section; its code is
released in 0.1.0._

## [Unreleased]

No unreleased changes.

## [0.27.3] - 2027-01-02

### Fixed

- If the driver loses a GPU during tuning or reset, the current plan stops for that
  card. Confirmed results stand. A write interrupted during verification is reported
  as uncertain and is never repeated to check its effect.
- After GPU loss interrupts fan control, the service stops running the old curve and
  attempts to return the fans to firmware on the next successful reading or at shutdown.

## [0.27.2] - 2027-01-02

### Added

- ADR 0014 explains the planned response to GPU loss. Monitoring will resume
  automatically after recovery, while tuning will require explicit clearance.

## [0.27.1] - 2027-01-02

### Changed

- Take the latest shared skills and scripts from `jwh3times/skills` (#288)

## [0.27.0] - 2027-01-01

### Added

- The Dashboard shows the running service’s write policy, even without a GPU.
  You can see where the settings came from, which console overrides apply,
  whether unverified writes need consent and what limits apply to power and
  clock offsets.
- If the service rejects its configuration, every tab and the tray show a
  warning. The GUI explains how to recover and keeps the warning visible
  until the service reports a healthy policy. Clearing the crash guard
  alone leaves the warning in place.

## [0.26.1] - 2027-01-01

### Fixed

- Automatic profile switching pauses when the service rejects its configuration,
  the write policy is invalid or the crash guard trips. The GUI keeps your rules
  and skips automatic resets and restorations, even when you quit.
- After a disconnect or policy change, the GUI checks which applications are
  still running and discards stale restorations. If a write loses its reply,
  switching waits for the matched applications to close before trying again.

## [0.26.0] - 2027-01-01

### Added

- **Return fans to firmware** restores automatic fan control on the selected GPU
  without changing power or clocks. **Return to stock** still resets all three.
  Both actions remain available when the service rejects its configuration.

### Changed

- When tuning is blocked, you can still edit and save profiles. Sliders show
  driver limits when policy limits are unavailable. The window and tray disable
  profile application.

### Fixed

- If a manual write loses its reply, the GUI reports **Write outcome unknown**
  and refreshes status. Check the settings before trying again. Reconnecting
  no longer repeats the request.
- Pending write confirmations expire on disconnect, restart or policy change.
  An old click cannot approve a replacement question or reset a different GPU.

## [0.25.0] - 2027-01-01

### Added

- `sol status` shows where the service got its write policy, which console overrides
  apply, whether unverified writes need consent and which limits are in force, even
  with no GPUs. If the service rejected its config, status still succeeds and explains
  how to recover and repair it.

### Changed

- Upgrade the service and clients together for protocol v6. Status JSON now requires
  `write_policy` alongside `policy_caps`. A rejected config makes the whole caps object
  `null`. Inside the object, `null` means uncapped and a zero offset cap allows no offset.
- If the policy is missing or inconsistent, the CLI and GUI block tuning while keeping
  usable readings available. `sol watch --json` emits only telemetry samples.

## [0.24.53] - 2027-01-01

### Fixed

- If the installed service cannot determine whether its config exists, it now
  blocks tuning. You can still monitor GPUs, reset them or return fans to firmware.
- When the service rejects its config, device notices, skipped startup messages
  and refused writes now explain whether the file was untrusted, unreadable or
  invalid. File paths, contents and detailed errors stay in the service log.

## [0.24.52] - 2027-01-01

### Fixed

- Service-backed `sol` commands, including `sol watch`, now stop before sending
  any further requests if the service refuses the handshake, reports a different
  protocol version or sends an unexpected reply. The error tells you to install
  `sol` and `sol-service` from the same release.

## [0.24.51] - 2027-01-01

### Added

- The glossary and design records explain how clients should distinguish unavailable
  policy caps from uncapped settings and handle a lost reply after a write.

## [0.24.50] - 2027-01-01

### Changed

- The release workflow now publishes the download page with Cloudflare’s `cf` CLI.
  The download address stays the same and preview URLs remain disabled.

## [0.24.49] - 2027-01-01

### Fixed

- The contributor guide now shows how to check formatting without changing files
  and run Clippy and tests with the same locked dependencies as CI.

## [0.24.48] - 2027-01-01

### Changed

- Take the latest shared skills and scripts from `jwh3times/skills` (#275)

## [0.24.47] - 2027-01-01

### Fixed

- The contributor guides now distinguish Node 26 checks from manual measurements
  and link to the prerequisites for the recorder benchmark and PresentMon tools.

## [0.24.46] - 2026-12-31

### Added

- The capture validation report now includes seven offline frame timing comparisons
  and a replay of reader interruptions. The trials found silent data loss and
  disagreements in frame rate lows. Live capture remains disabled.

## [0.24.45] - 2026-12-31

### Added

- A reproducible simulation checks that fan safeguards, tuning and Dashboard readings
  continue when four frame streams run at 1,000 FPS or a collector stalls. The testing
  guide shows how to compare fan deadlines with monitoring on and off.

## [0.24.44] - 2026-12-31

### Added

- The development Frames example now graphs the last minute of frame times and keeps
  each simulated session’s mean and worst frame times per second for an hour. Keyboard
  controls let you revisit a hitch after a restart and distinguish it from a pause,
  capture interruption or reader loss.

## [0.24.43] - 2026-12-31

### Added

- The development Frames example can follow a simulated foreground game or lock onto one
  running instance. It remembers which executables to include or exclude, marks gaps when
  focus moves away and releases the lock when the game restarts.

## [0.24.42] - 2026-12-31

### Changed

- build(deps): bump `tokio` from `1.55.0` to `1.55.1` in the cargo-minor-and-patch group (#268)

## [0.24.41] - 2026-12-31

### Added

- Developers can run `cargo run -p sol-gui --example frames` on Windows to inspect
  simulated frame rates and lows, pause a scripted game and try capture recovery
  from the Frames tab. The Dashboard and tray share the monitoring setting.
  The example works without a GPU and stays out of release packages.

## [0.24.40] - 2026-12-31

### Changed

- Take the latest shared skills and scripts from `jwh3times/skills` (#263)

## [0.24.39] - 2026-12-31

### Added

- Developers can compare displayed and application FPS in the `frame_sim` example
  and inspect 1% and 0.1% lows over the last minute. Each unavailable reading
  explains why it is missing while the other measurements stay visible.

## [0.24.38] - 2026-12-31

### Added

- Developers can use the `frame_sim` example to see how clients handle an interrupted
  frame source. The walkthrough shows automatic retries, a manual retry and fresh
  readings after recovery. Slow readers see the gap before any new intervals.

## [0.24.37] - 2026-12-30

### Added

- Developers can use the `frame_sim` example to follow up to four simulated targets.
  Clients can pause and resume independently while sharing a source. A slow reader
  sees how many intervals it missed separately from any interruption in the source.

## [0.24.36] - 2026-12-30

### Changed

- Take the latest shared skills and scripts from `jwh3times/skills` (#253)

## [0.24.35] - 2026-12-30

### Added

- Developers can run `cargo run --locked -p sol-service --example frame_sim` to inspect
  simulated displayed FPS and mean frame time without a GPU. The walkthrough shows how
  a stall, a switch between swap chains and lost observations affect the readings.

## [0.24.34] - 2026-12-29

### Changed

- Take the latest shared skills and scripts from `jwh3times/skills` (#252)

## [0.24.33] - 2026-12-29

### Changed

- Take the latest shared skills and scripts from `jwh3times/skills` (#251)

## [0.24.32] - 2026-12-29

### Changed

- Take the latest shared skills and scripts from `jwh3times/skills` (#248)

## [0.24.31] - 2026-12-29

### Added

- A repeatable PresentMon benchmark and offline frame checks show why live frame monitoring
  remains on hold. The prototype exceeded its CPU and memory budgets, filled its queue at
  1,000 FPS and missed the latency target with a slow viewer. See `docs/research/capture-validation.md`.

## [0.24.30] - 2026-12-29

### Changed

- Take the latest shared skills and scripts from `jwh3times/skills` (#247)

## [0.24.29] - 2026-12-28

### Changed

- Take the latest shared skills and scripts from `jwh3times/skills` (#246)

## [0.24.28] - 2026-12-28

### Changed

- Take the latest shared skills and scripts from `jwh3times/skills` (#241)

## [0.24.27] - 2026-12-28

### Changed

- Clarified when agents must ask before changing GPU settings or the Windows service. Codex allows an `ask` hook decision through without prompting.

## [0.24.26] - 2026-12-28

### Changed

- build(deps): bump `thiserror` from `2.0.21` to `2.0.27` in the cargo-minor-and-patch group (#242)

## [0.24.25] - 2026-12-28

### Added

- The glossary and ADR 0011 define how Speed of Light would measure displayed FPS, frame time
  and lows. The PresentMon research explains what the Windows trial could verify and why
  application FPS remained unavailable (#24).

## [0.24.24] - 2026-12-27

### Changed

- Take the latest shared skills and scripts from `jwh3times/skills` (#240)

## [0.24.23] - 2026-12-27

### Changed

- Take the latest shared skills and scripts from `jwh3times/skills` (#223)

## [0.24.22] - 2026-12-27

### Changed

- The map that tells coding agents which document to update (`docs/agents/docs.md`) now says
  `SECURITY.md` also holds the threat model and the known gaps, and which code changes call for
  checking it (#221)

## [0.24.21] - 2026-12-26

### Changed

- Take the latest shared skills and scripts from `jwh3times/skills` (#219)

## [0.24.20] - 2026-12-26

### Changed

- `SECURITY.md` describes the server identity check that `sol` and the GUI have made since 0.12.0,
  which it still listed as a known gap, and says that `sol-service set-startup-profile` locks down
  the service's state folder as `install` does.
- The PRD's statuses match what has shipped: the power limit and clock offsets (verified on Ampere),
  the startup profile, app rules, the GUI's accessibility and the server identity check are done.
  Hotkeys are now a requirement of their own, PRO-6.
- The PRD and the README say what logging exists: `sol record` writes JSON at a set interval. CSV,
  and logging from the service or the GUI, are still planned.

## [0.24.19] - 2026-12-25

### Changed

- build(deps): bump `tokio` from `1.54.2` to `1.55.0` in the cargo-minor-and-patch group across 1 directory (#216)

## [0.24.18] - 2026-12-24

### Changed

- The testing guide gives the rule for changing the recording format now that the record/replay
  work is complete: a change that breaks an existing recording gets a new schema version and a
  migration tool. Until now, schema 1 could change without one (#203)
- The safety guide's known gaps no longer claim that every gap is tracked. A gap with work planned
  names its issue or says it's on the roadmap, and the rest are accepted limits (#203)

## [0.24.17] - 2026-12-23

### Added

- The hardware-report issue form has an optional field for the recording that
  `sol selftest --write --record` makes, which takes the file as an attachment. It asks you to
  inspect the recording and look through the file for anything private before you share it (#185)

## [0.24.16] - 2026-12-23

### Changed

- Take the latest shared skills and scripts from `jwh3times/skills` (#213)

## [0.24.15] - 2026-12-23

### Changed

- Take the latest shared skills and scripts from `jwh3times/skills` (#212)

## [0.24.14] - 2026-12-22

### Changed

- The guide for reviewing dependency updates (`docs/agents/dependabot.md`) now says which updates
  the committed recording fixtures catch: any change to `sha2`'s output, and a change to
  `serde_json`'s for a value they hold. It lists what they miss, and names `sol recording extract`
  and the GUI's `windows.rs` among the code to check (#192)

## [0.24.13] - 2026-12-22

### Changed

- The map that tells coding agents which document to update (`docs/agents/docs.md`) now covers test
  files, guarding tests, `sol selftest`'s options and exit codes, the stop keys, recording fixtures,
  a dependency's new or moved uses, and the hardware-report form. A change to one of these used to
  match no entry, so its document could go stale unnoticed (#170)

## [0.24.12] - 2026-12-22

### Changed

- `ROADMAP.md`'s Done list now has the tray GUI's new look, released in 0.24.11 (#166)

## [0.24.11] - 2026-12-22

### Changed

- The tray GUI has the project's own look, in light and dark: its colours, the split S in the
  header, and icons on the tabs and the main actions. The one orange button is **Apply**, in the
  Tuning screen, and **Return to stock** has a style of its own. What the GUI does hasn't changed
  (#166)
- After an apply, each result has an icon and a colour beside its label: green for Applied, red for
  Failed, and amber for Not enforced, Rejected and Blocked. A reading the driver doesn't give
  (`n/a`) is greyed (#166)
- Buttons, boxes and pickers in the GUI are at least 36 px tall, and so are the labels of its
  checkboxes and radio buttons (#166)

### Fixed

- The GUI's **App rules** row no longer runs off the side of a narrow window (#166)
- In Windows high contrast, only the selected tab is underlined, and disabled boxes and pickers are
  greyed like disabled buttons (#166)

## [0.24.10] - 2026-12-22

### Changed

- `ROADMAP.md`'s Done list now covers 0.14.0 to 0.24.x: recording and replaying GPU readings, the
  decision to keep the name, the brand kit and app icon, and the download page. The record/replay
  device is no longer listed under Next, because it is finished (#159)

## [0.24.9] - 2026-12-22

### Changed

- build(deps): bump `sha2` from `0.10.9` to `0.11.3` (#190)

## [0.24.8] - 2026-12-22

### Changed

- ci(deps): bump `actions/create-github-app-token` from `3.4.0` to `3.5.0` in the actions-minor-and-patch group across 1 directory (#199)

## [0.24.7] - 2026-12-22

### Changed

- The download page now uses the Cloudflare Web Analytics registration for its workers.dev
  hostname. The download link still works with JavaScript disabled.

## [0.24.6] - 2026-12-22

### Added

- The release workflow can now publish a download page with the newest release's version,
  direct Windows x64 ZIP link and SHA-256 checksum. If publishing fails, the ZIP remains
  available on GitHub and the site job can be retried separately.

## [0.24.5] - 2026-12-21

### Changed

- Take the latest shared skills and scripts from `jwh3times/skills` (#193)

## [0.24.4] - 2026-12-21

### Added

- Open `site/index.html` from disk to find the latest Windows release, check the ZIP's
  SHA-256 and follow the installation steps. The page works without JavaScript and follows
  your system's light or dark setting.

## [0.24.3] - 2026-12-21

### Changed

- build(deps): bump `tracing-appender` from `0.2.5` to `0.2.6` in the cargo-minor-and-patch group (#189)

## [0.24.2] - 2026-12-21

### Fixed

- Recording tests now capture a fixed number of simulated samples so slow runners still exercise
  segment rotation and rolling retention.

## [0.24.1] - 2026-12-21

### Fixed

- During long captures without a storage budget, `sol record` no longer keeps a size entry for
  every completed segment. It prints the validation command one path at a time. If capture fails,
  the error names the first and last retained files instead of listing every segment.

## [0.24.0] - 2026-12-21

### Added

- `sol recording extract readings.json --from 10 --to 15 --out clip.json` saves just the
  polls that started from 10 seconds up to, but excluding, 15 seconds. Give one timed segment
  or several consecutive segments in any order. The clip keeps the original timing, GPU
  pseudonyms and discovery details so you can replay it without the rest of the recording.
  - `inspect` and `validate` identify the selection. A clip from a recovered segment still
    says it was recovered.
  - The clip must contain at least one poll and fit in 32 MiB. Existing files are never replaced.

### Fixed

- Replaying a later segment no longer requires a fresh capabilities read when inherited
  discovery and the first poll share a timestamp.

## [0.23.0] - 2026-12-21

### Added

- `sol selftest --write --record <file>` saves every call the selftest makes to the GPU: each
  change and its exact value, each read-back, what the driver returned and how long each call
  took. It shows whether the driver refused a change or accepted one it didn't apply. The file is
  redacted like `sol record`'s: the GPU gets a pseudonym and driver messages are dropped.
  - Recording needs `--write` and changes nothing itself: the selftest makes the same calls, and
    prints the same report, with or without it. What became of the recording goes to stderr.
  - The file must be new. The selftest checks it before its first change and stops there if it
    exists, and never replaces a file. If the name is taken while the selftest runs, the recording
    is kept under the temporary name stderr gives.
  - The recording is saved however the selftest ends: finished, cancelled, or stopped at once
    because the driver refused to be read, with that refused read in it.
  - If the recording can't be saved, every setting is still put back and the reason goes to
    stderr. The selftest exits with code 3 when no test or restore failed, and 2 when one did.
- `sol recording validate` and `sol recording inspect` read a selftest recording: its GPU, every
  change and what the driver said to it, failed reads, and how the selftest ended.

## [0.22.1] - 2026-12-20

### Changed

- Take the latest shared skills and scripts from `jwh3times/skills` (#182)

## [0.22.0] - 2026-12-20

### Changed

- Ctrl+C or Ctrl+Break no longer ends `sol selftest --write` partway through a step, which could
  leave a test setting applied. The step under way finishes and puts its setting back, then the
  selftest stops without starting another change. Pressing again only warns that closing the
  window or ending `sol` now could leave a test setting applied.
- A cancelled selftest reports the steps that ran and how many didn't, prints no compatibility
  matrix entries (its evidence is incomplete), and exits with code 130, or 2 if anything failed or
  the settings aren't known to be back. `--json` adds `cancelled` and `not_run`.
- When the settings can't be read after the selftest, it still prints its results, says the
  settings are unknown and to check with `sol probe`, and exits with code 2. Before, it stopped
  with an error and no results. In `--json`, `restored_to_original` is then `null`.

## [0.21.0] - 2026-12-20

### Added

- `sol recording recover <partial> --out <new file>` recovers what a capture wrote before it
  stopped unexpectedly. It copies the complete samples that pass every check into a new segment,
  marked `recovered`, with the same recording and segment number, so it checks and replays with
  the segments finished before it. It stops at the first sample that was cut short, damaged or
  fails the checks, and says what it left out. It never replaces a file and leaves the partial
  file as it was.
- A recovered segment is marked as such: `sol recording validate` and `inspect` say the
  recording's end was lost, and nothing may follow it in a set of segments. Recordings from
  earlier versions still validate.

### Changed

- `sol record` writes the segment in progress as `<its name>.partial`, renamed once it's finished,
  and syncs it to disk after every sample, before reading the next. If `sol` is killed, the system
  crashes, storage fails or a second Ctrl+C stops it at once, the samples written so far are kept
  in that file, and `sol record` names the command that recovers them. Before, they were lost.
- `sol record` refuses to start while a `.partial` file of the recording is left from an earlier
  capture, and says how to recover it.
- A finished segment that can't be published, because its name was taken during the capture, is
  kept whole as its `.partial` file rather than deleted, and the error says so.

## [0.20.0] - 2026-12-20

### Added

- `sol record --continuous` records until you stop it, for a problem that turns up overnight. It
  can't be given with `--duration`.
- Ctrl+C or Ctrl+Break stops `sol record` early, in either mode: the segment being written is
  saved and marked `interrupted`, `sol record` prints what it saved, and it exits normally. A
  second Ctrl+C stops it at once, for a capture stuck waiting on the driver, and loses the segment
  being written.
- `sol record --max-storage-mib` keeps a recording within a storage budget. Before each segment it
  deletes the recording's own oldest segments, never any other file, until what's left and one
  full segment fit. The budget must hold two full segments (64 MiB), and a smaller one is refused
  before anything is recorded. Without it, every segment is kept.
- Each segment of a recording kept to a budget notes the budget and how many segments had been
  deleted when it began. `sol recording validate` and `inspect` then report a missing start as
  discarded by rolling retention, rather than as segments that aren't here, and still refuse a
  gap in the middle. `inspect` shows the budget and how many segments it discarded.

### Changed

- `sol recording validate` and `inspect` read a run of segments one segment at a time, so checking
  a night's recording needs no more memory than checking one segment.
- `sol record` refuses to start if any file is already named as one of the recording's segments,
  such as one left from an earlier run, not only the first two.
- When `sol record` has to stop, its message says whether storage failed (writing a named
  segment, or deleting one to stay within the budget) or capture itself did, and names the
  completed segments it kept.
- `sol-core`'s capture schedule answers `Due::Sample`, `Due::Complete` or `Due::Interrupted`
  instead of a `bool`.

## [0.19.0] - 2026-12-20

### Added

- When `sol record` finds a GPU lost, it keeps reading every GPU at every poll and runs discovery
  again on that GPU's backend, 2, 4, 8 and 16 seconds and then every 30 seconds after each try,
  until none of the backend's GPUs is lost. Each new loss starts again from 2 seconds. A GPU that
  comes back keeps its pseudonym and is read through its new handle, with its details and
  capabilities read again. Healthy GPUs are never taken twice. A GPU discovery lists that wasn't
  there when capture began is recorded but not sampled. The driver's own identifiers stay in
  memory and never reach the file.
- `sol recording inspect` says, for each backend, how many times discovery ran again after a GPU
  was lost and how many of those runs failed.
- `sol recording validate` checks each run of discovery: that its backend discovered, that it
  lists each GPU once and only its own, that it reads again only what it lists, and that what it
  reads again passes the same privacy and timing checks as the first discovery. Replay scripts
  answer each run, so a test can replay a GPU being lost and coming back, in another order across
  backends or from a later segment on its own.
- `sol-core`'s `TimedCapture::with_clock` captures on the caller's clock, so tests can capture in
  virtual time.

### Changed

- Each sample in a recording now holds its readings and any discovery run again at that poll.
  Recordings made with v0.18 hold bare lists of readings: `sol recording` refuses them and says to
  record them again.

## [0.18.1] - 2026-12-19

### Added

- Regression tests replay committed recordings of known failures through the tuner and the
  service: a power limit the driver accepted but didn't keep is reported Not enforced, a fan
  write is Applied once the driver reports its target while the fans still spin up, and a fan
  curve hands the fans back to firmware on the third reading with no temperature. A driver that is
  slow to come up is retried after the service's backoff and its GPU adopted, all in virtual time.
  Each fixture is listed with its source, schema, hardware, synthetic responses and what it
  protects. These fixtures come from simulated GPUs, so they are never compatibility evidence.
- `sol-core`'s `recording::replay::Script::leave_out` drops a device read that the code under test
  never makes, such as the tuning state `sol record` reads each sample, so a test can replay a
  recording through code that reads less. A write or discovery can't be left out.
- `cargo run -p sol-core --example record-fixture` records a regression fixture from a simulated
  GPU while one of its faults plays out, through the same capture `sol record` uses.

### Changed

- `sol-service`'s `backends::Opened::add` is public, so a test's device source reads a backend's
  discovery the way the service does.

## [0.18.0] - 2026-12-19

### Added

- `sol recording inspect` and `sol recording validate` take several files and check them as one
  recording. They refuse a missing segment, a duplicate, a segment from another recording, or one
  whose link to the segment before it doesn't match. One segment on its own, or a run that misses
  the start or the end, is reported as part of a recording, never as the whole run.
- `sol-core`'s `recording::Sequence` checks a recording's segments together, and
  `Recording::scripts` and `Sequence::scripts` turn a recorded segment, or a run of them, into
  replay scripts for tests. A later segment replays on its own: its copy of discovery and each
  GPU's capabilities answer only as optional context, so code that adopts its GPUs can run on it.

### Changed

- `sol record` no longer stops at 32 MiB. A long recording rotates into numbered segments beside
  the file you named (`capture.json`, `capture.2.json`, ...). Each one is published once it's
  full, and each carries the recording's identifier, its number, the checksum of the segment
  before it and a copy of discovery marked as inherited, so it can be inspected, validated and
  replayed on its own. Every sample is kept across a rotation, and timings run on one clock.
- `sol record` refuses to start when the name the second segment would take already exists, as
  well as the first.
- Recordings made with v0.17 aren't split into segments: `sol recording` refuses them and says to
  record them again.

## [0.17.1] - 2026-12-18

### Changed

- docs(merging): a 401 at the release App token step is a stale key (#172)

## [0.17.0] - 2026-12-18

### Added

- `sol recording inspect <file>` summarises a recording before it is shared:
  - the hardware each backend found, and whether the GPUs were simulated
  - how long it ran and how often it polled, and its slowest call
  - why it stopped, and how many of each GPU's reads failed, by reason
- `sol recording validate <file>` checks a recording as a maintainer would, and lists each problem
  on its own line. It checks:
  - the 32 MiB limit, before parsing
  - the schema
  - unknown fields
  - samples that miss, repeat or invent a GPU
  - calls out of order, or timed against an absolute clock
  - identifying text redaction wouldn't have written
  - simulated GPUs mixed with hardware

  Both commands refuse a file that fails, and no message repeats the file's text: each gives a
  line and column, a sample or a GPU instead. Unusual readings, such as -40 °C, are kept.
- `sol-core`'s `recording::Recording` reads a timed recording as untrusted input and checks it
  before anything uses it, for tests and other tools as well as the CLI.

### Changed

- `sol record` ends each recording with a SHA-256 checksum of its content. Re-indenting the file
  or changing its line endings keeps it valid, but changing any value doesn't. Anyone can
  recompute a checksum, so a match shows the file is intact, not who made it. Recordings made
  with v0.15 or v0.16 have no checksum: `sol recording` refuses them and says to record them
  again.

## [0.16.0] - 2026-12-18

### Added

- Tests can replay a GPU's recorded operations, writes included, through `sol-core`'s
  `recording::replay` without a vendor driver or a model of the GPU, so a driver that accepted a
  write and ignored it still reads back its old value. Each GPU must make its calls in the recorded
  order with the exact values written, while different GPUs may be polled in any order. An
  unexpected call fails the test with the GPU, the operation's index and both calls, and so does a
  recorded call nothing made, such as a skipped restore. A test can focus on one interval of a
  recording, and can add a clearly marked synthetic response for a call the recording never saw;
  no response is ever made up. Replay keeps virtual time from the recorded start and duration of
  each call, so a slow driver call stands apart from the gap between polls without the test
  sleeping.

## [0.15.3] - 2026-12-18

### Changed

- build(deps): bump the `cargo-minor-and-patch` group with 2 updates (#161)

## [0.15.2] - 2026-12-18

### Added

- The Speed of Light brand kit is in the repository, as delivered at v0.15.0, under
  `assets/brand/kit/`: the identity, Windows and web icons, campaign art and its sources, the fonts
  with their OFL licences, the system tokens and theme, and the brand guide and one-sheet PDFs. It
  is a snapshot that is never edited; `assets/brand/README.md` says how it is used.

### Changed

- The GUI's window, taskbar and tray icon is now the brand's "split S" in place of the tuning
  gauge. At 16 to 24 px it uses the kit's micro tile, whose S has its tips joined so it stays
  legible, and the full tile above that. The `.ico` holds ten frames, from 16 to 256 px.
- `assets/brand/make-icons.mjs` renders the icon from those two masters, `sol-icon-micro.svg` and
  `sol-icon.svg`. Which master draws each size, and how the `.ico` is packed and checked, are now
  in `assets/brand/icons.mjs`, which CI tests.
- The README opens with the kit's masthead.

## [0.15.1] - 2026-12-18

### Changed

- The project keeps the name Speed of Light, with `sol` as its command and crate prefix, so
  existing installs (the `SpeedOfLight` service, its folders and its pipe) need no migration. The
  reasons are in `docs/adr/0010-keep-the-name-speed-of-light.md`.

## [0.15.0] - 2026-12-16

### Added

- Use `sol record --out readings.json` to track an intermittent GPU problem without changing
  GPU settings or running the service. It records a minute of readings by default. Set
  `--duration` and `--interval-ms` to change the sampling schedule, or try `--simulate 2`
  without hardware. The command never overwrites an existing file. If the recording reaches
  32 MiB, it saves the complete samples that fit and reports an error.

## [0.14.0] - 2026-12-16

### Added

- Tests can now save a redacted snapshot of one GPU in JSON and replay its capabilities
  and telemetry through `sol-core` without a vendor driver. Missing readings stay missing,
  and driver errors keep their category without the original message.

## [0.13.8] - 2026-12-15

### Changed

- The WebView2 testing guide now shows how to keep simulated service state and GUI profiles
  in temporary folders, capture browser errors and check that the debugging port closes.

## [0.13.7] - 2026-12-15

### Changed

- `docs/architecture.md` says a redraw that removes or hides the GUI's focused control moves the
  focus to the nearest control still shown (`focusTrail` and `restoreFocus`), and the doc map in
  `docs/agents/docs.md` routes changes to `crates/sol-gui/ui/` to it. `docs/testing.md` tells a
  remote-debugger driver to wait about 3 s for a panel to settle before pressing keys. The App
  rules acceptance run on the wiki gives the real Tab order and where the focus goes after
  *Remove* (#139)

## [0.13.6] - 2026-12-15

### Changed

- Take the latest shared skills and scripts from `jwh3times/skills` (#141)

## [0.13.5] - 2026-12-15

### Changed

- build(deps): bump `tokio` from `1.54.1` to `1.54.2` in the cargo-minor-and-patch group (#140)

## [0.13.4] - 2026-12-15

### Changed

- Take the latest shared skills and scripts from `jwh3times/skills` (#137)

## [0.13.3] - 2026-12-14

### Changed

- The GUI accessibility pass in `docs/testing.md` now says where the focus goes after an app rule's
  *Remove*: to the next rule's Profile picker, the one before when the last rule went, or the
  Application box when none is left. The focus-loss bug filed for it (#135) did not reproduce.

## [0.13.2] - 2026-12-14

### Changed

- The GUI accessibility pass in `docs/testing.md` now checks the tray menu's *Automatic switching*
  and the Profiles screen's App rules controls from the keyboard: their Tab order, Enter in the
  Application box, and the focus after a rule's profile changes.
- The glossary's *GUI* entry says closing its window changes nothing the service is doing, and its
  *App rule* entry says quitting the GUI puts back what a rule replaced, as the application's exit
  would. It said closing the GUI changes nothing.
- ADR 0004 points to ADR 0007's one exception to "only through the documented protocol": the GUI
  reads the installed startup profile's copy. `docs/agents/dependabot.md` lists every `windows-sys`
  use in `sol-gui`, `AGENTS.md`'s layout names where the GUI finds the installed and bundled
  service, and the agents' doc map in `docs/agents/docs.md` routes the GUI's `core.rs` and
  `apps.rs`, the app-rules tests, new modules and test files, and new dependency features to the
  docs they affect (#131)

## [0.13.1] - 2026-12-14

### Changed

- build(deps): bump `serde` from `1.0.229` to `1.0.230` in the cargo-minor-and-patch group across 1 directory (#129)

## [0.13.0] - 2026-12-14

### Added

- App rules in the GUI: pair an application with a profile, and while the tray GUI runs, the
  profile is applied when the application starts and the GPUs return to what they had when it
  exits. Rules match the executable's file name in any folder or case. You add them in a new *App
  rules* section on the Profiles tab, by picking from the applications running now, typing a name
  or browsing for the `.exe`. They are kept in `%APPDATA%\SpeedOfLight\app-rules.toml` (ADR 0007,
  `docs/adr/0007-the-gui-switches-profiles-for-applications.md`) (#19)
- Each switch is the same apply a click sends, so the service's policy caps, compatibility matrix
  and crash guard check it as usual. A switch never allows an unverified write. When several
  matched applications run, the most recent launch wins, and an exit falls back to the one still
  running. When the earlier profile can't be found, or the GPUs had different profiles, they
  return to stock and the GUI says why.
- Applying a profile or returning to stock by hand, from the GUI, the tray or `sol`, ends a
  switch, and the application's exit then changes nothing. Switching pauses while the crash guard
  is tripped. A rules file that doesn't read turns switching off and is never saved over.
- The tray tooltip and the status line show what has switched, and an *Automatic switching*
  toggle in the tray menu and on the Profiles tab turns it off and on, remembered between runs.
  Quitting the tray switches back first; a GUI that is killed leaves the application's profile
  applied.

### Changed

- Renaming a profile carries its app rules along, and deleting one names the rules that apply it
  and removes them with it.

## [0.12.1] - 2026-12-13

### Changed

- Take the latest shared skills and scripts from `jwh3times/skills` (#122)

## [0.12.0] - 2026-12-13

### Added

- `sol` and the GUI now check who serves the service's pipe before sending anything, even the
  handshake. On `\\.\pipe\speed-of-light` they trust only a pipe owned by SYSTEM or
  Administrators, which no standard user can create. A process that takes the name while the
  service is stopped, another user's process, or a low-privilege service account is refused as an
  impostor, and nothing is sent to it. `sol` exits with an error naming the impostor's process ID
  and account. The GUI shows *Something else is answering as the Speed of Light service*, with
  that process to end in Task Manager, offers no install, and connects by itself once the real
  service answers (ADR 0006, `docs/adr/0006-clients-trust-only-an-admin-owned-pipe.md`) (#18)
- Clients open the pipe for identification only, so whatever serves it can't act as the client,
  even an elevated `sol`. A service running elevated or as SYSTEM makes Administrators the owner
  of its pipe explicitly, so a local default-owner policy can't make it look like an impostor.

### Changed

- A console `sol-service run` started without elevation needs its own pipe: use
  `--pipe \\.\pipe\<name>` for the service and the same `--pipe` for `sol` and `sol-gui`. On the
  default pipe, clients refuse a server no administrator owns. A custom pipe also trusts a server
  running as your own account. The README's quick start now uses `--pipe \\.\pipe\sol-dev`.
- If a client can't read who owns the pipe, it refuses the pipe as unverified and says so, rather
  than reporting the service as unreachable.

## [0.11.6] - 2026-12-13

### Security

- The release App's private key, `RELEASE_APP_PRIVATE_KEY`, moves from a repository secret, which
  a workflow on any branch could read, to an environment secret of `release`, whose
  deployment-branch policy admits only `main`. The release workflow's `tag` job declares
  `environment: release` to read it; the workflow's header and `docs/agents/releases.md` say where
  the key lives and why

## [0.11.5] - 2026-12-13

### Changed

- `docs/safety.md`'s row for "the installed service applies no startup profile a non-administrator
  could have changed" now names `host::stored_startup_profile`, the one loader that requires an
  administrator-owned file, which the installed service's start and each `status` read of its next
  start go through, and its guard,
  `service::the_installed_service_reads_its_stored_startup_profile_only_when_administrators_own_it`.
  It also says that test covers the loader, not the places that call it (#115)

## [0.11.4] - 2026-12-13

### Fixed

- A profile saved from the GUI now reads like one written by hand. A fan curve's points sit on one
  line, `points = [[33.0, 35.0], [85.0, 100.0]]`, instead of four lines each, and a profile that
  sets no clock offset, or that applies to any card, no longer gets an empty `[clocks]` or
  `[target]` table. The profile still reads back exactly the same. The GUI now writes profiles in
  this new layout, so the first time it saves over a profile saved by an earlier version, it asks
  first, as it does for a file edited by hand (#108)

## [0.11.3] - 2026-12-12

### Changed

- `README.md`'s "Help verify your GPU" and `docs/testing.md` now say `sol selftest --write` sets the
  fans to 60 %, or to 75 % when they already run near 60 %, as the self-test does. Both said 60 %.
- The agents' doc map in `docs/agents/docs.md` now routes GUI screen and feature changes to the
  README, and changes to the GUI's vendored libraries to `docs/agents/dependabot.md`, which now says
  those libraries are outside Dependabot and are re-vendored by hand.

## [0.11.2] - 2026-12-12

### Changed

- The GUI accessibility pass in `docs/testing.md` now expects the tray icon's Enter to open the
  window, as a left click does, and Shift+F10 to open its menu. It said either key opens the menu,
  and the tray keyboard bug filed from that (#107) did not reproduce.

## [0.11.1] - 2026-12-12

### Changed

- Take the latest shared skills and scripts from `jwh3times/skills` (#114)

## [0.11.0] - 2026-12-12

### Added

- `sol status` says what the installed service will apply at its next start once its startup
  profile was set or cleared since this start: `at the next start: <name> (set since this start)`,
  `at the next start: none (cleared since this start)`, or why the stored copy won't be used.
  `sol --json status` always carries it as `next_startup_profile`, `null` in a console session
  (#106)

### Changed

- Protocol version 5: `status` carries `next_startup_profile`, what the installed service applies
  at its next start, read from its stored copy for each `status`. Clients built for protocol 4 get
  only the version mismatch from this service, and need updating with it (#106)

### Fixed

- After **Use at startup** or **Clear startup profile**, the GUI shows the change at once instead
  of after the next service restart: the **Startup profile** badge moves to the new profile (or
  goes), **Clear startup profile** is offered only while one is stored, and the dashboard adds an
  **At the next start** row saying what the service applies when it next starts (#106)

## [0.10.15] - 2026-12-12

### Changed

- `docs/PRD.md` records the GUI's requirements as done: MON-6 and GUI-1 to GUI-4. GUI-5 is in
  part, because the tray menu can't yet be opened from the keyboard (#107).

## [0.10.14] - 2026-12-11

### Changed

- `ROADMAP.md` lists the GUI as done: its spec (#23) is complete, and the maintainer's smoke check
  (#72) passed on 0.10.13, with its two failures filed as bugs (#106, #107).

## [0.10.13] - 2026-12-11

### Changed

- The merging guide records that a shared-skills PR's branch can be rewritten by the sync workflow
  while it is being merged, with newer skills than the version approved, so a moved head there
  needs approval again (#103)

## [0.10.12] - 2026-12-11

### Changed

- Take the latest shared skills and scripts from `jwh3times/skills` (#103)

## [0.10.11] - 2026-12-11

### Changed

- The roadmap's Done list now covers every release since 0.3.0: protocol 3, the GUI's dashboard,
  tuning, fan-curve editor, profile manager, history graphs and accessibility audit,
  `sol-service set-startup-profile`, and the first verified write entries on Ampere. Its Next list
  no longer carries what has shipped. The glossary's *Service config* entry no longer says the
  startup profile can only be set at install time (#81)

## [0.10.10] - 2026-12-11

### Changed

- Take the latest shared skills and scripts from `jwh3times/skills` (#98)

## [0.10.9] - 2026-12-11

### Changed

- Fan control is verified on Ampere cards with NVIDIA driver 621.47, from the maintainer's
  `sol selftest --write` on an RTX 3080 Ti with the fixed fan read-back (#96). On that driver fan
  writes no longer need `--allow-unverified`, so every NVIDIA write is now
  verified there

## [0.10.8] - 2026-12-11

### Changed

- `sol selftest` shows each fan test's targets and the fans' current speeds once the test has
  settled, so a report can tell fans still spinning up from fans that never moved

### Fixed

- A fixed fan duty is now verified against the speed the driver is driving the fans towards
  (NVML's target fan speed), not the fans' current speed. The fans take seconds to spin up, so a
  working fan write was reported `NOT ENFORCED` when read straight away, by `sol selftest` and by
  `sol apply`. A driver that ignores the write is still caught. Where the driver reports no
  target, the current speed is still what's checked (#95)

## [0.10.7] - 2026-12-10

### Changed

- Power limit and clock offset writes are verified on Ampere cards with NVIDIA driver 621.47,
  from the maintainer's `sol selftest --write` on an RTX 3080 Ti (#96). On that driver they no
  longer need `--allow-unverified`. Fan control stays unverified: the self-test read the fans
  while they were still spinning up (#95)

## [0.10.6] - 2026-12-10

### Changed

- Take the latest shared skills and scripts from `jwh3times/skills` (#92)

## [0.10.5] - 2026-12-10

### Changed

- The merging guide records that a code-scanning alert in a vendored library is dismissed after
  checking its inputs, not patched, since the vendored file is kept as published (#89)

## [0.10.4] - 2026-12-10

### Changed

- `docs/testing.md` explains how to read and drive the GUI's window through WebView2's remote
  debugger for live checks, without looking at the screen

## [0.10.3] - 2026-12-10

### Fixed

- The GUI keeps the keyboard focus where you were working. After *Close profile*, *Dismiss* on a
  result, *Create*, *Rename* or a confirmed *Delete*, the focus used to fall back to the top of
  the window. It now goes to the nearest control: the profile picker, the screen below the result,
  the new profile's name in Tuning, the renamed profile's *Rename…*, or the next profile in the
  list. A question that closes puts the focus back on what opened it (#69)
- Screen readers hear every apply result, including a second one that reads the same as the last.
  Messages that arrive together are read together instead of one cutting off the other, and each
  question is read with its text when it opens, not only its title (#69)
- The fan-curve editor's live line reads whole degrees and percent, as the dashboard does, instead
  of numbers such as 65.261505 °C (#69)
- The GUI's tabs take Home and End, to the first and the last tab, as well as the arrow keys (#69)

## [0.10.2] - 2026-12-10

### Changed

- Take the latest shared skills and scripts from `jwh3times/skills` (#90)

## [0.10.1] - 2026-12-10

### Changed

- build(deps): Bump `serde_json` from `1.0.154` to `1.0.157` in the cargo-minor-and-patch group across 1 directory (#87)

## [0.10.0] - 2026-12-10

### Added

- The GUI graphs each GPU's last hour. A new History tab draws temperature, core and memory
  clocks, power draw, utilization and each fan's duty for the GPU you have selected. The GUI
  records the readings once a second from the moment it starts, including while it sits in the
  tray with the window closed, so opening the window shows the hour so far; quitting the GUI
  forgets it. A sensor your driver doesn't report, a failed read and a time the service couldn't
  be reached show as a break in the line, never as zero. Each graph lists its lines in words, with
  the latest value and the hour's range, for screen readers. Lines differ by dash as well as
  colour, and the graphs follow the light, dark and high-contrast themes. With the window closed,
  an hour of history adds about half a MiB, and the GUI still uses no GPU (#68)
- The graphs use uPlot 1.6.32 (MIT), shipped inside the GUI. CI checks every library vendored
  this way against its recorded SHA-256 hash, and its licence against the project's list of
  AGPL-compatible licences (#68)

## [0.9.1] - 2026-12-10

### Changed

- Take the latest shared skills and scripts from `jwh3times/skills` (#85)

## [0.9.0] - 2026-12-09

### Added

- The GUI manages your profiles. A new Profiles tab lists every profile in your profile folder
  (`%APPDATA%\SpeedOfLight\profiles`), including any that are invalid, with the reason. From there
  you can create, rename, duplicate, delete and apply them.
  - A new profile targets the GPU you have selected, and opens in the Tuning tab.
  - Delete asks first.
  - Renaming a file you edited by hand asks before rewriting it in the GUI's format. *Save a
    renamed copy* keeps the original as it is.
  - Apply applies the saved file, not an open draft's unsaved changes.

  The tray menu has an *Apply profile* submenu with the same profiles. It applies without opening
  the window, unless it needs to ask which GPUs to apply to, or the profile isn't fully applied,
  or it can't be applied; then the window opens to show why (#67)
- The GUI can change the service's startup profile and install the service. Each of these
  actions runs one `sol-service` command behind a single administrator (UAC) prompt; the GUI
  itself never runs elevated.
  - *Use at startup* makes a profile the one the service applies every time it starts, from the
    next start. If the service's policy caps would refuse part of the profile, the GUI warns you
    first, in the service's own words.
  - *Clear startup profile* returns the GPUs to stock from the next start.
  - When the service isn't installed, the banner offers *Install the service*. It runs the
    `sol-service.exe` shipped beside the GUI.

  The dashboard's startup line names which of your profiles is the startup profile. The service
  keeps its own copy, so after editing that profile, use *Use at startup* again for the change to
  apply at startup. If an action fails, or you decline the prompt, the window says that nothing
  changed. When the command itself fails, it also gives the command to run as an administrator
  to see why (#67)
- The GUI can start when you log in. The option is on the Profiles tab and is off unless you
  turn it on. It applies only to your Windows account, and it starts the GUI in the tray with no
  window. The new `--background` option does the same by hand (#67)

## [0.8.1] - 2026-12-09

### Changed

- Take the latest shared skills and scripts from `jwh3times/skills` (#83)

## [0.8.0] - 2026-12-09

### Added

- The GUI shapes the fans. On the Tuning screen, a profile now sets who drives the fans: firmware
  control, a fixed duty, a curve, or nothing, which leaves them as they are. A curve is drawn as a
  graph whose points you drag, add by clicking empty space and remove; with the keyboard, Tab to a
  point, move it with the arrow keys (Shift moves 5), and press Insert to add one after it or
  Delete to remove it. The graph shows the driver's minimum duty as a floor, since a lower point
  runs at that duty, the critical temperature as a band where the fans run at 100 % (lowered to the
  GPU's slowdown temperature, as the service does), and a marker at the selected GPU's temperature
  and fan duty now. An Advanced section sets the curve's hysteresis, ramp-down and ramp-up rates,
  critical temperature and sensor-failure threshold, and Save keeps them in the profile. A curve
  the service would refuse, such as one with a single point or a duty past 100 %, is refused as
  you make it, in the service's own words, and the curve stays as it was (#66)

### Changed

- A fan curve whose points are out of order is reported with the point counted from one, the way
  you read the profile's `points`: the third pair is "point 3", where it used to be "point 2". This
  shows in `sol apply`, the service's replies and the GUI (#66)

## [0.7.1] - 2026-12-09

### Changed

- The repository scripts and CI's `agents` and `changelog` jobs run on Node 26, the current LTS,
  instead of Node 22 (`.nvmrc`)

## [0.7.0] - 2026-12-08

### Added

- `sol-service set-startup-profile <file>` changes the installed service's startup profile
  without reinstalling, and `sol-service set-startup-profile --clear` removes it. Both need an
  elevated terminal and an installed service. The file gets the same checks `install` gives it: one
  that is missing, can't be read or isn't a valid profile leaves the current startup profile as it
  is and says why. A good one is copied into the administrator-only `%ProgramData%\SpeedOfLight`
  folder, so editing your file later changes nothing. Nothing is applied now: the service applies
  the new profile, or none, when it next starts (#63)

### Changed

- `sol-service install`'s summary names `set-startup-profile` as the way to change or set the
  startup profile, instead of running `install` again (#63)

## [0.6.1] - 2026-12-08

### Changed

- Take the latest shared skills and scripts from `jwh3times/skills` (#76)

## [0.6.0] - 2026-12-08

### Added

- The GUI tunes. Its new Tuning screen edits a named profile, one of yours or a new one aimed at
  the GPU picked at the top of the window, with sliders for the power limit (as a percentage of
  stock or in watts) and the core and memory clock offsets. The sliders stop at the driver's range
  and your service config's policy caps, and say which one stops them. Save writes the profile to
  `%APPDATA%\SpeedOfLight\profiles\` as the same TOML `sol apply` reads, and asks before it first
  overwrites a file you edited by hand, offering Save as copy. Edits you haven't saved stay when
  you close the window or the service goes away, and closing a profile or quitting asks before
  discarding them (#65)
- After an apply, each item says in plain words whether it took effect: Applied, Not enforced
  (with the value set and the one the driver reads back), Rejected, Blocked or Failed. An item
  blocked because nobody has verified it on your driver offers Apply anyway, for that one apply to
  that one GPU, after a warning that names the risk; it is never remembered, and an item known to
  be broken never offers it. A Blocked item links to the hardware-report guide. A profile that
  applies to more than one GPU asks before it applies (#65)
- Return to stock, one click from both of the GUI's screens for the picked GPU, and in the tray
  menu for every GPU. It never asks first, and the compatibility matrix never blocks it (#65)
- `sol-service run --simulate N --sim-ignore-writes`: simulated GPUs that keep their power limit
  and clock offsets whatever is written, so a test run can see Not enforced (#65)

### Changed

- Protocol version 4: an item an apply blocked carries a `cause`, `unverified` (a request that
  allows unverified writes goes through) or `broken` (always refused), so a client can tell them
  apart without reading the reason. Clients built for protocol 3 get only the version mismatch
  from this service, and need updating with it (#65)

## [0.5.1] - 2026-12-08

### Changed

- Take the latest shared skills and scripts from `jwh3times/skills` (#71)

## [0.5.0] - 2026-12-08

### Added

- The GUI, `sol-gui.exe`: a tray client for Windows, read-only for now. Its tray icon's tooltip
  gives each GPU's temperature and fan mode, and its menu has Open and Quit. Its dashboard shows
  each GPU's readings (`n/a` for a sensor the driver doesn't expose, never a zero), what limits
  its clocks, its fan mode, its active profile and the service's notices. It also shows the
  startup profile and what the service did with it, and each backend's state. A tripped crash
  guard is a banner naming the profile, with a Clear button. When the service isn't installed, is
  stopped, isn't answering, or comes from a different release, the dashboard says which and gives
  the command that fixes it. Closing the window leaves the GUI in the tray, and launching it again
  opens the window of the one already running. It needs the WebView2 runtime, which Windows 11
  includes. The release zip ships it beside `sol.exe` and `sol-service.exe` (#64)

## [0.4.0] - 2026-12-08

### Added

- `sol status` says what the service did with its startup profile at this start: applied (or
  applied in part, when a policy cap or the compatibility matrix refused an item), waiting for a
  GPU, skipped because the crash guard tripped, writes are blocked or no GPU was found, or
  rejected because a non-administrator could change it, it couldn't be read or it isn't valid. It
  also shows the policy caps in force. `sol --json status` carries both as `startup_profile` and
  `policy_caps`, so clients learn them from the service instead of reading its files (#62)

### Changed

- The IPC protocol is now version 3: `status` carries the startup profile and the policy caps.
  Clients that speak version 2 are refused at the handshake (#62)
- `sol status` no longer says the startup profile was skipped whenever the crash guard has
  tripped; its startup-profile line says what really happened (#62)

## [0.3.11] - 2026-12-07

### Changed

- The GUI will be a Tauri app (ADR 0004). A footprint spike, judged on gates set before measuring,
  found Tauri at about 6 MiB and zero GPU use with its window closed, against about 150 MiB for
  WinUI 3. The ADR also sets the constraints the GUI's spec inherits. The roadmap and the PRD mark
  the decision made, and the glossary defines the GUI.

## [0.3.10] - 2026-12-07

### Changed

- Take the latest shared skills and scripts from `jwh3times/skills` (#58)

## [0.3.9] - 2026-12-07

### Changed

- ci(deps): Bump `actions/setup-node` from `7.1.0` to `7.2.0` in the actions-minor-and-patch group (#59)

## [0.3.8] - 2026-12-04

### Changed

- build(deps): Bump `windows-sys` from `0.61.2` to `0.101.0` (#57)

## [0.3.7] - 2026-11-30

### Changed

- build(deps): Bump the `cargo-minor-and-patch` group with 2 updates (#56)

## [0.3.6] - 2026-11-30

### Changed

- Take the latest shared skills and scripts from `jwh3times/skills` (#55)

## [0.3.5] - 2026-11-28

### Added

- An app icon in `assets/brand/`: a tuning gauge whose needle stops short of the end of the dial.
  `sol-icon.svg` is the master, and `make-icons.mjs` regenerates the `.ico` (16 to 256 px) and the
  PNGs (16 to 512 px) from it. Nothing uses it yet; it is for the settings app and a future download
  site.

## [0.3.4] - 2026-11-28

### Changed

- Take the latest shared skills and scripts from `jwh3times/skills` (#46)

## [0.3.3] - 2026-11-28

### Changed

- The PRD's SAF-1 (every write is range-checked, matrix-gated and read back) now names its one
  exception to the gate: returning to stock. Neither a reset (TUN-3) nor handing the fans back to
  firmware is ever blocked by the compatibility matrix, as v0.3.2 made `sol fan auto` do (#51)

## [0.3.2] - 2026-11-28

### Fixed

- `sol fan auto` hands the fans back to firmware on any GPU, verified or not, with no
  `--allow-unverified`. The compatibility matrix used to block it on every GPU with no `verified`
  entry, which today is every GPU. That included the case where a rejected service config's notice
  says `sol fan auto` still works. `mode = "auto"` in a profile is never blocked either. Fixed
  duties and fan curves are still gated by the matrix (#51)

## [0.3.1] - 2026-11-27

### Changed

- `SECURITY.md`'s threat model now covers the service config. The service reads only the
  administrator-owned copy, and a copy a standard user could change, or one that can't be read or
  parsed, blocks every write except a return to stock, so a tampered file can't lift the policy
  caps. The PRD marks TUN-4 (policy caps) done, and `ROADMAP.md` lists the service config under
  "Done (0.3.0)" (#47)

## [0.3.0] - 2026-11-27

### Added

- The installed service takes its settings from a service config,
  `%ProgramData%\SpeedOfLight\config.toml`. `sol-service install --config <file>` checks the file and copies it in, and a file that isn't
  valid leaves the install as it was. The config holds the policy caps (`max_power_percent`,
  `max_core_offset_mhz`, `max_memory_offset_mhz`), `allow_unverified`, the tick rate, the crash
  guard's stability window and the log level. It is parsed strictly: a schema version, no unknown
  keys and checked ranges. Run `install` again to change it; without `--config`, the service runs
  on the defaults, with no caps (#17)
- Policy caps now work. They bind the startup profile and every client's request, and a setting
  over a cap is refused, not lowered to it. A client's `--allow-unverified` can't loosen a cap (#17)
- If the installed service config can't be used (edited into something invalid, unreadable, or
  changeable by a standard user), the service still starts and monitors. It skips the startup
  profile and refuses every write except `sol reset` and `sol fan auto`, and `sol status` shows
  why at the top of each GPU's notices (#17)
- `sol-service run --config <file>` reads a service config in place. Its `--tick-ms`,
  `--stability-secs`, `--log-level` and `--allow-unverified` flags win over the file, key by
  key (#17)
- The release zip includes `examples\config.toml`, with every setting and its default (#17)

### Changed

- `sol-service install` no longer takes `--tick-ms`, `--stability-secs`, `--log-level` or
  `--allow-unverified`: put them in a service config and pass `--config`. The registered service
  command line is now just `service`, plus the `--simulate` flags for a simulated install.
  Uninstall still recognises a simulated install registered by an earlier version (#17)
- `--stability-secs` now takes 30 to 3600 seconds (#17)
- Uninstall also removes the installed service config (#17)

## [0.2.6] - 2026-11-27

### Changed

- Take the latest shared skills and scripts from `jwh3times/skills` (#42)

## [0.2.5] - 2026-11-27

### Fixed

- The README's new Scripts section explains why `°C` shows as `┬░C` when PowerShell captures
  `sol`'s text output on a console's default code page. `sol` writes UTF-8, and PowerShell decodes
  it with the console's code page. Scripts should use `--json`, which carries temperatures as
  numbers, or set `[Console]::OutputEncoding = [Text.Encoding]::UTF8` before capturing text (#38)

## [0.2.4] - 2026-11-27

### Fixed

- `sol status` and `sol watch` no longer end "can't reach the service" with
  `Caused by: The system cannot find the file specified. (os error 2)`, which read like a missing
  file. That error only means nothing is serving the pipe, which the message already explains. Any
  other error, such as access denied or the pipe being busy, is still shown as the cause (#39)

## [0.2.3] - 2026-11-27

### Changed

- Take the latest shared skills and scripts from `jwh3times/skills` (#13)

## [0.2.2] - 2026-11-27

### Changed

- `ROADMAP.md` lists the Windows service under "Done (0.2.0)", and `docs/testing.md` links the
  acceptance run's own wiki page.

## [0.2.1] - 2026-11-27

### Changed

- `SECURITY.md`'s threat model now covers the installed service: it runs only from an
  administrator-only copy, trusts only its administrator-owned state folder, and accepts pipe
  requests from boot for whoever is signed in. The PRD marks SAF-4 (run as a Windows service) done
  (#36)

## [0.2.0] - 2026-11-26

### Added

- `sol-service install` installs Speed of Light as the Windows service `SpeedOfLight` and starts
  it, from an elevated terminal. It starts at boot, and Windows restarts it 2 s, 2 s, then 10 s
  after it dies, so a killed service no longer leaves the fans at their last duty: each start
  hands them back to firmware control before anything else (#16)
- `install --startup-profile <file>` checks the profile, then applies an administrator-owned copy
  at every start. Run `install` again to change it, or to upgrade in place. It also takes
  `--allow-unverified`, `--tick-ms`, `--stability-secs` and `--log-level` (#16)
- `sol-service uninstall` stops the service, returns every GPU to stock, and removes it, exiting
  with an error when a GPU isn't verifiably back at stock. `--purge` also deletes the logs and the
  crash guard (#16)
- The service writes daily log files to `%ProgramData%\SpeedOfLight\logs`, keeping a week (#16)
- At boot the service waits for the GPU driver instead of giving up, and `sol status` says what it
  is waiting for (#16)
- A tuning or fan tool that starts after the service, such as Afterburner or Fan Control at login,
  is reported on every GPU (#16)

### Changed

- The IPC protocol is now version 2: `status` carries each backend's state. Clients that speak
  version 1 are refused at the handshake (#16)
- `sol probe` and `sol doctor` report a driver that isn't ready yet as `not_ready`, distinct from
  no driver at all (#16)
- When `sol` can't reach the service, it says whether the service isn't installed or is stopped,
  and how to fix it (#16)
- `sol-service run` refuses to open real GPUs while the installed service is running (#16)

### Security

- The service runs only from an administrator-only copy under `%ProgramFiles%\SpeedOfLight`.
  `install` takes `%ProgramData%\SpeedOfLight` back from whoever created it, since any user may
  create folders in `%ProgramData%`, and the service won't apply a startup profile a
  non-administrator could change (`docs/adr/0002-service-trusts-only-admin-owned-state.md`) (#16)

## [0.1.7] - 2026-11-26

### Changed

- Take the latest shared skills and scripts from `jwh3times/skills` (#12)

## [0.1.6] - 2026-11-26

### Changed

- The release settings ignore the `v0.0.0` tag, which marks the initial commit and has no changelog
  section, so the records audit no longer reports it as released without one (#9)

## [0.1.5] - 2026-11-25

### Changed

- Take the latest shared skills and scripts from `jwh3times/skills` (#10)

## [0.1.4] - 2026-11-25

### Changed

- The agent docs record that merges never edit `VERSION`, the `main` and `Version tags` rulesets in
  full, and that a pull request with no CodeQL analysis on its head cannot merge until a new commit
  starts one (#5)

## [0.1.3] - 2026-11-25

### Changed

- Take the latest shared skills and scripts from `jwh3times/skills` (#7)

## [0.1.2] - 2026-11-24

### Changed

- Take the latest shared skills and scripts from `jwh3times/skills` (#6)

## [0.1.1] - 2026-11-24

### Changed

- build(deps): Bump `toml` from `0.9.12+spec-1.1.0` to `1.2.2+spec-1.1.0` (#4)

## [0.1.0] - 2026-11-24

### Added

- First code, licensed AGPL-3.0-only. See `ROADMAP.md` under "Done" for the feature list. Writes on
  real hardware are implemented but not yet verified on any driver, so they're blocked unless
  `--allow-unverified` is passed.
- Each release has a Windows x64 zip on its GitHub Release, holding `sol.exe`, `sol-service.exe`,
  the example profiles, the README, the license and the release notes, with a `SHA256SUMS.txt`
  beside it.
- The shared agent skills from `jwh3times/skills` and their settings under `docs/agents/`.

### Changed

- Every merge to `main` is a release: `.github/workflows/release.yml` stamps this changelog from
  `changelog.d/` fragments and tags the merge `v<major>.<minor>.<build>`. `VERSION` holds the
  release line, and `scripts/check-cargo-version.mjs` keeps Cargo's workspace version in step.
- The Rust toolchain is pinned to 1.88, the minimum supported version, in `rust-toolchain.toml`.
- CI runs `rust` (format, lint, test on Windows), `agents` (the repository scripts) and
  `changelog`, with every action pinned by commit.
