### Changed

- The testing guide gives the rule for changing the recording format now that the record/replay
  work is complete: a change that breaks an existing recording gets a new schema version and a
  migration tool. Until now, schema 1 could change without one (#203)
- The safety guide's known gaps no longer claim that every gap is tracked. A gap with work planned
  names its issue or says it's on the roadmap, and the rest are accepted limits (#203)
