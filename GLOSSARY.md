# Speed of Light

The language of a GPU tuning, fan control and monitoring tool whose promise is that every change
it makes is checked, proven safe for the driver, and fails towards cooling.

## Processes and parts

**Service**:
The one elevated process that owns the GPUs and makes every write. Every client goes through it.
_Avoid_: daemon, server, agent

**Client**:
Any program that talks to the service: the `sol` command, the GUI (`sol-gui`), a script.
_Avoid_: frontend, app

**GUI**:
The optional, unelevated tray client for people who don't use the command line. It is a client
like any other: closing its window changes nothing the service is doing.
_Avoid_: app, frontend, tray app, dashboard (the dashboard is one of its screens)

**Impostor**:
Whatever answers on the **Service**'s pipe when no administrator owns that pipe, so it cannot be
the **Service**. On a console session's pipe, the **Client**'s own account may own it too.
**Clients** refuse an impostor before sending anything.
_Avoid_: fake server, spoofed service, squatter

**Backend**:
The thin translation layer between the service and one vendor's API.
_Avoid_: driver, plugin, provider

## Frame monitoring

**Frame target**:
The one running instance of a game or application whose frames are being measured. Two copies of
the same game are separate targets, even when they share an **App rule**.

**Automatic targeting**:
Following the foreground game as the **Frame target**. Switching to an ordinary window pauses
measurement and keeps the target selected.

**Target lock**:
The user's choice to keep measuring a particular **Frame target** even in the background.
The lock ends when the user releases it or that instance exits.

**Frame capture**:
Live observation of the frames of one **Frame target**. Several **Clients** can share a capture.
_Avoid_: recording, benchmark

**Game session**:
One run of a game, from launch to exit. Pausing measurement leaves the session intact, while
relaunching the same game starts a new session with its own history.
_Avoid_: frame capture, Windows session

**Displayed FPS**:
The rate at which frames from the **Frame target** change on screen. It includes generated
frames that reach the display and excludes frames that never appear.
_Avoid_: refresh rate

**Application FPS**:
The rate at which the **Frame target** renders frames of its own, excluding frames added by
frame generation. It can differ from **Displayed FPS**.
_Avoid_: presented FPS

**Frame time**:
The interval in milliseconds between successive changes on screen from the same **Frame target**.
The live reading is the mean of those intervals over the last second.
_Avoid_: render time, input latency

**1% low**, **0.1% low**:
The rate in FPS for the slowest 1% or 0.1% of displayed frames from one **Frame target**.
It is 1,000 divided by the mean **Frame time** in milliseconds for those frames.
_Avoid_: minimum FPS, percentile cutoff

## Fans

**Firmware control**:
The card's own built-in fan behaviour, with Speed of Light not driving the fans. Profiles and
the command line spell it `auto`; everywhere else it is firmware control.
_Avoid_: auto (in prose), default fans, stock fans

**Startup takeover**:
The service putting every fan under firmware control the moment it starts, before anything
else, in case an earlier instance died while driving them.

## Profiles and safety

The next three terms describe the recovery design in
[ADR 0014](docs/adr/0014-require-explicit-clearance-after-gpu-loss.md).
The **Service** [cannot yet recover a GPU lost while running](docs/safety.md#known-gaps).

**GPU loss**:
An explicit report from the **Backend** that the **Service** has lost access to a GPU it
previously managed. A failed sensor reading alone does not establish GPU loss.

**Recovering GPU**:
A GPU the **Service** is trying to manage again after **GPU loss**. Recovery requires the
same GPU to return, its capabilities to be checked again and **Firmware control** to be
confirmed for every fan it has.

**Recovery hold**:
A block on manual and automatic tuning for one GPU after **GPU loss** or when the
**Service** cannot rule out a loss. It survives restarts until the user clears it for
that GPU, independently of the **Crash guard**.

**Profile**:
A named set of power, clock and fan settings to apply to a GPU.
_Avoid_: preset, config

**Startup profile**:
The one profile the service applies when it starts. For the installed service it is an
administrator-owned copy, taken when the service is installed or when an administrator sets it,
never the user's own file; a console session reads the file it was given.
_Avoid_: boot profile, default profile

**App rule**:
An application, identified by its executable's file name, paired with the **Profile** to apply
while it runs. The **GUI** normally restores the previous settings when the application exits
or the **GUI** quits, subject to the **Effective write policy**.
_Avoid_: per-game profile, trigger

**Service config**:
The administrator-owned settings the installed service runs with: its policy caps, whether it
allows unverified writes, how often it ticks, its stability window and how much it logs. It is a
copy taken at install time (the startup profile can also be set later), never the user's own
file; a console session reads the file it was given.
_Avoid_: settings file, config (on its own)

**Service config origin**:
How the **Service** obtained its settings at startup: defaults when no file was supplied,
an installed copy, a console-supplied file, or a rejected file. An explicit file with
default values retains its origin, even when a console option overrides a setting.
_Avoid_: config path, policy source

**Effective write policy**:
The rules the running **Service** established at startup, including the **Policy caps**,
any console overrides and whether **Unverified** writes require a **Per-request opt-in**.
If the **Service config** was rejected, the caps are unavailable and the only GPU changes
permitted are a full return to **Stock** or returning just the fans to **Firmware control**.
_Avoid_: write permissions, active settings

**Per-request opt-in**:
Explicit consent to **Unverified** writes for a single request from a **Client**. It leaves
the **Effective write policy** unchanged and never permits **Broken** entries.
_Avoid_: global override, permanent consent

**Unknown write outcome**:
A write for which the **Client** received no conclusive result. The **Service** may have
applied some or all of the requested changes before the connection was lost.
_Avoid_: failed write, pending write

**Policy caps**:
The user's own limits on power and clock offsets, set inside the range the driver allows. They
bind every write, whichever client asks, and no request can loosen them.
_Avoid_: user limits, max settings

**Stock**:
The card's default power limit, zero clock offsets and firmware control.
_Avoid_: default, factory settings

**Crash guard**:
The shared safeguard that prevents a **Profile** changing power or clocks from being applied
at startup after an interrupted trial.
_Avoid_: sentinel, safe mode

**Stability window**:
How long a profile must run before the crash guard counts it as having survived.

**Graceful stop**:
The **Service** ending on request and attempting to return reachable fans to **Firmware control**
while leaving power and clock settings applied. A graceful stop normally clears the **Crash guard**.
_Avoid_: shutdown (on its own), exit

**Killed**:
The service ending without a graceful stop (a crash, Task Manager). Nothing is handed back until
the service restarts and its startup takeover runs.
_Avoid_: crash (for the service; a crash is the PC's)

**Uninstall**:
Removing the service and returning every GPU to stock.

## Compatibility

**Compatibility matrix**:
The evidence-backed record of which vendor, feature, driver and architecture combinations are
verified or broken.
_Avoid_: support list, whitelist

**Verified**, **Unverified**, **Broken**:
A combination with evidence that writes work; one with no evidence either way (blocked unless
the user opts in); one with evidence that writes fail (always blocked).

**Not enforced**:
A write the driver accepted but that did not take effect when read back.
_Avoid_: silently ignored, applied (for such a write)

## Hardware diagnostics

**Hardware report**:
A redacted snapshot of the GPUs in a machine, their capabilities, readings and current settings.
_Avoid_: recording

**Recording**:
A redacted account of GPU discovery and the sequence of operations and results observed on one
or more GPUs. It includes any errors and the outcomes of any writes the user authorised.
_Avoid_: hardware report

**Recording segment**:
A consecutive part of a **Recording** that shares its timeline and GPU identities.

**Replay**:
Reproduction of the observations in a **Recording** without accessing real hardware.

**Synthetic response**:
A result a test supplies during a **Replay** for a call the **Recording** never observed. It is
kept apart from the recording's observations and is never evidence for the **Compatibility
matrix**.
_Avoid_: invented result, fake response, stub
