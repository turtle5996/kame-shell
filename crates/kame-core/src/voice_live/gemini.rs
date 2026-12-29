//! Gemini's Live API: <https://ai.google.dev/api/live>.

use super::{
    socket_url, speaker::Splitter, speech, transcript, Action, Dialect, ToolCall, ToolResult,
    SET_EXPRESSION, SILENT_TOOLS, SLOW_TOOLS, TOOLS,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use kame_protocol::{LiveClientMsg, LiveServerMsg, Role};
use serde::Serialize;
use serde_json::{json, Value};
use std::{collections::HashSet, time::Duration};
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, handshake::client::Request};

pub const BACKEND: &str = "gemini_live";
pub const DEFAULT_MODEL: &str = "models/gemini-2.5-flash-native-audio-preview-12-2025";
pub(super) const SERVER: &str = "https://generativelanguage.googleapis.com";
/// Puts pictures into words, outside of a call.
const VISION_MODEL: &str = "gemini-flash-latest";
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

/// A voice of Google's extended library, which only the models since
/// `gemini-live-1` can speak with.
#[derive(Debug, PartialEq, Serialize)]
pub struct LibraryVoice {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    pub gender: Option<String>,
    pub description: Option<String>,
}

const MAX_VOICE_AGE: u32 = 40;

fn voice_age(description: &str) -> Option<u32> {
    let (before, after) = description.split_once("-year-old")?;
    if after.chars().next().is_some_and(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    let trimmed = before.trim_end_matches(|c: char| c.is_ascii_digit());
    if trimmed.chars().next_back().is_some_and(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    before[trimmed.len()..].parse().ok()
}

/// Voices matching `language_prefix` (e.g. `"ko"`, `"ja"`) in a reply of `GET /v1beta/voices`,
/// excluding voices aged 40 or older.
pub fn library_voices(reply: &Value, language_prefix: &str) -> Vec<LibraryVoice> {
    let voices = reply["voices"].as_array().map_or(&[][..], Vec::as_slice);
    let text = |v: &Value| v.as_str().filter(|s| !s.is_empty()).map(str::to_owned);
    let prefix_dash = format!("{language_prefix}-");
    voices
        .iter()
        .filter(|v| {
            let language = v["language_code"].as_str().unwrap_or_default().to_lowercase();
            language == language_prefix || language.starts_with(&prefix_dash)
        })
        .filter_map(|v| {
            let id = text(&v["id"])?;
            let description = text(&v["description"]);
            if description.as_deref().and_then(voice_age).is_some_and(|age| age >= MAX_VOICE_AGE) {
                return None;
            }
            Some(LibraryVoice {
                name: text(&v["display_name"]).unwrap_or_else(|| id.clone()),
                language: text(&v["language_code"]),
                gender: text(&v["gender"]),
                description,
                id,
            })
        })
        .collect()
}

async fn fetch_language_voices(
    client: &reqwest::Client,
    url: &str,
    key: &str,
    language_code: &str,
    prefix: &str,
) -> Result<Vec<LibraryVoice>, String> {
    let failed = |e: reqwest::Error| format!("cannot list the voices of Gemini: {e}");
    let reply = client
        .get(url)
        .query(&[("type", "prebuilt"), ("language_code", language_code), ("page_size", "1000")])
        .header("x-goog-api-key", key)
        .send()
        .await
        .map_err(failed)?;
    let status = reply.status();
    let body: Value = reply.json().await.unwrap_or_default();
    if !status.is_success() {
        let reason = body["error"]["message"].as_str().unwrap_or_default();
        return Err(format!("Gemini refused to list its voices ({status}) {reason}"));
    }
    Ok(library_voices(&body, prefix))
}

/// Lists Korean and Japanese prebuilt voices from <https://ai.google.dev/api/voices>.
pub async fn list_library_voices(
    base_url: Option<&str>,
    key: &str,
) -> Result<Vec<LibraryVoice>, String> {
    let failed = |e: reqwest::Error| format!("cannot list the voices of Gemini: {e}");
    let url = format!("{}/v1beta/voices", base_url.unwrap_or(SERVER).trim_end_matches('/'));
    let client = reqwest::Client::builder()
        // The key must not follow to another server.
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(failed)?;
    let (mut ko, ja) = tokio::try_join!(
        fetch_language_voices(&client, &url, key, "ko-KR", "ko"),
        fetch_language_voices(&client, &url, key, "ja-JP", "ja"),
    )?;
    ko.extend(ja);
    Ok(ko)
}

/// Has a model that sees images answer `prompt` about one, given as Base64.
pub async fn describe_image(
    base_url: Option<&str>,
    key: &str,
    mime_type: &str,
    data: &str,
    prompt: &str,
) -> Result<String, String> {
    let failed = |e: reqwest::Error| format!("Gemini로 이미지를 분석하지 못했습니다: {e}");
    let url = format!(
        "{}/v1beta/models/{VISION_MODEL}:generateContent",
        base_url.unwrap_or(SERVER).trim_end_matches('/')
    );
    let client = reqwest::Client::builder()
        // The key must not follow to another server.
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(failed)?;
    let body = json!({
        "contents": [{"role": "user", "parts": [
            {"inlineData": {"mimeType": mime_type, "data": data}},
            {"text": prompt},
        ]}],
    });
    let reply =
        client.post(url).header("x-goog-api-key", key).json(&body).send().await.map_err(failed)?;
    let status = reply.status();
    let reply: Value = if status.is_success() {
        reply.json().await.map_err(failed)?
    } else {
        reply.json().await.unwrap_or_default()
    };
    if !status.is_success() {
        let detail = reply["error"]["message"].as_str().unwrap_or_default();
        return Err(format!("Gemini로 이미지를 분석하지 못했습니다 ({status}): {detail}"));
    }
    let parts = reply["candidates"][0]["content"]["parts"].as_array();
    let text: String = parts.into_iter().flatten().filter_map(|p| p["text"].as_str()).collect();
    match text.trim() {
        "" => Err("Gemini가 이미지 설명을 돌려주지 않았습니다.".into()),
        text => Ok(text.to_owned()),
    }
}

/// Whether the model takes `languageCode`. Without one, these speak every
/// language with an American accent; the older ones refuse it and choose themselves.
fn takes_language(model: &str) -> bool {
    let name = model.strip_prefix("models/").unwrap_or(model);
    ["gemini-live-1", "gemini-4-live", "gemini-3.8-live"].iter().any(|m| name.starts_with(m))
}

/// Whether tools can run while the model goes on talking. It has to be asked for
/// with the older models, and this one refuses it.
fn talks_during_tools(model: &str) -> bool {
    let name = model.strip_prefix("models/").unwrap_or(model);
    !name.starts_with("gemini-3.1-flash-live")
}

pub struct Gemini {
    model: String,
    voice: Option<String>,
    /// BCP-47, for the accent.
    language: Option<&'static str>,
    /// Transcripts come in pieces, which are put together for each turn.
    heard: String,
    spoken: String,
    /// The model has begun to answer.
    answering: bool,
    /// Set if the answer is said by TTS, sentence by sentence, not by the model.
    sentences: Option<Splitter>,
    /// TTS was given something to say since the last interruption.
    said_aloud: bool,
    /// Calls whose result is no longer wanted, as the user spoke meanwhile.
    canceled: HashSet<String>,
    /// Strips leaked `<tool_code>...</tool_code>` tags from streamed transcripts.
    tool_code: ToolCodeFilter,
}

impl Gemini {
    pub fn new(model: &str, voice: Option<&str>) -> Self {
        Self {
            model: model.to_owned(),
            voice: voice.map(str::trim).filter(|v| !v.is_empty()).map(str::to_owned),
            language: None,
            heard: String::new(),
            spoken: String::new(),
            answering: false,
            sentences: None,
            said_aloud: false,
            canceled: HashSet::new(),
            tool_code: ToolCodeFilter::default(),
        }
    }

    /// Takes the language of the voice settings; `auto` is Korean, like the app.
    pub fn speaking(mut self, language: &str) -> Self {
        let code = match language {
            "en" => "en-US",
            "ja" => "ja-JP",
            _ => "ko-KR",
        };
        self.language = takes_language(&self.model).then_some(code);
        self
    }

    /// Drops the audio of the model and gives its words out to be said by TTS.
    pub fn through_tts(mut self) -> Self {
        self.sentences = Some(Splitter::default());
        self
    }

    fn say(&mut self, sentences: impl IntoIterator<Item = String>, actions: &mut Vec<Action>) {
        for sentence in sentences {
            self.said_aloud = true;
            actions.push(Action::Say(sentence));
        }
    }

    /// The end of what there is to say, though no sentence ends there.
    fn say_rest(&mut self, actions: &mut Vec<Action>) {
        let rest = self.sentences.as_mut().and_then(Splitter::flush);
        self.say(rest, actions);
    }

    fn interrupt(&mut self, actions: &mut Vec<Action>) {
        if let Some(sentences) = &mut self.sentences {
            sentences.clear();
        }
        self.said_aloud = false;
        actions.push(Action::Tell(LiveServerMsg::Interrupted));
    }

    fn in_background(&self, tool: &str) -> bool {
        SLOW_TOOLS.contains(&tool) && talks_during_tools(&self.model)
    }

    fn is_silent(&self, tool: &str) -> bool {
        SILENT_TOOLS.contains(&tool) && talks_during_tools(&self.model)
    }

    fn emit_leaked_expressions(&self, codes: Vec<String>, actions: &mut Vec<Action>) {
        for code in codes {
            if let Some(expression) = extract_leaked_expression(&code) {
                actions.push(Action::Expression(expression));
            }
        }
    }

    fn flush_tool_code(&mut self, actions: &mut Vec<Action>, speak: bool) {
        let (rest, codes) = self.tool_code.flush();
        self.emit_leaked_expressions(codes, actions);
        if !rest.is_empty() {
            self.spoken.push_str(&rest);
            if speak {
                if let Some(sentences) = &mut self.sentences {
                    let done = sentences.push(&rest);
                    self.say(done, actions);
                }
            }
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
            self.flush_tool_code(actions, false);
            self.interrupt(actions);
            // What is heard from here on belongs to the next turn.
            actions.extend(self.take_spoken());
            self.answering = false;
        }
        let heard = piece("inputTranscription");
        // TTS may still be heard when the model no longer counts as talking, and
        // so would not say that it was interrupted.
        if self.said_aloud
            && !self.answering
            && self.heard.trim().is_empty()
            && !heard.trim().is_empty()
        {
            self.interrupt(actions);
        }
        self.heard.push_str(heard);
        let parts = content["modelTurn"]["parts"].as_array().map_or(&[][..], Vec::as_slice);
        let said = piece("outputTranscription");
        if !self.answering && (!parts.is_empty() || !said.is_empty()) {
            self.answering = true;
            actions.extend(self.take_heard());
        }
        let (clean, codes) = self.tool_code.push(said);
        self.emit_leaked_expressions(codes, actions);
        if !clean.is_empty() {
            self.spoken.push_str(&clean);
            if let Some(sentences) = &mut self.sentences {
                let done = sentences.push(&clean);
                self.say(done, actions);
            }
        }
        if self.sentences.is_none() {
            let audio = parts.iter().map(|part| &part["inlineData"]);
            let audio =
                audio.filter(|a| a["mimeType"].as_str().is_some_and(|m| m.starts_with("audio/")));
            actions.extend(audio.filter_map(|a| a["data"].as_str()).map(speech));
        }
        if is("generationComplete") || is("turnComplete") {
            self.flush_tool_code(actions, true);
            self.say_rest(actions);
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
                let mut declaration = json!({
                    "name": tool.name,
                    "description": tool.description,
                    "parameters": tool.schema("OBJECT", "STRING"),
                });
                if self.in_background(tool.name) || self.is_silent(tool.name) {
                    declaration["behavior"] = json!("NON_BLOCKING");
                }
                declaration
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
        if let Some(language) = self.language {
            generation["speechConfig"]["languageCode"] = json!(language);
        }
        json!({"setup": {
            "model": self.model,
            "generationConfig": generation,
            // Give the user room to pause mid-sentence without prematurely cutting the turn.
            "realtimeInputConfig": {
                "automaticActivityDetection": {
                    "endOfSpeechSensitivity": "END_SENSITIVITY_LOW",
                    "silenceDurationMs": 1200
                }
            },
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
            LiveClientMsg::Image { mime_type, data, .. } => {
                STANDARD.decode(&data).map_err(|_| "image data is not valid Base64")?;
                let mime = if mime_type.trim().is_empty() { "image/png" } else { mime_type.trim() };
                json!({"media": {"mimeType": mime, "data": data}})
            }
            LiveClientMsg::EndTurn => json!({"audioStreamEnd": true}),
            LiveClientMsg::VideoFrame { mime_type, data } => {
                STANDARD.decode(&data).map_err(|_| "video data is not valid Base64")?;
                let mime = if mime_type.trim().is_empty() { "image/jpeg" } else { mime_type.trim() };
                json!({"video": {"mimeType": mime, "data": data}})
            }
            LiveClientMsg::ScreenStream { .. } | LiveClientMsg::AvatarInteraction { .. } => {
                return Ok(Vec::new())
            }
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
            self.flush_tool_code(&mut actions, true);
            self.say_rest(&mut actions);
        }
        actions.extend(calls.into_iter().flatten().map(|call| {
            Action::Call(ToolCall {
                id: call["id"].as_str().unwrap_or_default().to_owned(),
                name: call["name"].as_str().unwrap_or_default().to_owned(),
                arguments: call["args"].clone(),
            })
        }));
        if let Some(canceled) = event["toolCallCancellation"]["ids"].as_array() {
            if self.canceled.len() + canceled.len() > 256 {
                self.canceled.clear();
            }
            self.canceled
                .extend(canceled.iter().filter_map(|id| id.as_str()).map(Into::into));
        }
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
        let mut answer = json!({"id": call.id, "name": call.name, "response": response});
        if self.is_silent(&call.name) {
            // Silent so changing expression does not trigger a repeated speech turn.
            answer["scheduling"] = json!("SILENT");
        } else if self.in_background(&call.name) {
            // Told once the model has finished its sentence.
            answer["scheduling"] = json!("WHEN_IDLE");
        }
        vec![json!({"toolResponse": {"functionResponses": [answer]}})]
    }
}

const TOOL_CODE_OPEN: &str = "<tool_code>";
const TOOL_CODE_CLOSE: &str = "</tool_code>";

/// Strips leaked `<tool_code>...</tool_code>` blocks from streamed transcripts
/// and returns their bodies so safe calls like `kame_set_expression` can be recovered.
#[derive(Default)]
struct ToolCodeFilter {
    buf: String,
    in_tag: bool,
}

impl ToolCodeFilter {
    fn push(&mut self, chunk: &str) -> (String, Vec<String>) {
        if chunk.is_empty() {
            return (String::new(), Vec::new());
        }
        self.buf.push_str(chunk);
        let mut visible = String::new();
        let mut codes = Vec::new();
        loop {
            if self.in_tag {
                let Some(end) = find_ascii_ci(&self.buf, TOOL_CODE_CLOSE) else { break };
                let body = self.buf[..end].trim();
                if !body.is_empty() {
                    codes.push(body.to_owned());
                }
                self.buf.drain(..end + TOOL_CODE_CLOSE.len());
                self.in_tag = false;
            } else if let Some(start) = find_ascii_ci(&self.buf, TOOL_CODE_OPEN) {
                visible.push_str(&self.buf[..start]);
                self.buf.drain(..start + TOOL_CODE_OPEN.len());
                self.in_tag = true;
            } else {
                let keep = trailing_tag_prefix_len(&self.buf, TOOL_CODE_OPEN);
                let emit = self.buf.len() - keep;
                if emit > 0 {
                    visible.push_str(&self.buf[..emit]);
                    self.buf.drain(..emit);
                }
                break;
            }
        }
        (visible, codes)
    }

    fn flush(&mut self) -> (String, Vec<String>) {
        let rest = std::mem::take(&mut self.buf);
        if self.in_tag {
            self.in_tag = false;
            let body = rest.trim();
            let codes = if body.is_empty() { Vec::new() } else { vec![body.to_owned()] };
            (String::new(), codes)
        } else {
            (rest, Vec::new())
        }
    }
}

fn find_ascii_ci(haystack: &str, needle: &str) -> Option<usize> {
    let h = haystack.as_bytes();
    let n = needle.as_bytes();
    if n.is_empty() || h.len() < n.len() {
        return None;
    }
    h.windows(n.len()).position(|w| w.eq_ignore_ascii_case(n))
}

fn trailing_tag_prefix_len(text: &str, tag: &str) -> usize {
    let bytes = text.as_bytes();
    let tag_bytes = tag.as_bytes();
    let max = bytes.len().min(tag_bytes.len().saturating_sub(1));
    for len in (1..=max).rev() {
        if bytes[bytes.len() - len..].eq_ignore_ascii_case(&tag_bytes[..len]) {
            return len;
        }
    }
    0
}

fn extract_leaked_expression(code: &str) -> Option<String> {
    let idx = code.find(SET_EXPRESSION)?;
    let after = &code[idx + SET_EXPRESSION.len()..];
    let open = after.find('(')?;
    let args = &after[open + 1..];
    let close = args.find(')')?;
    let mut inner = args[..close].trim();
    if let Some(rest) = inner.strip_prefix("expression") {
        let rest = rest.trim_start();
        if let Some(after_eq) = rest.strip_prefix('=') {
            inner = after_eq.trim_start();
        }
    }
    let quote = inner.chars().next().filter(|&c| c == '"' || c == '\'')?;
    let rest = &inner[quote.len_utf8()..];
    let end = rest.find(quote)?;
    let value = rest[..end].trim();
    (!value.is_empty()).then(|| value.to_owned())
}
