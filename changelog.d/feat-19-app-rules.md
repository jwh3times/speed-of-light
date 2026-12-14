### Added

- App rules in the GUI: pair an application with a profile, and while the tray GUI runs, the
  profile is applied when the application starts and the GPUs return to what they had when it
  exits. Rules match the executable's file name in any folder or case. You add them in a new *App
  rules* section on the Profiles tab, by picking from the applications running now, typing a name
  or browsing for the `.exe`. They are kept in `%APPDATA%\SpeedOfLight\app-rules.toml` (ADR 0007,
  `docs/adr/0007-the-gui-switches-profiles-for-applications.md`) (#19)
- Each switch is the same apply a click sends, so the service's policy caps, compatibility matrix
  and crash guard check it as usual. A switch never allows an unverified write. When several
  matched applications run, the most recent launch wins, and an exit falls back to the one still
  running. When the earlier profile can't be found, or the GPUs had different profiles, they
  return to stock and the GUI says why.
- Applying a profile or returning to stock by hand, from the GUI, the tray or `sol`, ends a
  switch, and the application's exit then changes nothing. Switching pauses while the crash guard
  is tripped. A rules file that doesn't read turns switching off and is never saved over.
- The tray tooltip and the status line show what has switched, and an *Automatic switching*
  toggle in the tray menu and on the Profiles tab turns it off and on, remembered between runs.
  Quitting the tray switches back first; a GUI that is killed leaves the application's profile
  applied.

### Changed

- Renaming a profile carries its app rules along, and deleting one names the rules that apply it
  and removes them with it.
