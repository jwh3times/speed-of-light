# The GUI's frontend has no build step

The GUI's webview frontend (ADR 0004) is plain HTML, CSS and JavaScript ES modules, structured
with web components. There is no bundler, no transpiler and no npm dependency. The few libraries
it needs, such as uPlot for time-series charts, are vendored as single files under
`crates/sol-gui/ui/vendor/`. A manifest there records each one's version, licence, source and
SHA-256, and CI checks the hashes and the licences (#23). Tauri embeds the frontend at compile
time, so `cargo build --workspace` still needs only Rust: contributors and CI install nothing new,
and the dependency rule of ADR 0004 (pinned and licence-checked) holds with no lockfile to audit.

## Considered options

- **Svelte or TypeScript with Vite.** Nicer to write and type-checked, but every workspace build
  would first need `npm install && npm run build` (or the GUI would have to leave the default
  workspace), and every transitive npm package would need auditing.
- **Rust compiled to WASM (Leptos, Yew).** One language, but a `trunk` toolchain, slower builds
  and fewer chart and drag-editor libraries.

## Consequences

- The frontend stays thin: every rule (profile validation, curve checks) lives in `sol-core`,
  which the frontend reaches through the GUI's Rust side. The JavaScript only presents.
- There is no type checker. Adding one later (JSDoc checked by `tsc --noEmit`) would bring an npm
  dependency into CI only, never into the build.
