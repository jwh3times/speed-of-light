### Changed

- Ctrl+C or Ctrl+Break no longer ends `sol selftest --write` partway through a step, which could
  leave a test setting applied. The step under way finishes and puts its setting back, then the
  selftest stops without starting another change. Pressing again only warns that closing the
  window or ending `sol` now could leave a test setting applied.
- A cancelled selftest reports the steps that ran and how many didn't, prints no compatibility
  matrix entries (its evidence is incomplete), and exits with code 130, or 2 if anything failed or
  the settings aren't known to be back. `--json` adds `cancelled` and `not_run`.
- When the settings can't be read after the selftest, it still prints its results, says the
  settings are unknown and to check with `sol probe`, and exits with code 2. Before, it stopped
  with an error and no results. In `--json`, `restored_to_original` is then `null`.
