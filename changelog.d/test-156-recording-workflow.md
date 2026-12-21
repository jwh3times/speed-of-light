### Fixed

- During long captures without a storage budget, `sol record` no longer keeps a size entry for
  every completed segment. It prints the validation command one path at a time. If capture fails,
  the error names the first and last retained files instead of listing every segment.
