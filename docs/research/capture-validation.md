# PresentMon capture validation, 29–31 December 2026

**Keep production blocked.** In [#225](https://github.com/jwh3times/speed-of-light/issues/225)
the modified console delivered accurate interval arithmetic for Rally. Its current delivery
queue cannot carry sustained 1,000 FPS. The measured desktop pipeline exceeded both resource
budgets, and a slow viewer missed the latency target. The [desktop SDK trial](#desktop-sdk-trial)
reproduced silent reader loss as a false stall twice.
The [direct reader comparison](#direct-reader-accuracy-and-client-delivery)
found a 7.47% discrepancy in the matched 1% low.
The [marker trials](#third-timing-source-on-the-active-desktop) also found
a 4.46% discrepancy in the 0.1% low on consecutive matches.
These findings apply to the trial configuration. They do not rule out a different controller
or establish the cost of the reader alone.

## Collector decision

**No candidate qualifies.** Keep connection work (#226) and installation
(#227) blocked. The desktop trials used separate prototypes. The 31 December
review replayed existing measurements without starting a trace or changing
the host. The [integrated simulator](../testing.md#integrated-simulation-and-cooling-isolation)
checks client behaviour and cooling independently of live display capture.

| Gate | Console | SDK service and clients | Direct trace reader |
| --- | --- | --- | --- |
| 1,000 FPS per target | Fail at row 65 in a 250 ms batch | Missing sustained live evidence. The offline reader kept up at 250 ms. | Missing |
| Display accuracy | Arithmetic passed on the same trace. Independent accuracy missing. | Missing | Failed the comparison with DXGI on both lows. Physical reference missing. |
| Explicit loss versus stalls | Queue overflow detected. Live reader loss evidence missing. | Failed twice. Overruns looked like stalls. | Passed the injected interruption and pause trials. Late detection and healthy zero remain unverified. |
| CPU and memory | Both failed | Measured CPU below 2%. One target exceeded 50 MiB by summed working set. Integrated cost missing. | Missing |
| Dropped submissions versus missing events and healthy zero | Live evidence missing | Live evidence missing | Live evidence missing |
| Game impact | Displayed baseline missing | Displayed baseline missing | Missing |
| 250 ms updates and ≤500 ms to display | Failed with slow acknowledgements | Failed before rendering in one four-target trial. Polling every 250 ms did not guarantee delivery. | End-to-end latency missing |
| Restricted execution, privacy and recovery | Partial identity checks. Failed sole-owner crash cleanup. | Unelevated query and normal cleanup passed. Cross-user and crash tests missing. | Clean shutdown in accepted trials. Production privileges and cross-user isolation missing. |
| Concurrent simulated fan deadlines | Passed, 0 missed of 612 | Passed, 0 missed of 720 | Missing concurrent trial |

Only the [scripted checks](../testing.md#simulated-frame-monitoring) distinguish
a dropped submission from a missing observation and prove healthy zero. An
empty poll, including a successful one, establishes none of those cases.

The [remaining coverage](#sdk-comparison-and-remaining-coverage) applies to
all candidates. Require an independent reference that identifies each
displayed frame with sub-millisecond timing. Pair the same frame IDs before
comparing either low. Require loss evidence upstream of duration calculation
and repeat the full cost and isolation trials for any revised candidate.
Only the maintainer can accept an exception to a failed requirement.

## What ran

The following setup and gate table cover the modified console. The
[desktop SDK trial](#desktop-sdk-trial) used Intel's installed service.

Windows 11 Pro x64 build 26300, Ryzen 7 5800X3D (16 logical processors), GeForce RTX 3080 Ti,
driver 32.0.16.2147. The workload was the standalone Rally automatic player, hardware Direct3D
11, windowed 192 × 128 flip sequential, sync interval zero, 16 ms sleep per loop. We launched
four instances at the same positions in every cost run. No application FPS was inferred.

The [#224 candidate](https://github.com/jwh3times/speed-of-light/blob/a3320a7c01ac90e9209b9efdcf4c9d8cd6192ad9/crates/sol-service/prototype-224/NOTES.md#prototype-decision)
uses a patched PresentMon 2.6.1 x64 reader attached to a controller-owned trace. The
[measurement patch](../../scripts/measure-frames.patch) adds rolling calculations before
delivery, per-controller logs, longer trial timers, a queue probe, an idle process and
game submission timestamps. It leaves the reader, trace ownership, 64-row limit, fixed
250 ms schedule, continuous flushing and single outstanding pipe delivery unchanged.
Reader options were `--process_id PID --session_name UNIQUE --output_stdout --no_console_stats
--no_track_input --no_track_gpu --qpc_time_ms --v2_metrics --set_circular_buffer_size 8192
--timed 6 --terminate_after_timed` (42 seconds in the long trial). Display tracking stayed
on, frame classification off. A stock peer with `--no_track_display` observed every active
game on a separate trace.

The non-admin desktop controller and reader retained existing Performance Log Users rights.
The filtered viewer lacked them. Direct tracing failed with error 5. Each target had its own
controller, viewer, reader and competing peer. This exercises the same reader and delivery
code as [the earlier LocalService trial](presentmon.md#windows-trial). The new measurements
do **not** include service registration, a real GPU control backend or an installed client.

## Decision by gate

These results apply to the console pipeline only.

| Gate | Result | Evidence and limits |
| --- | --- | --- |
| Disabled and idle | Pass for trial | No capture process or trial trace when off. Idle loads the harness and sleeps without starting a reader. |
| Synthetic precision and capacity | **Fail on capacity** | Both calculations retain 60,000 one-ms intervals, with both lows at 1,000 FPS. The actual queue refused row 65 of 250 before the next scheduled check. Even perfectly spaced batches can carry only 256 rows/s after startup. |
| Live average FPS ≤1% error, each low ≤2% | Pass for matched arithmetic | All available readings in 296 long-run batches agreed to within 0.000002% of the offline calculation. Independent physical display ground truth is missing. |
| CPU ≤2% combined | **Fail** | At default cadence, 2.01–2.19% for one, 7.82–8.96% for four, excluding the peer. |
| Additional memory ≤50 MiB per target | **Fail by summed working set** | At default cadence, 131.7–136.0 MiB for one, 131.9–133.1 MiB per target for four. Shared pages may count more than once. Unique physical footprint is missing. |
| Game average regression ≤1%, 1% low regression ≤2% | Missing | Matched game-side submission rates below. The low proxy exceeded 2% in two comparisons. No independent displayed baseline with capture off. |
| 250 ms updates, latency ≤500 ms | **Fail with slow reader** | Default cadence close to 250 ms. With a 300 ms acknowledgement delay, mean gap 500.5–500.6 ms, oldest confirmed row 683.8 ms. Viewer receipt precedes any screen repaint. |
| Loss and discontinuities | Missing live loss evidence | Queue overflow is explicit. No ETW or reader ring loss reported. Actual ETW loss, a late warning and healthy-zero detection still need live evidence. |
| Restricted execution and zero disclosure | Pass for tested identities, missing across users | Both active counts passed per-row PID and single-surface checks. Wrong owner, session, image, creation time and PID zero refused. Incorrect expectations on the real token do not test another logged-in user, actual PID reuse or arbitrary games. |
| Cleanup and recovery | **Fail for sole-owner crash** | Normal shutdown, interrupted write, reconnect, game exit and concurrent peer succeeded. The [#224 crash](https://github.com/jwh3times/speed-of-light/blob/a3320a7c01ac90e9209b9efdcf4c9d8cd6192ad9/crates/sol-service/prototype-224/NOTES.md#controller-crash) left an orphan in an isolated guest. No takeover or repeat crash on the host. |
| No missed fan deadlines | Pass for concurrent simulator | 0 of 252 missed in the initial series and 0 of 360 in the full-duration repeat. Same-process integration under a real service lock remains unmeasured. |

### Matched intervals

The synthetic probe calls the same controller calculation as live delivery with
60,000 one-ms intervals and then a fresh series of 1,499 × 20 ms plus 80 ms.
The first gives 1,000 for all three rates. The second has 47 completions in
the last second, 15 frames in 360 ms for the 1% low and two frames in 100 ms
for the 0.1% low. The controller returned 47.000000, 41.666667 and 20.000000.
This isolates arithmetic by bypassing transport. The separate capacity probe
fills the actual queue without a dispatch for one 250 ms slot.

The extended run used one game and 148 batches per connection. A second implementation
in [Node](../../scripts/validate-frames.mjs) recomputed rates from the confirmed display
durations at each batch's last display end. Times are in 100 ns ticks. A separate check
subtracted successive display starts, comparing the duration on every row with a confirmed
successor within one tick. The last row per connection lacks that comparison. Both checks
share the reader's underlying observations. Neither can detect a systematic error common
to both clocks.

| Stream | Read | Confirmed | Matched to successor | Final matched FPS / 1% / 0.1% | Mean gap | Maximum age |
| --- | ---: | ---: | ---: | --- | ---: | ---: |
| First | 1,200 | 1,189 | 1,188 | 32.282 / 26.334 / 25.699 | 249.92 ms | 416.58 ms |
| Reconnected | 1,197 | 1,188 | 1,187 | 32.459 / 27.158 / 25.705 | 250.02 ms | 414.51 ms |

Each matched reading uses the last second for FPS and at most 60 seconds for lows, ending
at the last matched change. Divide 1,000 by the mean duration in milliseconds. For each
low take exactly the slowest fraction rounded up, requiring 100 or 1,000 intervals.
An interval ending inside the window counts in full, including a stall. Undisplayed rows
do not break continuity. Missing observations do. Only a full second of verified healthy
inactivity permits zero. Never join the two connections.

Age starts at display start, as in #224. Interrupted, withdrawn and late rows are
excluded from latency. The 20 unconfirmed rows remain in the accounting above. An earlier
run without in-process aggregation matched 1,191 and 1,187 intervals. The unmodified pilot
confirmed 59 and 60. Neither short stream supplied enough samples for a low.

### Repeated cost measurements

Each row is one invocation in run order. After a 1.2 s game warm-up the runner samples every
40 ms for about 5.5 s, including startup and reconnect. It sums processor time of observed
trial processes over elapsed time × 16 logical processors and takes the maximum simultaneous
sum of working sets. Includes launchers, controller, modified reader, aggregation, IPC and
viewer. Excludes games, sampler, separate fan process, kernel costs outside the processes
and the independent stock peer. Sampling can miss short processes or spikes. The slow trial
samples the same duration even though final teardown takes longer.

| Mode | CPU % | Peak MiB total | Confirmed / excluded | Mean gap / max age (ms) | Game submissions/s / 1% low | Worst fan completion (ms) |
| --- | ---: | ---: | --- | --- | --- | ---: |
| Off A | 0 | 0 | — | — | 32.238 / 31.195 | 0.548 |
| Idle A | 0.089 | 24.71 | — | — | 32.202 / 31.163 | 0.570 |
| One A | 2.070 | 135.99 | 120 / 22 | 251.04 / 395.11 | 32.305 / 28.585 | 0.957 |
| Four A | 8.502 | 532.39 | 512 / 83 | 249.17 / 411.44 | 32.289 / 30.980 | 0.763 |
| Four B | 7.816 | 527.82 | 532 / 84 | 249.82 / 417.76 | 32.038 / 22.886 | 0.937 |
| One B | 2.185 | 131.71 | 126 / 21 | 247.66 / 400.52 | 32.062 / 24.250 | 6.516 |
| Idle B | 0.124 | 24.80 | — | — | 32.245 / 30.798 | 12.960 |
| Off B | 0 | 0 | — | — | 32.067 / 23.498 | 14.483 |
| One, slow | 1.992 | 130.13 | 231 / 38 | 500.51 / 648.58 | 32.233 / 30.490 | 6.007 |

Rally records QPC just before Present. For each game take submission intervals ending
in (1.5, 5.5] seconds after its first submission. Calculate the rate and slowest 1% rate
per game, then average the four rates. Compared with the matching off row, one and four
targets changed average submission throughput by +0.21% and +0.16% in A, −0.02% and
−0.09% in B. The corresponding low regressions were 8.37%, 0.69%, −3.20% and 2.61%.
Only two intervals determine each game's low. The off runs themselves varied substantially.
These are workload diagnostics. They do not establish causation or displayed FPS.

Looking only at active games, each pair below gives the percentage regression
in submission rate and low against the same window position in the off run.
Negative means faster. The peer runs only with active capture, so it also
contributes to these differences even though its process cost is excluded above.

| Run | Game 1 | Game 2 | Game 3 | Game 4 |
| --- | --- | --- | --- | --- |
| One A | −0.19 / 15.02 | — | — | — |
| Four A | −0.51 / 0.79 | −0.05 / 0.88 | −0.03 / 0.59 | −0.04 / 0.50 |
| Four B | −0.09 / 2.25 | 0.28 / 3.33 | −0.10 / −1.03 | 0.28 / 5.85 |
| One B | −0.27 / −8.38 | — | — | — |

The [fan companion](../../crates/sol-service/examples/frame_deadlines.rs) runs a curve on
a simulated GPU using the real transport-free service. Each job must complete
a tick and status check before the next 250 ms release. It checks that the fan remains
on the curve and returns to firmware control on a graceful stop. The nine initial
runs above had 28 jobs each. The last part of the slow trial fell outside those seven
seconds. The final runner uses 72 jobs and fails if a client outlives the monitor.

The full-duration repeat included both reader starts and the end of the peer.
All five runs completed in the order below with zero missed deadlines.

| Mode | CPU % | Peak MiB total | Maximum age (ms) | Worst fan completion (ms) |
| --- | ---: | ---: | ---: | ---: |
| One, slow | 1.799 | 129.98 | 683.83 | 18.219 |
| Four | 8.959 | 527.51 | 430.57 | 9.299 |
| One | 2.010 | 135.74 | 386.82 | 22.066 |
| Idle | 0.105 | 24.73 | — | 2.891 |
| Off | 0 | 0 | — | 20.977 |

An earlier slow run completed both owned stops but failed the final trace enumeration.
A separate query found no trial traces or processes. During the long trial an incomplete
enumeration (0x80071068) cleared on retry. The runner retries only that query result
and stops on any observed trial trace.

## SDK comparison and remaining coverage

The pinned [SDK](presentmon.md#capture-and-deployment) requires Intel's separate service.
The console trials ran without that service. The [frame query](https://github.com/GameTechDev/PresentMon/blob/95d0312ab564d89f4b98278a3501ba347259f6cb/IntelPresentMon/PresentMonMiddleware/FrameMetricsSource.cpp#L205-L289)
can drain multiple frames per call. It moves the cursor forward when the first retained
serial exceeds the requested one. The [API](https://github.com/GameTechDev/PresentMon/blob/95d0312ab564d89f4b98278a3501ba347259f6cb/IntelPresentMon/PresentMonAPI2/PresentMonAPI.cpp#L503-L534)
returns a count and status. That path alone does not prove the client can detect skipped
observations. Reusing the same 64-row delivery queue would retain the capacity failure.

**The SDK failed the live reader-loss check.** The desktop results below cover the
service and query clients. Integrated costs, independent display accuracy, startup
rights, client isolation and recovery after the sole trace owner dies remain open.
The console benchmark below neither installs the SDK nor changes privileges.

Both collectors still lack Windows 10 22H2, DX9/10/12, Vulkan, OpenGL, borderless and
exclusive modes, CPU- and GPU-bound commercial games, frame generation, live loading
stalls, focus/resolution transitions, automatic restart, multiple real users and verified
coverage of arbitrary game targets. Repeated Rally launches are fresh processes. They
do not demonstrate automatic recovery. Resolve the failed gates or obtain a maintainer
decision before production.

### SDK trial in a Windows 11 guest, 30 December 2026

**No usable frame data.** The first regular reader run in a Windows 11 Pro x64
Hyper-V guest (four virtual CPUs, 4 GiB RAM) reached 22 seconds with 661 successful
Present calls, no reported occlusions and zero SDK rows. The operator's result
screen showed successful empty reads through the final poll. Freeing the query,
stopping tracking and closing the session all returned status 0. The launcher
stopped before the delayed run. The printed zero for maximum CPU gap was the
initializer of an empty accumulator. FPS, latency and loss remain unknown.
The first run did not record the guest display adapter or driver version.

The guest kit used Intel's signed [2.6.1 installer](https://github.com/GameTechDev/PresentMon/releases/tag/v2.6.1).
The unelevated client loaded the installed service's API DLL, tracked its own PID
and requested `PM_METRIC_CPU_START_QPC` with `PM_STAT_NONE`. It polled for up to
2,048 rows every 250 ms. A second thread ran the [D3D11 WARP workload](https://github.com/jwh3times/speed-of-light/blob/a3320a7c01ac90e9209b9efdcf4c9d8cd6192ad9/crates/sol-service/prototype-224/Warp.cpp)
for 21 seconds in a 192 × 128 window with a 16 ms sleep between submissions.
CPU timestamps would establish row delivery only. Display accuracy needs an
independent display reference.

#### Same process and child process comparison

Moving the workload to a child process **did not restore frame delivery**.
The guest reported Windows build `10.0.26300.10251` and Microsoft Hyper-V Video
with `wvmbusvideo.inf`. The output identifies the INF file but omits the driver
version. Both runs used the regular reader and the same workload described above.

| Renderer | Successful Present calls | Occluded | Successful empty polls | SDK rows |
| --- | ---: | ---: | ---: | ---: |
| Thread in the SDK client | 662 | 0 | 88 of 88 | 0 |
| Separate child process | 663 | 0 | 88 of 88 | 0 |

The client ran the two cases consecutively, opening a fresh session for each.
For the child case it created the renderer suspended, registered the child's PID
and frame query, then resumed the child. The child stayed alive for five seconds
after rendering so the final poll could still address it. Each run scheduled
88 polls over 22 seconds. Both reported a 16-byte query stride and status 0 for
open, start, registration, all reads, query release, stop and close. Exit 8 came
from the probe because it received no rows. It was not an SDK error code.

Neither run establishes a healthy zero FPS reading. With no rows to drain,
the delayed-reader and accuracy checks remain unmeasured.

The [realtime service](https://github.com/GameTechDev/PresentMon/blob/95d0312ab564d89f4b98278a3501ba347259f6cb/IntelPresentMon/PresentMonService/RealtimePresentMonSession.cpp#L162-L171)
enables display tracking. In an [earlier Hyper-V console comparison](https://github.com/jwh3times/speed-of-light/actions/runs/52155483496)
only the present-only run returned rows. That was a different guest and collector.
The hardware trial below used a different workload and display. It cannot isolate
the cause of the guest's empty reads.

### Desktop SDK trial

On 30 December the operator authorised a temporary installation on the physical
desktop. Windows 11 Pro 26300.10253, Ryzen 7 5800X3D, 16 logical processors,
RTX 3080 Ti, driver 32.0.16.2147. MSI Afterburner and RTSS stayed running.
The windowed hardware D3D11 Rally workload used the settings above. Before
installation the signed stock 2.6.1 console returned 187 target rows with positive
display durations in six seconds. It used a unique session, PID selection, v2
metrics and disabled input and GPU tracing. This establishes a working display
path, not independent accuracy.

Intel's signed 2.6.1 MSI installed PresentMonSharedService as LocalSystem.
Unelevated x64 clients verified each launched game's path and creation time,
loaded the installed API DLL and requested present start QPC, displayed time
and swap chain address with no statistics. Each client read up to 4,096 rows
every 250 ms. The first launch used the wrong working directory and refused
the target before opening the SDK. Exclude it. With the directory corrected
and default flushing, 11 of 48 polls returned data, 352 positive durations in
all. The oldest row reached the client 2,522 ms after present start. Subsequent
active trials requested a 50 ms ETW flush period.

#### Reader overrun

Run two SDK clients against one instance for 52 seconds. Keep one polling.
Have the other read through poll 8, skip polls 9–191 and resume at poll 192.
Match by swap chain and present start QPC. In both trials the first resumed
call returned success and 996 rows. The first two rows of that batch bounded
the gap. Both endpoints occurred in the regular stream, with unique keys.

| Run | Regular rows | Delayed rows | Missing between endpoints | Regular duration at first endpoint | Delayed duration there |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1 | 1,668 | 1,185 | 483 | 36.1064 ms | 15,014.0160 ms |
| 2 | 1,651 | 1,179 | 472 | 30.5681 ms | 14,794.5324 ms |

Within 0.001 ms the delayed duration equalled the regular duration plus every
skipped duration. No regular duration exceeded 42 ms. The query silently
combined many frames into one apparent stall. This demonstrates reader loss
even though the peer continued to collect. It does not establish ETW loss.
Require a reliable continuity signal before using these intervals for lows.

#### Desktop cost and timing

Run four Rally windows throughout each trial. Sample the service and one
query client per active target together, with a 50 ms sleep between samples.
The 12-second capture order was off twice before installation, then idle, one,
four, four, one, idle and off twice after uninstall. Idle means service only.
CPU uses service process counter deltas and client processor times divided by
elapsed time and 16 logical processors. Short runs can round to zero. Working
sets include shared pages and may count them twice. Peak values are totals.

| Mode | CPU % of machine | Peak working set MiB | Mean submission FPS | Mean submission 1% low | Worst present-to-read ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| Off | 0 | 0 | 32.069 | 30.796 | n/a |
| Idle | 0 measured | 52.54–52.68 | 31.994 | 30.473 | n/a |
| One | 0.040–0.080 | 60.22–60.34 | 31.915 | 30.886 | 409 / 424 |
| Four | 0.088–0.096 | 82.01–82.66 | 32.043 | 30.529 | 2,171 / 420 |

For each window take submission intervals ending after second 2 through
second 12. Compute FPS and the slowest rounded-up 1% as above, then average
across windows and runs. These are proxies. Independent displayed game
regression and end-to-end UI latency remain unmeasured. The first four-target
run had 13 empty polls per client and exceeded 500 ms before any UI processing.
One target exceeded 50 MiB relative to off by summed working set. Its peak
private bytes were under 39 MiB. CPU excludes production aggregation and IPC.
The concurrent simulated fan loop missed 0 of 720 deadlines in the ten cost
runs. No real GPU settings were written.

All successful query clients reported successful release, stop and close.
After uninstall, checks found no PresentMon service, product registration,
application or service directory, test processes or matching trace sessions.

## Offline SDK retention measurement

**The reader skipped samples without passing a gap to metric calculation.** This
fails the explicit-loss check at that boundary. The [live comparison](#reader-overrun)
also found silent loss. A large time delta alone cannot justify resetting
the lows or counting a stall.

The [probe](../../scripts/measure-sdk-retention.cpp) compiled the pinned
[shared ring](https://github.com/GameTechDev/PresentMon/blob/95d0312ab564d89f4b98278a3501ba347259f6cb/IntelPresentMon/Interprocess/source/ShmRing.h#L55-L99)
and the middleware's `ProcessNewFrames_` and `Update` methods. It used the
[default 1,000 slots](https://github.com/GameTechDev/PresentMon/blob/95d0312ab564d89f4b98278a3501ba347259f6cb/IntelPresentMon/PresentMonService/CliOptions.h#L23)
with realtime writes, no playback backpressure. Once full, the ring reserves four
slots for reader safety. A reader behind the retained range advances directly to
its first serial. The [service connection check](https://github.com/GameTechDev/PresentMon/blob/95d0312ab564d89f4b98278a3501ba347259f6cb/IntelPresentMon/PresentMonAPI2/PresentMonAPI.cpp#L69-L78)
checks for disconnection, not an overrun.

One synthetic target published one sample per millisecond. Two readers consumed
ticks 0 through 249 together. One continued polling every 250 ms and both drained
at the end of the burst. Three runs gave identical counts including warmup.

| New samples | Pause before burst (ms) | Regular reader | Delayed reader | Delayed reader boundary (ms) |
| ---: | ---: | ---: | ---: | --- |
| 250 | 0 | 500 | 500 | 249 → 250 |
| 996 | 0 | 1,246 | 1,246 | 249 → 250 |
| 997 | 0 | 1,247 | 1,246 | 249 → 251 |
| 1,000 | 0 | 1,250 | 1,246 | 249 → 254 |
| 1,250 | 0 | 1,500 | 1,246 | 249 → 504 |
| 996 | 254 | 1,246 | 1,246 | 249 → 504 |

The last two delayed readers received identical **entire timestamp sequences**.
The first missed 254 published samples. In the control the producer paused and
nothing was lost. Both ended at tick 1,499. Require an independent continuity
signal in a follow-up live trial. Compare a continuously draining reference against a
delayed reader and a real stall control, then verify the client marks only the
loss as interrupted and never calculates an interval across it.

### Reproduce the offline measurement

Use PowerShell and MinGW-w64 g++ 16.1 on Windows x64. Only the pinned Git objects
from the PresentMon clone below are needed. The commands read those objects
directly, ignoring any desktop benchmark edits. Stop on errors.

```powershell
$src = 'target/validation225/target/desktop224/upstream224'
$rev = '95d0312ab564d89f4b98278a3501ba347259f6cb'
$out = 'target/sdk225'
New-Item -ItemType Directory -Force $out | Out-Null
git -C $src show "${rev}:IntelPresentMon/Interprocess/source/ShmRing.h" |
    Select-Object -Skip 4 | Set-Content -Encoding ascii "$out/ring.inc"
git -C $src show "${rev}:IntelPresentMon/PresentMonMiddleware/FrameMetricsSource.cpp" |
    Select-Object -Skip 206 -First 42 | Set-Content -Encoding ascii "$out/reader.inc"
g++ -std=c++20 -O2 -I $out scripts/measure-sdk-retention.cpp -o "$out/probe.exe"
if ($LASTEXITCODE) { throw 'Build failed' }
& "$out/probe.exe"
```

The probe uses process-local vector storage, serial execution, synthetic clocks
and a timestamp sink in place of swap-chain calculations. It fails on a ring
access warning. It measures neither concurrent races nor final API output,
display accuracy, service cost or elapsed time. It opens no trace.

## Can a dedicated collector isolate slow readers?

**Yes for viewer delays. Capture continuity still needs a signal before metric
calculation.** A collector can drain each target independently of the viewers
and publish completed intervals into a bounded buffer. Sequence numbers assigned
there can only account for rows the collector received.

### Replay of the two desktop overruns

Use the [regular client's rows](#reader-overrun) as the collector output. Keep
the original poll numbers and row order. After publishing each poll, including
empty polls, drain a fast viewer. Drain a second viewer on the same schedule
except for polls 9–191 inclusive. Start both at sequence zero. Store each row
`s` at `s % capacity` with its zero-based sequence number when published.
For each viewer repeat these steps on each scheduled read, with `tail` the
number published.

1. Report `max(0, tail - capacity - next)` missing rows and advance `next` by that count.
2. Read through `tail - 1` in pages of at most 256 rows. Check each slot's sequence
   against `next` before incrementing it. At the end verify reads plus reported
   losses equal the total published for each viewer.

| Regular input | Rows published on polls 9–192 | Lost at 1,024 slots | Lost at 2,048 slots |
| --- | ---: | ---: | ---: |
| Run 1 | 1,479 | 455 | 0 |
| Run 2 | 1,470 | 446 | 0 |

The fast viewer lost zero rows throughout. At 2,048 slots the delayed viewer
caught up in six pages in both runs. Repeating with the **delayed SDK client**
as input, both viewers reported zero loss at either capacity. They inherited
the false stalls and missed all evidence of the 483 and 472 absent rows.

<details>
<summary>Replay inputs by poll, with process and frame identifiers removed</summary>

Each regular stream lists 208 row counts, 32 per full line starting at poll 1.
For the delayed SDK input keep polls 1–8, substitute zero rows for polls 9–191
and 996 for poll 192, then use the final 16 counts shown for that client.

```text
Run 1, regular
4 7 10 7 6 9 7 10 7 10 7 8 8 8 7 10 8 9 7 6 8 8 10 8 7 9 8 6 9 10 8 7
9 7 9 6 10 8 8 8 9 8 8 6 8 9 9 8 8 8 8 7 7 11 6 9 8 8 8 8 7 8 10 8
8 8 8 6 10 8 6 8 8 9 9 8 8 6 9 8 10 8 8 7 8 7 5 0 0 0 0 0 0 0 68 8
10 8 9 5 10 6 8 8 8 10 9 7 8 6 8 11 8 7 9 6 9 9 8 6 9 10 7 9 7 6 8 9
8 9 7 10 8 8 6 10 8 7 7 9 9 8 8 8 8 8 6 9 7 8 8 9 7 11 5 8 10 6 10 9
6 8 9 8 8 7 8 9 7 8 9 7 9 8 8 9 7 6 9 9 7 10 6 11 7 8 8 6 10 8 6 8
9 7 8 8 8 8 10 7 9 6 8 9 8 8 7 9
Run 1, delayed polls 193–208
9 7 8 8 8 8 10 7 9 6 8 9 8 8 7 9

Run 2, regular
3 8 8 7 9 7 10 8 7 8 10 6 9 6 7 9 7 8 11 7 7 9 6 8 8 10 6 10 8 6 8 8
10 8 8 8 8 8 6 8 9 0 0 0 0 0 0 0 65 6 10 6 10 7 9 6 10 6 8 10 7 9 8 8
8 8 7 7 10 6 8 9 9 8 8 8 8 7 9 5 9 8 8 8 9 6 10 8 8 7 8 8 9 8 7 10
8 8 7 6 10 9 8 8 9 8 7 8 8 6 8 10 6 9 7 9 8 7 9 8 8 8 8 7 7 10 7 8
8 9 8 6 11 7 6 9 8 9 8 8 8 6 7 10 8 9 8 6 10 8 7 9 8 8 6 9 7 8 8 10
8 8 8 8 8 7 7 10 8 8 8 6 10 5 9 8 6 10 8 8 10 8 6 8 10 8 6 9 8 7 8 10
8 8 5 10 8 8 6 8 10 8 8 6 11 9 1 7
Run 2, delayed polls 193–208
9 9 5 10 8 8 6 8 10 8 8 6 11 9 1 7
```

</details>

For a synthetic 1,000 FPS target, publish 250 consecutive rows per poll for
252 polls. The same pause accumulated 46,000 rows. At 2,048 slots the delayed
viewer reported 43,952 missing. At 60,000 slots it caught up in 180 pages.
Resuming instead at poll 249 accumulated 60,250 rows and reported 250 missing
at 60,000 slots. These are serial, in-memory counts with instantaneous reads.
They establish neither IPC throughput nor compliance with the 1 MiB message
limit. A live viewer needs spare read capacity to catch up while capture continues.

### Can a public SDK query detect the gap?

**No reliable signal in 2.6.1.** The [public statuses and metrics](https://github.com/GameTechDev/PresentMon/blob/95d0312ab564d89f4b98278a3501ba347259f6cb/IntelPresentMon/PresentMonAPI2/PresentMonAPI.h#L22-L148)
expose neither reader serials nor ETW loss counters. When the [reader advances past missing serials](https://github.com/GameTechDev/PresentMon/blob/95d0312ab564d89f4b98278a3501ba347259f6cb/IntelPresentMon/PresentMonMiddleware/FrameMetricsSource.cpp#L207-L239)
it emits no diagnostic. The [discard counter](https://github.com/GameTechDev/PresentMon/blob/95d0312ab564d89f4b98278a3501ba347259f6cb/IntelPresentMon/PresentMonAPI2/PresentMonDiagnostics.h#L98-L111)
counts discarded log messages. A zero cannot certify continuity.

[Dropped Frames](https://github.com/GameTechDev/PresentMon/blob/95d0312ab564d89f4b98278a3501ba347259f6cb/IntelPresentMon/metrics.csv#L36)
describes a present that never reached the display. The [service skips lost and failed presents](https://github.com/GameTechDev/PresentMon/blob/95d0312ab564d89f4b98278a3501ba347259f6cb/IntelPresentMon/PresentMonService/RealtimePresentMonSession.cpp#L290-L293).
Even the internal frame ID comes from a [global counter](https://github.com/GameTechDev/PresentMon/blob/95d0312ab564d89f4b98278a3501ba347259f6cb/PresentData/PresentMonTraceConsumer.cpp#L27)
[incremented at construction](https://github.com/GameTechDev/PresentMon/blob/95d0312ab564d89f4b98278a3501ba347259f6cb/PresentData/PresentMonTraceConsumer.cpp#L182-L190).
Other processes can therefore leave gaps in one target's IDs. Require separate
evidence for reader continuity and [trace session loss](https://github.com/GameTechDev/PresentMon/blob/95d0312ab564d89f4b98278a3501ba347259f6cb/PresentData/PresentMonTraceSession.cpp#L685-L705).
The internal trace query counts lost events, lost buffers and overflowed
presents. A change in a session counter cannot identify the affected target or
give an exact count of missing displayed intervals.

### Detecting a break before calculating durations

Repeat the [offline probe](#reproduce-the-offline-measurement) with this
instrumentation inside each synthetic `FrameMetricsSource`. Replace every
`fast.Update()` and `slow.Update()` in the trial with calls to `GuardedUpdate()`.
Print each reader's `skipped` total and the first tick and size of the remaining
sink in place of the original boundary and equality checks.

```cpp
size_t skipped = 0;
void GuardedUpdate() {
    const auto first = pStore_->frameData.GetSerialRange().first;
    if (first > nextFrameSerial_) {
        skipped += first - nextFrameSerial_;
        swapChains_.clear();
    }
    Update();
}
```

The fast reader reported zero throughout. For bursts of 250, 996, 997, 1,000
and 1,250 the delayed reader reported 0, 0, 1, 4 and 254 skipped raw samples.
After the 1,250 burst its fresh sink held 996 ticks beginning at 504. In the
254 ms pause control it retained all 1,246 ticks starting at zero. The serial
check distinguished the two cases with identical timestamps. Raw samples
cannot tell us how many displayed intervals were missed.

This check works here because no writer runs during a read. A live prototype
must detect overwrites during copying too. Instrument the producer and reader
before calculating durations, including [pending metrics displaced on insertion](https://github.com/GameTechDev/PresentMon/blob/95d0312ab564d89f4b98278a3501ba347259f6cb/IntelPresentMon/PresentMonMiddleware/FrameMetricsSource.cpp#L160-L167).
On uncertain capture continuity, mark an interruption for affected viewers,
discard any pending interval spanning the break and restart the lows. Silence
alone cannot establish healthy zero FPS. A viewer-only overwrite leaves the
collector's calculations and other viewers intact.

### Live interruption prototype on the desktop

**The direct trace reader distinguished the injected failures from a genuine
submission stall twice.** On the same
RTX 3080 Ti desktop, NVIDIA reported an inactive display. Two hardware Rally
runs submitted 272 and 276 presents without occlusion, but DXGI reported no
display advances and the reader saw no displayed rows. A temporary Windows
display power request did not resolve this. Treat both readings as unavailable.

The throwaway collector on local branch `prototype/225-trace-loss` (commit
`2b97406bd6cdadc513cc85731878fd7ae9366ddd`) uses the #224 PresentData build
and restores the pinned session implementation with a hook for delaying trace
processing. Each trial launches a fresh game and a uniquely named realtime
session. Filter by game PID, disable input and GPU tracking and use an 8 s
collection window. For the following runs disable display tracking and use
present start QPC. The game exited with its no-display error, which the runner
accepts only in submission mode with successful, unoccluded presents.

| Case | Interruption signal in runs 1 / 2 | Complete intervals | Longest interval (ms) |
| --- | --- | ---: | ---: |
| Baseline | None | 251 / 248 | 32.522 / 32.379 |
| Completed ring overwrite | 64 / 72 overflowed presents | 139 / 133 | 32.253 / 32.318 |
| Pending queue overflow | 64 / 64 queued timestamps discarded | 182 / 185 | 32.959 / 32.289 |
| Game sleeps 1,200 ms after present 120 | None | 210 / 207 | 1,204.671 / 1,208.680 |
| Stop owned trace at 4 s | Trace unavailable both times | 121 / 120 | 32.723 / 32.205 |
| ETW pressure | 1,767 / 1,730 lost session events | 233 / 231 | 32.190 / 32.289 |

Each failure produced one interruption after valid intervals. The collector
cleared its previous timestamp and pending queue before continuing or exiting.
On counter changes it also rejected the current batch and timestamps through
the QPC at detection. The two overflow cases and ETW pressure all produced
more intervals after the interruption. Exclude initial lost records before any
valid row, consistent with [PresentMon startup](https://github.com/GameTechDev/PresentMon/blob/95d0312ab564d89f4b98278a3501ba347259f6cb/PresentData/PresentMonTraceConsumer.cpp#L2168-L2189).
Each run closed the game and trace. No service installation or tuning was needed.

- With default flushing, the 32-slot completed ring overflowed even outside
  the intended delay and left no usable intervals. Request flushes every
  100 ms. Pause dequeue from 2.5 to 5.5 s while the trace thread continues.
  Other cases use 8,192 slots.
- For pending overflow, keep dequeuing but pause interval calculation from
  2.5 to 6 s with a 64-timestamp limit. This models a downstream queue.
- Delaying the trace callback for 2.6 s alone produced no ETW loss, even
  with 32 requested 4 KiB buffers and 10 ms flush requests. With those settings
  add 2,048 synthetic 1,300-character events via a temporary provider on this
  trace during the delay. The writes reported 1,766 / 1,729 errors. The session
  counters include test traffic and cannot attribute loss to individual games.

#### Repeat with the display active

On 30 December, NVIDIA reported the RTX 3080 Ti display active (621.47).
Repeat the six cases twice with display tracking enabled. Use the displayed
QPC timestamps for the single Rally swap chain. Every accepted trial recorded
DXGI display advances, zero occluded presents and automatic play.

| Case | Signal in runs 1 / 2 | Complete intervals | Longest interval (ms) |
| --- | --- | ---: | ---: |
| Baseline | None | 246 / 226 | 36.135 / 72.211 |
| Completed ring overwrite | 338 / 335 overflowed presents | 141 / 140 | 36.094 / 36.129 |
| Pending queue overflow | 64 / 64 discarded timestamps | 182 / 182 | 36.108 / 47.200 |
| Game sleeps 1,200 ms | None | 210 / 209 | 1,208.362 / 1,202.813 |
| Stop owned trace | Trace unavailable both times | 121 / 111 | 38.870 / 100.022 |
| ETW pressure | 1,768 / 1,478 lost session events | 229 / 214 | 50.005 / 72.224 |

Each injected failure produced one interruption. Both overflow cases and ETW
pressure resumed with fresh intervals. Neither baseline nor game pause produced
an interruption. The overflow counter covers the consumer before output filtering.
The ETW loss counts equalled the failed synthetic writes in both runs. This
shows a response to session loss even when no game event is known to be lost.
Neither counter measures missing displayed frames for this game.

Exclude the first stop and pressure attempts because the immediate
`logman.exe query -ets` cleanup check failed. Separate queries found no test
traces. For their replacements and round two, wait 500 ms before querying
and retry failed queries up to five times at that interval. The collector
and game binaries stayed unchanged. All 12 accepted runs confirmed shutdown.
A final check found zero test processes and zero matching traces.

The experiment covers PresentData's completed ring and a prototype queue.
It does not exercise concurrent reads of the SDK shared ring, prove the timing
of late ETW loss notifications, or deliver interruptions over IPC. The
[next experiment](#direct-reader-accuracy-and-client-delivery) adds a separate
client and a comparison against game-side display statistics.

These commands are limited to the original workspace. The prototype branch
is local and its runner pins the exact Rally executable hash from the existing
[desktop kit](#reproduce). A fresh build can have a different hash. On the
prototype branch, run from the repository root with PowerShell 7. The build
runs an offline control that checks a known break and an intact pause.
Run each live command twice, checking trace cleanup and the aggregate results.
The first live command requires a visible desktop.

The pinned runner queries immediately. To reproduce the revised display
cleanup check, make a copy alongside `run.ps1` and replace the first
`$list=logman.exe query -ets` in its `finally` block with the loop below.
Keep the following exit-code and session checks. Use that copy for the
display command after the first four cases. Leave submission runs unchanged.

```powershell
for ($i = 0; $i -lt 6; $i++) {
    Start-Sleep -Milliseconds 500
    $list = logman.exe query -ets
    if (!$LASTEXITCODE) { break }
}
```

```powershell
pwsh -NoProfile -File scripts/prototype225/build.ps1
foreach ($source in 'display','submissions') {
    Push-Location
    try {
        ./scripts/prototype225/run.ps1 -Modes base,ring,pending,stall,stop,etw -Source $source
    } finally {
        Pop-Location
    }
}
```

## Direct reader accuracy and client delivery

**Fail the independent accuracy comparison.** The matched 1% low in the
second repeat exceeded the 2% error limit. The two sources disagree about
when some frames appeared. The separate client received the expected
interruptions in the controlled trials. Keep production blocked.

On 30 December use the same active desktop, hardware D3D11 window, driver
and direct reader as above. The local `prototype/225-trace-loss` commit
`10dd7a330cf86c3b270f1e3939702168543dc239` adds an instrumented Rally build,
a collector that emits timestamps and rates, and a Node 26 client.

### Comparison with game-side display statistics

For 48 seconds bracket each Present with QPC reads and log its last present
count. Poll [DXGI frame statistics](https://learn.microsoft.com/en-us/windows/win32/api/dxgi/ns-dxgi-dxgi_frame_statistics)
at roughly 1 ms intervals during the game's wait. Use SyncQPCTime only when
SyncRefreshCount equals PresentRefreshCount. This gives a separate software
timing reference for that refresh. It cannot establish physical scanout.

Match each collector present start to exactly one call bracket, then use its
present count to look up the DXGI observation. All starts matched calls.
Require adjacent collector frames in the same uninterrupted stream, consecutive
present IDs and increasing times on both sides. Never subtract across a missing
observation. Pool only these matched durations for the comparison, using the
same rounded-up slowest fractions as above. Errors are absolute relative to
DXGI. Each rate triple gives average FPS, 1% low and 0.1% low in FPS.

| Run | Matched intervals / total | Collector | DXGI | Absolute error (%) |
| --- | ---: | ---: | ---: | ---: |
| Pilot | 1,364 / 1,495 | 31.299 / 14.364 / 11.246 | 31.288 / 14.441 / 11.428 | 0.036 / 0.532 / 1.596 |
| Repeat 1 | 1,230 / 1,311 | 29.776 / 10.152 / 7.580 | 29.778 / 10.196 / 7.660 | 0.006 / 0.434 / 1.043 |
| Repeat 2 | 1,264 / 1,304 | 28.395 / 8.965 / 5.714 | 28.397 / 8.342 / 5.669 | 0.006 / **7.472** / 0.795 |

The pilot polled for 30 ms per submission. The repeats allowed another 90 ms
when the observation was still missing. This changes game pacing. In repeat 1
the collector's full 1% low was 7.889 FPS. Restricting it to matched intervals
raised it to 10.152. The longest contiguous matches were 107, 166 and 439
intervals. None independently verifies a continuous 1,000-interval low.

For each matching endpoint with a full contiguous second on both clocks,
calculate FPS separately over intervals ending in the preceding second.
Differences exceeded 1% at 5/554, 6/458 and 38/888 endpoints respectively.
In repeat 2 the largest DXGI timestamp offset was 77.722 ms. Adjacent
durations there were 61.124 and 83.329 ms in the collector versus 136.112 and
11.112 ms in DXGI. The logs cannot determine which source timed that change
correctly. Resolve this discrepancy before accepting the lows.

### Interruption delivery to a separate process

The client launches the collector and consumes its anonymous stdout pipe.
An interruption clears both histories and increments the stream generation.
The client checks the interval count at each interruption, rejects frames and
rates from an unexpected generation, rebuilds intervals from adjacent ticks
and compares each available rate. It requires missing lows until 100 or 1,000
fresh intervals respectively. Across the three accuracy trials it checked
1,106 FPS readings, 1,020 1% lows and 258 0.1% lows. Maximum relative error
against the calculation from the same timestamps was below 0.000001%.

The first 32-slot ring trial triggered 11 counter changes and failed the
single-interruption check. The client observed all 11. Increase the ring to
128 slots for the same deliberate three-second pause. In two rounds of
eight-second display trials the following counts are completed client intervals
before the break and at exit.

| Injection | First round | Second round |
| --- | ---: | ---: |
| Ring overwrite | 73 → 141 | 73 → 142 |
| Pending queue overflow | 73 → 183 | 72 → 189 |
| Trace stop | 120 → 120 | 121 → 121 |
| ETW pressure | 76 → 231 | 77 → 232 |

Each injection produced exactly one interruption. The three recoverable
cases resumed in a fresh generation. No frames followed a stopped trace.
Both baselines and both genuine pauses (1,213.910 and 1,211.148 ms) produced
no interruptions. Final checks found no test processes or traces. This tests
ordering on one private pipe. Production IPC, isolation between users, slow
client backpressure and delayed source notifications remain unverified.

### Replay the interruption counts without a desktop

The [interruption sequences](../../scripts/fixtures/capture225/interruptions.json)
retain durations and break reasons from the separate client's two rounds.
The final digit identifies the round, except for `ring32`, the rejected
32-slot trial. Each number is a complete interval in 100 ns ticks.
Each string marks an interruption before the next interval. The ring
and pressure tests both reported `counter`. No interval spans a break.

1. Count numbers up to each string and then through the end of the array.
   Compare these cumulative counts with the table above. Consecutive
   strings count as separate breaks even when no new interval arrived.
2. Check that `ring32` has 11 breaks. Each regular ring, pending, stop and
   pressure sequence has one. Neither baseline nor stall has a break.
3. Divide the largest number in each stall sequence by 10,000 to obtain
   milliseconds. Check that each stop sequence ends with `"trace"`.

These sequences reproduce interval counts and stall lengths. They omit
process IDs, absolute timestamps, counters and rate messages. They cannot
independently prove trace cleanup or the timeliness of a notification.

### Reproduce the client comparison

Use the same original workspace and kit as above with the newer local prototype
commit. Build once and run the remaining commands twice. The pilot used a shorter
wait as described above. Keep raw logs local. The example selects the newest
accuracy log immediately after the run.

```powershell
pwsh -NoProfile -File scripts/prototype225/build.ps1
Push-Location
try {
    ./scripts/prototype225/run.ps1 -Modes base,ring,pending,stall,stop,etw,accuracy
} finally {
    Pop-Location
}
$log = Get-ChildItem target/validation225/loss225/*.pipe |
    Sort-Object LastWriteTime -Descending | Select-Object -First 1
node scripts/prototype225/compare.mjs $log.FullName
```

## Third timing source on the active desktop

**Keep the accuracy gate closed.** The discrepancy persists with complete
matches. Desktop observation changed the conditions of the comparison and
could not identify which clock best represents physical display changes.

On 30 December use the same 48-second Rally comparison, desktop and driver.
Write the submission number and its bitwise complement into 32 black or white
pixels inside the game. Verify sequential present counts starting at one.
Read only this strip into CPU memory and retain numeric observations locally.
Use the same call brackets, equal refresh counts and consecutive IDs as above.

### Desktop Duplication

Try [LastPresentTime](https://learn.microsoft.com/en-us/windows/win32/api/dxgi1_2/ns-dxgi1_2-dxgi_outdupl_frame_info)
for the first desktop update carrying each marker. Exclude accumulated updates.
Running the reader in the game and then in a separate process produced 700 and
1,113 lost-present interruptions respectively, both with zero reported ETW
event and buffer loss. Both failed the continuity check. Exclude both from
accuracy comparisons. The cause of those lost presents remains unresolved.

### GDI observation and controls

Run with the marker but no reader, then twice with a separate GDI reader, then
again without a reader. For each new valid marker, record the QPC just before
the last read of its predecessor and just after the first read of the new ID.
Use a nominal 1 ms wait between synchronous 32-pixel BitBlt reads. If two
successive observation ranges are [a,b] and [c,d], compare the interval with
[c−b,d−a]. These ranges describe observation uncertainty on the desktop.
GDI may itself perturb composition and provides no physical scanout timestamp.

| Reader | Matched / total intervals | Longest contiguous match | Maximum DXGI minus PresentMon timestamp (ms) | Relative error (%) average / 1% / 0.1% |
| --- | ---: | ---: | ---: | ---: |
| Off before | 1,386 / 1,426 | 573 | 77.732 | 0.007 / 2.402 / 22.959 |
| GDI 1 | 1,532 / 1,532 | 1,532 | 5.485 | 0.006 / 0.041 / 0.011 |
| GDI 2 | 1,533 / 1,533 | 1,533 | 5.481 | <0.001 / 7.707 / 7.762 |
| Off after | 1,479 / 1,489 | 1,211 | 41.625 | 0.006 / 3.592 / 5.988 |

Errors compare PresentMon with the game-side DXGI statistics on matched
intervals. All four runs had zero collector interruptions. GDI observed all
matched changes in both of its runs. In GDI 2 the slowest 16 PresentMon
intervals averaged 36.119 ms. DXGI averaged 33.334 ms for those same IDs.
This 2.785 ms difference accounts for nearly all the 1% low disagreement
even before independently ranking DXGI intervals. Median observation range
widths for durations were 13.050 and 10.567 ms. In each run both durations
fit the GDI range for all 16 slowest PresentMon intervals. No individual
three-way match had a PresentMon versus DXGI difference of 10 ms or more.

In the final control, restricting the comparison to the longest uninterrupted
match still gave a 0.1% low of 15.997 versus 16.744 FPS, a **4.459% error**.
Missing matches alone cannot explain the failure. At the largest timestamp
offset in that run, adjacent intervals were 36.103 and 47.234 ms versus
77.778 and 8.334 ms. The larger shifts returned with the reader off. Avoid
choosing a collector from the instrumented runs alone. A physical reference
that can identify displayed frame IDs with sub-millisecond timing would help
resolve the discrepancy without reading back the Windows desktop.

### Replay every uninterrupted 1,000-interval window

**The disagreement survives changing the window.** In the second GDI run,
both lows failed in every eligible window. With the reader off again, the
1% low still failed in 167 windows. The clocks agreed on average FPS within
1% throughout the eligible windows. This cannot tell us which clock was right.

The [seven paired inputs](../../scripts/fixtures/capture225) contain only
duration pairs in 100 ns ticks, in observation order. The first value comes
from the direct reader, the second from DXGI. For each recording, require a
10 MHz clock, no reported interruptions and a unique game call bracket for
each captured present start. Match DXGI as in the
[game-side comparison](#comparison-with-game-side-display-statistics).
Write one pair per adjacent change with consecutive IDs and both clocks
increasing. Write `null` for any unmatched interval. Never join across it.
The pilot, first two repeats and first marker control had no uninterrupted
run of 1,000 intervals and therefore supply no eligible windows. To check
the pooled comparisons above, keep all non-null pairs in each file and
rank each column independently. For each fraction use the rounded-up
sample count divided by the sum of the selected durations in seconds.
Removing nulls here pools completed intervals without forming new ones.
The files omit the original timestamps, so they cannot verify the initial
matching of process and display events.

Run from the repository root with Node 26. No Windows kit or raw trace is
needed. Each output line corresponds to one input file.

```powershell
node scripts/validate-frames.mjs scripts/fixtures/capture225/pilot.pairs.json
node scripts/validate-frames.mjs scripts/fixtures/capture225/repeat1.pairs.json
node scripts/validate-frames.mjs scripts/fixtures/capture225/repeat2.pairs.json
node scripts/validate-frames.mjs scripts/fixtures/capture225/before.pairs.json
node scripts/validate-frames.mjs scripts/fixtures/capture225/gdi1.pairs.json
node scripts/validate-frames.mjs scripts/fixtures/capture225/gdi2.pairs.json
node scripts/validate-frames.mjs scripts/fixtures/capture225/after.pairs.json
```

Slide by one interval. For each clock independently use all 1,000 durations
for average FPS, the longest ten for the 1% low and the longest one for
the 0.1% low. Convert each mean duration to a rate. Count absolute relative
errors against DXGI **above** 1%, 2% and 2% respectively. Each cell gives
the count outside tolerance and the worst error in percent.

| Trial | Windows | Average FPS | 1% low | 0.1% low |
| --- | ---: | ---: | ---: | ---: |
| GDI 1 | 533 | 0 / 0.0092 | 0 / 1.5544 | 0 / 0.0396 |
| GDI 2 | 534 | 0 / 0.0090 | 534 / 7.7127 | 534 / 7.7716 |
| Reader off after | 212 | 0 / 0.0178 | 167 / 3.1358 | 0 / 0.0297 |

These overlapping windows share observations. They measure sensitivity to
window placement and cannot count as independent trials. In the last run
each window uses a single worst duration for the 0.1% low. The 1,211-interval
comparison above uses two, so its failure still stands. The fixed sample
count here does not change the live time windows.

### Reproduce the marker trials

Use local prototype commit `4a9308c5997c907d0519862dd6c9553b62fcd51b` with
the same kit. It contains the separate-process readers. The early in-process
attempt was discarded. The optional `duplicate` mode failed continuity and
stops the runner. Keep it separate from the following sequence.

```powershell
pwsh -NoProfile -File scripts/prototype225/build.ps1
pwsh -NoProfile -File scripts/prototype225/gdi.ps1
foreach ($reader in 'off','gdi','gdi','off') {
    Push-Location
    try {
        ./scripts/prototype225/run.ps1 -Modes accuracy -Reader $reader
    } finally {
        Pop-Location
    }
    $log = Get-ChildItem target/validation225/loss225/*.pipe |
        Sort-Object LastWriteTime -Descending | Select-Object -First 1
    node scripts/prototype225/compare.mjs $log.FullName
}
```

## Offline simulator and recovery walkthroughs

For the maintained equivalents in this checkout, use the
[offline service walkthrough](../testing.md#offline-service-walkthrough)
and `node --test scripts/validate-frames.test.mjs`. They exercise stalls,
loss, recovery and arithmetic without the original browser prototype.
The table below records the earlier browser observations only.

The single-stream simulator on local branch `prototype/225-frame-simulator`
at `8783f644dc737f67d0e6f75308af5f1c187958a3` runs without a collector, GPU,
service or network. Open `crates/sol-gui/prototype-225.html` on that branch in
Edge. Each walkthrough starts from an empty series after pressing Start.
Use the event log to check virtual time. The chart shows peak durations per
quarter second. Calculations use all completed intervals.

| Walkthrough | Observed result |
| --- | --- |
| Lows | A 1.2 s stall contributed its full duration and aged out after 60 s. |
| Zero or missing | Healthy idle gave 0 FPS and no frame time. Silence cleared all readings. |
| Recovery | After 10 s of frames, failed retries at 11, 16 and 46 s led to manual retry. Fresh evidence rebuilt the lows. |
| Burst | A minute at 1,000 FPS retained 60,000 intervals. A dropped submission added none. Restart cleared the series. |

In headless Edge, compared count, FPS, mean and both lows at every guided
step with `readings` in [the offline validator](../../scripts/validate-frames.mjs)
using the simulated intervals and explicit quiet evidence. A difference in
floating-point operation order on the stall disappeared after dividing by
the mean in both calculations. Separately checked the 99/100 and 999/1,000
boundaries and the first second of timestamps against rounded 100 ns ticks
at 30, 60, 120, 240 and 1,000 FPS. All passed. The walkthroughs exercise a
controlled model. They do not verify capture accuracy, real retry scheduling,
production GUI integration or client isolation.

## Reproduce

Run `node --test scripts/validate-frames.test.mjs` for the offline checks. They need
neither the desktop kit nor a GPU. The other commands are manual. Use PowerShell 7
from the repository root on a non-admin unlocked x64 desktop with existing Performance
Log Users membership, Git 2.56, Visual Studio 2026 Build Tools (v145), .NET 10, Rust
1.88 and Node 26. Use a fresh ignored build directory. Keep the four small windows
visible and don't move the mouse into them. Use only your own locally built kit.

The prototype lives on `prototype/224-presentmon`. If your clone lacks the commit
used by `git archive` below, fetch it with `git fetch origin prototype/224-presentmon`.

```powershell
$root = 'target/validation225'
$src = "$root/crates/sol-service/prototype-224"
$desktop = "$root/target/desktop224"
$kit = "$desktop/kit"
New-Item -ItemType Directory "$desktop/kit"
git archive -o "$root/prototype.tar" a3320a7c01ac90e9209b9efdcf4c9d8cd6192ad9 crates/sol-service/prototype-224
tar -xf "$root/prototype.tar" -C $root
git apply --unidiff-zero --directory=$src scripts/measure-frames.patch
git clone --depth 1 --revision=95d0312ab564d89f4b98278a3501ba347259f6cb https://github.com/GameTechDev/PresentMon.git "$desktop/upstream224"
git clone --depth 1 --revision=ebef1e929807629befafbb2918ea1a08c7194554 https://github.com/USCiLab/cereal.git "$desktop/cereal224"
git clone --depth 1 --revision=6dd38b8a1dbaa7863aa907045f32308a56a6ff5d https://github.com/cameron314/concurrentqueue.git "$desktop/headers224/concurrentqueue/moodycamel"
pwsh -NoProfile -File "$src/build-desktop-reader.ps1"
dotnet restore "$src/Trial.csproj" -r win-x64
dotnet publish "$src/Trial.csproj" -c Release -r win-x64 --self-contained true --no-restore -o $kit
pwsh -NoProfile -File "$src/build-rally.ps1"
cargo build --locked -p sol-service --example frame_deadlines
```

Fetch the [2.6.1 x64 console](https://github.com/GameTechDev/PresentMon/releases/tag/v2.6.1)
into the kit as `PresentMon-2.6.1-x64.exe`. Verify Intel's Authenticode signature and the
published SHA-256 `809c339627136cb618b1c702a330045614d90bed42a9a4c74f0d817d8142845a`.
Stop on any error. The probe drives the actual queue between dispatches. The long
trial uses one window. Each short run prints the path of a new directory with local
logs. Do not publish raw logs containing PIDs or game data.

```powershell
& "$kit/Trial.exe" capacity
$env:SOL225_LONG = '1'
try {
    pwsh -NoProfile -File "$src/desktop-reconnect.ps1" -DisplayOnly -Schedule fixed0 -FlushMode during -Rally *> "$root/aggregate.log"
    if ($LASTEXITCODE) { throw 'Inspect the failed long run' }
} finally {
    Remove-Item Env:SOL225_LONG
}
node scripts/validate-frames.mjs "$root/aggregate.log"
foreach ($mode in 'off','idle','one','four','four','one','idle','off') {
    pwsh -NoProfile -File scripts/measure-frames.ps1 -Mode $mode
    if ($LASTEXITCODE) { throw 'Inspect the failed trial' }
}
pwsh -NoProfile -File scripts/measure-frames.ps1 -Mode one -Slow
```

The runner prints the process summary, two streams per active target and four
game summaries. To recheck, pass the run's `trial.json`, `stream*.log` and
`game*.txt` files by individual path to `node scripts/validate-frames.mjs`.
Use only completed trials with both stop checks, peer continuity and final cleanup
confirmed. No test command creates a service or changes a GPU setting.
