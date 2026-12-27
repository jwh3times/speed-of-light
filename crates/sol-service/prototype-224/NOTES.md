# Prototype 224 • Can an unelevated client see displayed frames?

**Verdict — feasible with existing tracing rights, still conditional for deployment.**
A real PresentMon 2.6.1 x64 process delivered display intervals to a separate client through a
console-hosted broker running under the same interactive account. The game substitute was a
two-window WPF workload. The Windows service account and cold-start permissions of a default
installation remain unproven. Keep [#224](https://github.com/jwh3times/speed-of-light/issues/224)
open. This branch is disposable.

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
- Capture drains to PresentMon's own deadline on cancellation or failure. It does not issue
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

## Decision for the maintainer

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
