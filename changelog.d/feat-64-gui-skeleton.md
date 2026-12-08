### Added

- The GUI, `sol-gui.exe`: a tray client for Windows, read-only for now. Its tray icon's tooltip
  gives each GPU's temperature and fan mode, and its menu has Open and Quit. Its dashboard shows
  each GPU's readings (`n/a` for a sensor the driver doesn't expose, never a zero), what limits
  its clocks, its fan mode, its active profile and the service's notices. It also shows the
  startup profile and what the service did with it, and each backend's state. A tripped crash
  guard is a banner naming the profile, with a Clear button. When the service isn't installed, is
  stopped, isn't answering, or comes from a different release, the dashboard says which and gives
  the command that fixes it. Closing the window leaves the GUI in the tray, and launching it again
  opens the window of the one already running. It needs the WebView2 runtime, which Windows 11
  includes. The release zip ships it beside `sol.exe` and `sol-service.exe` (#64)
