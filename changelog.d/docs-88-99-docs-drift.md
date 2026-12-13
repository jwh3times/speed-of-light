### Changed

- `README.md`'s "Help verify your GPU" and `docs/testing.md` now say `sol selftest --write` sets the
  fans to 60 %, or to 75 % when they already run near 60 %, as the self-test does. Both said 60 %.
- The agents' doc map in `docs/agents/docs.md` now routes GUI screen and feature changes to the
  README, and changes to the GUI's vendored libraries to `docs/agents/dependabot.md`, which now says
  those libraries are outside Dependabot and are re-vendored by hand.
