### Added

- `sol recording recover <partial> --out <new file>` recovers what a capture wrote before it
  stopped unexpectedly. It copies the complete samples that pass every check into a new segment,
  marked `recovered`, with the same recording and segment number, so it checks and replays with
  the segments finished before it. It stops at the first sample that was cut short, damaged or
  fails the checks, and says what it left out. It never replaces a file and leaves the partial
  file as it was.
- A recovered segment is marked as such: `sol recording validate` and `inspect` say the
  recording's end was lost, and nothing may follow it in a set of segments. Recordings from
  earlier versions still validate.

### Changed

- `sol record` writes the segment in progress as `<its name>.partial`, renamed once it's finished,
  and syncs it to disk after every sample, before reading the next. If `sol` is killed, the system
  crashes, storage fails or a second Ctrl+C stops it at once, the samples written so far are kept
  in that file, and `sol record` names the command that recovers them. Before, they were lost.
- `sol record` refuses to start while a `.partial` file of the recording is left from an earlier
  capture, and says how to recover it.
- A finished segment that can't be published, because its name was taken during the capture, is
  kept whole as its `.partial` file rather than deleted, and the error says so.
