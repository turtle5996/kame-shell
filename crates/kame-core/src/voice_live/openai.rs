//! OpenAI's Realtime API: <https://developers.openai.com/api/docs/guides/realtime>.
//! This is its released form; the beta (`OpenAI-Beta: realtime=v1`) is shut down.

use super::{
    catalog::{SET_EXPRESSION, SILENT_TOOLS, TOOLS},
    dialect::{
        mime_or, socket_url, speech, transcript, Action, Dialect, ToolCall, ToolResult, OUTPUT_RATE,
    },
    session::is_quota_error,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use kame_protocol::{LiveClientMsg, LiveServerMsg, Role};
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::{
    client::IntoClientRequest,
    handshake::client::Request,
    http::{header::AUTHORIZATION, HeaderValue},
};

pub const BACKEND: &str = "openai_realtime";
pub const DEFAULT_MODEL: &str = "gpt-realtime-2.1";
/// Only writes down what the user says.
const TRANSCRIBER: &str = "gpt-4o-mini-transcribe";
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
    voice: Option<String>,
    ready: bool,
    audio: Upsampler,
    /// There can only be one response at a time.
    responding: bool,
    /// There is something new to respond to.
    respond_next: bool,
    /// The latest response has speech.
    spoke: bool,
    /// Tools that are still running.
    tools: usize,
}

impl OpenAi {
    pub fn new(model: &str, voice: Option<&str>) -> Self {
        Self {
            model: model.to_owned(),
            voice: voice.map(str::trim).filter(|v| !v.is_empty()).map(str::to_owned),
            ready: false,
            audio: Upsampler::default(),
            responding: false,
            respond_next: false,
            spoke: false,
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

    fn image_item(mime_type: &str, data: &str, name: Option<&str>) -> Value {
        let mime = mime_or(mime_type, "image/png");
        let url = format!("data:{mime};base64,{data}");
        let mut content = vec![json!({"type": "input_image", "image_url": url})];
        if let Some(n) = name.filter(|s| !s.trim().is_empty()) {
            content.push(json!({"type": "input_text", "text": format!("(첨부 이미지: {n})")}))
        }
        json!({"type": "message", "role": "user", "content": content})
    }

    fn error(&mut self, error: &Value) -> Option<Action> {
        // The user spoke just when a response was asked for, which comes later then.
        if error["code"] == "conversation_already_has_active_response" {
            (self.responding, self.respond_next) = (true, true);
            return None;
        }
        let message = error["message"].as_str().unwrap_or("unknown error").to_owned();
        let code = error["code"].as_str().unwrap_or_default();
        // Another model may take over then, so the session is told of it.
        let quota = is_quota_error(&message) || is_quota_error(code);
        Some(if self.ready && !quota {
            Action::Tell(LiveServerMsg::Error { message: format!("OpenAI: {message}") })
        } else if quota && !is_quota_error(&message) {
            Action::Fail(format!("{message} ({code})"))
        } else {
            Action::Fail(message)
        })
    }
}

impl Dialect for OpenAi {
    fn can_update_session(&self) -> bool {
        true
    }

    fn setup(&self, instructions: &str, spectator: bool) -> Value {
        let tools: Vec<_> = TOOLS
            .iter()
            .filter(|tool| !super::catalog::spectator_blocks(spectator, tool.name))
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
        let mut output = json!({"format": format});
        if let Some(voice) = &self.voice {
            output["voice"] = json!(voice);
        }
        json!({"type": "session.update", "session": {
            "type": "realtime",
            "model": self.model,
            "instructions": instructions,
            // Audio comes with its transcript.
            "output_modalities": ["audio"],
            "audio": {
                "input": {
                    "format": format,
                    "turn_detection": {"type": "server_vad", "silence_duration_ms": 1000},
                    "transcription": {"model": TRANSCRIBER},
                },
                "output": output,
            },
            "tools": tools,
            "tool_choice": "auto",
        }})
    }

    fn on_client(&mut self, message: LiveClientMsg) -> Result<Vec<Value>, String> {
        Ok(match message {
            LiveClientMsg::SpectatorMode { .. } => return Ok(Vec::new()),
            LiveClientMsg::SilentContext { text } => vec![Self::add_item(
                json!({"type":"message","role":"user","content":[{"type":"input_text","text":text}]}),
            )],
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
            LiveClientMsg::Image { mime_type, data, name } => {
                if STANDARD.decode(&data).is_err() {
                    return Err("image data is not valid Base64".into());
                }
                let item = Self::image_item(&mime_type, &data, name.as_deref());
                self.respond_next = true;
                [Self::add_item(item)].into_iter().chain(self.respond()).collect()
            }
            // Only Gemini can watch the screen.
            LiveClientMsg::VideoFrame { .. }
            | LiveClientMsg::Music { .. }
            | LiveClientMsg::ScreenStream { .. }
            | LiveClientMsg::AvatarInteraction { .. } => Vec::new(),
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
            "response.output_audio.delta" => {
                self.spoke = true;
                Some(speech(text("delta")))
            }
            "response.output_audio_transcript.done" => {
                transcript(Role::Assistant, text("transcript"))
            }
            "conversation.item.input_audio_transcription.completed" => {
                transcript(Role::User, text("transcript"))
            }
            "input_audio_buffer.speech_started" => Some(Action::Tell(LiveServerMsg::Interrupted)),
            "response.created" => {
                self.responding = true;
                self.spoke = false;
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

    fn show_image(&mut self, mime_type: &str, data: &str, name: Option<&str>) -> Vec<Value> {
        vec![Self::add_item(Self::image_item(mime_type, data, name))]
    }

    fn tool_result(&mut self, call: &ToolCall, result: &ToolResult) -> Vec<Value> {
        self.tools -= 1;
        // A response can be nothing but a new expression; the user is still to be answered then.
        let unanswered = call.name == SET_EXPRESSION && !self.spoke;
        if result.is_err() || unanswered || !SILENT_TOOLS.contains(&call.name.as_str()) {
            self.respond_next = true;
        }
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
