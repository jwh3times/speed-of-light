### Added

- `sol record --continuous` records until you stop it, for a problem that turns up overnight. It
  can't be given with `--duration`.
- Ctrl+C or Ctrl+Break stops `sol record` early, in either mode: the segment being written is
  saved and marked `interrupted`, `sol record` prints what it saved, and it exits normally. A
  second Ctrl+C stops it at once, for a capture stuck waiting on the driver, and loses the segment
  being written.
- `sol record --max-storage-mib` keeps a recording within a storage budget. Before each segment it
  deletes the recording's own oldest segments, never any other file, until what's left and one
  full segment fit. The budget must hold two full segments (64 MiB), and a smaller one is refused
  before anything is recorded. Without it, every segment is kept.
- Each segment of a recording kept to a budget notes the budget and how many segments had been
  deleted when it began. `sol recording validate` and `inspect` then report a missing start as
  discarded by rolling retention, rather than as segments that aren't here, and still refuse a
  gap in the middle. `inspect` shows the budget and how many segments it discarded.

### Changed

- `sol recording validate` and `inspect` read a run of segments one segment at a time, so checking
  a night's recording needs no more memory than checking one segment.
- `sol record` refuses to start if any file is already named as one of the recording's segments,
  such as one left from an earlier run, not only the first two.
- When `sol record` has to stop, its message says whether storage failed (writing a named
  segment, or deleting one to stay within the budget) or capture itself did, and names the
  completed segments it kept.
- `sol-core`'s capture schedule answers `Due::Sample`, `Due::Complete` or `Due::Interrupted`
  instead of a `bool`.
