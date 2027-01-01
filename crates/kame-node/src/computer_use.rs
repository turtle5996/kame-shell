//! Seeing and controlling the desktop of this machine.

#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

use crate::{NodeError, Result};
use async_trait::async_trait;
use kame_protocol::{ComputerUseAction, ComputerUseResult, Node, Screenshot, WindowInfo};

/// Typing is meant for form fields and commands, not for whole documents.
pub const MAX_TEXT_CHARS: usize = 4096;

/// The desktop of one operating system. Anything not implemented is refused.
///
/// Drivers do not check permissions; go through [`execute`].
#[async_trait]
pub trait ComputerUseDriver: Send + Sync {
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
    async fn open(&self, _target: &str) -> Result<()> {
        unsupported("open")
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
    async fn hotkey(&self, _keys: &[String]) -> Result<()> {
        unsupported("hotkey")
    }
}

fn unsupported<T>(action: &str) -> Result<T> {
    let os = std::env::consts::OS;
    Err(NodeError::Unsupported(format!("Computer Use `{action}` is not supported on {os} yet")))
}

/// Linux, until it gets a driver of its own.
#[cfg(any(test, not(any(target_os = "macos", windows))))]
struct UnsupportedDriver;

#[cfg(any(test, not(any(target_os = "macos", windows))))]
impl ComputerUseDriver for UnsupportedDriver {}

/// The driver for the operating system this was built for.
pub fn platform_driver() -> Box<dyn ComputerUseDriver> {
    #[cfg(target_os = "macos")]
    return Box::new(macos::MacDriver);
    #[cfg(windows)]
    return Box::new(windows::WindowsDriver);
    #[cfg(not(any(target_os = "macos", windows)))]
    return Box::new(UnsupportedDriver);
}

/// One small JPEG of the main display, for sharing the screen in a live call.
/// It is the user who shares their screen, so it needs no Computer Use consent.
pub async fn capture_live_frame(max_height: u32) -> Result<Screenshot> {
    #[cfg(target_os = "macos")]
    return macos::live_frame(max_height.max(1)).await;
    #[cfg(windows)]
    return windows::live_frame(max_height.max(1)).await;
    #[cfg(not(any(target_os = "macos", windows)))]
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
    match action {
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
            driver.open(&target).await?;
        }
        ComputerUseAction::Click { x, y } => driver.click(x, y).await?,
        ComputerUseAction::DoubleClick { x, y } => driver.double_click(x, y).await?,
        ComputerUseAction::RightClick { x, y } => driver.right_click(x, y).await?,
        ComputerUseAction::Scroll { x, y, delta_x, delta_y } => {
            driver.scroll(x, y, delta_x, delta_y).await?;
        }
        ComputerUseAction::TypeText { text } => {
            if text.is_empty() || text.chars().count() > MAX_TEXT_CHARS {
                return Err(NodeError::Invalid(format!(
                    "text must have 1 to {MAX_TEXT_CHARS} characters"
                )));
            }
            driver.type_text(&text).await?;
        }
        ComputerUseAction::Hotkey { keys } => driver.hotkey(&keys).await?,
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

    fn node(has_gui: bool, computer_use_enabled: bool) -> Node {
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
