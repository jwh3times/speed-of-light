# The GUI is a Tauri app, chosen on what it costs while closed

The GUI (GUI-1 to GUI-5) is a Tauri app. Its window is a web UI in the system webview, and its
Rust side talks to the service through `sol-ipc`. Most of the time it sits in the tray with its
window closed, while the user plays. So we chose the stack on two gates for that state, both set
before anything was measured (#22):

- zero GPU use across every process the GUI owns (GUI-4);
- at most 60 MiB of private bytes, summed over the GUI process and its children (principle 6).

If both stacks passed, keeping one toolchain and reusing `sol-ipc` would decide.

A spike built the same tray client in each stack: a tray icon, plus one window polling `Status`
each second from a `--simulate` service. Each was measured twice with the window closed for 300 s.
The code and raw results are on the unmerged `prototype/22-gui-footprint` branch.

| Window closed, in the tray | Tauri | WinUI 3 (Windows App SDK 2.7.0) |
| --- | --- | --- |
| GPU use | 0 % in every sample | 0 % in every sample |
| Private memory | 6.2 / 6.4 MiB | 150.0 / 151.1 MiB, with a forced GC on close |
| GPU memory held | 0 MiB | 67 MiB |
| With the window open (recorded only) | ~167 MiB across 7 processes | ~148 MiB, 1 process |
| Cold start (recorded only) | 489 / 383 ms | 470 / 497 ms |

Tauri passed and WinUI 3 failed the memory gate. Closing a Tauri window ends every WebView2
process, while WinUI keeps its framework and GPU resources loaded for the life of the process.
Linux became a goal while this was being decided (#60), and Tauri can follow it there; WinUI 3
cannot.

## Considered options

- **WinUI 3, in a single process.** It failed the memory gate. It would also add C# and .NET to CI and
  packaging, and reimplement the protocol. WinUI has no tray icon of its own, so it would need
  Win32 code by hand or a third-party package.
- **WinUI 3 with a tiny separate tray process** that starts the UI process on demand. This would
  probably pass the gates. It costs two processes and a second toolchain, and it brings no
  advantage over Tauri, which passes in a single process.
- **A Rust-native toolkit (egui, Slint, iced).** One toolchain and a small footprint, but a less
  mature drag-and-chart editor and less mature accessibility (GUI-5). Slint's licence also needs
  care. Not measured.

## Consequences

These bind the GUI's spec (#23):

- The GUI reaches the service only through `sol-ipc`'s transport-neutral `Client` and the
  documented protocol: no side channel and no Windows-specific calls of its own. Anything
  unavoidably per-OS, such as an autostart entry, sits behind one small module. A Linux GUI then
  needs only `sol-ipc`'s new transport. ADR 0007 makes one exception: the GUI reads the installed
  startup profile's copy in the service's state folder.
- Closing the window destroys the webview; it doesn't hide it. The 6 MiB result depends on this.
- Every GUI dependency, Rust and web alike, is pinned in a lockfile and license-checked as
  AGPL-compatible. The frontend framework, if any, is #23's choice.
- The GUI ships in the same release as `sol` and `sol-service`, so a client and the service it
  talks to always agree on `PROTOCOL_VERSION`.
- Before the GUI ships on Linux, the same spike and gates must pass on WebKitGTK. A failure there
  blocks shipping the Linux GUI; it does not reopen this decision.
- WebView2 is a runtime dependency on Windows. It is preinstalled on Windows 11 and on most Windows
  10 machines, but the installer must still handle a machine that lacks it.
- The spike's Narrator check (recorded only, not a gate) was not run. GUI-5 is checked in #23's
  work instead.
