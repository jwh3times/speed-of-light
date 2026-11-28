### Changed

- The PRD's SAF-1 (every write is range-checked, matrix-gated and read back) now names its one
  exception to the gate: returning to stock. Neither a reset (TUN-3) nor handing the fans back to
  firmware is ever blocked by the compatibility matrix, as v0.3.2 made `sol fan auto` do (#51)
