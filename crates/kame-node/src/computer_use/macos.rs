//! Uses the system's own `osascript` and `screencapture`, and CoreGraphics for
//! the mouse (see [`mouse`]). macOS asks the user to allow Accessibility, Automation and Screen Recording for the host program.

mod mouse;

use super::ComputerUseDriver;
use crate::{NodeError, Result};
use async_trait::async_trait;
use base64::{prelude::BASE64_STANDARD, Engine};
use kame_protocol::{Screenshot, WindowInfo};
use std::{process::Stdio, time::Duration};
use tokio::{
    io::AsyncWriteExt,
    process::Command,
    sync::Mutex,
};

const MAX_SCREENSHOT_BYTES: u64 = 32 * 1024 * 1024;
/// Cap the longest edge sent to vision models to cut upload and token latency.
const MAX_SCREENSHOT_EDGE: u32 = 1280;
const JPEG_QUALITY: &str = "75";
const LIVE_JPEG_QUALITY: &str = "65";
/// Long enough to answer a permission prompt that appears on first use.
const TIMEOUT: Duration = Duration::from_secs(30);
/// Programs read the clipboard shortly after they receive the shortcut.
const PASTE_DELAY: Duration = Duration::from_millis(50);

const LIST_WINDOWS: &str = r#"
const events = Application("System Events");
if (!events.uiElementsEnabled()) {
    throw new Error("Accessibility permission is required (System Settings > Privacy & Security)");
}
const windows = [];
for (const process of events.processes.whose({ visible: true })()) {
    try {
        const app = process.name();
        for (const window of process.windows()) {
            try {
                const [x, y] = window.position();
                const [width, height] = window.size();
                windows.push({ app, title: window.title() || "", x, y, width, height });
            } catch (error) {} // closed meanwhile
        }
    } catch (error) {} // quit meanwhile
}
JSON.stringify(windows);
"#;

const MAIN_DISPLAY_SCALE: &str =
    r#"ObjC.import("AppKit"); $.NSScreen.screens.objectAtIndex(0).backingScaleFactor"#;

pub struct MacDriver;

#[async_trait]
impl ComputerUseDriver for MacDriver {
    async fn screenshot(&self) -> Result<Screenshot> {
        capture(None).await.map(|(screenshot, _)| screenshot)
    }

    async fn find_text(&self, target: &str) -> Result<(Screenshot, Vec<[i32; 2]>)> {
        capture(Some(target.to_owned())).await
    }

    async fn list_windows(&self) -> Result<Vec<WindowInfo>> {
        serde_json::from_str(&osascript("JavaScript", LIST_WINDOWS).await?).map_err(unexpected)
    }

    async fn open(&self, target: &str) -> Result<()> {
        let mut command = Command::new("/usr/bin/open");
        if !super::is_web_url(target) {
            command.arg("-a");
        }
        command.arg(target);
        run(command, "").await.map(drop)
    }

    async fn click(&self, x: i32, y: i32) -> Result<()> {
        mouse::click(x, y, mouse::Button::Left, 1).await
    }

    async fn double_click(&self, x: i32, y: i32) -> Result<()> {
        mouse::click(x, y, mouse::Button::Left, 2).await
    }

    async fn right_click(&self, x: i32, y: i32) -> Result<()> {
        mouse::click(x, y, mouse::Button::Right, 1).await
    }

    async fn scroll(&self, x: i32, y: i32, delta_x: i32, delta_y: i32) -> Result<()> {
        mouse::scroll(x, y, delta_x, delta_y).await
    }

    async fn type_text(&self, text: &str) -> Result<()> {
        // Two texts at once would save and restore each other's clipboard.
        static TYPING: Mutex<()> = Mutex::const_new(());
        let text = typeable(text)?.to_owned();
        // A task of its own, so the clipboard is restored even when the client
        // that asked for this goes away.
        let typing = tokio::spawn(async move {
            let _guard = TYPING.lock().await;
            paste(&SystemClipboard, &text).await
        });
        typing.await.map_err(|e| NodeError::ComputerUse(format!("typing failed: {e}")))?
    }

    async fn hotkey(&self, keys: &[String]) -> Result<()> {
        input(&chord(keys)?).await
    }
}

// Read text at the original resolution while making the smaller model image.
async fn capture(label: Option<String>) -> Result<(Screenshot, Vec<[i32; 2]>)> {
    // A private directory, removed with its content on every way out.
    let dir = tempfile::Builder::new().prefix("kame-screen-").tempdir()?;
    let jpg_path = dir.path().join("screen.jpg");
    let mut command = Command::new("/usr/sbin/screencapture");
    command.args(["-x", "-m", "-t", "jpg"]).arg(&jpg_path);
    run(command, "").await?;

    let meta = tokio::fs::metadata(&jpg_path).await.map_err(|_| {
        NodeError::ComputerUse("no screenshot was taken; is Screen Recording allowed?".into())
    })?;
    let size = meta.len();
    if size > MAX_SCREENSHOT_BYTES {
        return Err(NodeError::TooLarge { size, limit: MAX_SCREENSHOT_BYTES });
    }
    let original = std::sync::Arc::new(tokio::fs::read(&jpg_path).await?);
    let unreadable = || NodeError::ComputerUse("screencapture did not write a JPEG".into());
    let (orig_w, orig_h) = jpeg_size(&original).ok_or_else(unreadable)?;
    let disp_scale = display_scale(orig_w, orig_h).await?;

    let recognize = async {
        let Some(label) = label else { return Ok(Vec::new()) };
        let original = original.clone();
        tokio::task::spawn_blocking(move || find_text(&original, label, orig_w, orig_h, disp_scale))
            .await
            .map_err(|e| NodeError::ComputerUse(e.to_string()))?
    };
    let encode = async {
        if orig_w.max(orig_h) > MAX_SCREENSHOT_EDGE {
            let small_path = dir.path().join("small.jpg");
            if let Some((jpeg, width, height)) =
                compress_screenshot(&jpg_path, &small_path, orig_w, orig_h).await
            {
                let effective_scale = disp_scale * (width as f64 / orig_w as f64);
                return Ok(Screenshot {
                    mime_type: "image/jpeg".into(),
                    data_base64: BASE64_STANDARD.encode(jpeg),
                    width,
                    height,
                    scale: effective_scale,
                });
            }
        }

        Ok(Screenshot {
            mime_type: "image/jpeg".into(),
            data_base64: BASE64_STANDARD.encode(original.as_slice()),
            width: orig_w,
            height: orig_h,
            scale: disp_scale,
        })
    };
    tokio::try_join!(encode, recognize)
}

fn find_text(
    bytes: &[u8],
    label: String,
    width: u32,
    height: u32,
    scale: f64,
) -> Result<Vec<[i32; 2]>> {
    use std::ffi::{c_char, CString};
    extern "C" {
        fn kame_find_text(
            bytes: *const u8,
            len: usize,
            target: *const c_char,
            centers: *mut f64,
        ) -> i32;
    }
    let label = CString::new(label).map_err(|_| NodeError::Invalid("invalid label".into()))?;
    let mut centers = [[0.0f64; 2]; 2];
    // The synchronous request borrows the JPEG and label and writes at most two pairs.
    let count = unsafe {
        kame_find_text(bytes.as_ptr(), bytes.len(), label.as_ptr(), centers.as_mut_ptr().cast())
    };
    let failure = |message: &str| NodeError::ComputerUse(message.into());
    match count {
        -2 => return Err(failure("글자 인식 신뢰도가 낮아 위치를 확정하지 못했습니다.")),
        0..=2 => {}
        _ => return Err(failure("macOS에서 화면 글자를 읽을 수 없습니다.")),
    }
    centers[..count as usize]
        .iter()
        .map(|&[x, y]| {
            if !(0.0..1.0).contains(&x)
                || !(0.0..1.0).contains(&y)
                || !scale.is_finite()
                || scale <= 0.0
            {
                return Err(failure("invalid text position"));
            }
            Ok([
                (x * width as f64 / scale).round() as i32,
                (y * height as f64 / scale).round() as i32,
            ])
        })
        .collect()
}

pub(super) async fn live_frame(max_height: u32) -> Result<Screenshot> {
    let dir = tempfile::Builder::new().prefix("kame-screen-").tempdir()?;
    let path = dir.path().join("screen.jpg");
    let mut command = Command::new("/usr/sbin/screencapture");
    command.args(["-x", "-m", "-t", "jpg"]).arg(&path);
    run(command, "").await?;
    let original = tokio::fs::read(&path).await.map_err(|_| {
        NodeError::ComputerUse("no screenshot was taken; is Screen Recording allowed?".into())
    })?;
    let unreadable = || NodeError::ComputerUse("the screenshot is not a JPEG".into());
    let (orig_w, orig_h) = jpeg_size(&original).ok_or_else(unreadable)?;

    let small = dir.path().join("frame.jpg");
    let mut command = Command::new("/usr/bin/sips");
    if orig_h > max_height {
        command.args(["--resampleHeight", &max_height.to_string()]);
    }
    command
        .args(["-s", "format", "jpeg", "-s", "formatOptions", LIVE_JPEG_QUALITY])
        .arg(&path)
        .arg("--out")
        .arg(&small);
    run(command, "").await?;
    let jpeg = tokio::fs::read(&small).await?;
    let (width, height) = jpeg_size(&jpeg).ok_or_else(unreadable)?;
    let scale = display_scale(orig_w, orig_h).await? * (f64::from(width) / f64::from(orig_w));
    Ok(Screenshot {
        mime_type: "image/jpeg".into(),
        data_base64: BASE64_STANDARD.encode(jpeg),
        width,
        height,
        scale,
    })
}

fn unexpected(error: impl std::fmt::Display) -> NodeError {
    NodeError::ComputerUse(format!("unexpected osascript output: {error}"))
}

/// Main-display backing scale factor cached by pixel resolution `(orig_w, orig_h)`.
/// Re-queries when resolution changes (e.g. monitor plug/unplug or scaled display mode).
async fn display_scale(orig_w: u32, orig_h: u32) -> Result<f64> {
    static CACHE: Mutex<Option<(u32, u32, f64)>> = Mutex::const_new(None);
    let mut cache = CACHE.lock().await;
    if let Some((w, h, scale)) = *cache {
        if w == orig_w && h == orig_h {
            return Ok(scale);
        }
    }
    let raw = osascript("JavaScript", MAIN_DISPLAY_SCALE).await?;
    let scale: f64 = raw.trim().parse().map_err(unexpected)?;
    *cache = Some((orig_w, orig_h, scale));
    Ok(scale)
}

/// Downsamples a captured JPEG using macOS `sips`.
async fn compress_screenshot(
    source_path: &std::path::Path,
    jpg_path: &std::path::Path,
    orig_w: u32,
    orig_h: u32,
) -> Option<(Vec<u8>, u32, u32)> {
    use std::sync::atomic::{AtomicBool, Ordering};
    static SIPS_FAILED: AtomicBool = AtomicBool::new(false);
    if SIPS_FAILED.load(Ordering::Relaxed) {
        return None;
    }
    let mut cmd = Command::new("/usr/bin/sips");
    if orig_w.max(orig_h) > MAX_SCREENSHOT_EDGE {
        cmd.args(["-Z", &MAX_SCREENSHOT_EDGE.to_string()]);
    }
    cmd.args(["-s", "format", "jpeg", "-s", "formatOptions", JPEG_QUALITY])
        .arg(source_path)
        .arg("--out")
        .arg(jpg_path);
    if let Err(err) = run(cmd, "").await {
        SIPS_FAILED.store(true, Ordering::Relaxed);
        eprintln!(
            "kame-node: sips JPEG compression failed, falling back to the original JPEG: {err}"
        );
        return None;
    }
    let jpeg = tokio::fs::read(jpg_path).await.ok()?;
    let (w, h) = jpeg_size(&jpeg)?;
    if w == 0 || h == 0 {
        return None;
    }
    Some((jpeg, w, h))
}

/// Extracts image width and height from a JPEG SOF marker.
fn jpeg_size(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return None;
    }
    let mut i = 2;
    while i + 1 < bytes.len() {
        if bytes[i] != 0xFF {
            i += 1;
            continue;
        }
        let marker = bytes[i + 1];
        // Padding fill bytes
        if marker == 0xFF {
            i += 1;
            continue;
        }
        // Start of Scan / End of Image
        if marker == 0xDA || marker == 0xD9 {
            return None;
        }
        // Standalone markers with no length field (stuffed 0x00, TEM, RST0..7, SOI)
        if matches!(marker, 0x00 | 0x01 | 0xD0..=0xD8) {
            i += 2;
            continue;
        }
        if i + 3 >= bytes.len() {
            return None;
        }
        let len = u16::from_be_bytes([bytes[i + 2], bytes[i + 3]]) as usize;
        if len < 2 || i + 2 + len > bytes.len() {
            return None;
        }
        // Baseline / progressive SOF markers with dimensions
        if matches!(marker, 0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF)
            && len >= 7
            && i + 9 <= bytes.len()
        {
            let h = u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]) as u32;
            let w = u16::from_be_bytes([bytes[i + 7], bytes[i + 8]]) as u32;
            return Some((w, h));
        }
        i += 2 + len;
    }
    None
}

/// The size in the IHDR chunk, which always comes first.
#[cfg(test)]
fn png_size(png: &[u8]) -> Option<(u32, u32)> {
    let header = png.strip_prefix(b"\x89PNG\r\n\x1a\n")?.get(8..16)?;
    let (width, height) = header.split_at(4);
    let w = u32::from_be_bytes(width.try_into().ok()?);
    let h = u32::from_be_bytes(height.try_into().ok()?);
    if w == 0 || h == 0 {
        return None;
    }
    Some((w, h))
}

/// Any Unicode text, but no line break, which could submit a form or run a
/// command, and no other control character.
fn typeable(text: &str) -> Result<&str> {
    if text.chars().any(char::is_control) {
        return Err(NodeError::Invalid(
            "type_text does not accept control characters; press Return or Tab with a hotkey"
                .into(),
        ));
    }
    Ok(text)
}

/// What [`paste`] needs from the desktop.
#[async_trait]
trait Clipboard: Sync {
    async fn read(&self) -> Result<String>;
    async fn write(&self, text: &str) -> Result<()>;
    async fn press_paste(&self) -> Result<()>;
}

struct SystemClipboard;

#[async_trait]
impl Clipboard for SystemClipboard {
    async fn read(&self) -> Result<String> {
        run(clipboard_command("/usr/bin/pbpaste"), "").await
    }

    async fn write(&self, text: &str) -> Result<()> {
        run(clipboard_command("/usr/bin/pbcopy"), text).await.map(drop)
    }

    async fn press_paste(&self) -> Result<()> {
        input(r#"keystroke "v" using command down"#).await
    }
}

/// Desktop apps and services have no locale, without which these tools lose
/// everything that is not ASCII.
fn clipboard_command(program: &str) -> Command {
    let mut command = Command::new(program);
    command.env("LC_ALL", "en_US.UTF-8");
    command
}

/// Enters text through the clipboard, because `keystroke` types something else
/// for characters that are not on the keyboard, and for all of them while a
/// Korean input source is active. Only a text clipboard can be restored.
async fn paste(clipboard: &impl Clipboard, text: &str) -> Result<()> {
    let previous = clipboard.read().await?;
    let pasted = async {
        clipboard.write(text).await?;
        clipboard.press_paste().await?;
        tokio::time::sleep(PASTE_DELAY).await;
        Ok(())
    }
    .await;
    let restored = clipboard.write(&previous).await;
    pasted.and(restored)
}

/// An AppleScript string literal of printable ASCII text.
fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

fn chord(keys: &[String]) -> Result<String> {
    let mut modifiers = Vec::new();
    let mut key = None;
    for name in keys {
        let name = name.to_ascii_lowercase();
        let modifier = match name.as_str() {
            "cmd" | "command" | "meta" => "command down",
            "shift" => "shift down",
            "alt" | "option" => "option down",
            "ctrl" | "control" => "control down",
            _ => {
                let press = match key_code(&name) {
                    Some(code) => format!("key code {code}"),
                    None if name.len() == 1 && name.as_bytes()[0].is_ascii_graphic() => {
                        format!("keystroke {}", quoted(&name))
                    }
                    None => return Err(NodeError::Invalid(format!("unknown key: {name}"))),
                };
                if key.replace(press).is_some() {
                    return Err(NodeError::Invalid("a hotkey has only one main key".into()));
                }
                continue;
            }
        };
        if !modifiers.contains(&modifier) {
            modifiers.push(modifier);
        }
    }
    let key = key.ok_or_else(|| NodeError::Invalid("a hotkey needs a main key".into()))?;
    if modifiers.is_empty() {
        return Ok(key);
    }
    Ok(format!("{key} using {{{}}}", modifiers.join(", ")))
}

fn key_code(name: &str) -> Option<u8> {
    Some(match name {
        "enter" | "return" => 36,
        "tab" => 48,
        "space" => 49,
        "backspace" => 51,
        "esc" | "escape" => 53,
        "delete" => 117,
        "home" => 115,
        "end" => 119,
        "pageup" => 116,
        "pagedown" => 121,
        "left" => 123,
        "right" => 124,
        "down" => 125,
        "up" => 126,
        "f1" => 122,
        "f2" => 120,
        "f3" => 99,
        "f4" => 118,
        "f5" => 96,
        "f6" => 97,
        "f7" => 98,
        "f8" => 100,
        "f9" => 101,
        "f10" => 109,
        "f11" => 103,
        "f12" => 111,
        _ => return None,
    })
}

async fn input(statement: &str) -> Result<()> {
    let script = format!("tell application \"System Events\" to {statement}\n");
    osascript("AppleScript", &script).await.map(drop)
}

/// Scripts go through stdin, because arguments are visible to every process.
async fn osascript(language: &str, script: &str) -> Result<String> {
    let mut command = Command::new("/usr/bin/osascript");
    command.args(["-l", language, "-"]);
    run(command, script).await
}

async fn run(mut command: Command, stdin: &str) -> Result<String> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let mut input = child.stdin.take().expect("stdin is piped");
    let finished = tokio::time::timeout(TIMEOUT, async {
        // A program that exits without reading reports why on stderr.
        let _ = input.write_all(stdin.as_bytes()).await;
        drop(input);
        child.wait_with_output().await
    });
    let output = finished
        .await
        .map_err(|_| NodeError::ComputerUse("macOS did not respond in time".into()))??;
    if !output.status.success() {
        let message = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        return Err(NodeError::ComputerUse(if message.is_empty() {
            format!("failed with {}", output.status)
        } else {
            message
        }));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Records what would happen on the desktop.
    #[derive(Default)]
    struct FakeClipboard {
        content: std::sync::Mutex<String>,
        pasted: std::sync::Mutex<Vec<String>>,
        refuses_input: bool,
    }

    #[async_trait]
    impl Clipboard for FakeClipboard {
        async fn read(&self) -> Result<String> {
            Ok(self.content.lock().unwrap().clone())
        }
        async fn write(&self, text: &str) -> Result<()> {
            *self.content.lock().unwrap() = text.to_owned();
            Ok(())
        }
        async fn press_paste(&self) -> Result<()> {
            if self.refuses_input {
                return Err(NodeError::ComputerUse("not allowed".into()));
            }
            let content = self.content.lock().unwrap().clone();
            self.pasted.lock().unwrap().push(content);
            Ok(())
        }
    }

    #[tokio::test]
    async fn typing_pastes_any_text_and_restores_the_clipboard() {
        for text in [r#"plain "ASCII" & \ $(x)"#, "안녕하세요, 거북이 🐢", "\u{1112}\u{1161}"]
        {
            let clipboard = FakeClipboard::default();
            clipboard.write("이전 내용").await.unwrap();
            paste(&clipboard, typeable(text).unwrap()).await.unwrap();
            assert_eq!(*clipboard.pasted.lock().unwrap(), [text]);
            assert_eq!(clipboard.read().await.unwrap(), "이전 내용");
        }

        let clipboard = FakeClipboard { refuses_input: true, ..Default::default() };
        clipboard.write("before").await.unwrap();
        let error = paste(&clipboard, "한글").await;
        assert!(matches!(error, Err(NodeError::ComputerUse(m)) if m == "not allowed"));
        assert_eq!(clipboard.read().await.unwrap(), "before");
    }

    #[test]
    fn control_characters_are_not_typed() {
        for text in ["line\nbreak", "한글\r", "\t", "\u{1b}", "\u{85}"] {
            assert!(matches!(typeable(text), Err(NodeError::Invalid(_))), "{text:?}");
        }
    }

    #[test]
    fn hotkeys_are_modifiers_plus_one_key() {
        let chord = |keys: &[&str]| chord(&keys.iter().map(|k| k.to_string()).collect::<Vec<_>>());
        assert_eq!(
            chord(&["Cmd", "shift", "T"]).unwrap(),
            r#"keystroke "t" using {command down, shift down}"#
        );
        assert_eq!(chord(&["enter"]).unwrap(), "key code 36");
        assert_eq!(chord(&["cmd", "\""]).unwrap(), r#"keystroke "\"" using {command down}"#);
        for keys in [&[][..], &["cmd"], &["a", "b"], &["cmd", "nope"], &["é"]] {
            assert!(matches!(chord(keys), Err(NodeError::Invalid(_))), "{keys:?}");
        }
    }

    #[tokio::test]
    async fn scripts_run_and_report_errors() {
        assert_eq!(osascript("JavaScript", "JSON.stringify([1])").await.unwrap().trim(), "[1]");
        let error = osascript("AppleScript", "error \"nope\"").await;
        assert!(matches!(error, Err(NodeError::ComputerUse(m)) if m.contains("nope")));
    }

    /// On a pasteboard of its own, so the user's clipboard is not touched.
    #[tokio::test]
    #[ignore = "needs a desktop session"]
    async fn clipboard_tools_keep_unicode() {
        let command = |program| {
            let mut command = clipboard_command(program);
            command.env_remove("LANG").args(["-pboard", "ruler"]);
            command
        };
        for text in ["plain ASCII", "안녕하세요 🐢", ""] {
            run(command("/usr/bin/pbcopy"), text).await.unwrap();
            assert_eq!(run(command("/usr/bin/pbpaste"), "").await.unwrap(), text);
        }
    }

    #[test]
    fn jpeg_size_parses_sof_and_rejects_bad_inputs() {
        // SOI + standalone RST0 + SOF0 (length 11: 8-bit, 720x1280, 1 component)
        let mut sof0 = vec![
            0xFF, 0xD8, 0xFF, 0xD0, 0xFF, 0xC0, 0x00, 0x0B, 0x08, 0x02, 0xD0, 0x05, 0x00,
            0x01, 0x01, 0x11, 0x00,
        ];
        assert_eq!(jpeg_size(&sof0), Some((1280, 720)));
        sof0.truncate(10);
        assert_eq!(jpeg_size(&sof0), None);
        // No SOF before SOS
        assert_eq!(jpeg_size(&[0xFF, 0xD8, 0xFF, 0xDA, 0x00, 0x02]), None);
        // Not a JPEG
        assert_eq!(jpeg_size(b"PNG"), None);
    }

    #[test]
    fn png_size_rejects_zero_dimensions() {
        let mut hdr = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR\x00\x00\x00\x00\x00\x00\x00\x10".to_vec();
        assert_eq!(png_size(&hdr), None);
        hdr[16..20].copy_from_slice(&32u32.to_be_bytes());
        assert_eq!(png_size(&hdr), Some((32, 16)));
    }

    /// Needs a desktop and privacy permissions: `cargo test -p kame-node -- --ignored`.
    #[tokio::test]
    #[ignore = "reads the real desktop"]
    async fn reads_the_real_desktop() {
        let shot = MacDriver.screenshot().await.unwrap();
        assert!(shot.width > 0 && shot.height > 0 && shot.scale > 0.0);
        println!("{}x{} @{}", shot.width, shot.height, shot.scale);
        println!("{} windows", MacDriver.list_windows().await.unwrap().len());
    }
}
