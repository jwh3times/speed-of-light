### Added

- The Speed of Light brand kit is in the repository, as delivered at v0.15.0, under
  `assets/brand/kit/`: the identity, Windows and web icons, campaign art and its sources, the fonts
  with their OFL licences, the system tokens and theme, and the brand guide and one-sheet PDFs. It
  is a snapshot that is never edited; `assets/brand/README.md` says how it is used.

### Changed

- The GUI's window, taskbar and tray icon is now the brand's "split S" in place of the tuning
  gauge. At 16 to 24 px it uses the kit's micro tile, whose S has its tips joined so it stays
  legible, and the full tile above that. The `.ico` holds ten frames, from 16 to 256 px.
- `assets/brand/make-icons.mjs` renders the icon from those two masters, `sol-icon-micro.svg` and
  `sol-icon.svg`. Which master draws each size, and how the `.ico` is packed and checked, are now
  in `assets/brand/icons.mjs`, which CI tests.
- The README opens with the kit's masthead.
