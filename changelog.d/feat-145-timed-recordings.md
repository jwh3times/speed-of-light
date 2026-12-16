### Added

- Use `sol record --out readings.json` to track an intermittent GPU problem without changing
  GPU settings or running the service. It records a minute of readings by default. Set
  `--duration` and `--interval-ms` to change the sampling schedule, or try `--simulate 2`
  without hardware. The command never overwrites an existing file. If the recording reaches
  32 MiB, it saves the complete samples that fit and reports an error.
