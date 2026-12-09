### Added

- `sol-service set-startup-profile <file>` changes the installed service's startup profile
  without reinstalling, and `sol-service set-startup-profile --clear` removes it. Both need an
  elevated terminal and an installed service. The file gets the same checks `install` gives it: one
  that is missing, can't be read or isn't a valid profile leaves the current startup profile as it
  is and says why. A good one is copied into the administrator-only `%ProgramData%\SpeedOfLight`
  folder, so editing your file later changes nothing. Nothing is applied now: the service applies
  the new profile, or none, when it next starts (#63)

### Changed

- `sol-service install`'s summary names `set-startup-profile` as the way to change or set the
  startup profile, instead of running `install` again (#63)
