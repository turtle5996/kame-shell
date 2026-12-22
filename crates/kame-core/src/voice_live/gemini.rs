//! Gemini's Live API: <https://ai.google.dev/api/live>.

use super::{socket_url, speech, transcript, Action, Dialect, ToolCall, ToolResult, TOOLS};
use base64::{engine::general_purpose::STANDARD, Engine};
use kame_protocol::{LiveClientMsg, LiveServerMsg, Role};
use serde_json::{json, Value};
use std::collections::HashSet;
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, handshake::client::Request};

pub const BACKEND: &str = "gemini_live";
pub const DEFAULT_MODEL: &str = "models/gemini-2.5-flash-native-audio-preview-12-2025";
const SERVER: &str = "https://generativelanguage.googleapis.com";
const PATH: &str = "/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent";

/// Models are listed with and without the prefix.
pub fn model_name(model: &str) -> String {
    if model.contains('/') {
        model.to_owned()
    } else {
        format!("models/{model}")
    }
}

pub fn request(base_url: Option<&str>, key: &str) -> Result<Request, String> {
    let url = socket_url(base_url.unwrap_or(SERVER), PATH, ("key", key))?;
    url.as_str().into_client_request().map_err(|_| "not a valid address".into())
}

pub struct Gemini {
    model: String,
    voice: Option<String>,
    /// Transcripts come in pieces, which are put together for each turn.
    heard: String,
    spoken: String,
    /// The model has begun to answer.
    answering: bool,
    /// Calls whose result is no longer wanted, as the user spoke meanwhile.
    canceled: HashSet<String>,
}

impl Gemini {
    pub fn new(model: &str, voice: Option<&str>) -> Self {
        Self {
            model: model.to_owned(),
            voice: voice.map(str::trim).filter(|v| !v.is_empty()).map(str::to_owned),
            heard: String::new(),
            spoken: String::new(),
            answering: false,
            canceled: HashSet::new(),
        }
    }

    fn take_heard(&mut self) -> Option<Action> {
        transcript(Role::User, &std::mem::take(&mut self.heard))
    }

    fn take_spoken(&mut self) -> Option<Action> {
        transcript(Role::Assistant, &std::mem::take(&mut self.spoken))
    }

    fn content(&mut self, content: &Value, actions: &mut Vec<Action>) {
        let is = |field: &str| content[field] == true;
        let piece = |field: &str| content[field]["text"].as_str().unwrap_or_default();
        if is("interrupted") {
            actions.push(Action::Tell(LiveServerMsg::Interrupted));
            // What is heard from here on belongs to the next turn.
            actions.extend(self.take_spoken());
            self.answering = false;
        }
        self.heard.push_str(piece("inputTranscription"));
        let parts = content["modelTurn"]["parts"].as_array().map_or(&[][..], Vec::as_slice);
        let said = piece("outputTranscription");
        if !self.answering && (!parts.is_empty() || !said.is_empty()) {
            self.answering = true;
            actions.extend(self.take_heard());
        }
        self.spoken.push_str(said);
        let audio = parts.iter().map(|part| &part["inlineData"]);
        let audio =
            audio.filter(|a| a["mimeType"].as_str().is_some_and(|m| m.starts_with("audio/")));
        actions.extend(audio.filter_map(|a| a["data"].as_str()).map(speech));
        if is("generationComplete") || is("turnComplete") {
            actions.extend(self.take_heard());
            actions.extend(self.take_spoken());
        }
        if is("turnComplete") {
            self.answering = false;
        }
    }
}

/// No thinking (or minimal) keeps answers fast and cheap. Gemini 2.5 uses
/// `thinkingBudget`; newer models (e.g. `gemini-live-1`, `gemini-4-live`)
/// reject it and expect `thinkingLevel` instead.
fn thinking_config(model: &str) -> Value {
    let name = model.strip_prefix("models/").unwrap_or(model);
    if name.starts_with("gemini-2.5") {
        json!({"thinkingBudget": 0})
    } else {
        json!({"thinkingLevel": "MINIMAL"})
    }
}

impl Dialect for Gemini {
    fn setup(&self, instructions: &str) -> Value {
        let tools: Vec<_> = TOOLS
            .iter()
            .map(|tool| {
                json!({
                    "name": tool.name,
                    "description": tool.description,
                    "parameters": tool.schema("OBJECT", "STRING"),
                })
            })
            .collect();
        let mut generation = json!({
            "responseModalities": ["AUDIO"],
            "thinkingConfig": thinking_config(&self.model),
        });
        if let Some(voice) = &self.voice {
            generation["speechConfig"] = json!({
                "voiceConfig": {"prebuiltVoiceConfig": {"voiceName": voice}}
            });
        }
        json!({"setup": {
            "model": self.model,
            "generationConfig": generation,
            // Drops the oldest turns instead of paying for an ever longer context.
            "contextWindowCompression": {"slidingWindow": {}},
            "systemInstruction": {"parts": [{"text": instructions}]},
            "tools": [{"functionDeclarations": tools}],
            "inputAudioTranscription": {},
            "outputAudioTranscription": {},
        }})
    }

    fn on_client(&mut self, message: LiveClientMsg) -> Result<Vec<Value>, String> {
        let input = match message {
            LiveClientMsg::Audio { data } => {
                // Google would end the session.
                STANDARD.decode(&data).map_err(|_| "data is not valid Base64")?;
                // `mediaChunks` did the same, but newer models ignore or refuse it.
                json!({"audio": {"mimeType": "audio/pcm;rate=16000", "data": data}})
            }
            LiveClientMsg::Text { text } if text.trim().is_empty() => return Ok(Vec::new()),
            LiveClientMsg::Text { text } => json!({"text": text}),
            LiveClientMsg::EndTurn => json!({"audioStreamEnd": true}),
        };
        Ok(vec![json!({"realtimeInput": input})])
    }

    fn on_server(&mut self, event: &Value) -> Vec<Action> {
        let mut actions = Vec::new();
        if event["setupComplete"].is_object() {
            actions.push(Action::Ready);
        }
        if event["serverContent"].is_object() {
            self.content(&event["serverContent"], &mut actions);
        }
        let calls = event["toolCall"]["functionCalls"].as_array();
        if calls.is_some() {
            actions.extend(self.take_heard());
        }
        actions.extend(calls.into_iter().flatten().map(|call| {
            Action::Call(ToolCall {
                id: call["id"].as_str().unwrap_or_default().to_owned(),
                name: call["name"].as_str().unwrap_or_default().to_owned(),
                arguments: call["args"].clone(),
            })
        }));
        let canceled = event["toolCallCancellation"]["ids"].as_array();
        self.canceled
            .extend(canceled.into_iter().flatten().filter_map(|id| id.as_str()).map(Into::into));
        actions
    }

    fn tool_result(&mut self, call: &ToolCall, result: &ToolResult) -> Vec<Value> {
        if self.canceled.remove(&call.id) {
            return Vec::new();
        }
        let response = match result {
            Ok(output) => json!({"output": output}),
            Err(error) => json!({"error": error}),
        };
        vec![json!({"toolResponse": {"functionResponses": [
            {"id": call.id, "name": call.name, "response": response},
        ]}})]
    }
}
