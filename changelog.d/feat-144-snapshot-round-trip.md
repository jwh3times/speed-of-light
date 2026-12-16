### Added

- Tests can now save a redacted snapshot of one GPU in JSON and replay its capabilities
  and telemetry through `sol-core` without a vendor driver. Missing readings stay missing,
  and driver errors keep their category without the original message.
