fn main() {
    // Tauri embeds the frontend (`ui/`) and the icon at compile time, so the build needs only
    // Rust (ADR 0005). The window is Windows-only for now (#60).
    #[cfg(windows)]
    {
        tauri_build::build();
        // Tauri links the common-controls v6 manifest only into binary targets.
        // The development tray example also needs it before Windows loads the GUI.
        #[cfg(target_env = "msvc")]
        if let Ok(out) = std::env::var("OUT_DIR") {
            println!("cargo:rustc-link-arg-examples={out}/resource.lib");
        }
    }
}
