### Added

- Regression tests replay committed recordings of known failures through the tuner and the
  service: a power limit the driver accepted but didn't keep is reported Not enforced, a fan
  write is Applied once the driver reports its target while the fans still spin up, and a fan
  curve hands the fans back to firmware on the third reading with no temperature. A driver that is
  slow to come up is retried after the service's backoff and its GPU adopted, all in virtual time.
  Each fixture is listed with its source, schema, hardware, synthetic responses and what it
  protects. These fixtures come from simulated GPUs, so they are never compatibility evidence.
- `sol-core`'s `recording::replay::Script::leave_out` drops a device read that the code under test
  never makes, such as the tuning state `sol record` reads each sample, so a test can replay a
  recording through code that reads less. A write or discovery can't be left out.
- `cargo run -p sol-core --example record-fixture` records a regression fixture from a simulated
  GPU while one of its faults plays out, through the same capture `sol record` uses.

### Changed

- `sol-service`'s `backends::Opened::add` is public, so a test's device source reads a backend's
  discovery the way the service does.
