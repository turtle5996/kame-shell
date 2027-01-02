use serde::{Deserialize, Serialize};

/// One thing to do on a node's desktop. Coordinates are screen points with the
/// origin at the top left of the main display; see [`Screenshot::scale`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ComputerUseAction {
    Observe {
        #[serde(default)]
        include_screenshot: bool,
        #[serde(default)]
        include_ocr: bool,
    },
    InvokeElement {
        element_id: String,
    },
    SetElementValue {
        element_id: String,
        value: String,
    },
    ClickVerified {
        x: i32,
        y: i32,
        #[serde(default)]
        expected_label: Option<String>,
        #[serde(default)]
        expected_role: Option<String>,
        #[serde(default)]
        expected_app: Option<String>,
    },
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
    Observation(ScreenObservation),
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UiElement {
    pub id: String,
    pub role: String,
    pub label: String,
    pub value: Option<String>,
    pub enabled: bool,
    pub focused: bool,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub source: String,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScreenObservation {
    pub app: String,
    pub window_title: String,
    pub screenshot: Option<Screenshot>,
    pub elements: Vec<UiElement>,
    pub screen_hash: String,
    pub capabilities: Vec<String>,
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
    Steer {
        #[serde(default)]
        instruction: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        approval_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<SteerKind>,
    },
    Approve {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        approval_id: Option<String>,
    },
    Reject {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        approval_id: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SteerKind {
    #[default]
    Replace,
    Append,
    Constrain,
    Cancel,
    Redirect,
    Correct,
    Approve,
    Deny,
    Comment,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FenceReason {
    Steer,
    Abort,
    LocalEsc,
    Disconnect,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputerActStatus {
    Done,
    RejectedStale,
    NeedsApproval,
    LeaseConflict,
    Canceled,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComputerLeaseRequest {
    pub task_id: String,
    pub ttl_ms: u64,
    #[serde(default)]
    pub release: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComputerLeaseResponse {
    pub granted: bool,
    pub owner_task_id: Option<String>,
    pub expires_in_ms: u64,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComputerFenceRequest {
    pub task_id: Option<String>,
    pub min_epoch: Option<u64>,
    pub reason: FenceReason,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComputerActRequest {
    pub task_id: String,
    pub epoch: u64,
    pub seq: u32,
    pub action: ComputerUseAction,
    pub approval_id: Option<String>,
    pub target_label: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComputerActResponse {
    pub seq: u32,
    pub status: ComputerActStatus,
    pub result: Option<ComputerUseResult>,
    pub approval_summary: Option<String>,
    /// Echo only after confirmation for the same task, epoch, action and label.
    /// Reuse the sequence on retry so the node can replay a completed result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_id: Option<String>,
    pub error: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn observation_wire() {
        for wire in [
            json!({"type":"observe"}),
            json!({"type":"click_verified","x":1,"y":2}),
            json!({"type":"invoke_element","element_id":"e1"}),
            json!({"type":"set_element_value","element_id":"e2","value":"새 값"}),
        ] {
            let action: ComputerUseAction = serde_json::from_value(wire).unwrap();
            assert_eq!(
                action,
                serde_json::from_value(serde_json::to_value(&action).unwrap()).unwrap()
            );
        }
        let wire = json!({"type":"observation","app":"app","window_title":"title","screenshot":null,"elements":[{"id":"e1","role":"button","label":"저장","value":null,"enabled":true,"focused":false,"x":10,"y":1,"width":20,"height":20,"source":"ax"}],"screen_hash":"abc","capabilities":["ax"]});
        let result: ComputerUseResult = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(serde_json::to_value(result).unwrap(), wire);
    }

    #[test]
    fn approval_challenge_is_optional_on_the_wire() {
        let legacy = json!({"seq": 1, "status": "needs_approval", "result": null,
                            "approval_summary": "삭제", "error": null});
        let mut response: ComputerActResponse = serde_json::from_value(legacy.clone()).unwrap();
        assert_eq!(response.approval_id, None);
        assert_eq!(serde_json::to_value(&response).unwrap(), legacy);
        response.approval_id = Some("challenge".into());
        let encoded = serde_json::to_value(&response).unwrap();
        assert_eq!(encoded["approval_id"], "challenge");
        assert_eq!(serde_json::from_value::<ComputerActResponse>(encoded).unwrap(), response);
    }

    #[test]
    fn legacy_controls_round_trip() {
        for value in [
            json!({"action":"approve"}),
            json!({"action":"reject"}),
            json!({"action":"steer","instruction":"x"}),
        ] {
            let c: ComputerControl = serde_json::from_value(value.clone()).unwrap();
            assert_eq!(serde_json::to_value(c).unwrap(), value);
        }
    }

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
