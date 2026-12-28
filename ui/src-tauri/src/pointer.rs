//! Full-screen click-through window that draws the AI's virtual cursor and where
//! a computer task stands, and the `Esc` `Esc` that stops the task.

use serde_json::Value;
use std::{
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Mutex,
    },
    time::{Duration, Instant},
};
use tauri::{
    AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, State, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder,
};

const LABEL: &str = "pointer";
const EVENT: &str = "kame://pointer";
const IDLE: Duration = Duration::from_secs(3);
const STATUS_EVENT: &str = "kame://pointer-status";
const ABORT_EVENT: &str = "kame://computer-abort";
const ABORTED_SHOWN: Duration = Duration::from_millis(1500);
const KEY_POLL: Duration = Duration::from_millis(35);
/// The two presses of `Esc` are no further apart than this.
const DOUBLE_PRESS: Duration = Duration::from_millis(600);
/// A task that has said nothing for this long is gone: its end was missed. A
/// little more than the server gives a computer task.
const TASK_SILENCE: Duration = Duration::from_secs(330);

/// The newest action, for a window that is still loading, and a counter so that only the
/// last action's timer hides the window.
#[derive(Default)]
pub struct PointerState {
    pending: Mutex<Option<Value>>,
    generation: AtomicU64,
    pending_status: Mutex<Option<Value>>,
    /// The window stays while a computer task runs.
    task_active: AtomicBool,
    /// Counts tasks, so that only the newest one has a key watcher.
    watcher: AtomicU64,
    last_status: Mutex<Option<Instant>>,
    building: Mutex<()>,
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

/// The window, made if there is none yet.
fn window(app: &AppHandle) -> Result<WebviewWindow, String> {
    let state = app.state::<PointerState>();
    let _building = state.building.lock().map_err(|e| e.to_string())?;
    match app.get_webview_window(LABEL) {
        Some(w) => Ok(w),
        None => build(app),
    }
}

/// Hides the window after `delay`, unless something was shown meanwhile or a task
/// is running.
fn hide_after(app: &AppHandle, generation: u64, delay: Duration) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(delay).await;
        let state = app.state::<PointerState>();
        if state.generation.load(Ordering::SeqCst) == generation
            && !state.task_active.load(Ordering::SeqCst)
        {
            hide(&app);
        }
    });
}

fn hide(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(LABEL) {
        if let Err(e) = w.hide() {
            eprintln!("pointer: hide: {e}");
        }
    }
}

fn show(app: &AppHandle, payload: Value) -> Result<(), String> {
    let state = app.state::<PointerState>();
    *state.pending.lock().map_err(|e| e.to_string())? = Some(payload.clone());
    let generation = state.generation.fetch_add(1, Ordering::SeqCst) + 1;
    window(app)?.show().map_err(|e| e.to_string())?;
    app.emit_to(LABEL, EVENT, payload).map_err(|e| e.to_string())?;
    hide_after(app, generation, IDLE);
    Ok(())
}

fn status(app: &AppHandle, payload: Value) -> Result<(), String> {
    let state = app.state::<PointerState>();
    let task = payload["state"].as_str().unwrap_or_default().to_owned();
    let active = matches!(task.as_str(), "running" | "confirming");
    *state.last_status.lock().map_err(|e| e.to_string())? = Some(Instant::now());
    *state.pending_status.lock().map_err(|e| e.to_string())? = Some(payload.clone());
    let generation = state.generation.fetch_add(1, Ordering::SeqCst) + 1;
    if !state.task_active.swap(active, Ordering::SeqCst) && active {
        watch_escape(app.clone());
    }
    if task == "idle" {
        app.emit_to(LABEL, STATUS_EVENT, payload).map_err(|e| e.to_string())?;
        hide(app);
        return Ok(());
    }
    window(app)?.show().map_err(|e| e.to_string())?;
    app.emit_to(LABEL, STATUS_EVENT, payload).map_err(|e| e.to_string())?;
    if !active {
        hide_after(app, generation, ABORTED_SHOWN);
    }
    Ok(())
}

/// Whether `Esc` is held down. It only reads the key's state, so the key still
/// reaches the app it is pressed in.
#[cfg(target_os = "macos")]
fn escape_down() -> bool {
    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGEventSourceKeyState(state_id: i32, key: u16) -> bool;
    }
    const HID_SYSTEM_STATE: i32 = 1;
    const ESCAPE: u16 = 0x35;
    // SAFETY: takes and returns plain values.
    unsafe { CGEventSourceKeyState(HID_SYSTEM_STATE, ESCAPE) }
}

#[cfg(windows)]
fn escape_down() -> bool {
    #[link(name = "user32")]
    extern "system" {
        fn GetAsyncKeyState(key: i32) -> i16;
    }
    const VK_ESCAPE: i32 = 0x1B;
    // SAFETY: takes and returns plain values.
    unsafe { GetAsyncKeyState(VK_ESCAPE) < 0 }
}

#[cfg(not(any(target_os = "macos", windows)))]
fn escape_down() -> bool {
    false
}

/// Finds two presses in quick succession among samples of a key.
#[derive(Default)]
struct DoublePress {
    down: bool,
    first: Option<Instant>,
}

impl DoublePress {
    fn sample(&mut self, down: bool, at: Instant) -> bool {
        let pressed = down && !self.down;
        self.down = down;
        if !pressed {
            return false;
        }
        if self.first.is_some_and(|first| at.duration_since(first) <= DOUBLE_PRESS) {
            self.first = None;
            return true;
        }
        self.first = Some(at);
        false
    }
}

/// Watches `Esc` for as long as this task lasts.
fn watch_escape(app: AppHandle) {
    let mine = app.state::<PointerState>().watcher.fetch_add(1, Ordering::SeqCst) + 1;
    std::thread::spawn(move || {
        // A key already held when the task starts is not a press.
        let mut presses = DoublePress { down: escape_down(), first: None };
        loop {
            std::thread::sleep(KEY_POLL);
            let state = app.state::<PointerState>();
            if state.watcher.load(Ordering::SeqCst) != mine
                || !state.task_active.load(Ordering::SeqCst)
            {
                break;
            }
            let silent = state
                .last_status
                .lock()
                .is_ok_and(|at| at.is_some_and(|at| at.elapsed() > TASK_SILENCE));
            if silent {
                state.task_active.store(false, Ordering::SeqCst);
                hide(&app);
                break;
            }
            if presses.sample(escape_down(), Instant::now()) {
                if let Err(e) = app.emit(ABORT_EVENT, ()) {
                    eprintln!("pointer: {ABORT_EVENT}: {e}");
                }
            }
        }
    });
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

/// Shows where a computer task stands, and watches for `Esc` `Esc` while it runs.
#[tauri::command]
pub async fn pointer_status(app: AppHandle, payload: Value) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || status(&app, payload))
        .await
        .map_err(|e| e.to_string())?
        .inspect_err(|e| eprintln!("pointer: {e}"))
}

/// The status a window that was still loading may have missed.
#[tauri::command]
pub fn pointer_status_take(state: State<PointerState>) -> Option<Value> {
    state.pending_status.lock().ok()?.take()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_quick_presses_are_one_abort() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut presses = DoublePress::default();
        // Held keys are one press, and slow presses do not add up.
        for (down, ms, abort) in [
            (true, 0, false),
            (true, 100, false),
            (false, 200, false),
            (true, 900, false),
            (false, 950, false),
            (true, 1400, true),
            (false, 1450, false),
            (true, 1500, false),
        ] {
            assert_eq!(presses.sample(down, at(ms)), abort, "{ms}");
        }
    }
}
