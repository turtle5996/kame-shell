//! OpenAI's Realtime API: <https://developers.openai.com/api/docs/guides/realtime>.
//! This is its released form; the beta (`OpenAI-Beta: realtime=v1`) is shut down.

use super::{
    socket_url, speech, transcript, Action, Dialect, ToolCall, ToolResult, OUTPUT_RATE, TOOLS,
    WEB_SEARCH_TOOL,
};
use crate::error::{AppError, Result as CoreResult};
use base64::{engine::general_purpose::STANDARD, Engine};
use kame_protocol::{LiveClientMsg, LiveServerMsg, Role};
use kame_voice::ApiAccess;
use serde_json::{json, Value};
use std::time::Duration;
use tokio_tungstenite::tungstenite::{
    client::IntoClientRequest,
    handshake::client::Request,
    http::{header::AUTHORIZATION, HeaderValue},
};

pub const BACKEND: &str = "openai_realtime";
pub const DEFAULT_MODEL: &str = "gpt-realtime-2.1";
/// Only writes down what the user says.
const TRANSCRIBER: &str = "gpt-4o-mini-transcribe";
const SEARCH_MODEL: &str = "gpt-4o-mini";
const SEARCH_TIMEOUT: Duration = Duration::from_secs(30);
const SERVER: &str = "https://api.openai.com/v1";
/// 700 ms, which is longer than the silence that ends a turn.
const SILENCE_BYTES: usize = OUTPUT_RATE as usize * 2 * 7 / 10;

pub fn request(base_url: Option<&str>, key: &str, model: &str) -> Result<Request, String> {
    let url = socket_url(base_url.unwrap_or(SERVER), "/realtime", ("model", model))?;
    let mut request = url.as_str().into_client_request().map_err(|_| "not a valid address")?;
    let mut value = HeaderValue::from_str(&format!("Bearer {key}"))
        .map_err(|_| "the OpenAI API key has characters that are not allowed")?;
    value.set_sensitive(true);
    request.headers_mut().insert(AUTHORIZATION, value);
    Ok(request)
}

/// Turns 16 kHz into the 24 kHz that OpenAI needs: three samples for every two,
/// on the lines between them.
#[derive(Default)]
struct Upsampler {
    /// Less than two samples, until the rest of them comes.
    rest: Vec<u8>,
    last: i32,
}

impl Upsampler {
    fn push(&mut self, audio: &[u8]) -> Vec<u8> {
        self.rest.extend_from_slice(audio);
        let whole = self.rest.len() / 4 * 4;
        let mut output = Vec::with_capacity(whole / 2 * 3);
        for pair in self.rest[..whole].as_chunks::<4>().0 {
            let a = i32::from(i16::from_le_bytes([pair[0], pair[1]]));
            let b = i32::from(i16::from_le_bytes([pair[2], pair[3]]));
            for sample in [self.last, (self.last + 2 * a) / 3, (2 * a + b) / 3] {
                // Between two samples, so it fits.
                output.extend_from_slice(&(sample as i16).to_le_bytes());
            }
            self.last = b;
        }
        self.rest.drain(..whole);
        output
    }
}

pub struct OpenAi {
    model: String,
    ready: bool,
    audio: Upsampler,
    /// There can only be one response at a time.
    responding: bool,
    /// There is something new to respond to.
    respond_next: bool,
    /// Tools that are still running.
    tools: usize,
}

impl OpenAi {
    pub fn new(model: &str) -> Self {
        Self {
            model: model.to_owned(),
            ready: false,
            audio: Upsampler::default(),
            responding: false,
            respond_next: false,
            tools: 0,
        }
    }

    /// Asks for a response as soon as that is possible and worth it.
    fn respond(&mut self) -> Option<Value> {
        if !self.respond_next || self.responding || self.tools > 0 {
            return None;
        }
        self.respond_next = false;
        self.responding = true;
        Some(json!({"type": "response.create"}))
    }

    fn append(audio: &[u8]) -> Value {
        json!({"type": "input_audio_buffer.append", "audio": STANDARD.encode(audio)})
    }

    fn add_item(item: Value) -> Value {
        json!({"type": "conversation.item.create", "item": item})
    }

    fn error(&mut self, error: &Value) -> Option<Action> {
        // The user spoke just when a response was asked for, which comes later then.
        if error["code"] == "conversation_already_has_active_response" {
            (self.responding, self.respond_next) = (true, true);
            return None;
        }
        let message = error["message"].as_str().unwrap_or("unknown error").to_owned();
        Some(if self.ready {
            Action::Tell(LiveServerMsg::Error { message: format!("OpenAI: {message}") })
        } else {
            Action::Fail(message)
        })
    }
}

pub(super) fn extract_search_text(body: &Value) -> Option<String> {
    if let Some(text) = body["output_text"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        return Some(text.to_owned());
    }
    let parts: Vec<&str> = body["output"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item["type"] == "message")
        .flat_map(|item| item["content"].as_array().into_iter().flatten())
        .filter(|part| part["type"] == "output_text")
        .filter_map(|part| part["text"].as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    (!parts.is_empty()).then(|| parts.join("\n"))
}

pub(super) async fn web_search(access: &ApiAccess, query: &str) -> CoreResult<String> {
    let key = access
        .key
        .as_deref()
        .ok_or_else(|| AppError::bad_request("OpenAI API key is not configured for web search"))?;
    let base = access.base_url.as_deref().unwrap_or(SERVER).trim_end_matches('/');
    let url = format!("{base}/responses");
    let client = reqwest::Client::builder()
        .timeout(SEARCH_TIMEOUT)
        .build()
        .map_err(|e| AppError::internal(format!("failed to build HTTP client: {e}")))?;
    let resp = client
        .post(&url)
        .bearer_auth(key)
        .json(&json!({
            "model": SEARCH_MODEL,
            "tools": [{"type": "web_search"}],
            "input": query,
        }))
        .send()
        .await
        .map_err(|e| AppError::bad_request(format!("web search request failed: {e}")))?;
    let status = resp.status();
    let body: Value = resp
        .json()
        .await
        .map_err(|e| AppError::bad_request(format!("invalid web search response: {e}")))?;
    if !status.is_success() {
        let message = body["error"]["message"].as_str().unwrap_or("unknown error");
        return Err(AppError::bad_request(format!("web search failed ({status}): {message}")));
    }
    extract_search_text(&body)
        .ok_or_else(|| AppError::bad_request("web search returned no text"))
}

impl Dialect for OpenAi {
    fn setup(&self, instructions: &str) -> Value {
        let tools: Vec<_> = TOOLS
            .iter()
            .chain(std::iter::once(&WEB_SEARCH_TOOL))
            .map(|tool| {
                json!({
                    "type": "function",
                    "name": tool.name,
                    "description": tool.description,
                    "parameters": tool.schema("object", "string"),
                })
            })
            .collect();
        let format = json!({"type": "audio/pcm", "rate": OUTPUT_RATE});
        json!({"type": "session.update", "session": {
            "type": "realtime",
            "model": self.model,
            "instructions": instructions,
            // Audio comes with its transcript.
            "output_modalities": ["audio"],
            "audio": {
                "input": {
                    "format": format,
                    "turn_detection": {"type": "server_vad"},
                    "transcription": {"model": TRANSCRIBER},
                },
                "output": {"format": format},
            },
            "tools": tools,
            "tool_choice": "auto",
        }})
    }

    fn on_client(&mut self, message: LiveClientMsg) -> Result<Vec<Value>, String> {
        Ok(match message {
            LiveClientMsg::Audio { data } => {
                let audio = STANDARD.decode(&data).map_err(|_| "data is not valid Base64")?;
                let audio = self.audio.push(&audio);
                if audio.is_empty() {
                    Vec::new()
                } else {
                    vec![Self::append(&audio)]
                }
            }
            LiveClientMsg::Text { text } if text.trim().is_empty() => Vec::new(),
            LiveClientMsg::Text { text } => {
                self.respond_next = true;
                let content = json!([{"type": "input_text", "text": text}]);
                let item = json!({"type": "message", "role": "user", "content": content});
                [Self::add_item(item)].into_iter().chain(self.respond()).collect()
            }
            // Ends the turn if there is one. To commit the audio would be an error
            // when the pause was already noticed.
            LiveClientMsg::EndTurn => {
                self.audio = Upsampler::default();
                vec![Self::append(&[0; SILENCE_BYTES])]
            }
        })
    }

    fn on_server(&mut self, event: &Value) -> Vec<Action> {
        let text = |field: &str| event[field].as_str().unwrap_or_default();
        let action = match text("type") {
            "session.updated" if !self.ready => {
                self.ready = true;
                Some(Action::Ready)
            }
            "response.output_audio.delta" => Some(speech(text("delta"))),
            "response.output_audio_transcript.done" => {
                transcript(Role::Assistant, text("transcript"))
            }
            "conversation.item.input_audio_transcription.completed" => {
                transcript(Role::User, text("transcript"))
            }
            "input_audio_buffer.speech_started" => Some(Action::Tell(LiveServerMsg::Interrupted)),
            "response.created" => {
                self.responding = true;
                None
            }
            // Unlike `response.function_call_arguments.done`, this always has the name
            // and tells whether the call was cut off.
            "response.output_item.done" => {
                let item = &event["item"];
                let field = |name: &str| item[name].as_str().unwrap_or_default().to_owned();
                (item["type"] == "function_call" && item["status"] != "incomplete").then(|| {
                    self.tools += 1;
                    let arguments = serde_json::from_str(&field("arguments")).unwrap_or_default();
                    Action::Call(ToolCall { id: field("call_id"), name: field("name"), arguments })
                })
            }
            "response.done" => {
                self.responding = false;
                let response = &event["response"];
                let failed = (response["status"] == "failed")
                    .then(|| self.error(&response["status_details"]["error"]))
                    .flatten();
                return failed.into_iter().chain(self.respond().map(Action::Reply)).collect();
            }
            "error" => self.error(&event["error"]),
            _ => None,
        };
        action.into_iter().collect()
    }

    fn tool_result(&mut self, call: &ToolCall, result: &ToolResult) -> Vec<Value> {
        self.tools -= 1;
        self.respond_next = true;
        let output = match result {
            Ok(output) => json!({"output": output}),
            Err(error) => json!({"error": error}),
        };
        let item = json!({
            "type": "function_call_output", "call_id": call.id, "output": output.to_string(),
        });
        [Self::add_item(item)].into_iter().chain(self.respond()).collect()
    }
}
