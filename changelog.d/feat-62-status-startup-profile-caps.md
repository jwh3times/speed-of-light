### Added

- `sol status` says what the service did with its startup profile at this start: applied (or
  applied in part, when a policy cap or the compatibility matrix refused an item), waiting for a
  GPU, skipped because the crash guard tripped, writes are blocked or no GPU was found, or
  rejected because a non-administrator could change it, it couldn't be read or it isn't valid. It
  also shows the policy caps in force. `sol --json status` carries both as `startup_profile` and
  `policy_caps`, so clients learn them from the service instead of reading its files (#62)

### Changed

- The IPC protocol is now version 3: `status` carries the startup profile and the policy caps.
  Clients that speak version 2 are refused at the handshake (#62)
- `sol status` no longer says the startup profile was skipped whenever the crash guard has
  tripped; its startup-profile line says what really happened (#62)
