### Changed

- The GUI accessibility pass in `docs/testing.md` now checks the tray menu's *Automatic switching*
  and the Profiles screen's App rules controls from the keyboard: their Tab order, Enter in the
  Application box, and the focus after a rule's profile changes.
- The glossary's *GUI* entry says closing its window changes nothing the service is doing, and its
  *App rule* entry says quitting the GUI puts back what a rule replaced, as the application's exit
  would. It said closing the GUI changes nothing.
- ADR 0004 points to ADR 0007's one exception to "only through the documented protocol": the GUI
  reads the installed startup profile's copy. `docs/agents/dependabot.md` lists every `windows-sys`
  use in `sol-gui`, `AGENTS.md`'s layout names where the GUI finds the installed and bundled
  service, and the agents' doc map in `docs/agents/docs.md` routes the GUI's `core.rs` and
  `apps.rs`, the app-rules tests, new modules and test files, and new dependency features to the
  docs they affect (#131)
