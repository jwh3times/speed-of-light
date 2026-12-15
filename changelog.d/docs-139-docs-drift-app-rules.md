### Changed

- `docs/architecture.md` says a redraw that removes or hides the GUI's focused control moves the
  focus to the nearest control still shown (`focusTrail` and `restoreFocus`), and the doc map in
  `docs/agents/docs.md` routes changes to `crates/sol-gui/ui/` to it. `docs/testing.md` tells a
  remote-debugger driver to wait about 3 s for a panel to settle before pressing keys. The App
  rules acceptance run on the wiki gives the real Tab order and where the focus goes after
  *Remove* (#139)
