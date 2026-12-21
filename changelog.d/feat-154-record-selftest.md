### Added

- `sol selftest --write --record <file>` saves every call the selftest makes to the GPU: each
  change and its exact value, each read-back, what the driver returned and how long each call
  took. It shows whether the driver refused a change or accepted one it didn't apply. The file is
  redacted like `sol record`'s: the GPU gets a pseudonym and driver messages are dropped.
  - Recording needs `--write` and changes nothing itself: the selftest makes the same calls, and
    prints the same report, with or without it. What became of the recording goes to stderr.
  - The file must be new. The selftest checks it before its first change and stops there if it
    exists, and never replaces a file. If the name is taken while the selftest runs, the recording
    is kept under the temporary name stderr gives.
  - The recording is saved however the selftest ends: finished, cancelled, or stopped at once
    because the driver refused to be read, with that refused read in it.
  - If the recording can't be saved, every setting is still put back and the reason goes to
    stderr. The selftest exits with code 3 when no test or restore failed, and 2 when one did.
- `sol recording validate` and `sol recording inspect` read a selftest recording: its GPU, every
  change and what the driver said to it, failed reads, and how the selftest ended.
