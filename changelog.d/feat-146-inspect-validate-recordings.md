### Added

- `sol recording inspect <file>` summarises a recording before it is shared:
  - the hardware each backend found, and whether the GPUs were simulated
  - how long it ran and how often it polled, and its slowest call
  - why it stopped, and how many of each GPU's reads failed, by reason
- `sol recording validate <file>` checks a recording as a maintainer would, and lists each problem
  on its own line. It checks:
  - the 32 MiB limit, before parsing
  - the schema
  - unknown fields
  - samples that miss, repeat or invent a GPU
  - calls out of order, or timed against an absolute clock
  - identifying text redaction wouldn't have written
  - simulated GPUs mixed with hardware

  Both commands refuse a file that fails, and no message repeats the file's text: each gives a
  line and column, a sample or a GPU instead. Unusual readings, such as -40 °C, are kept.
- `sol-core`'s `recording::Recording` reads a timed recording as untrusted input and checks it
  before anything uses it, for tests and other tools as well as the CLI.

### Changed

- `sol record` ends each recording with a SHA-256 checksum of its content. Re-indenting the file
  or changing its line endings keeps it valid, but changing any value doesn't. Anyone can
  recompute a checksum, so a match shows the file is intact, not who made it. Recordings made
  with v0.15 or v0.16 have no checksum: `sol recording` refuses them and says to record them
  again.
