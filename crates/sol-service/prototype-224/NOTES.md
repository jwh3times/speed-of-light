# Prototype 224 • Can an unelevated client see displayed frames?

**[Use display-only capture for the next measurement](#prototype-decision).**
In [run J](#the-blocked-output-loop) a wait for flip frame type held up
333 completed events. A burst then filled the 64-row delivery queue.
With classification disabled, all 12 comparison streams finished without
deferrals. [Rally](#standalone-game) added four game streams on the desktop.
[Run T](#rally-through-localservice) confirmed 120 displayed intervals
from Rally through LocalService across a viewer disconnect and reconnect.

**LocalService captured displayed intervals from a separate Direct3D app when a
[desktop verifier](#desktop-verifier) checked the target with the client's rights.**
That result depends on trusted one-time setup. LocalService alone could not verify
either the [standalone app](#separate-direct3d-process) or the
[game](#windows-11-localservice-and-separate-game). The verifier worked for
the standalone app and Rally. Selection of arbitrary games remains unproven.
[Targeted cancellation](#targeted-cancellation) reduced observed cleanup
after refusal from roughly four seconds to 110 ms on disconnect and 64 ms on
target exit. The competing desktop capture continued through both interruptions.
After [abrupt broker exit](#abrupt-broker-exit) a surviving restricted helper
confirmed cleanup in 46 ms. Waiting for the collector timer took 3,921 ms.
With [both owners gone](#joint-broker-and-helper-loss), the collector
removed its trace after about four more seconds in two disposable guests.
**Cleanup failed when [PresentMon itself exited abruptly](#abrupt-collector-exit).**
Both disposable guests still reported a running ETW session after the workload.
The [service-owned trace](#service-owned-trace) follow-up cleared the session
in 2 ms after reader loss in both guests. The reader was a modified build.
**[When the service crashed](#controller-crash), the trace survived.**
The restarted service refused capture and left the occupied trace alone.
A [restricted helper](#restricted-helper-after-controller-loss) that
received the original controller value before the crash confirmed cleanup
in 3 ms and 1 ms. It refused a late request after another capture reused
the name. In [two follow-up runs](#delayed-cleanup), a read-only query
through the old handle identified the replacement. An earlier identity
check alone cannot justify a later cleanup request.
The [single-owner simulation](#coordinating-cleanup-and-restart) grouped
64 overlapping requests into one cleanup and one restart in each of 1,000
mixed rounds. A missed deadline blocked further work.
The [recovery simulation](#recovery-after-a-timeout) waited for the
outstanding operation to finish and required a fresh observation.
It never replayed the old restart request.
The [process comparison](#when-the-caller-or-owner-disappears) separated
a missing caller from a missing owner. Only a helper that controlled the
work from the start could recover while the child remained silent.
The [Windows session lifetime review](../../../docs/research/etw-session-lifetime.md)
explains which assumptions the ETW contract supports. A controller ID
expires when its session stops. Never reuse it to identify a later capture.
In the [GPU control trial](#capture-failure-and-gpu-control), every
simulated device status matched the run with capture disabled, even
when a stop was still pending at service shutdown.
The [live viewer trial](#viewer-disconnect-and-fresh-capture) confirmed
cleanup and a fresh start in both Windows guests. The independent capture
kept receiving events. In the [Windows 11 comparison](#windows-11-live-reconnect)
the viewer acknowledged three live displayed intervals before disconnect
and three after reconnect under the same restricted LocalService controller.
In the [continuous delivery trial](#continuous-delivery-and-withdrawal),
LocalService cleared every queued interval at the two tested interruptions.
The longest gap between batch acknowledgements was 562 ms.
The [timing and pending write trial](#frame-timing-and-disconnect-during-a-write)
found the next batch ready well before the scheduled check on every
measured follow-up. The earlier 562 ms gap did not recur. All five
interrupted writes ended without a complete receipt.
The [offline comparison](#fixed-dispatch-deadlines) brought the median
update gap from 264 to 250 ms with fixed deadlines. Frame latency improved
when we delayed acknowledgements by 50 or 200 ms. At the recorded pace
the 95th percentile rose by about 2 ms.
The [live comparison](#live-dispatch-deadlines) found shorter median gaps
with fixed checks, but the replay missed bursts of late rows. Four fixed
clock attempts hit the 64-row limit. Keep the schedule decision open.
In the [reader timing trial](#reader-timing-and-continuous-flushing),
continuing to flush during slow replies reduced routine delays. A
1,419 ms stall still occurred before CSV formatting.
This branch is disposable. Earlier experiments appear first. Their decisions
describe the evidence at the time. See the [final decision](#prototype-decision)
for the outcome of [#224](https://github.com/jwh3times/speed-of-light/issues/224).

## Run it

Open [the interactive walkthrough](capture-prototype.html) directly for a simulated explanation.
It runs entirely in memory and requires no Windows permissions.

For the live trial use an unlocked Windows x64 desktop with an active display, the .NET 10
SDK and an **already authorised, unelevated** Performance Log Users account. No service install,
membership change, driver operation or runtime download is part of this trial. Do not run it
as administrator. Prepare the [Intel console](https://github.com/GameTechDev/PresentMon/releases/tag/v2.6.1)
once as `target/PresentMon-2.6.1-x64.exe` at the root of this worktree.
Check the Authenticode signature and compare the file to the published asset digest before use.
The broker rechecks SHA-256 before launch.

```text
809c339627136cb618b1c702a330045614d90bed42a9a4c74f0d817d8142845a
```

From the worktree root run

```powershell
dotnet run --project crates/sol-service/prototype-224 -- demo
```

Two small windows appear for the trial. The client starts a separate broker process and
requests one target over a current-user pipe. The broker alone launches the main collector.
The GPU side is a 250 ms timer standing in for a control tick. No real service or GPU control
API is loaded. The tick count is only a liveness indicator. It cannot certify fan deadlines.

Replace `demo` with any mode below. Output stays in the terminal.

| Mode | What to look for |
| --- | --- |
| `off` | Only query the trial trace. Windows status 4201 means absent. |
| `--pid 1234` | Select your own running game by PID for five seconds. Substitute a live PID. |
| `zero`, `stale`, `exited` | A zero PID, deliberately wrong creation time or ended target fails before collection. |
| `counters` | Probe the optional ETW status lines of the pinned release. |
| `flush`, `early` | Request a flush about every 100 ms after the CSV header, or from startup. Each run gets a fresh GUID in its own trace name. |
| `fast` | As `early`, requesting a 50 ms period to leave room for client refresh. |
| `compete` | An independent ten-second peer trace stays alive through the main trial and expires on its own. |
| `cancel`, `failure` | Stop consuming after 20 rows, or inject a reader error there. Failure should exit nonzero. |

## Scope and evidence

The CLI checks the broker PID. The broker obtains the client PID from Windows and compares
the caller and target token owner and session to its own. It holds the target handle and
checks creation time to reject reuse. The trial checks the collector token after launch.
On this Windows 11 x64 machine the active account already had Performance Log Users enabled,
medium integrity and Administrators marked deny-only. The client, broker and collector were
in the same session, with the same user and no active administrator role. The collector had
Performance Log Users enabled. No group was added. This establishes sufficiency for this
account. It does not establish the minimum token for a restricted service child. Access
denial fails closed. No second real user or session was available for a cross-user trial.

Use a separate named trace, a single nonzero PID, stdout, no console stats, no input or GPU
timing, frame-type tracking, QPC milliseconds, v2 metrics, an 8,192-event circular buffer
and a five-second timer with automatic termination. See `Collect` for the exact options.
The reader consumes every available row, forwards selected samples and prints the header.
It checks the PID, groups intervals by swap chain, and reports anonymous surface numbers.
The observed header was

```text
Application,ProcessID,SwapChainAddress,PresentRuntime,SyncInterval,PresentFlags,AllowsTearing,PresentMode,FrameType,CPUStartQPCTime,FrameTime,CPUBusy,CPUWait,DisplayLatency,DisplayedTime,AnimationError,AnimationTime,MsFlipDelay
```

No process names, CSV or ETL files are saved. ETW itself can observe system events outside
the target. PID filtering applies to collector output.

- The default header in the first trial had `MsBetweenDisplayChange` but lacked
  `DisplayedTime`. The reader refused it. PresentMon also reported 330 overflowed presents
  with the default buffer. Using `--v2_metrics` supplied `DisplayedTime`.
- Time one completed frame using a positive `DisplayedTime` in milliseconds. Count `NA`
  separately as undisplayed. A zero duration is inconclusive. Never infer application FPS
  from `FrameType` alone. The [CSV writer](https://github.com/GameTechDev/PresentMon/blob/v2.6.1/PresentMon/CsvOutput.cpp#L48-L65)
  can label repeated or unclassified frames as application frames.
- Read ETW event and real-time buffer loss counters with a query to
  [ControlTraceW](https://learn.microsoft.com/en-us/windows/win32/api/evntrace/nf-evntrace-controltracew).
  The optional `--track_etw_status` produced separate status lines, including
  `OverflowedPresents`, before the CSV header. Collector overflow is distinct from ETW loss.
  A warning at exit can invalidate already forwarded samples. Zero queried losses cannot
  prove the target was healthy through a silent period or at the end of the trace.
- The original console demo drains to PresentMon's own deadline on cancellation or failure. It does not issue
  a stop command by name. This avoids stopping someone else's trace but delays cleanup.
  Abrupt termination of the entire process tree and recovery of orphaned sessions are unproven.

## Observations

On this desktop the broker and client exchanged real intervals without injection, kernel
components or changes to group membership. The workload was two WPF windows within one
process, one updating every rendering callback and one every fourth. No game was available
for a matched run. The console warned about limited visibility of other accounts and
short-lived processes. Selection uses PID and creation time, never the name.

One early run produced 1,859 rows, including five undisplayed. The two swap chains yielded
1,484 intervals averaging 3.345 ms and 370 averaging 13.341 ms. Another run with status
enabled saw four swap chains (32, 8, 453 and 113 intervals) for the two windows, plus one
undisplayed row. The 13 ETW queries and four status reports showed no loss. Do not infer
window identity from the number of swap chains. Some earlier attempts yielded only
undisplayed rows (38 of 38 in one case) with no reported loss. The broker withheld a result.
The visible workload now requests an active display once, without changing a power setting.

For these five-second trials the broker estimated the time since display ended by subtracting
`CPUStartQPCTime + DisplayLatency + DisplayedTime` from the reader's QPC clock, all in ms.
First delivery is time since collector startup in the broker. The table includes startup.
Each row is one run. Reader counts exclude NA and any data drained after the polling loop
ends. These are estimates for the collector alone, before IPC delivery and UI refresh.

| Mode | Intervals | First delivery (ms) | Median age (ms) | p95 (ms) | Max (ms) |
| --- | ---: | ---: | ---: | ---: | ---: |
| counters | 606 | 1,523 | 833.6 | 1,182.7 | 1,274.1 |
| demo | 2,224 | 1,130 | 905.8 | 2,515.6 | 2,761.1 |
| flush | 2,107 | 1,117 | 261.4 | 838.7 | 1,073.4 |
| early | 2,080 | 252 | 248.8 | 316.9 | 330.2 |
| early | 2,111 | 351 | 270.2 | 322.7 | 344.1 |
| fast | 2,228 | 259 | 196.5 | 256.2 | 265.8 |
| fast | 2,239 | 245 | 193.8 | 259.6 | 365.1 |

The default stream arrived in bursts. Waiting for the header before starting explicit ETW
flushes still left the first batch late. Starting immediately helped. The two early runs
each made 46 successful flush requests. Fast made 48 and 51. Polling and scheduling mean a
requested period of 50 ms does not guarantee 20 requests per second.

## Refusal, coexistence and shutdown

- Zero, stale creation time and exited target were rejected before collection. Stale simulates
  reuse. Cross-account, cross-session and unreadable tokens still need live negative trials.
- A second PresentMon process targeting the same PID was active before and after the main
  five-second capture. The main reader saw 1,366 rows, one undisplayed, and the peer stopped
  independently at ten seconds. No takeover flag was used.
- Cancellation and an injected reader failure each ended consumption at 20 rows and the
  trace was absent after draining. Disabled mode only queried and reported 4201. Subsequent
  checks found no leftover trial process or trace. Loss handling in the walkthrough is
  simulated. No live ETW buffer loss was forced.

## Initial decision before the isolated trial

Keep the pinned console with a per-run trace name and early flushes (`fast`) as the
candidate for [#225](https://github.com/jwh3times/speed-of-light/issues/225). The slower
`early` mode is a useful cost comparison. Even a 365 ms reader delay leaves only 135 ms of
the 500 ms budget. A 250 ms refresh could miss that. Measure the entire path and cost of
flushing. These short observations do not qualify a production collector.

**First resolve the collector identity.** Trial a restricted service-side child in an
isolated Windows environment with a standard client lacking tracing rights. Verify the
effective token, target checks, permission denial and cleanup there. An ordinary child of
the installed service would inherit LocalSystem. Do not use that fallback or grant the
interactive user tracing rights. Leave #225 blocked pending this evidence.

The [SDK header](https://github.com/GameTechDev/PresentMon/blob/v2.6.1/IntelPresentMon/PresentMonAPI2/PresentMonAPI.h#L395-L439)
offers `pmConsumeFrames` and a configurable ETW flush period. The
[SDK deployment model](https://github.com/GameTechDev/PresentMon/blob/v2.6.1/README-Service.md)
requires Intel's service and matching API DLL. That is an extra deployment decision. Only
the interface was evaluated. No Intel service was installed or benchmarked. Seek a maintainer
decision before introducing it if the restricted console fails.

## Restricted service experiment

The follow-up isolates a different question. Can the pinned console control real ETW and
report display events as LocalService while the client lacks tracing rights?

The disposable Windows Server 2025 runner created a demand-start service in its own
process, set the [SCM privilege list](https://learn.microsoft.com/en-us/windows/win32/api/winsvc/ns-winsvc-service_required_privileges_infow)
to `SeChangeNotifyPrivilege` and checked the configuration before starting it. The service
also checked both its token and the PresentMon process token. The permission to operate
ordinary traces comes from [the service identity](https://learn.microsoft.com/en-us/windows/win32/api/evntrace/nf-evntrace-starttracew).
No Intel service, Speed of Light installation or changes to users or groups were needed.

The client used a filtered copy of the VM job token with Administrators and Performance Log
Users disabled and all privileges except traversal removed. This approximates a standard
client. It shares the job's user SID. It is not a separate standard-account login. A
negative control attempted to start a new real-time trace without providers.
The service pipe limits access to the expected user and LocalService, checks the client
session and accepts only the pipe client's own PID. The launcher holds the client process
handle. The experiment cannot establish separate-game authorization or a production ACL.

### Reproduce and interpret

See [guest.ps1](guest.ps1), [Guest.cs](Guest.cs) and [Warp.cpp](Warp.cpp). The guest script
expects an ephemeral GitHub-hosted Windows runner on this prototype branch. To repeat, restore the
[one-off workflow](https://github.com/jwh3times/speed-of-light/blob/5ca889073eb0c92d990aa82457c7e9a43847ca9e/.github/workflows/prototype-224.yml)
at its original path on that branch and push the change. It checks the
runner environment before touching the SCM. The trial pins the console digest, uses the
.NET 10 SDK and builds the software workload with Visual C++ x64. Its service writes
evidence only in the VM. Job logs retain the summary. No desktop or trace file is uploaded.

The first three jobs exposed harness errors. The default SDK was 11, the launcher initially
lacked assign-primary access on the filtered token handle, and the client tried to reopen its
process for diagnostics. Selecting .NET 10, fixing the launcher handle mask and reading the
current token directly resolved those issues without granting the collector more privileges.
One failed client attempt also produced an inconclusive logman cleanup check before any
collector was launched.

The [WPF-only trial](https://github.com/jwh3times/speed-of-light/actions/runs/52154844124)
on Windows Server 2025 showed the following.

- The client ran in session 2. Its StartTrace call returned 5 (access denied). PID zero and a
  different PID were refused.
- The broker and pinned console both ran as LocalService in session 0. Each reported
  `SeChangeNotifyPrivilege` as its only privilege. Neither had an active administrator or
  Performance Log Users role. The client had neither role either.
- The console exited successfully after five seconds. The broker flushed 99 times with no
  observed ETW loss. The trace was absent afterward (4201), and the VM verified removal of
  the service and absence of processes and trial traces.
- No CSV header or rows arrived. That result proves control of the trace alone. It provides
  no usable reading, including zero FPS.

The [Direct3D 11 trial](https://github.com/jwh3times/speed-of-light/actions/runs/52155023866)
added a software WARP flip-model swap chain to the same client. The VM used Microsoft
Hyper-V Video 10.0.26100.1150. Over eight seconds the renderer counted 472 successful
Present calls and no occlusions. The five-second trace completed 99 flushes and reported
no loss, but produced no CSV header or rows. The durations differ. Successful calls alone
cannot establish a physical display change.

A [paired run](https://github.com/jwh3times/speed-of-light/actions/runs/52155275947)
repeated those five seconds with display tracking on, then captured five seconds with
`--no_track_display` in place of `--track_frame_type`. The first pass returned no rows.
The second pass yielded 655 rows for the requesting PID. The renderer counted 884 successful
calls across 15 seconds. The client also includes two WPF windows. The renderer count covers
a different interval and a single surface, so these totals cannot measure accuracy.

The [three-pass comparison](https://github.com/jwh3times/speed-of-light/actions/runs/52155483496)
separated the two flags. These were consecutive five-second traces in one guest, one per
row, using the same client and collector identity. The workload reported 1,239 successful
WARP calls in 21 seconds, with no reported occlusions.

| Display tracking | Frame type | PID-matched rows | Usable display intervals |
| --- | --- | ---: | --- |
| On | On | 0 | No CSV |
| On | Off | 0 | No CSV |
| Off | Off | 660 | Column absent by design |

Each pass reported 99 flushes, no observed loss and status 4201 after exit. The client
was denied direct tracing again. The broker and all three collectors had the same limited
privilege list. The service was removed and no trial processes or sessions remained.
The guest job treats ETW control and cleanup as success even if display evidence is missing.
It inspects the output at the end of each pass. This is not a latency benchmark.

**Decision.** Restricted LocalService can collect present calls across Windows sessions.
Display tracking yielded no rows with either frame-type setting. Present calls cannot
substitute for displayed intervals. The evidence cannot distinguish a virtual display
limitation from missing access to graphics events or a collector limitation. Repeat the
same comparison in an isolated Windows 11 guest with a known working GPU-backed display.
Require a positive control for displayed intervals on that same display. Keep #224 open
and #225 blocked. Neither privilege expansion nor Intel's extra service is justified by
this result. Running this temporary broker as LocalService also leaves the installed
product's child-launch mechanism unresolved.

## Windows 11 hardware comparison

**Can an unelevated client with no trace access receive displayed intervals from a
filtered collector?** Yes on the same desktop when the collector already has Performance
Log Users enabled. That membership is a material difference from the LocalService guest.
The hardware-backed cross-session trial is still open.

The reference uses a non-admin broker and the pinned console with existing tracing
rights. The second broker is a filtered copy with the Administrators SID disabled and
every privilege except traversal removed. Both its token and the console token were
checked. Both reported only `SeChangeNotifyPrivilege` and an enabled Performance Log Users
role. In both cases the client also had that group disabled. Its own StartTrace call
returned 5 (access denied). The broker rejected PID zero and a different PID. The client
and broker shared a user SID and interactive session. No user or group was changed.

[Hardware.cpp](Hardware.cpp) creates a single windowed D3D11 flip-sequential swap chain
on a hardware device. It never falls back to software. Every five-second pass contains
about 4.25 seconds of rendering. The client samples
[DXGI frame statistics](https://learn.microsoft.com/en-us/windows/win32/api/dxgi/ns-dxgi-dxgi_frame_statistics)
after presenting. It counts an advance only when both PresentCount and PresentRefreshCount
increase across consecutive valid samples. It discards the previous sample on a disjoint
reading. Fewer than two advances make the pass inconclusive. This check detects display
activity independently of the trace. Sampling can miss changes. These counts cannot
measure FPS accuracy or serve as one-to-one matches for PresentMon intervals.

### Observed on Windows 11 Pro build 26300

RTX 3080 Ti, driver 32.0.16.2147, PresentMon 2.6.1 x64. Run A used the installed .NET 10
runtime and run B the self-contained build. Separate passes have different timing.
Every pass had one statistics reset, zero occlusions, no reported ETW losses and an
absent trace after exit. The display passes delivered up to three sample intervals over
the pipe after each trace drained. This fixture measures feasibility only.

| Run | Collector and flags | Successful presents | DXGI advances | PID rows | Displayed intervals | Undisplayed |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| A | Reference with frame type | 65 | 45 | 54 | 54 | 0 |
| A | Filtered with frame type | 68 | 45 | 49 | 49 | 0 |
| A | Filtered without frame type | 137 | 112 | 135 | 134 | 1 |
| A | Filtered, presents only | 137 | 103 | 135 | n/a | n/a |
| B | Reference with frame type | 137 | 102 | 135 | 135 | 0 |
| B | Filtered with frame type | 136 | 97 | 134 | 134 | 0 |
| B | Filtered without frame type | 137 | 100 | 135 | 135 | 0 |
| B | Filtered, presents only | 137 | 93 | 135 | n/a | n/a |

No process, service or trial trace remained. The same-session result establishes a
working hardware comparison. It cannot identify why the earlier Server VM lacked display
rows. The account, session, renderer, OS and adapter all changed.

### Repeat the desktop comparison

Prepare the pinned console at the path above. From this folder in PowerShell 7 with .NET
10 and Visual C++ x64 build tools, run the following as an unelevated user who already
has tracing rights. The build restores the .NET runtime packs. The experiment works offline.

```powershell
.\build-display.ps1
..\..\..\target\guest224\Trial.exe display-desktop
```

### Run inside a disposable GPU-backed Windows 11 guest

The [guest launcher](run-guest.ps1) is prepared and syntax-checked. The new hardware
path has **not run as LocalService**. No suitable VM was accessible. Use a clean, unlocked
interactive Windows 11 guest with a GPU-backed display, a trusted copy of the kit and
no other trial running. Copy the built `target/guest224` folder or extract the local ZIP
into a dedicated guest folder. Never run an untrusted kit as administrator.

From an elevated PowerShell in that guest folder run

```powershell
.\run-guest.ps1 -DisposableGuest
```

The launcher checks the OS and VM model, stages the kit under `C:\Sol224Trial`, and
temporarily registers only the trial broker as LocalService. The client runs with a
filtered token. The service checks its own and each collector's rights. All three
passes require independent DXGI activity. The log includes the actual actor roles,
column availability, displayed intervals and cleanup. The script removes the temporary
service and checks that processes and traces are gone. Save the summary before discarding
the guest. Files stay in the disposable guest until it is discarded.

If DXGI fails to advance, the environment is inconclusive. If it advances but both
display passes return no intervals, retain the failure and check the present-only pass.
Do not turn that pass into displayed FPS. If a display pass succeeds, record which flags
worked. Separate-game identity checks and a production launch path still need proof.
Keep #224 open and #225 blocked pending the guest evidence.

## Windows 11 LocalService and separate game

**What worked?** On the same RTX 3080 Ti desktop as the hardware comparison, the
on-demand broker and its pinned PresentMon 2.6.1 x64 children ran as LocalService in
session 0. They had only SeChangeNotifyPrivilege, with neither Administrator nor
Performance Log Users enabled. A filtered client in the interactive session had those
same two roles disabled and got access denied from StartTrace. It received measured
intervals from the service for its own hardware-rendered window. The broker rejected
PID zero and an unrelated PID.

| Five-second pass | DXGI advances | Matching rows | Displayed | Undisplayed |
| --- | ---: | ---: | ---: | ---: |
| Display tracking and frame type | 55 | 56 | 56 | 0 |
| Display tracking only | 41 | 42 | 41 | 1 |
| Present calls only | 37 | 36 | n/a | n/a |

All three passes exited successfully, had zero observed loss and returned trace status
4201 after exit. DXGI advances are a sampled activity check. The fixture delivers samples
after the trace drains. These observations establish cross-session display visibility,
without establishing accuracy, production latency or fan-loop deadlines.

**Where did the separate game fail?** An ordinary desktop reference with existing tracing
rights verified a live Call of Duty window and obtained 415 displayed intervals on one swap
chain. No drops or trace loss were reported. Estimated end-to-reader age was 222.1 ms
at the median, 1,271.4 ms at p95 and 1,665.0 ms at worst. The 500 ms target was exceeded
even before UI refresh. The game was already running. Gameplay and menus were uncontrolled.

The temporary service subsequently received a request from the filtered client for that
specific game. Windows denied OpenProcess with PROCESS_QUERY_LIMITED_INFORMATION (error 5)
before the broker could establish the target owner and lifetime. **No service trace was
started for the game.** The result does not identify the cause of the denial or imply the
same result for every game. No access controls or token permissions were relaxed.

### Reproduction details

- [Game.cs](Game.cs) checks the selected cod.exe image, creation FILETIME, user SID and
  session. The desktop mode is `Trial.exe display-game <pid> <creation-filetime>`.
  It uses the existing fast console settings and requires existing trace rights.
- For the explicitly approved host trial, a one-time administrator setup staged a
  hash-checked self-contained build in a protected directory. It registered only
  Sol224Trial, checked the demand-start account and privilege list before starting,
  and removed the registration and files afterward. The launcher was bound to this
  instance and was discarded. The original guest script remains guest-only.
- To include a game when reproducing the experiment in an isolated test environment,
  append its selected PID and creation FILETIME to the broker's `display-service`
  arguments and its PID to the interactive `display-launch` arguments. The client
  requests that PID after the three self-target passes. The service verifies it
  independently. Check the game result separately from the ETW completion line.
- A separate host check found no remaining trial registry entry, service, staging
  folder, process or trace. The prototype used no GPU control backend.

**Decision.** Keep the least-privilege identity for further work on #224. Establish a
trustworthy way for the service to verify a separate game or return unavailable.
Repeat against a second consenting application to distinguish a general permission
problem from a target-specific one. Keep #225 blocked. The SDK decision stays open.

## Separate Direct3D process

**Is the denial specific to Call of Duty?** No. The restricted broker received the same
access denial for our own standalone application. This result does not establish why
Windows denied either individual request.

The [hardware workload](Hardware.cpp) now builds both as the client's display fixture
and as `Sol224Window.exe`. The latter is an ordinary interactive process with the default
Windows security descriptor. It has no anti-cheat, trace controller or broker connection.
The desktop launcher kept it alive across the whole comparison. Neither the process
permissions nor account memberships were changed.

| Observation on Windows 11 | Result |
| --- | --- |
| Five-second interactive reference | 142 displayed intervals on one surface, no reported loss, median reader age 204.8 ms |
| Filtered desktop client | Direct tracing denied. Verified the separate window's image, creation time, user and session. |
| LocalService observing the pipe client's own window | 128 displayed intervals with frame typing, 134 without, 84 rows in a separate present-only pass |
| LocalService verifying the standalone process | OpenProcess with PROCESS_QUERY_LIMITED_INFORMATION returned error 5. No trace started for this target. |

The standalone renderer reported 918 successful presents, 78 occlusions and 904 observed
DXGI advances across its entire lifetime. These are distinct from the five-second sample.
Both the service and collector ran in session 0 with only SeChangeNotifyPrivilege.
The service used the PID supplied by Windows for the connected client's own rendering.
Selecting another process required an independent identity check. The desktop client's
success was diagnostic only. The service did not accept that result as authorization.

To reproduce the reference, run `build-display.ps1` and start `target/Sol224Window.exe`
from the worktree root as an ordinary desktop process. During its 100-second lifetime
run `target/guest224/Trial.exe display-window <pid> <creation-filetime>`. The time is
the process StartTime converted to UTC and then Windows FILETIME. The service comparison
used the approved host procedure above, replacing `display-service` with
`display-window-service` and passing the standalone PID and creation FILETIME after
the broker PID to `display-launch`. The fixture refuses a different executable or a
changed process identity. The standalone app, temporary service, registration, staging
directory, setup files and ETW sessions were verified absent afterward.

**Decision.** Keep #224 open. The next design question is how a trusted broker can verify
a separate target under the caller's actual access rights and bind that identity to the
capture request. Retain refusal on unverifiable identity. More game samples alone will
not resolve this permission boundary.

## Desktop verifier

**Can a restricted desktop process verify a separate target for LocalService?**
Yes, for our standalone window on Windows 11 Pro build 26300 with an RTX 3080 Ti.
The verifier and its requester shared a filtered desktop token. The service and
PresentMon 2.6.1 ran as LocalService in session 0. All four processes reported
only SeChangeNotifyPrivilege, no administrator access and no Performance Log Users
membership. The requester tried to start a trace directly and received error 5.

| Observation | Result |
| --- | --- |
| Invalid requests before capture | Refused a zero PID, a stale creation time and the requester's own executable |
| Five-second service capture | 157 displayed intervals for the selected PID on one swap chain, zero undisplayed rows, no reported trace loss |
| Verification during capture | 21 checks plus confirmation before collection and after it finished |
| Receipt confirmed by requester | 30.5378, 30.5871 and 33.3083 ms |
| Separate five-second desktop reference with existing tracing rights | 158 displayed intervals, median reader age 247.1 ms, p95 1,911.9 ms, maximum 2,158.9 ms |

The reference exceeded the 500 ms target. The broker buffered the entire capture
before forwarding three samples. This trial establishes delivery only. The two
passes covered different frames, so their counts cannot establish accuracy.

### How the trial bound the request

1. Start the standalone app and run the desktop reference as in the
   [previous comparison](#separate-direct3d-process). Keep the window alive.
   The one-time administrator setup staged a hash-checked build in a protected
   directory and wrote `verify <fresh-guid>` to its read-only startup record.
2. The unelevated launcher ran the staged
   `Trial.exe display-authorize <guid> <window-pid> <creation-filetime>`.
   Setup found exactly one staged `display-verifier` process for this GUID,
   checked its command line, executable path, owner and session, and held its
   process handle throughout the trial.
3. Setup registered the demand-start Sol224Trial service with arguments
   `display-bound-service <guid> <user-sid> <session> <verifier-pid>`.
   It checked the account and privileges and wrote `ready <guid> <broker-pid>`
   after startup. The service configuration contained no target PID. The verifier
   checked the server PID. The broker checked the verifier PID and session on
   the access-controlled pipe.
4. [Verifier.cs](Verifier.cs) launched the requester with the same filtered token
   and checked its identity on a second pipe. [Game.cs](Game.cs) checked the
   target's executable name, creation time, user, session and liveness. The verifier
   held the process handle, sent the verified PID and creation time to the broker
   and repeated the checks during collection and before forwarding each sample.
   LocalService relied on the verifier for target identity.
5. The launcher and temporary setup exited successfully. A separate check confirmed
   removal of the service, registration, staged files, setup scripts, processes
   and ETW session. No GPU controls, account memberships or target permissions
   changed. The one-time launcher was discarded. The guest script runs the
   earlier experiment.

**Open questions.** The trusted setup and same-token child limit this result.
We have no evidence yet that a production installation can trust a verifier
despite interference from other processes under the same user, or that this
works with an independently launched client. Before testing another game,
establish how the service will trust the verifier and check refusal and cleanup
for a wrong user or session, target exit and a broken connection. Keep #225 blocked.

## Interruption trial

**Does authorization end when the client disconnects or the separate app exits?**
The broker released zero samples in both cases. PresentMon continued collecting
until its five-second deadline. The verifier now checks the requester's pipe
on each periodic check because a disconnected process can remain alive.

We used the same standalone Direct3D app and temporary LocalService configuration
as the [desktop verifier trial](#desktop-verifier). One verifier handled four
rounds, each on a fresh pipe. The control and both interruptions used independent
collectors and trace names.

| Round | What happened | Evidence |
| --- | --- | --- |
| Session mismatch | The broker expected session 0 for the real desktop verifier and refused the connection before capture. The verifier separately rejected deliberately wrong expected owner and session values against the real target token. | No collector started. No second login or session switch was involved. |
| Control | One surface, 158 displayed intervals, 21 periodic checks and zero reported loss. | The requester acknowledged three buffered samples. |
| Client disconnect | The requester closed its pipe and stayed alive for two seconds. The broker received the refusal 14 ms after requesting the disconnect. | 157 rows discarded, zero released. Cleanup observed 4,111 ms after refusal. |
| Target exit | The launcher closed only its own window. The broker received the refusal 254 ms after signalling the launcher. | 33 rows discarded, zero released. The requester confirmed zero samples. Cleanup observed 3,847 ms after refusal. |

These are single observations. The disconnect was triggered on a probe. The
exit time includes launcher polling and shutdown. Neither measures worst-case
detection latency. The broker queried an active trace at both refusals and
waited for the collector's own deadline without stopping anything by name.
All three collectors exited successfully, reported no observed trace loss and
returned trace status 4201 after exit. A separate check found no remaining
trial service, registry entry, staging directory, processes or ETW session.
The temporary setup files were removed.

### Repeat the interruption trial

Follow the [trusted startup procedure](#how-the-trial-bound-the-request) with
`failures` appended to both `display-authorize` and `display-bound-service`.
The setup must verify the same suffix on `display-verifier`. Keep the launcher
running alongside the client and read the service log with read/write sharing.
On the line `Launcher may close its standalone window now`, close the launcher's
own retained window and wait for it to exit. Require both exit codes to be
zero and the service log to end with `All verifier rounds finished`. In the
first attempt the launcher read the signal too late. The service correctly
reported an incomplete exit round. The same binaries passed with the live reader.

**Decision.** Keep the periodic client check. Treat withholding data and ending
tracing as separate requirements. This buffered trial leaves prompt cancellation,
real account or session changes, production verifier trust and live delivery
unproven. Keep #224 open and #225 blocked.

## Targeted cancellation

**Can the restricted broker end its own capture promptly and leave a second
collector running?** Yes, in both interruption rounds on the Windows 11 host.
This experiment used the same standalone Direct3D app as the
[timer-only comparison](#interruption-trial). The broker and its child ran
as LocalService in session 0 with only SeChangeNotifyPrivilege.

| Trigger | Request to refusal | Refusal to exit and trace check | Previous timer-only result | Rows discarded | Samples released |
| --- | ---: | ---: | ---: | ---: | ---: |
| Client closed the pipe and stayed alive | 2 ms | 110 ms | 4,111 ms | 30 | 0 |
| Launcher closed its own Direct3D window | 249 ms | 64 ms | 3,847 ms | 30 | 0 |

Each timing is a single observation. The first column of timings starts at the
broker's request to induce the fault. The second starts when the verifier
reports the fault. It includes a successful Ctrl+Break request, normal process
exit and the trace query returning 4201. The service confirmed its own trace was
active before each signal. No loss was reported. The control captured 157
displayed intervals on one swap chain and delivered three buffered samples.

The [independent desktop collector](Cancellation.cs) used the interactive account's
existing tracing rights and the same target. Its trace was active immediately
before and after each cancellation. It recorded 412 rows and observed its trace
288 times from 89 to 18,006 ms. It finished on its own 18-second timer with
exit code zero, no reported loss and trace status 4201. A separate check found
no trial service, registration, staging folder, processes or traces. The
one-time launcher, setup and archive were removed.

### How cancellation works

[PresentMon 2.6.1's console handler](https://github.com/GameTechDev/PresentMon/blob/v2.6.1/PresentMon/MainThread.cpp)
routes Ctrl+Break through normal shutdown. [Group.cpp](Group.cpp) starts the
pinned executable as a new process group in the broker's console. It limits
handle inheritance to the three standard streams. [Verifier.cs](Verifier.cs)
keeps the returned process handle open. The helper checks the live group
leader and requires exactly the broker and child on that console before
[sending Ctrl+Break to the nonzero group](https://learn.microsoft.com/en-us/windows/console/generateconsolectrlevent).
There is no broadcast, process kill or stop by trace name. If the guard or
signal fails, the five-second timer remains in place and the trial reports
failure. This run did not force that fallback.

### Repeat the comparison

Build with `build-display.ps1` and include `Group224.dll` in the protected
trial payload. Follow the [interruption procedure](#repeat-the-interruption-trial).
After the setup publishes the fresh GUID and before starting `display-authorize`,
launch `target/guest224/Trial.exe display-peer <guid> <window-pid> <creation-filetime>`
as the ordinary desktop user with existing tracing rights. Give it 900 ms to
start. Leave it running throughout the four rounds and wait for its own exit.
Check both peer query results around each signal for zero, both collector exit
codes for zero and all final trace queries for 4201. The earlier
[timer-only build](https://github.com/jwh3times/speed-of-light/tree/8acfb3e18bfe6291820646f1b6207a5b454493a4/crates/sol-service/prototype-224)
provides the baseline.

**Decision.** Retain targeted cancellation for further trials. The competing
process was another PresentMon instance. Abrupt broker death, a real session
switch, production verifier trust, live delivery and repeatable timing bounds
remain open. We used only the standalone application for this comparison.

## Abrupt broker exit

**Can an owned trace be cleaned up when the Windows service disappears?**
Yes, when the separate process that launched the collector survives.
[Recovery.cs](Recovery.cs) moves console ownership, output draining and the
collector handle to a short-lived helper for the two fault rounds. The broker,
helper and PresentMon ran as LocalService in session 0. Each reported only
SeChangeNotifyPrivilege. The helper required no additional installed service.

The temporary broker exited with code 73 during a verified capture, bypassing
its normal shutdown and finally blocks. The helper held a handle to that
specific broker and checked its creation time. On both exits it observed the
exit code, a live collector, the owned trace and a competing desktop trace.
The independent desktop verifier saw the broken pipe and the requester
confirmed zero delivered samples in each round.

| What the helper did after broker loss | Time from observed loss to collector exit and absent trace | Rows discarded |
| --- | ---: | ---: |
| Kept draining while PresentMon ran to its five-second deadline | 3,921 ms | 137 |
| Sent Ctrl+Break to the group it created and kept draining | 46 ms | 36 |

These are single observations from the Windows 11 standalone Direct3D fixture.
The clock starts when the helper detects the exit. Both collectors exited
normally and trace queries returned 4201. The helper stayed alive in **both**
rounds. The comparison isolates the effect of sending the signal.

The setup restarted the same service after each interruption. Each start
checked that the two trial trace names were free. A fresh request after the
second restart collected 158 displayed intervals on one swap chain and the
client acknowledged three samples. The independent desktop PresentMon ran
for its full 25 seconds with 400 successful trace observations, 796 rows,
no reported loss and a clean exit.

**What if the trace name is occupied?** In a separate desktop check, a
competing PresentMon instance took each of the two expected names in turn.
The same restart check refused both collisions before starting a collector.
Both owners were still active a second later. Each produced 125 rows and
finished on its own four-second timer. The check only queries names. It
cannot prove ownership from a name and never stops or takes over a trace.

### Repeat the recovery comparison

1. Use the [trusted startup procedure](#how-the-trial-bound-the-request)
   and [independent desktop capture](#repeat-the-comparison) with the same
   fresh GUID. Append `recovery` to `display-peer`, `display-authorize` and
   `display-bound-service`. Verify that suffix on `display-verifier` too.
   Keep the same verifier and standalone app alive throughout the comparison.
2. In the disposable test environment, start only Sol224Trial via the SCM
   three times, with a single start argument each time, in order of `timer`,
   `guard`, then `control`. Each time publish `ready <guid><round> <broker-pid>`
   to the protected startup record. Use the new service PID on each start.
   Wait for Stopped and allow 5.2 seconds after each injected exit before
   restarting. The two intentional exits may appear in the Windows event log.
3. Require both recovery confirmations in `evidence/timer.txt` and
   `evidence/guard.txt`, the restart receipt and completion in
   `evidence/service.txt`, client success and independent timer completion.
   Remove the temporary registration and staged payload.
4. For the occupied-name check run `target/guest224/Trial.exe display-occupied
   <window-pid> <creation-filetime>` from an unelevated desktop with existing
   tracing rights and a fresh standalone window. This check exercises the
   restart decision directly without registering a service.

After each comparison a separate check found no trial service, registration,
staging folder, process or trace. Temporary setup files were removed.

**Limit.** The experiment establishes recovery from broker loss with an
independent owner. It leaves simultaneous loss of that owner and the broker,
or a trace left behind by a dead collector, unproven. Production verifier
trust, real session transitions and live sample delivery remain open for #224.

## Joint broker and helper loss

**What limits capture if both the service and its helper disappear?**
In the [isolated run](https://github.com/jwh3times/speed-of-light/actions/runs/52213149597),
the surviving PresentMon 2.6.1 console reached its own five-second deadline.
The client received zero samples after the pipe broke. The trace stayed active
for about four seconds after the observer confirmed both exits.

| Primary mode | Exit separation | Trace first absent | Collector exit observed | Independent rows |
| --- | ---: | ---: | ---: | ---: |
| Display tracking | 0.86 ms | 3,989 ms | 4,029 ms | 1,598 |
| Present calls only | 0.00 ms | 3,978 ms | 4,019 ms | 1,586 |

The second pair had equal recorded exit times at the reported precision.
Both primary collectors exited with code zero. Both independent traces
continued through the loss and ran to their own twelve-second deadlines.
Both guests confirmed removal of the temporary service and absence of
trial processes and traces before teardown.

Each row comes from a separate disposable Windows Server 2025 guest with a
software Direct3D 11 WARP workload. The observer measured elapsed time from
confirmation of both exits and polled for trace absence and process exit.
The peer counted present calls. These runs establish trace lifetime only.
They provide no measurement of displayed-frame accuracy on Windows 11.

[JointLoss.cs](JointLoss.cs) starts an observer before the helper launches
PresentMon. The observer pins the three process identities using creation
times and handles with limited query and synchronization rights. It starts
a separate twelve-second capture of the same client. When both traces are
active it releases the broker and helper to exit with codes 73 and 74,
bypassing normal cleanup. It has no copy of the primary output pipes and
sends no stop signal. Both collectors and all three service-side processes
run as restricted LocalService.

The [first attempt](https://github.com/jwh3times/speed-of-light/actions/runs/52212886923)
reported an impossible exit separation in one job. The observer now waits
for both process handles to signal, checks that each exit time follows its
creation time and rejects exits more than 100 ms apart. The table uses only
the repeat run.

To repeat in disposable guests, restore the
[temporary workflow](https://github.com/jwh3times/speed-of-light/blob/300d24d5e555f93da20b6633fa21bd5b57362452/.github/workflows/prototype-224.yml)
on the prototype branch. It runs [guest.ps1](guest.ps1) with `-Loss display`
and `-Loss presents` on separate GitHub-hosted Windows runners. The job
checks for the test service, processes and traces before the VM is discarded.
Remove the temporary workflow after the comparison.

**Decision.** Keep a finite collector deadline even with a helper. Both runs
left the primary collector alive long enough to clean up its own trace.
Recovery after the collector itself dies remains unproven. Keep refusing
occupied trace names. No result here establishes that a matching name is
safe to stop.

## Abrupt collector exit

**Does PresentMon's deadline clean up the ETW session if PresentMon itself dies?**
No. Both [isolated Windows Server 2025 jobs](https://github.com/jwh3times/speed-of-light/actions/runs/52214415739)
found the primary session running at the end of the 21-second workload. The
five-second collector timer and the [earlier helper](#abrupt-broker-exit)
cannot be treated as proof of cleanup after collector failure.

| Primary mode | Forced exit after launch | Primary rows discarded | Last broker query after exit | Independent rows |
| --- | ---: | ---: | ---: | ---: |
| Display tracking | 1,349 ms | 0 | Active at 10,750 ms | 1,595 |
| Present calls only | 1,343 ms | 165 | Active at 10,660 ms | 1,609 |

Each row is one disposable guest using the Direct3D 11 WARP fixture. The
client lacked tracing rights. The broker and both collectors ran under
LocalService with only SeChangeNotifyPrivilege. [CollectorCrash.cs](CollectorCrash.cs)
waited for both traces and successful flushes, then forcibly terminated only
the pinned PresentMon 2.6.1 child it had launched. This simulated loss of the
process without its normal shutdown handler. The primary exited with code
-1 in each guest. An empty display stream provides no frame-rate evidence.

- Both clients received an unavailable result and zero samples. The broker
  discarded partial output. The independent collectors ran their full
  twelve seconds and their traces disappeared.
- The restart and launch checks both refused the occupied name immediately
  after exit and again after eight seconds. These checks ran in the surviving
  broker. No replacement collector was launched.
- A separate query after the workload returned success for the orphan and
  4201 for the independent capture. After the temporary service was removed
  and trial processes had exited, Windows still listed the original ETW
  session as running. We did not stop any session by name. Containment
  relied on disposal of the guests. The experiment does not measure how
  long the orphan would have survived on a persistent machine.

The jobs passed their evidence checks and emitted **cleanup warnings**.
The guest launcher returns 42 for a surviving primary trace. The script
checks this against the session list. A successful job here means that the
fault and its outcome were observed.

### Repeat only in disposable guests

Restore the [one-time workflow](https://github.com/jwh3times/speed-of-light/blob/eab0c7aa52056b936615ada10c3b70c14372a6c7/.github/workflows/prototype-224.yml)
on the prototype branch. It runs [guest.ps1](guest.ps1) with
`-Loss crash-display` and `-Loss crash-presents` in separate GitHub-hosted
Windows guests. Inspect the final guest query, the Windows session list
and the independent collector's exit in each log. Retire the workflow
afterward. Keep this fault off persistent hosts.

**Decision.** Keep #224 open and #225 blocked. The console's cleanup failed
when the trace owner died. Evaluate a design where a surviving controller
can prove ownership of the exact session and close it independently of the
consumer. Keep refusing unverified sessions. Any extra service or broader
privileges still require a separate decision.

## Service-owned trace

**Can LocalService close the exact trace after its frame reader dies?**
[Isolated comparison](https://github.com/jwh3times/speed-of-light/actions/runs/52218953002)
on Windows Server 2025 with the software Direct3D 11 fixture.

| Reader configuration | Rows discarded on crash | Trace absent after crash | Rows on fresh capture | Independent rows |
| --- | ---: | ---: | ---: | ---: |
| Display tracking | 0 | 2 ms | 0 | 1,593 |
| Present calls only | 221 | 2 ms | 265 | 1,597 |

**Yes for a reader crash while the service survives.** The broker force-stopped
only its modified reader after roughly 1.8 seconds. The reader exited with
code -1. The service confirmed its session was still live, reported
unavailable to the filtered client and delivered zero samples. The 2 ms
observations start after the broker confirmed process exit and end at the
first query showing the trace was absent. They are single observations,
not a latency guarantee.

In each guest the service refused to reuse an occupied name, closed the
session by handle and successfully started a new session under the same
name. The fresh reader exited normally. The service then confirmed absence
after 1 ms with display tracking and 2 ms in present-only mode. No ETW loss
was reported. Both stock collectors finished their twelve-second captures.
The final guest queries and Windows session lists showed no trial traces.
The temporary services were removed and no trial processes remained.

All four reader instances processed DXGI events for the selected PID.
Only present-only mode yielded rows. Neither display run yielded a
displayed interval. These counts establish no displayed FPS or frame times.

### What changed

[PresentMon 2.6.1](https://github.com/GameTechDev/PresentMon/blob/95d0312ab564d89f4b98278a3501ba347259f6cb/PresentData/PresentMonTraceSession.cpp)
normally creates a real-time session before opening it for reading. This
trial builds a [modified console](reader.patch) from that commit. It opens
the live stream, keeps its controller handle empty and refuses requests to
stop a named session. It reports the first DXGI event it processed for the
selected PID. It has the same restricted LocalService rights as the broker.
Separation here is a code design. The test does not establish a security
boundary against a hostile reader.

[Owned.cs](Owned.cs) retains the handle returned by StartTraceW.
[Providers.cpp](Providers.cpp) uses PresentData's provider selection inside
the service. On the normal and fault paths the service checks the session
GUID on its original handle, then passes that handle and a null session name
to [ControlTraceW](https://learn.microsoft.com/en-us/windows/win32/api/evntrace/nf-evntrace-controltracew).
It checks for absence by name after the stop. It never adopts a session or
stops one based on its name.

### Reproduce in disposable guests

Restore the [one-time workflow](https://github.com/jwh3times/speed-of-light/blob/dea254bfd039cf5331c772ca402e573dff434b48/.github/workflows/prototype-224.yml)
on this prototype branch. It checks out pinned sources and builds the reader
and provider library with [build-reader.ps1](build-reader.ps1) inside each
guest. The helper script trims unused command-line, pipe transport and
reflection source files from CommonUtilities. It disables MSVC warning
C5054 for the guest build because of the bundled RapidJSON header.
No Intel service is installed. The stock console runs a separate
twelve-second capture of the same client. [guest.ps1](guest.ps1) runs the
display and present-only modes in separate jobs and checks for surviving
services, processes and traces. Retire the workflow after the comparison.

### Limits

The software guest tests ownership and delivery of events to the reader.
A DXGI present call alone cannot establish that a user saw a frame.
Displayed-frame accuracy and live latency still require a hardware-backed
trial. Moving control into the broker changes the failure case. The
[controller crash trial](#controller-crash) below tests that case separately.

## Controller crash

**Does the session disappear when the service that created it dies and the
attached reader reaches its own deadline?**

**No.** In both modes the reader exited normally while the original
trace remained active. Windows still listed a running trial session
after the 21-second workload, removal of the service registration and
exit of all trial processes. The guests were disposable. The experiment
does not establish when the trace would disappear on a persistent host.

| [Final comparison](https://github.com/jwh3times/speed-of-light/actions/runs/52222449287) | Reader exit observed | Last positive GUID check | Independent rows |
| --- | ---: | ---: | ---: |
| Display tracking | 3,235 ms | 8,540 ms | 1,865 |
| Present calls only | 3,230 ms | 8,529 ms | 1,865 |

Times start when the observer confirmed broker exit. Each is a single
observation. The later launcher query and Windows listing checked the
session name. Both jobs passed the evidence checks and emitted cleanup
warnings. The launcher returned 42 because only the primary trace remained.

The original client received zero samples across the disconnect and
reconnect. Both checks on the restarted service refused the occupied name.
Neither service adopted or stopped an unverified session. The independent
collectors completed their own 14-second captures, returned rows for the
selected PID and removed their sessions. Those rows describe present calls.
They cannot establish displayed-frame accuracy or live latency on Windows 11.

### Method

In each disposable Windows Server 2025 guest, the filtered client starts
the 21-second Direct3D 11 WARP workload. The restricted LocalService broker
starts the trace. It waits until the modified reader reports a DXGI event
for that client, then exits with code 73 without running its cleanup.
The reader has a five-second deadline measured from its own launch.
The service, reader, observer and independent collector ran in session 0
with only `SeChangeNotifyPrivilege`. The client ran in session 2 without
administrative or Performance Log Users rights. Windows denied the
client's request to start a trace with error 5.

[OwnerLoss.cs](OwnerLoss.cs) observes the broker and reader through process
handles checked against their creation times. It checks the session GUID
before the crash and polls for it for about 8.5 seconds after confirming
broker exit. The observer runs a separate 14-second stock PresentMon capture
of the same target. It has no copy of the reader's output pipes and sends
no stop request to the primary session.

[guest.ps1](guest.ps1) waits for Windows to report the service stopped,
waits another 5.5 seconds and starts the same registration again. The
original client reconnects. The broker checks the caller again and tests
whether restart and capture are permitted. A matching GUID helps identify
what survived. The broker never treats that match as authority to stop a
session. The launcher checks both names after the workload. The guest
independently lists ETW sessions after service removal.

### Earlier attempts

| Guest jobs | Display tracking | Present calls only |
| --- | --- | --- |
| [17](https://github.com/jwh3times/speed-of-light/actions/runs/52220410723) | Client closed pipe before disposing writer | Same client error |
| [18](https://github.com/jwh3times/speed-of-light/actions/runs/52220826466) | Event wait timed out before crash | Orphan confirmed, 1,869 independent rows |
| [19](https://github.com/jwh3times/speed-of-light/actions/runs/52221372943) | Orphan confirmed, 1,855 independent rows | Writer flushed after disconnect |
| [20](https://github.com/jwh3times/speed-of-light/actions/runs/52221868082) | Readiness check failed before crash | Orphan confirmed, 1,906 independent rows |

The client now writes each PID directly to the pipe, leaving nothing to
flush after disconnect. The broker keeps flushing ETW for up to four
seconds while waiting for the selected event. It cleans up normally on
timeout. Runs without a confirmed controller exit and complete workload
provide no evidence of final trace state after a crash.

The reader originally signalled only the first DXGI event accepted by
[PresentMon's process filter](https://github.com/GameTechDev/PresentMon/blob/95d0312ab564d89f4b98278a3501ba347259f6cb/PresentData/PresentMonTraceConsumer.cpp#L3609-L3618).
That filter also accepts the desktop compositor. The updated signal
excludes the known compositor PID. The broker still requires an exact
match for the client's PID. The failed jobs did not record which PID
arrived first, so the cause of those timeouts remains unconfirmed.

### Reproduce in disposable guests

Restore the [temporary workflow](https://github.com/jwh3times/speed-of-light/blob/0172f804b2b0d22c2298880383b382382768fe41/.github/workflows/prototype-224.yml)
on the prototype branch. It runs `-Loss owner-display` and
`-Loss owner-presents` in separate hosted Windows guests. Check the
witness, client and Windows session list in each log. Remove the workflow
afterward. Keep this fault off persistent machines.

**Decision.** Keep #224 open and #225 blocked. Service ownership alone
protects against reader loss only while the controller survives. The
[restricted helper trial](#restricted-helper-after-controller-loss) below
tests whether a survivor can close the original session. Each guest
registered only the temporary broker. No Intel service was installed.

## Restricted helper after controller loss

**Can a helper close the original trace after the service dies and then
refuse a late cleanup request when another collector reuses the name?**

**Yes, in both [disposable guests](https://github.com/jwh3times/speed-of-light/actions/runs/52223998745).**
The helper closed the original session by handle. A separate observer
confirmed absence before starting a new capture under the same name.

| Primary mode | Helper confirmed absence | Witness confirmed absence | New GUID observed | Replacement rows | Independent rows |
| --- | ---: | ---: | ---: | ---: | ---: |
| Display tracking | 3 ms | 18 ms | 38 ms | 1,068 | 2,268 |
| Present calls only | 1 ms | 2 ms | 32 ms | 1,086 | 2,309 |

These are single observations. Each process started its own clock when
it confirmed the broker's exit. The last two time columns use the witness
clock. The reader exited normally in each guest.

**The old handle still answered queries.** After name reuse, the query
through the original controller value returned success in each guest.
The returned GUID differed from the original. The name query also showed
a different GUID. The helper refused the repeated cleanup request without
issuing a second stop. The restarted service refused to reuse the name.
The replacement GUID stayed unchanged across both refusals. The logs do
not establish which session the old handle resolved to.

Both replacement captures ran for their full eight seconds. Both
independent captures ran for 17 seconds. The stock collectors returned
only rows for the selected PID and removed their own traces. The client
received zero samples across disconnect and reconnect. The guest scripts
removed the temporary services and verified no trial processes or traces
remained.

All service-side processes ran as LocalService in session 0 with only
`SeChangeNotifyPrivilege`. The filtered client in session 2 lacked
administrator and Performance Log Users rights. Its trace start failed
with access denied. No Intel service was installed.

### Method

[Owned.cs](Owned.cs) starts a separate LocalService child before launching
the modified reader. The broker sends the original controller value,
session GUID, broker PID and creation time once through redirected standard
input. The helper receives no control information from the client. It
checks the live broker using a process handle and verifies the session
through the controller value and a read-only name query before arming.

The broker waits for a DXGI event for the selected app and exits with
code 73 without cleanup. [Rescue.cs](Rescue.cs) waits for the original
broker process to signal and checks the exit code. It repeats both GUID
checks. Only if they agree does it request a stop using the original
controller value and a null name. It then checks for absence.

A separate witness independently checks for absence and waits for the
reader to exit. It starts a stock eight-second PresentMon capture of the
same app using the vacated name and checks for a different GUID. The helper
then repeats the original cleanup request. The guest restarts the service
while the replacement is active. Both the helper and restarted broker
must leave the replacement intact. A second stock collector uses a
different name for 17 seconds across the entire experiment.

### Reproduce in disposable guests

Restore the [temporary workflow](https://github.com/jwh3times/speed-of-light/blob/6291ff9291367e727f611294670fa9fa4c743d47/.github/workflows/prototype-224.yml)
on the prototype branch. It runs [guest.ps1](guest.ps1) with
`-Loss rescue-display` and `-Loss rescue-presents` in separate hosted
Windows guests. Check the helper and witness logs, the service restart,
both stock captures and the final Windows session list. Retire the
workflow afterward. Keep the fault off persistent machines.

### Decision

Keep #224 open and #225 blocked. A successful query through an old handle
is insufficient proof of ownership. Here the replacement was already
running before the helper checked identity. Checking the GUID and issuing
the stop are separate operations. The experiment cannot rule out a swap
between them. The [follow-up](#delayed-cleanup) checks which session a
query identifies after name reuse and models the delayed decision in
memory. Also unresolved are loss of both processes and a crash
before handoff. These Windows Server 2025 WARP runs measure trace lifetime.
Displayed-frame accuracy and latency still need a hardware-backed trial.

## Delayed cleanup

**Which capture does the old controller value identify after the original
session ends and another collector reuses the name?** In both
[Windows Server 2025 guests](https://github.com/jwh3times/speed-of-light/actions/runs/52226531311),
the read-only query returned the replacement's GUID. The original and the
independent capture both had different GUIDs.

The [SDK header](https://github.com/microsoft/win32metadata/blob/0a23c13af1db90043d98f5824f42802332ff113e/generation/WinSDK/RecompiledIdlHeaders/shared/evntrace.h#L295-L307)
limits the controller ID to the lifetime of the original session. These
observations used an expired value. They cannot predict what another
Windows build will return or justify using an expired value in production.

| Original mode | Helper confirmed absence | Witness observed replacement | Replacement rows | Independent rows |
| --- | ---: | ---: | ---: | ---: |
| Display tracking | 3 ms | 39 ms | 1,063 | 2,260 |
| Present calls only | 2 ms | 39 ms | 1,054 | 2,246 |

Each process measured from its own confirmation of broker exit. The times
are single observations. The helper ran as restricted LocalService. The
stock replacement ran eight seconds and the independent capture ran 17
seconds. Both ended normally in each guest. The restarted broker refused
the occupied name, the client received zero samples and the final checks
found no trial services, processes or traces.

### Live observation and simulation

[Rescue.cs](Rescue.cs) copied the accepted identity into memory, closed
the original once and waited for the witness to start the replacement.
While that capture was live, the helper queried the old controller value
and compared the returned GUID with all three identities. It sent no stop
to the replacement. This establishes the query result only. The effect of
a delayed stop on Windows remains untested.

[CleanupGap.cs](CleanupGap.cs) replayed the delayed request against a
single-use record in memory. The model refused the old request after the
first close and again after name reuse. It accepted the fresh request
once and refused a duplicate. Each decision used a simulated record.
The model cannot issue a Windows command.

Open the [cleanup walkthrough](cleanup-prototype.html) in a browser.
**Name reused** shows why a retired record rejects a duplicate.
**Outside change** shows the remaining risk if the active session changes
without updating the local record.

### Reproduce in disposable guests

The [temporary workflow](https://github.com/jwh3times/speed-of-light/blob/bef771271119518e900d024ccfbc57abb7031ef1/.github/workflows/prototype-224.yml)
on the prototype branch ran [guest.ps1](guest.ps1) with `-Loss gap-display`
and `-Loss gap-presents`. Inspect the read-only identity comparison, model
decisions, both collector durations and final trace checks. Keep service
faults off persistent machines and retire the workflow after use.

**Decision.** Keep #224 open and #225 blocked. Retire each cleanup request
when it is claimed and serialize cleanup and restart through one owner.
This is a candidate for coordinating our own requests. It cannot rule out
external session changes, a crash during handoff or loss of both processes.
Keep refusing cleanup when ownership is uncertain.

## Coordinating cleanup and restart

**Can concurrent callers share one cleanup and wait for proof of absence
before restarting?** Yes in the in-memory prototype. In 1,000 mixed rounds
with 64 requests per round, the owner ran 1,000 original cleanups and
1,000 exclusive starts. In a separate step in each round the replacement
closed once, and a duplicate request was refused.

Open the [interactive walkthrough](coordination-prototype.html) directly.
To run the C# simulation from this directory with the Windows .NET 10 SDK,
use the following command.

```powershell
dotnet run --project Trial.csproj -c Release -r win-x64 -- coordinate
```

The `coordinate` command returns before the desktop and service paths.
It needs no collector, tracing rights or running game. The browser shows
the decisions step by step. The C# run exercises the concurrent callers.

### What overlapped

[CaptureOwner](Coordination.cs) holds one current capture ID. The first
caller moves that capture to closing under a lock. Other callers for the
same ID share the pending result. The prototype treats a cleanup request
as permission to finish the current capture. It does not cancel a restart
requested by another caller. An explicit user disable would need separate
handling.

The simulated backend holds the cleanup reply until all 64 requests have
arrived. The mixed rounds use 32 cleanup and 32 restart requests. They
overlap while waiting for that reply, regardless of how many worker
threads the scheduler uses. Only a confirmed absence permits an exclusive
start. While opening, the owner refuses requests for both the old ID and
the unpublished new ID. The new ID becomes active only on success.

The run also exercised nine scenarios with 64 callers each.

| Scenario | Original cleanups | Start attempts | Shared result |
| --- | ---: | ---: | --- |
| Cleanup only | 1 | 0 | Idle |
| Restart requested by the last caller | 1 | 1 | Active |
| Mixed cleanup and restart | 1 | 1 | Active |
| Original still present | 1 | 0 | Blocked |
| Unknown cleanup result | 1 | 0 | Blocked |
| Cleanup deadline, then late success | 1 | 0 | Blocked |
| Name taken before exclusive start | 1 | 1 | Blocked |
| Start failed | 1 | 1 | Blocked |
| Start deadline, then late success | 1 | 1 | Blocked |

The deadline cases cancel the wait under controlled timing, then supply
a successful completion. The failed start and cancelled waits print
simulated failures. The owner stays blocked and never retries.

### Limits and decision

Use a single owner to coordinate requests within one process. A blocked
owner cannot establish what is running. In particular a start could finish
after its deadline. Before resuming, the service would need fresh evidence
of absence or ownership. The follow-up below exercises an explicit check.
The simulation does not address a change outside this owner, loss of its
process, or a real Windows stop during session replacement. Keep #224 open
and #225 blocked.

## Recovery after a timeout

**When may the same owner resume work?** In this simulation the owner
first waits for the timed-out operation to finish with a result. That
result alone never authorizes another operation. A new observation can
then establish absence or verify that the expected capture is still ours.

Open the [recovery walkthrough](reconciliation-prototype.html) directly,
or run the two in-memory commands from this directory with the Windows
.NET 10 SDK.

```powershell
dotnet run --project Trial.csproj -c Release -r win-x64 -- reconcile
dotnet run --project Trial.csproj -c Release -r win-x64 -- coordinate
```

### Observed decisions

[Reconcile.cs](Reconcile.cs) exercised 11 cases after a cleanup timeout
and the same 11 after a start timeout. Each case held the observation
pending while 64 callers requested recovery. Across 1,408 requests, only
one caller in each group started a check. Additional checks in the two
expired-observation cases verified that a late reply could not complete a
newer check. No check started while the original operation was pending.

| Evidence after the operation finished | Decision | Cases |
| --- | --- | ---: |
| Confirmed absent, including a fresh check after an earlier check expired | Idle. Only a new request may start capture. | 4 |
| Matching capture with independent proof and a consistent operation result | Active. Keep the existing capture and issue a fresh request ID. | 2 |
| Another owner, unknown state, ID alone or wrong capture | Stay blocked. | 8 |
| Contradictory result, outdated reply, mixed evidence or read failure | Stay blocked. | 8 |

The run checks the next permitted action too. After absence, an explicit
start succeeds once. After verified ownership, a fresh cleanup closes
the correct capture once. Both outcomes reject old requests. The original
nine coordination scenarios and 1,000 rounds of mixed requests still pass.

### Boundaries

[CaptureOwner](Coordination.cs) keeps the capture identity separate from
the request ID, even on first use. Each observation must match a new check
ID. A late result from a start must report success to permit recovery as
active. After cleanup, an uncertain result allows verified ownership to
resolve the uncertainty. A report that the old capture disappeared rules
out resuming it under that identity.

The observer supplies **simulated** proof. A check ID correlates a reply
with a request. It cannot prove that a real evidence source is trustworthy.
These runs never start a Windows service, trace or GPU operation. An
operation that never returns a result leaves the owner blocked. The next
experiment changes which process holds the operation record.
Keep #224 open and #225 blocked.

## When the caller or owner disappears

**Can the helper allow another capture without a completion report from
the child?** Yes when it can account for all earlier work independently
and establish that the old requester cannot start more work. Silence or
exit alone was insufficient. Even after those checks, a new capture
requires a fresh request and an exclusive start.

Open the [walkthrough](survivor-prototype.html) or run the following
command from this directory with the Windows .NET 10 SDK.

```powershell
dotnet run --project Trial.csproj -c Release -r win-x64 -- survivor
```

[Survivor.cs](Survivor.cs) launches four short-lived console children,
one per role and interruption. Each child either exits normally without a
completion report or waits on redirected input. All four exit normally
by the end. Process lifetimes and messages are real. Captures, pending
operations, proof of ownership and exclusive starts are simulated. No
Windows service, ETW session, collector or GPU access is involved.

### The helper owns capture

The child submits requests and the helper retains the actual in-memory
operation. The helper retires the old request ID when the wait ends.
It refuses to check the capture while the operation is unfinished.
It then checks for absence or compares the live capture with the exact
object it retained. A different object with the same ID fails this check.

Each row covers both interruptions during cleanup and during start.

| Evidence | Final outcome | Cases |
| --- | --- | ---: |
| Earlier work unfinished | Blocked before observation | 4 |
| Confirmed absence, still free at start | Opened once on a fresh request | 4 |
| Exact capture retained | Continued without another start | 4 |
| Lost ownership record, foreign capture, reused ID or no observation | Blocked | 16 |
| Name taken after absence check | Exclusive start refused | 4 |

In the eight cases with initial absence, 64 requests competed for each
fresh start. Only one per case reached the simulated backend. All 32
old requests were refused, including 16 from the resumed child. The
other 16 were replayed from the batch saved before the child exited.

### The child owns capture

The child runs its own [CaptureOwner](Coordination.cs) and submits a start.
The parent explores five possible backend outcomes for that submission.
It has no copy of the child's ownership record.

| Simulated backend outcome | Child exited | Child still alive |
| --- | --- | --- |
| Start pending | Blocked | Blocked |
| No record of completion | Blocked | Blocked |
| Earlier start took effect | Blocked | Blocked |
| Earlier start discarded and name free | Fresh start succeeded | Blocked |
| Name taken after the check | Exclusive start refused | Blocked |

Only one of the ten branches allowed a new capture. Even a confirmed
exit could leave work queued. A live child with its own authority could
submit another request later. The simulated backend's ability to account
for outstanding work is an assumption that still needs real evidence.

### Decision

Keep all capture operations in one surviving component from the start.
Give the requester only a permission that the component can retire.
If that component is lost, or its own operation never settles, keep
capture unavailable unless an independent source can establish that no
earlier work can still take effect. Never adopt a trace by name or ID.
This trial cannot establish an equivalent to the in-memory object check
on Windows. Keep #224 open and #225 blocked.

## Capture failure and GPU control

**Can uncertainty about frame capture interrupt cooling?** In this model
the service continued through every interruption. Keep one controller
responsible for starting and stopping its own capture. If ownership is
uncertain, clear the displayed interval and refuse further capture work.
Keep servicing GPU requests. An overflow with known ownership only
invalidates the affected frame data.

Open the [walkthrough](policy-prototype.html) to try each decision in memory.
The GPU panel replays three readings from the trial. To reproduce the
[simulator run](../examples/prototype_224.rs) from this branch with the
workspace dependencies cached, run

```powershell
cargo run --offline --locked -p sol-service --example prototype_224
```

The baseline runs the existing `Service` with a single `SimulatedGpu` at
full load and no capture worker. The example applies a fan curve through
`Request::ApplyProfile`, advances one simulated second per tick and compares
the entire `DeviceStatus` returned by `Request::Status` at every tick.

For each comparison, a separate thread plays the controller. The driver
schedules each interruption before the comparison starts. The service loop
polls at most one control notice and eight frame intervals per tick without
waiting. It tries another capture request on every tick. None reached the
controller while blocked or already active.

| Scripted case | Observed result |
| --- | --- |
| Stop missed its deadline | One stop remained pending through all 120 ticks and service shutdown. The late interval and completion could not reopen capture. |
| Controller exited with a frame queued | The old reading disappeared. No stop or replacement start followed. |
| 10,000 intervals arrived before a poll | Eight fit, 9,992 were dropped. The entire batch was withheld. A fresh interval restored readings. |
| Last viewer disconnected | A request during cleanup failed. After confirmed completion and absence, a fresh request opened the next capture. |
| Another tool took the name after that check | The second start failed. The only stop was for the original capture. |

All **600 comparisons per run** matched the baseline across 30 consecutive
runs. Fan duty rose from 30% at tick 1 to 91.4% at tick 10. The temperature
sensor failed at tick 118. GPU load remained available and firmware had
control at tick 120.

The example drives the service directly. The frame decisions live in the
example, outside the production service and wire protocol. A scripted
deadline, thread exit and exclusive-start refusal cannot establish Windows
ownership, real scheduling latency or recovery after a service restart.
There was no live trace, service installation or hardware access.

Keep #224 open and #225 blocked. The next Windows trial should check that a
surviving restricted controller can finish its own capture when a viewer
leaves, report the outcome and accept a fresh request while an independent
capture continues. A lost controller still gives no successor authority to
stop a trace.

## Viewer disconnect and fresh capture

**Can one restricted controller complete its own stop after the viewer
disconnects, then accept a new request while another capture continues?**
Yes in [both isolated Windows jobs](https://github.com/jwh3times/speed-of-light/actions/runs/52234719782).
[Replay the observations](viewer-prototype.html) in a browser.

| Controller mode | Disconnect to absence | Reader rows before / fresh | Peer rows before / between / during fresh / after | Longest peer gap |
| --- | ---: | ---: | ---: | ---: |
| [Display tracking](https://github.com/jwh3times/speed-of-light/actions/runs/52234719782/job/161530306192) | 1.48 ms | 0 / 0 | 69 / 29 / 102 / 497 | 32.37 ms |
| [Present calls only](https://github.com/jwh3times/speed-of-light/actions/runs/52234719782/job/161530306503) | 1.63 ms | 65 / 95 | 67 / 29 / 100 / 495 | 31.99 ms |

The clock starts when the service observes end of stream on the viewer
pipe and ends after the first absence check. It excludes disconnect
detection and reader exit. These are single observations. The service
also waited for a normal reader exit before acknowledging cleanup.

### What ran

Both guests ran Windows Server 2025 Datacenter 10.0.26100 with Hyper-V
Video 10.0.26100.1150. A filtered viewer launched a separate process
running the windowed [Direct3D 11 WARP workload](Warp.cpp) for 21 seconds.
It reported 1,056 and 1,058 successful presents respectively, with no
occlusions. These totals include time outside both captures.

The viewer and renderer ran in session 2. Direct tracing from the viewer
returned access denied. The controller, modified reader and independent
stock PresentMon 2.6.1 ran as LocalService in session 0. All five roles
reported only SeChangeNotifyPrivilege, no administrator access and no
Performance Log Users membership.

1. The renderer registered its own PID on a separate connection. The
   [controller](Viewer.cs) checked the account through the pipe ACL, the
   session and the connecting PID. It refused PID zero and the viewer's
   PID. The renderer connection stayed open throughout.
2. Once the reader confirmed a selected DXGI event, the viewer closed
   its pipe while the reader and renderer were still running. The original
   controller verified its live session, stopped it once by handle and
   checked absence. It retained no authority over that session afterwards.
3. The same viewer reconnected on a fresh pipe. After confirmation it
   waited 500 ms to leave a measurable gap, then explicitly selected the
   renderer again. The controller checked absence again and started a new
   session with a new GUID under the same name. Both rounds refused an
   occupied name and ended with stop status 0, query status 4201 and
   zero reported ETW loss.
4. The independent console tracked present calls for the selected renderer
   on its own 14-second timer. The service checked its GUID while capturing
   and after each reader exited. We grouped its 697 and 691 rows by
   `CPUStartQPCTime` against the service's disconnect, fresh start and final
   absence timestamps. Coverage in all four windows supports continuity.
   It cannot exclude individual missing events. Both guests confirmed
   service removal and no surviving trial processes or traces.

### Reproduction and limits

The [first attempt](https://github.com/jwh3times/speed-of-light/actions/runs/52234259032)
failed before capture. Windows denied the filtered viewer's attempt to set up
redirected output pipes. Both guests cleaned up. The successful revision
writes renderer diagnostics to the existing guest client folder with the
same permissions.

To repeat, restore the [one-time job](https://github.com/jwh3times/speed-of-light/blob/1d289aed622deeda2d1f60fb7bf7341bcca2d17f/.github/workflows/prototype-224.yml)
on the disposable branch. Its two hosted Windows jobs build the
[modified reader](reader.patch) and run [guest.ps1](guest.ps1) in
`viewer-display` and `viewer-presents` modes. Retire the workflow afterwards.

The viewer received lifecycle messages only. Both display readers saw
target DXGI events but emitted no display rows. Displayed intervals remain
unavailable. This cooperative renderer does not demonstrate verification of
an independently launched game, and the controller survived throughout.
Keep #224 open and #225 blocked. The next comparison needs a GPU-backed
Windows 11 desktop, the standalone hardware renderer and the same controller
to verify delivery of displayed intervals before and after reconnect.

## Windows 11 live reconnect

**Yes. The viewer received displayed intervals from the same standalone
Direct3D application on both sides of a disconnect.** The restricted
LocalService controller handled both requests. The independent stock
collector kept receiving events. [Replay both runs](viewer-prototype.html)
alongside the earlier software guests.

Windows 11 Pro 10.0.26300, GeForce RTX 3080 Ti, driver 32.0.16.2147,
windowed Direct3D 11 flip sequential, one surface. The standalone
[hardware renderer](Hardware.cpp) ran separately from the viewer, with
no registration pipe or tracing code. The viewer verified the executable
name, creation time, user, Windows session and liveness and held the
process handle. Its own tracing attempt failed with access denied in
both runs. Neither the viewer nor the controller was an administrator.

| Controller | Request | Displayed rows | Intervals acknowledged by the viewer (ms) | Acknowledgement |
| --- | --- | ---: | --- | ---: |
| Desktop with existing Performance Log Users membership | Initial | 42 | 30.5391, 33.3563, 30.5526 | 371 ms |
| Same desktop controller | Fresh | 93 | 25.0805, 33.2869, 30.5293 | 367 ms |
| LocalService without that membership | Initial | 43 | 30.5883, 30.5338, 30.5675 | 372 ms |
| Same LocalService controller | Fresh | 126 | 30.5662, 33.3457, 30.5341 | 366 ms |

The [desktop extension](DesktopViewer.cs) to the
[viewer trial](Viewer.cs) used the same modified PresentMon 2.6.1 reader,
frame typing and v2 metrics. It checked PID, surface, positive display
duration and a CPU start timestamp at or after the current session start.
The client acknowledged the first three displayed intervals while each
reader was alive. The controller continued draining the remaining rows.
No run reported an undisplayed row or trace loss. Final loss checks
occurred after acknowledgement, so the early samples were provisional.
The acknowledgement clock starts at the reader monitoring loop. It
includes waiting for three frames and cannot establish per-frame latency.

| Controller | EOF observed to absence check | Peer rows before / between / during fresh / after | Longest peer gap |
| --- | ---: | ---: | ---: |
| Desktop | 2.46 ms | 48 / 17 / 133 / 248 | 34.18 ms |
| LocalService | 3.15 ms | 48 / 21 / 132 / 245 | 34.26 ms |

Both independent captures finished their own 14-second timers with 446
rows. Both primary sessions in each trial closed with status 0, followed
by query status 4201. The first reader exited normally before the viewer
received confirmation. A fresh request followed a 500 ms pause. The same
controller checked absence again before starting a new session.

Across the entire desktop workload the renderer reported 500 successful
presents, 466 observed display advances and zero occlusions. Across the
LocalService workload it reported 901 successful presents, 847 advances
and 49 occlusions. Each had one statistics reset. The workload includes
setup time outside the traces. These counts cannot validate FPS accuracy.

### Repeat the comparison

From the disposable worktree, prepare the pinned stock console and build
the standalone window as in the [desktop comparison](#repeat-the-desktop-comparison).
Use clean disposable checkouts under `target/desktop224` with the exact
revisions and paths below. The reader builder patches the first checkout.

| Path | Repository | Commit |
| --- | --- | --- |
| `upstream224` | GameTechDev/PresentMon | `95d0312ab564d89f4b98278a3501ba347259f6cb` |
| `cereal224` | USCiLab/cereal | `ebef1e929807629befafbb2918ea1a08c7194554` |
| `headers224/concurrentqueue/moodycamel` | cameron314/concurrentqueue | `6dd38b8a1dbaa7863aa907045f32308a56a6ff5d` |

Run these from this folder with PowerShell 7, Visual Studio Build Tools
2026 (v145), .NET 10 and existing desktop tracing rights. The desktop
script opens only the standalone window and creates no Windows service.

```powershell
pwsh -NoProfile -File .\build-desktop-reader.ps1
dotnet publish Trial.csproj -c Release -r win-x64 --self-contained true --no-restore -o ../../../target/desktop224/kit
pwsh -NoProfile -File .\desktop-reconnect.ps1
```

For the separate service comparison the one-time administrator setup
followed the [trusted startup procedure](#how-the-trial-bound-the-request)
with the following changes.

1. Keep a handle to the selected standalone window. Verify its image,
   build digest, session and creation time. Stage the hash-checked kit
   including both native build digests under the protected trial folder.
2. The unelevated launcher runs the staged
   `Trial.exe display-watch <guid> 0 <pid> <creation-filetime>`. Setup
   checks the staged filtered `display-read` child, command line, owner
   and session and holds its process handle.
3. Register only the temporary manual-start LocalService trial using
   `display-reconnect-service <guid> <user-sid> <session> <pid> <creation-filetime> <viewer-pid>`.
   Check the registration and restrict privileges to SeChangeNotifyPrivilege.
   Publish the controller PID through the protected startup record. The
   viewer verifies the server PID. The controller binds both requests to
   the verified viewer, session and chosen target. The viewer keeps a
   separate connection open while closing its capture subscription.
4. Wait for normal shutdown. Remove the temporary service and staging
   folder. Independently check the registration, processes and ETW list.
   All were absent. The one-time setup scripts were discarded. An earlier
   preflight stopped before launch when it could not confirm a clean start.
   An independent query confirmed absence before the successful run.

The controller, both reader instances and independent collector in the
service comparison ran in session 0 with only SeChangeNotifyPrivilege.
The filtered viewer ran in session 1 with that same privilege. No account
membership, GPU setting or installed product service changed.

### Decision

Keep the single restricted controller as the candidate for further trials.
This proves live delivery to a setup-bound viewer for one window. It leaves
independent game selection, verifier trust, controller loss and sustained
streaming open. Keep #224 open and #225 blocked. Next, use the same fixture
to check that a live stream withholds samples when the target exits or
the viewer disconnects, including rows already waiting for delivery.

## Continuous delivery and withdrawal

**The restricted controller stopped releasing queued intervals at both
tested interruptions.** The viewer acknowledged 159 displayed intervals
in 16 batches across the two LocalService streams. The controller discarded
21 intervals already waiting and one more that arrived during shutdown.
[Replay all four streams and inspect the timing gaps](stream-prototype.html).

We used the same Windows 11 desktop, RTX 3080 Ti, standalone Direct3D
window and pinned reader as the [live reconnect trial](#windows-11-live-reconnect).
Each controller first observed the viewer closing its subscription while
the renderer stayed alive. The same viewer reconnected on a new pipe
and requested the same renderer. In that second stream, the viewer
confirmed the test window had exited and kept its subscription open
to check for late data.

| Controller and interruption | Displayed rows | Viewer acknowledged | Cleared from queue | Discarded during drain | Detection to absence | Longest batch gap |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| LocalService, disconnect | 105 | 93 | 12 | 0 | 2.34 ms | 562 ms |
| LocalService, target exit | 76 | 66 | 9 | 1 | 2.66 ms | 328 ms |
| Filtered desktop, disconnect | 68 | 63 | 5 | 0 | 2.34 ms | 266 ms |
| Filtered desktop, target exit | 81 | 70 | 9 | 2 | 2.43 ms | 545 ms |

In each row, the three counts after displayed rows sum to the reader
total. No interval remained queued. No reader reported an undisplayed
row or ETW loss. Both controllers, their readers and the stock peer had
only SeChangeNotifyPrivilege. Only the desktop control used existing
Performance Log Users membership. The viewer had neither administrator
nor tracing rights. Its direct trace attempt returned access denied.

### What the interruption checks establish

The [queue](Streaming.cs) held up to 64 displayed intervals per
subscription. The [controller](Viewer.cs) asked the viewer to check the
target before releasing a batch. The viewer checked its open process
handle and acknowledged each positive duration and strictly increasing
CPU timestamp after selection. The controller compared the receipt's
batch number and interval count with the batch it sent.

On the ninth check, at least three more intervals were waiting. In the
first stream the viewer closed the data pipe. In the second it requested
normal closure of the verified test window, waited for process exit and
reported it. The controller retired the queue on EOF or the exit report
and discarded later arrivals. A delayed positive reply exercised in memory
could not reopen it. On target exit the viewer read completion followed
by EOF without another batch. After disconnect the controller's accounting
and the new stream's timestamp check supplied the evidence.

These interruptions happened **before** the next grant. They leave open
the race between a positive reply and a write already in progress. The
cleanup clock starts at observed EOF or the exit report and ends at the
first absence check. It excludes detection delay and reader shutdown.

The independent 14-second capture reported 111, 20 and 79 presents before
disconnect, between captures and during the fresh capture for LocalService.
The desktop counts were 77, 19 and 84. The longest gaps were 32.39 and
33.40 ms respectively. The renderer had exited by the final stop, so
both peers recorded zero subsequent presents and finished normally.
Across the entire workload LocalService's renderer recorded 441 successful
presents, 50 occlusions and 409 display advances. The desktop control
recorded 227, zero and 207 respectively. Both recorded one statistics reset.

### Timing and next decision

The eight LocalService receipts arrived at 252, 513, 777, 1,214, 1,776,
2,324, 2,590 and 3,076 ms. After reconnect they arrived at 341, 591, 842,
1,107, 1,435, 1,701, 1,952 and 2,202 ms. Each clock starts in the reader
monitoring loop. The prototype waits at least 250 ms after a receipt, then
needs three waiting intervals and a new positive check. **It did not
maintain a steady 250 ms cadence.** Receipt gaps alone cannot establish
per-frame latency or identify where the wait occurred.

Keep #224 open and #225 blocked. Measure the time from each displayed
frame to reader arrival, dispatch and viewer receipt before choosing an
update policy. Separately check withdrawal during a write in flight.

### Reproduction

Follow the [Windows 11 build and startup steps](#repeat-the-comparison).
For the stream trial the viewer checks the standalone executable's SHA-256
and window title before requesting a normal close. If rebuilding the fixture,
verify the new build and update the fixture digest in `Streaming.cs` before
publishing the trial. The checked build used
`8FD216F9BBF2BB3D8CFC0B358D8F87B166D1387C92299961ED7376366C080654`.

For the filtered desktop run use `pwsh -NoProfile -File .\desktop-reconnect.ps1 -Stream`.
For the separate one-time administrator setup use `display-stream-watch`,
`display-stream-read` and `display-stream-service` in place of
`display-watch`, `display-read` and `display-reconnect-service` with the
same arguments. The launcher also confirmed the renderer had exited
before teardown. Independent checks found no remaining trial processes,
traces, service, registration or staging folder. The one-use setup scripts
were discarded. No GPU settings or account memberships changed.

## Frame timing and disconnect during a write

**The previous acknowledgement determined when the next batch could go
out.** Across 166 gaps within ten streams, the controller had its third
row within 123 ms of the previous acknowledgement. It started the next
liveness check 249.13 to 266.19 ms after that acknowledgement. The
controller sets its deadline using whole elapsed milliseconds, then polls.
The longest acknowledgement gap was 266.47 ms. These runs did not reproduce
the earlier 562 ms gap, so its cause remains open.

[Explore 1,410 intervals and download the CSV](timing-prototype.html#frames)
from the standalone replay. It includes every acknowledged interval,
with timestamps relative to each session's start. All five comparisons
used the same Windows 11 hardware fixture as the
[continuous delivery trial](#continuous-delivery-and-withdrawal).

### Where the time went

Each row combines the first stream and the fresh stream after reconnect.
Times in ms run from the start of display to the viewer reading the full
batch. Percentiles use the nearest rank over frames in that row.

| Run | Acknowledged frames | Median | 95th percentile | Maximum | Longest gap between acknowledgements |
| --- | ---: | ---: | ---: | ---: | ---: |
| LocalService | 120 | 232.61 | 368.93 | 413.74 | 265.78 |
| Desktop A | 123 | 233.54 | 373.47 | 415.85 | 266.18 |
| Desktop B | 120 | 228.39 | 368.17 | 414.74 | 265.77 |
| Extended A | 525 | 244.35 | 371.20 | 435.10 | 266.47 |
| Extended B | 522 | 245.96 | 371.20 | 431.60 | 266.39 |

For LocalService the mean was **238.80 ms**. Of that, 31.18 ms was the
displayed interval itself, 92.45 ms elapsed between its end and the
controller reading the CSV row, 115.10 ms between reading the row and
dispatch, and 0.07 ms between dispatch and viewer receipt. Across all
runs the longest measured dispatch to receipt was 0.344 ms.

The [pinned console's metric definitions](https://github.com/GameTechDev/PresentMon/blob/95d0312ab564d89f4b98278a3501ba347259f6cb/README-ConsoleApplication.md)
give display start as `CPUStartQPCTime + DisplayLatency`. Adding
`DisplayedTime` gives the end of the interval. [DesktopViewer.cs](DesktopViewer.cs)
timestamps a complete reader line before parsing it. That first delay
includes event delivery, PresentMon processing, buffering and scheduling.
The experiment cannot isolate those components. [Streaming.cs](Streaming.cs)
also records check start, dispatch just before the write, viewer receipt
before validation and the controller receiving the acknowledgement.
Both processes read the performance counter in milliseconds.

Only the first stream of the LocalService run and its reconnect were
cross-session. The four desktop comparisons used existing tracing rights.
No measured frame exceeded 500 ms. These short single-window runs exclude
unacknowledged frames and do not establish the latency gate for #225.

### What happened during the write

After eight acknowledged batches (32 for each extended stream), the
viewer granted another delivery. Only this batch was padded to 65,536
bytes on the pipe with a 4,096-byte output buffer. The viewer read exactly
16 bytes and reported a prefix. The controller checked that the write
was still pending, then asked the viewer over a separate connection to
close the data pipe. In every run the write ended with I/O error
`0x8007006D`. No complete batch was acknowledged. A prefix had crossed
the pipe, so all intervals in that write are **unconfirmed**.

| Run | Intervals in interrupted write | Close request to write failure (ms) | Observed EOF to trace absence (ms) | Independent present calls before / between / after reconnect |
| --- | ---: | ---: | ---: | --- |
| LocalService | 10 | 1.02 | 3.24 | 77 / 19 / 74 |
| Desktop A | 6 | 5.03 | 2.39 | 78 / 19 / 73 |
| Desktop B | 11 | 1.86 | 2.60 | 77 / 19 / 75 |
| Extended A | 7 | 2.69 | 3.97 | 277 / 17 / 275 |
| Extended B | 7 | 1.96 | 2.87 | 276 / 19 / 274 |

The controller waited for the write to settle, observed EOF, retired
the queue and stopped only its own trace. Each fresh request required
confirmed cleanup. Its viewer accepted only timestamps newer than that
selection. The renderer exited during the second stream. The viewer
observed completion and EOF without another batch.

Of 1,526 displayed rows, 1,410 were acknowledged, 41 were in interrupted
writes, 48 were cleared on target exit and 27 arrived while draining.
No queue remained and no trace loss was reported. Padding made the
interruption reproducible. A normal short write can complete before
the controller detects disconnect, and this trial does not establish
that already delivered bytes can be withdrawn.

### Cleanup and reproduction

Extended A recorded successful stop and absence checks for both captures
and a normal peer exit, but the launcher's final trace check failed.
It combined an enumeration error and a matching trace in one condition.
Two independent enumerations then found no trial trace. The launcher now
reports those causes separately. Extended B passed the final check.
Independent checks also confirmed removal of the temporary service,
registration, staging folder and trial processes. The one-time setup
scripts were removed. No account membership or GPU setting changed.

Use the [stream setup](#continuous-delivery-and-withdrawal) with
`pwsh -NoProfile -File .\desktop-reconnect.ps1 -Timing` for the shorter
desktop run or `-Extended` for 32 batches per stream. For the one-time
LocalService comparison append `timing` to the arguments of
`display-stream-watch` and `display-stream-service` and verify the same
suffix on the filtered `display-stream-read` command. The peer ran for
14 seconds in the short runs and 26 seconds in the extended runs.

## Fixed dispatch deadlines

**A fixed clock helped keep viewer updates 250 ms apart. At the recorded
pace it did little for the time from display to receipt.** With a slower
acknowledgement, the fixed clock absorbed some of the delay. Once an
acknowledgement took longer than a period, skipping busy slots could
leave the viewer waiting half a second between updates.

Open [the offline replay](timing-prototype.html) locally. Choose **Slow
viewer** to delay each acknowledgement after the viewer reads a batch.
Choose **Missed deadline** to see what happens when the next write would
overlap. **Recorded frames** opens the original observations and CSV.

### What changed in the replay

The current rule waits 250 ms after confirmation. The alternative schedules
checks every 250 ms from the first check in each stream. It skips a slot
if the previous batch still awaits confirmation or fewer than three rows
are ready. Neither rule sends a catch-up burst. Both retain the liveness
check, 64-row limit and one outstanding batch per viewer.

The inputs are the 1,410 acknowledged intervals from ten streams above.
Each stream ends at its last recorded acknowledgement. The model assumes
successful checks and treats the start of the write as the queue snapshot.
It reuses the measured check, transfer and confirmation times by batch
position, repeating the last costs for any extra batch. The signed difference
between each recorded wait and 250 ms approximates variation in wake times.
The replay applies that difference to the next deadline under either rule.
It models continuous delivery up to the cutoff, without the trial's deliberate
interruption at a specific batch number.

The current rule with zero added delay reproduced all 176 batches, their
check, dispatch, receipt and acknowledgement times, and every interval's
batch assignment. Across delays from 0 to 500 ms in 5 ms steps, with and
without wake variation, no check overlapped the previous outstanding batch.
The largest modeled queue held 26 rows. No fixed slot was skipped for lack
of rows in this sample.

### Viewer results

Values separated by a slash give **current / fixed**. Gaps are between
consecutive viewer receipts within a stream. Display-to-receipt times use
the same intervals under both rules in each row, with nearest-rank
percentiles. All times are in milliseconds.

| Added acknowledgement delay | Received by cutoff | Paired intervals | Median gap | Median display to receipt | 95th percentile | Paired over 500 ms | Busy slots skipped by fixed clock |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 0 | 1,410 / 1,396 | 1,396 | 263.69 / 250.26 | 244.91 / 243.98 | 371.20 / 373.39 | 0 / 0 | 0 |
| 50 | 1,345 / 1,396 | 1,342 | 313.65 / 250.26 | 277.70 / 245.57 | 433.90 / 374.13 | 0 / 0 | 0 |
| 200 | 1,283 / 1,396 | 1,283 | 463.50 / 250.26 | 345.87 / 245.83 | 559.82 / 373.39 | 220 / 0 | 0 |
| 250 | 1,308 / 1,367 | 1,300 | 513.45 / 484.51 | 373.46 / 311.67 | 615.21 / 583.89 | 337 / 215 | 59 |
| 300 | 1,350 / 1,339 | 1,315 | 563.45 / 500.28 | 398.67 / 375.26 | 651.43 / 609.05 | 419 / 332 | 88 |

With no added delay, the fixed clock sent 180 batches. In four streams,
14 intervals arrived after the last fixed dispatch that could reach the
viewer by cutoff. Their eventual outcome is unknown. Of the 1,396 paired
intervals, 879 arrived earlier, 480 later and 37 at the same time. Only
the two LocalService streams crossed sessions. On those 120 intervals,
the 95th percentile fell from 368.93 to 362.38 ms.

Removing wake variation narrowed the median gap comparison to 250.32
versus 250.00 ms at the recorded pace. At 250 ms added delay, removing
variation increased skipped slots from 59 to 88. Performance near this
boundary depends on when Windows actually runs the check.

Keep #224 open and #225 blocked. This simulation excludes interrupted
and discarded rows, assumes unchanged transfer costs and cannot explain
the earlier 562 ms gap. The [live comparison](#live-dispatch-deadlines)
below tested the same schedules on new frame arrivals.

## Live dispatch deadlines

**Keep the current schedule as the baseline.** Fixed checks shortened
the median update gap in every comparison. They did not reliably reduce
the time from display to receipt. Four attempts on the fixed clock stopped
at the 64-row queue limit. In one, the reader supplied two seconds of
displayed intervals in less than a millisecond.

[Explore the completed trials and download the CSV](live-schedules.html)
by opening the file locally. Each comparison used the standalone Direct3D
window, the existing desktop tracing rights and a viewer without those
rights. All processes ran in the same Windows 11 desktop session. No
service was installed. These runs cannot establish cross-session timing.

### Completed measurements

Each cell with two values gives **wait after acknowledgement / fixed
clock**. Times are in milliseconds. Each rule received eight batches
before disconnect and eight after reconnect. Gaps and wake offsets
exclude the first batch of each stream. Wake offset measures check start
minus the nominal due time, including any wait for three rows. Display
to receipt uses nearest-rank percentiles over confirmed intervals. The
two rules observed separate windows of time with different arrivals.

| Order | Added delay | Intervals | Median wake offset | Median receipt gap | Longest receipt gap | Display to receipt p95 | Over 500 ms | Peak queue |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Reverse | 0 | 127 / 156 | 13.63 / 12.25 | 264.04 / 250.83 | 327.70 / 500.19 | 377.51 / 606.27 | 0 / 20 | 11 / 18 |
| Reverse | 200 | 212 / 180 | 14.02 / 4.81 | 466.57 / 252.63 | 546.30 / 506.99 | 698.88 / 669.40 | 69 / 52 | 19 / 19 |
| Reverse | 300 | 255 / 271 | 13.59 / 11.07 | 565.39 / 498.98 | 623.93 / 1,747.39 | 902.37 / 1,867.35 | 141 / 108 | 34 / 61 |
| Forward | 0 | 119 / 118 | 9.12 / 13.53 | 260.16 / 249.87 | 265.24 / 264.81 | 371.62 / 360.89 | 0 / 0 | 11 / 11 |
| Forward | 200 | 210 / 182 | 13.88 / 8.94 | 466.93 / 264.94 | 473.55 / 761.91 | 650.22 / 652.68 | 56 / 45 | 19 / 19 |
| Forward | 300 | 268 / 215 | 3.26 / 7.61 | 565.73 / 498.25 | 580.02 / 515.18 | 714.95 / 810.50 | 101 / 99 | 24 / 24 |

The reverse series ran first. In the forward series the fixed 200 ms
attempt failed. We repeated that case and ran the rest individually.
The table excludes earlier exploratory runs and failed attempts. It
cannot estimate a failure rate or isolate the effect of scheduling.

With 200 ms added, the fixed clock skipped seven slots in reverse order
and eight in forward order because fewer than three rows were ready.
The replay predicted none. With 300 ms added, each order skipped 14
slots while awaiting a reply. The reverse run skipped five more for
insufficient rows. These counts stop at the final confirmed batch in
each stream. The log's final counters include the withdrawal check.

### Queue overflow

Three fixed 300 ms attempts failed during exploration, twice after
reconnect and once on the initial stream. Moving the summary out of
the live output pipeline did not eliminate the failure. A separate
preflight stopped on an incomplete trace enumeration before capture.
The launcher now retries only that enumeration error (`0x80071068`),
refuses any observed trial trace immediately and requires a successful
enumeration. One reverse cleanup needed a repeat enumeration.

In the instrumented fixed 200 ms failure, after eight confirmed batches,
the row reader went 1,971.19 ms without adding a row. At 4,745.12 ms
the 65th row reached the full queue. Its display timestamp was 2,002.81 ms
after the oldest queued row, which had arrived just 0.91 ms earlier.
The longest interval from a completed flush to the next poll was 235.33 ms.
Verification took at most 0.97 ms and the flush call at most 0.42 ms.
The trial aborted and confirmed trace removal with zero reported loss.

The completed reverse fixed 300 ms reconnect showed a similar 1,856.55 ms
gap in row arrivals. The longest gap between independent present calls
in that run was 32.25 ms. The queue reached 61 rows. These observations
locate a delay before queue insertion. They cannot distinguish event
delivery, reader processing, output buffering and scheduling. The
controller also waits for each acknowledgement before its next flush,
so changing reply time can change the arrival pattern itself.

### Accounting and reproduction

For the 24 completed streams, all 192 confirmed batches passed the live
target check. No following check preceded the previous acknowledgement.
Of 2,691 displayed rows, 2,313 reached confirmed batches, 148 were in
interrupted writes, 177 were cleared and 53 arrived while draining.
Every interrupted write settled before retirement. Every final queue
was empty. All 24 trace stops reported zero loss and confirmed absence.
An independent check found no trial processes, service or traces.

Use the [desktop kit](#continuous-delivery-and-withdrawal) and republish
the prototype from this folder. The launcher opens only the standalone
window. It stops on a failed case and keeps each local transcript under
`target/desktop224` in this worktree.

```powershell
dotnet publish Trial.csproj -c Release -r win-x64 --self-contained true --no-restore -o ../../../target/desktop224/kit
pwsh -NoProfile -File .\compare-schedules.ps1 -Reverse
pwsh -NoProfile -File .\compare-schedules.ps1
pwsh -NoProfile -File .\desktop-reconnect.ps1 -Schedule fixed200
```

The [reader timing trial](#reader-timing-and-continuous-flushing) below
measured when each row reached the writer and the controller.

## Reader timing and continuous flushing

**Continuing to flush during a slow reply reduced routine delays before
CSV formatting. It did not prevent a long stall.** One attempt went
1,419 ms between rows even though the controller kept polling. Keep
#224 open and #225 blocked. The evidence does not justify choosing a
production schedule.

[Explore the measurements and download both CSVs](reader-timing.html)
by opening the file locally. The report separates the incomplete run
from the completed comparisons. All trials used the standalone Direct3D
window and the non-admin Windows desktop kit in one session. No installed
service or GPU tuning was involved.

### What the clocks measure

[The desktop reader patch](row-clock.patch) samples the performance
counter on entry to the v2 CSV row writer and again before adding the
two timestamps and newline. The controller samples it after reading the
complete line. All three use the same counter frequency. The last
interval includes writing the remaining fields, flushing stdout, the pipe,
scheduling and reading the line. The first interval starts at display
end and includes all processing up to the writer call.

In both modes the controller checks ownership and the competing capture
before flushing its trace. In **pause** mode the controller waits for a
reply after sending the batch. In **continue** mode it repeats the checks
and trace flush with a nominal 10 ms delay while the same read is pending.
The next batch still requires a matching reply and a fresh liveness check.
The two-second reply timeout and 64-row bound are unchanged.

### Completed comparisons

Values give **pause / continue** in milliseconds. Row timings cover
displayed rows before queue retirement. Gaps exclude startup and never
cross streams. The last two columns use confirmed viewer receipts only.
Each case contains two streams of eight deliveries. Percentiles use
nearest rank. The windows had different frame arrivals and durations.

| Dispatch rule | Added reply delay | Display end to writer p95 | Longest gap between writer starts | Longest gap between controller reads | Median viewer update gap | Display start to receipt p95 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Fixed | 0 | 138 / 138 | 111 / 110 | 110 / 110 | 248 / 249 | 357 / 367 |
| Fixed | 200 | 304 / 150 | 332 / 110 | 329 / 110 | 496 / 249 | 564 / 355 |
| Fixed | 300 | 397 / 148 | 436 / 112 | 436 / 112 | 498 / 498 | 590 / 601 |
| After reply | 0 | 150 / 137 | 111 / 111 | 111 / 111 | 264 / 264 | 385 / 368 |
| After reply | 200 | 291 / 138 | 328 / 110 | 328 / 110 | 466 / 466 | 558 / 571 |
| After reply | 300 | 389 / 156 | 435 / 222 | 435 / 222 | 574 / 562 | 667 / 671 |

With fixed checks and 200 ms added, pausing left ten deadlines with
fewer than three rows ready. Continuing to flush left none. With 300 ms
added, both modes skipped 14 busy slots before the last confirmed
deliveries. Earlier row availability could not shorten that wait. With
normal replies, no additional flush fired in either schedule.

Across the completed comparisons, formatting took at most 0.21 ms and
handoff at most 2.89 ms. The 24 streams had 2,529 rows before retirement
and 47 more while draining. Of those 2,529, the viewer confirmed 2,212,
144 belonged to interrupted writes and 173 were cleared. No check
overlapped an outstanding delivery. All final queues were empty. No
overflow occurred in this series. The continued mode issued 1,055
additional flushes. CPU cost was not measured.

### Incomplete trial

The first continuous run with the after-reply schedule and a 200 ms delay
stopped during the second stream. It reached eight deliveries but did
not confirm withdrawal while the reader was active. Both trace stops
reported zero loss and confirmed absence. The launcher confirmed cleanup.
The incomplete CSV preserves 129 initial and 127 fresh row observations.
Its blank delivery fields indicate that this file contains row clocks only.

On reconnect, rows 63 and 64 reached the controller 1,419.00 ms apart.
Their writer calls began 1,418.95 ms apart. Row 64 waited 1,447.64 ms
from display end until formatting began. On that stream the longest pause
between polls was 16.20 ms. Verification took at most 0.68 ms and the
flush call at most 0.68 ms. Formatting never exceeded 0.05 ms and handoff
never exceeded 0.28 ms. The queue peaked at 46 rows. This locates the
delay before CSV formatting. It does not isolate event delivery, frame
completion or output thread scheduling, or establish the cause of the
earlier overflows.

### Reproduction

Use the pinned desktop sources above. The builder applies the row clocks
only to the disposable desktop reader. Run from this folder. Local
transcripts stay under the worktree's `target/desktop224`.

```powershell
pwsh -NoProfile -File .\build-desktop-reader.ps1
dotnet publish Trial.csproj -c Release -r win-x64 --self-contained true --no-restore -o ../../../target/desktop224/kit
pwsh -NoProfile -File .\compare-flush.ps1
pwsh -NoProfile -File .\compare-flush.ps1 -AfterAck -Reverse
```

The second command series stopped at the incomplete trial. We completed
the last pair individually with `desktop-reconnect.ps1 -Schedule ack200`
and `-FlushMode during` then `-FlushMode wait`. Independent checks found
no trial processes, service or traces after the runs.

Next measure when the reader dequeues present events and how long each
output loop takes. The [pinned output thread](https://github.com/GameTechDev/PresentMon/blob/95d0312ab564d89f4b98278a3501ba347259f6cb/PresentMon/OutputThread.cpp#L588-L635)
includes a 100 ms sleep. Measure time spent waiting for completed events
separately from time between output iterations before changing that delay.

## The blocked output loop

[Open the output loop replay and CSV](output-loop.html) locally. It starts
at iteration 34 of run J. The next iteration shows the burst. The file
contains 974 iterations in 28 streams, including failed attempts.

The [loop patch](loop-clock.patch) takes a snapshot of completed events
still deferred under the consumer's existing queue mutex. It records the
last reason the consumer stopped advancing the ready count. The flag bits
are 1 for present stop, 2 for flip frame type and 4 for frame ID. A blank
means that the build did not record reasons. For every iteration the
reader records loop start, both sides of dequeue and the end of processing.
We matched each displayed row to the iteration that formatted it using
the performance counter. The ready and deferred counts cover the reader's
event queue. Only displayed rows for the selected PID enter the delivery
queue. The two counts cannot be compared as frame totals.

### A two-second gap

In run J, with frame types enabled, fixed deadlines and a 300 ms reply
delay, the controller continued flushing throughout each wait. Displayed
rows stopped arriving for 2,073.69 ms. Output loop starts were at most
111.52 ms apart. Each dequeue took under 0.004 ms. The longest processing
step took 1.39 ms or less. The output thread was still running.

| Iteration | Time at dequeue (ms) | Ready | Still deferred | Last wait | Displayed rows observed |
| ---: | ---: | ---: | ---: | --- | ---: |
| 18 | 1,881 | 0 | 42 | Flip frame type | 0 |
| 34 | 3,626 | 0 | 333 | Flip frame type | 0 |
| 35 | 3,734 | 346 | 1 | Flip frame type | 65 |

Seventeen consecutive dequeues returned nothing while completed events
accumulated behind a wait for flip frame type. In iteration 35, 65
displayed rows spanning 1,994.49 ms arrived within 1.20 ms. The controller
refused the 65th row and stopped its trace. No reader ring overflow or
ETW loss was reported. The 64-row limit held. This locates the blockage
for J. We cannot assign this cause to the earlier uninstrumented failures.

The pinned [consumer](https://github.com/GameTechDev/PresentMon/blob/95d0312ab564d89f4b98278a3501ba347259f6cb/PresentData/PresentMonTraceConsumer.cpp#L2448-L2467)
can release a stale deferral after the [two-second limit](https://github.com/GameTechDev/PresentMon/blob/95d0312ab564d89f4b98278a3501ba347259f6cb/PresentMon/MainThread.cpp#L385-L388).
The timing is consistent with this mechanism. The probe did not record
which event or timeout released the wait. We left the 100 ms output
sleep, deferral policy and queue capacity unchanged.

### Comparison runs

All runs kept flushing during replies. Display-only mode removed
`--track_frame_type` from the reader and turned off the corresponding
provider setting. Each trial checked whether the column was present.
The following counts exclude the separate Rally game runs.

| Runs | Rule and extra delay | Frame types | Streams | Loop iterations | Highest deferred count | Confirmed intervals | Longest gap between rows (ms) |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: |
| D, G | After reply, 200 ms | On | 4 | 152 | 2 | 421 | 112.44 |
| E, F | After reply, 200 ms | Off | 4 | 152 | 0 | 425 | 112.28 |
| H | Fixed, 200 ms | Off | 2 | 45 | 0 | 119 | 110.96 |
| I | Fixed, 200 ms | On | 2 | 44 | 2 | 120 | 111.87 |
| J | Fixed, 300 ms | On | 1 | 36 | 333 | Incomplete | 2,073.69 |
| K, L, M | Fixed, 300 ms | Off | 6 | 243 | 0 | 695 | 112.19 |

Across the six display-only comparisons, all 440 dequeues reported zero
deferred events. The viewer confirmed 1,239 intervals. Of the remaining
201 rows, 80 were in interrupted writes, 94 were cleared and 27 arrived
while draining. None remained queued. The figures describe separate
short captures. They do not establish a failure rate or validate FPS.

Before adding the reason flags, A and B recorded 241 and 235 successful
present calls but no display advances. All 112 dequeues were empty.
Treat both as unavailable. In C, after a one-time display request, the
renderer recorded 96 advances. The longest row gap was 1,414.41 ms.
The reader had 204 deferred events at its last dequeue and stopped before
confirmed withdrawal. All four incomplete attempts, including J, reported
stop success, trace absence and zero ETW loss. J needed a second trace
enumeration at preflight. Each launcher confirmed cleanup.

### Standalone game

[Rally](Rally.hpp) is a small Direct3D 11 paddle game built into a
separate executable. Move the mouse inside its window to control the
paddle. A demonstration player starts automatically. All recorded runs
used that player. The game has no tracing, service connection or GPU
tuning code. The launcher starts it before starting the controller.
The viewer checks the kit path and digest, process creation time, user,
session and live handle. Only a verified test window can be asked to close.

In R and S the controller ran on the desktop using existing tracing
rights. The viewer lacked those rights. It saw access denied when it
attempted a direct trace. It confirmed 60 displayed intervals before
disconnect and 60 more after reconnect in each run. In S the first three
were 30.5713, 30.5776 and 30.5335 ms. Before selection the viewer refused
zero, a stale creation time, its own executable, a wrong expected owner
and a wrong expected session. The last two checks used the real target
token with mismatched expectations. No second account signed in. The
competing trace received 73, 19 and 71 present calls before, between and
during the fresh capture. Both trace stops reported zero loss, and the
viewer observed target exit with no late batch.

### Reproduce the comparison

Use the pinned sources and desktop kit above. The optional
[`-WakeDisplay` request](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-setthreadexecutionstate)
resets the display idle timer once before launch. It leaves the power
plan unchanged. Omit `-DisplayOnly` for the frame-type control.

```powershell
pwsh -NoProfile -File .\build-desktop-reader.ps1
dotnet publish Trial.csproj -c Release -r win-x64 --self-contained true --no-restore -o ../../../target/desktop224/kit
pwsh -NoProfile -File .\build-rally.ps1
pwsh -NoProfile -File .\desktop-reconnect.ps1 -WakeDisplay -DisplayOnly -Schedule fixed300 -FlushMode during
pwsh -NoProfile -File .\desktop-reconnect.ps1 -WakeDisplay -DisplayOnly -Schedule fixed0 -FlushMode during -Rally
```

## Rally through LocalService

In run T a session 1 viewer received [120 confirmed intervals](rally-service.csv)
from Rally via the session 0 controller. In the [output loop replay](output-loop.html)
choose **T · LocalService and Rally** for the first stream and select the
fresh stream from the recording list for the reconnect.

The same Windows 11 Pro 26300 host and RTX 3080 Ti ran the windowed Direct3D 11
game with its automatic player. Rally recorded 305 presents, 301 display
advances and no occlusions over its lifetime. Capture covered two shorter
windows. The game ran independently of the viewer and closed at the end of
the trial. No input from the user was needed.

To repeat this trial with approval, build the desktop kit and Rally as above.
Use the protected setup in [live reconnect](#windows-11-live-reconnect).
Include the game binary and its digest in the verified kit. Bind the viewer
to the verified setup process and session. Never accept a caller-supplied
digest as proof. Use the suffix `fixed0 during displayonly` on
`display-stream-watch`, `display-stream-read` and `display-stream-service`.
This selects the modified x64 PresentMon 2.6.1 reader, continuous flushing,
fixed 250 ms checks, one outstanding delivery and no added viewer delay.

Setup verified 250 files and registered the manual-start Sol224Trial service
temporarily. The controller, both attached readers and the independent peer
ran as LocalService in session 0. They and the session 1 viewer had only
SeChangeNotifyPrivilege, without administrator or Performance Log Users
membership. The viewer's direct trace attempt failed with access denied
(error 5). It checked the running game's path, digest, creation time, owner,
session and liveness. It rejected PID zero, a stale creation time, an
unexpected image, a wrong expected owner and a wrong expected session.
The last two used mismatched expectations against the real token.

| Stream | Displayed rows | Confirmed in 8 batches | Interrupted | Cleared | Drained late | Time to confirm trace absent |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Initial | 72 | 59 | 8 | 0 | 5 | 19.49 ms from viewer EOF |
| Fresh | 73 | 61 | 0 | 11 | 1 | 63.61 ms from game exit notification |

The viewer read only a prefix of the interrupted write. The write failed
with 0x8007006D 10.29 ms after the disconnect signal. After reconnect the
viewer saw completion and EOF with no batch after game exit. Both queues
peaked at 11 and ended empty. The 45 output iterations had no deferred
events. Neither reader reported ring overflow or trace loss. Both owned
stops returned 0 and both absence queries returned 4201. The competing
trace received 77, 18 and 79 rows before, between and during fresh capture.
Its longest observed gap was 32.20 ms.

The CSV uses relative milliseconds per stream. Subtract display start from
viewer receipt for each confirmed interval. The nearest-rank median was
249.69 ms, the 95th percentile 405.09 ms and the maximum 479.36 ms.
Across the 14 gaps between batch receipts within a stream, the median was
248.66 ms and the maximum 318.57 ms. These figures exclude the 25 rows
without a confirmed receipt. They cannot establish application FPS or
general latency compliance.

After teardown we verified absence of the trial service and registration,
staging folder, trial processes and traces. No group membership, GPU tuning
setting or installed product changed.

## Prototype decision

Use the pinned 2.6.1 x64 reader with the service-owned trace, display
tracking, no frame classification, QPC milliseconds and v2 metrics.
Keep continuous flushing, fixed 250 ms checks, one outstanding batch,
the 64-row limit and explicit withdrawal. Only displayed intervals are
eligible. Leave application FPS unavailable. Treat uncertain ownership,
overflow, silence without health evidence and late loss reports as gaps.
Measure overhead and latency in #225 before any production commitment.

| #224 criterion | Evidence and limits |
| --- | --- |
| Pinned console and stream | [Columns and limitations](#scope-and-evidence), real desktop and [cross-session streams](#continuous-delivery-and-withdrawal). The candidate is a modified reader. |
| Least privilege and selection | [Rally through LocalService](#rally-through-localservice) worked with only SeChangeNotifyPrivilege and a viewer without tracing rights. A live PID reuse and a second signed-in user were not available. |
| Display, drops and loss | [Simultaneous surfaces](#observations), undisplayed rows, separate ETW and ring counters, and a measured delivery overflow. No live ETW loss was forced. |
| Isolation and shutdown | [Disabled, exit and cancellation](#refusal-coexistence-and-shutdown), [reader loss](#service-owned-trace), peer continuity, and [controller loss](#controller-crash). Abrupt loss of the sole owner can leave an orphan. Refuse takeover or blind restart. |
| Reproduction and candidate | Commands above and [SDK evaluation](#initial-decision-before-the-isolated-trial). The SDK would introduce another service. No SDK service, LocalSystem fallback or account change was used. |

The final disabled command returned 4201. The [simulated service](#capture-failure-and-gpu-control)
again matched all 600 baseline statuses across five interruptions and
returned fans to firmware on sensor loss. That experiment did not measure
real-time fan deadlines. The [Call of Duty attempt](#windows-11-localservice-and-separate-game)
refused an unverifiable game. Run T answered the prototype question for
Rally with a setup-bound viewer. Keep production blocked pending the
[measurement trial](https://github.com/jwh3times/speed-of-light/issues/225),
including failure recovery and verification across users.
