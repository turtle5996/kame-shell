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
    notch: Mutex<Option<Value>>,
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
    if app.state::<PointerState>().notch.lock().is_ok_and(|n| n.is_some()) {
        return;
    }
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

/// Whether the AI may act on this computer, in a long task or a single action.
fn is_active(state: &str) -> bool {
    matches!(state, "running" | "confirming")
}

#[tauri::command]
pub fn pointer_notch_current(state: State<PointerState>) -> Option<Value> {
    state.notch.lock().ok()?.clone()
}

fn status(app: &AppHandle, payload: Value) -> Result<(), String> {
    let state = app.state::<PointerState>();
    // Listening can outlive a task. Keep it independent of the Escape watcher.
    if let Some(notch) = payload.get("notch") {
        *state.notch.lock().map_err(|e| e.to_string())? =
            (!notch.is_null()).then(|| notch.clone());
        if !notch.is_null() {
            window(app)?.show().map_err(|e| e.to_string())?;
        }
        app.emit_to(LABEL, "kame://pointer-notch", notch).map_err(|e| e.to_string())?;
        if notch.is_null() && !state.task_active.load(Ordering::SeqCst) {
            hide_after(app, state.generation.load(Ordering::SeqCst), IDLE);
        }
        return Ok(());
    }
    let task = payload["state"].as_str().unwrap_or_default().to_owned();
    let active = is_active(&task);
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

#[cfg(target_os = "linux")]
fn escape_down() -> bool {
    x11::escape_down()
}

#[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
fn escape_down() -> bool {
    false
}

/// Whether a key is down in the 256-bit map `XQueryKeymap` fills in.
#[cfg(any(target_os = "linux", test))]
fn key_in_map(keys: &[u8; 32], code: u8) -> bool {
    keys[usize::from(code / 8)] & (1 << (code % 8)) != 0
}

/// The keyboard as the X server knows it. libX11 is loaded when it is first needed,
/// so neither the build nor a system without X11 depends on it. Under Wayland only
/// keys pressed in XWayland windows are seen.
#[cfg(target_os = "linux")]
mod x11 {
    use std::{
        ffi::{c_char, c_int, c_uchar, c_ulong, c_void, CStr},
        mem::transmute,
        ptr::{null, NonNull},
        sync::{Mutex, OnceLock},
    };

    #[link(name = "dl")]
    extern "C" {
        fn dlopen(file: *const c_char, flags: c_int) -> *mut c_void;
        fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
    }
    const RTLD_NOW: c_int = 2;
    const XK_ESCAPE: c_ulong = 0xff1b;

    type OpenDisplay = unsafe extern "C" fn(*const c_char) -> *mut c_void;
    type KeysymToKeycode = unsafe extern "C" fn(*mut c_void, c_ulong) -> c_uchar;
    type QueryKeymap = unsafe extern "C" fn(*mut c_void, *mut c_char) -> c_int;

    struct Keyboard {
        display: NonNull<c_void>,
        query_keymap: QueryKeymap,
        escape: u8,
    }

    // SAFETY: the connection is this module's own, and only used under the mutex.
    unsafe impl Send for Keyboard {}

    fn symbol(library: NonNull<c_void>, name: &CStr) -> Result<NonNull<c_void>, String> {
        // SAFETY: the library is open, and the name ends with a NUL.
        NonNull::new(unsafe { dlsym(library.as_ptr(), name.as_ptr()) })
            .ok_or_else(|| format!("libX11 has no {name:?}"))
    }

    fn open() -> Result<Keyboard, String> {
        if std::env::var_os("DISPLAY").is_none_or(|display| display.is_empty()) {
            return Err("DISPLAY is not set".into());
        }
        // SAFETY: the name ends with a NUL.
        let library = NonNull::new(unsafe { dlopen(c"libX11.so.6".as_ptr(), RTLD_NOW) })
            .ok_or("libX11.so.6 cannot be loaded")?;
        let open_display = symbol(library, c"XOpenDisplay")?;
        let to_keycode = symbol(library, c"XKeysymToKeycode")?;
        let query_keymap = symbol(library, c"XQueryKeymap")?;
        // SAFETY: these are the types Xlib.h declares, and the library is never closed.
        unsafe {
            let open_display = transmute::<*mut c_void, OpenDisplay>(open_display.as_ptr());
            let to_keycode = transmute::<*mut c_void, KeysymToKeycode>(to_keycode.as_ptr());
            let query_keymap = transmute::<*mut c_void, QueryKeymap>(query_keymap.as_ptr());
            let display = NonNull::new(open_display(null())).ok_or("the X display cannot be opened")?;
            match to_keycode(display.as_ptr(), XK_ESCAPE) {
                0 => Err("the keyboard has no Esc".into()),
                escape => Ok(Keyboard { display, query_keymap, escape }),
            }
        }
    }

    pub fn escape_down() -> bool {
        /// Opened once, and kept for as long as the app runs.
        static KEYBOARD: OnceLock<Option<Mutex<Keyboard>>> = OnceLock::new();
        let keyboard = KEYBOARD.get_or_init(|| {
            open()
                .map(Mutex::new)
                .inspect_err(|e| eprintln!("pointer: Esc Esc is not available: {e}"))
                .ok()
        });
        let Some(Ok(keyboard)) = keyboard.as_ref().map(Mutex::lock) else { return false };
        let mut keys = [0u8; 32];
        // SAFETY: the display is open, and the buffer has the 32 bytes that are written.
        unsafe { (keyboard.query_keymap)(keyboard.display.as_ptr(), keys.as_mut_ptr().cast()) };
        super::key_in_map(&keys, keyboard.escape)
    }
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
                let _ = status(&app, serde_json::json!({"state": "idle"}));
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
    fn esc_is_watched_while_running_or_confirming() {
        assert!(is_active("running") && is_active("confirming"));
        assert!(!is_active("idle") && !is_active("aborted") && !is_active(""));
    }

    #[test]
    fn a_key_is_found_in_the_keymap() {
        let mut keys = [0; 32];
        // Esc is keycode 9 on a PC keyboard: the second bit of the second byte.
        keys[1] = 0b10;
        assert!(key_in_map(&keys, 9));
        assert!(!key_in_map(&keys, 8) && !key_in_map(&keys, 1) && !key_in_map(&keys, 255));
    }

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
