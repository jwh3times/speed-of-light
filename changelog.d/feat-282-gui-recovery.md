### Added

- **Return fans to firmware** restores automatic fan control on the selected GPU
  without changing power or clocks. **Return to stock** still resets all three.
  Both actions remain available when the service rejects its configuration.

### Changed

- When tuning is blocked, you can still edit and save profiles. Sliders show
  driver limits when policy limits are unavailable. The window and tray disable
  profile application.

### Fixed

- If a manual write loses its reply, the GUI reports **Write outcome unknown**
  and refreshes status. Check the settings before trying again. Reconnecting
  no longer repeats the request.
- Pending write confirmations expire on disconnect, restart or policy change.
  An old click cannot approve a replacement question or reset a different GPU.
