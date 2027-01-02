### Fixed

- Automatic profile switching pauses when the service rejects its configuration,
  the write policy is invalid or the crash guard trips. The GUI keeps your rules
  and skips automatic resets and restorations, even when you quit.
- After a disconnect or policy change, the GUI checks which applications are
  still running and discards stale restorations. If a write loses its reply,
  switching waits for the matched applications to close before trying again.
