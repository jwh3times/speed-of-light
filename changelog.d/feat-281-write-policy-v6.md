### Added

- `sol status` shows where the service got its write policy, which console overrides
  apply, whether unverified writes need consent and which limits are in force, even
  with no GPUs. If the service rejected its config, status still succeeds and explains
  how to recover and repair it.

### Changed

- Upgrade the service and clients together for protocol v6. Status JSON now requires
  `write_policy` alongside `policy_caps`. A rejected config makes the whole caps object
  `null`. Inside the object, `null` means uncapped and a zero offset cap allows no offset.
- If the policy is missing or inconsistent, the CLI and GUI block tuning while keeping
  usable readings available. `sol watch --json` emits only telemetry samples.
