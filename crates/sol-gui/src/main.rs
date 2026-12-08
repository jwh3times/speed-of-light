//! `sol-gui`: the tray client. A thin Tauri shell around [`sol_gui::GuiCore`]: the tray icon and
//! its menu, one window, the 1 Hz poll and the commands the frontend calls. Everything it shows is
//! decided in the core.
//!
//! ```text
//! sol-gui [--pipe \\.\pipe\speed-of-light]
//! ```
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() {
    if let Err(e) = app::run() {
        // The window subsystem has no console, so a message box says it (a missing WebView2
        // runtime ends up here); stderr still gets it when it is redirected.
        eprintln!("sol-gui: {e}");
        show_error(&e);
        std::process::exit(1);
    }
}

#[cfg(windows)]
fn show_error(message: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let (text, caption) = (wide(message), wide("Speed of Light"));
    // SAFETY: both strings are NUL-terminated UTF-16 that outlive the call; a null owner window is
    // allowed.
    unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), caption.as_ptr(), MB_OK | MB_ICONERROR) };
}

#[cfg(not(windows))]
fn main() {
    eprintln!("sol-gui runs on Windows only for now (#60)");
    std::process::exit(1);
}

#[cfg(windows)]
mod app {
    use clap::Parser;
    use sol_gui::pipe::PipeConnector;
    use sol_gui::{GuiCore, View};
    use std::sync::{Arc, Mutex};

    use tauri::menu::{Menu, MenuItem};
    use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
    use tauri::{AppHandle, Manager, RunEvent, State, WebviewUrl, WebviewWindowBuilder};

    #[derive(Parser, Debug)]
    #[command(name = "sol-gui", version, about = "Speed of Light: the tray client")]
    struct Cli {
        /// Named pipe of the service: the installed service's by default, or a console session's.
        #[arg(long, default_value = sol_ipc::PIPE_NAME)]
        pipe: String,
    }

    const TRAY: &str = "sol";
    const WINDOW: &str = "main";

    /// The core, and the view its latest poll returned. The poll holds `core` while it asks the
    /// service; the window reads `latest`, so it never waits on the pipe.
    struct Gui {
        core: tokio::sync::Mutex<GuiCore<PipeConnector>>,
        latest: Mutex<Option<View>>,
    }

    type Shared = Arc<Gui>;

    /// What to show, or `None` before the first poll has finished.
    #[tauri::command]
    fn view(gui: State<'_, Shared>) -> Option<View> {
        gui.latest.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Clear the tripped crash guard, then poll at once so the banner goes.
    #[tauri::command]
    async fn clear_guard(app: AppHandle, gui: State<'_, Shared>) -> Result<String, String> {
        let result = gui.core.lock().await.clear_guard().await;
        refresh(&app, &gui).await;
        result
    }

    async fn refresh(app: &AppHandle, gui: &Gui) {
        let view = gui.core.lock().await.poll().await;
        if let Some(tray) = app.tray_by_id(TRAY) {
            let _ = tray.set_tooltip(Some(&view.tooltip));
        }
        *gui.latest.lock().unwrap_or_else(|e| e.into_inner()) = Some(view);
    }

    /// One `Status` a second, from start to quit, window open or not.
    async fn poll(app: AppHandle, gui: Shared) {
        let mut tick = tokio::time::interval(sol_gui::POLL_INTERVAL);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            refresh(&app, &gui).await;
        }
    }

    /// Show the window, making it if it was closed. Closing it destroys its webview (ADR 0004).
    fn open_window(app: &AppHandle) {
        if let Some(w) = app.get_webview_window(WINDOW) {
            let _ = w.unminimize();
            let _ = w.show();
            let _ = w.set_focus();
            return;
        }
        let built = WebviewWindowBuilder::new(app, WINDOW, WebviewUrl::App("index.html".into()))
            .title("Speed of Light")
            .inner_size(760.0, 820.0)
            .min_inner_size(420.0, 360.0)
            .build();
        if let Ok(w) = built {
            let _ = w.set_focus();
        }
    }

    pub fn run() -> Result<(), String> {
        let cli = Cli::parse();
        let gui: Shared = Arc::new(Gui {
            core: tokio::sync::Mutex::new(GuiCore::new(PipeConnector::new(cli.pipe))),
            latest: Mutex::new(None),
        });

        let app = tauri::Builder::default()
            // First, so a second launch hands over before anything else starts.
            .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| open_window(app)))
            .manage(Arc::clone(&gui))
            .invoke_handler(tauri::generate_handler![view, clear_guard])
            .setup(move |app| {
                let open = MenuItem::with_id(app, "open", "Open Speed of Light", true, None::<&str>)?;
                let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
                let menu = Menu::with_items(app, &[&open, &quit])?;
                let mut tray = TrayIconBuilder::with_id(TRAY)
                    .tooltip("Speed of Light: connecting to the service")
                    .menu(&menu)
                    .show_menu_on_left_click(false)
                    .on_menu_event(|app, e| match e.id().as_ref() {
                        "open" => open_window(app),
                        // Fans and settings carry on under the service.
                        "quit" => app.exit(0),
                        _ => {}
                    })
                    .on_tray_icon_event(|tray, e| {
                        if let TrayIconEvent::Click {
                            button: MouseButton::Left,
                            button_state: MouseButtonState::Up,
                            ..
                        } = e
                        {
                            open_window(tray.app_handle());
                        }
                    });
                if let Some(icon) = app.default_window_icon() {
                    tray = tray.icon(icon.clone());
                }
                tray.build(app)?;

                tauri::async_runtime::spawn(poll(app.handle().clone(), Arc::clone(&gui)));
                open_window(app.handle());
                Ok(())
            })
            .build(tauri::generate_context!())
            .map_err(|e| format!("starting the GUI: {e}"))?;

        app.run(|_, event| {
            // Closing the last window asks to exit with no code: the GUI stays in the tray.
            // Quit asks with a code, and exits.
            if let RunEvent::ExitRequested { api, code: None, .. } = event {
                api.prevent_exit();
            }
        });
        Ok(())
    }
}
