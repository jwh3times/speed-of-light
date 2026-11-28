### Fixed

- `sol fan auto` hands the fans back to firmware on any GPU, verified or not, with no
  `--allow-unverified`. The compatibility matrix used to block it on every GPU with no `verified`
  entry, which today is every GPU. That included the case where a rejected service config's notice
  says `sol fan auto` still works. `mode = "auto"` in a profile is never blocked either. Fixed
  duties and fan curves are still gated by the matrix (#51)
