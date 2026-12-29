# PresentMon capture validation, 29 December 2026

**Keep production blocked.** In [#225](https://github.com/jwh3times/speed-of-light/issues/225)
the modified console delivered accurate interval arithmetic for Rally. Its current delivery
queue cannot carry sustained 1,000 FPS. The measured desktop pipeline exceeded both resource
budgets, and a slow viewer missed the latency target. The SDK has no qualifying live result.
These findings apply to the trial configuration. They do not rule out a different controller
or establish the cost of the reader alone.

## What ran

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
No such service was present or installed. The [frame query](https://github.com/GameTechDev/PresentMon/blob/95d0312ab564d89f4b98278a3501ba347259f6cb/IntelPresentMon/PresentMonMiddleware/FrameMetricsSource.cpp#L205-L289)
can drain multiple frames per call. It moves the cursor forward when the first retained
serial exceeds the requested one. The [API](https://github.com/GameTechDev/PresentMon/blob/95d0312ab564d89f4b98278a3501ba347259f6cb/IntelPresentMon/PresentMonAPI2/PresentMonAPI.cpp#L503-L534)
returns a count and status. That path alone does not prove the client can detect skipped
observations. Reusing the same 64-row delivery queue would retain the capacity failure.

**Every live gate in the table is missing for the SDK.** Before adopting it, repeat the
same matrix in an isolated installation including Intel's service and middleware in the
resource totals. Force a slow consumer to overrun retention and require a visible gap.
Verify startup rights, client isolation and behavior after the sole trace owner dies.
No SDK installation or privilege changes are part of this benchmark.

Both collectors still lack Windows 10 22H2, DX9/10/12, Vulkan, OpenGL, borderless and
exclusive modes, CPU- and GPU-bound commercial games, frame generation, live loading
stalls, focus/resolution transitions, automatic restart, multiple real users and verified
coverage of arbitrary game targets. Repeated Rally launches are fresh processes. They
do not demonstrate automatic recovery. Resolve the failed gates or obtain a maintainer
decision before production.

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
