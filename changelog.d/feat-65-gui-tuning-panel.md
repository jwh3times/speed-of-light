### Added

- The GUI tunes. Its new Tuning screen edits a named profile, one of yours or a new one aimed at
  the GPU picked at the top of the window, with sliders for the power limit (as a percentage of
  stock or in watts) and the core and memory clock offsets. The sliders stop at the driver's range
  and your service config's policy caps, and say which one stops them. Save writes the profile to
  `%APPDATA%\SpeedOfLight\profiles\` as the same TOML `sol apply` reads, and asks before it first
  overwrites a file you edited by hand, offering Save as copy. Edits you haven't saved stay when
  you close the window or the service goes away, and closing a profile or quitting asks before
  discarding them (#65)
- After an apply, each item says in plain words whether it took effect: Applied, Not enforced
  (with the value set and the one the driver reads back), Rejected, Blocked or Failed. An item
  blocked because nobody has verified it on your driver offers Apply anyway, for that one apply to
  that one GPU, after a warning that names the risk; it is never remembered, and an item known to
  be broken never offers it. A Blocked item links to the hardware-report guide. A profile that
  applies to more than one GPU asks before it applies (#65)
- Return to stock, one click from both of the GUI's screens for the picked GPU, and in the tray
  menu for every GPU. It never asks first, and the compatibility matrix never blocks it (#65)
- `sol-service run --simulate N --sim-ignore-writes`: simulated GPUs that keep their power limit
  and clock offsets whatever is written, so a test run can see Not enforced (#65)

### Changed

- Protocol version 4: an item an apply blocked carries a `cause`, `unverified` (a request that
  allows unverified writes goes through) or `broken` (always refused), so a client can tell them
  apart without reading the reason. Clients built for protocol 3 get only the version mismatch
  from this service, and need updating with it (#65)
