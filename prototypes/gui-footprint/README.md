# PROTOTYPE: GUI stack footprint spike (#22)

Throwaway code that answers one question for issue #22: **with its window closed and only the tray
icon left, does a Tauri or a WinUI 3 GUI stay quiet?** It lives on the `prototype/22-gui-footprint`
branch and is never merged. Only the numbers and the verdict go into the ADR.

The gates were fixed before anything was measured (see #22):

1. **Zero GPU use** across every process the GUI owns (GUI-4), every sample.
2. **At most 60 MiB of private bytes**, summed over the GUI process and its children.

These were recorded but don't decide anything: cold start to first paint, memory and GPU use with the
window open, and a Narrator check.

Each spike is the same small client: a tray icon with *Open* and *Quit*, plus one window that shows the
service's `Status` and refreshes it every second. Polling continues while the window is closed, and the
tray tooltip shows the latest result. Closing the window destroys the UI; it doesn't hide it.

## Run it

You need Rust (the repository's toolchain), the .NET 10 SDK and the WebView2 runtime. No GPU is
touched: the service runs `--simulate`.

```powershell
cargo build --release -p sol-service
.\target\release\sol-service.exe run --simulate 1 --pipe \\.\pipe\sol-gui-spike --state-dir $env:TEMP\sol-spike-state

# In another console:
cd prototypes\gui-footprint
cargo build --release --manifest-path tauri\Cargo.toml
dotnet build -c Release -p:Platform=x64 winui
.\measure.ps1 -Name tauri -Exe (Resolve-Path tauri\target\release\sol-gui-spike-tauri.exe)
.\measure.ps1 -Name winui -Exe (Resolve-Path winui\bin\x64\Release\net10.0-windows10.0.19041.0\win-x64\SolSpikeWinUI.exe)
```

`measure.ps1` starts the spike and samples the open window until the spike closes itself at 20 s. It
then waits 300 s, samples the closed state for 60 s, stops the spike and writes `results\<name>-<time>.json`.

## Narrator check (manual, recorded only)

For each spike, start Narrator (Ctrl+Win+Enter) and do the following:

1. Start the exe with no `--close-after`.
2. Tab to the button. Narrator should say "Refresh status now, button".
3. Close the window, open the overflow area of the system tray and right-click the icon. Narrator should
   read the menu items "Open Speed of Light" and "Quit".
