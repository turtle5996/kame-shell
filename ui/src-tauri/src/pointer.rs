//! Full-screen click-through window that draws the AI's virtual cursor.

use serde_json::Value;
use std::{
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
    time::Duration,
};
use tauri::{
    AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, State, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder,
};

const LABEL: &str = "pointer";
const EVENT: &str = "kame://pointer";
const IDLE: Duration = Duration::from_secs(3);

/// The newest action, for a window that is still loading, and a counter so that only the
/// last action's timer hides the window.
#[derive(Default)]
pub struct PointerState {
    pending: Mutex<Option<Value>>,
    generation: AtomicU64,
}

fn build(app: &AppHandle) -> Result<WebviewWindow, String> {
    let monitor = app
        .primary_monitor()
        .map_err(|e| e.to_string())?
        .ok_or("no monitor")?;
    let scale = monitor.scale_factor();
    let pos = monitor.position().to_logical::<f64>(scale);
    let size = monitor.size().to_logical::<f64>(scale);
    let win = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("index.html?window=pointer".into()))
        .title("kame pointer")
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .visible_on_all_workspaces(true)
        .skip_taskbar(true)
        .resizable(false)
        .shadow(false)
        .focused(false)
        // Showing it must not take the keyboard from the app the AI types into.
        .focusable(false)
        .disable_drag_drop_handler()
        .visible(false)
        .build()
        .map_err(|e| e.to_string())?;
    if let Err(e) = win.set_size(LogicalSize::new(size.width, size.height)) {
        eprintln!("pointer: set_size: {e}");
    }
    if let Err(e) = win.set_position(LogicalPosition::new(pos.x, pos.y)) {
        eprintln!("pointer: set_position: {e}");
    }
    // A full-screen window that takes clicks would lock the user out.
    if let Err(e) = win.set_ignore_cursor_events(true) {
        let _ = win.destroy();
        return Err(format!("set_ignore_cursor_events: {e}"));
    }
    Ok(win)
}

fn show(app: &AppHandle, payload: Value) -> Result<(), String> {
    let state = app.state::<PointerState>();
    *state.pending.lock().map_err(|e| e.to_string())? = Some(payload.clone());
    let generation = state.generation.fetch_add(1, Ordering::SeqCst) + 1;
    let win = match app.get_webview_window(LABEL) {
        Some(w) => w,
        None => build(app)?,
    };
    win.show().map_err(|e| e.to_string())?;
    app.emit_to(LABEL, EVENT, payload).map_err(|e| e.to_string())?;
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(IDLE).await;
        let state = app.state::<PointerState>();
        if state.generation.load(Ordering::SeqCst) == generation {
            if let Some(w) = app.get_webview_window(LABEL) {
                if let Err(e) = w.hide() {
                    eprintln!("pointer: hide: {e}");
                }
            }
        }
    });
    Ok(())
}

/// Shows the pointer window (created on first use) and hands it the action to draw.
#[tauri::command]
pub async fn pointer_show(app: AppHandle, payload: Value) -> Result<(), String> {
    // Building a window on the event-loop thread deadlocks WebView2 on Windows.
    tauri::async_runtime::spawn_blocking(move || show(&app, payload))
        .await
        .map_err(|e| e.to_string())?
        .inspect_err(|e| eprintln!("pointer: {e}"))
}

/// The action the window was opened for, which it may have missed while loading.
#[tauri::command]
pub fn pointer_take(state: State<PointerState>) -> Option<Value> {
    state.pending.lock().ok()?.take()
}
