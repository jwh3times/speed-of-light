### Added

- The GUI graphs each GPU's last hour. A new History tab draws temperature, core and memory
  clocks, power draw, utilization and each fan's duty for the GPU you have selected. The GUI
  records the readings once a second from the moment it starts, including while it sits in the
  tray with the window closed, so opening the window shows the hour so far; quitting the GUI
  forgets it. A sensor your driver doesn't report, a failed read and a time the service couldn't
  be reached show as a break in the line, never as zero. Each graph lists its lines in words, with
  the latest value and the hour's range, for screen readers. Lines differ by dash as well as
  colour, and the graphs follow the light, dark and high-contrast themes. With the window closed,
  an hour of history adds about half a MiB, and the GUI still uses no GPU (#68)
- The graphs use uPlot 1.6.32 (MIT), shipped inside the GUI. CI checks every library vendored
  this way against its recorded SHA-256 hash, and its licence against the project's list of
  AGPL-compatible licences (#68)
