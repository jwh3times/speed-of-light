### Changed

- Fan control is verified on Ampere cards with NVIDIA driver 621.47, from the maintainer's
  `sol selftest --write` on an RTX 3080 Ti with the fixed fan read-back (#96). On that driver fan
  writes no longer need `--allow-unverified`, so every NVIDIA write is now
  verified there
