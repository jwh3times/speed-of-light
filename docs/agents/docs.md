# Docs

## Doc map

- `README.md`: what Speed of Light is, how to download and run a release, the CLI's main commands,
  building from source, and "Help verify your GPU"; for users and contributors. Update when a `sol`
  or `sol-service` command, flag or exit code changes (`crates/sol-cli/src/main.rs`, `record.rs`,
  `recording.rs`, `selftest.rs`, `crates/sol-service/src/cli.rs`, `main.rs`), what `install` sets up
  changes (`crates/sol-service/src/winsvc.rs`, `registration.rs`), when the release zip's contents
  change (`.github/workflows/release.yml`'s `package` job), when a build step or the toolchain pin
  (`rust-toolchain.toml`) changes, or when a GUI screen or feature is added or changes
  (`crates/sol-gui/ui/index.html`, `style.css`, `*.js`, `crates/sol-gui/src/`).
- `ROADMAP.md`: what is done and what comes next. Update its "Done" list when a feature lands;
  reordering or adding plans is the owner's call.
- `CONTRIBUTING.md`: how to contribute hardware reports and code, the checks a PR passes, the
  licence of contributions and the DCO sign-off. Update when the checks CI runs change
  (`.github/workflows/ci.yml`) or the contribution process does.
- `.github/ISSUE_TEMPLATE/*.yml`: the issue forms, so far the hardware report's: what a reporter
  runs and attaches. Update when what a report asks for changes: the steps in the README's "Help
  verify your GPU", or what `sol doctor` or `sol selftest` gives a reporter to attach
  (`crates/sol-cli/src/direct.rs`, `selftest.rs`).
- `SECURITY.md`: how to report a vulnerability, the threat model (what protects the elevated
  service, its pipe and its state) and the known gaps. `owner-only`. Report drift in it when the
  pipe's access list or the clients' identity check changes (`crates/sol-ipc/src/pipe.rs`,
  `identity.rs`), when the state folder's access rules or the startup profile's staging changes
  (`crates/sol-service/src/trust.rs`, `startup_profile.rs`), or when a listed known gap is fixed.
- `CHANGELOG.md`: one dated section per version a merge mints, stamped by the release workflow's
  `scripts/stamp-changelog.mjs` after the merge (`docs/agents/releases.md`). `frozen`: no branch
  writes its sections.
- `changelog.d/README.md`: the fragment format and how fragments are stamped, for whoever writes
  one. Update when the fragment rules in `scripts/check-changelog.mjs` or the stamping in
  `scripts/stamp-changelog.mjs` change.
- `changelog.d/*.md`: each branch's changelog fragment (every file there but the README), stamped
  into `CHANGELOG.md` after its merge and checked by the `changelog` CI job. `ship-owned`, like the
  `VERSION` file.
- `docs/PRD.md`: goals, users and requirements, with the IDs (`FAN-3`) that reviews and issues
  cite. `owner-only`.
- `docs/architecture.md`: the process model, the data flow between CLI, service and backends, and
  why Rust. Update when a crate is added or its role changes (`Cargo.toml` members), or the
  service's process model, state folder or IPC transport does (`crates/sol-service/src/main.rs`,
  `host.rs`, `winsvc.rs`, `registration.rs`, `trust.rs`, `config.rs`, `startup_profile.rs`,
  `crates/sol-ipc/`), or how the GUI reaches the service or the OS, or what it does on its own
  (`crates/sol-gui/src/platform.rs`, `windows.rs`, `manager.rs`, `pipe.rs`, `core.rs`, `apps.rs`),
  or how its frontend is built, draws or keeps the focus (`crates/sol-gui/ui/`), or how a recording
  is written, checked or replayed (`crates/sol-core/src/recording/`, `crates/sol-cli/src/record.rs`,
  `recording.rs`, `selftest.rs`), or how `sol` handles the stop keys
  (`crates/sol-cli/src/signals.rs`). Also update for changes to the static download page's
  structure, release placeholders, stamping or resource policy (`site/`, `scripts/site.mjs`,
  `cloudflare.config.ts` and the `site` job in `.github/workflows/release.yml`).
- `docs/safety.md`: every safety invariant and the test that guards it. Update in the same change
  that adds or changes an invariant, or adds, renames or removes its guarding test, in any crate
  (for example `crates/sol-core/src/tuner.rs`, `fan.rs`, `crashguard.rs`, `compat.rs` and
  `profile.rs`, `crates/sol-service/tests/service.rs`, each crate's `tests/regressions.rs`, and the
  unit tests in `crates/sol-service/src/registration.rs`, `trust.rs`, `winsvc.rs`, `config.rs` and
  `startup_profile.rs`, `crates/sol-ipc/src/identity.rs` and `pipe.rs`, the tests in
  `crates/sol-cli/src/main.rs`, `crates/sol-gui/src/pipe.rs` and `apps.rs`,
  `crates/sol-gui/tests/profiles.rs`, `core.rs` and `apps.rs`, and the selftest's
  `crates/sol-cli/src/selftest.rs`, `selftest/tests.rs` and `crates/sol-cli/tests/selftest.rs`).
- `docs/testing.md`: the test layers (hermetic, simulation, live read-only probes, hardware reports)
  and how to add coverage. Update when a test layer, a fault in `sim::Faults`, a test command or
  what the GUI accessibility pass must check (`crates/sol-gui/ui/`) changes, when a crate gains,
  loses or renames an integration test file (`crates/*/tests/*.rs`) or a unit-test file
  (`crates/*/src/**/tests.rs`), or when `sol selftest`'s options or exit codes change
  (`crates/sol-cli/src/main.rs`, `selftest.rs`).
- `crates/sol-core/tests/fixtures/recordings/README.md` and
  `crates/sol-service/tests/fixtures/recordings/README.md`: each committed recording fixture's
  source, schema, hardware, synthetic responses, protected behaviour and test. Update in the same
  change that adds, rebuilds or removes a fixture, or renames the test that replays it (the
  crate's `tests/regressions.rs`, whose index test fails on a missing row).
- `docs/compat-matrix.md`: the matrix format, precedence and how an entry gets its evidence.
  Update when `compat/matrix.toml`'s format or `crates/sol-core/src/compat.rs`'s rules change.
- `docs/vendor-apis.md`: NVML, NVAPI, ADLX, IGCL and PresentMon, what is used and what is
  missing. Update when a backend starts or stops using a vendor API (`crates/sol-nvidia/`,
  `sol-amd/`, `sol-intel/`).
- `docs/research/presentmon.md`: evidence for the frame metrics design in #24. Revisit when
  evaluating a different PresentMon release or capture method.
- `docs/research/capture-validation.md`: #225 trial results and reproduction steps.
  Revisit before choosing a collector, changing the capture acceptance gates or updating
  the benchmark (`scripts/measure-frames.ps1`, `scripts/measure-frames.patch`,
  `scripts/validate-frames.mjs`, `crates/sol-service/examples/frame_deadlines.rs`).
- `docs/landscape.md`: competitors and the positioning this project takes. `owner-only`.
- `GLOSSARY.md`: the project's domain language (service, startup takeover, firmware control,
  crash guard, …), one tight definition per term with the words to avoid. No implementation
  detail. Update when a design session settles a term (`domain-modeling` skill).
- `docs/adr/*.md`: architecture decision records, one decision each with the reason it was made.
  Add one when a decision is hard to reverse and would surprise a reader; supersede rather than
  rewrite.
- `AGENTS.md`: guidance for every coding agent: what this is, commands, layout, the rules for every
  change, the area guides, the development flow and the agent skills. Update when a command, a crate,
  a top-level folder (`assets/`) or a rule changes, when a crate gains, loses or renames a module or
  test file its layout line names (`crates/*/src/`, `crates/*/tests/`) or a trait method that line
  lists (`crates/sol-gui/src/platform.rs`), or when `.claude/settings.json` changes. The `shared:`
  blocks are written by `scripts/sync-agents.mjs`; never edit them here.
- `CLAUDE.md`: imports `AGENTS.md` for Claude Code. `owner-only`.
- `assets/brand/README.md`: the brand kit snapshot, what uses it, and the app icon, its two masters,
  its sizes and how to regenerate it. Update when the masters, the sizes or the generator change
  (`assets/brand/make-icons.mjs`, `icons.mjs`), or the GUI's icon path does
  (`crates/sol-gui/tauri.conf.json`), or what the GUI takes from the kit does
  (`crates/sol-gui/ui/style.css`, `index.html`).
- `assets/brand/kit/`: the brand kit as delivered at v0.15.0, its `README.md` and campaign
  `copy.md` included. `frozen`: a snapshot that is never edited; a new delivery replaces it whole.
- `docs/agents/*.md`: settings the shared skills read. Update when this repository's process
  changes, or the `main` or tag rulesets do (`open-pr.md` lists the `main` rules, `merging.md`
  the tag rules).
- `docs/agents/merging.md`: from open PR to released and packaged version. Update when a merge or
  release lesson is learned that no check enforces, a command it quotes changes, or the `main` or
  tag rulesets do.
- `docs/agents/dependabot.md`: what reviewing a Dependabot pull request takes here, read by the
  `dependabot` skill. Update when `.github/dependabot.yml`, a workflow's toolchain or install steps,
  `rust-toolchain.toml` or the workspace's main dependencies change, when an existing dependency
  gains a feature or a new use (the `features` lists in `Cargo.toml` and `crates/*/Cargo.toml`, such
  as `sol-gui`'s `windows-sys`, or new calls in the code, such as `tempfile`'s in
  `crates/sol-cli/src/selftest.rs`), when a use the guide places in a named file moves to another
  file, new or not, when a sealed recording fixture is added or removed
  (`crates/*/tests/fixtures/recordings/`), or when a vendored library is added, re-vendored or
  removed (`crates/sol-gui/ui/vendor/`, its `manifest.json` and the `-text` rule in
  `.gitattributes`); `docs/adr/0005-the-gui-frontend-has-no-build-step.md` too when the vendoring
  policy itself changes.
- `docs/agents/guard.md`: the commands `scripts/guard.mjs` denies or asks about here, and the
  paths it protects, on top of its universal rules. Update when a `sol` or `sol-service` command
  that writes to hardware is added or renamed, or a never-remove path in
  `docs/agents/workspace.md` changes.
- `docs/agents/test-proof.md`: how the `test-prover` skill runs one test on its own here. Update
  when a test folder, a crate or a test command changes.
- `.agents/skills/**`: installed skills, listed in `skills-lock.json`. `frozen`: a reinstall
  overwrites them, and `scripts/check-skills.mjs` fails on an edited copy.

## Drift probes

- CI jobs and their commands: `.github/workflows/ci.yml`.
- Required checks and the other `main` rules:
  `gh api repos/jwh3times/speed-of-light/rules/branches/main`.
- The tag ruleset's rules and bypass actors: `gh api repos/jwh3times/speed-of-light/rulesets/<id>`,
  the id from `gh api repos/jwh3times/speed-of-light/rulesets`.
- Crates in `AGENTS.md`'s layout and `docs/architecture.md`: the `members` of `Cargo.toml`.
- CLI commands in `README.md` and `AGENTS.md`: the `Command` enums in `crates/sol-cli/src/main.rs`,
  `crates/sol-cli/src/recording.rs` (`sol recording`) and `crates/sol-service/src/cli.rs`.
- Guarding tests named in `docs/safety.md`: `fn <name>` under `crates/`.
- Release zip contents in `README.md`: the `package` job in `.github/workflows/release.yml`.
- The toolchain in `README.md` and `docs/agents/dependabot.md`: `rust-toolchain.toml`.
