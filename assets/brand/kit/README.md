# Speed of Light • identity kit

Designed for https://github.com/jwh3times/speed-of-light at workspace version 0.15.0. This is an asset package. Nothing has been installed or published.

## Choose an asset

- identity — outlined SVG masters and transparent 4× PNGs. Positive is for light surfaces, reverse for dark. Use symbol-signal on Carbon and symbol-positive on pale backgrounds. The app tile is the avatar.
- windows — copy sol-icon.ico into assets/brand/sol-icon.ico on a working branch. The existing crates/sol-gui/tauri.conf.json references that location and main.rs uses the default window icon for the tray. Rebuild and check both icons at 100%, 125%, 150% and 200% scaling against both taskbar themes. The ICO contains ten PNG frames from 16 to 256 px. The first three omit the terminal cuts. Use sol-1024.png for profile graphics.
- web — serve the files together. Link favicon.ico, favicon.svg, apple-touch-icon.png and site.webmanifest using the appropriate head elements. The manifest supplies icon metadata only.
- campaign — upload github.png as the repository preview, readme.png as a README masthead, social-preview.png for Open Graph, and launch-square.png for a social post. Source SVGs include the generated heatsink illustration. Install the included fonts before editing. The artwork depicts generic hardware.
- fonts — Space Grotesk Bold, DM Mono Regular and Inter Regular/Bold. Retain each OFL.txt when redistributing.
- system — dashboard-concept.png is a proposed layout with illustrative data. The sparklines require frontend work. The CSS changes presentation only.

## Try the theme

Copy system/sol.css into crates/sol-gui/ui and add the following directly after style.css in index.html on your working branch.

    <link rel="stylesheet" href="sol.css">

Use sol-primary on the main confirmation button only. Keep Return to stock separate. Avoid external styles, scripts or fonts in the tray client. The theme uses the existing history.js color properties. Inline the 24-unit SVGs for currentColor, mark decorative icons aria-hidden and keep visible text on actions. Use 20 or 24 px icons.

Test with simulated devices first. Check keyboard focus, zoom, narrow windows, the disabled device picker, offline service, warning banners and confirmation dialogs. Check forced colors on Windows. Add dash patterns and series labels in the canvas renderer where chart colors coincide. Color ratios are calculated from token pairs, not an audit of the running app. Remove the stylesheet link to roll back styling.

## Product references

README.md for claims and compatibility, Cargo.toml for version, crates/sol-gui/src/main.rs and tauri.conf.json for icon wiring, crates/sol-gui/ui/index.html and style.css for the interface. Recheck docs/compat-matrix.md before each release. The GitHub project is pre-alpha. The current release scope excludes AMD, Intel and the planned overlay.
