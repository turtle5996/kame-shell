use serde::{Deserialize, Serialize};
use serde_json::Value;

/// What the headless browser of a `kame-core` is doing.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BrowserState {
    /// Whether the browser process is alive. It is only started by `open`.
    pub active: bool,
    pub url: String,
    pub title: String,
    /// HTTP status of the page, if it was loaded over HTTP.
    pub status: Option<u16>,
    /// The page had not finished loading when this was taken.
    pub loading: bool,
    /// Size of the viewport in CSS pixels.
    pub width: u32,
    pub height: u32,
    /// Whether the page is laid out as on a phone.
    pub mobile: bool,
    /// How many errors there are in the console.
    pub error_count: u32,
    /// What led to this state.
    pub last_action: Option<BrowserAction>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrowserAction {
    Open,
    Click,
    Type,
    Scroll,
    Key,
    Eval,
    Screenshot,
    Close,
    /// Shut down because nobody used it for a while.
    IdleClose,
    /// The browser process ended by itself.
    Crash,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BrowserOpenRequest {
    /// `http://` is assumed when there is no scheme.
    pub url: String,
    /// The viewport keeps its size when these are omitted.
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    /// Lay the page out as on a phone.
    #[serde(default)]
    pub mobile: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BrowserScreenshotRequest {
    /// Capture the whole page instead of the viewport.
    #[serde(default)]
    pub full_page: bool,
    /// A viewport for this picture only; the page gets its own back afterwards.
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    #[serde(default)]
    pub mobile: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BrowserScreenshotResponse {
    pub mime_type: String,
    pub data_base64: String,
    /// Size of the image in pixels.
    pub width: u32,
    pub height: u32,
    /// The page was too long and its end is missing.
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserClickRequest {
    /// CSS selector; the first match is used.
    pub selector: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserTypeRequest {
    /// CSS selector; the first match is used.
    pub selector: String,
    /// Added after the text that is already there.
    pub text: String,
}

/// Clicks a point of the viewport, in CSS pixels from its top left corner.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BrowserClickAtRequest {
    pub x: f64,
    pub y: f64,
    /// `left` (the default) or `right`.
    #[serde(default)]
    pub button: Option<String>,
}

/// Turns the mouse wheel over a point of the viewport. All in CSS pixels.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BrowserScrollRequest {
    pub x: f64,
    pub y: f64,
    /// Positive is to the right.
    #[serde(default)]
    pub delta_x: Option<f64>,
    /// Positive is down.
    pub delta_y: f64,
}

/// Input for whatever has the focus. `text` goes first when both are given; one
/// of them is needed.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BrowserKeyRequest {
    /// A key to press, named as in JavaScript's `KeyboardEvent.key`: `Enter`,
    /// `Backspace`, `Tab`, `Escape`, `ArrowDown`, `a`, ...
    #[serde(default)]
    pub key: Option<String>,
    /// Text to insert as it is.
    #[serde(default)]
    pub text: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserEvalRequest {
    /// A JavaScript expression. Promises are awaited.
    pub js: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BrowserEvalResponse {
    /// `null` for `undefined`.
    pub result: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BrowserConsoleEntry {
    /// `log`, `info`, `debug`, `warning`, `error`, ...
    pub level: String,
    /// `console` (the page called `console.*`), `exception` (uncaught), `browser`
    /// (e.g. a failed request) or `dialog` (an `alert` that was accepted).
    pub source: String,
    pub text: String,
    pub url: Option<String>,
    /// Starts at 1.
    pub line: Option<u32>,
    pub timestamp: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn interactive_requests() {
        let click: BrowserClickAtRequest =
            serde_json::from_value(json!({"x": 1, "y": 2.5})).unwrap();
        assert_eq!(click, BrowserClickAtRequest { x: 1.0, y: 2.5, button: None });
        let scroll = json!({"x": 1, "y": 2, "delta_y": -3});
        let scroll: BrowserScrollRequest = serde_json::from_value(scroll).unwrap();
        assert_eq!((scroll.delta_x, scroll.delta_y), (None, -3.0));
        let key: BrowserKeyRequest = serde_json::from_value(json!({"key": "Enter"})).unwrap();
        assert_eq!((key.key.as_deref(), key.text), (Some("Enter"), None));
        let actions = json!([BrowserAction::Scroll, BrowserAction::Key]);
        assert_eq!(actions, json!(["scroll", "key"]));
    }
}
