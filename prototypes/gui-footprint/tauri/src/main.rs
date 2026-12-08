// PROTOTYPE for #22 (GUI stack decision): throwaway. A tray icon plus one window that polls the
// service's Status every second, so the footprint spike measures a realistic resident client.
//
//   sol-gui-spike-tauri.exe --pipe \\.\pipe\sol-gui-spike [--close-after 20] [--log ready.log]
#![windows_subsystem = "windows"]

use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sol_ipc::protocol::{PROTOCOL_VERSION, Request, Response};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder};

#[derive(Default)]
struct Latest {
    summary: String,
    json: String,
}

type Shared = Arc<Mutex<Latest>>;
struct LogPath(Option<String>);

fn arg(name: &str) -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1).cloned())
}

fn unix_ms() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis()
}

#[tauri::command]
fn latest_status(state: tauri::State<Shared>) -> serde_json::Value {
    let l = state.lock().unwrap();
    serde_json::json!({ "summary": l.summary, "json": l.json })
}

#[tauri::command]
fn ready(log: tauri::State<LogPath>) {
    if let Some(path) = &log.0 {
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(f, "ready {}", unix_ms());
        }
    }
}

fn set(app: &AppHandle, state: &Shared, summary: String, json: String) {
    if let Some(tray) = app.tray_by_id("main") {
        let _ = tray.set_tooltip(Some(&summary));
    }
    let mut l = state.lock().unwrap();
    l.summary = summary;
    l.json = json;
}

async fn poll(app: AppHandle, pipe: String, state: Shared) {
    let mut polls: u64 = 0;
    loop {
        match sol_ipc::pipe::connect(&pipe).await {
            Ok(mut client) => {
                let hello = client.call(&Request::Hello { protocol: PROTOCOL_VERSION }).await;
                if matches!(hello, Ok(Response::Hello { .. })) {
                    loop {
                        match client.call(&Request::Status).await {
                            Ok(resp) => {
                                polls += 1;
                                let devices = match &resp {
                                    Response::Status { devices, .. } => devices.len(),
                                    _ => 0,
                                };
                                let json = serde_json::to_string_pretty(&resp).unwrap_or_default();
                                set(&app, &state, format!("SoL spike: {devices} GPU(s), poll {polls}"), json);
                            }
                            Err(e) => {
                                set(&app, &state, format!("SoL spike: lost the service ({e})"), String::new());
                                break;
                            }
                        }
                        tokio::time::sleep(Duration::from_secs(1)).await;
                    }
                }
            }
            Err(e) => set(&app, &state, format!("SoL spike: can't reach {pipe} ({e})"), String::new()),
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

fn open_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.set_focus();
        return;
    }
    let _ = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
        .title("Speed of Light (Tauri spike)")
        .inner_size(520.0, 600.0)
        .build();
}

fn main() {
    let pipe = arg("--pipe").unwrap_or_else(|| r"\\.\pipe\sol-gui-spike".to_string());
    let close_after = arg("--close-after").and_then(|s| s.parse::<u64>().ok());
    let state: Shared = Arc::default();

    let app = tauri::Builder::default()
        .manage(state.clone())
        .manage(LogPath(arg("--log")))
        .invoke_handler(tauri::generate_handler![latest_status, ready])
        .setup(move |app| {
            let open = MenuItem::with_id(app, "open", "Open Speed of Light", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open, &quit])?;
            TrayIconBuilder::with_id("main")
                .icon(app.default_window_icon().unwrap().clone())
                .tooltip("SoL spike: starting")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, e| match e.id().as_ref() {
                    "open" => open_window(app),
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
                })
                .build(app)?;

            tauri::async_runtime::spawn(poll(app.handle().clone(), pipe, state));
            open_window(app.handle());
            if let Some(secs) = close_after {
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(Duration::from_secs(secs)).await;
                    if let Some(w) = handle.get_webview_window("main") {
                        let _ = w.close();
                    }
                });
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("building the Tauri app");

    // Closing the window destroys it; the tray keeps the process alive until Quit.
    app.run(|_, event| {
        if let RunEvent::ExitRequested { api, code, .. } = event {
            if code.is_none() {
                api.prevent_exit();
            }
        }
    });
}
