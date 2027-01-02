# Architecture

## Download page

Open `site/index.html` directly. Its stylesheet, art, icons, manifest and licensed fonts live
under `site/`, copied from the brand kit where applicable. No build or JavaScript is needed to
download. The three literal placeholders in `scripts/site.mjs` double as the preview values.
The button says “latest release” and opens GitHub Releases, and the hash line points readers
to `SHA256SUMS.txt`. The social image paths are relative so they resolve from disk.

The page includes one Cloudflare Web Analytics beacon for
[manual setup](https://developers.cloudflare.com/web-analytics/get-started/).
`site/index.html` contains the public site token for the exact `workers.dev` hostname.
The [beacon and reporting endpoint](https://developers.cloudflare.com/web-analytics/faq/)
are the only external resources the page's policy allows.

Run `node scripts/site.mjs check` to validate the unstamped page and assets. Pass a directory
after `check` for a fixture. The CLI tests in `scripts/site.test.mjs` check failures through
the exit status and diagnostic. CI runs both in the agents job.

`node scripts/site.mjs stamp TAG CHECKSUMS OUTPUT [directory]` reads the preview and a
release checksum file. It validates the three placeholders and the single Windows x64 ZIP
entry for that tag before writing a separate HTML file. Release replaces the runner's
`site/index.html` with that output only after a successful stamp. See
[download site deployment](agents/releases.md#download-site).

## Processes

```
  sol (CLI)  ─┐                         ┌─ sol-nvidia  ── nvml.dll
  sol-gui    ├─ JSON lines over ──► sol-service ── sol-core ─┼─ sol-amd     ── (ADLX, planned)
  scripts    ─┘  \\.\pipe\speed-of-light      (elevated)       └─ sol-intel   ── (IGCL, planned)
```

- **`sol-service`** is the only process that writes to GPUs. It runs elevated, because NVML
  writes need administrator rights. It owns the control loop (telemetry, fan curves,
  watchdogs, crash guard) and serves clients. Clients run unelevated.
  - Installed (`sol-service install`), it is the Windows service `SpeedOfLight`. It runs as
    LocalSystem from an administrator-only copy under `%ProgramFiles%\SpeedOfLight`, starts at
    boot, and is restarted by Windows within seconds if it dies (ADR 0002).
  - In a console (`sol-service run`), it serves until Ctrl+C. Both run `host::run`; they
    differ only in what asks them to stop. Elevated or as SYSTEM, it makes Administrators its
    pipe's owner. Run unelevated, as a `--simulate` session can be, it needs a custom `--pipe`:
    clients trust the default pipe only when an administrator or SYSTEM owns it
    ([ADR 0006](adr/0006-clients-trust-only-an-admin-owned-pipe.md)).
  - It serves the pipe from the moment it starts. Until a GPU is ready (the driver can still
    be loading at boot), it re-opens the backends with backoff, and `status` says what it is
    waiting for.
  - `status` also says what the service did with its startup profile at this start and reports
    the [write policy](#state). The startup profile is `none` (not
    set), `pending` (waiting for a GPU), `applied` (with `all_applied` false when it reached no
    GPU or any item was refused or failed), `skipped` (with a `cause`: `crash_guard`,
    `writes_blocked` or `no_gpu`) or `rejected` (with a `cause`: `untrusted`, `unreadable` or
    `invalid`), each with a `reason` in words where there is one. It describes this start:
    clearing the crash guard doesn't apply a skipped profile until the service starts again.
    Clients learn both from the service, never from its files
    ([ADR 0004](adr/0004-the-gui-is-tauri.md)).
  - `status` also carries `next_startup_profile`: what the installed service applies at its
    next start, read from its stored copy for each `status`, so a startup profile
    `set-startup-profile` sets or clears while the service runs shows at once. It is `none`,
    `set` (with a `name`) or `rejected` (with a `cause` and `reason`, as above), and `null` in a
    console session, whose next start uses whatever its command line names (protocol 5).
  - A `blocked` item in an apply's report carries a `cause`: `unverified` (no matrix entry
    vouches for it, and a request with `allow_unverified` goes through) or `broken` (always
    refused), so a client can offer its opt-in for the one and never for the other without
    reading the reason's words (protocol 4).
- **Clients** (`sol`, `sol-gui`, Stream Deck plugins, scripts) talk to the service over a
  named pipe. They never touch hardware, except `sol probe` / `doctor` / `record` (read-only) and
  `selftest` (evidence gathering). Before sending anything, `sol-ipc` checks who owns the pipe
  and refuses an impostor ([ADR 0006](adr/0006-clients-trust-only-an-admin-owned-pipe.md)).
- **`sol-gui`** is the tray client, an unelevated Tauri app ([ADR 0004](adr/0004-the-gui-is-tauri.md)),
  in three layers:
  - **The GUI core** (`GuiCore`), the only layer with logic. It is transport-free: it owns a
    `sol-ipc` `Client` over whatever stream a `Connector` opens, and turns each `Status` into a
    `View` whose every value is already words, with `n/a` for a sensor the driver doesn't
    expose. It also holds the tuning panel's state, so closing the window loses none of it: the
    selected GPU, the drafts of named profiles (each marked unsaved while it differs from its
    file), the profile store (the user's TOML files in `%APPDATA%\SpeedOfLight\profiles\`,
    written canonically, with a question before the first overwrite of a hand-edited one), the
    last apply's result explained item by item, and the one question waiting for an answer
    (apply to several GPUs, overwrite a hand-edited file, apply an unverified item anyway, close
    an unsaved draft, quit with unsaved drafts). The sliders' bounds are the driver's range of
    every GPU a draft applies to, narrowed by the policy caps from `Status`. When policy is
    unavailable, driver bounds still allow local edits and saving. Apply stays disabled.
    The core also edits a draft's fan mode, fixed duty and curve settings. It remembers what
    each mode held so switching back finds it. Every fan edit is checked with `sol-core`'s
    `Profile::validate`, the service's own validation, so a refused edit leaves the draft as it
    was and says why in the service's words. The curve editor's view gives each point the bounds
    it can be dragged to and keep the curve valid, the driver's minimum duty as a floor, the
    critical band from `tuner::curve_tuning` (the one the service enforces) and a live marker.
    *Apply anyway* re-sends the last
    apply to that one GPU with `allow_unverified`, only for an item blocked as `unverified`, and
    nothing remembers it. The profile manager is in the core too (`manager`): it lists every
    file in the profile folder, creates, renames, duplicates and deletes them (asking before a
    delete, and before a rename rewrites a hand-edited file), applies a saved file, and builds
    the tray's *Apply profile* list. Its startup badge and *Clear startup profile* follow
    `next_startup_profile`, so they change as soon as *Use at startup* or *Clear* succeeds, and
    fall back to this start's startup profile in a console session, which reports no next
    start. Pending write confirmations expire on disconnect, restart or policy change.
    The core checks the question number on each window answer and the displayed GPU ID
    on each recovery click. Only status reads retry at the connection layer. If a write loses
    its reply, the core refreshes status and reports an unknown outcome, even for recovery
    commands. A tray apply is refused while a question is pending. The shell opens the window
    unless the profile applied in full. The dashboard's startup profile names the user's
    file of the same name, matched by name only: the service applies the copy it took. It adds
    what the next start applies when that differs from this start. The app rules (`apps`, #19,
    [ADR 0007](adr/0007-the-gui-switches-profiles-for-applications.md)) are in the core too: the
    user's `app-rules.toml` beside the profile folder, strict and schema-versioned, pairs an
    executable's file name with a profile name; renaming a profile carries its rules along, and
    deleting it names them and removes them. Every 2 s the core compares the running
    executables with the rules and switches with the same `ApplyProfile` a click sends, never
    with `allow_unverified`: to the most recent matched launch's profile, and back to what the
    service reported before the first switch once none is left (the installed startup profile's
    own copy when that was it, which Users may read; stock when it can't be found). That copy is
    the one file of the service's the GUI reads. Before switching, the core reads status
    and then checks which applications still run. Rejection, invalid policy and a tripped
    guard pause switching. A disconnect, changed policy or tripped guard discards the
    restoration. For the interrupted launch, the core remembers the rule, GPU IDs and
    connection so it can recognize an unchanged profile or a manual override by another
    client on the same connection. A reconnect reevaluates the running applications.
    A fresh launch uses the saved profile even if the startup profile shares its name.
    The core tracks exits even while switching is off. Turning switching off,
    an unreadable rules file and shutdown can restore only a switch that still holds.
    Each automatic reset needs fresh status. A lost write reply holds switching until
    the matched applications have exited ([ADR 0013](adr/0013-never-replay-writes-after-reconnect.md)).
    Tests drive the core against the real `Service` on simulated
    GPUs over in-memory streams served by `serve_connection`, with a temporary profile folder and
    a fake per-OS module.
  - **The per-OS module** (`platform`'s `Platform` trait; `windows` on Windows), everything
    that differs by OS: running a command as an administrator and waiting for its exit code
    (UAC, `ShellExecuteEx` with `runas`, waited on for up to 5 minutes), the per-user autostart
    entry (the `SpeedOfLight` value under `HKCU\...\CurrentVersion\Run`, holding
    `"<sol-gui.exe>" --background`, read as on only when it starts this copy of the GUI), the
    profile folder, where the installed and the bundled `sol-service.exe` are, the running
    executables (a `CreateToolhelp32Snapshot` process snapshot, which needs no rights) and the
    installed startup profile's text. The GUI never runs elevated. The three actions that need an
    administrator are each one `sol-service` command, which the core queues and the shell runs
    off the core's lock so the poll goes on while the prompt is open, one at a time:
    - *Use at startup* runs the installed, administrator-only copy
      (`%ProgramFiles%\SpeedOfLight\sol-service.exe`) with `set-startup-profile <full path>`,
      after a warning if the policy caps would block part of the profile or a rejected
      service config would block the whole profile. Missing or malformed policy prevents
      starting this action.
    - *Clear startup profile* runs the same copy with `set-startup-profile --clear`;
    - *Install the service*, offered only while the service isn't installed, runs `install` of
      the `sol-service.exe` beside the GUI (`--install-simulate N`, a development flag, adds
      `--simulate N`).

    Each ends in a notice saying what changed, or that nothing did and the command to run in
    an elevated terminal to see why. This is the one way the GUI changes the service other than
    the protocol, and each command does exactly what it does from an elevated terminal (#23).
  - **The Windows connector** (`pipe`), which opens the pipe and, when nothing answers, asks
    the Service Control Manager whether the service is missing, stopped, starting or stopping.
    A custom `--pipe` is a console session's, so it is never looked up. A pipe served by an
    impostor is named by its process and account, with nothing it says shown. A service that answers
    the handshake with another protocol version gets nothing else. In every unreachable state
    the GUI shows what is wrong and the exact fix, shows no GPU, and disables its controls.
  - **The shell** (`main.rs`) shows policy and crash guard warnings in the tray tooltip and
    on the menu's *Open Speed of Light* command. The tooltip gives policy warnings priority
    over the app rules' status, followed by GPU temperatures and fan modes as space permits.
    The menu also offers *Apply profile* with each saved profile, *Return to stock* for every GPU,
    *Automatic switching* and *Quit*. Quit asks first while a draft is unsaved and tries to
    switch back before exiting, waiting at most 2 s. The shell handles single-instance handover
    and one window, which `--background` (autostart's flag) leaves closed at start.
    The window reads `view`, `tuning` and `history`. Commands such as `apply`, `reset`, `save`
    and `answer` call the corresponding core methods and return the panel's new view.
    The shell polls `Status` once a second from start to quit, even with the window closed,
    and has the core check the app rules every 2 s. Each poll goes into the core's history
    (`history`): the last hour of every
    GPU's readings, one slot per poll on a clock that only moves forward, in memory only, with a
    missing reading, a failed read or an unreachable poll kept as a gap. The window reads the
    latest views from the shell, so its polling never waits on the pipe. Closing the window
    destroys its webview and the GUI stays in the tray; a second launch opens the first
    instance's window. A Blocked result's hardware-report button opens one fixed address in the
    user's browser.
  - **The frontend** (`crates/sol-gui/ui/`): plain HTML, CSS and JavaScript web components with
    no build step, embedded at compile time ([ADR 0005](adr/0005-the-gui-frontend-has-no-build-step.md)).
    It only presents. Its one stylesheet takes the brand kit's colours as tokens, light or dark
    with the system, and forced colours replace each token with a system colour; the kit's icons
    are SVG symbols in `ui/index.html`, always beside their text. It announces policy and
    crash guard warnings even on the first poll, then status changes and apply results,
    never the readings. It has four screens, Dashboard, History (`ui/history.js`, the selected GPU's
    last hour as graphs drawn with uPlot, vendored in `ui/vendor/`, with each line's summary in
    words for a screen reader), Tuning and Profiles (`ui/profiles.js`, with the *App rules*
    section), under a header that holds the GPU picker, Return fans to firmware
    (`SetFan` with `Auto` for that GPU) and Return to stock on all of them, with
    the core's notice line (an administrator prompt waited on, what came of it, or why a tray
    action didn't happen) above each; the core's questions are a modal dialog. The Tuning
    screen's fan-curve editor is a hand-written SVG (`ui/fan.js`). A redraw that removes or
    hides the focused control moves the focus to the nearest one still shown: each command and
    refresh in `ui/app.js` notes where the focus was before it (`focusTrail`) and puts it back
    after (`restoreFocus` in `ui/components.js`), and the dialog does the same for what opened
    it. A screen's own code handles only where that nearest control would be wrong, such as a
    row rebuilt in place or a renamed profile.
- Closing the GUI doesn't stop fan curves. Closed to the tray, it uses no GPU and little memory
  while you play ([ADR 0004](adr/0004-the-gui-is-tauri.md)).

## Data flow for an apply

1. The CLI and GUI check the [write policy](#state) on the current connection before
   sending `ApplyProfile { profile, allow_unverified }`. The service independently refuses
   the request if it rejected its config.
2. `tuner::plan` resolves the profile against the device's `Capabilities` and the user's
   `SafetyPolicy` (the service config's policy caps). Out-of-range items are `Rejected`. It's
   pure, so nothing is written.
3. `Service::apply` arms the crash guard if power or clocks are involved.
4. `tuner::execute_with_loss` checks each action against the compat matrix (`Blocked`, with a `cause` of
   `unverified` or `broken`, if it fails),
   writes it, and reads it back (`Applied`, `NotEnforced`, or `Failed`). Handing the fans back
   to firmware skips the matrix check and has no target to read back.
5. If the plan completes without GPU loss, an allowed fan curve becomes a `FanController`
   run by `Service::tick`.
6. The client gets one `ApplyReport` per device. On GPU loss during apply or reset, the
   report keeps earlier results and ends with the interrupted action marked `Failed`.
   The service continues with the other selected GPUs.

`Service::gpu_loss` retains the first loss stage for each device handle in memory. A read
can fail during capability discovery or polling. A write can fail in the driver, or the
driver can accept it and the GPU disappear during verification. In that last case the
effect is unknown. The service never repeats that write automatically. See the
[fan handback rules](safety.md#fans) for how the control loop responds.

## Single-GPU snapshots

In `sol-core`, `recording::Snapshot::capture` observes one backend discovery and reads device
information, capabilities and telemetry once from the single GPU it finds. The snapshot has its
own JSON schema, separate from IPC and `sol doctor` reports. It implements `Backend` for
[replay in tests](testing.md#single-gpu-snapshot-replay). Its device rejects writes.

## Ordered replay

`recording::replay` serves a `Script` of discovery outcomes and each GPU's operations through
`Backend` and `GpuDevice`, for tests only. It has no state model: every answer is a recorded
result, or a synthetic one a test added explicitly. Each GPU's calls must come in the recorded
order, though a test may leave out device reads it never makes (never a write), and replay keeps
a virtual clock from the recorded starts and durations
([ADR 0008](adr/0008-replay-recorded-gpu-operations.md),
[testing](testing.md#ordered-replay)).

## Timed recordings

`sol record` opens the same runtimes as the service. `TimedCapture` in `sol-core` measures
initialisation separately from discovery and gives each GPU a recording-local identity.
The CLI schedules polls, answering each with `Due::Sample`, `Due::Complete` or
`Due::Interrupted`, and `TimedCapture::write_segment` writes complete samples into one
segment at a time, at most 32 MiB each. A sample that doesn't fit is kept for the next segment,
and the segment ends `rotated`; one that wouldn't fit the next segment either stops capture with
`size_limit`. A capture asked to stop early (`sol record` at Ctrl+C or Ctrl+Break) ends its
segment `interrupted`, which nothing may follow. Every segment keeps room for its longest
ending, so one that ends early never passes its limit. `sol record` samples for `--duration`
seconds, or with `--continuous` until it is stopped. For simulated fixtures only, the CLI can
instead count samples without waiting between polls. Both schedules honor stop requests.
It writes each segment as its partial file,
the segment's name with `.partial` added (`x.json.partial`), synced after the header and after
each sample, before the next poll is read, so a crash of `sol` or of the system leaves every
sample written by then. A finished segment is renamed, without replacing anything, to `x.json`,
`x.2.json` and so on, and `sol record` refuses to start while any file is named as one of the
recording's segments or their partial files. With `--max-storage-mib`, a storage budget that
must hold two full segments, it deletes this capture's oldest completed segments before each new
one until the rest and one full segment fit, and
`TimedCapture::set_retention` records the budget and how many segments were discarded in that
segment's header. The CLI keeps the range of completed segment numbers and prints their
names one at a time in the suggested validation command. Errors name the first and last
retained files. Only rolling retention needs a queue of sizes, one per retained segment,
and a running byte count. A failed write, publish or delete is reported as a storage failure, apart from
a capture failure, and keeps the completed segments. A failed write or capture, like a second
Ctrl+C, leaves the segment being written as its partial file (one that holds nothing is removed),
and a finished segment that can't be published stays whole as its partial file; the error names
it, with the command that recovers it or, for a finished one, checks it. The CLI reaches the
files through a `Storage` trait (`create`, `publish`, `abandon`, `discard` and `name`), so its
loop is tested over memory. A segment has a `recording_id` shared by the whole capture
(`RecordingId`, drawn afresh for each one), its `segment` number, the `previous_sha256` of the
segment before it, `retention` when capture keeps to a storage budget, and `backends`, observed
in segment 1 and copied into each later segment with `context` marked `inherited`. Then come the
`samples` array, a `stop` reason and a `sha256` checksum. Each sample is one poll: its `readings`
of every GPU discovered, and any `rediscoveries` run at that poll.
Timings in every segment run from the capture's one origin, on the clock `TimedCapture` is given
(`with_clock`; a monotonic one by default). The checksum covers the segment's compact JSON
without that field, so it survives reformatting. The writer and `recording::Recording`, the
reader, share the wire types in `v1` and compute the checksum in the same way.

A GPU stays in every sample once discovered, its reads recording `lost` while it is gone. A loss
starts a backoff on its backend: discovery runs again at the first poll 2, 4, 8 and 16 s and then
every 30 s after the last try, starting again from 2 s at each new loss, until none of that
backend's GPUs is lost. `TimedCapture` knows a GPU discovery lists again by the driver's
identifier, held only in memory, so one that comes back is read through its new handle under its
old pseudonym, with its info and capabilities read again (`refreshed`). A GPU it didn't list when
the backend opened is recorded the same way, under a pseudonym of its own, but never sampled.

`Recording::from_json` treats the file as untrusted. It checks the size and schema before
parsing everything, and refuses a form a release before v0.19 wrote (`retention` and the
`interrupted` and `recovered` stops are additions, so a v0.19 segment still validates), then the
checksum, what the segment says about its place, references, timings, and the redaction allowlists
`TimedCapture` applies. A segment's `retention` must name a budget above zero, and say no more
segments were discarded than came before it. A discovery run again must name a backend that
discovered, list each GPU once, list only its own backend's GPUs or ones it reads again, and read
again only what it lists, never a GPU another backend found; what it reads again passes the same
redaction checks. Problems name a line and column, a sample or a GPU (one read again as
`sample k, refreshed GPU j`), never the file's text.

`recording::Sequence` checks several segments as one recording: one identifier and one
discovery, consecutive numbers, each following one that rotated, linked to its checksum and
starting after it ended, and, under rolling retention, the same budget in every segment and a
discard count that never goes back. `Summary::whole` says whether it holds the whole run (not
when it misses segment 1 or ends in a rotation or a recovered segment), and
`Summary::discarded_prefix` whether the segments missing before the first one held were discarded
by rolling retention, as the last one held says, rather than simply not given. A `Sequence` holds
every segment. For a long run, `Recording::link` keeps what a segment says about its place
without its samples, `Sequence::order` checks the links together, with the same problems, and
returns the segment order, and a `Summarizer` summarises the segments added one at a time in that
order, keeping counts rather than samples. `Recording::scripts` and `Sequence::scripts` turn a
segment or a sequence into a replay `Script` per backend that discovered; a later segment's
inherited discovery and capabilities are replayed only as context. Each discovery run again
replays as a discovery call listing its GPUs, followed by the capabilities read again, and a GPU
it lists first joins the script; replayed info stays as first discovered. `sol recording
inspect` and `validate` print a `Summary` or its problems, for one segment or several; the
summary counts each backend's runs of discovery again and how many failed, and `inspect` prints
the storage budget and how many segments it discarded.
Given several files, they read them twice, holding one at a time: each is checked for its link,
then they are read again in order to be summarised, and a file that changed between the reads is
refused. The single-GPU `Snapshot` reader only accepts the single
observation format above.

`sol recording extract` uses the same checks and passes the ordered segments to
`recording::Extractor` one at a time. It keeps whole polls whose first call starts at or after
`--from` and before `--to` on the original clock. Replay treats discovery and the latest
capabilities available for each sampled GPU before the interval as optional context, even when
the clock gives discovery and the first poll the same start time.

The fixture keeps the source recording ID, GPU pseudonyms and the last supplied segment's stop
reason and retention counts. Its checksum covers the selection, including the elapsed bounds
and the checksum of the last supplied segment. The CLI validates the result as one segment
before publishing it to a new file. A selection must contain a poll and stands alone.
`inspect` and `validate` show its interval and source segment numbers. `Summary::whole` is
always false for a selection.

`Recording::recover` turns a partial file back into a segment. `TimedCapture::write_segment`
flushes after the header and after each sample, so a partial file is the header, then complete
samples, the last perhaps cut short. Recovery treats it as untrusted too: it refuses a file over
the segment limit, a header cut short or failing its checks, and a segment that was finished (one
that validates needs no recovering, and one that doesn't is never sealed again). It reads the
complete samples after the header and stops at what follows them: nothing (`Rest::Nothing`), a
sample or ending cut short, or the zeros a system crash can leave (`Rest::Torn`), or bytes no
stop leaves (`Rest::Damaged`), copying nothing after them. It keeps the longest run of samples
that passes every check `from_json` makes (`Rest::Refused` holds the problems of the first one
left out), and seals it as a new segment with the partial file's identifier, number, link and
retention, the stop `recovered` and its own checksum. Nothing may follow a `recovered` segment.
`sol recording recover` reads the partial file as `inspect` reads a segment, writes the
recovered one to a new file through a temporary file in its folder without replacing anything,
leaves the partial file untouched, and says what was left out.

## Selftest recordings

`sol selftest --write --record <path>` records every call the selftest makes to the GPU under
test: each read, each change with its exact arguments, what the driver returned and how long it
took, and each restore. The selftest's calls pass through `selftest::Observed` in `sol-cli`,
which hands each one to a `recording::SelftestRecorder` in `sol-core`. When it starts, the
recorder redacts the GPU's details as `sol record` does; it drops driver messages from each call
as it arrives, and holds the calls in memory, at most `SELFTEST_CALLS` (1,000) of them, many
times what a selftest makes. Recording observes the calls and makes none: a full recorder records
no more, and the calls go ahead regardless.

The selftest reserves its destination before its first change: the name must be new, and a
temporary `.sol-selftest-*` file beside it holds the place. When the selftest ends, finished,
cancelled, or stopped before its first step by a read that failed, `SelftestRecorder::finish`
seals the calls into one pretty-printed schema-1 document, `"kind": "selftest"` (the `v1`
`Selftest` type), with the GPU, the `operations`, a `stop` of `complete`, `interrupted`,
`size_limit` or `aborted`, and a `sha256` over the rest, as a segment's is. The CLI writes it to
the temporary file, syncs it and names it without replacing anything; a file that took the name
meanwhile leaves the recording under its temporary name, which stderr gives. It is written once,
not flushed as it goes, so a crash of `sol` loses it and can leave the empty temporary file
([ADR 0009](adr/0009-recordings-are-shareable-diagnostics.md#selftest-recordings)). A
recording that can't be saved changes nothing the selftest does or reports: every restore still
runs, the reason goes to stderr, and `sol selftest` exits 3, unless a step failed or the settings
aren't known to be back (2); 3 outranks a cancel (130).

`recording::SelftestRecording::from_json` checks a selftest recording as untrusted, with the same
size limit, checksum, redaction and timing checks as a segment, plus the call cap, and
`SelftestRecording::script` replays it as one GPU found at once followed by every recorded call.
`recording::is_selftest` tells the two kinds apart: `sol recording inspect` and `validate` read a
single selftest recording through it, and `Recording::from_json`, the timed reader, refuses one,
so a selftest recording is never taken for a segment.

## Why Rust

- The service runs elevated and parses input from other processes. Memory safety matters there.
- Backend FFI is small and isolated (`sol-nvidia` uses `nvml-wrapper`, Win32 calls live in
  `sol-ipc::pipe`, `sol-service::conflicts`, `sol-service::trust` and `sol-service::winsvc`, plus
  `sol-gui::windows`, the GUI's per-OS module, and the message box `sol-gui` shows when it can't
  start).
- `Service` has no I/O of its own, so the whole control loop runs deterministically in tests
  against `SimulatedGpu`, with simulated time.

## Why JSON lines over a named pipe

Language-neutral and debuggable. A client can be written in anything without linking Rust code,
and third-party integrations get a stable, documented protocol. A client that opens the pipe
itself must first check who owns it, as `sol-ipc` does
([ADR 0006](adr/0006-clients-trust-only-an-admin-owned-pipe.md)). The GUI is a Tauri app
([ADR 0004](adr/0004-the-gui-is-tauri.md)): its Rust side uses `sol-ipc`'s client, but only the
same documented protocol. Its three administrator actions run `sol-service` commands instead,
through the per-OS module, never the protocol. The one file of the service's it reads is the
installed startup profile's copy, so the app rules can go back to it
([ADR 0007](adr/0007-the-gui-switches-profiles-for-applications.md)).
After checking the pipe owner, the CLI and GUI require a `Hello` reply matching
`PROTOCOL_VERSION` before sending any other request. This includes the first poll
of `sol watch`.

## State

`%ProgramData%\SpeedOfLight\` holds `crash-guard.json`, the logs (`logs\`, daily files, seven
kept) and, when they are installed, `config.toml` (the service config) and
`startup-profile.toml`.

- `install` and `set-startup-profile` set the folder's owner to Administrators and give it a
  protected ACL: SYSTEM and Administrators full control, Users read. `C:\ProgramData` lets any
  user create folders, so this is done even when the folder already exists.
- The service config and the startup profile are copies `install` takes (`--config`,
  `--startup-profile`), checked first so a bad file changes nothing. Editing an original changes
  nothing until `install` runs again or, for the startup profile, until
  `sol-service set-startup-profile <file>` (or `--clear`) replaces it. Both stage it through
  `startup_profile`: `check` reads, parses and validates the file before anything changes, and
  `Staging::store` takes the folder back, writes or removes the copy, and locks the folder down
  again. Staging applies nothing: the service applies the copy when it starts, which `install`
  does at once and `set-startup-profile` leaves to the next restart or boot. While it runs, it
  reads the copy again only to answer `status` with what the next start applies
  (`next_startup_profile`). The service won't apply a startup profile a non-administrator could
  change, and reports such a copy as `rejected` for the next start too.
- The service reads its config once, at start. A missing one means the defaults, with no policy
  caps. One that is untrusted, unreadable or invalid doesn't stop the service: it runs and
  monitors, but refuses every write except a return to stock, and each GPU's notices say why
  (ADR 0003). The service log keeps the diagnostic. Clients get a fixed explanation for
  the rejection category, including when the startup profile is skipped.
- The CLI and GUI use `StatusPolicy::summary` in `sol-ipc` for the same two lines of
  effective settings. The GUI remembers the last rejection cause separately from the
  connection. Only a valid healthy policy clears it. This history grants no permission.
- `Service::write_policy` reports the startup settings even before device discovery. It
  distinguishes defaults, an installed copy, a console file and a rejected copy. It records
  an explicit `--allow-unverified` independently of the file's value. Rejection makes caps
  unavailable in this snapshot.
- Protocol 6 requires two sibling fields in every status, even with no GPUs
  ([ADR 0012](adr/0012-distinguish-unavailable-policy-caps.md)).
  - `policy_caps` contains `max_power_percent` (percent of stock), `max_core_offset_mhz`
    and `max_memory_offset_mhz` (absolute limits in MHz). Every key is required.
    A null limit is uncapped. Power caps must be finite and positive. Offset caps
    must be nonnegative integers. Zero MHz allows only the stock offset.
  - `write_policy.origin` is `defaults`, `installed`, `console` or `rejected`.
    `overrides` is an explicit array, empty or containing `allow_unverified` once.
    A healthy `unverified` rule is `allowed_by_default` or `requires_opt_in`.
    Only `defaults` and `console` can carry the override, which always means
    `allowed_by_default`. With `defaults`, all limits are null and the rule is
    `requires_opt_in` unless overridden. A healthy policy omits `rejection`.
  - Only a rejected config sends `policy_caps: null`, `unverified: "blocked"` and
    a `write_policy.rejection` object. Its `cause` and fixed `reason` must match
    (`untrusted` / “the file could not be trusted”, `unreadable` / “the file could
    not be read”, `invalid` / “the settings are invalid”). Overrides are empty.
  - Invalid policy disables tuning while independently decoded monitoring remains
    usable. The CLI checks status on the same connection before tuning. The GUI
    uses the latest status on its connection. Reset and fan-auto need no tuning permission.
- The installed service's command line holds only `service` and, for a test install, the
  simulate flags.
- In a console, `run --config <file>` and `run --startup-profile <file>` read the named files
  directly, and `run`'s setting flags win over the config.
