### Fixed

- A fixed fan duty is now verified against the speed the driver is driving the fans towards
  (NVML's target fan speed), not the fans' current speed. The fans take seconds to spin up, so a
  working fan write was reported `NOT ENFORCED` when read straight away, by `sol selftest` and by
  `sol apply`. A driver that ignores the write is still caught. Where the driver reports no
  target, the current speed is still what's checked (#95)

### Changed

- `sol selftest` shows each fan test's targets and the fans' current speeds once the test has
  settled, so a report can tell fans still spinning up from fans that never moved
