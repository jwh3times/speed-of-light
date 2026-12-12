### Added

- `sol status` says what the installed service will apply at its next start once its startup
  profile was set or cleared since this start: `at the next start: <name> (set since this start)`,
  `at the next start: none (cleared since this start)`, or why the stored copy won't be used.
  `sol --json status` always carries it as `next_startup_profile`, `null` in a console session
  (#106)

### Changed

- Protocol version 5: `status` carries `next_startup_profile`, what the installed service applies
  at its next start, read from its stored copy for each `status`. Clients built for protocol 4 get
  only the version mismatch from this service, and need updating with it (#106)

### Fixed

- After **Use at startup** or **Clear startup profile**, the GUI shows the change at once instead
  of after the next service restart: the **Startup profile** badge moves to the new profile (or
  goes), **Clear startup profile** is offered only while one is stored, and the dashboard adds an
  **At the next start** row saying what the service applies when it next starts (#106)
