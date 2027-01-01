use serde::{Deserialize, Serialize};

/// One thing to do on a node's desktop. Coordinates are screen points with the
/// origin at the top left of the main display; see [`Screenshot::scale`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ComputerUseAction {
    Screenshot,
    /// Inspect one frame without sending input.
    FindText {
        target: String,
    },
    ListWindows,
    /// An http(s) URL in the browser, or an application by name.
    Open {
        target: String,
    },
    Click {
        x: i32,
        y: i32,
    },
    DoubleClick {
        x: i32,
        y: i32,
    },
    RightClick {
        x: i32,
        y: i32,
    },
    /// Turns the wheel over a position, by about a line of text per step.
    /// Positive is up and right, negative down and left.
    Scroll {
        x: i32,
        y: i32,
        delta_x: i32,
        delta_y: i32,
    },
    TypeText {
        text: String,
    },
    /// Any modifiers plus exactly one key, e.g. `["cmd", "shift", "t"]`.
    Hotkey {
        keys: Vec<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ComputerUseResult {
    Screenshot(Screenshot),
    /// Exact matches on this frame in screen points. Two already means ambiguous.
    TextLocations {
        screenshot: Screenshot,
        points: Vec<[i32; 2]>,
    },
    Windows {
        windows: Vec<WindowInfo>,
    },
    /// The input was delivered; it has no output of its own.
    Done,
}

/// The main display.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Screenshot {
    pub mime_type: String,
    pub data_base64: String,
    /// Size of the image in pixels.
    pub width: u32,
    pub height: u32,
    /// Image pixels per screen point (2.0 on Retina displays). Divide image
    /// positions by this before using them in a click.
    pub scale: f64,
}

/// Position and size are in screen points.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WindowInfo {
    pub app: String,
    pub title: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetComputerUse {
    #[serde(alias = "enabled")]
    pub computer_use_enabled: bool,
}

/// What the user says about a computer task that is running.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum ComputerControl {
    Abort,
    /// Changes its direction.
    Steer { instruction: String },
    Approve,
    Reject,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn actions_are_tagged_by_type() {
        for (value, action) in [
            (json!({"type": "screenshot"}), ComputerUseAction::Screenshot),
            (
                json!({"type": "find_text", "target": "이어하기"}),
                ComputerUseAction::FindText { target: "이어하기".into() },
            ),
            (json!({"type": "list_windows"}), ComputerUseAction::ListWindows),
            (
                json!({"type": "open", "target": "Safari"}),
                ComputerUseAction::Open { target: "Safari".into() },
            ),
            (json!({"type": "click", "x": -5, "y": 7}), ComputerUseAction::Click { x: -5, y: 7 }),
            (
                json!({"type": "double_click", "x": 1, "y": 2}),
                ComputerUseAction::DoubleClick { x: 1, y: 2 },
            ),
            (
                json!({"type": "right_click", "x": 3, "y": 4}),
                ComputerUseAction::RightClick { x: 3, y: 4 },
            ),
            (
                json!({"type": "scroll", "x": 5, "y": 6, "delta_x": 0, "delta_y": -3}),
                ComputerUseAction::Scroll { x: 5, y: 6, delta_x: 0, delta_y: -3 },
            ),
            (
                json!({"type": "type_text", "text": "hi"}),
                ComputerUseAction::TypeText { text: "hi".into() },
            ),
            (
                json!({"type": "hotkey", "keys": ["cmd", "c"]}),
                ComputerUseAction::Hotkey { keys: vec!["cmd".into(), "c".into()] },
            ),
        ] {
            assert_eq!(serde_json::to_value(&action).unwrap(), value);
            assert_eq!(serde_json::from_value::<ComputerUseAction>(value).unwrap(), action);
        }
    }
}
