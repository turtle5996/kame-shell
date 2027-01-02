//! Seeing and controlling the desktop of this machine.

mod gate;
#[cfg(any(target_os = "linux", test))]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
mod observe;
#[cfg(all(test, not(windows)))]
#[path = "computer_use/windows/uia.rs"]
mod uia;
#[cfg(windows)]
mod windows;

use crate::{NodeError, Result};
use async_trait::async_trait;
pub use gate::{execute_gated, execute_legacy, needs_approval, ExecutionGate};
use kame_protocol::{
    ComputerUseAction, ComputerUseResult, Node, ScreenObservation, Screenshot, UiElement,
    WindowInfo,
};
use std::sync::Arc;

/// Typing is meant for form fields and commands, not for whole documents.
pub const MAX_TEXT_CHARS: usize = 4096;

/// Recheck immediately before sending input after asynchronous preparation.
pub type InputCheck = Arc<dyn Fn() -> bool + Send + Sync>;

fn ensure_input(check: &InputCheck) -> Result<()> {
    if check() {
        Ok(())
    } else {
        Err(NodeError::Conflict("input canceled".into()))
    }
}

/// The desktop of one operating system. Anything not implemented is refused.
///
/// Drivers do not check permissions; go through [`execute`] or [`execute_gated`].
#[async_trait]
pub trait ComputerUseDriver: Send + Sync {
    async fn observe(
        &self,
        _include_screenshot: bool,
        _include_ocr: bool,
    ) -> Result<ScreenObservation> {
        unsupported("observe")
    }
    async fn keyboard_focus(&self) -> Result<(String, Vec<UiElement>)> {
        let view = self.observe(false, false).await?;
        Ok((view.app, view.elements))
    }
    async fn frontmost(&self) -> String {
        self.hit_test(0, 0).await.map(|v| v.0).unwrap_or_default()
    }
    async fn activate(&self, app: &str, check: InputCheck) -> Result<()> {
        check_target(app)?;
        if is_web_url(app) {
            return Err(NodeError::Invalid("expected application".into()));
        }
        self.open(app, check).await
    }
    /// The active app and the element under a point, followed by its ancestors up
    /// to the nearest control. The last element is what a click there acts on.
    async fn hit_test(&self, _x: i32, _y: i32) -> Result<(String, Vec<UiElement>)> {
        Ok((String::new(), Vec::new()))
    }
    /// `point` is where `element` was last verified.
    async fn native_action(
        &self,
        _element: &UiElement,
        _point: (i32, i32),
        _value: Option<&str>,
        _check: InputCheck,
    ) -> Result<bool> {
        Ok(false)
    }
    async fn screenshot(&self) -> Result<Screenshot> {
        unsupported("screenshot")
    }
    async fn find_text(&self, _target: &str) -> Result<(Screenshot, Vec<[i32; 2]>)> {
        unsupported("find_text")
    }
    async fn list_windows(&self) -> Result<Vec<WindowInfo>> {
        unsupported("list_windows")
    }
    /// `target` has passed [`check_target`].
    async fn open(&self, _target: &str, _check: InputCheck) -> Result<()> {
        unsupported("open")
    }
    async fn pointer_checked(&self, action: ComputerUseAction, check: InputCheck) -> Result<()> {
        ensure_input(&check)?;
        use ComputerUseAction::*;
        match action {
            Click { x, y } => self.click(x, y).await,
            DoubleClick { x, y } => self.double_click(x, y).await,
            RightClick { x, y } => self.right_click(x, y).await,
            Scroll { x, y, delta_x, delta_y } => self.scroll(x, y, delta_x, delta_y).await,
            _ => unsupported("pointer"),
        }
    }
    async fn hotkey_checked(&self, keys: &[String], check: InputCheck) -> Result<()> {
        ensure_input(&check)?;
        self.hotkey(keys).await
    }
    async fn click(&self, _x: i32, _y: i32) -> Result<()> {
        unsupported("click")
    }
    async fn double_click(&self, _x: i32, _y: i32) -> Result<()> {
        unsupported("double_click")
    }
    async fn right_click(&self, _x: i32, _y: i32) -> Result<()> {
        unsupported("right_click")
    }
    /// Positive deltas are up and right.
    async fn scroll(&self, _x: i32, _y: i32, _delta_x: i32, _delta_y: i32) -> Result<()> {
        unsupported("scroll")
    }
    async fn type_text(&self, _text: &str) -> Result<()> {
        unsupported("type_text")
    }
    async fn type_text_checked(&self, text: &str, check: InputCheck) -> Result<()> {
        if !check() {
            return Err(NodeError::Conflict("typing canceled".into()));
        }
        self.type_text(text).await
    }
    async fn hotkey(&self, _keys: &[String]) -> Result<()> {
        unsupported("hotkey")
    }
}

/// Lets a stop or a lost lease interrupt long text between chunks.
#[cfg(any(test, not(target_os = "macos")))]
async fn type_in_chunks<F>(
    text: &str,
    size: usize,
    check: &InputCheck,
    mut send: impl FnMut(String) -> F + Send,
) -> Result<()>
where
    F: std::future::Future<Output = Result<()>> + Send,
{
    let chars: Vec<char> = text.chars().collect();
    for chunk in chars.chunks(size) {
        if !check() {
            return Err(NodeError::Conflict("typing canceled".into()));
        }
        send(chunk.iter().collect()).await?;
    }
    Ok(())
}

fn unsupported<T>(action: &str) -> Result<T> {
    let os = std::env::consts::OS;
    Err(NodeError::Unsupported(format!("Computer Use `{action}` is not supported on {os} yet")))
}

#[cfg(any(test, not(any(target_os = "linux", target_os = "macos", windows))))]
struct UnsupportedDriver;

#[cfg(any(test, not(any(target_os = "linux", target_os = "macos", windows))))]
impl ComputerUseDriver for UnsupportedDriver {}

/// The driver for the operating system this was built for.
pub fn platform_driver() -> Box<dyn ComputerUseDriver> {
    #[cfg(target_os = "macos")]
    return Box::new(macos::MacDriver);
    #[cfg(windows)]
    return Box::new(windows::WindowsDriver);
    #[cfg(target_os = "linux")]
    return Box::new(linux::LinuxDriver);
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    return Box::new(UnsupportedDriver);
}

/// One small JPEG of the main display, for sharing the screen in a live call.
/// It is the user who shares their screen, so it needs no Computer Use consent.
pub async fn capture_live_frame(max_height: u32) -> Result<Screenshot> {
    #[cfg(target_os = "macos")]
    return macos::live_frame(max_height.max(1)).await;
    #[cfg(windows)]
    return windows::live_frame(max_height.max(1)).await;
    #[cfg(target_os = "linux")]
    return linux::live_frame(max_height.max(1)).await;
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        let _ = max_height;
        unsupported("live_frame")
    }
}

/// Computer Use needs a desktop and the user's explicit consent.
pub fn authorize(node: &Node) -> Result<()> {
    if !node.has_gui {
        return Err(NodeError::NoGui(node.id.clone()));
    }
    if !node.computer_use_enabled {
        return Err(NodeError::ComputerUseDisabled(node.id.clone()));
    }
    Ok(())
}

pub(crate) fn is_web_url(target: &str) -> bool {
    target.starts_with("https://") || target.starts_with("http://")
}

/// Opening a file or another scheme could run anything, so only web pages and
/// application names are taken.
fn check_target(target: &str) -> Result<()> {
    let name = !target.starts_with('-') && !target.contains(['/', '\\', ':']);
    if target.trim().is_empty()
        || target.chars().any(char::is_control)
        || !(name || is_web_url(target))
    {
        return Err(NodeError::Invalid(
            "only http(s) URLs and application names can be opened".into(),
        ));
    }
    Ok(())
}

/// Runs `action` on this machine, which must be `node`.
pub async fn execute(
    driver: &dyn ComputerUseDriver,
    node: &Node,
    action: ComputerUseAction,
) -> Result<ComputerUseResult> {
    authorize(node)?;
    execute_authorized(driver, action, Arc::new(|| true)).await
}

async fn execute_authorized(
    driver: &dyn ComputerUseDriver,
    action: ComputerUseAction,
    check: InputCheck,
) -> Result<ComputerUseResult> {
    match action {
        ComputerUseAction::Observe { .. }
        | ComputerUseAction::InvokeElement { .. }
        | ComputerUseAction::SetElementValue { .. }
        | ComputerUseAction::ClickVerified { .. } => {
            return Err(NodeError::Invalid("use the desktop execution gate".into()))
        }
        ComputerUseAction::Screenshot => {
            return Ok(ComputerUseResult::Screenshot(driver.screenshot().await?));
        }
        ComputerUseAction::FindText { target } => {
            let target = target.trim();
            if target.is_empty()
                || target.chars().count() > 128
                || target.chars().any(char::is_control)
            {
                return Err(NodeError::Invalid("expected a single short label".into()));
            }
            let (screenshot, points) = driver.find_text(target).await?;
            return Ok(ComputerUseResult::TextLocations { screenshot, points });
        }
        ComputerUseAction::ListWindows => {
            return Ok(ComputerUseResult::Windows { windows: driver.list_windows().await? });
        }
        ComputerUseAction::Open { target } => {
            check_target(&target)?;
            driver.open(&target, check).await?;
        }
        ComputerUseAction::Click { .. }
        | ComputerUseAction::DoubleClick { .. }
        | ComputerUseAction::RightClick { .. }
        | ComputerUseAction::Scroll { .. } => driver.pointer_checked(action, check).await?,
        ComputerUseAction::TypeText { text } => {
            if text.is_empty() || text.chars().count() > MAX_TEXT_CHARS {
                return Err(NodeError::Invalid(format!(
                    "text must have 1 to {MAX_TEXT_CHARS} characters"
                )));
            }
            driver.type_text_checked(&text, check).await?;
        }
        ComputerUseAction::Hotkey { keys } => driver.hotkey_checked(&keys, check).await?,
    }
    Ok(ComputerUseResult::Done)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kame_protocol::{NodeMode, Os};

    struct FakeDriver;
    #[async_trait]
    impl ComputerUseDriver for FakeDriver {
        async fn click(&self, _x: i32, _y: i32) -> Result<()> {
            Ok(())
        }
        async fn type_text(&self, _text: &str) -> Result<()> {
            Ok(())
        }
    }

    pub(super) fn node(has_gui: bool, computer_use_enabled: bool) -> Node {
        Node {
            id: "n".into(),
            name: "n".into(),
            os: Os::current(),
            is_main_host: true,
            mode: NodeMode::Hub,
            accent_color: "#fff".into(),
            address: None,
            last_seen_at: None,
            has_gui,
            computer_use_enabled,
            primary_ai_profile_id: None,
            has_api_token: false,
            wol_enabled: false,
            wol_mac: None,
            wol_broadcast: None,
            wol_relay_node_id: None,
        }
    }

    #[tokio::test]
    async fn needs_a_desktop_and_consent() {
        let click = || ComputerUseAction::Click { x: 1, y: 2 };
        let run = async |gui, enabled| execute(&FakeDriver, &node(gui, enabled), click()).await;
        assert!(matches!(run(false, false).await, Err(NodeError::NoGui(_))));
        assert!(matches!(run(false, true).await, Err(NodeError::NoGui(_))));
        assert!(matches!(run(true, false).await, Err(NodeError::ComputerUseDisabled(_))));
        assert_eq!(run(true, true).await.unwrap(), ComputerUseResult::Done);
    }

    #[test]
    fn only_web_pages_and_applications_are_opened() {
        for ok in ["https://example.com/a?b=c", "http://localhost:3000", "Google Chrome", "메모"]
        {
            assert!(check_target(ok).is_ok(), "{ok}");
        }
        for bad in ["", "-a", "file:///etc/passwd", "/bin/sh", "..\\x.exe", "ms-settings:", "a\nb"]
        {
            assert!(check_target(bad).is_err(), "{bad}");
        }
    }

    #[tokio::test]
    async fn text_length_is_limited() {
        for (length, ok) in [(0, false), (MAX_TEXT_CHARS, true), (MAX_TEXT_CHARS + 1, false)] {
            let action = ComputerUseAction::TypeText { text: "a".repeat(length) };
            assert_eq!(execute(&FakeDriver, &node(true, true), action).await.is_ok(), ok);
        }
    }

    #[tokio::test]
    async fn canceling_stops_the_remaining_chunks() {
        use std::sync::Mutex;
        let typed = Arc::new(Mutex::new(Vec::new()));
        let run = async |limit: usize| {
            typed.lock().unwrap().clear();
            let seen = typed.clone();
            let check: InputCheck = Arc::new(move || seen.lock().unwrap().len() < limit);
            type_in_chunks("가나다라마", 2, &check, |part| {
                typed.lock().unwrap().push(part);
                std::future::ready(Ok(()))
            })
            .await
        };
        run(usize::MAX).await.unwrap();
        assert_eq!(*typed.lock().unwrap(), ["가나", "다라", "마"]);
        assert!(matches!(run(1).await, Err(NodeError::Conflict(_))));
        assert_eq!(*typed.lock().unwrap(), ["가나"]);
    }

    #[tokio::test]
    async fn missing_platform_support_is_reported() {
        let error =
            execute(&UnsupportedDriver, &node(true, true), ComputerUseAction::Screenshot).await;
        assert!(matches!(error, Err(NodeError::Unsupported(m)) if m.contains("screenshot")));
        for (action, name) in [
            (ComputerUseAction::DoubleClick { x: 1, y: 2 }, "double_click"),
            (ComputerUseAction::RightClick { x: 1, y: 2 }, "right_click"),
            (ComputerUseAction::Scroll { x: 1, y: 2, delta_x: 0, delta_y: 3 }, "scroll"),
        ] {
            let error = execute(&UnsupportedDriver, &node(true, true), action).await;
            assert!(matches!(error, Err(NodeError::Unsupported(m)) if m.contains(name)), "{name}");
        }
    }
}
