### Added

- When `sol record` finds a GPU lost, it keeps reading every GPU at every poll and runs discovery
  again on that GPU's backend, 2, 4, 8 and 16 seconds and then every 30 seconds after each try,
  until none of the backend's GPUs is lost. Each new loss starts again from 2 seconds. A GPU that
  comes back keeps its pseudonym and is read through its new handle, with its details and
  capabilities read again. Healthy GPUs are never taken twice. A GPU discovery lists that wasn't
  there when capture began is recorded but not sampled. The driver's own identifiers stay in
  memory and never reach the file.
- `sol recording inspect` says, for each backend, how many times discovery ran again after a GPU
  was lost and how many of those runs failed.
- `sol recording validate` checks each run of discovery: that its backend discovered, that it
  lists each GPU once and only its own, that it reads again only what it lists, and that what it
  reads again passes the same privacy and timing checks as the first discovery. Replay scripts
  answer each run, so a test can replay a GPU being lost and coming back, in another order across
  backends or from a later segment on its own.
- `sol-core`'s `TimedCapture::with_clock` captures on the caller's clock, so tests can capture in
  virtual time.

### Changed

- Each sample in a recording now holds its readings and any discovery run again at that poll.
  Recordings made with v0.18 hold bare lists of readings: `sol recording` refuses them and says to
  record them again.
