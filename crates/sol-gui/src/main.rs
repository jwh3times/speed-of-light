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
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn show_error(message: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    let (text, caption) = (wide(message), wide("Speed of Light"));
    // SAFETY: both strings are NUL-terminated UTF-16 that outlive the call; a null owner window is
    // allowed.
    unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), caption.as_ptr(), MB_OK | MB_ICONERROR) };
}

/// Open the hardware-report guide in the user's browser. Only that one fixed address: the window
/// can't ask for any other.
#[cfg(windows)]
fn open_hardware_report_guide() -> Result<(), String> {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let (verb, url) = (wide("open"), wide(sol_gui::HARDWARE_REPORT_URL));
    // SAFETY: the verb and the URL are NUL-terminated UTF-16 that outlive the call; the owner
    // window, parameters and directory may be null.
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            url.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    // ShellExecuteW returns a value above 32 when it worked.
    if result as usize > 32 {
        Ok(())
    } else {
        Err(format!("Couldn't open your browser. The guide is at {}", sol_gui::HARDWARE_REPORT_URL))
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("sol-gui runs on Windows only for now (#60)");
    std::process::exit(1);
}

#[cfg(windows)]
mod app {
    use clap::Parser;
    use sol_core::device::ClockDomain;
    use sol_gui::pipe::PipeConnector;
    use sol_gui::{AfterAnswer, Answer, FanModeChoice, FanTuningField, GuiCore, PowerUnit, TuningView, View};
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

    type Core = GuiCore<PipeConnector>;

    /// The core, and the views its latest poll returned. The poll holds `core` while it asks the
    /// service; the window reads `latest` and `tuning`, so it never waits on the pipe.
    struct Gui {
        core: tokio::sync::Mutex<Core>,
        latest: Mutex<Option<View>>,
        tuning: Mutex<Option<TuningView>>,
    }

    impl Gui {
        fn keep(&self, tuning: TuningView) -> TuningView {
            *self.tuning.lock().unwrap_or_else(|e| e.into_inner()) = Some(tuning.clone());
            tuning
        }
    }

    type Shared = Arc<Gui>;
    type Tuned = Result<TuningView, String>;

    /// What to show, or `None` before the first poll has finished.
    #[tauri::command]
    fn view(gui: State<'_, Shared>) -> Option<View> {
        gui.latest.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// The tuning panel as the latest poll left it, or `None` before the first poll.
    #[tauri::command]
    fn tuning(gui: State<'_, Shared>) -> Option<TuningView> {
        gui.tuning.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Clear the tripped crash guard, then poll at once so the banner goes.
    #[tauri::command]
    async fn clear_guard(app: AppHandle, gui: State<'_, Shared>) -> Result<String, String> {
        let result = gui.core.lock().await.clear_guard().await;
        refresh(&app, &gui).await;
        result
    }

    /// Run `edit` on the core, and hand back the panel as it left it.
    async fn edit(gui: &Gui, edit: impl FnOnce(&mut Core) -> Result<(), String>) -> Tuned {
        let mut core = gui.core.lock().await;
        let result = edit(&mut core);
        let view = gui.keep(core.tuning());
        result.map(|()| view)
    }

    #[tauri::command]
    async fn select_device(gui: State<'_, Shared>, id: String) -> Tuned {
        edit(&gui, |c| c.select_device(&id)).await
    }

    #[tauri::command]
    async fn new_draft(gui: State<'_, Shared>, name: String) -> Tuned {
        edit(&gui, |c| c.new_draft(&name)).await
    }

    #[tauri::command]
    async fn open_profile(gui: State<'_, Shared>, file: String) -> Tuned {
        edit(&gui, |c| c.open_profile(&file)).await
    }

    #[tauri::command]
    async fn select_draft(gui: State<'_, Shared>, index: usize) -> Tuned {
        edit(&gui, |c| c.select_draft(index)).await
    }

    #[tauri::command]
    async fn close_draft(gui: State<'_, Shared>) -> Tuned {
        edit(&gui, Core::close_draft).await
    }

    #[tauri::command]
    async fn set_power(gui: State<'_, Shared>, value: Option<f32>) -> Tuned {
        edit(&gui, |c| c.set_power(value)).await
    }

    #[tauri::command]
    async fn set_power_unit(gui: State<'_, Shared>, unit: PowerUnit) -> Tuned {
        edit(&gui, |c| c.set_power_unit(unit)).await
    }

    #[tauri::command]
    async fn set_offset(gui: State<'_, Shared>, domain: ClockDomain, mhz: Option<i32>) -> Tuned {
        edit(&gui, |c| c.set_offset(domain, mhz)).await
    }

    #[tauri::command]
    async fn set_fan_mode(gui: State<'_, Shared>, mode: FanModeChoice) -> Tuned {
        edit(&gui, |c| c.set_fan_mode(mode)).await
    }

    #[tauri::command]
    async fn set_fan_duty(gui: State<'_, Shared>, duty: f32) -> Tuned {
        edit(&gui, |c| c.set_fan_duty(duty)).await
    }

    #[tauri::command]
    async fn set_curve_point(gui: State<'_, Shared>, index: usize, temp: f32, duty: f32) -> Tuned {
        edit(&gui, |c| c.set_curve_point(index, temp, duty)).await
    }

    #[tauri::command]
    async fn add_curve_point(gui: State<'_, Shared>, temp: f32, duty: f32) -> Tuned {
        edit(&gui, |c| c.add_curve_point(temp, duty)).await
    }

    #[tauri::command]
    async fn add_curve_point_after(gui: State<'_, Shared>, index: usize) -> Tuned {
        edit(&gui, |c| c.add_curve_point_after(index)).await
    }

    #[tauri::command]
    async fn remove_curve_point(gui: State<'_, Shared>, index: usize) -> Tuned {
        edit(&gui, |c| c.remove_curve_point(index)).await
    }

    #[tauri::command]
    async fn set_fan_tuning(gui: State<'_, Shared>, field: FanTuningField, value: Option<f32>) -> Tuned {
        edit(&gui, |c| c.set_fan_tuning(field, value)).await
    }

    #[tauri::command]
    async fn save(gui: State<'_, Shared>) -> Tuned {
        edit(&gui, Core::save).await
    }

    #[tauri::command]
    async fn apply_anyway(gui: State<'_, Shared>, device: String) -> Tuned {
        edit(&gui, |c| c.apply_anyway(&device)).await
    }

    #[tauri::command]
    async fn dismiss_result(gui: State<'_, Shared>) -> Tuned {
        edit(&gui, |c| {
            c.dismiss_result();
            Ok(())
        })
        .await
    }

    /// Apply the draft. The dashboard is polled at once, so it shows the new active profile.
    #[tauri::command]
    async fn apply(app: AppHandle, gui: State<'_, Shared>) -> Tuned {
        let result = gui.core.lock().await.apply().await;
        refresh(&app, &gui).await;
        result.map(|()| tuning_now(&gui))
    }

    /// Return to stock (TUN-3) for the GPU the picker selects. Never asks first.
    #[tauri::command]
    async fn reset(app: AppHandle, gui: State<'_, Shared>) -> Tuned {
        let result = gui.core.lock().await.reset_selected().await;
        refresh(&app, &gui).await;
        result.map(|()| tuning_now(&gui))
    }

    /// Answer the panel's question. Choosing to quit quits: fans and settings carry on under the
    /// service.
    #[tauri::command]
    async fn answer(app: AppHandle, gui: State<'_, Shared>, answer: Answer) -> Tuned {
        let result = gui.core.lock().await.answer(answer).await;
        if result == Ok(AfterAnswer::Quit) {
            app.exit(0);
        }
        refresh(&app, &gui).await;
        result.map(|_| tuning_now(&gui))
    }

    #[tauri::command]
    fn open_hardware_report_guide() -> Result<(), String> {
        super::open_hardware_report_guide()
    }

    fn tuning_now(gui: &Gui) -> TuningView {
        gui.tuning.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_else(unreachable_tuning)
    }

    /// Only before the first poll, which every command follows.
    fn unreachable_tuning() -> TuningView {
        TuningView {
            enabled: false,
            devices: Vec::new(),
            selected: None,
            profiles: Vec::new(),
            drafts: Vec::new(),
            draft: None,
            question: None,
            result: None,
        }
    }

    async fn refresh(app: &AppHandle, gui: &Gui) {
        let (view, tuning) = {
            let mut core = gui.core.lock().await;
            let view = core.poll().await;
            (view, core.tuning())
        };
        if let Some(tray) = app.tray_by_id(TRAY) {
            let _ = tray.set_tooltip(Some(&view.tooltip));
        }
        *gui.latest.lock().unwrap_or_else(|e| e.into_inner()) = Some(view);
        gui.keep(tuning);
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

    /// The tray's Return to stock: every GPU, with no question. One that didn't fully go back
    /// opens the window on its result.
    async fn tray_reset(app: AppHandle, gui: Shared) {
        let all_applied = {
            let mut core = gui.core.lock().await;
            match core.reset_all().await {
                Ok(()) => core.result_all_applied().unwrap_or(false),
                // The service can't be reached: the window says why.
                Err(_) => false,
            }
        };
        refresh(&app, &gui).await;
        if !all_applied {
            open_window(&app);
        }
    }

    /// The tray's Quit: at once, unless there are unsaved drafts, when the window asks first.
    async fn tray_quit(app: AppHandle, gui: Shared) {
        let quit = gui.core.lock().await.request_quit();
        if quit {
            // Fans and settings carry on under the service.
            app.exit(0);
            return;
        }
        let tuning = gui.core.lock().await.tuning();
        gui.keep(tuning);
        open_window(&app);
    }

    /// The user's profiles: `%APPDATA%\SpeedOfLight\profiles\`, made on the first save.
    fn profile_folder() -> Result<std::path::PathBuf, String> {
        let appdata = std::env::var_os("APPDATA")
            .ok_or("APPDATA isn't set, so the GUI can't find your profile folder.")?;
        Ok(std::path::PathBuf::from(appdata).join("SpeedOfLight").join("profiles"))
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
            .inner_size(820.0, 860.0)
            .min_inner_size(420.0, 360.0)
            .build();
        if let Ok(w) = built {
            let _ = w.set_focus();
        }
    }

    pub fn run() -> Result<(), String> {
        let cli = Cli::parse();
        let gui: Shared = Arc::new(Gui {
            core: tokio::sync::Mutex::new(GuiCore::new(PipeConnector::new(cli.pipe), profile_folder()?)),
            latest: Mutex::new(None),
            tuning: Mutex::new(None),
        });

        let app = tauri::Builder::default()
            // First, so a second launch hands over before anything else starts.
            .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| open_window(app)))
            .manage(Arc::clone(&gui))
            .invoke_handler(tauri::generate_handler![
                view,
                tuning,
                clear_guard,
                select_device,
                new_draft,
                open_profile,
                select_draft,
                close_draft,
                set_power,
                set_power_unit,
                set_offset,
                set_fan_mode,
                set_fan_duty,
                set_curve_point,
                add_curve_point,
                add_curve_point_after,
                remove_curve_point,
                set_fan_tuning,
                save,
                apply,
                apply_anyway,
                answer,
                reset,
                dismiss_result,
                open_hardware_report_guide,
            ])
            .setup(move |app| {
                let open = MenuItem::with_id(app, "open", "Open Speed of Light", true, None::<&str>)?;
                let stock = MenuItem::with_id(app, "stock", "Return to stock", true, None::<&str>)?;
                let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
                let menu = Menu::with_items(app, &[&open, &stock, &quit])?;
                let shared = Arc::clone(&gui);
                let mut tray = TrayIconBuilder::with_id(TRAY)
                    .tooltip("Speed of Light: connecting to the service")
                    .menu(&menu)
                    .show_menu_on_left_click(false)
                    .on_menu_event(move |app, e| match e.id().as_ref() {
                        "open" => open_window(app),
                        "stock" => {
                            tauri::async_runtime::spawn(tray_reset(app.clone(), Arc::clone(&shared)));
                        }
                        "quit" => {
                            tauri::async_runtime::spawn(tray_quit(app.clone(), Arc::clone(&shared)));
                        }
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
