### Fixed

- A profile saved from the GUI now reads like one written by hand. A fan curve's points sit on one
  line, `points = [[33.0, 35.0], [85.0, 100.0]]`, instead of four lines each, and a profile that
  sets no clock offset, or that applies to any card, no longer gets an empty `[clocks]` or
  `[target]` table. The profile still reads back exactly the same. The GUI now writes profiles in
  this new layout, so the first time it saves over a profile saved by an earlier version, it asks
  first, as it does for a file edited by hand (#108)
