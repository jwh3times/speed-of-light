# The service captures displayed frames independently of GPU control

For [#24](https://github.com/jwh3times/speed-of-light/issues/24), the service will own
PresentMon capture and calculate live frame metrics. This keeps the GUI and CLI unelevated,
gives both clients the same measurements and avoids asking users to change Windows group
membership. The [PresentMon research](../research/presentmon.md) covers ETW permissions,
the available interfaces and the limits of their measurements.

Frame monitoring measures an application's output independently of GPU tuning support.
It should work even when no tuning backend recognises the GPU. The
[compatibility matrix](../compat-matrix.md) continues to govern hardware writes.

## Who selects and who measures

The client knows which window has focus in the user's Windows session. It selects a
[frame target](../../GLOSSARY.md#frame-monitoring) independently of app rules and GPU selection.
The service must verify that the caller and the target belong to the same user and Windows
session before allowing capture or access to its results. Ordinary GPU status, hardware reports
and diagnostic recordings carry no process names or frame data.

Monitoring is off by default. A remembered preference lets a client request capture again.
Capture lasts only while a client wants it, including a GUI running in the tray. Clients in
the same user session can share capture of the same running process. Each keeps its own
selection and pause state. A target lock can keep measuring while another client's automatic
selection is paused. Limit the machine to four simultaneous captures and refuse excess requests
without displacing an existing capture.

## Isolate the fan loop

The service currently handles GPU requests and ticks the control loop under the same lock.
Waiting for a frame, parsing a burst of events or serving a slow reader under that lock could
delay cooling. Keep capture, aggregation and delivery independent of that lock. A stalled or
failed capture must leave fan control, tuning and ordinary telemetry running. Use the versioned
client protocol for frame requests and results, preserving the boundary in
[ADR 0004](0004-the-gui-is-tauri.md).

Each reader can request calculated metrics or bounded batches of individual intervals.
Independent positions in the stream let one reader fall behind without holding up others.
Report missing intervals to that reader explicitly. Keep each message within the existing
1 MiB limit.

The GUI keeps history in memory by game session, independently of the GPU picker. It keeps
individual intervals for the most recent minute and the mean and worst frame time per second
for the most recent hour. A restart of the same game starts a separate history. Quitting the
GUI or switching off monitoring clears its histories.

## What the numbers mean

A game can submit a frame that never appears, and frame generation can add frames the game
didn't render. Use intervals between displayed changes on one dominant swap chain for FPS,
frame time and both lows. Report application FPS separately only when the source can identify
it reliably. Combining swap chains can count a second window as extra game frames.

Compute live FPS and mean frame time over one second from complete intervals. The sole
exception is a full second with evidence that capture is healthy and active and the display
didn't change. Report 0 FPS then. Silence from the collector alone is insufficient evidence.
Frame time stays unavailable until the next display change completes the interval.

For each low, take the slowest 1% or 0.1% of intervals over the last 60 seconds, rounding the
count up and taking exactly that many even at a tie. Divide 1,000 by their mean duration in
milliseconds. Require 100 intervals for the 1% low and 1,000 for the 0.1% low. Leave a low
unavailable if there are too few intervals, even after a full minute.
Keep genuine stalls, including loading screens. A pause, change of target or primary swap
chain, or loss of evidence breaks continuity. Leave a gap and start fresh.

## What the prototype must establish

Production implementation depends on a separate prototype. Try the pinned console executable
first to avoid a second installed service. Record reproducible results, including failed trials.
If the console misses the requirements, evaluate the SDK before committing to an interface.

A console process launched normally by the installed service would inherit LocalSystem rights.
Demonstrate capture with the minimum privileges needed for ETW, without changing users' group
memberships or taking over another tool's trace. If that proves impractical, bring the privilege
decision back to the maintainer. A verified executable can still have excessive privileges.

If the console passes, ship the pinned executable and its licence notices in the release ZIP.
Verify its checksum during packaging and installation. Run only the administrator-controlled
installed copy, following [ADR 0002](0002-service-trusts-only-admin-owned-state.md). A normal
service reinstall can clear saved settings. Repairing capture therefore needs a separate
administrator-approved operation that preserves the service config, startup profile and GPU
settings.

### Acceptance targets

The [Windows trial](../research/presentmon.md#windows-trial) demonstrated delivery for one
game. The following targets govern acceptance across workloads.

- With a controlled clock and synthetic events, reproduce every interval to timestamp
  precision and every rate to rounding precision. Calculate from all intervals through at
  least 1,000 FPS per target. Bound memory use and report loss rather than sampling silently.
- Compare matching live intervals with an independent calculation or reference using the same
  definitions. Allow at most 1% relative error in average FPS and 2% in each low. Detect and
  report event loss. Never mix targets or expose another user's observations.
- Cover CPU-bound and GPU-bound games, frame generation, loading stalls, focus changes,
  display mode changes, restarts, simultaneous targets, other capture tools and slow readers.
  Exercise collector failure and service restart with simulated GPUs. Live frame observations
  are read-only.
- Target Windows 10 22H2 and Windows 11 x64, DirectX 9 through 12, Vulkan and OpenGL. Record
  the hardware, drivers, APIs and window modes actually tested and any limitations.

Measure the whole pipeline across repeated runs. Disabled monitoring should leave no capture
process or trace. With capture active, target at most 2% of total system CPU overhead, 50 MiB
of additional memory per active target, a 1% regression in average game FPS and a 2% regression
in the 1% low. Aim for updates every 250 ms and at most 500 ms from measurement to display.
Capture must cause no missed fan-control deadlines.
