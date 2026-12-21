### Added

- `sol recording extract readings.json --from 10 --to 15 --out clip.json` saves just the
  polls that started from 10 seconds up to, but excluding, 15 seconds. Give one timed segment
  or several consecutive segments in any order. The clip keeps the original timing, GPU
  pseudonyms and discovery details so you can replay it without the rest of the recording.
  - `inspect` and `validate` identify the selection. A clip from a recovered segment still
    says it was recovered.
  - The clip must contain at least one poll and fit in 32 MiB. Existing files are never replaced.

### Fixed

- Replaying a later segment no longer requires a fresh capabilities read when inherited
  discovery and the first poll share a timestamp.
