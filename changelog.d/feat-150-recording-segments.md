### Added

- `sol recording inspect` and `sol recording validate` take several files and check them as one
  recording. They refuse a missing segment, a duplicate, a segment from another recording, or one
  whose link to the segment before it doesn't match. One segment on its own, or a run that misses
  the start or the end, is reported as part of a recording, never as the whole run.
- `sol-core`'s `recording::Sequence` checks a recording's segments together, and
  `Recording::scripts` and `Sequence::scripts` turn a recorded segment, or a run of them, into
  replay scripts for tests. A later segment replays on its own: its copy of discovery and each
  GPU's capabilities answer only as optional context, so code that adopts its GPUs can run on it.

### Changed

- `sol record` no longer stops at 32 MiB. A long recording rotates into numbered segments beside
  the file you named (`capture.json`, `capture.2.json`, ...). Each one is published once it's
  full, and each carries the recording's identifier, its number, the checksum of the segment
  before it and a copy of discovery marked as inherited, so it can be inspected, validated and
  replayed on its own. Every sample is kept across a rotation, and timings run on one clock.
- `sol record` refuses to start when the name the second segment would take already exists, as
  well as the first.
- Recordings made with v0.17 aren't split into segments: `sol recording` refuses them and says to
  record them again.
