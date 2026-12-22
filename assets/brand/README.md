# Brand assets

## The brand kit

[`kit/`](kit/) is the Speed of Light brand kit as delivered at v0.15.0: the identity, Windows and
web icons, campaign art and its sources, the fonts with their OFL licences, the system tokens and
theme, and the guide and one-sheet PDFs. Its own [README](kit/README.md) says what each part is for.

It is a snapshot and is never edited, down to its line endings (`.gitattributes` marks it `-text`).
Whatever uses a part of it (the app icon and the GUI's theme below, the README's masthead, the
download page in `site/`) takes it from here or keeps its own copy beside the code that uses it. A
new delivery of the kit replaces the folder whole, in its own change.

The fonts (Space Grotesk, Inter and DM Mono) are under the SIL Open Font License 1.1, which is
compatible with this project's AGPL-3.0-only licence. Each keeps its `OFL.txt` beside it, and any
copy made elsewhere keeps it too. No crate uses them; the download page has its own copies
(`site/fonts/`).

## The app icon

The icon is generated from two SVG masters, both taken from the kit:

- `sol-icon-micro.svg`, the micro tile (`kit/web/favicon.svg`), whose S has its tips joined so it
  stays legible at 16, 20 and 24 px.
- `sol-icon.svg`, the full app tile (`kit/identity/app.svg`), for every size above.

Edit only the masters, then regenerate the rest (Windows only, with headless Microsoft Edge):

```bash
node assets/brand/make-icons.mjs
```

It writes `sol-icon-<size>.png` at 16, 20, 24, 32, 40, 48, 64, 96, 128, 180, 192, 256 and 512 px, and
`sol-icon.ico`, which holds the kit's ten frames (16, 20, 24, 32, 40, 48, 64, 96, 128 and 256 px),
then reads the `.ico` back to check it holds those PNGs. Which master renders each size, and the
`.ico`'s packing, reading and checking, are in `icons.mjs`, tested by
`node --test "assets/brand/*.test.mjs"`.

The GUI loads `sol-icon.ico` as its window, taskbar and tray icon (`crates/sol-gui/tauri.conf.json`).

## The GUI's theme

The tray client's stylesheet, `crates/sol-gui/ui/style.css`, holds its own copy of the kit's colour
tokens (`kit/system/tokens.json`, with the orange button's hover and pressed colours from
`kit/system/sol.css`), and `crates/sol-gui/ui/index.html` its own copies of the symbol
(`kit/identity/symbol-positive.svg`) and the icons it uses (`kit/system/icons/`). The GUI keeps
Segoe UI and loads none of the kit's fonts.
