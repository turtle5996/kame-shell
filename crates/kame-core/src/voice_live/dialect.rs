//! What the backends have in common.

use crate::error::{AppError, Result as CoreResult};
use kame_protocol::{LiveClientMsg, LiveServerMsg, Role};
use reqwest::Url;
use serde_json::Value;
use std::time::Duration;

/// Both backends speak with this many samples per second.
pub(super) const OUTPUT_RATE: u32 = 24_000;

/// How to talk to one of the backends.
pub(super) trait Dialect: Send {
    /// Sent first.
    fn setup(&self, instructions: &str, spectator: bool) -> Value;
    /// Whether `setup(...)` can be re-sent on an open connection to update tool declarations.
    fn can_update_session(&self) -> bool {
        false
    }
    fn on_client(&mut self, message: LiveClientMsg) -> Result<Vec<Value>, String>;
    fn on_server(&mut self, event: &Value) -> Vec<Action>;
    /// Hands over an image fetched by a tool before sending its tool result.
    fn show_image(&mut self, _mime_type: &str, _data: &str, _name: Option<&str>) -> Vec<Value> {
        Vec::new()
    }
    /// Hands over the result of a tool, which the model then speaks about.
    fn tool_result(&mut self, call: &ToolCall, result: &ToolResult) -> Vec<Value>;
    /// Whether a new connection can go on with this session.
    fn can_resume(&self) -> bool {
        false
    }
    /// What a later connection, also of another call, can resume with.
    fn resumption_handle(&self) -> Option<&str> {
        None
    }
    fn clear_resumption_handle(&mut self) {}
    /// What keeps a session alive that gets no other input.
    fn keepalive_event(&self) -> Option<Value> {
        None
    }
    /// Whether nothing would be lost by resuming right now.
    fn safe_to_resume(&self) -> bool {
        true
    }
    /// Forgets what belongs to the old connection, giving out what was
    /// transcribed so far.
    fn reset(&mut self) -> Vec<Action> {
        Vec::new()
    }
}

/// What to do about an event of a backend.
#[derive(Debug, PartialEq)]
pub(super) enum Action {
    /// The setup was accepted.
    Ready,
    Tell(LiveServerMsg),
    /// A sentence for TTS to say.
    Say(String),
    Reply(Value),
    Call(ToolCall),
    /// A call that was written out instead of made, so it gets no tool result.
    RecoveredCall(ToolCall),
    /// An avatar expression recovered from a written-out call.
    Expression(String),
    /// The backend is about to close the connection, in this much time.
    GoAway(Option<Duration>),
    /// The session cannot go on.
    Fail(String),
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct ToolCall {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) arguments: Value,
}

impl ToolCall {
    /// A text argument, unless it is missing or blank.
    pub(super) fn optional(&self, name: &str) -> Option<String> {
        let value = self.arguments[name].as_str().map(str::trim).filter(|v| !v.is_empty());
        value.map(str::to_owned)
    }

    pub(super) fn required(&self, name: &str) -> CoreResult<String> {
        self.optional(name).ok_or_else(|| AppError::bad_request(format!("{name} is required")))
    }
}

/// Whether a text argument, as all of them should be, switches something on.
pub(super) fn is_yes(text: &str) -> bool {
    matches!(text.trim().to_ascii_lowercase().as_str(), "true" | "1" | "yes")
}

/// The type as given, or else the usual one.
pub(super) fn mime_or<'a>(given: &'a str, usual: &'a str) -> &'a str {
    Some(given.trim()).filter(|given| !given.is_empty()).unwrap_or(usual)
}

pub(super) type ToolResult = Result<String, String>;

pub(super) fn transcript(role: Role, text: &str) -> Option<Action> {
    let text = text.trim();
    (!text.is_empty())
        .then(|| Action::Tell(LiveServerMsg::Transcript { role, text: text.to_owned() }))
}

pub(super) fn speech(data: &str) -> Action {
    Action::Tell(LiveServerMsg::Audio { data: data.to_owned(), sample_rate: OUTPUT_RATE })
}

/// The WebSocket address for a provider's base URL.
pub(super) fn socket_url(base: &str, path: &str, query: (&str, &str)) -> Result<Url, String> {
    let invalid = || "the base URL of the provider is not an http(s) address".to_owned();
    let mut url =
        Url::parse(&format!("{}{path}", base.trim_end_matches('/'))).map_err(|_| invalid())?;
    let scheme = match url.scheme() {
        "https" => "wss",
        "http" => "ws",
        _ => return Err(invalid()),
    };
    url.set_scheme(scheme).map_err(|()| invalid())?;
    url.query_pairs_mut().append_pair(query.0, query.1);
    Ok(url)
}
