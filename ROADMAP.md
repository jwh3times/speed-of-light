# Roadmap

## Done (0.24.x, pre-alpha)

- The tray GUI has the brand kit's look in light and dark, keeps Windows high contrast, and gives
  each apply result an icon and a colour (0.24.11, #166).
- The download page, <https://speed-of-light.jerryholland00.workers.dev/>: the latest Windows zip
  with its version and SHA-256, and how to check and install it. The page works without JavaScript
  and CI checks it (0.24.4, #164), the release workflow stamps and deploys it (0.24.6, #165), and
  it first went live in 0.24.7, counting page views without cookies (#197).
- The record/replay device is complete (#20), built in the slices below from 0.14.0: a user's
  recording can become a CI regression test. The whole workflow, from capture to replay, is tested
  on simulated GPUs, and the recorder's CPU and memory use is measured against a budget (0.24.1,
  #156). The committed fixtures so far come from simulated GPUs.
- `sol recording extract` saves a chosen interval of a timed recording as a clip that replays on its
  own (0.24.0, #155).

## Done (0.23.0, pre-alpha)

- `sol selftest --write --record <file>` saves every call an authorised selftest makes to the GPU,
  redacted, so a write the driver refused can be told from one it accepted and didn't apply (#154).

## Done (0.22.0, pre-alpha)

- Ctrl+C during `sol selftest --write` finishes the step under way and puts its setting back before
  stopping (#153).

## Done (0.21.0, pre-alpha)

- `sol record` syncs the segment in progress to disk after every sample, and `sol recording recover`
  turns what a crash left into a valid segment (#152).

## Done (0.20.0, pre-alpha)

- `sol record --continuous` records until Ctrl+C, which saves the segment being written, and
  `--max-storage-mib` keeps a recording within a budget by deleting its own oldest segments (#151).

## Done (0.19.0, pre-alpha)

- `sol record` keeps reading every GPU when one is lost, and runs discovery again until it comes
  back (#149).

## Done (0.18.x, pre-alpha)

- Regression tests replay committed recordings of known failures through the tuner and the service
  (0.18.1, #148).
- Long recordings rotate into numbered segments of up to 32 MiB, which `sol recording validate` and
  `inspect` check as one recording (0.18.0, #150).

## Done (0.17.0, pre-alpha)

- `sol recording inspect` summarises a recording before it is shared, and `sol recording validate`
  checks it as untrusted input. `sol record` seals each file with a SHA-256 checksum (#146).

## Done (0.16.0, pre-alpha)

- Tests can replay recorded GPU operations, writes included, in their recorded order and under
  virtual time ([ADR 0008](docs/adr/0008-replay-recorded-gpu-operations.md)) (#147).

## Done (0.15.x, pre-alpha)

- The brand kit is in the repository, and the GUI's window, taskbar and tray icon is its "split S"
  (0.15.2, #163).
- The project keeps the name Speed of Light
  ([ADR 0010](docs/adr/0010-keep-the-name-speed-of-light.md)) (0.15.1, #21).
- `sol record` captures timed, read-only observations of every GPU without the service, redacted so
  the file can be shared ([ADR 0009](docs/adr/0009-recordings-are-shareable-diagnostics.md))
  (0.15.0, #145).

## Done (0.14.0, pre-alpha)

- Tests can save a redacted snapshot of one GPU, a single observation, and replay its capabilities
  and telemetry without a vendor driver (#144).

## Done (0.13.0, pre-alpha)

- App rules: the tray GUI applies an application's profile when it starts and returns the GPUs to
  what they had when it exits, with a manual change always winning
  ([ADR 0007](docs/adr/0007-the-gui-switches-profiles-for-applications.md)) (#19). Hotkeys, the
  other half of the PRD's PRO-4, are #130.

## Done (0.12.0, pre-alpha)

- Clients verify the pipe server's identity: before sending anything, `sol` and the GUI check
  who owns the pipe, and refuse an impostor that no administrator owns, naming its process
  ([ADR 0006](docs/adr/0006-clients-trust-only-an-admin-owned-pipe.md)) (#18).

## Done (0.10.x, pre-alpha)

- The GUI: a Tauri tray client over IPC ([ADR 0004](docs/adr/0004-the-gui-is-tauri.md)), its
  spec (#23) complete with the slices below and under Done 0.5.0 to 0.9.0 (#64 to #69). The
  maintainer's smoke check passed on 0.10.13 (#72); its two failures are bugs of their own: the
  startup profile shown only after a restart (#106, fixed in 0.11.0, where `status` also reports
  what the next start applies) and the tray menu by keyboard (#107, not reproducible: Shift+F10
  opens the menu, and Enter opens the window, as a left click does).
- The first `verified` write entries in the compatibility matrix: power limit and clock offsets
  (0.10.7), then fan control (0.10.9), on Ampere with NVIDIA driver 621.47, from the maintainer's
  `sol selftest --write` on an RTX 3080 Ti (#14). On that driver no NVIDIA write needs
  `--allow-unverified`.
- A fixed fan duty is verified against the driver's target fan speed, not the fans' current
  speed, so a working fan write is no longer reported `NOT ENFORCED` while the fans spin up
  (0.10.8, #95).
- The GUI's accessibility audit (GUI-5): focus stays where you were working, screen readers hear
  every result, and the tabs take Home and End (0.10.3, #69).
- The GUI's History tab graphs each GPU's last hour: temperature, clocks, power, utilization and
  fan duty, recorded while the GUI runs, with a missing reading drawn as a break, never a zero
  (0.10.0, #68). Its vendored libraries are checked against their hashes and licences in CI.

## Done (0.9.0, pre-alpha)

- The GUI's profile manager: a Profiles tab to create, rename, duplicate, delete and apply the
  profiles in `%APPDATA%\SpeedOfLight\profiles`, and the tray's *Apply profile* menu (#67).
- *Use at startup*, *Clear startup profile* and *Install the service* from the GUI, each one
  `sol-service` command behind a single administrator prompt; the GUI never runs elevated (#67).
- An opt-in autostart that starts the GUI in the tray at login (#67).

## Done (0.8.0, pre-alpha)

- The GUI's fan-curve editor: firmware, fixed, curve or left-alone fan modes, a curve edited with
  the mouse or the keyboard, the driver's minimum duty and the critical band drawn on the graph,
  and the curve's advanced settings (#66).

## Done (0.7.0, pre-alpha)

- `sol-service set-startup-profile <file>` and `--clear` change the installed service's startup
  profile without reinstalling, with the same checks `install` gives it (#63).

## Done (0.6.0, pre-alpha)

- The GUI's Tuning screen: named profiles with power limit and clock offset sliders bounded by the
  driver's range and the policy caps, apply results in plain words, a one-shot *Apply anyway* for
  an unverified item, and Return to stock (#65).
- Protocol 4: a blocked item carries a `cause`, `unverified` or `broken` (#65).

## Done (0.5.0, pre-alpha)

- The GUI, `sol-gui.exe`: a Tauri tray client with a read-only dashboard. It shows each GPU's
  readings (`n/a`, never zero, for a missing sensor), the startup profile and the service's
  notices, and names the fix when the service is missing, stopped or a different release (#64).

## Done (0.4.0, pre-alpha)

- Protocol 3: `sol status` says what the service did with its startup profile at this start and
  shows the policy caps in force, so clients learn them from the service (#62).

## Done (0.3.0, pre-alpha)

- A service config (`%ProgramData%\SpeedOfLight\config.toml`, set by `sol-service install
  --config`) for the policy caps, `allow_unverified`, the tick rate, the stability window and the
  log level. The caps bind the startup profile and every request, and a config the service can't
  trust or read blocks every write but a return to stock
  ([ADR 0003](docs/adr/0003-a-bad-service-config-blocks-every-write.md)) (#17).

## Done (0.2.0, pre-alpha)

- Runs as a real Windows service (`sol-service install` / `uninstall`): LocalSystem, starts at
  boot, restarted within seconds if it dies, and trusting only administrator-owned files
  ([ADR 0002](docs/adr/0002-service-trusts-only-admin-owned-state.md)). Waits for the GPU driver
  at boot, and reports tuning tools that start later (#16).

## Done (0.1.0, pre-alpha)

- Vendor-neutral core: units, capabilities, telemetry, profiles (TOML, strict).
- Safety gate: plan, then the compat matrix, then write, then read-back verification.
  `NotEnforced` detection.
- Fan-curve engine (hysteresis, ramp limits, critical override, sensor-loss fallback), with
  property tests.
- Simulated GPU with a thermal model and fault injection. Closed-loop service tests.
- NVIDIA NVML backend. Telemetry verified on RTX 3080 Ti / 621.01.
- Service with a control loop, fixed-fan watchdog, crash guard and startup fan takeover.
- Named-pipe IPC with a restrictive DACL and anti-squatting.
- `sol` CLI: probe, doctor (redacted report), selftest, status, watch, apply, reset, fan,
  guard, and profile check.
- Detection of conflicting tools (Afterburner, Fan Control, GPU Tweak, Precision X1, mVolt).

## Next: make NVIDIA writes trustworthy

- [ ] Recruit testers for Turing, Ada, Blackwell and laptops.

## Then: the things people actually install Afterburner for

- [ ] Frame metrics through PresentMon (FPS, frame time, 1 %/0.1 % lows) with no injection.
- [ ] Overlay: RTSS shared-memory integration first, then a native non-injecting overlay for
      borderless games.
- [ ] Undervolt assistant: stress load, error detection, binary search on offsets, and a
      stability report.

## Later

- [ ] AMD backend (ADLX). Needs an RDNA contributor.
- [ ] Intel backend (IGCL). Needs an Arc contributor.
- [ ] NVIDIA V/F curve and voltage through NVAPI: opt-in, matrix-gated, read-back verified.
- [ ] Driver-update canary on a self-hosted runner with real GPUs.
- [ ] Signed releases (code-signing certificate), winget package, reproducible builds.

## Decisions needed

- ~~**License.**~~ Decided: AGPL-3.0-only (2026-11-24).
- ~~**GUI stack.**~~ Decided: Tauri (2026-12-07, ADR 0004).
- ~~**Name and branding check.**~~ Decided: keep "Speed of Light" (2026-12-18, ADR 0010).
