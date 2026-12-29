//! Floating voice overlay window + global shortcuts.

use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf, sync::Mutex};
use tauri::{
    AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, WebviewUrl,
    WebviewWindow, WebviewWindowBuilder, WindowEvent,
};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

const LABEL: &str = "overlay";
const PILL_BUST: (f64, f64) = (148.0, 64.0);
const EXPANDED_BUST: (f64, f64) = (340.0, 280.0);
const PILL_FULL: (f64, f64) = (150.0, 236.0);
const EXPANDED_FULL: (f64, f64) = (380.0, 340.0);
const DEFAULT_SCALE: f64 = 1.2;
const MIN_SCALE: f64 = 0.5;
const MAX_SCALE: f64 = 10.0;
pub const DEFAULT_SHORTCUT: &str = "Alt+.";
const EVENT: &str = "kame://overlay-visibility";
const CMD_EVENT: &str = "kame://overlay-cmd";

#[derive(Default)]
struct ShortcutState_(Mutex<Option<String>>);

/// The shortcut that mutes the microphone, while a call is on.
#[derive(Default)]
struct MicShortcutState(Mutex<Option<String>>);

/// The shortcut that starts or ends a live call from anywhere.
#[derive(Default)]
struct LiveCallShortcutState(Mutex<Option<String>>);

struct LayoutState {
    expanded: bool,
    scale: f64,
    full: bool,
}

impl Default for LayoutState {
    fn default() -> Self {
        Self { expanded: false, scale: DEFAULT_SCALE, full: true }
    }
}

#[derive(Default)]
struct LayoutState_(Mutex<LayoutState>);

/// Serializes overlay window creation and show/hide across async calls and shortcut events.
#[derive(Default)]
struct LifecycleLock(Mutex<()>);

fn clamp_scale(scale: f64) -> f64 {
    if scale.is_finite() { scale.clamp(MIN_SCALE, MAX_SCALE) } else { DEFAULT_SCALE }
}

fn layout_size(expanded: bool, scale: f64, full: bool) -> (f64, f64) {
    let (bw, bh) = match (expanded, full) {
        (false, false) => PILL_BUST,
        (true, false) => EXPANDED_BUST,
        (false, true) => PILL_FULL,
        (true, true) => EXPANDED_FULL,
    };
    let s = clamp_scale(scale);
    ((bw * s).round(), (bh * s).round())
}

#[derive(Serialize, Deserialize, Clone, Copy)]
struct SavedPos {
    x: i32,
    y: i32,
}

fn pos_file(app: &AppHandle) -> Option<PathBuf> {
    let dir = app.path().app_config_dir().ok()?;
    fs::create_dir_all(&dir).ok()?;
    Some(dir.join("overlay.json"))
}

fn load_pos(app: &AppHandle) -> Option<SavedPos> {
    serde_json::from_str(&fs::read_to_string(pos_file(app)?).ok()?).ok()
}

fn save_pos(app: &AppHandle, x: i32, y: i32) {
    if let Some(f) = pos_file(app) {
        if let Ok(s) = serde_json::to_string(&SavedPos { x, y }) {
            let _ = fs::write(f, s);
        }
    }
}

/// Clamp a window rect (physical px) into a bounds rect; pure for testing.
fn clamp(x: i32, y: i32, w: i32, h: i32, bx: i32, by: i32, bw: i32, bh: i32) -> (i32, i32) {
    let max_x = (bx + bw - w).max(bx);
    let max_y = (by + bh - h).max(by);
    (x.clamp(bx, max_x), y.clamp(by, max_y))
}

fn work_area(w: &WebviewWindow) -> Option<(i32, i32, i32, i32)> {
    let m = w.current_monitor().ok().flatten().or_else(|| w.primary_monitor().ok().flatten())?;
    let a = m.work_area();
    Some((a.position.x, a.position.y, a.size.width as i32, a.size.height as i32))
}

fn build(app: &AppHandle) -> Result<WebviewWindow, String> {
    let (lw, lh) = {
        let state = app.state::<LayoutState_>();
        let st = state.0.lock().map_err(|e| e.to_string())?;
        layout_size(st.expanded, st.scale, st.full)
    };
    let win = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("index.html?window=overlay".into()))
        .title("kame overlay")
        .inner_size(lw, lh)
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .visible_on_all_workspaces(true)
        .skip_taskbar(true)
        .resizable(false)
        .shadow(false)
        .disable_drag_drop_handler()
        .visible(false)
        .build()
        .map_err(|e| e.to_string())?;
    if let Some(p) = load_pos(app) {
        let _ = win.set_position(PhysicalPosition::new(p.x, p.y));
        if let Some((bx, by, bw, bh)) = work_area(&win) {
            if let Ok(sz) = win.outer_size() {
                let (x, y) = clamp(p.x, p.y, sz.width as i32, sz.height as i32, bx, by, bw, bh);
                let _ = win.set_position(PhysicalPosition::new(x, y));
            }
        }
    }
    let handle = app.clone();
    win.on_window_event(move |ev| {
        if let WindowEvent::Moved(p) = ev {
            save_pos(&handle, p.x, p.y);
        }
    });
    Ok(win)
}

fn get_or_create(app: &AppHandle) -> Result<WebviewWindow, String> {
    match app.get_webview_window(LABEL) {
        Some(w) => Ok(w),
        None => build(app),
    }
}

fn emit(app: &AppHandle, visible: bool) {
    let _ = app.emit(EVENT, serde_json::json!({ "visible": visible }));
}

fn set_visible(app: &AppHandle, visible: bool) -> Result<(), String> {
    let lock = app.state::<LifecycleLock>();
    let _guard = lock.0.lock().map_err(|e| e.to_string())?;
    set_visible_locked(app, visible)
}

fn set_visible_locked(app: &AppHandle, visible: bool) -> Result<(), String> {
    if visible {
        let w = get_or_create(app)?;
        w.show().map_err(|e| e.to_string())?;
        let _ = w.set_focus();
    } else if let Some(w) = app.get_webview_window(LABEL) {
        w.hide().map_err(|e| e.to_string())?;
    }
    emit(app, visible);
    Ok(())
}

fn is_visible(app: &AppHandle) -> bool {
    app.get_webview_window(LABEL).and_then(|w| w.is_visible().ok()).unwrap_or(false)
}

fn toggle(app: &AppHandle) -> Result<bool, String> {
    let lock = app.state::<LifecycleLock>();
    let _guard = lock.0.lock().map_err(|e| e.to_string())?;
    let next = !is_visible(app);
    set_visible_locked(app, next)?;
    Ok(next)
}

/// Building a WebView2 window synchronously on the main/event-loop thread deadlocks on Windows.
fn toggle_in_background(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if let Err(e) = toggle(&app) {
            eprintln!("overlay: {e}");
        }
    });
}

/// The main window holds the call; it obeys this like the overlay's mute button.
fn toggle_mic(app: &AppHandle) {
    let _ = app.emit(CMD_EVENT, serde_json::json!({ "type": "toggle_mute" }));
}

/// The main window holds the call; it starts or ends the call on press.
fn toggle_live_call(app: &AppHandle) {
    let _ = app.emit(CMD_EVENT, serde_json::json!({ "type": "toggle_call" }));
}

fn register(app: &AppHandle, spec: &str, on_press: fn(&AppHandle)) -> Result<(), String> {
    let sc: Shortcut = spec
        .parse()
        .map_err(|e| format!("잘못된 단축키 / Invalid shortcut '{spec}': {e}"))?;
    let gs = app.global_shortcut();
    if gs.is_registered(sc) {
        return Err(format!("이미 사용 중인 단축키 / Shortcut already in use: {spec}"));
    }
    gs.on_shortcut(sc, move |app, _, ev| {
        if ev.state == ShortcutState::Pressed {
            on_press(app);
        }
    })
    .map_err(|e| format!("단축키 등록 실패 / Failed to register '{spec}': {e}"))
}

/// Called from `run()` setup: registers the default shortcut; the overlay window is created on first show.
pub fn setup(app: &AppHandle) {
    app.manage(ShortcutState_::default());
    app.manage(MicShortcutState::default());
    app.manage(LiveCallShortcutState::default());
    app.manage(LayoutState_::default());
    app.manage(LifecycleLock::default());
    match register(app, DEFAULT_SHORTCUT, toggle_in_background) {
        Ok(()) => *app.state::<ShortcutState_>().0.lock().unwrap() = Some(DEFAULT_SHORTCUT.into()),
        Err(e) => eprintln!("overlay: {e}"),
    }
}

#[tauri::command]
pub async fn overlay_toggle(app: AppHandle) -> Result<bool, String> {
    // Must not run synchronously on the main thread: WebviewWindowBuilder::build() deadlocks WebView2 on Windows.
    tauri::async_runtime::spawn_blocking(move || toggle(&app))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn overlay_show(app: AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || set_visible(&app, true))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn overlay_hide(app: AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || set_visible(&app, false))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn overlay_is_visible(app: AppHandle) -> bool {
    is_visible(&app)
}

fn apply_layout(app: &AppHandle, expanded: bool, scale: Option<f64>, framing: Option<&str>) -> Result<(), String> {
    let (lw, lh) = {
        let state = app.state::<LayoutState_>();
        let mut st = state.0.lock().map_err(|e| e.to_string())?;
        st.expanded = expanded;
        if let Some(s) = scale {
            st.scale = clamp_scale(s);
        }
        if let Some(f) = framing {
            st.full = f == "full";
        }
        layout_size(st.expanded, st.scale, st.full)
    };
    let Some(w) = app.get_webview_window(LABEL) else {
        return Ok(());
    };
    w.set_size(LogicalSize::new(lw, lh)).map_err(|e| e.to_string())?;
    if let (Some((bx, by, bw, bh)), Ok(pos)) = (work_area(&w), w.outer_position()) {
        let sf = w.scale_factor().unwrap_or(1.0);
        let (pw, ph) = ((lw * sf).round() as i32, (lh * sf).round() as i32);
        let (x, y) = clamp(pos.x, pos.y, pw, ph, bx, by, bw, bh);
        if (x, y) != (pos.x, pos.y) {
            w.set_position(PhysicalPosition::new(x, y)).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// Converts global cursor coordinates to overlay-local CSS pixels; pure for testing.
fn cursor_in_window(cursor: (f64, f64), cursor_scale: f64, win_pos: (i32, i32), win_scale: f64) -> (f64, f64) {
    (
        cursor.0 / cursor_scale - f64::from(win_pos.0) / win_scale,
        cursor.1 / cursor_scale - f64::from(win_pos.1) / win_scale,
    )
}

/// Where the pointer is in the overlay, in CSS pixels, even while the overlay lets clicks through.
#[tauri::command]
pub fn overlay_cursor(app: AppHandle) -> Result<(f64, f64), String> {
    let win = app.get_webview_window(LABEL).ok_or("no overlay")?;
    let scale = win.scale_factor().map_err(|e| e.to_string())?;
    let cursor = app.cursor_position().map_err(|e| e.to_string())?;
    let at = win.inner_position().map_err(|e| e.to_string())?;
    // macOS gives the pointer in pixels of the primary display, not of the window's.
    let cursor_scale = if cfg!(target_os = "macos") {
        app.primary_monitor().map_err(|e| e.to_string())?.map_or(scale, |m| m.scale_factor())
    } else {
        scale
    };
    Ok(cursor_in_window((cursor.x, cursor.y), cursor_scale, (at.x, at.y), scale))
}

/// Lets clicks go to whatever is behind the overlay.
#[tauri::command]
pub fn overlay_click_through(app: AppHandle, through: bool) -> Result<(), String> {
    let win = app.get_webview_window(LABEL).ok_or("no overlay")?;
    win.set_ignore_cursor_events(through).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn overlay_set_expanded(app: AppHandle, expanded: bool) -> Result<(), String> {
    apply_layout(&app, expanded, None, None)
}

#[tauri::command]
pub fn overlay_set_layout(
    app: AppHandle,
    expanded: bool,
    scale: Option<f64>,
    framing: Option<String>,
) -> Result<(), String> {
    apply_layout(&app, expanded, scale, framing.as_deref())
}

#[tauri::command]
pub fn overlay_set_shortcut(app: AppHandle, shortcut: String, enabled: bool) -> Result<(), String> {
    replace_shortcut(&app, &app.state::<ShortcutState_>().0, &shortcut, enabled, toggle_in_background)
}

#[tauri::command]
pub fn mic_set_shortcut(app: AppHandle, shortcut: String, enabled: bool) -> Result<(), String> {
    replace_shortcut(&app, &app.state::<MicShortcutState>().0, &shortcut, enabled, toggle_mic)
}

#[tauri::command]
pub fn live_call_set_shortcut(app: AppHandle, shortcut: String, enabled: bool) -> Result<(), String> {
    replace_shortcut(
        &app,
        &app.state::<LiveCallShortcutState>().0,
        &shortcut,
        enabled,
        toggle_live_call,
    )
}

fn replace_shortcut(
    app: &AppHandle,
    current: &Mutex<Option<String>>,
    shortcut: &str,
    enabled: bool,
    on_press: fn(&AppHandle),
) -> Result<(), String> {
    let mut cur = current.lock().map_err(|e| e.to_string())?;
    let prev = cur.take();
    if let Some(p) = &prev {
        if let Ok(sc) = p.parse::<Shortcut>() {
            let _ = app.global_shortcut().unregister(sc);
        }
    }
    let s = shortcut.trim();
    if !enabled || s.is_empty() {
        return Ok(());
    }
    match register(app, s, on_press) {
        Ok(()) => {
            *cur = Some(s.to_string());
            Ok(())
        }
        Err(e) => {
            // Restore the previous shortcut so the user isn't left without one.
            if let Some(p) = prev {
                if register(app, &p, on_press).is_ok() {
                    *cur = Some(p);
                }
            }
            Err(e)
        }
    }
}

#[tauri::command]
pub fn overlay_show_main(app: AppHandle) -> Result<(), String> {
    let w = app.get_webview_window("main").ok_or("main window not found")?;
    w.show().map_err(|e| e.to_string())?;
    let _ = w.unminimize();
    w.set_focus().map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp_keeps_inside() {
        assert_eq!(clamp(1900, 1000, 340, 280, 0, 0, 1920, 1080), (1580, 800));
        assert_eq!(clamp(-50, -5, 148, 64, 0, 25, 1920, 1055), (0, 25));
        assert_eq!(clamp(10, 10, 148, 64, 0, 0, 1920, 1080), (10, 10));
    }

    #[test]
    fn default_shortcut_parses() {
        assert!(DEFAULT_SHORTCUT.parse::<Shortcut>().is_ok());
        // DEFAULT_MIC_SHORTCUT and DEFAULT_LIVE_CALL_SHORTCUT of overlayProtocol.ts.
        assert!("Alt+M".parse::<Shortcut>().is_ok());
        assert!("Alt+L".parse::<Shortcut>().is_ok());
        assert!("Bogus+".parse::<Shortcut>().is_err());
    }

    #[test]
    fn layout_size_scales_and_clamps() {
        assert_eq!(layout_size(false, 1.0, false), (148.0, 64.0));
        assert_eq!(layout_size(false, 2.0, false), (296.0, 128.0));
        assert_eq!(layout_size(false, 1.0, true), (150.0, 236.0));
        assert_eq!(layout_size(true, 1.0, true), (380.0, 340.0));
        assert_eq!(layout_size(false, 15.0, false), (1480.0, 640.0));
        assert_eq!(layout_size(false, 0.1, false), (74.0, 32.0));
    }

    #[test]
    fn cursor_in_window_converts_scales_and_monitors() {
        // Retina single display (2x): window at logical (100, 200), cursor at logical (150, 260)
        assert_eq!(cursor_in_window((300.0, 520.0), 2.0, (200, 400), 2.0), (50.0, 60.0));
        // macOS mixed DPI: overlay on 1x external monitor at (-500, 100), primary is 2x Retina
        assert_eq!(cursor_in_window((-900.0, 300.0), 2.0, (-500, 100), 1.0), (50.0, 50.0));
        // Windows 150% DPI: both cursor and window position in physical px
        assert_eq!(cursor_in_window((450.0, 300.0), 1.5, (300, 150), 1.5), (100.0, 100.0));
    }
}
