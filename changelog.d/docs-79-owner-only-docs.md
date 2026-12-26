### Changed

- `SECURITY.md` describes the server identity check that `sol` and the GUI have made since 0.12.0,
  which it still listed as a known gap, and says that `sol-service set-startup-profile` locks down
  the service's state folder as `install` does.
- The PRD's statuses match what has shipped: the power limit and clock offsets (verified on Ampere),
  the startup profile, app rules, the GUI's accessibility and the server identity check are done.
  Hotkeys are now a requirement of their own, PRO-6.
- The PRD and the README say what logging exists: `sol record` writes JSON at a set interval. CSV,
  and logging from the service or the GUI, are still planned.
