### Added

- The Dashboard shows the running service’s write policy, even without a GPU.
  You can see where the settings came from, which console overrides apply,
  whether unverified writes need consent and what limits apply to power and
  clock offsets.
- If the service rejects its configuration, every tab and the tray show a
  warning. The GUI explains how to recover and keeps the warning visible
  until the service reports a healthy policy. Clearing the crash guard
  alone leaves the warning in place.
