# Keep the name Speed of Light

The project keeps the name "Speed of Light" and the `sol` prefix of its crates and commands. The
owner decided this on 2026-12-18 (#21), when a visual identity built around the name was ready
to go into the repository, the GUI and a download site.

By then the name was already in every released install: the `SpeedOfLight` Windows service,
`%ProgramFiles%\SpeedOfLight`, `%ProgramData%\SpeedOfLight` and the `\\.\pipe\speed-of-light`
pipe. Renaming would have meant migrating each install (uninstalling the old service, moving the
state folder and keeping its crash guard), and that cost grows with every release. The brand kit
and the site add to it, so the decision was taken before they landed rather than after.

## Considered options

- **Rename before the identity lands.** This is the cheapest point left for a rename, but it
  still means a sweep over the crates, the binaries, the docs, the repository and the releases,
  plus a migration for existing installs, and a new identity. The owner judged that cost not worth
  paying.

## Consequences

- "SoL" / "S.O.L." is English slang for "out of luck", which was raised in #16 as an awkward fit
  for a tool that protects against bad overclocks. It was accepted. Prose and the identity use
  the full name, "Speed of Light", in title case. `sol` stays as the command and crate prefix.
- A later trademark conflict would now land on a project with more installs to migrate. The
  install-migration work described above is what a rename would cost at that point.
