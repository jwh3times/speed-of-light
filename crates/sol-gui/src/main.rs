//! `sol-gui`: the tray client. A thin Tauri shell around [`sol_gui::GuiCore`]: the tray icon and
//! its menu, one window, the 1 Hz poll and the commands the frontend calls. Everything it shows is
//! decided in the core.
//!
//! ```text
//! sol-gui [--pipe \\.\pipe\speed-of-light] [--background] [--install-simulate N]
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
use sol_gui::windows::wide;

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
    use sol_gui::windows::WindowsPlatform;
    use sol_gui::{
        AfterAnswer, Answer, AppsView, AutostartView, FanModeChoice, FanTuningField, GuiCore, HistoryView,
        ManagerView, Platform, PowerUnit, TrayProfile, TuningView, View,
    };
    use std::sync::{Arc, Mutex};

    use tauri::menu::{CheckMenuItem, Menu, MenuItem, Submenu};
    use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
    use tauri::{AppHandle, Manager, RunEvent, State, WebviewUrl, WebviewWindowBuilder, Wry};

    #[derive(Parser, Debug)]
    #[command(name = "sol-gui", version, about = "Speed of Light: the tray client")]
    struct Cli {
        /// Named pipe of the service: the installed service's by default, or a console session's.
        #[arg(long, default_value = sol_ipc::PIPE_NAME)]
        pipe: String,
        /// Start in the tray without opening the window, as autostart at login does.
        // Autostart's entry passes `sol_gui::windows::BACKGROUND_FLAG`: keep the two the same.
        #[arg(long = "background")]
        background: bool,
        /// Development: "Install the service" installs one on N simulated GPUs, so it can be
        /// tried without touching a real GPU.
        #[arg(long, value_name = "N")]
        install_simulate: Option<u32>,
    }

    const TRAY: &str = "sol";
    const WINDOW: &str = "main";
    /// A tray menu item that applies a profile: this, then its file's name.
    const APPLY_PREFIX: &str = "apply:";

    type Core = GuiCore<PipeConnector>;

    /// The core, and the views its latest poll returned. The poll holds `core` while it asks the
    /// service; the window reads `latest` and `tuning`, so it never waits on the pipe.
    struct Gui {
        core: tokio::sync::Mutex<Core>,
        latest: Mutex<Option<View>>,
        tuning: Mutex<Option<TuningView>>,
        /// The history graphs as the window last asked for them, for when a poll holds `core`.
        history: Mutex<Option<HistoryView>>,
        /// What the tray's menu shows now, so it is rebuilt only when that changes.
        tray_menu: Mutex<Option<TrayMenu>>,
    }

    /// What the tray's menu shows that can change: the profiles *Apply profile* lists, and whether
    /// *Automatic switching* is ticked.
    #[derive(PartialEq)]
    struct TrayMenu {
        warning: Option<String>,
        profiles: Vec<TrayProfile>,
        can_apply: bool,
        switching: bool,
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

    /// The selected GPU's last hour, or `None` before any poll has seen it. Built only when the
    /// window asks, which it does only while the History screen shows. It never waits on the
    /// pipe: while a poll holds the core, it hands back what it built last time.
    #[tauri::command]
    fn history(gui: State<'_, Shared>) -> Option<HistoryView> {
        let mut kept = gui.history.lock().unwrap_or_else(|e| e.into_inner());
        if let Ok(core) = gui.core.try_lock() {
            *kept = core.history();
        }
        kept.clone()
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

    #[tauri::command]
    async fn return_fans(app: AppHandle, gui: State<'_, Shared>, device: String) -> Tuned {
        let result = gui.core.lock().await.return_fans(&device).await;
        refresh(&app, &gui).await;
        result.map(|()| tuning_now(&gui))
    }

    /// Return to stock (TUN-3) for the GPU the picker selects. Never asks first.
    #[tauri::command]
    async fn reset(app: AppHandle, gui: State<'_, Shared>, device: String) -> Tuned {
        let result = gui.core.lock().await.reset_displayed(&device).await;
        refresh(&app, &gui).await;
        result.map(|()| tuning_now(&gui))
    }

    /// Answer the panel's question. Choosing to quit quits: fans and settings carry on under the
    /// service.
    #[tauri::command]
    async fn answer(app: AppHandle, gui: State<'_, Shared>, number: u64, answer: Answer) -> Tuned {
        let result = gui.core.lock().await.answer_shown(number, answer).await;
        if result == Ok(AfterAnswer::Quit) {
            quit(&app, &gui).await;
        }
        // *Use at startup anyway* queues the administrator prompt.
        elevate(&app, &gui);
        refresh(&app, &gui).await;
        result.map(|_| tuning_now(&gui))
    }

    #[tauri::command]
    fn open_hardware_report_guide() -> Result<(), String> {
        super::open_hardware_report_guide()
    }

    // The profile manager.

    #[tauri::command]
    async fn create_profile(gui: State<'_, Shared>, name: String) -> Tuned {
        edit(&gui, |c| c.create_profile(&name)).await
    }

    #[tauri::command]
    async fn rename_profile(gui: State<'_, Shared>, file: String, name: String) -> Tuned {
        edit(&gui, |c| c.rename_profile(&file, &name)).await
    }

    #[tauri::command]
    async fn duplicate_profile(gui: State<'_, Shared>, file: String) -> Tuned {
        edit(&gui, |c| c.duplicate_profile(&file).map(|_| ())).await
    }

    #[tauri::command]
    async fn delete_profile(gui: State<'_, Shared>, file: String) -> Tuned {
        edit(&gui, |c| c.delete_profile(&file)).await
    }

    #[tauri::command]
    async fn set_autostart(gui: State<'_, Shared>, on: bool) -> Tuned {
        edit(&gui, |c| c.set_autostart(on)).await
    }

    #[tauri::command]
    async fn dismiss_notice(gui: State<'_, Shared>) -> Tuned {
        edit(&gui, |c| {
            c.dismiss_notice();
            Ok(())
        })
        .await
    }

    // App rules (#19).

    /// Add an app rule. One for an application already running switches at once, and the
    /// dashboard is polled so it shows it.
    #[tauri::command]
    async fn add_app_rule(app: AppHandle, gui: State<'_, Shared>, exe: String, profile: String) -> Tuned {
        let result = gui.core.lock().await.add_app_rule(&exe, &profile).await;
        refresh(&app, &gui).await;
        result.map(|()| tuning_now(&gui))
    }

    #[tauri::command]
    async fn set_app_rule_profile(
        app: AppHandle,
        gui: State<'_, Shared>,
        exe: String,
        profile: String,
    ) -> Tuned {
        let result = gui.core.lock().await.set_app_rule_profile(&exe, &profile).await;
        refresh(&app, &gui).await;
        result.map(|()| tuning_now(&gui))
    }

    #[tauri::command]
    async fn remove_app_rule(app: AppHandle, gui: State<'_, Shared>, exe: String) -> Tuned {
        let result = gui.core.lock().await.remove_app_rule(&exe).await;
        refresh(&app, &gui).await;
        result.map(|()| tuning_now(&gui))
    }

    #[tauri::command]
    async fn set_switching(app: AppHandle, gui: State<'_, Shared>, on: bool) -> Tuned {
        let result = gui.core.lock().await.set_switching(on).await;
        refresh(&app, &gui).await;
        result.map(|()| tuning_now(&gui))
    }

    /// The executables running now, for *Add*.
    #[tauri::command]
    async fn running_apps(gui: State<'_, Shared>) -> Result<Vec<String>, String> {
        gui.core.lock().await.running_apps()
    }

    /// Apply a profile as it is saved. The dashboard is polled at once.
    #[tauri::command]
    async fn apply_profile(app: AppHandle, gui: State<'_, Shared>, file: String) -> Tuned {
        let result = gui.core.lock().await.apply_profile(&file).await;
        refresh(&app, &gui).await;
        result.map(|()| tuning_now(&gui))
    }

    /// *Use at startup*: it may warn first; otherwise the administrator prompt follows.
    #[tauri::command]
    async fn use_at_startup(app: AppHandle, gui: State<'_, Shared>, file: String) -> Tuned {
        edit_then_elevate(&app, &gui, |c| c.use_at_startup(&file)).await
    }

    #[tauri::command]
    async fn clear_startup_profile(app: AppHandle, gui: State<'_, Shared>) -> Tuned {
        edit_then_elevate(&app, &gui, Core::clear_startup_profile).await
    }

    #[tauri::command]
    async fn install_service(app: AppHandle, gui: State<'_, Shared>) -> Tuned {
        edit_then_elevate(&app, &gui, Core::install_service).await
    }

    /// Run `edit`, which may queue an elevated command, then run what it queued.
    async fn edit_then_elevate(
        app: &AppHandle,
        gui: &Shared,
        edit: impl FnOnce(&mut Core) -> Result<(), String>,
    ) -> Tuned {
        let result = self::edit(gui, edit).await;
        elevate(app, gui);
        result
    }

    /// Run the elevated command the core queued, if it queued one, away from the command that
    /// queued it: the administrator prompt waits on the user, and the poll goes on meanwhile.
    fn elevate(app: &AppHandle, gui: &Shared) {
        tauri::async_runtime::spawn(run_elevation(app.clone(), Arc::clone(gui)));
    }

    async fn run_elevation(app: AppHandle, gui: Shared) {
        let Some(elevation) = gui.core.lock().await.take_elevation() else { return };
        let done = elevation.run().await;
        gui.core.lock().await.elevation_done(done);
        refresh(&app, &gui).await;
    }

    fn tuning_now(gui: &Gui) -> TuningView {
        gui.tuning.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_else(unreachable_tuning)
    }

    /// Only before the first poll, which every command follows.
    fn unreachable_tuning() -> TuningView {
        TuningView {
            enabled: false,
            can_apply: false,
            devices: Vec::new(),
            selected: None,
            profiles: Vec::new(),
            drafts: Vec::new(),
            draft: None,
            question: None,
            result: None,
            manager: ManagerView {
                profiles: Vec::new(),
                clear_offered: false,
                autostart: AutostartView { on: false, note: None },
                apps: AppsView::default(),
            },
            notice: None,
        }
    }

    async fn refresh(app: &AppHandle, gui: &Gui) {
        let (view, tuning, shown) = {
            let mut core = gui.core.lock().await;
            let view = core.poll().await;
            let tuning = core.tuning();
            // From the same listing of the folder as the window's.
            let shown = TrayMenu {
                warning: view.tray_warning.clone(),
                profiles: tuning.manager.tray_profiles(),
                can_apply: tuning.can_apply,
                switching: tuning.manager.apps.switching,
            };
            (view, tuning, shown)
        };
        if let Some(tray) = app.tray_by_id(TRAY) {
            let _ = tray.set_tooltip(Some(&view.tooltip));
            let mut listed = gui.tray_menu.lock().unwrap_or_else(|e| e.into_inner());
            if listed.as_ref() != Some(&shown)
                && let Ok(menu) = tray_menu(app, &shown)
            {
                let _ = tray.set_menu(Some(menu));
                *listed = Some(shown);
            }
        }
        *gui.latest.lock().unwrap_or_else(|e| e.into_inner()) = Some(view);
        gui.keep(tuning);
    }

    /// The tray's menu: Open, *Apply profile ▸* with the saved profiles, Return to stock,
    /// *Automatic switching* (ticked when on), Quit.
    fn tray_menu(app: &AppHandle, shown: &TrayMenu) -> tauri::Result<Menu<Wry>> {
        let label = shown.warning.as_ref().map_or_else(
            || "Open Speed of Light".to_string(),
            |warning| format!("Open Speed of Light — {warning}"),
        );
        let open = MenuItem::with_id(app, "open", label, true, None::<&str>)?;
        let apply = Submenu::with_id(app, "apply", "Apply profile", shown.can_apply)?;
        if shown.profiles.is_empty() {
            apply.append(&MenuItem::with_id(
                app,
                "no-profiles",
                "No saved profiles",
                false,
                None::<&str>,
            )?)?;
        }
        for p in &shown.profiles {
            let id = format!("{APPLY_PREFIX}{}", p.file);
            apply.append(&MenuItem::with_id(app, id, &p.name, shown.can_apply, None::<&str>)?)?;
        }
        let stock = MenuItem::with_id(app, "stock", "Return to stock", true, None::<&str>)?;
        let switch = CheckMenuItem::with_id(
            app,
            "switching",
            "Automatic switching",
            true,
            shown.switching,
            None::<&str>,
        )?;
        let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
        Menu::with_items(app, &[&open, &apply, &stock, &switch, &quit])
    }

    /// The tray's *Automatic switching*: turn it the other way. A rules file that can't be read
    /// opens the window, which says why.
    async fn tray_switching(app: AppHandle, gui: Shared) {
        let failed = {
            let mut core = gui.core.lock().await;
            let on = core.tuning().manager.apps.switching;
            core.set_switching(!on).await.is_err()
        };
        refresh(&app, &gui).await;
        if failed {
            open_window(&app);
        }
    }

    /// Look at which applications run every [`sol_gui::APPS_INTERVAL`], for the app rules, from
    /// start to quit.
    async fn check_apps(gui: Shared) {
        let mut tick = tokio::time::interval(sol_gui::APPS_INTERVAL);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            gui.core.lock().await.check_apps().await;
        }
    }

    /// How long quitting waits to switch back before it exits anyway.
    const SWITCH_BACK_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

    /// Quit: try to restore a switch if it still holds and policy permits it, waiting at most
    /// [`SWITCH_BACK_WAIT`]. Fans and settings otherwise carry on under the service.
    async fn quit(app: &AppHandle, gui: &Gui) {
        let _ =
            tokio::time::timeout(SWITCH_BACK_WAIT, async { gui.core.lock().await.end_switch().await }).await;
        app.exit(0);
    }

    /// The tray's *Apply profile*: no question unless the profile applies to several GPUs. One
    /// that didn't fully apply, or couldn't, opens the window on why.
    async fn tray_apply(app: AppHandle, gui: Shared, file: String) {
        let open = gui.core.lock().await.apply_from_tray(&file).await;
        refresh(&app, &gui).await;
        if open {
            open_window(&app);
        }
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
        let can_quit = gui.core.lock().await.request_quit();
        if can_quit {
            quit(&app, &gui).await;
            return;
        }
        let tuning = gui.core.lock().await.tuning();
        gui.keep(tuning);
        open_window(&app);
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
        let platform = Arc::new(WindowsPlatform);
        // The user's profiles: `%APPDATA%\SpeedOfLight\profiles\`, made on the first save.
        let profiles = platform.profile_folder()?;
        let mut core = GuiCore::new(PipeConnector::new(cli.pipe), profiles, platform);
        core.set_install_simulation(cli.install_simulate);
        let gui: Shared = Arc::new(Gui {
            core: tokio::sync::Mutex::new(core),
            latest: Mutex::new(None),
            tuning: Mutex::new(None),
            history: Mutex::new(None),
            tray_menu: Mutex::new(None),
        });

        let app = tauri::Builder::default()
            // First, so a second launch hands over before anything else starts.
            .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| open_window(app)))
            .manage(Arc::clone(&gui))
            .invoke_handler(tauri::generate_handler![
                view,
                tuning,
                history,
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
                return_fans,
                reset,
                dismiss_result,
                open_hardware_report_guide,
                create_profile,
                rename_profile,
                duplicate_profile,
                delete_profile,
                apply_profile,
                use_at_startup,
                clear_startup_profile,
                install_service,
                set_autostart,
                dismiss_notice,
                add_app_rule,
                set_app_rule_profile,
                remove_app_rule,
                set_switching,
                running_apps,
            ])
            .setup(move |app| {
                // The first poll fills in the saved profiles and the switching setting.
                let menu = tray_menu(
                    app.handle(),
                    &TrayMenu { warning: None, profiles: vec![], can_apply: false, switching: true },
                )?;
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
                        "switching" => {
                            tauri::async_runtime::spawn(tray_switching(app.clone(), Arc::clone(&shared)));
                        }
                        id => {
                            if let Some(file) = id.strip_prefix(APPLY_PREFIX) {
                                let file = file.to_string();
                                tauri::async_runtime::spawn(tray_apply(
                                    app.clone(),
                                    Arc::clone(&shared),
                                    file,
                                ));
                            }
                        }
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
                tauri::async_runtime::spawn(check_apps(Arc::clone(&gui)));
                if !cli.background {
                    open_window(app.handle());
                }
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
