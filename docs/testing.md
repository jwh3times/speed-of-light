# Testing

The bet this project makes is that disciplined testing is how a community tool beats an
established one. One person can't own every combination of GPU × VBIOS × driver × laptop and
desktop, so the strategy is layered. Each layer catches what the one below can't.

## Layer 1: unit and property tests (hermetic, every PR)

`cargo test --workspace`. No GPU, no network, no admin rights.

- `sol-core`: fan curve math and controller (including `proptest` properties), profile parsing,
  the compat matrix, the tuner's plan/gate/verify logic, the crash guard, simulator physics,
  [single-GPU snapshot replay](#single-gpu-snapshot-replay), [timed capture](#timed-capture),
  [recovering a segment](#recovering-a-segment), [ordered replay](#ordered-replay) and the
  [regression fixtures](#regression-fixtures), which `sol-service` replays through the service
  too.
- `sol-ipc`: protocol round trips, a pinned wire format, rejection of missing or contradictory
  policy fields while retaining monitoring data, framing (malformed and oversized
  input), and a real named-pipe round trip including the anti-squatting check. Server identity
  (ADR 0006): who may own the pipe on the default and on a custom pipe, the impostor message,
  a real pipe the test's own account owns refused as the default pipe with nothing reaching it
  and trusted as a custom one, identification-only QoS read back from an impersonating server,
  and the owner an elevated server sets. The impostor tests set their pipe's owner to the test's
  own account, so they pass elevated (as in CI) and unelevated.
- `sol-nvidia`: error and throttle-reason mapping.
- `sol-service`: the Windows service's registration (account, start type, recovery actions, a
  command line holding only the simulation, and uninstall reading simulated registrations from
  this version and earlier ones), the service config (strict parsing, ranges and defaults, and
  loading a missing, inaccessible, invalid or untrusted file), the console's flags winning over the config,
  which backend states are retried, the rule behind `run`'s refusal while the installed service
  owns the GPUs, the startup-profile trust check against real ACLs on temporary files, and
  staging a startup profile in a temporary state folder (a good file stored where only
  administrators can change it, a missing or invalid one changing nothing, clearing).
- `sol-cli` runs the real `sol` binary against a scripted local pipe in `tests/handshake.rs`.
  A mismatched, refused or unexpected handshake gets no further request, even from
  `sol watch`. With a matching reply, the tests compare JSON status and watch telemetry
  with a simulated GPU's readings. They check policy summaries without devices, recovery
  commands and the exit codes for rejected configurations and malformed policy.
- Other `sol-cli` binary tests cover what it prints when nothing serves the pipe (an
  unserved pipe name), that its text output through a pipe is UTF-8, and `sol selftest` on a
  simulated GPU: refused without `--write`, and a finished run's report and matrix entries, in
  text and `--json` (`tests/selftest.rs`). With `--record`, it is refused without `--write` and
  for a file that already exists, before any change and writing nothing, and a recorded run
  prints what an unrecorded one does and leaves one recording that `sol recording validate` and
  `inspect` read. Unit tests in `selftest/tests.rs` run the selftest's steps on simulated GPUs
  for the [Selftest](safety.md#selftest) invariants: a cancel waiting for the step under way to
  restore, an observer that fails or panics changing no result, and what a cancelled, failed or
  unreadable run reports and exits with. They also record runs and replay the recordings
  ([selftest recordings](#selftest-recordings)). Unit tests in
  `format.rs` pin the text `sol status` prints for the startup profile, what the next start
  applies once that changed, and the policy caps; unit tests in `main.rs` pin what it says when
  it refuses an impostor or couldn't check who serves the pipe, neither of them "can't reach the
  service".

### Single-GPU snapshot replay

Run `cargo test --locked -p sol-core --test recording` to exercise the recording API without a
vendor runtime. The tests capture one simulated GPU, round-trip the snapshot through JSON and
read it through the `Backend` interface. After the simulated load changes, replay still reports
the original 75% utilisation and the missing temperature stays missing. A test backend counts
calls and supplies errors containing private text to check that only their categories survive.

Use trusted fixtures here. The snapshot reader checks schema 1 and the single-device count,
but does not validate the size, timings or redaction of an imported file. Repeated reads return
the same snapshot. [Ordered replay](#ordered-replay) serves recorded operations, writes
included, and [ADR 0009](adr/0009-recordings-are-shareable-diagnostics.md) describes the broader
design for multi-segment capture.

### Recording acceptance

Run the following on Windows with no GPU or service. The selftests here use simulated
devices only. These checks run in the workspace suite.

```powershell
cargo test --locked -p sol-cli --test record --test recording --test selftest
cargo test --locked -p sol-cli --bin sol
cargo test --locked -p sol-core --test segments --test rediscovery --test recovery --test selftest_recording --test replay --test regressions
cargo test --locked -p sol-service --test regressions
```

In `sol-cli/tests/recording.rs`, `a_contributor_capture_exposes_an_ignored_power_limit_in_replay`
runs the CLI from simulated capture through extraction, validation and inspection. A test-only
synthetic response accepts 250 W and takes an hour of virtual time. The tuner must report
`NotEnforced` when the recorded read-back still says 320 W. Replay consumes every poll.
`a_recovered_clip_keeps_rediscovery_private_and_the_missing_end_visible` tears the final
poll after a GPU disappears and returns. The partial, recovered file and clip must keep
identifiers and driver text private. Only the healthy GPU has all eight successful reads.
The clip still reports recovery. The same suite checks a retained suffix. The selftest
suites separately check authorisation, redaction, cancellation, restoration and replay.

For real hardware, track the [read-only NVIDIA check](https://github.com/jwh3times/speed-of-light/issues/188)
separately from the [explicitly authorised selftest capture](https://github.com/jwh3times/speed-of-light/issues/184).
Neither is a prerequisite for the simulated workflow. See [regression fixtures](#regression-fixtures)
for provenance and the limits on compatibility evidence.

### Simulated frame monitoring

On Windows, run `cargo run --locked -p sol-gui --example frames` for the development
Dashboard with one simulated GPU. Append `-- --no-gpu` to exercise the same controls with
no devices. The example uses the GUI tests' fake platform and in-memory connector.
Only the example's per-executable targeting choices persist, in
`%LOCALAPPDATA%\SpeedOfLight-frames-example\targeting.toml`. No desktop activity is read.
Start with **Default** for each executable. If a preference warning appears, changes
apply only to this session.
Run `cargo test --locked -p sol-gui --test frames` for the deterministic checks.

1. On the Dashboard, press Right on its tab, then Tab and Space to enable simulated
   frames. Check the tray checkbox agrees. Choose Orbit.exe PID 258 under **Foreground**.
   Automatic targeting waits for two consecutive 250 ms samples of frame activity.
   Expect 125 displayed FPS, 8 ms and 62.50 application FPS. Both lows reach 125 FPS
   after eight seconds.
2. Choose **No game in focus**. Both screens should show a gap and the same fixed
   last measurement time. Try Launcher, Desktop, Puzzle, Sprint and Splash. None should take
   over by default. Refocus Orbit and check that lows start fresh. Close to the tray
   and reopen from **Open simulation**. Time should have advanced.
3. Under **Running instance**, choose Orbit PID 259 and **Always exclude**. Both
   Orbit instances should be excluded. Choose **Lock instance**. PID 259 should
   keep updating with PID 258 in front. **Restart instance** should release the
   lock and leave automatic targeting waiting. Restore **Default** and check PID 258
   resumes. Focus PID 259 and check it appears as run 2.
4. Select Puzzle in both lists and set **Always include**. Check automatic selection,
   lock Orbit, then **Return to automatic** and check Puzzle resumes. Quit from the
   tray and relaunch the example. Monitoring should be off. Enable it, select Puzzle
   under **Running instance** and check **Always include** persisted. Restore Puzzle
   to **Default** and focus Orbit again.
5. Lose frames and watch automatic recovery. Exhaust retries, wait 36 simulated seconds
   and choose **Retry**. Try **Missing component** and follow the recovery message.
6. Disable from the tray. The summary disappears and readings clear. Quit from the
   tray. Repeat with contrast themes and Narrator using the
   [GUI accessibility pass](#gui-accessibility-pass-manual-gui-5) below.
   The ordinary `sol-gui` has no Frames screen or simulation checkbox.

#### Inspect a simulated hitch

Enable monitoring with **No game in focus**. Choose Puzzle under **Running instance**
and **Lock instance**.
Puzzle skips displays between 960 and 1080 ms. After two seconds, use **Worst frame**
in **Last minute** to find the 120 ms interval. Use **Previous sample** and
**Next sample** to inspect individual intervals, or use the arrow keys on
**Inspect time** to move across the plot. Times on this graph start when monitoring
is enabled. Live readings use the capture clock. Inspecting a sample pins the graph
to that session while the live readings continue to update.

Switch to **Last hour** and choose **Worst frame** again. Each second includes
intervals ending in that second, even when a stall began in the previous one.
Bars show the peak in each column, with a tick for the corresponding second's mean.
After a minute, the hitch leaves the detail view but remains in the hourly view.
Restart Puzzle and lock the new run. Check the completed session separately with
**Older session** and **Newer session**. **Follow live** returns to the latest readings.

Lock Sprint (1,000 FPS). Once **Active**, choose **Delay reader**. After about five
seconds, **Inspect gaps** should report **Reader loss**. The reader fell behind
its 4,096-interval queue. The GUI drains the remaining intervals in batches of up
to 256. Try **Lose frames** to see a capture
interruption. Repeat **Inspect gaps** to cycle through breaks, marked × on the
graph. Check that Narrator reads the selected time and gap reason and that the
marks remain visible in a contrast theme. The example keeps history in memory
while closed to the tray. Turning off monitoring or quitting clears it.

#### Offline service walkthrough

Run `cargo run --locked -p sol-service --example frame_sim` for an offline
walkthrough. The example starts a transport-free service with no GPU devices.
It never starts ETW or installs anything. The normal service and CLI have no
frame simulator command.

The client starts disabled, selects the scripted Rally instance, then reports
every 250 ms of virtual time. The first two displayed intervals are 8 ms each
(125 FPS), including a generated frame. The two game renders are 16 ms apart,
so [application FPS](../GLOSSARY.md#frame-monitoring) is 62.50. An undisplayed
submission and another swap chain contribute nothing. At 1,250 ms the source confirms a full second
without change. Look for zero FPS and unavailable frame time. Silence at
1,500 ms leaves both unavailable. The next change completes a 1,734 ms stall.
A scripted primary switch clears the baseline. Lost evidence interrupts the
run and the client stops monitoring that instance.

Rally #2 shows how the lows use complete displayed intervals ending in the
last 60 seconds. A stall counts in full until its end is 60 seconds old.
The 1% low requires 100 intervals and the 0.1% low requires 1,000. For each
low, round the fraction of the interval count up, take exactly that many
of the longest intervals even at a tie, then divide 1,000 by their mean
duration in milliseconds. Each missing reading has its own reason.

At 15,250 ms, look for 1,500 intervals and lows of 65.22 and 20.00 FPS.
The slowest 15 intervals total 230 ms. The slowest two last 20 and 80 ms,
averaging 50 ms. The repeat at 15,255 ms adds no interval. The next change
has an unknown frame type, so the displayed readings continue while
application FPS becomes unavailable. At 16,750 ms the last unknown change
has left the one-second window and two fresh renders give 4.00 FPS.

Next the example uses `Hub::supervise` to reopen a scripted source while
clients remain subscribed. A collector exit at the first report schedules
retries at 1,250, 6,250 and 36,250 ms (successive waits of 1, 5 and 30 seconds).
After three failures the example selects manual retry. Look for a fresh
20 ms interval at 50 FPS, then a simulated service restart and an immediate
remedy when the next attempt reports a permanent error.

The feed simulator treats a full second without any observation as a silent
collector. This is a scripted timeout for the example. A long frame can span
many seconds if the script provides continuing health evidence. A dropped
submission alone neither completes a frame nor proves zero FPS. Supervised
feeds discard pending intervals at a break and signal the gap before returning
fresh intervals. Their timestamps stay relative to the original subscription.
A new process lifetime or a change of owner or session revokes the subscription.

The initial single-target script supplies confirmed primary selections and timestamps relative to
start. It must signal loss explicitly. More than 1,024 observations in one
report interrupt the simulation, including ignored submissions. This bounds
work per report. Between reports, the simulator keeps up to 240 quarter-second
batches of display changes and four of identified renders, each with one
earlier timestamp to complete the first interval across the window boundary.
Run `cargo test --locked -p sol-service --test frame_sim`
to check the client and service with controlled inputs.

The example then runs two clients on one synthetic process. The locked reader
keeps collecting while the automatic reader pauses. After resume, its first
complete interval runs from 600 to 700 ms. The pairs in the output are start
and end times in nanoseconds since the shared source started.

The harness supplies trusted synthetic users, sessions and process lifetimes.
Readers can share a [frame target](../GLOSSARY.md#frame-monitoring) only
when their user and session match its owner's. Reusing a process ID
invalidates the old readers. Up to four targets can run at once. A target
waiting for an automatic retry keeps its slot. A manual retry needs a free slot.

Each reader retains up to 4,096 intervals and reads at most 256 per JSON line.
Each line includes the latest reading or a gap, the next retry time if set
and the number of intervals evicted since the last read. Pausing discards
pending samples but preserves that count. With the basic `Hub::launch`
source, an interruption discards the incomplete tick and marks the feed
interrupted. A new subscription starts fresh while the old reader can
still drain earlier intervals. Cancelling or dropping the last client
releases the source and cancels any pending retry. These controls exist
only in the example.

#### Integrated simulation and cooling isolation

For [#261](https://github.com/jwh3times/speed-of-light/issues/261), run the following
from the repository root in PowerShell. The first three commands use virtual time.
The last repeats the control comparison at wall-clock speed.
It fails if either run misses a deadline. Use an otherwise idle machine for timing.

```powershell
cargo test --locked -p sol-service --test frame_sim
cargo test --locked -p sol-gui --test frames
cargo test --locked -p sol-gui --test frame_isolation
$env:SOL_FRAME_PACED = '1'
try {
    cargo test --locked -p sol-gui --test frame_isolation -- --nocapture --test-threads=1
} finally {
    Remove-Item Env:SOL_FRAME_PACED
}
```

Observed on Windows x64 build 26300, debug builds based on v0.24.44. The test uses
the example's monitor and feed clients on a worker thread. A separate GUI core
polls the simulated service over in-memory IPC every second. The harness steps a
loaded simulated GPU and ticks the service every 250 ms, following the
`frame_deadlines` trial. The example window itself advances the GPU once a second.
The virtual run pairs every control tick with its frame tick. The paced run lets
both clocks run independently. Both runs check that the last full burst and the
onset of repeated source failure occur during the control trial.

| Simulated gate | Result | Evidence |
| --- | --- | --- |
| Cooling and status | Pass | All 12 Dashboard device snapshots matched the monitoring-off run. A second trial held a collector inside its iterator until tuning, polling and shutdown completed. |
| Safeguards | Pass | Applied a curve and verified core offsets of +60, +65 and +70 MHz in seconds 0, 5 and 10. Missing temperature at seconds 2–4 showed as `n/a`. Failed fan writes at 7–9 after a jump to 74 °C also returned control to firmware. Checked handback after each fault and shutdown. |
| Deadlines | Pass | Two paced pairs of 48 releases per run. Worst scheduled release to tick completion was 114.7 ms off and 27.5 ms on during a concurrent build, then 16.6 ms off and 17.0 ms on after the build. Zero misses against 250 ms in all four runs, including wake-up delay. |
| Target isolation | Pass | Sprint and three 1,000 FPS streams with distinct nanosecond phases ran together. The fifth target was refused. Other users, sessions, unknown callers and the previous process lifetime were denied. |
| Backpressure and bounds | Pass | In five seconds Sprint retained 5,000 intervals in the GUI. A stalled reader reported 904 lost once and drained 16 pages of 256. The largest fast-reader JSON line was 6,395 bytes. The separate delayed-reader test checked 60,000 samples after detail expiry. |
| Recovery and cleanup | Pass | Lost the source on tick 21, recovered, then exhausted retries starting at tick 28. After tick 48 the remaining retries ran in virtual time. Fresh Sprint pages ended at 6.50 s after recovery, 43.25 s after manual retry and 44.50 s after service restart. Each contained the expected 250 timestamp pairs. After cancellation and disable the counted sources stopped, all four slots were reusable and shutdown revoked all readers. |
| Panel delivery | Pass in simulation | 48 paced panels in 12.033 s during the build and 12.006 s afterwards. Maximum gaps including startup were 326.3 and 251.4 ms respectively. Worst scheduled tick to panel availability was 83.2 and 6.9 ms. These timings exclude window rendering. |

**Windows example.** Follow the keyboard and hitch walkthroughs above. With
WebView2 forced colors emulated, Right Arrow from Dashboard, Tab and Space enabled
monitoring. The Dashboard showed the active Orbit summary. Clearing scripted focus
paused Orbit. Space on **Worst frame** found Puzzle's 120 ms hitch. Following,
then browsing older and newer sessions distinguished the completed first run
from the live second run. The accessibility tree exposed both tabs, the
monitor checkbox and the **Inspect time** slider. These checks passed.

For a window timing sample, observe child-list changes on `#measured` for 5.2 s
while Orbit PID 258 is active. Record `performance.now()` for each change and
poll `window.__TAURI__.core.invoke("frames", {action: null})` about every 20 ms.
Match each displayed time to the first response with that `time`. Across 20
updates the mean gap was 260.0 ms and the maximum 269.9 ms. The largest observed
response-to-DOM delay was 237.8 ms (20 matches out of 22 responses with distinct
times). Polling can underestimate delay and adds load. This omits physical paint.

**Missing evidence.** The tray model continued for eight simulated seconds
without a window reader. Native tray interaction, an actual Windows contrast
theme, Narrator speech and their keyboard combinations on both Windows 10 and 11
remain untested here. See [#267](https://github.com/jwh3times/speed-of-light/issues/267).
Live measurement-to-display latency, game impact, resource budgets, driver and
API coverage remain outside this simulation. See the
[collector decision for #225](research/capture-validation.md#collector-decision)
for the live measurements and their limits.

**Release isolation passed.** Download the Windows x64 ZIP and `SHA256SUMS.txt`
from [v0.24.44](https://github.com/jwh3times/speed-of-light/releases/tag/v0.24.44).
The ZIP matched SHA-256 `968cdb5e5e3d5e5926d99df1f586e294d242e3abb9614ab54022b3dfa0ee48ed`.
Extract it to an empty `target/release-check`. Of ten files only `sol.exe`,
`sol-service.exe` and `sol-gui.exe` were executables. The following marker scan
matched all four strings across the development examples and none in the ZIP
contents (last command exits 1). This checks the packaging and known strings.

```powershell
cargo build --locked -p sol-gui --example frames
cargo build --locked -p sol-service --example frame_sim
$markers = 'Monitor simulated frames|Sprint\.exe|Frame time history|\[simulated\] automatic'
rg -a -o $markers target/debug/examples/frames.exe target/debug/examples/frame_sim.exe
rg -a -o -uuu $markers target/release-check
```

### PresentMon capture validation

Run `node --test scripts/validate-frames.test.mjs` to check frame rates and lows,
gaps, delivery timing and trial accounting against synthetic data. CI also
replays the final desktop control (`after.pairs.json`) without a GPU or ETW.
The [paired replay](research/capture-validation.md#replay-every-uninterrupted-1000-interval-window)
compares the two display clocks across all seven saved runs. The manual
[SDK retention probe](research/capture-validation.md#reproduce-the-offline-measurement)
requires MinGW-w64 and the pinned PresentMon source. The separate
[desktop benchmark](research/capture-validation.md#reproduce)
uses live ETW traces and a simulated GPU for the fan deadline checks. Its
[results](research/capture-validation.md#decision-by-gate) explain why production
capture remains blocked.

### Recorder measurements (manual, outside CI)

From the repository root on Windows with PowerShell 7, run

```powershell
cargo build --release --locked -p sol-cli
pwsh -NoProfile -File scripts/measure-recording.ps1
```

The baseline is no recorder process. The script counts all CPU time of the new `sol`
process, including startup and shutdown, divided by elapsed time on **one** core. It samples
the Windows process peak working set and partial file length every 100 ms. The monitor and
subsequent validation run separately. The recording stays under `target/release/` in a
fresh directory. Use `-Seconds 3600` for a longer run.

On 2026-12-21, Windows build 26300, 16 logical processors, Rust 1.88.0, one simulated GPU
at 1 Hz produced 180 validated samples in 180.075 s.

| Measurement | Result | Target |
| --- | ---: | ---: |
| CPU time as a share of one core | 0.061% (0.109375 s) | below 1% |
| Peak working set observed | 6.33 MiB | below 64 MiB |
| Longest interval between visible writes, including start and finish | 1.14 s | at most 5 s |

File growth alone cannot prove persistence. The controlled-clock test
`everything_written_is_synced_before_capture_waits_for_the_next_sample` checks that the
recorder syncs every write before waiting for the next sample. The measurement covers
normal progress. A stalled driver or filesystem can delay a poll.

To exercise the actual 32 MiB limit quickly, use a fresh directory and the release binary
on your path. This is a separate load from the CPU baseline.

```powershell
sol record --simulate 256 --duration 65 --interval-ms 250 --max-storage-mib 64 --out rotation.json
$segments = Get-ChildItem rotation*.json
$segments | Select-Object Name, Length
sol recording validate $segments.FullName
```

The same machine wrote four segments. Rolling retention discarded the first two.
Segments 3 and 4 measured 33,224,882 and 4,666,061 bytes and validated together with
94 samples. Counts depend on scheduling. Each file must fit 33,554,432 bytes and all
retained files together must fit 67,108,864 bytes. Capture streams samples. With no
storage budget it keeps only the endpoints of the segment range. With a budget the size
queue is bounded by what fits on disk. These bounds assume a fixed set of GPU identities.

### Timed capture

`cargo test --locked -p sol-cli --test record` runs the CLI with simulated GPUs and temporary
files. It reads the JSON back and checks that an existing destination wins even if it appears
during capture, the finished segment staying whole as its `.partial` file and the error saying
to validate it. A hidden `--segment-bytes` option, refused outside 4,096 bytes to 32 MiB,
rotates a two-second capture into numbered segments, each within its limit and valid on its
own. A file already named as any of the recording's segments, segment 2 or one far past it, is
refused before capture starts, and nothing is written. The CLI unit tests in
`crates/sol-cli/src/record/tests.rs` use a controlled clock for missed deadlines, and show that a
stop request ends the schedule promptly, even mid-wait, with or without a duration. They check
that rotation loses none of the scheduled samples, that the suggested command quotes paths with
spaces, that a storage budget must hold two full segments, and that leftover segment names and
their `.partial` files are found, but not a look-alike name. Over in-memory storage, rolling
retention discards only the oldest segments and never passes its budget, counting the segment
being written, and what it keeps checks as a suffix whose missing start was discarded; without a
budget every segment is kept. Every byte written is synced before capture waits for the next
sample. A failed write keeps the completed segments and names the one that failed, and keeps
what the unfinished segment held, which recovers; an unfinished segment that holds nothing isn't
kept, and finished segments leave no partial file. An interrupted capture keeps its last segment,
a segment already moved away counts as discarded, a refused delete names its segment, and a
capture failure is told from a storage failure. On disk, a segment is its partial file until it
is published, which never replaces anything; a second capture can't take the same partial file,
one whose name was taken meanwhile stays as its partial file, and one given up is kept only when
it holds anything. Even under a budget too small for two segments, which the CLI refuses, the
segment before the one being written is kept. The unit tests in
`crates/sol-cli/src/recording/tests.rs` give `sol recording`'s two-pass check its reader, and
show that a segment that changes between the two reads is refused.
`cargo test --locked -p sol-core --test timed_capture` checks redaction and distinguishes
initialisation, discovery and sensor failures.

### Recording segments

`cargo test --locked -p sol-core --test segments` rotates simulated captures with
`TimedCapture::write_segment`. Segments share a recording identifier and the GPUs' pseudonyms,
link each to the checksum of the one before, and mark discovery observed in segment 1 and
inherited after it. Across a sweep of limits, no segment passes its limit and none rotates while
the next sample would still have fit. The smallest limit that holds a segment's header and its
longest ending, `interrupted`, stops capture with `size_limit`, and anything smaller is refused
before a byte is written. A capture asked to stop ends its segment `interrupted`, which validates
even with no samples and has no successor, and an interrupted segment never passes its limit.
Unit tests in `timed.rs` fill a segment exactly with a known sample, and one byte short of it, and
show that a sample too large to open the next segment, whose header is longer by its link, stops
capture rather than being carried over and lost. A segment written under a storage budget records
it, and one without says nothing about retention; a segment can only have discarded segments
before it. `Summary::discarded_prefix` tells a start rolling retention discarded, as the last
segment held says, from one that is simply missing, as it is when the segment that says so isn't
held or the capture had no budget, and a gap in the middle is never retention's. Every segment of
a retained recording must have the same budget and never forget a discard. Edits to a segment's
identifier, number, link or context are refused, as is a v0.17 recording from before segments.
`recording::Sequence` takes segments in any order and refuses a gap, a duplicate or a segment
from another capture.
Its `Summary::whole` is false for a run that misses segment 1 or ends in a rotation. The tests
reseal edited text as the writer would to show that a forgery with a valid checksum still fails:
another capture's segment claiming this recording, a link to the wrong checksum, a segment 1
that says it ended, and a later segment starting inside the one before. Segment 1 replays
discovery, capabilities and its samples. A later segment replays alone with its inherited
discovery and capabilities answered as optional context, so code that adopts its GPUs can run
on it. A sequence replays across its boundaries, from segment 1 or from a later one, with
virtual time ending where the last call did. A run of segments is also checked as `sol recording`
checks a long one, holding one segment at a time: `Sequence::order` over their links, then a
`Summarizer` over the segments in order, with the same problems as checking them all at once. It
takes them in any order, takes a suffix and a retained suffix, and what retention kept replays on
its own with discovery inherited.

### Recovering a segment

`cargo test --locked -p sol-core --test recovery` cuts captured segments short and recovers them
with `Recording::recover`. Every point `TimedCapture::write_segment` flushes at, after the header
and after each sample, recovers the samples written by then into a segment ending `recovered`
that validates. A sample cut short and a tail of zeros a system crash leaves are left out as
torn; damage in the middle stops recovery there, copying nothing after it, and is told from a
sample cut short; a sample that fails the checks ends recovery before it, with its problems. A
header cut short, damaged or failing its checks has nothing to recover. A finished segment needs
no recovering, one that fails its checks isn't sealed again, and one whose ending alone was cut
short gives up all its samples. No raw identifier reaches a partial file or a recovered one. A
recovered segment replays on its own, and after the finished segments before it as one
recording that isn't whole, across the boundary; nothing may follow it.

`cargo test --locked -p sol-cli --test recording` kills a running `sol record --simulate` after
a few samples, as a crash would, and checks that it left a `.partial` file and no segment, with no
raw identifier in it. `sol record` then refuses to start over it, naming `sol recording recover`;
`recover` writes a new file whose `validate` and `inspect` say its end was lost, and leaves the
partial file byte for byte. Recovery never replaces a file, even its own earlier output, and
refuses a finished segment and a file that isn't one, writing nothing.

### Discovery run again

`cargo test --locked -p sol-core --test rediscovery` captures with `TimedCapture::with_clock` on
virtual time, so nothing sleeps. Its machine, in `crates/sol-core/tests/common/machine.rs`, holds
simulated GPUs that drop off the bus, come back with a new handle or are plugged in, on a backend
whose discovery can fail, and can present them as a hardware backend; `recording_validation` and
`sol-cli`'s `recording` tests share it. The tests show that every poll still reads every GPU,
that discovery runs again 2, 4, 8 and 16 seconds and then every 30 seconds after a loss, that a
second loss starts the backoff again from 2 seconds, and that a GPU listed but still lost keeps
it going. A GPU that comes back keeps its pseudonym and is read through its new handle, with only
its info and capabilities read again; a healthy GPU isn't taken twice, a GPU listed twice in one
run is taken once, and a GPU is known again only on its own backend, even where two drivers give
their GPUs the same identifier. A GPU first listed then is recorded but not sampled, and two
captures of one machine share no identity. The scripts replay with backends, and the GPUs in each
poll, taken in the reverse of the recorded order, and from a later segment on its own.

### Recording validation

`cargo test --locked -p sol-core --test recording_validation` captures simulated GPUs with
`TimedCapture`, then edits the JSON to break each rule `Recording::from_json` enforces:
- the checksum, which a changed value breaks and re-indenting doesn't
- the 32 MiB limit, checked before parsing
- a file that isn't a JSON object, an unsupported schema (named whatever shape its samples
  take), a recording with no checksum from before recordings were sealed, and a v0.18 recording,
  whose samples are bare lists of readings
- no backends, or a first call far from zero that suggests an absolute time
- unknown fields and wrong types, reported by line and column with the file's text withheld
- samples that miss, repeat or invent a GPU, or read one only a discovery run again found
- a discovery run again on a backend that didn't discover or that the file doesn't list, that
  lists a GPU twice or one neither its own nor read again, or that reads again a GPU it doesn't
  list, one twice, or one another backend found, even a newcomer
- calls out of order or overflowing, a discovery run again and what it reads again included
- identifying text redaction wouldn't write, in a GPU found first or found again
- simulated GPUs mixed with hardware

Unusual readings, such as -40 °C, still pass, and a damaged file lists at most 20 problems. A
stand-in NVIDIA backend over a simulated GPU shows a hardware recording validating as hardware.
`cargo test --locked -p sol-cli --test recording` runs `sol recording validate` and `inspect` on
a fresh simulated recording and a tampered one, checking exit codes and that output and errors
go to separate streams. A matching checksum shows integrity only, since anyone can recompute it.
`inspect` says how many times discovery ran again after a GPU was lost and how many runs failed.
The rotation and rolling retention tests use the hidden `--simulate-samples 8` option so a slow
runner still produces enough samples to rotate and discard segments. It requires `--simulate`
and a positive count, and rejects `--duration`, `--continuous` and `--interval-ms`. The CLI unit
tests advance the clock past the default duration and check that only a stop request cuts the
sample count short.

The suite validates and inspects a rotated recording: all its segments in any order as the whole
recording, one later segment alone, and a run from a later segment to the end, each said to be
part of a recording. A gap, a segment from another recording and a damaged segment are refused,
and a later segment replays on its own and on to the end through `sol_core`. `--continuous` with
`--duration`, and a `--max-storage-mib` that can't hold two full segments, are refused before
anything is captured. A capture of small segments under a 1 MiB budget deletes segment 1, keeps
no more than the budget, and the segments it kept validate with their missing start reported as
discarded by rolling retention, which `inspect` reports too.

The same suite runs `sol recording extract` on one segment and across two supplied in reverse
order. It checks the selected samples, redaction and source checksum, then validates, inspects
and replays the fixture to full consumption at the original times. It covers capabilities
read again after GPU loss, discovery at the same instant as the first poll, invalid and empty
intervals, duplicate or damaged inputs and refusal to replace an existing file.

### Selftest recordings

`cargo test --locked -p sol-core --test selftest_recording` feeds a `SelftestRecorder` the calls
of a selftest step and checks the sealed file: every call recorded once, in order, with its exact
write arguments, and replaying as it happened, while a changed write argument or a skipped
restore fails the replay. Nothing identifying reaches the file, a cancelled selftest is recorded
as interrupted, a call past the 1,000-call cap is refused and the recording says it stopped
short, and a changed byte is refused, as is the file by the timed reader. A unit test in
`recording/file/selftest.rs` reseals a recording changed in one way at a time and checks each
is refused for that change.

The unit tests in `crates/sol-cli/src/selftest/tests.rs` run the selftest itself on simulated
GPUs with a recorder: a recorded run makes the same calls as an unrecorded one and its recording
replays to the same results, a write the driver accepted but ignored is recorded as accepted and
replays as not enforced, a cancelled run is recorded up to its restore, and a run that can't read
its GPU still saves the failed read. A recorder that is full changes no result, a recording that
can't be saved hides no failed restore, and a passing or cancelled run whose recording was lost
exits 3. A destination is reserved fresh and never replaces a file. `tests/selftest.rs` checks
`--record` through the `sol` binary
([Layer 1](#layer-1-unit-and-property-tests-hermetic-every-pr)).

### Ordered replay

`cargo test --locked -p sol-core --test replay` covers `recording::replay::Replay`, which
serves a `Script` of discovery outcomes and each GPU's operations, writes included, through the
`Backend` interface ([ADR 0008](adr/0008-replay-recorded-gpu-operations.md)). Each GPU answers
its calls in the recorded order with exact write arguments, while different GPUs may be polled
in any order. There is no state model: a driver that accepted a write and kept its old value
reads back the old value, so the tuner reports it *not enforced*
([regression fixtures](#regression-fixtures)). A call the script doesn't expect
next panics with the device, operation index, expected call and actual call, and
`Replay::finish` reports it, or else the first call nothing made, such as a skipped restore.
Dropping the replay without calling `finish` panics on such a call too, so a test can't forget
the check. `Script::select` limits a test to the operations and discoveries that start in an
interval, all of which must be used. Discoveries before it, and each GPU's last capabilities read
before it, are optional context that takes no virtual time, so a focused test can find and adopt
its GPUs. A call that passes the context by leaves it unanswered for good. `Script::synthesize`
adds a response for a call the recording never saw, reported as synthetic and kept apart from
the recorded operations. `Script::leave_out` drops a device read the code under test never
makes, such as the tuning state `sol record` reads each sample when the test drives a loop that
reads only telemetry. Its results stay in the evidence, a call to it diverges, and errors still
number operations as the recording does. Writes and discovery can't be left out, so a skipped
restore is still caught. Virtual time moves to each call's recorded start and on by its
duration, so `Replay::events` tells a slow driver call from a gap between polls without
sleeping. A script is built in code, or read from a recording with `Recording::scripts` or
`Sequence::scripts` ([recording segments](#recording-segments)).

### Regression fixtures

`cargo test --locked -p sol-core --test regressions` and `-p sol-service --test regressions`
replay committed recordings and assert how Speed of Light responds (#148). Through the tuner, a
power limit the driver accepted and didn't keep is reported *not enforced*, and a fan write is
*applied* once the driver reports its target, though the recorded fan speed still lags. Through
the service, with discovery coming through its own device source (`Opened::add`) and ticks at
the recording's elapsed times, a fan curve keeps its duty for two readings with no temperature
and hands the fans back to firmware on the third. A scripted scenario has the driver take 3 s to
say it's still loading: the service polls again only after its backoff, in virtual time, then
adopts the GPU, and the test never sleeps.

Each fixture sits beside its tests in `tests/fixtures/recordings/`, with a README row giving its
source issue, schema, hardware, the synthetic responses its test adds and the behaviour it
protects. A test in each file, from `crates/sol-core/tests/common/fixtures.rs`, fails when a
fixture doesn't validate, has no row, leaves its source, hardware, synthetic responses or
protected behaviour empty, gives another schema, is marked simulated where it isn't (or the other way
round), or names a test that doesn't load it, and when a row names no fixture. To add a
regression:

1. Reduce the evidence to the few samples that show the fault. For example, run
   `sol recording extract readings.json readings.2.json --from 45 --to 52 --out fault.json`
   to keep whole polls starting at or after 45 seconds and before 52 seconds. Give one timed
   segment or consecutive segments in any order. The fixture keeps the original clock, GPU
   pseudonyms, inherited discovery, source recording ID, segment range, final source checksum
   and stop reason (including recovery). Include earlier segments if they contain a rediscovery
   that changed a GPU's capabilities. The fixture inherits the last capabilities read for each
   sampled GPU before the interval in the supplied files. Its checksum covers the selection. Use
   `sol recording validate fault.json` before replay. A recording a user shared is
   redacted by `sol record`; check it with `sol recording inspect` before committing it, and
   keep large captures out of Git. Without one, add a scenario to
   `crates/sol-core/examples/record-fixture.rs`, which records a simulated GPU with the
   simulator's faults through the same capture `sol record` uses, and run
   `cargo run -p sol-core --example record-fixture -- <scenario> <out.json>`.
2. Build the script with `Recording::scripts`, leave out the reads the code under test never
   makes, and add each write it makes that the recording didn't see with `Script::synthesize`,
   placed where the code makes it: `sol record` records reads only.
3. Assert the behaviour the fix protects, not only that the replay was used up, and call
   `Replay::finish`.
4. Add the fixture's README row.

A change that breaks an existing recording bumps `recording_schema` and ships a migration tool
([ADR 0009](adr/0009-recordings-are-shareable-diagnostics.md)). The same change migrates the
committed fixtures, or rebuilds the simulated ones: delete each, run its scenario again, and
review the result.

A passing regression proves how Speed of Light responds to that evidence. It is no evidence
about the driver: a simulated fixture, a synthetic response or a passing replay never supports a
compatibility-matrix entry, which needs a hardware report or `selftest` output
([compatibility matrix](compat-matrix.md)).

## Layer 2: closed-loop simulation (hermetic, every PR)

`crates/sol-service/tests/service.rs` runs the real `Service` against `SimulatedGpu`. That
covers the thermal model, firmware auto-fan, the power cap and fault injection (permission
errors, dead sensors and failing fan writes; the GUI tests below add ignored writes and a lost
GPU), a driver that is still loading when the service starts, a tuning tool that starts later,
the startup policy with no GPUs, redundant console overrides, policy caps binding the startup
profile and every request, safe rejection messages, a rejected service config blocking
every write but a return to stock, what `status` reports about the startup profile in each state
and the caps in force, what it reports for the installed service's next start when
`set-startup-profile`'s staging sets or clears the startup profile while the service runs, or
the stored copy can't be used (and nothing in a console session), and uninstall's return to
stock. Simulated time advances in 1 s steps, so a 10-minute load test runs in milliseconds.
These tests assert outcomes ("the GPU never reaches slowdown"), not implementation details.

To add a fault, add a flag to `sim::Faults`, implement it in `SimulatedGpu`, and write a
service test that asserts the safe outcome.

`crates/sol-gui/tests/core.rs` runs the GUI core against the same real `Service` on
`SimulatedGpu`, over in-memory duplex streams served by `sol-ipc`'s `serve_connection`: the
pipe's framing, with no pipe, so it runs on any OS. A test connector can take the service down
for a given reason, which ends every open connection. That covers the poll and what the
dashboard and the tray tooltip show (`n/a` for a sensor the driver doesn't expose, limiters as
reasons, notices, the startup profile and backends), the crash-guard banner and Clear, and the
unreachable states: not installed, stopped, a development pipe nothing serves, a service that
stops mid-session and comes back, one that speaks another protocol version, which gets
nothing but the handshake, and an impostor on the pipe, named with no install offered, the GUI
connecting once it is gone. The tests also check that reconnecting requires a fresh policy
before tuning and that invalid policy blocks applying profiles while readings, history,
local edits and saving remain available. With no GPUs, they check the Dashboard policy
summary and both tray warnings, including a rejection that survives guard clearance,
disconnection and malformed status until a healthy response arrives.
`crates/sol-gui/tests/recovery.rs` checks fan recovery separately from full reset on two
simulated GPUs, checks that write confirmations expire, and drops replies after the service
handles writes to verify that the GUI refreshes status without replaying the command.
`crates/sol-gui/tests/tuning.rs` covers the tuning panel the same
way, with a temporary profile folder: drafts (unsaved marking, outliving the service, the
questions before Close and Quit), the sliders' bounds at the driver's range and the policy caps, saving and opening
profiles with the question before overwriting a hand-edited file, every apply outcome (Not
enforced and Failed from the simulator's faults, Rejected from a cap, Blocked from the
matrix), the one-shot unverified opt-in that broken never gets, several GPUs, Return to
stock, and each result numbered as a new one, even when it reads the same as the last, so the
window announces it. `crates/sol-gui/tests/fan.rs` covers the fan-curve editor the same way: the fan modes,
each keeping its settings across a switch; a curve, a fixed duty and firmware control applying
as the GPU's fan mode; points dragged within their bounds and added with the mouse or the
keyboard; refusals in `sol-core`'s own words that change nothing, matching what the service
refuses; the driver's minimum duty drawn as a floor; the critical band the service enforces,
the lowest of every GPU a curve applies to; the live marker, its line in whole degrees and
percent like the dashboard; a GPU without fan control; and
the Advanced section's tuning fields. `crates/sol-gui/tests/profiles.rs` covers the profile
manager the same way, with a fake per-OS module that records the elevated commands and
autostart changes it is asked for and answers with the exit code, refusal or failure a test
gives it, so nothing runs elevated: creating, renaming (case-only, a name another profile or an
unsaved draft has, the question before rewriting a hand-edited file and its renamed copy),
duplicating and deleting files; applying a saved file rather than its draft; the tray's *Apply
profile* and when it opens the window; *Use at startup* and *Clear* reaching the installed
service's `set-startup-profile` with the full path, the policy-caps warning, a failed or
declined prompt, and one prompt at a time; the dashboard naming the startup profile's file;
the badge, *Clear* and the dashboard's *At the next start* following a startup profile set or
cleared while the service runs, before its next start;
*Install the service* only while it isn't installed, and `--install-simulate`; and autostart,
off by default. `crates/sol-gui/tests/history.rs` covers the history graphs' buffer, mostly
with fixed times and no service: it keeps an hour per GPU, by slots and by time, and drops the
oldest; a sensor the driver doesn't expose, a failed read, an unreachable poll, a GPU or fan
first seen later, and a pause in the polls are gaps, never zeros; a GPU that left goes once its
last reading is an hour old; setting the clock back keeps the times in order; percentages span
0 to 100; and each line's summary in words. Two of its tests go through the GUI core against
the real `Service`: every poll fills it with no window open, and a poll while the service is
down is a gap. `crates/sol-gui/tests/apps.rs` captures automatic requests across policy
changes, shutdown, a guard trip between GPU resets and a game exiting during a status read.
It checks that a reset by another client during a pause survives successive healthy polls,
that a game can restart while switching is off and that a new launch uses the saved profile
even when the startup profile has the same name.
`tests/recovery.rs` drops a switch reply after the service processes the request and checks
that a manual reset stays in effect until a new launch. The app-rule tests also cover #19, with the
fake per-OS module's process list edited to launch and exit applications: switching to a
rule's profile on launch and back on exit, matching ignoring case, the most recent launch
winning and exits falling back, a change by hand from the GUI or another client ending the
switch, a tripped crash guard pausing switching, no unverified write and no *apply anyway*,
a rule whose profile is gone, a rules file that doesn't read and is never saved over, going
back to stock when the earlier profile is gone or the GPUs had different ones, the startup
profile coming back from the service's own copy, switching again after a service restart or a
reconnect (which checks from scratch, even after a change by hand), an application already
running, the *Automatic switching* toggle (also while the service can't be reached), a rules
file breaking during a switch, an apply by hand the service refuses, a rule that can't take over
from the switch in effect, quitting during a switch with nothing switching again on the way
out, adding, removing and changing a rule, *Add* offering the running executables without a
rule, and a rename or delete carrying the rules along. The rules file's own parsing has unit
tests in `crates/sol-gui/src/apps.rs`. The GUI integration tests share `tests/common`. The Windows per-OS
module's command-line quoting has unit tests in `crates/sol-gui/src/windows.rs`, and the Windows
connector's choice of what to show for a pipe it couldn't open or refused has them in
`crates/sol-gui/src/pipe.rs`. The Tauri shell, the rest of the Windows connector, the rest of
the Windows per-OS module (the UAC prompt, the `Run` key, the process snapshot, reading the
installed startup profile) and the frontend aren't automated: each GUI change carries a manual
smoke checklist run against `sol-service run --simulate 2 --pipe …` with `sol-gui --pipe …`,
and *Install the service* is tried with `sol-gui --install-simulate 1`, which registers a real
Windows service on a simulated GPU, so it is asked for like `sol-service install --simulate`.
Without `--allow-unverified`, every write to a simulated GPU comes back Blocked as unverified;
`--sim-ignore-writes` makes the simulated GPUs keep their power limit and offsets, so those
writes come back Not enforced.

The window can be read and driven without looking at the screen, through WebView2's remote
debugger (the Chrome DevTools Protocol), as #64's, #67's and #69's checks were (#72):

- Use a local debug build and two fresh PowerShell windows with the binaries on `PATH`.
  In the first, start the simulator with its own state folder. Keep it running for the check.

  ```powershell
  $state = Join-Path $env:TEMP ([guid]::NewGuid().ToString())
  New-Item -ItemType Directory -Path $state
  sol-service run --simulate 2 --pipe \\.\pipe\sol-gui-dev --state-dir $state
  ```

- In the second, give the GUI a scratch profile folder and an unused debugging port.
  Other local processes can drive the window while the port is open. Keep the setting
  local to this session and close this shell after launch so other apps don't inherit it.

  ```powershell
  $scratch = Join-Path $env:TEMP ([guid]::NewGuid().ToString())
  $env:APPDATA = (New-Item -ItemType Directory -Path $scratch).FullName
  $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = "--remote-debugging-port=9333"
  sol-gui --pipe \\.\pipe\sol-gui-dev
  ```

- `http://127.0.0.1:9333/json/list` lists the targets (the first answer can take a few seconds
  while WebView2 starts). The `type: "page"` target's `webSocketDebuggerUrl` takes the protocol
  over a WebSocket. Send `Runtime.enable` and `Log.enable` first. Watch `Log.entryAdded`
  for browser messages such as Content Security Policy violations. `Runtime.evaluate` with
  `awaitPromise` and `returnByValue` reads the page and drives it (query elements, click buttons).
  `Runtime.exceptionThrown` and `Runtime.consoleAPICalled` (errors and warnings) catch the
  frontend's errors. Node 22 or later needs nothing installed: its built-in `fetch` and
  `WebSocket` are enough.
- For the accessibility pass below: `Input.dispatchKeyEvent` presses real keys (Tab, the arrow
  keys, Enter, Escape) and `Input.insertText` types; `Accessibility.getFullAXTree` gives each
  node's name, role and value and which are hidden; `Emulation.setEmulatedMedia` with
  `prefers-color-scheme` or `forced-colors: active` switches the theme; and
  `Page.captureScreenshot` shows the result. An announcement is the live region's text read
  after the action: the window clears it and sets it 100 ms later. Wait until the panel you
  drive has settled, about 3 s after its content shows, before pressing keys: in the first
  second or so a panel can be redrawn once more as its data arrives (the App rules list is
  rebuilt when the profile names come in), and a key pressed across that redraw can be lost. In
  #135's loop, an Enter on *Remove* then did nothing.
- When finished, quit the GUI from the tray and stop the simulator with Ctrl+C. Check that
  `http://127.0.0.1:9333/json/list` no longer responds.
- The tray menu, UAC prompts, the `Run` key at login and Narrator stay on the manual checklist.
  The debugger can't reach them.

### Windows write policy walkthrough (#284)

Ran the debug GUI on Windows with two simulated GPUs, a private pipe and a scratch
profile folder. The console service ran with `--simulate 2 --allow-unverified` and a
console service config. A local pipe adapter forwarded requests to that simulator and
scripted the rejection, guard and missing-policy fields in Status replies. No installed
service or GPU hardware was involved. The service tests cover actual config rejection.

1. **Healthy.** The Dashboard showed console origin, the explicit override, unverified
   writes allowed by default, 95% power, ±100 MHz core and uncapped memory. An app
   rule matching the running GUI applied a saved profile to `sim:0` once, including
   fixed fan duty at 75%.
2. **Rejected with a tripped guard.** The Dashboard showed blocked writes and
   unavailable caps. The policy warning stayed above the guard across all four tabs.
   The tray tooltip and native Open command named both warnings. Shift+F10 opened
   the menu. Apply profile was disabled, Return to stock and Automatic switching
   remained available, and Open returned to the window. Clearing the guard left
   the rejection and its recovery and administrator instructions visible.
3. **Recovery.** Return fans to firmware sent only `SetFan` with `auto` for `sim:0`.
   The result reported unchanged power and clocks. Return to stock sent a separate
   reset to the same GPU and restored 320 W and firmware control. The simulator
   test `rejected_config_allows_selected_fans_and_separate_stock_recovery` also
   compares tuning state before and after each operation.
4. **Invalid then healthy.** Omitting the policy showed an invalid response and
   identified the rejection as last known. Restoring the healthy response cleared
   both warnings and reenabled tray Apply profile. The manual reset stood with
   the matched executable still running. No extra writes arrived. Tray Quit
   exited successfully and the debugging port closed.
5. **Access.** Tab moved from the GPU picker through both recovery controls to the
   active tab. Right Arrow cycled the tabs. WebView2's accessibility tree exposed
   named policy, warning and crash guard regions and distinct button descriptions.
   The live region announced both warnings together without repeating the pause
   reason. This checked screen-reader input. [#292](https://github.com/jwh3times/speed-of-light/issues/292)
   tracks Narrator speech and native contrast themes. A second Windows run with its
   zero-GPU simulator confirmed that Profiles reports the policy block while both
   warnings are present and that clearing the guard leaves rejection visible.

### GUI accessibility pass (manual, GUI-5)

Every part of the GUI can be used with only a keyboard, with Narrator, and in high contrast. A
change to the GUI's screens, dialogs or tray reruns this pass against `sol-service run --simulate
2 --pipe …` with `sol-gui --pipe …`, and each item passes or has a `bug` issue. Narrator is
Ctrl+Win+Enter, high contrast is Left Alt+Left Shift+Print Screen (or Settings › Accessibility ›
Contrast themes), and the light and dark modes are in Settings › Personalization › Colors. The
first pass (#69) checked the keyboard, the accessibility tree and the emulated themes through
WebView2's remote debugger; Narrator itself, real high contrast and the tray need a person.

**Keyboard**, with no mouse:

1. On each screen, Tab reaches every control in reading order, each with a visible focus ring:
   the header's GPU picker, *Return fans to firmware*, *Return to stock*, the tabs, then the
   screen's own controls.
2. The tabs: Left and Right move between them, Home and End go to the first and the last, and
   only the selected tab is in the Tab order.
3. Tuning: open a profile, start a new one, set each value with its checkbox, slider (the arrow
   keys) and number box, then *Apply*, *Save* and *Close profile*. After *Close profile* the
   focus is on the Profile picker, not the top of the window.
4. The fan-curve editor: Tab reaches each point, the arrow keys move it (Shift for 5), Insert adds
   a point after it and Delete removes it, and the focus stays on a point. *Advanced* opens with
   Enter or Space.
5. The result panel: *Dismiss*, *Apply anyway…* and *Open the hardware-report guide* work, and
   after *Dismiss* the focus is on the screen below it.
6. Profiles: *Create* opens the new profile in Tuning with the focus on its name. *Rename…* opens
   the name box, where Enter renames and Escape cancels, and either way the focus is back on that
   row's *Rename…*. After *Delete…* is confirmed, the focus is on the next profile's buttons.
   App rules: Tab goes from *Automatic switching* (Space turns it on and off) to each rule's
   Profile picker and *Remove*, then the Application box, *Browse for the application*, Profile
   and *Add*. Enter in the Application box adds the rule and empties the box. After a rule's
   profile is changed, the focus stays on that row's Profile picker. After *Remove*, it is on the
   next rule's Profile picker, or the one before when the last rule went, or the Application box
   when none is left.
7. The dialogs (*Apply anyway*, applying to several GPUs, overwriting or renaming a hand-edited
   file, *Delete*, *Close* with unsaved changes, *Quit* with unsaved drafts): each opens with the
   focus on Cancel, Tab stays inside it, Escape cancels, and closing it puts the focus back on
   what opened it, or near it when the answer removed that.
8. The tray: Win+B, then the arrow keys to the icon (Enter opens the overflow if it's there).
   Enter opens the window, as a left click does, so close the window first to see it. Shift+F10
   (or the menu key) opens its menu, as a right click does. The arrow keys and Enter run *Open
   Speed of Light*, *Apply profile ▸*, *Return to stock*, *Automatic switching* (a check item) and
   *Quit*.
9. The banners: Tab reaches *Install the service…* (don't press it), *Clear the crash guard* and
   the notice line's *Dismiss*.

**Narrator:**

10. Every control is read with its name, role and value: each slider with its range ("From 32 %
    to 109 %: the driver's range"), each curve point as "Point 2 of 4: 60 °C, 45 %", each radio
    with its group ("Unit", "Who drives the fans"), and the fan editor's live line in whole
    numbers ("now: 65 °C, fans at 81 %").
11. *Effective write policy*, each GPU card, *Startup profile* and *Backends* are regions
    read by their headings. Check the policy summary even with no GPUs, and listen for each
    sensor reading's label and value when GPUs are present.
12. History: each graph's canvas is skipped, and its heading and each line's summary ("GPU: now
    65 °C; over the last hour 42 to 65 °C") are read instead.
13. An apply's result is announced once when it comes, and a second apply's even when it reads the
    same. *Apply anyway* and both recovery buttons are announced too. Check that Narrator
    explains that *Return fans to firmware* leaves power and clocks unchanged.
14. The service's state is announced when it changes: stop the console service and hear "Nothing
    is serving …", then start it again and hear "Connected to the service."
15. A tripped crash guard is announced, and so is *Clear*'s reply. With a rejected service
    config, check that Narrator also reads the reason and recovery instructions. Clearing
    the guard should leave the policy warning on every tab and in the tray.
16. A dialog is read as its title and its question when it opens.

**Appearance**, on every screen:

17. Light and dark mode: the text reads clearly, borders and focus rings show, the selected tab is
    underlined, only Tuning's *Apply* is an orange button, and each apply result's icon and colour
    are beside its label.
18. High contrast, in a dark and a light theme: every colour comes from the theme, the graphs and
    the fan curve are drawn in its colours and again when it changes, the lines still differ by
    dash, only the selected tab is underlined, the selected curve point and the focused control
    stand out, and nothing disappears.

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
(#78). Server identity (ADR 0006) adds two checks the suite can't make, because no unelevated
test can create a pipe SYSTEM or Administrators owns: an unelevated `sol status` and GUI connect
to the installed service; and with the service stopped, an unelevated `sol-service run
--simulate 1` on the default pipe is refused by `sol status` and shown as an impostor by the
GUI.

## Layer 3: live read-only probes (manual, on real hardware)

`cargo test -p sol-nvidia -- --ignored --nocapture` enumerates devices and reads capabilities,
telemetry and tuning state, and sanity-checks the values. It never writes. Run it on every GPU
you can get access to, on every new driver.

## Layer 4: hardware selftest (manual, opt-in, writes)

`sol selftest --write` (elevated, other tuning tools closed) nudges each control: power limit
−10 %, core +15 MHz, memory +50 MHz, fans to 60 % (or 75 % when they already run within 10
points of 60 %). It reads each one back, restores the original values, and confirms the restore.
It prints ready-to-paste `compat/matrix.toml` entries. This is how the matrix grows. See
[compat-matrix.md](compat-matrix.md).

Ctrl+C or Ctrl+Break stops it after the step under way has restored its control. A cancelled run
prints the steps that ran and how many didn't, prints no matrix entries, and exits 130 (2 when a
step failed or the settings aren't known to be back). Closing the console instead can leave a test
setting applied ([Safety](safety.md#known-gaps)).

`--record <path>` also saves every call the selftest makes into one redacted
[selftest recording](architecture.md#selftest-recordings), for the hardware report; it needs
`--write`, and the path must be new. When the selftest passed or was cancelled but its recording
couldn't be saved, it exits 3 rather than 0 or 130; a failed step or restore still exits 2.

## Layer 5: community hardware reports

`sol doctor` produces a redacted JSON report. Reports come in through the hardware-report
issue template and feed the matrix. The project's real test lab is its users. The job of
the tooling is to make reporting take two minutes.

## Planned

- **Driver-update canary**: a self-hosted runner with real GPUs that runs layers 3 and 4 on
  every new driver release, and opens a PR that updates the matrix.
- **Stability testing as a feature**: an automated undervolt/offset search that runs a stress
  load and watches for errors, so stability isn't left to "run a game for an hour".
