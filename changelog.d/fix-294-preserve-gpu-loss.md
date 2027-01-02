### Fixed

- If the driver loses a GPU during tuning or reset, the current plan stops for that
  card. Confirmed results stand. A write interrupted during verification is reported
  as uncertain and is never repeated to check its effect.
- After GPU loss interrupts fan control, the service stops running the old curve and
  attempts to return the fans to firmware on the next successful reading or at shutdown.
