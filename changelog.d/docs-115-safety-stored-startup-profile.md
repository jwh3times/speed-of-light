### Changed

- `docs/safety.md`'s row for "the installed service applies no startup profile a non-administrator
  could have changed" now names `host::stored_startup_profile`, the one loader that requires an
  administrator-owned file, which the installed service's start and each `status` read of its next
  start go through, and its guard,
  `service::the_installed_service_reads_its_stored_startup_profile_only_when_administrators_own_it`.
  It also says that test covers the loader, not the places that call it (#115)
