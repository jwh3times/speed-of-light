# PresentMon frame metrics on Windows

For [#24](https://github.com/jwh3times/speed-of-light/issues/24), [OVL-1 and OVL-4](../PRD.md).
Intel's [PresentMon v2.6.1](https://github.com/GameTechDev/PresentMon/tree/v2.6.1#presentmon)
uses Event Tracing for Windows (ETW) to observe presents without injecting code into the game.
Both interfaces expose individual frames. The [Windows trial](#windows-trial) used a modified
console reader. The [offline SDK measurement](capture-validation.md#offline-sdk-retention-measurement)
exercises the pinned reader with synthetic samples. The
[live SDK comparison](capture-validation.md#same-process-and-child-process-comparison)
returned no rows in a Windows 11 guest whether the renderer ran inside the client
or in a separate process.

## Capture and deployment

- The standalone [console executable](https://github.com/GameTechDev/PresentMon/blob/v2.6.1/README-ConsoleApplication.md#command-line-options)
  can target a PID with `--process_id`, stream CSV with `--output_stdout` or read a saved ETL
  trace. Options change the CSV columns. Check the header against the chosen release and flags.
- The [SDK](https://github.com/GameTechDev/PresentMon/blob/v2.6.1/README-Service.md) needs
  Intel's service. Since 2.3.1 the service installs its matching `PresentMonAPI2.dll`.
  Intel recommends loading that copy dynamically. A separately shipped copy can be incompatible.
  The optional loader DLL can ship with a client. The
  [C API](https://github.com/GameTechDev/PresentMon/blob/v2.6.1/IntelPresentMon/PresentMonAPI2/PresentMonAPI.h#L395-L439)
  tracks a PID and offers queued frames (`pmConsumeFrames`) or windowed statistics
  (`pmPollDynamicQuery`).

## Permissions and session ownership

[Windows](https://learn.microsoft.com/en-us/windows/win32/api/evntrace/nf-evntrace-starttracew)
allows an elevated administrator, a Performance Log Users member or a service running as
LocalSystem, LocalService or NetworkService to control ordinary ETW sessions. These rights
apply to the trace controller. For the SDK, Intel's service handles collection.
[Intel documents](https://github.com/GameTechDev/PresentMon/blob/v2.6.1/README.md#user-access-denied)
that an unelevated console may miss names of short-lived or other users' processes.
Session names must be unique. The console's `--stop_existing_session` can interrupt another
capture using the same name. Treat access denial or a name collision as unavailable capture.

By default [Windows creates a child process in the caller's security context](https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-createprocessw).
Launching the console that way from the [installed service](../adr/0002-service-trusts-only-admin-owned-state.md)
would give it LocalSystem rights. Checking the executable's identity does nothing to limit
those rights. The [PRD](../PRD.md#8-non-functional-requirements) limits elevation to the service.

The [Windows service runs in session 0](https://learn.microsoft.com/en-us/windows/win32/services/interactive-services).
In the user's session, Windows can identify the
[foreground window](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getforegroundwindow)
and its [owning process](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getwindowthreadprocessid).
Focus can be temporarily absent. A process ID alone cannot distinguish a game from a browser
playing video or identify which of several swap chains belongs to the game window.

## Windows trial

In the [Rally trial](https://github.com/jwh3times/speed-of-light/blob/a3320a7c01ac90e9209b9efdcf4c9d8cd6192ad9/crates/sol-service/prototype-224/NOTES.md#rally-through-localservice)
on Windows 11, a temporary LocalService controller owned the trace in session 0. The controller
and modified x64 reader had only `SeChangeNotifyPrivilege`. The viewer in session 1 could
not start a trace. It received 59 displayed intervals before disconnecting and 61 after
reconnecting. No group membership changed and the trial required no Intel service.

Trusted setup bound the viewer to the user's session. The viewer verified the running game
with the user's rights. This leaves verification across users and arbitrary games unproven.
In a separate trial, a [controller crash](https://github.com/jwh3times/speed-of-light/blob/a3320a7c01ac90e9209b9efdcf4c9d8cd6192ad9/crates/sol-service/prototype-224/NOTES.md#controller-crash)
left the trace running after its sole owner exited.

The [reader comparison](https://github.com/jwh3times/speed-of-light/blob/a3320a7c01ac90e9209b9efdcf4c9d8cd6192ad9/crates/sol-service/prototype-224/NOTES.md#the-blocked-output-loop)
showed that waiting for frame type could delay delivery until a burst overflowed the queue.
The Rally trial kept display tracking on and frame classification off. Application FPS was
unavailable. This trial established delivery for one game. It did not establish accuracy or
performance across workloads.

## What counts as a frame

- Keep each process's swap chains separate. The
  [CSV](https://github.com/GameTechDev/PresentMon/blob/v2.6.1/README-ConsoleApplication.md#csv-columns)
  identifies them by `ProcessID` and `SwapChainAddress`. `MsBetweenPresents` measures time
  between present calls. `DisplayedTime` measures time on screen in milliseconds. With display
  tracking enabled, `NA` indicates an undisplayed frame. Counting every row inflates displayed
  FPS when frames drop. `--exclude_dropped` removes those rows and loses the drop count.
- The console's `--track_frame_type` needs application or driver instrumentation to identify
  generated frames. The [release CSV writer](https://github.com/GameTechDev/PresentMon/blob/v2.6.1/PresentMon/CsvOutput.cpp#L48-L65)
  also labels repeated and unset types as `Application`. That label alone cannot establish
  how many distinct frames the game rendered.
- The [SDK header](https://github.com/GameTechDev/PresentMon/blob/v2.6.1/IntelPresentMon/PresentMonAPI2/PresentMonAPI.h#L59-L223)
  distinguishes application, presented and displayed FPS. Its percentile options omit 0.1 %
  and 99.9 %. Reproducing both lows from frame intervals requires a defined frame population,
  time window and calculation. A percentile and the mean of the slowest frames differ.

## Interpreting lows

[NVIDIA's FrameView guide, page 19](https://images.nvidia.com/content/geforce/technologies/frameview/frameview-1-7-user-guide-web-version.pdf#page=19)
distinguishes an average over the slowest fraction of frames from the cutoff that separates
them from the rest. Even an average needs a definition. If the slowest two intervals take
20 ms and 80 ms, they span 100 ms together, or 20 FPS. Averaging their individual rates
(50 and 12.5 FPS) gives 31.25 FPS. The guide alone cannot establish which calculation would
match FrameView.

## Redistribution

Intel's [MIT terms](https://github.com/GameTechDev/PresentMon/blob/v2.6.1/LICENSE.txt)
permit redistribution with the copyright and permission notices. Preserving those notices
is compatible with [AGPL-3.0-only section 7(b)](../../LICENSE). Section 6 still applies to
distribution of covered binaries. Check the exact files bundled against Intel's
[third-party notices](https://github.com/GameTechDev/PresentMon/blob/v2.6.1/THIRD_PARTY.txt).
For example, a package containing Chromium Embedded Framework must reproduce its notices,
conditions and disclaimer in the accompanying materials. This review did not audit an installer.

## Overhead

The [capture validation](capture-validation.md) reports the desktop pipeline and
its limits. The [desktop SDK trial](capture-validation.md#desktop-sdk-trial) measured
the service and clients and found silent loss on reader overrun. Production remains
blocked and integrated costs are unknown.

Intel reports [less idle polling in 2.6.1](https://github.com/GameTechDev/PresentMon/releases/tag/v2.6.1).
Repeat the same game benchmark with capture off,
the service idle and each interface actively tracking the same PID in separate runs. Compare
independently measured frame times and lows, CPU and resident memory across all participating
processes, and reporting delay. Check [ETW event loss](https://learn.microsoft.com/en-us/windows/win32/etw/about-event-tracing)
separately from dropped game frames. A slow consumer can lose trace events.
The v2.6.1 [CSV writer](https://github.com/GameTechDev/PresentMon/blob/v2.6.1/PresentMon/CsvOutput.cpp#L492-L644)
has multiple header formats. One conditionally includes ETW loss counters, while another omits
them. Verify loss detection with the actual executable and options used in the trial.
