# Dependabot

What reviewing a Dependabot pull request takes here, read by the `dependabot` skill in a session
and in the scheduled review. These facts apply to this repository only.

## Stack

- **The Rust workspace** (`Cargo.toml`, `Cargo.lock`, `crates/*`): a Windows GPU tuning tool.
  `nvml-wrapper` binds NVIDIA's NVML (`sol-nvidia`); `windows-sys` covers the named pipe, its DACL
  and the clients' check of who owns it (`sol-ipc`), the process scan, the state folder's ACL
  and the elevation check (`sol-service`), and in `sol-gui` the message box it shows when it can't
  start, the UAC prompt for its elevated commands and the wait for their exit code, the browser
  it opens the hardware-report guide in, the autostart `Run` key and its process snapshot for the
  app rules; `windows-service` registers and runs the Windows service; `tauri` (with `tray-icon`) and
  `tauri-plugin-single-instance` make the tray client's window, tray icon and single-instance
  handover, and the build dependency `tauri-build` embeds its frontend and icon (`sol-gui`, declared
  in `crates/sol-gui/Cargo.toml` rather than `[workspace.dependencies]`, Windows-only); `tokio`
  runs the service, its pipe and the GUI's poll; `clap` parses the command lines; `serde`,
  `serde_json` and `toml` carry the IPC wire format, the profiles, the GUI's app rules and the
  compiled-in compat matrix; `thiserror` and `anyhow` the errors; `tracing` the logs, and
  `tracing-appender` the installed service's log files. `tempfile` publishes recordings without
  overwriting existing files and provides temporary test folders. A finished segment's `.partial`
  file is renamed through a `TempPath` whose cleanup is disabled, so a failed publish never deletes
  it. A recovered segment, an extracted recording and a selftest recording are each written to a
  `NamedTempFile`, which `persist_noclobber` names. When that fails, as when the name was taken,
  `keep` keeps the selftest recording; the other two are deleted, since what they were made from is
  still there. `sha2` computes the SHA-256 checksum that seals each recording (`sol-core`).
  `proptest` is test-only.
  `nvml-wrapper-sys` and `libloading` are declared in `[workspace.dependencies]` for the backends
  to come, but no crate uses them yet, so their bumps only move `Cargo.toml`.
- **Toolchain:** `rust-toolchain.toml` pins Rust 1.88, the same as `rust-version` in Cargo.toml (the
  MSRV). Dependabot does not bump it.
- **Node 26** (`.nvmrc`) runs the JavaScript checks and utilities without a `package.json`
  or npm dependencies. The manual [PowerShell recorder benchmark](../testing.md#recorder-measurements-manual-outside-ci)
  and [PresentMon SDK probe and desktop benchmark](../testing.md#presentmon-capture-validation)
  have separate prerequisites.
- **The GUI's vendored frontend libraries** (`crates/sol-gui/ui/vendor/`, uPlot 1.6.32): outside
  Dependabot. A new version is re-vendored by hand from the `source` its `manifest.json` records,
  with the new SHA-256s there, and `node scripts/check-vendored.mjs` checks the bytes and licences.

`.github/workflows/ci.yml` runs three jobs, all required on `main`: `rust` (on `windows-latest`:
`rustup toolchain install`, then `cargo fmt --all --check`, `cargo clippy --workspace
--all-targets --locked -- -D warnings` and `cargo test --workspace --locked`), `changelog`
(`node scripts/check-changelog.mjs`) and `agents` (the other Node checks and tests).
`release.yml` runs on a push to `main`: `tag` stamps the changelog and tags the merge, and
`package` builds the release zip on Windows. The optional `site` job stamps the newest
packaged release into the download page and publishes it to workers.dev. Its deploy step
pins `cf` directly in the `npx` command in `.github/workflows/release.yml`. When changing
that pin, verify the new version with the [static site dry run](releases.md#download-site).

`.github/dependabot.yml` opens updates daily; one review covers a grouped PR:

- **cargo, `/`:** `cargo-minor-and-patch` groups minor and patch updates; each major is its own PR.
- **github-actions, `/`:** `actions-minor-and-patch`; each major is its own PR. Actions are pinned
  by commit SHA with a version comment, and Dependabot updates both.

## Review triggers

- **`nvml-wrapper`, on any bump.** It binds the driver's NVML ABI, and a change in how it maps an
  NVML call or error reaches real hardware, which no CI job has. The
  tests use fakes, so a green CI does not show the mapping is still right.
- **`windows-sys`, on any bump.** The pipe's security descriptor and the clients' owner check
  (`crates/sol-ipc/src/pipe.rs`) depend on its types and feature names; a minor can rename a
  feature the workspace, `crates/sol-ipc/Cargo.toml` or `crates/sol-gui/Cargo.toml` enables.
- **`tauri`, `tauri-plugin-single-instance` or `tauri-build`, on any bump.** CI builds the GUI's
  shell but runs none of it: the tray, the window and the single-instance handover have no
  automated test (`docs/testing.md`), so a green CI does not show they still work. Ask the
  maintainer to run the GUI's manual smoke check against `sol-service run --simulate 2 --pipe …`.
- **A dependency whose new version raises its own `rust-version` above 1.88.** CI builds on 1.88,
  so it goes red; that is the MSRV holding, not a flake (Grounding facts).

## Resolution

- **Toolchain.** `rustup toolchain install` at the repository root installs the 1.88 toolchain
  `rust-toolchain.toml` names, with clippy and rustfmt. Node 26 from `.nvmrc`.
- **cargo** (`Cargo.toml`, `Cargo.lock`), from the repository root:
  `cargo build --workspace --locked`.

## Where to look

- `Cargo.toml`'s `[workspace.dependencies]` (versions and enabled features, the `windows-sys`
  feature list above all) and `[workspace.lints]`.
- `crates/sol-nvidia/src/lib.rs` (nvml-wrapper), `crates/sol-ipc/Cargo.toml` (its own
  `windows-sys` features) and `crates/sol-ipc/src/pipe.rs`,
  `crates/sol-service/src/conflicts.rs`, `trust.rs` and `winsvc.rs` (windows-sys),
  `crates/sol-service/src/winsvc.rs` (windows-service, tracing-appender),
  `crates/sol-ipc/src/protocol.rs` (serde, the pinned wire format),
  `crates/sol-core/src/profile.rs` and `compat.rs` (toml), `crates/sol-core/src/recording/v1.rs`
  (sha2, and the `serde_json` output a recording's checksum covers) and `recording/file/sequence.rs`
  (sha2, the digest of discovery a segment's link holds),
  `crates/sol-cli/src/main.rs` and `crates/sol-service/src/cli.rs` (clap),
  `crates/sol-cli/src/main.rs` and `crates/sol-service/src/main.rs` and `host.rs` (tokio),
  `crates/sol-cli/src/signals.rs` (tokio's `signal` feature: Ctrl+C and Ctrl+Break end a capture,
  and stop a selftest after the step under way), `crates/sol-cli/src/record.rs` (tempfile's
  `TempPath::persist_noclobber` publishes a segment, and `disable_cleanup` keeps one that can't be
  published), `crates/sol-cli/src/recording.rs` (tempfile: `publish` names a recovered segment or an
  extracted recording without replacing anything) and
  `crates/sol-cli/src/selftest.rs` (tempfile, a selftest recording reserved before the first
  change and named without replacing anything).
- `crates/sol-service/examples/frame_sim/main.rs` runs the example on Tokio's single-threaded
  runtime. In `simulation.rs`, `Reading`, `State` and `Rate` derive `serde::Serialize`. In
  `feeds.rs`, `sol_ipc::framing` writes each batch to an in-memory buffer with the reading,
  retry deadline and simulated intervals. The development GUI also reads these batches in memory.
- `crates/sol-gui/examples/frames/main.rs` uses a Tauri initialization script and tray menu,
  a single-threaded Tokio runtime for the frame simulator and a temporary directory from
  `tempfile`. The example's `monitor.rs` uses `toml` to read and write targeting preferences
  and `tempfile::NamedTempFile::persist` to replace the example's settings file.
  In `history.rs`, Serde decodes navigation commands and encodes the chart for the webview.
  On Windows with MSVC, `crates/sol-gui/build.rs` links the example against
  `tauri-build`'s `resource.lib` for the common controls manifest. After a Tauri bump, check
  that the [development GUI](../testing.md#simulated-frame-monitoring) still starts.
- `crates/sol-gui/tests/frame_isolation.rs` uses Tokio's `sleep_until` for the optional
  [paced trial](../testing.md#integrated-simulation-and-cooling-isolation) and `serde_json`
  to check the simulated frame batches.
- `crates/sol-gui/Cargo.toml` (the Tauri crates' versions and features, and its own `windows-sys`
  feature), `crates/sol-gui/src/main.rs` (tauri, tauri-plugin-single-instance, windows-sys, clap,
  tokio), `crates/sol-gui/src/windows.rs` (windows-sys: the UAC prompt, the `Run` key and the
  process snapshot), `crates/sol-gui/build.rs` (tauri-build) and `crates/sol-gui/tauri.conf.json`
  (the config schema a Tauri major can change).
- `clippy.toml` and `rustfmt.toml`, for a toolchain-adjacent change.
- The `with:` inputs in `ci.yml` and `release.yml`.

## Grounding facts

- **CI builds on Rust 1.88, the MSRV.** A dependency that needs a newer compiler fails the `rust`
  job with an error naming the required `rustc` version. The fix is a decision, not a retry: hold
  the dependency back, or raise `rust-version` and `rust-toolchain.toml` together in their own PR.
- **The IPC wire format is a contract** (`AGENTS.md` rule 7): `wire_format_is_stable` in `sol-ipc`
  pins the JSON. A `serde` or `serde_json` bump that changes serialized output fails that test, and
  the fix is never to update the pin in a dependency PR.
- **A recording's checksum covers `serde_json`'s compact output.** `sol record` hashes the
  document as `serde_json` writes it, and `Recording::from_json` recomputes the hash from the parsed
  document. A `serde_json` bump that changes how a value serializes (a float's digits, say), or a
  `sha2` bump that changes the hash, makes recordings written before it fail validation. The
  committed fixtures (`crates/*/tests/fixtures/recordings/`) catch such a change to `sha2`, or to
  `serde_json` for a value they hold: `every_fixture_is_valid_and_listed_with_its_provenance`, in
  sol-core's and sol-service's `tests/regressions.rs`, loads each one through
  `Recording::from_json`. Tests that load no fixture record afresh, so none notices a change that
  reaches only what the fixtures lack. Each fixture is the first segment of a complete recording of
  one simulated GPU, with nothing failed. So they hold no selftest recording; no failed read or
  discovery, rediscovery, retention, extracted selection, later segment or early stop; no negative
  float or one written with an exponent; and no escaped or non-ASCII string.
- **No test touches a GPU.** The hermetic suite uses `sol_core::sim::SimulatedGpu` and fakes; the
  live probes are `#[ignore]`d and run in no CI job. A green CI says nothing about NVML on real
  hardware (Review triggers).
- **The changelog check says nothing about the dependency.** CI runs `check-changelog.mjs` with no
  `--source`, so a branch with no `changelog.d/` fragment, as a Dependabot branch is, passes it. At
  release, `scripts/stamp-changelog.mjs` writes that merge's entry under `Changed` from its PR title.
- **Clippy warnings are errors.** A clippy that comes with a toolchain change can add lints; a
  dependency bump alone does not change clippy, since the toolchain is pinned.

## Playbook

- **`nvml-wrapper` major:** read its changelog for every major crossed, then search
  `crates/sol-nvidia/src/` for each changed API. Gates: the Resolution build, `cargo clippy` and
  `cargo test --workspace --locked`. Ask the maintainer to run the read-only live probe
  (`cargo test -p sol-nvidia -- --ignored --nocapture`) on their GPU before merging.
- **GitHub Actions major:** NEEDS EFFORT only when a removed or renamed input, or a changed default,
  reaches a `with:` input; name the step. The inputs in use: `actions/checkout` (`fetch-depth: 0`,
  `ref`, `token`, `persist-credentials: false`), `actions/setup-node` (`node-version-file: .nvmrc`),
  `actions/create-github-app-token` (`client-id`, `private-key`, `permission-contents: write`) and
  `Swatinem/rust-cache` (none).
