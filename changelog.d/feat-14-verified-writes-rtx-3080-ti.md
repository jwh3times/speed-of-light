### Changed

- Power limit and clock offset writes are verified on Ampere cards with NVIDIA driver 621.47,
  from the maintainer's `sol selftest --write` on an RTX 3080 Ti (#96). On that driver they no
  longer need `--allow-unverified`. Fan control stays unverified: the self-test read the fans
  while they were still spinning up (#95)
