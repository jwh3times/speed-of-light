### Fixed

- If the installed service cannot determine whether its config exists, it now
  blocks tuning. You can still monitor GPUs, reset them or return fans to firmware.
- When the service rejects its config, device notices, skipped startup messages
  and refused writes now explain whether the file was untrusted, unreadable or
  invalid. File paths, contents and detailed errors stay in the service log.
