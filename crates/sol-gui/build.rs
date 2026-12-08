fn main() {
    // Tauri embeds the frontend (`ui/`) and the icon at compile time, so the build needs only
    // Rust (ADR 0005). The window is Windows-only for now (#60).
    #[cfg(windows)]
    tauri_build::build();
}
