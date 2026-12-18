//! Tauri application wiring: module registration, shared state and the
//! command surface the frontend calls via `invoke`.

mod capture;
mod dissect;
mod interfaces;
mod model;
mod naming;

use capture::CaptureManager;
use model::InterfaceInfo;
use tauri::{Manager, State};

/// Status snapshot returned to the UI.
#[derive(serde::Serialize)]
struct CaptureStatus {
    running: bool,
    iface: Option<String>,
}

/// List every capturable interface with its classification.
#[tauri::command]
fn list_interfaces() -> Result<Vec<InterfaceInfo>, String> {
    interfaces::list_interfaces()
}

/// Begin capturing on the named interface.
#[tauri::command]
fn start_capture(
    app: tauri::AppHandle,
    manager: State<'_, CaptureManager>,
    iface: String,
) -> Result<(), String> {
    manager.start(app, iface)
}

/// Stop the active capture, if any.
#[tauri::command]
fn stop_capture(manager: State<'_, CaptureManager>) -> Result<(), String> {
    manager.stop();
    Ok(())
}

/// Report whether a capture is running and on which interface.
#[tauri::command]
fn capture_status(manager: State<'_, CaptureManager>) -> CaptureStatus {
    CaptureStatus {
        running: manager.is_running(),
        iface: manager.current_iface(),
    }
}

/// Application entry point invoked by both the desktop binary and mobile.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(CaptureManager::default())
        .invoke_handler(tauri::generate_handler![
            list_interfaces,
            start_capture,
            stop_capture,
            capture_status
        ])
        .on_window_event(|window, event| {
            // Make sure the capture thread is torn down when the window closes.
            if let tauri::WindowEvent::CloseRequested { .. } = event {
                if let Some(manager) = window.try_state::<CaptureManager>() {
                    manager.stop();
                }
            }
        })
        .run(tauri::generate_context!())
        .expect("error while running Wireshrek");
}
