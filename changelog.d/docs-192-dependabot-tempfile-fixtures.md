### Changed

- The guide for reviewing dependency updates (`docs/agents/dependabot.md`) now says which updates
  the committed recording fixtures catch: any change to `sha2`'s output, and a change to
  `serde_json`'s for a value they hold. It lists what they miss, and names `sol recording extract`
  and the GUI's `windows.rs` among the code to check (#192)
