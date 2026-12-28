//! Uses the Win32 API directly. Windows needs no permission for this, but keeps
//! programs away from the lock screen, UAC prompts and programs that run as
//! administrator.
//!
//! Positions are physical pixels, whatever the scaling of the display.

use super::ComputerUseDriver;
use crate::{NodeError, Result};
use async_trait::async_trait;
use base64::{prelude::BASE64_STANDARD, Engine};
use kame_protocol::{Screenshot, WindowInfo};
use std::{ffi::c_void, mem::size_of, path::Path, ptr::null_mut, sync::Mutex, time::Duration};
use windows_sys::{
    core::{BOOL, GUID, PWSTR},
    Win32::{
        Foundation::{CloseHandle, HANDLE, HWND, LPARAM, POINT, RECT},
        Graphics::{
            Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS},
            Gdi::{
                CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC,
                ReleaseDC, SelectObject, SetBrushOrgEx, SetStretchBltMode, StretchBlt, CAPTUREBLT,
                HALFTONE, SRCCOPY,
            },
            GdiPlus::{
                EncoderParameter, EncoderParameters, GdipCreateBitmapFromHBITMAP,
                GdipDisposeImage, GdipSaveImageToFile, GdiplusShutdown, GdiplusStartup,
                GdiplusStartupInput,
            },
        },
        Security::{
            GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TokenIntegrityLevel,
            TOKEN_MANDATORY_LABEL, TOKEN_QUERY,
        },
        System::{
            StationsAndDesktops::{CloseDesktop, OpenInputDesktop, DESKTOP_READOBJECTS},
            Threading::{
                GetCurrentProcess, OpenProcess, OpenProcessToken, QueryFullProcessImageNameW,
                PROCESS_QUERY_LIMITED_INFORMATION,
            },
        },
        UI::{
            HiDpi::{SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2},
            Input::KeyboardAndMouse::*,
            WindowsAndMessaging::{
                EnumWindows, GetForegroundWindow, GetSystemMetrics, GetWindowTextW,
                GetWindowThreadProcessId, IsIconic, IsWindowVisible, SetCursorPos, WindowFromPoint,
                SM_CXSCREEN, SM_CYSCREEN, SM_SWAPBUTTON,
            },
        },
    },
};

/// Cap the longest edge sent to vision models to cut upload and token latency.
const MAX_SCREENSHOT_EDGE: i32 = 1280;
const JPEG_QUALITY: u32 = 75;
const LIVE_JPEG_QUALITY: u32 = 65;
const JPEG_ENCODER: GUID = GUID::from_u128(0x557cf401_1a04_11d3_9a73_0000f81ef32e);
const ENCODER_QUALITY: GUID = GUID::from_u128(0x1d5be4b5_fa4a_452d_9cdd_5db35105e7eb);
const ENCODER_VALUE_LONG: u32 = 4;
/// Lets the window below the pointer notice it before the click.
const HOVER_DELAY: Duration = Duration::from_millis(20);
/// Programs lose text that arrives faster than they read it.
const TYPING_DELAY: Duration = Duration::from_millis(5);
const CHARS_AT_ONCE: usize = 16;
/// A notch of the wheel is 120, which scrolls three lines by default.
const WHEEL_LINE: i32 = 40;

pub struct WindowsDriver;

#[async_trait]
impl ComputerUseDriver for WindowsDriver {
    async fn screenshot(&self) -> Result<Screenshot> {
        on_desktop(screenshot).await
    }

    async fn open(&self, target: &str) -> Result<()> {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        // The target goes through the environment, so it is never read as a script.
        let status = tokio::process::Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command"])
            .arg("$ErrorActionPreference = 'Stop'; Start-Process -FilePath $env:KAME_OPEN_TARGET")
            .env("KAME_OPEN_TARGET", target)
            .creation_flags(CREATE_NO_WINDOW)
            .kill_on_drop(true)
            .status();
        let status = tokio::time::timeout(Duration::from_secs(15), status)
            .await
            .map_err(|_| NodeError::ComputerUse("Windows did not respond in time".into()))??;
        if !status.success() {
            return Err(NodeError::ComputerUse(format!("cannot open `{target}`")));
        }
        Ok(())
    }

    async fn list_windows(&self) -> Result<Vec<WindowInfo>> {
        on_desktop(|| Ok(windows())).await
    }

    async fn click(&self, x: i32, y: i32) -> Result<()> {
        on_desktop(move || click(x, y, false, 1)).await
    }

    async fn double_click(&self, x: i32, y: i32) -> Result<()> {
        on_desktop(move || click(x, y, false, 2)).await
    }

    async fn right_click(&self, x: i32, y: i32) -> Result<()> {
        on_desktop(move || click(x, y, true, 1)).await
    }

    async fn scroll(&self, x: i32, y: i32, delta_x: i32, delta_y: i32) -> Result<()> {
        on_desktop(move || scroll(x, y, delta_x, delta_y)).await
    }

    async fn type_text(&self, text: &str) -> Result<()> {
        if text.chars().any(char::is_control) {
            return Err(NodeError::Invalid(
                "type_text does not accept control characters; press Return or Tab with a hotkey"
                    .into(),
            ));
        }
        let text = text.to_owned();
        on_desktop(move || type_text(&text)).await
    }

    async fn hotkey(&self, keys: &[String]) -> Result<()> {
        let keys = chord(keys)?;
        on_desktop(move || {
            refuse_elevated(unsafe { GetForegroundWindow() })?;
            press(&keys)
        })
        .await
    }
}

/// Runs one action at a time, on a thread that sees real pixels.
async fn on_desktop<T: Send + 'static>(
    action: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    static DESKTOP: Mutex<()> = Mutex::new(());
    let task = tokio::task::spawn_blocking(move || {
        let _one = DESKTOP.lock().unwrap_or_else(|e| e.into_inner());
        // The lock screen and UAC prompts are on a desktop that cannot be opened.
        let desktop = unsafe { OpenInputDesktop(0, 0, DESKTOP_READOBJECTS) };
        if desktop.is_null() {
            return Err(NodeError::ComputerUse(
                "the desktop is not available: the PC is locked or shows a UAC prompt".into(),
            ));
        }
        let before = unsafe {
            CloseDesktop(desktop);
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)
        };
        let result = action();
        unsafe { SetThreadDpiAwarenessContext(before) };
        result
    });
    task.await.map_err(|e| NodeError::ComputerUse(format!("the action crashed: {e}")))?
}

fn failed(what: &str) -> NodeError {
    NodeError::ComputerUse(format!("{what} failed: {}", std::io::Error::last_os_error()))
}

// ---- screenshot ----

pub(super) async fn live_frame(max_height: u32) -> Result<Screenshot> {
    let max_height = i32::try_from(max_height).unwrap_or(i32::MAX);
    on_desktop(move || {
        capture(|width, height| fit_height(width, height, max_height), LIVE_JPEG_QUALITY)
    })
    .await
}

fn screenshot() -> Result<Screenshot> {
    capture(fit, JPEG_QUALITY)
}

/// The main display as a JPEG of the size `size` gives for that of the screen.
fn capture(size: impl FnOnce(i32, i32) -> (i32, i32), quality: u32) -> Result<Screenshot> {
    let (screen_w, screen_h) =
        unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    if screen_w <= 0 || screen_h <= 0 {
        return Err(NodeError::ComputerUse("there is no display".into()));
    }
    let (width, height) = size(screen_w, screen_h);
    let dir = tempfile::Builder::new().prefix("kame-screen-").tempdir()?;
    let path = dir.path().join("screen.jpg");
    unsafe {
        let screen = GetDC(null_mut());
        if screen.is_null() {
            return Err(failed("opening the screen"));
        }
        let memory = CreateCompatibleDC(screen);
        let bitmap = CreateCompatibleBitmap(screen, width, height);
        let old = SelectObject(memory, bitmap);
        SetStretchBltMode(memory, HALFTONE);
        SetBrushOrgEx(memory, 0, 0, null_mut());
        let copied = StretchBlt(
            memory, 0, 0, width, height, screen, 0, 0, screen_w, screen_h, SRCCOPY | CAPTUREBLT,
        );
        let copied = if copied == 0 { Err(failed("the screenshot")) } else { Ok(()) };
        // GDI+ cannot read a bitmap that is still selected.
        SelectObject(memory, old);
        let saved = copied.and_then(|()| save_jpeg(bitmap, &path, quality));
        DeleteObject(bitmap);
        DeleteDC(memory);
        ReleaseDC(null_mut(), screen);
        saved?;
    }
    Ok(Screenshot {
        mime_type: "image/jpeg".into(),
        data_base64: BASE64_STANDARD.encode(std::fs::read(&path)?),
        width: width as u32,
        height: height as u32,
        scale: f64::from(width) / f64::from(screen_w),
    })
}

/// The size of the image for a screen of this size.
fn fit(width: i32, height: i32) -> (i32, i32) {
    let edge = width.max(height);
    if edge <= MAX_SCREENSHOT_EDGE {
        return (width, height);
    }
    let scaled = |side: i32| ((side * MAX_SCREENSHOT_EDGE + edge / 2) / edge).max(1);
    (scaled(width), scaled(height))
}

/// The size of a shared frame, which is limited by its height alone.
fn fit_height(width: i32, height: i32, max_height: i32) -> (i32, i32) {
    if height <= max_height {
        return (width, height);
    }
    let scaled = (i64::from(width) * i64::from(max_height) + i64::from(height) / 2)
        / i64::from(height);
    (scaled.max(1) as i32, max_height)
}

/// # Safety
/// `bitmap` must be a valid bitmap that is not selected into a device context.
unsafe fn save_jpeg(bitmap: *mut c_void, path: &Path, mut quality: u32) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let check = |status: i32| match status {
        0 => Ok(()),
        _ => Err(NodeError::ComputerUse(format!("saving the screenshot failed (GDI+ {status})"))),
    };
    let input = GdiplusStartupInput { GdiplusVersion: 1, ..std::mem::zeroed() };
    let mut token = 0;
    check(GdiplusStartup(&mut token, &input, null_mut()))?;
    let mut image = null_mut();
    let mut saved = check(GdipCreateBitmapFromHBITMAP(bitmap, null_mut(), &mut image));
    if saved.is_ok() {
        let options = EncoderParameters {
            Count: 1,
            Parameter: [EncoderParameter {
                Guid: ENCODER_QUALITY,
                NumberOfValues: 1,
                Type: ENCODER_VALUE_LONG,
                Value: (&raw mut quality).cast(),
            }],
        };
        saved = check(GdipSaveImageToFile(image.cast(), path.as_ptr(), &JPEG_ENCODER, &options));
        GdipDisposeImage(image.cast());
    }
    GdiplusShutdown(token);
    saved
}

// ---- windows ----

fn windows() -> Vec<WindowInfo> {
    unsafe extern "system" fn add(window: HWND, found: LPARAM) -> BOOL {
        (*(found as *mut Vec<HWND>)).push(window);
        1
    }
    let mut found: Vec<HWND> = Vec::new();
    unsafe { EnumWindows(Some(add), &raw mut found as LPARAM) };
    found.into_iter().filter_map(describe).collect()
}

/// `None` for what the user does not see as a window.
fn describe(window: HWND) -> Option<WindowInfo> {
    unsafe {
        if IsWindowVisible(window) == 0 || IsIconic(window) != 0 {
            return None;
        }
        // Suspended store apps and windows on other virtual desktops.
        let mut cloaked = 0u32;
        let size = size_of::<u32>() as u32;
        DwmGetWindowAttribute(window, DWMWA_CLOAKED as u32, (&raw mut cloaked).cast(), size);
        let mut title = [0u16; 512];
        let length = GetWindowTextW(window, title.as_mut_ptr(), title.len() as i32);
        if cloaked != 0 || length <= 0 {
            return None;
        }
        // Without the invisible border that `GetWindowRect` includes.
        let mut area = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        let size = size_of::<RECT>() as u32;
        let bounds = DWMWA_EXTENDED_FRAME_BOUNDS as u32;
        if DwmGetWindowAttribute(window, bounds, (&raw mut area).cast(), size) != 0 {
            return None;
        }
        let (width, height) = (area.right - area.left, area.bottom - area.top);
        (width > 0 && height > 0).then(|| WindowInfo {
            app: program(window).unwrap_or_default(),
            title: String::from_utf16_lossy(&title[..length as usize]),
            x: area.left,
            y: area.top,
            width,
            height,
        })
    }
}

/// Closes the handle when it is dropped.
struct Owned(HANDLE);

impl Drop for Owned {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

fn process_of(window: HWND) -> Option<Owned> {
    let mut id = 0;
    unsafe {
        GetWindowThreadProcessId(window, &mut id);
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id);
        (!process.is_null()).then_some(Owned(process))
    }
}

/// The name of the program a window belongs to, without `.exe`.
fn program(window: HWND) -> Option<String> {
    let process = process_of(window)?;
    let mut path = [0u16; 1024];
    let mut length = path.len() as u32;
    let name: PWSTR = path.as_mut_ptr();
    if unsafe { QueryFullProcessImageNameW(process.0, 0, name, &mut length) } == 0 {
        return None;
    }
    let path = String::from_utf16_lossy(&path[..length as usize]);
    Some(Path::new(&path).file_stem()?.to_string_lossy().into_owned())
}

/// How much Windows trusts a process; input only goes to the same level or below.
fn integrity(process: HANDLE) -> Option<u32> {
    unsafe {
        let mut token = null_mut();
        if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        let token = Owned(token);
        // Aligned for the struct at its start, which points into the rest.
        let mut buffer = [0u64; 16];
        let (size, mut used) = (size_of_val(&buffer) as u32, 0);
        let into = buffer.as_mut_ptr().cast();
        if GetTokenInformation(token.0, TokenIntegrityLevel, into, size, &mut used) == 0 {
            return None;
        }
        let sid = (*buffer.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()).Label.Sid;
        let last = (*GetSidSubAuthorityCount(sid)).checked_sub(1)?;
        Some(*GetSidSubAuthority(sid, last.into()))
    }
}

/// Windows drops input for such programs without telling, so it is told here.
fn refuse_elevated(window: HWND) -> Result<()> {
    let theirs = process_of(window).and_then(|process| integrity(process.0));
    let ours = integrity(unsafe { GetCurrentProcess() });
    if let (Some(theirs), Some(ours)) = (theirs, ours) {
        if theirs > ours {
            return Err(NodeError::ComputerUse(format!(
                "{} runs as administrator, so Windows does not let kame-shell control it",
                program(window).unwrap_or_else(|| "this program".into())
            )));
        }
    }
    Ok(())
}

// ---- input ----

/// Puts the pointer over what is to be clicked or scrolled.
fn hover(x: i32, y: i32) -> Result<()> {
    refuse_elevated(unsafe { WindowFromPoint(POINT { x, y }) })?;
    if unsafe { SetCursorPos(x, y) } == 0 {
        return Err(failed("moving the pointer"));
    }
    std::thread::sleep(HOVER_DELAY);
    Ok(())
}

fn mouse(flags: MOUSE_EVENT_FLAGS, data: i32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: data as u32,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn click(x: i32, y: i32, right: bool, times: usize) -> Result<()> {
    hover(x, y)?;
    // Left-handed users swap the buttons, which applies to this input, too.
    let (down, up) = if right != (unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0) {
        (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP)
    } else {
        (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP)
    };
    send(&[mouse(down, 0), mouse(up, 0)].repeat(times))
}

fn scroll(x: i32, y: i32, delta_x: i32, delta_y: i32) -> Result<()> {
    hover(x, y)?;
    for (flags, delta) in [(MOUSEEVENTF_WHEEL, delta_y), (MOUSEEVENTF_HWHEEL, delta_x)] {
        if delta != 0 {
            send(&[mouse(flags, delta.saturating_mul(WHEEL_LINE))])?;
        }
    }
    Ok(())
}

/// As characters rather than keys, so neither the keyboard layout nor the Korean
/// input method changes them, and the clipboard is left alone.
fn type_text(text: &str) -> Result<()> {
    let chars: Vec<char> = text.chars().collect();
    for part in chars.chunks(CHARS_AT_ONCE) {
        // The focus can move while typing.
        refuse_elevated(unsafe { GetForegroundWindow() })?;
        let mut inputs = Vec::new();
        for char in part {
            for unit in char.encode_utf16(&mut [0; 2]) {
                inputs.push(key(0, *unit, KEYEVENTF_UNICODE));
                inputs.push(key(0, *unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
            }
        }
        send(&inputs)?;
        std::thread::sleep(TYPING_DELAY);
    }
    Ok(())
}

fn key(vk: VIRTUAL_KEY, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 } },
    }
}

/// Presses the keys in order and releases them in reverse.
fn press(keys: &[VIRTUAL_KEY]) -> Result<()> {
    let event = |vk: VIRTUAL_KEY, flags| {
        let scan = unsafe { MapVirtualKeyW(vk.into(), MAPVK_VK_TO_VSC) } as u16;
        let extended = if is_extended(vk) { KEYEVENTF_EXTENDEDKEY } else { 0 };
        key(vk, scan, flags | extended)
    };
    let up: Vec<INPUT> = keys.iter().rev().map(|vk| event(*vk, KEYEVENTF_KEYUP)).collect();
    let mut all: Vec<INPUT> = keys.iter().map(|vk| event(*vk, 0)).collect();
    all.extend_from_slice(&up);
    send(&all).inspect_err(|_| {
        // No key may stay down.
        let _ = send(&up);
    })
}

fn send(inputs: &[INPUT]) -> Result<()> {
    let count = inputs.len() as u32;
    let sent = unsafe { SendInput(count, inputs.as_ptr(), size_of::<INPUT>() as i32) };
    if sent != count {
        return Err(failed("sending input"));
    }
    Ok(())
}

/// The virtual keys of a hotkey, modifiers first.
fn chord(keys: &[String]) -> Result<Vec<VIRTUAL_KEY>> {
    let mut modifiers = Vec::new();
    let mut add = |modifier| {
        if !modifiers.contains(&modifier) {
            modifiers.push(modifier);
        }
    };
    let mut main = None;
    for name in keys {
        let name = name.to_ascii_lowercase();
        match name.as_str() {
            "win" | "windows" | "super" | "cmd" | "command" | "meta" => add(VK_LWIN),
            "shift" => add(VK_SHIFT),
            "alt" | "option" => add(VK_MENU),
            "ctrl" | "control" => add(VK_CONTROL),
            _ => {
                let vk = match key_code(&name) {
                    Some(vk) => vk,
                    None if name.len() == 1 && name.as_bytes()[0].is_ascii_graphic() => {
                        // The key in the low byte, and whether it needs Shift (1) above.
                        let found = unsafe { VkKeyScanW(name.as_bytes()[0].into()) };
                        if found == -1 {
                            return Err(NodeError::Invalid(format!("no key types {name}")));
                        }
                        if found & 0x100 != 0 {
                            add(VK_SHIFT);
                        }
                        found as u16 & 0xff
                    }
                    None => return Err(NodeError::Invalid(format!("unknown key: {name}"))),
                };
                if main.replace(vk).is_some() {
                    return Err(NodeError::Invalid("a hotkey has only one main key".into()));
                }
            }
        }
    }
    let main = main.ok_or_else(|| NodeError::Invalid("a hotkey needs a main key".into()))?;
    modifiers.push(main);
    Ok(modifiers)
}

fn key_code(name: &str) -> Option<VIRTUAL_KEY> {
    Some(match name {
        "enter" | "return" => VK_RETURN,
        "tab" => VK_TAB,
        "space" => VK_SPACE,
        "backspace" => VK_BACK,
        "esc" | "escape" => VK_ESCAPE,
        "delete" => VK_DELETE,
        "home" => VK_HOME,
        "end" => VK_END,
        "pageup" => VK_PRIOR,
        "pagedown" => VK_NEXT,
        "left" => VK_LEFT,
        "right" => VK_RIGHT,
        "down" => VK_DOWN,
        "up" => VK_UP,
        _ => {
            let number: u16 = name.strip_prefix('f')?.parse().ok()?;
            return (1..=12).contains(&number).then(|| VK_F1 + number - 1);
        }
    })
}

/// Keys that share their scan code with one on the number pad.
fn is_extended(vk: VIRTUAL_KEY) -> bool {
    [
        VK_LWIN, VK_DELETE, VK_HOME, VK_END, VK_PRIOR, VK_NEXT, VK_LEFT, VK_RIGHT, VK_UP, VK_DOWN,
    ]
    .contains(&vk)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotkeys_are_modifiers_plus_one_key() {
        let chord = |keys: &[&str]| chord(&keys.iter().map(|k| k.to_string()).collect::<Vec<_>>());
        assert_eq!(chord(&["T", "Ctrl", "shift"]).unwrap(), [VK_CONTROL, VK_SHIFT, VK_T]);
        assert_eq!(chord(&["enter"]).unwrap(), [VK_RETURN]);
        assert_eq!(chord(&["win", "f12"]).unwrap(), [VK_LWIN, VK_F12]);
        for keys in [&[][..], &["ctrl"], &["a", "b"], &["ctrl", "nope"], &["é"], &["f13"]] {
            assert!(matches!(chord(keys), Err(NodeError::Invalid(_))), "{keys:?}");
        }
    }

    #[test]
    fn images_fit_the_longest_edge() {
        assert_eq!(fit(2560, 1440), (1280, 720));
        assert_eq!(fit(1440, 2560), (720, 1280));
        assert_eq!(fit(1024, 768), (1024, 768));
        assert_eq!(fit_height(2560, 1440, 480), (853, 480));
        assert_eq!(fit_height(640, 400, 480), (640, 400));
    }

    #[tokio::test]
    async fn control_characters_are_not_typed() {
        for text in ["line\nbreak", "\t", "\u{1b}"] {
            let typed = WindowsDriver.type_text(text).await;
            assert!(matches!(typed, Err(NodeError::Invalid(_))), "{text:?}");
        }
    }

    #[test]
    fn the_own_integrity_is_known() {
        assert!(integrity(unsafe { GetCurrentProcess() }).is_some());
    }

    /// Needs a desktop: `cargo test -p kame-node -- --ignored`.
    #[tokio::test]
    #[ignore = "reads the real desktop"]
    async fn reads_the_real_desktop() {
        let shot = WindowsDriver.screenshot().await.unwrap();
        let jpeg = BASE64_STANDARD.decode(&shot.data_base64).unwrap();
        assert!(jpeg.starts_with(&[0xff, 0xd8]));
        println!("{}x{} @{} {} bytes", shot.width, shot.height, shot.scale, jpeg.len());
        println!("{} windows", WindowsDriver.list_windows().await.unwrap().len());
    }
}
