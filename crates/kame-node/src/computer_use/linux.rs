//! X11 uses ImageMagick, wmctrl and xdotool. Wayland needs a compositor
//! supporting grim and wtype, plus ydotoold for pointer input.
use super::{is_web_url, type_in_chunks, ComputerUseDriver, InputCheck};
use crate::{NodeError, Result};
use async_trait::async_trait;
use base64::{prelude::BASE64_STANDARD, Engine};
use kame_protocol::{ScreenObservation, Screenshot, UiElement, WindowInfo};
use serde::Deserialize;
use std::{
    cmp::Reverse,
    env, io,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{io::AsyncWriteExt, process::Command, time::timeout};

/// Each chunk starts a program, so it is larger than where input is sent directly.
const CHARS_AT_ONCE: usize = 32;
/// How long a launcher has to report that it cannot open something.
const LAUNCH_GRACE: Duration = Duration::from_secs(2);

pub struct LinuxDriver;

fn wayland() -> bool {
    env::var_os("WAYLAND_DISPLAY").is_some_and(|s| !s.is_empty())
        || env::var("XDG_SESSION_TYPE").as_deref() == Ok("wayland")
}

fn tool_error(tool: &str, err: io::Error) -> NodeError {
    if err.kind() != io::ErrorKind::NotFound {
        return NodeError::ComputerUse(format!("{tool}: {err}"));
    }
    let package = match tool {
        "import" | "convert" => "ImageMagick",
        "python3" => "python3 and python3-pyatspi",
        "ydotool" => "ydotool and start ydotoold",
        "xdg-open" => "xdg-utils",
        "gtk-launch" => "GTK tools",
        _ => tool,
    };
    NodeError::Unsupported(format!("Linux Computer Use needs `{tool}`: install {package}"))
}

// Keep text and screen contents out of argv. Drain stdout while writing the PNG.
async fn run(tool: &str, args: &[&str], input: &[u8]) -> Result<Vec<u8>> {
    let mut child = Command::new(tool)
        .args(args)
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| tool_error(tool, e))?;
    let mut stdin = child.stdin.take().expect("piped stdin");
    let write = async move { stdin.write_all(input).await };
    let (written, output) =
        timeout(Duration::from_secs(15), async { tokio::join!(write, child.wait_with_output()) })
            .await
            .map_err(|_| NodeError::ComputerUse(format!("{tool} timed out")))?;
    let output = output?;
    if !output.status.success() {
        let reason: String =
            String::from_utf8_lossy(&output.stderr).trim().chars().take(350).collect();
        return Err(NodeError::ComputerUse(format!("{tool} failed ({}): {reason}", output.status)));
    }
    written?;
    Ok(output.stdout)
}

// A launcher may become the program it opens, so it is left running and only an
// early failure is reported.
async fn launch(mut command: Command, grace: Duration, check: InputCheck) -> Result<()> {
    let tool = command.as_std().get_program().to_string_lossy().into_owned();
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(unix)]
    command.process_group(0);
    super::ensure_input(&check)?;
    let mut child = command.spawn().map_err(|e| tool_error(&tool, e))?;
    match timeout(grace, child.wait()).await {
        Ok(status) => match status? {
            status if status.success() => Ok(()),
            status => Err(NodeError::ComputerUse(format!("{tool} failed ({status})"))),
        },
        Err(_) => {
            tokio::spawn(async move { child.wait().await }); // Leaves no zombie.
            Ok(())
        }
    }
}

// Services often lack XDG_DATA_DIRS, and with it the applications of Flatpak and Snap.
fn data_dirs() -> Vec<PathBuf> {
    let var = |name| env::var_os(name).filter(|v| !v.is_empty());
    let home = var("XDG_DATA_HOME").map(PathBuf::from).or_else(dirs::data_dir);
    let mut found: Vec<PathBuf> = home.iter().cloned().collect();
    found.extend(home.map(|dir| dir.join("flatpak/exports/share")));
    let shared = var("XDG_DATA_DIRS").unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    found.extend(env::split_paths(&shared));
    for dir in ["/var/lib/flatpak/exports/share", "/var/lib/snapd/desktop"] {
        if !found.iter().any(|d| d == Path::new(dir)) {
            found.push(dir.into());
        }
    }
    found
}

/// The ids and contents of installed desktop entries, those of the user first.
fn desktop_entries(data: &[PathBuf]) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for dir in data {
        // An entry in a subdirectory has its name as a prefix of the id.
        let mut pending = vec![(dir.join("applications"), String::new())];
        while let Some((dir, prefix)) = pending.pop() {
            for file in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let name = file.file_name().to_string_lossy().into_owned();
                if let Some(id) = name.strip_suffix(".desktop") {
                    if let Ok(entry) = std::fs::read_to_string(file.path()) {
                        found.push((format!("{prefix}{id}"), entry));
                    }
                } else if prefix.is_empty() && file.path().is_dir() {
                    pending.push((file.path(), format!("{name}-")));
                }
            }
        }
    }
    found
}

/// Finds an application by id, by a name in any language, or by the last part of
/// an id like `org.gnome.Nautilus`. Never by program, which could be anything.
fn desktop_id(entries: &[(String, String)], target: &str) -> Option<String> {
    let target = target.trim().to_lowercase();
    let target = target.strip_suffix(".desktop").unwrap_or(&target);
    let is = |text: &str| text.trim().to_lowercase() == target;
    let fields = |entry: &str| -> Vec<(String, String)> {
        entry
            .lines()
            .skip_while(|line| line.trim() != "[Desktop Entry]")
            .skip(1)
            .take_while(|line| !line.starts_with('['))
            .filter_map(|line| line.split_once('='))
            .map(|(key, value)| (key.trim().to_owned(), value.trim().to_owned()))
            .collect()
    };
    let named = |entry: &str| {
        fields(entry).iter().any(|(k, v)| (k == "Name" || k.starts_with("Name[")) && is(v))
    };
    let usable = |entry: &str| {
        let fields = fields(entry);
        let has = |key: &str, value: &str| fields.iter().any(|(k, v)| k == key && v == value);
        has("Type", "Application") && !has("Hidden", "true")
    };
    let by = |matches: &dyn Fn(&str, &str) -> bool| {
        entries.iter().find(|(id, entry)| matches(id, entry) && usable(entry))
    };
    by(&|id, _| is(id))
        .or_else(|| by(&|_, entry| named(entry)))
        .or_else(|| by(&|id, _| id.rsplit('.').next().is_some_and(is)))
        .map(|(id, _)| id.clone())
}

async fn launch_app(
    target: &str,
    data: Vec<PathBuf>,
    entries: impl FnOnce(&[PathBuf]) -> Vec<(String, String)> + Send + 'static,
    mut command: Command,
    check: InputCheck,
) -> Result<()> {
    let name = target.to_owned();
    let (data, id) = tokio::task::spawn_blocking(move || {
        let id = desktop_id(&entries(&data), &name);
        (data, id)
    })
    .await
    .map_err(|e| NodeError::ComputerUse(e.to_string()))?;
    let id =
        id.ok_or_else(|| NodeError::Invalid(format!("there is no application named `{target}`")))?;
    command.arg(id);
    if let Ok(dirs) = env::join_paths(data) {
        command.env("XDG_DATA_DIRS", dirs);
    }
    launch(command, LAUNCH_GRACE, check).await
}

#[async_trait]
impl ComputerUseDriver for LinuxDriver {
    async fn screenshot(&self) -> Result<Screenshot> {
        jpeg(&capture().await?, None).await
    }

    async fn find_text(&self, target: &str) -> Result<(Screenshot, Vec<[i32; 2]>)> {
        let png = capture().await?;
        let (image, words) = tokio::try_join!(jpeg(&png, None), ocr(&png))?;
        Ok((image, locations(&words, target)))
    }

    async fn observe(
        &self,
        _include_screenshot: bool,
        include_ocr: bool,
    ) -> Result<ScreenObservation> {
        let (png, (app, window_title, nodes)) = tokio::join!(capture(), active());
        let png = png?;
        let mut elements: Vec<_> = nodes.into_iter().map(|n| n.element).collect();
        let mut capabilities = vec!["screenshot".into()];
        if !elements.is_empty() {
            capabilities.push("atspi".into());
        }
        if include_ocr || elements.is_empty() {
            add_words(ocr(&png).await, &mut elements, &mut capabilities);
        }
        // The shared layer hashes the frame before optionally removing it.
        Ok(ScreenObservation {
            app,
            window_title,
            screenshot: Some(jpeg(&png, None).await?),
            elements,
            screen_hash: String::new(),
            capabilities,
        })
    }

    async fn activate(&self, app: &str, check: InputCheck) -> Result<()> {
        if wayland() {
            return super::unsupported("activate");
        }
        let rows = run("wmctrl", &["-lxG"], &[]).await?;
        let id = String::from_utf8_lossy(&rows)
            .lines()
            .filter_map(window)
            .find(|(_, w)| w.app.eq_ignore_ascii_case(app))
            .ok_or_else(|| NodeError::Conflict("window closed".into()))?
            .0;
        super::ensure_input(&check)?;
        run("wmctrl", &["-ia", &format!("0x{id:x}")], &[]).await.map(drop)
    }
    async fn keyboard_focus(&self) -> Result<(String, Vec<UiElement>)> {
        let (app, _, nodes) = active().await;
        Ok((app, nodes.into_iter().map(|n| n.element).collect()))
    }
    async fn hit_test(&self, x: i32, y: i32) -> Result<(String, Vec<UiElement>)> {
        let (app, _, nodes) = active().await;
        Ok((app, hit(&nodes, x, y)))
    }

    async fn list_windows(&self) -> Result<Vec<WindowInfo>> {
        if wayland() {
            return Ok(atspi(true).await?.2);
        }
        let data = run("wmctrl", &["-lxG"], &[]).await?;
        Ok(String::from_utf8_lossy(&data).lines().filter_map(window).map(|(_, w)| w).collect())
    }

    async fn open(&self, target: &str, check: InputCheck) -> Result<()> {
        if is_web_url(target) {
            let mut command = Command::new("xdg-open");
            command.arg(target);
            return launch(command, LAUNCH_GRACE, check).await;
        }
        launch_app(target, data_dirs(), desktop_entries, Command::new("gtk-launch"), check).await
    }

    async fn pointer_checked(
        &self,
        action: super::ComputerUseAction,
        check: InputCheck,
    ) -> Result<()> {
        use super::ComputerUseAction::*;
        super::ensure_input(&check)?;
        match action {
            Click { x, y } => click(x, y, false, 1, check).await,
            DoubleClick { x, y } => click(x, y, false, 2, check).await,
            RightClick { x, y } => click(x, y, true, 1, check).await,
            Scroll { x, y, delta_x: dx, delta_y: dy } => {
                let wl = wayland();
                move_to(wl, x, y).await?;
                super::ensure_input(&check)?;
                if wl {
                    run(
                        "ydotool",
                        &["mousemove", "--wheel", "-x", &dx.to_string(), "-y", &dy.to_string()],
                        &[],
                    )
                    .await?;
                } else {
                    for (delta, button) in
                        [(dy, if dy > 0 { "4" } else { "5" }), (dx, if dx > 0 { "7" } else { "6" })]
                    {
                        for _ in 0..delta.unsigned_abs() {
                            super::ensure_input(&check)?;
                            run("xdotool", &["click", button], &[]).await?;
                        }
                    }
                }
                Ok(())
            }

            _ => super::unsupported("pointer"),
        }
    }
    async fn type_text(&self, text: &str) -> Result<()> {
        self.type_text_checked(text, std::sync::Arc::new(|| true)).await
    }

    async fn type_text_checked(&self, text: &str, check: InputCheck) -> Result<()> {
        if text.chars().any(char::is_control) {
            return Err(NodeError::Invalid("use a hotkey for control characters".into()));
        }
        let (tool, args): (_, &[&str]) = if wayland() {
            ("wtype", &["-"])
        } else {
            ("xdotool", &["type", "--clearmodifiers", "--delay", "1", "--file", "-"])
        };
        type_in_chunks(text, CHARS_AT_ONCE, &check, |part| async move {
            run(tool, args, part.as_bytes()).await.map(drop)
        })
        .await
    }

    async fn hotkey(&self, keys: &[String]) -> Result<()> {
        let (modifiers, key) = chord(keys)?;
        if wayland() {
            let mut args = Vec::new();
            for modifier in modifiers {
                args.extend(["-M", modifier]);
            }
            args.extend(["-k", &key]);
            run("wtype", &args, &[]).await?;
        } else {
            let mut names = modifiers;
            for name in &mut names {
                if *name == "logo" {
                    *name = "super";
                }
            }
            names.push(&key);
            run("xdotool", &["key", "--clearmodifiers", &names.join("+")], &[]).await?;
        }
        Ok(())
    }
}

// Capture at desktop resolution so OCR boxes are already in input coordinates.
fn magick() -> bool {
    env::var_os("PATH")
        .is_some_and(|path| env::split_paths(&path).any(|p| p.join("magick").is_file()))
}

async fn capture() -> Result<Vec<u8>> {
    if wayland() {
        run("grim", &["-s", "1", "-"], &[]).await
    } else if magick() {
        run("magick", &["import", "-window", "root", "png:-"], &[]).await
    } else {
        run("import", &["-window", "root", "png:-"], &[]).await
    }
}

pub(super) async fn live_frame(max_height: u32) -> Result<Screenshot> {
    jpeg(&capture().await?, Some(max_height.max(1))).await
}

fn dimensions(png: &[u8], max_height: Option<u32>) -> Result<(u32, u32, f64)> {
    if png.len() < 24 || !png.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR") {
        return Err(NodeError::ComputerUse("expected a PNG screenshot".into()));
    }
    let w = u32::from_be_bytes(png[16..20].try_into().unwrap());
    let h = u32::from_be_bytes(png[20..24].try_into().unwrap());
    if w == 0 || h == 0 {
        return Err(NodeError::ComputerUse("empty display".into()));
    }
    let ratio = match max_height {
        Some(limit) => f64::from(limit) / f64::from(h),
        None => 1280.0 / f64::from(w.max(h)),
    }
    .min(1.0);
    let fit = |side| (f64::from(side) * ratio).round().max(1.0) as u32;
    let width = fit(w);
    Ok((width, fit(h), f64::from(width) / f64::from(w)))
}

async fn jpeg(png: &[u8], max_height: Option<u32>) -> Result<Screenshot> {
    let (width, height, scale) = dimensions(png, max_height)?;
    let size = format!("{width}x{height}!");
    let quality = if max_height.is_some() { "65" } else { "75" };
    let tool = if magick() { "magick" } else { "convert" };
    let bytes =
        run(tool, &["png:-", "-resize", &size, "-strip", "-quality", quality, "jpeg:-"], png)
            .await?;
    Ok(Screenshot {
        mime_type: "image/jpeg".into(),
        data_base64: BASE64_STANDARD.encode(bytes),
        width,
        height,
        scale,
    })
}

async fn move_to(wl: bool, x: i32, y: i32) -> Result<()> {
    let (x, y) = (x.to_string(), y.to_string());
    if wl {
        run("ydotool", &["mousemove", "--absolute", "-x", &x, "-y", &y], &[]).await?;
    } else {
        run("xdotool", &["mousemove", "--", &x, &y], &[]).await?;
    }
    Ok(())
}

async fn click(x: i32, y: i32, right: bool, count: usize, check: InputCheck) -> Result<()> {
    let wl = wayland();
    move_to(wl, x, y).await?;
    click_after_move(wl, right, count, check).await
}

async fn click_after_move(wl: bool, right: bool, count: usize, check: InputCheck) -> Result<()> {
    let (tool, button) = match (wl, right) {
        (true, false) => ("ydotool", "0xC0"),
        (true, true) => ("ydotool", "0xC1"),
        (false, false) => ("xdotool", "1"),
        (false, true) => ("xdotool", "3"),
    };
    for _ in 0..count {
        super::ensure_input(&check)?;
        run(tool, &["click", button], &[]).await?;
    }
    Ok(())
}

fn chord(keys: &[String]) -> Result<(Vec<&'static str>, String)> {
    let mut modifiers = Vec::new();
    let mut main = None;
    for key in keys {
        let key = key.to_ascii_lowercase();
        let modifier = match key.as_str() {
            "ctrl" | "control" => "ctrl",
            "shift" => "shift",
            "option" | "alt" => "alt",
            "super" | "win" | "windows" | "meta" | "cmd" | "command" => "logo",
            _ => {
                if main.replace(keysym(&key)?).is_some() {
                    return Err(NodeError::Invalid("a hotkey has only one main key".into()));
                }
                continue;
            }
        };
        if !modifiers.contains(&modifier) {
            modifiers.push(modifier);
        }
    }
    Ok((modifiers, main.ok_or_else(|| NodeError::Invalid("a hotkey needs a main key".into()))?))
}

fn keysym(key: &str) -> Result<String> {
    Ok(match key {
        "enter" | "return" => "Return",
        "tab" => "Tab",
        "space" => "space",
        "backspace" => "BackSpace",
        "esc" | "escape" => "Escape",
        "delete" => "Delete",
        "insert" => "Insert",
        "home" => "Home",
        "end" => "End",
        "pageup" => "Page_Up",
        "pagedown" => "Page_Down",
        "left" => "Left",
        "right" => "Right",
        "up" => "Up",
        "down" => "Down",
        "-" => "minus",
        "=" => "equal",
        "+" => "plus",
        "[" => "bracketleft",
        "]" => "bracketright",
        "\\" => "backslash",
        ";" => "semicolon",
        "'" => "apostrophe",
        "`" => "grave",
        "," => "comma",
        "." => "period",
        "/" => "slash",
        _ if key.len() == 1 && key.as_bytes()[0].is_ascii_alphanumeric() => key,
        _ => {
            if let Some(n @ 1..=12) = key.strip_prefix('f').and_then(|s| s.parse::<u8>().ok()) {
                return Ok(format!("F{n}"));
            }
            return Err(NodeError::Invalid(format!("unknown key: {key}")));
        }
    }
    .into())
}

// wmctrl -lxG: id, desktop, x, y, w, h, instance.class, host, title...
fn window(line: &str) -> Option<(u64, WindowInfo)> {
    let mut fields = line.split_whitespace();
    let id = u64::from_str_radix(fields.next()?.strip_prefix("0x")?, 16).ok()?;
    fields.next()?;
    let x = fields.next()?.parse().ok()?;
    let y = fields.next()?.parse().ok()?;
    let width = fields.next()?.parse().ok()?;
    let height = fields.next()?.parse().ok()?;
    let app = fields.next()?.rsplit('.').next()?.to_owned();
    fields.next()?;
    let title = fields.collect::<Vec<_>>().join(" ");
    Some((id, WindowInfo { app, title, x, y, width, height }))
}

/// An element and the index of the nearest one it is in.
#[derive(Debug, Clone, Deserialize)]
struct Node {
    #[serde(flatten)]
    element: UiElement,
    parent: Option<usize>,
}

async fn active() -> (String, String, Vec<Node>) {
    let (app, title, _, elements) = atspi(false).await.unwrap_or_default();
    if app.is_empty() && !wayland() {
        if let Ok((id, data)) = tokio::try_join!(
            run("xdotool", &["getactivewindow"], &[]),
            run("wmctrl", &["-lxG"], &[])
        ) {
            let active = String::from_utf8_lossy(&id).trim().parse::<u64>().ok();
            if let Some((_, w)) = String::from_utf8_lossy(&data)
                .lines()
                .filter_map(window)
                .find(|(id, _)| Some(*id) == active)
            {
                return (w.app, w.title, elements);
            }
        }
    }
    (app, title, elements)
}

// Missing OCR must not cost the caller the native elements.
fn add_words(
    words: Result<Vec<Word>>,
    elements: &mut Vec<UiElement>,
    capabilities: &mut Vec<String>,
) {
    if let Ok(words) = words {
        capabilities.push("ocr".into());
        elements.extend(words.into_iter().map(|(_, e)| e));
    }
}

/// Whether a click on something inside an element of this AT-SPI role acts on it.
fn is_control(role: &str) -> bool {
    matches!(
        role,
        "button"
            | "push button"
            | "toggle button"
            | "check box"
            | "radio button"
            | "combo box"
            | "entry"
            | "password text"
            | "text"
            | "spin button"
            | "slider"
            | "switch"
            | "link"
            | "menu"
            | "menu item"
            | "check menu item"
            | "radio menu item"
            | "page tab"
            | "list item"
            | "tree item"
            | "table cell"
            | "push button menu"
    )
}

/// The smallest element at the point, then its ancestors up to the first control,
/// or only the former when it is in none.
fn hit(nodes: &[Node], x: i32, y: i32) -> Vec<UiElement> {
    let at_point = |e: &UiElement| {
        x >= e.x && y >= e.y && x < e.x.saturating_add(e.width) && y < e.y.saturating_add(e.height)
    };
    let smallest = nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| at_point(&n.element))
        // Parents come first. Of two with the same box take the inner one.
        .min_by_key(|(i, n)| {
            (i64::from(n.element.width) * i64::from(n.element.height), Reverse(*i))
        });
    let Some((_, first)) = smallest else { return Vec::new() };
    let mut found = Vec::new();
    let mut at = Some(first);
    while let Some(node) = at.filter(|_| found.len() < 8) {
        found.push(node.element.clone());
        if is_control(&node.element.role) {
            return found;
        }
        at = node.parent.and_then(|i| nodes.get(i));
    }
    found.truncate(1);
    found
}

// A single unresponsive D-Bus peer can stall even a bounded tree walk.
// Isolate the probe so the outer deadline can terminate it.
async fn atspi(windows_only: bool) -> Result<(String, String, Vec<WindowInfo>, Vec<Node>)> {
    let mode = if windows_only { "windows" } else { "elements" };
    let data = timeout(Duration::from_secs(2), run("python3", &["-I", "-c", ATSPI, mode], &[]))
        .await
        .map_err(|_| NodeError::ComputerUse("AT-SPI2 timed out".into()))?
        .map_err(|e| NodeError::ComputerUse(format!("AT-SPI2 needs python3-pyatspi: {e}")))?;
    serde_json::from_slice(&data).map_err(|e| NodeError::ComputerUse(format!("AT-SPI2: {e}")))
}

const ATSPI: &str = r#"
import json, sys, time
from collections import deque
import pyatspi as A

deadline = time.monotonic() + 1.2
def children(node, limit):
    try:
        for i in range(min(node.childCount, limit)):
            if time.monotonic() >= deadline: break
            yield node[i]
    except Exception:
        pass  # A window may disappear mid-probe.

def bounds(node):
    r = node.queryComponent().getExtents(A.DESKTOP_COORDS)
    if r.width <= 0 or r.height <= 0 or min(r.x, r.y) <= -2147483648:
        return None
    return dict(x=r.x, y=r.y, width=r.width, height=r.height)

app = title = ''
windows, elements = [], []
root = None
for program in children(A.Registry.getDesktop(0), 64):
    for win in children(program, 16):
        try:
            state = win.getState()
            if not state.contains(A.STATE_SHOWING): continue
            name, caption = (program.name or '')[:128], (win.name or '')[:256]
            if state.contains(A.STATE_ACTIVE):
                root, app, title = win, name, caption
            box = bounds(win)
            if box: windows.append(dict(app=name, title=caption, **box))
        except Exception:
            continue

def describe(node, state):
    role = node.getRoleName()
    if hasattr(A,"STATE_IS_DEFAULT") and state.contains(A.STATE_IS_DEFAULT): role = "default button"
    label = (node.name or '')[:256]
    focused = state.contains(A.STATE_FOCUSED)
    if not label and not focused and not state.contains(A.STATE_FOCUSABLE): return None
    box = bounds(node)
    if not box: return None
    value = None
    if state.contains(A.STATE_EDITABLE) and node.getRole() != A.ROLE_PASSWORD_TEXT:
        try: value = node.queryText().getText(0, 256)[:256]
        except Exception: pass
    return dict(id='', role=role, label=label, value=value, source='atspi',
        enabled=state.contains(A.STATE_ENABLED), focused=focused, **box)

queue = deque()
if root is not None and sys.argv[1] == 'elements':
    queue.append((root, 0, None))
for _ in range(600):
    if not queue or len(elements) >= 250 or time.monotonic() >= deadline: break
    node, depth, parent = queue.popleft()
    try:
        state = node.getState()
        if not state.contains(A.STATE_SHOWING): continue
    except Exception:
        continue
    row = None
    try:
        if depth: row = describe(node, state)
    except Exception:
        pass  # Its children may still be readable.
    if row:
        row['parent'] = parent
        parent = len(elements)
        elements.append(row)
    if depth < 16:
        queue.extend((c, depth+1, parent) for c in children(node, min(80, 600-len(queue))))
print(json.dumps([app, title, windows, elements]))
"#;

// Keep line identity so multi-word matches cannot span two UI rows.
type Word = ([u32; 4], UiElement);

async fn ocr(png: &[u8]) -> Result<Vec<Word>> {
    static LANG: tokio::sync::OnceCell<&str> = tokio::sync::OnceCell::const_new();
    let lang = LANG
        .get_or_init(|| async {
            let langs = run("tesseract", &["--list-langs"], &[]).await.unwrap_or_default();
            if String::from_utf8_lossy(&langs).lines().any(|s| s.trim() == "kor") {
                "kor+eng"
            } else {
                "eng"
            }
        })
        .await;
    let data =
        run("tesseract", &["stdin", "stdout", "-l", lang, "--psm", "11", "tsv"], png).await?;
    Ok(String::from_utf8_lossy(&data).lines().filter_map(word).take(500).collect())
}

fn word(row: &str) -> Option<Word> {
    let mut f = row.splitn(12, '\t');
    if f.next()? != "5" {
        return None;
    }
    let mut number = || f.next()?.parse().ok();
    let line = [number()?, number()?, number()?, number()?];
    f.next()?;
    let x = f.next()?.parse().ok()?;
    let y = f.next()?.parse().ok()?;
    let width = f.next()?.parse().ok()?;
    let height = f.next()?.parse().ok()?;
    let confidence: f64 = f.next()?.parse().ok()?;
    let label = f.next()?.trim();
    if label.is_empty()
        || !(50.0..=100.0).contains(&confidence)
        || x < 0
        || y < 0
        || width <= 0
        || height <= 0
    {
        return None;
    }
    Some((
        line,
        UiElement {
            id: String::new(),
            role: "text".into(),
            label: label.into(),
            value: None,
            enabled: true,
            focused: false,
            x,
            y,
            width,
            height,
            source: "ocr".into(),
        },
    ))
}

fn locations(words: &[Word], target: &str) -> Vec<[i32; 2]> {
    let parts: Vec<_> = target.split_whitespace().collect();
    words
        .windows(parts.len().max(1))
        .filter_map(|span| {
            let (line, first) = &span[0];
            if !span.iter().all(|(id, _)| id == line)
                || !span.iter().map(|(_, e)| e.label.as_str()).eq(parts.iter().copied())
            {
                return None;
            }
            let (mut x, mut y, mut right, mut bottom) = (first.x, first.y, 0, 0);
            for (_, e) in span {
                x = x.min(e.x);
                y = y.min(e.y);
                right = right.max(e.x.saturating_add(e.width));
                bottom = bottom.max(e.y.saturating_add(e.height));
            }
            Some([x + (right - x) / 2, y + (bottom - y) / 2])
        })
        .take(2)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn cancellation_after_motion_never_launches_click() {
        for wl in [false, true] {
            assert!(matches!(
                click_after_move(wl, false, 2, std::sync::Arc::new(|| false)).await,
                Err(NodeError::Conflict(_))
            ));
        }
    }

    #[test]
    fn screenshot_caps_long_edge_but_live_caps_height() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend(2560u32.to_be_bytes());
        png.extend(1440u32.to_be_bytes());
        assert_eq!(dimensions(&png, None).unwrap(), (1280, 720, 0.5));
        assert_eq!(dimensions(&png, Some(360)).unwrap(), (640, 360, 0.25));
        assert_eq!(dimensions(&png, Some(2000)).unwrap(), (2560, 1440, 1.0));
        assert!(dimensions(&png[..23], None).is_err());
        assert!(dimensions(&[0; 24], None).is_err());
    }

    #[test]
    fn wmctrl_reads_class_negative_origin_and_title() {
        let (id, w) = window("0x002a  0 -120 5 800 600 app.Editor host 새 문서").unwrap();
        assert_eq!((id, w.x, w.y, w.width, w.height), (42, -120, 5, 800, 600));
        assert_eq!((w.app.as_str(), w.title.as_str()), ("Editor", "새 문서"));
        assert!(window("0x2a 0 1 2").is_none());
    }

    #[test]
    fn tsv_keeps_confident_words_and_same_line_matches() {
        let rows = [
            "5\t1\t1\t1\t1\t1\t10\t20\t30\t10\t93.1\tSave",
            "5\t1\t1\t1\t1\t2\t50\t20\t10\t10\t89\tAs",
            "5\t1\t1\t1\t2\t1\t10\t60\t30\t10\t99\tSave",
            "5\t1\t1\t1\t2\t2\t50\t60\t10\t10\t12\tAs",
            "4\t1\t1\t1\t1\t0\t10\t20\t30\t10\t-1\t",
            "invalid",
        ];
        let words: Vec<_> = rows.into_iter().filter_map(word).collect();
        assert_eq!(words.len(), 3);
        assert_eq!(words[0].1.source, "ocr");
        assert_eq!(locations(&words, "Save As"), [[35, 25]]);
        assert_eq!(locations(&words, "Save"), [[25, 25], [25, 65]]);
        assert!(locations(&words, "As Save").is_empty());
        assert!(locations(&words, "Sav").is_empty());
    }

    fn node(role: &str, label: &str, size: i32, parent: Option<usize>) -> Node {
        let (_, e) = word("5\t1\t1\t1\t1\t1\t10\t20\t30\t10\t93\tx").unwrap();
        let element =
            UiElement { role: role.into(), label: label.into(), width: size, height: size, ..e };
        Node { element, parent }
    }

    #[test]
    fn hit_prefers_the_innermost_box_and_excludes_far_edges() {
        let nodes = [
            node("panel", "크게", 80, None),
            node("panel", "저장", 30, Some(0)),
            node("label", "안쪽", 30, Some(1)),
        ];
        let labels = |x, y| hit(&nodes, x, y).into_iter().map(|e| e.label).collect::<Vec<_>>();
        assert_eq!(labels(10, 20), ["안쪽"]);
        assert_eq!(labels(40, 25), ["크게"]);
        assert!(labels(90, 25).is_empty());
    }

    #[test]
    fn a_hit_inside_a_button_leads_to_the_button() {
        let nodes = [
            node("list item", "행", 90, None),
            node("push button", "삭제", 40, Some(0)),
            node("filler", "", 30, Some(1)),
            node("icon", "", 20, Some(2)),
        ];
        let roles: Vec<_> = hit(&nodes, 12, 22).into_iter().map(|e| e.role).collect();
        assert_eq!(roles, ["icon", "filler", "push button"]);
        let broken = [node("icon", "", 20, Some(0))];
        assert_eq!(hit(&broken, 12, 22).len(), 1);
    }

    #[test]
    fn missing_ocr_keeps_the_native_elements() {
        let mut elements = vec![node("entry", "이름", 30, None).element];
        let mut capabilities = vec!["atspi".to_owned()];
        let missing = tool_error("tesseract", io::ErrorKind::NotFound.into());
        add_words(Err(missing), &mut elements, &mut capabilities);
        assert_eq!((elements.len(), capabilities.as_slice()), (1, &["atspi".to_owned()][..]));
        add_words(Ok(vec![]), &mut elements, &mut capabilities);
        assert_eq!(capabilities, ["atspi", "ocr"]);
    }

    #[test]
    fn applications_are_found_by_id_or_name() {
        let dir = tempfile::tempdir().unwrap();
        let apps = dir.path().join("applications");
        std::fs::create_dir_all(apps.join("kde")).unwrap();
        for (file, fields) in [
            ("google-chrome", "Name=Google Chrome\nName[ko]=크롬"),
            ("org.gnome.Nautilus", "Name=Files\n[Desktop Action new]\nName=New Window"),
            ("kde/kate", "Name=Kate"),
            ("gone", "Name=Gone\nHidden=true"),
        ] {
            let entry = format!("[Desktop Entry]\nType=Application\n{fields}\n");
            std::fs::write(apps.join(format!("{file}.desktop")), entry).unwrap();
        }
        let entries = desktop_entries(&[dir.path().into(), "/does/not/exist".into()]);
        for (target, id) in [
            ("google-chrome", Some("google-chrome")),
            ("Google-Chrome.desktop", Some("google-chrome")),
            ("google chrome", Some("google-chrome")),
            ("크롬", Some("google-chrome")),
            ("files", Some("org.gnome.Nautilus")),
            ("Nautilus", Some("org.gnome.Nautilus")),
            ("Kate", Some("kde-kate")),
            ("New Window", None),
            ("gone", None),
            ("reboot", None),
        ] {
            assert_eq!(desktop_id(&entries, target).as_deref(), id, "{target}");
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn revoked_during_desktop_lookup_never_launches() {
        use std::sync::{
            atomic::{AtomicBool, Ordering},
            Arc,
        };
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("started");
        let mut launcher = Command::new("touch");
        launcher.current_dir(dir.path());
        let allowed = Arc::new(AtomicBool::new(true));
        let consent = allowed.clone();
        let entries = move |_: &[PathBuf]| {
            consent.store(false, Ordering::SeqCst);
            vec![("started".into(), "[Desktop Entry]\nType=Application\nName=Test\n".into())]
        };
        let check: InputCheck = Arc::new(move || allowed.load(Ordering::SeqCst));
        assert!(check());
        let result = launch_app("Test", vec![], entries, launcher, check).await;
        assert!(matches!(result, Err(NodeError::Conflict(_))));
        assert!(!marker.exists());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn launching_does_not_wait_for_the_program() {
        let run = |script: &str, grace| {
            let mut command = Command::new("sh");
            command.args(["-c", script]);
            launch(command, Duration::from_millis(grace), std::sync::Arc::new(|| true))
        };
        timeout(Duration::from_secs(5), run("sleep 20", 50)).await.unwrap().unwrap();
        assert!(run("exit 3", 10_000).await.is_err());
        run("exit 0", 10_000).await.unwrap();
    }

    #[test]
    fn hotkeys_require_one_known_main_key() {
        let parse = |s: &str| chord(&s.split_whitespace().map(String::from).collect::<Vec<_>>());
        assert_eq!(parse("T Ctrl Control shift").unwrap(), (vec!["ctrl", "shift"], "t".into()));
        assert_eq!(parse("cmd f12").unwrap(), (vec!["logo"], "F12".into()));
        assert_eq!(parse("enter").unwrap().1, "Return");
        for keys in ["", "ctrl", "x y", "ctrl+q", "f13", "--help"] {
            assert!(parse(keys).is_err());
        }
    }

    #[tokio::test]
    async fn rejects_unsafe_or_canceled_text_before_launch() {
        assert!(matches!(LinuxDriver.type_text("a\n").await, Err(NodeError::Invalid(_))));
        let check: InputCheck = std::sync::Arc::new(|| false);
        assert!(matches!(
            LinuxDriver.type_text_checked("a", check).await,
            Err(NodeError::Conflict(_))
        ));
    }

    #[test]
    fn missing_tools_name_the_dependency() {
        let err = tool_error("convert", io::ErrorKind::NotFound.into()).to_string();
        assert!(err.contains("convert") && err.contains("ImageMagick"));
    }
}
