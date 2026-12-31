//! Windows development dashboard. Run with --no-gpu for an empty device list.
//! The production binary never includes this example or its initialization script.
#[cfg(windows)]
#[path = "../../tests/common/mod.rs"]
mod common;
#[cfg(windows)]
mod monitor;

#[cfg(not(windows))]
fn main() {
    eprintln!("The development dashboard requires Windows.");
}

#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    desktop::run()
}

#[cfg(windows)]
mod desktop {
    use super::{
        common,
        monitor::{Action, Monitor, Panel, simulation::feeds::Hub},
    };
    use std::{sync::Mutex, time::Duration};
    use tauri::{
        AppHandle, Manager, RunEvent, State, WebviewUrl, WebviewWindowBuilder, Wry,
        menu::{CheckMenuItem, Menu, MenuItem},
        tray::TrayIconBuilder,
    };
    use tokio::sync::{mpsc, oneshot};

    enum Request {
        Window(Option<Action>, oneshot::Sender<Panel>),
        TrayToggle,
        Quit(AppHandle),
    }

    #[tauri::command]
    async fn frames(tx: State<'_, mpsc::Sender<Request>>, action: Option<Action>) -> Result<Panel, String> {
        let (reply, rx) = oneshot::channel();
        tx.send(Request::Window(action, reply)).await.map_err(|_| "Simulation stopped")?;
        rx.await.map_err(|_| "Simulation stopped".into())
    }

    #[tauri::command]
    fn view(latest: State<'_, Mutex<Option<sol_gui::View>>>) -> Option<sol_gui::View> {
        latest.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    // The shared dashboard asks for tuning too. No tuning controls in this harness.
    #[tauri::command]
    fn tuning() -> Option<sol_gui::TuningView> {
        None
    }

    fn open(app: &AppHandle) -> tauri::Result<()> {
        if let Some(w) = app.get_webview_window("main") {
            w.unminimize()?;
            return w.set_focus();
        }
        WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
            .initialization_script(include_str!("frames.js"))
            .title("Speed of Light — Simulation")
            .inner_size(820., 760.)
            .min_inner_size(420., 360.)
            .build()?;
        Ok(())
    }

    // The service example borrows its single-threaded Hub. Keep it on this thread
    // for the tray's lifetime, even when there is no webview to ask for a panel.
    async fn collect(mut rx: mpsc::Receiver<Request>, check: CheckMenuItem<Wry>) {
        let hub = Hub::default();
        let mut monitor = Monitor::new(&hub);
        if let Some(root) = std::env::var_os("LOCALAPPDATA").filter(|p| !p.is_empty()) {
            monitor = monitor.with_preferences(
                std::path::PathBuf::from(root).join("SpeedOfLight-frames-example").join("targeting.toml"),
            );
        }
        let mut clock = tokio::time::interval(Duration::from_millis(250));
        clock.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                _ = clock.tick() => monitor.tick(),
                request = rx.recv() => {
                    let (action, reply) = match request {
                        Some(Request::Window(action, reply)) => (action, Some(reply)),
                        Some(Request::TrayToggle) => (Some(Action::Toggle), None),
                        Some(Request::Quit(app)) => {
                            drop(monitor);
                            app.exit(0);
                            break;
                        }
                        None => break,
                    };
                    if let Some(action) = action {
                        monitor.act(action);
                    }
                    let panel = monitor.view();
                    if matches!(action, Some(Action::Toggle)) {
                        let _ = check.set_checked(panel.enabled);
                    }
                    if let Some(reply) = reply {
                        let _ = reply.send(panel);
                    }
                }
            }
        }
    }

    pub fn run() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let count = usize::from(!std::env::args_os().any(|a| a == "--no-gpu"));
        let running = common::Running::new(dir.path(), count);
        let (mut gui, _) = common::gui_with_profiles(&running, dir.path());
        let (tx, rx) = mpsc::channel::<Request>(16);
        let app = tauri::Builder::default()
            .manage(tx.clone())
            .manage(Mutex::new(None::<sol_gui::View>))
            .invoke_handler(tauri::generate_handler![view, tuning, frames])
            .setup(move |app| {
                let show = MenuItem::with_id(app, "show", "Open simulation", true, None::<&str>)?;
                let check = CheckMenuItem::with_id(
                    app,
                    "frames",
                    "Simulation — Monitor frames",
                    true,
                    false,
                    None::<&str>,
                )?;
                let quit = MenuItem::with_id(app, "quit", "Quit simulation", true, None::<&str>)?;
                let menu = Menu::with_items(app, &[&show, &check, &quit])?;
                let tray = TrayIconBuilder::new()
                    .icon(app.default_window_icon().ok_or("No tray icon")?.clone())
                    .menu(&menu)
                    .on_menu_event(move |app, e| match e.id().as_ref() {
                        "show" => {
                            if let Err(e) = open(app) {
                                eprintln!("{e}");
                            }
                        }
                        "frames" | "quit" => {
                            let tx = tx.clone();
                            let app = app.clone();
                            let quit = e.id().as_ref() == "quit";
                            tauri::async_runtime::spawn(async move {
                                let request =
                                    if quit { Request::Quit(app.clone()) } else { Request::TrayToggle };
                                if tx.send(request).await.is_err() && quit {
                                    app.exit(0);
                                }
                            });
                        }
                        _ => {}
                    })
                    .build(app)?;
                let runtime = tokio::runtime::Builder::new_current_thread().enable_time().build()?;
                std::thread::spawn(move || runtime.block_on(collect(rx, check)));
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    let mut clock = tokio::time::interval(sol_gui::POLL_INTERVAL);
                    loop {
                        clock.tick().await;
                        running.run(1);
                        let snapshot = gui.poll().await;
                        let _ = tray.set_tooltip(Some(&snapshot.tooltip));
                        *handle
                            .state::<Mutex<Option<sol_gui::View>>>()
                            .lock()
                            .unwrap_or_else(|e| e.into_inner()) = Some(snapshot);
                    }
                });
                open(app.handle())?;
                Ok(())
            })
            .build(tauri::generate_context!())?;
        app.run(|_, event| {
            if let RunEvent::ExitRequested { api, code: None, .. } = event {
                api.prevent_exit();
            }
        });
        Ok(())
    }
}
