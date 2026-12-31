//! Gemini's Live API: <https://ai.google.dev/api/live>.

use super::{
    socket_url, speaker::Splitter, speech, transcript, Action, Dialect, Tool, ToolCall, ToolResult,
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

const BASIC_VOICES: [&str; 8] =
    ["Puck", "Charon", "Kore", "Fenrir", "Aoede", "Leda", "Orus", "Zephyr"];

/// `voice` if `model` can speak with it: only some know the extended library, and
/// the setup of the others fails with one of its voices.
pub fn compatible_voice<'a>(model: &str, voice: Option<&'a str>) -> Option<&'a str> {
    let name = model.strip_prefix("models/").unwrap_or(model);
    let library = ["gemini-live-1", "gemini-4-live"].iter().any(|m| name.starts_with(m));
    voice.filter(|voice| {
        library || BASIC_VOICES.iter().any(|basic| basic.eq_ignore_ascii_case(voice.trim()))
    })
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
    /// Strips tool calls that were written out instead of made from transcripts.
    tool_code: ToolCodeFilter,
    /// Calls of this turn, so that one that was also written out runs once.
    called: Vec<LeakedCall>,
    /// Written-out calls, run at the end of the turn unless a real one comes.
    recovered: Vec<ToolCall>,
    leaked_count: u64,
    /// What the latest session can be resumed with on a new connection.
    handle: Option<String>,
    /// Unset while resuming would lose part of what is going on.
    resumable: bool,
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
            called: Vec::new(),
            recovered: Vec::new(),
            leaked_count: 0,
            handle: None,
            resumable: true,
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

    /// Goes on with the session of an earlier call.
    pub fn with_handle(mut self, handle: Option<String>) -> Self {
        self.handle = handle;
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

    fn recover(&mut self, calls: Vec<LeakedCall>, actions: &mut Vec<Action>) {
        for (name, arguments) in calls {
            if name == SET_EXPRESSION {
                let expression = arguments["expression"].as_str().unwrap_or_default();
                actions.push(Action::Expression(expression.to_owned()));
                continue;
            }
            let call = (name, arguments);
            if self.called.contains(&call) {
                continue;
            }
            self.called.push(call.clone());
            self.leaked_count += 1;
            self.recovered.push(ToolCall {
                id: format!("leaked-{}", self.leaked_count),
                name: call.0.to_owned(),
                arguments: call.1,
            });
        }
    }

    fn run_recovered(&mut self, actions: &mut Vec<Action>) {
        actions.extend(self.recovered.drain(..).map(Action::RecoveredCall));
    }

    /// Notes calls that were really made, which replace written-out ones.
    fn made(&mut self, calls: &[Value]) {
        for call in calls {
            let Some(tool) = TOOLS.iter().find(|t| call["name"] == t.name) else { continue };
            let empty = serde_json::Map::new();
            let arguments = call["args"].as_object().unwrap_or(&empty);
            let made = (tool.name, normalize(tool, arguments));
            self.recovered.retain(|c| c.name != made.0 || c.arguments != made.1);
            self.called.push(made);
        }
    }

    fn flush_tool_code(&mut self, actions: &mut Vec<Action>, speak: bool) {
        let (rest, calls) = self.tool_code.flush();
        self.recover(calls, actions);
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
            self.run_recovered(actions);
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
        let (clean, calls) = self.tool_code.push(said);
        self.recover(calls, actions);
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
            self.run_recovered(actions);
        }
        if is("turnComplete") {
            self.called.clear();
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
        let resumption = match &self.handle {
            Some(handle) => json!({"handle": handle}),
            None => json!({}),
        };
        json!({"setup": {
            "model": self.model,
            // Lets the call go on when the connection reaches its time limit.
            "sessionResumption": resumption,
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
                let mime =
                    if mime_type.trim().is_empty() { "image/jpeg" } else { mime_type.trim() };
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
        let update = &event["sessionResumptionUpdate"];
        if update.is_object() {
            self.resumable = update["resumable"] != false;
            if let Some(handle) = update["newHandle"].as_str().filter(|h| !h.is_empty()) {
                self.handle = Some(handle.to_owned());
            }
        }
        if event["goAway"].is_object() {
            actions.push(Action::GoAway(event["goAway"]["timeLeft"].as_str().and_then(seconds)));
        }
        if event["serverContent"].is_object() {
            self.content(&event["serverContent"], &mut actions);
        }
        let calls = event["toolCall"]["functionCalls"].as_array();
        if calls.is_some() {
            actions.extend(self.take_heard());
            self.flush_tool_code(&mut actions, true);
            self.made(calls.map_or(&[][..], Vec::as_slice));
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
            self.canceled.extend(canceled.iter().filter_map(|id| id.as_str()).map(Into::into));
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

    fn can_resume(&self) -> bool {
        self.handle.is_some()
    }

    fn resumption_handle(&self) -> Option<&str> {
        self.handle.as_deref()
    }

    fn clear_resumption_handle(&mut self) {
        self.handle = None;
    }

    /// 100 ms of silence: without input for two minutes Google ends the session,
    /// and WebSocket pings do not count.
    fn keepalive_event(&self) -> Option<Value> {
        let silence = STANDARD.encode([0u8; 3200]);
        Some(json!({"realtimeInput": {"audio": {"mimeType": "audio/pcm;rate=16000", "data": silence}}}))
    }

    fn safe_to_resume(&self) -> bool {
        self.resumable && !self.answering
    }

    fn reset(&mut self) -> Vec<Action> {
        // Calls written out in the cut turn are dropped with it.
        let (rest, _) = self.tool_code.flush();
        self.spoken.push_str(&rest);
        let transcripts = [self.take_heard(), self.take_spoken()].into_iter().flatten().collect();
        if let Some(sentences) = &mut self.sentences {
            sentences.clear();
        }
        self.answering = false;
        self.resumable = true;
        self.canceled.clear();
        self.called.clear();
        self.recovered.clear();
        transcripts
    }
}

/// A duration as protobuf writes it in JSON, such as `9.5s`.
fn seconds(text: &str) -> Option<Duration> {
    Duration::try_from_secs_f64(text.strip_suffix('s')?.parse().ok()?).ok()
}

const TAGS: [(&str, &str); 2] = [("<tool_code>", "</tool_code>"), ("<tool_call>", "</tool_call>")];
const FENCE: &str = "```";
/// What a written-out call may be dressed in.
const WRAPPERS: [&str; 4] = ["**", "`", "call:", "default_api."];

/// A known tool and its arguments, taken from text.
type LeakedCall = (&'static str, Value);

/// What the text begins with.
enum Found {
    Nothing,
    /// It may become a call once more of it is here.
    Partial,
    /// A block of this length to be passed on as it is.
    Verbatim(usize),
    /// Something of this length to be removed, with the calls in it.
    Leak(usize, Vec<LeakedCall>),
}

/// Strips tool calls that leaked into streamed transcripts, as tags, markdown or
/// plain code, and returns those that are complete and valid.
#[derive(Default)]
struct ToolCodeFilter {
    buf: String,
    /// The last character passed on.
    last: Option<char>,
    /// Something was just removed, which may leave blank lines behind.
    removed: bool,
}

impl ToolCodeFilter {
    fn push(&mut self, chunk: &str) -> (String, Vec<LeakedCall>) {
        self.buf.push_str(chunk);
        self.scan(false)
    }

    fn flush(&mut self) -> (String, Vec<LeakedCall>) {
        let flushed = self.scan(true);
        *self = Self::default();
        flushed
    }

    fn scan(&mut self, end: bool) -> (String, Vec<LeakedCall>) {
        let mut visible = String::new();
        let mut calls = Vec::new();
        loop {
            let mut previous = self.last;
            let found = self.buf.char_indices().find_map(|(at, c)| {
                let in_word = previous.is_some_and(is_word);
                previous = Some(c);
                if !(matches!(c, '<' | '`' | '*') || matches!(c, 'c' | 'd' | 'k') && !in_word) {
                    return None;
                }
                match match_leak(&self.buf[at..], end) {
                    Found::Nothing => None,
                    found => Some((at, found)),
                }
            });
            let Some((at, found)) = found else {
                self.pass(self.buf.len(), &mut visible);
                break;
            };
            self.pass(at, &mut visible);
            match found {
                Found::Nothing | Found::Partial => break,
                Found::Verbatim(len) => self.pass(len, &mut visible),
                Found::Leak(len, leaked) => {
                    self.buf.drain(..len);
                    self.removed = true;
                    calls.extend(leaked);
                }
            }
        }
        (visible, calls)
    }

    fn pass(&mut self, len: usize, visible: &mut String) {
        let mut piece = &self.buf[..len];
        if self.removed && matches!(self.last, None | Some('\n')) {
            piece = piece.trim_start_matches('\n');
        }
        if let Some(last) = piece.chars().next_back() {
            self.last = Some(last);
            self.removed = false;
            visible.push_str(piece);
        }
        self.buf.drain(..len);
    }
}

/// Removes written-out tool calls from a whole text, such as an old transcript.
pub(crate) fn strip_leaked_calls(text: &str) -> String {
    let mut filter = ToolCodeFilter::default();
    let (mut clean, _) = filter.push(text);
    clean.push_str(&filter.flush().0);
    clean.trim().to_owned()
}

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// `end` is set if nothing more will come.
fn match_leak(text: &str, end: bool) -> Found {
    let bytes = text.as_bytes();
    for (open, close) in TAGS {
        let len = bytes.len().min(open.len());
        if !bytes[..len].eq_ignore_ascii_case(&open.as_bytes()[..len]) {
            continue;
        }
        if len < open.len() {
            return if end { Found::Nothing } else { Found::Partial };
        }
        return match find_ascii_ci(&text[len..], close) {
            Some(at) => {
                let calls = calls_within(&text[len..len + at]).unwrap_or_default();
                Found::Leak(len + at + close.len(), calls)
            }
            None if end => Found::Leak(text.len(), calls_within(&text[len..]).unwrap_or_default()),
            None => Found::Partial,
        };
    }
    if let Some(body) = text.strip_prefix(FENCE) {
        let (body, len) = match body.find(FENCE) {
            Some(at) => (&body[..at], at + 2 * FENCE.len()),
            None if end => (body, text.len()),
            None => return Found::Partial,
        };
        return match calls_within(body) {
            Some(calls) => Found::Leak(len, calls),
            None => Found::Verbatim(len),
        };
    }
    if !end && FENCE.starts_with(text) {
        return Found::Partial;
    }
    match match_call(text, end) {
        Found::Partial if end => Found::Nothing,
        found => found,
    }
}

/// The calls in the body of a tag or a code block; `None` if it has no call.
fn calls_within(body: &str) -> Option<Vec<LeakedCall>> {
    if let Ok(json) = serde_json::from_str::<Value>(body.trim()) {
        if let Some(tool) = TOOLS.iter().find(|t| json["name"] == t.name) {
            let arguments = json.get("arguments").or_else(|| json.get("args"));
            let empty = serde_json::Map::new();
            let arguments = arguments.and_then(Value::as_object).unwrap_or(&empty);
            return Some(valid(tool, normalize(tool, arguments)).into_iter().collect());
        }
    }
    let mut found = None;
    let mut done = 0;
    for (at, _) in body.match_indices("kame_") {
        if at < done || body[..at].chars().next_back().is_some_and(is_word) {
            continue;
        }
        if let Found::Leak(len, calls) = match_call(&body[at..], true) {
            found.get_or_insert_with(Vec::new).extend(calls);
            done = at + len;
        }
    }
    found
}

/// A call such as `**kame_x**({...})`, `` `kame_x(a="b")` `` or `call:kame_x{...}`.
fn match_call(text: &str, end: bool) -> Found {
    let mut rest = text;
    let mut open = Vec::new();
    while let Some(wrapper) = WRAPPERS.iter().find(|w| rest.starts_with(**w)) {
        rest = &rest[wrapper.len()..];
        if matches!(*wrapper, "**" | "`") {
            open.push(*wrapper);
        }
    }
    if !rest.is_empty() && WRAPPERS.iter().any(|w| w.starts_with(rest)) {
        return Found::Partial;
    }
    let name_len = rest.find(|c| !is_word(c)).unwrap_or(rest.len());
    let (name, after) = rest.split_at(name_len);
    if after.is_empty() && TOOLS.iter().any(|t| t.name.starts_with(name)) {
        return Found::Partial;
    }
    let Some(tool) = TOOLS.iter().find(|t| t.name == name) else { return Found::Nothing };
    rest = after.trim_start_matches([' ', '\t']);
    while let Some(wrapper) = open.last() {
        let Some(after) = rest.strip_prefix(wrapper) else { break };
        rest = after.trim_start_matches([' ', '\t']);
        open.pop();
    }
    if !rest.starts_with(['(', '{']) {
        let may_follow = rest.is_empty() || open.last().is_some_and(|w| w.starts_with(rest));
        return if may_follow { Found::Partial } else { Found::Nothing };
    }
    let Some(close) = closing_bracket(rest) else {
        return match end {
            false => Found::Partial,
            true if looks_like_arguments(&rest[1..]) => Found::Leak(text.len(), Vec::new()),
            true => Found::Nothing,
        };
    };
    let inner = &rest[1..close];
    let arguments = parse_arguments(tool, inner);
    if arguments.is_none() && !looks_like_arguments(inner) {
        return Found::Nothing;
    }
    rest = &rest[close + 1..];
    while let Some(wrapper) = open.pop() {
        match rest.strip_prefix(wrapper) {
            Some(after) => rest = after,
            None if !end && wrapper.starts_with(rest) => return Found::Partial,
            None => {}
        }
    }
    let calls = arguments.and_then(|arguments| valid(tool, arguments));
    Found::Leak(text.len() - rest.len(), calls.into_iter().collect())
}

/// Where the bracket that `text` begins with is closed.
fn closing_bracket(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    let mut quote = None;
    let mut escaped = false;
    let mut previous = ' ';
    for (at, c) in text.char_indices() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == q {
                quote = None;
                previous = c;
            }
            continue;
        }
        match c {
            // Not an apostrophe in the middle of words.
            '"' | '\'' if "({[,:=".contains(previous) => quote = Some(c),
            '(' | '{' | '[' => depth += 1,
            ')' | '}' | ']' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => {}
        }
        if !c.is_whitespace() {
            previous = c;
        }
    }
    None
}

/// Tells a broken call from words in brackets after the name of a tool.
fn looks_like_arguments(inner: &str) -> bool {
    let inner = inner.trim_start();
    let after_key = inner.trim_start_matches(is_word);
    inner.contains(['"', '=', '{'])
        || inner.starts_with('\'')
        || after_key.len() < inner.len() && after_key.starts_with(':')
}

/// Takes JSON, object literals of JavaScript and keyword arguments of Python.
fn parse_arguments(tool: &Tool, inner: &str) -> Option<Value> {
    let mut text = inner.trim();
    if let Some(object) = text.strip_prefix('{').and_then(|t| t.strip_suffix('}')) {
        text = object.trim();
    }
    if let Ok(map) = serde_json::from_str(&format!("{{{text}}}")) {
        return Some(normalize(tool, &map));
    }
    if tool.name == SET_EXPRESSION {
        if let Some((value, rest)) = quoted(text) {
            if rest.trim_matches([' ', ',']).is_empty() {
                return Some(json!({"expression": value}));
            }
        }
    }
    let mut map = serde_json::Map::new();
    loop {
        text = text.trim_start_matches(|c: char| c.is_whitespace() || c == ',');
        if text.is_empty() {
            return Some(normalize(tool, &map));
        }
        let (key, rest) = quoted(text).unwrap_or_else(|| {
            let (key, rest) = text.split_at(text.find(|c| !is_word(c)).unwrap_or(text.len()));
            (key.to_owned(), rest)
        });
        let rest = rest.trim_start().strip_prefix([':', '='])?.trim_start();
        if key.is_empty() {
            return None;
        }
        let (value, rest) = match quoted(rest) {
            Some((value, rest)) => (Value::String(value), rest),
            None => {
                let (bare, rest) = rest.split_at(rest.find(',').unwrap_or(rest.len()));
                let bare = bare.trim();
                if bare.is_empty() || bare.starts_with(['"', '\'', '{', '[']) {
                    return None;
                }
                let value = match bare {
                    "null" | "None" => Value::Null,
                    bare => Value::String(bare.to_owned()),
                };
                (value, rest)
            }
        };
        let rest = rest.trim_start();
        if !rest.is_empty() && !rest.starts_with(',') {
            return None;
        }
        map.insert(key, value);
        text = rest;
    }
}

/// The string that `text` begins with, in either kind of quotes, and what follows it.
fn quoted(text: &str) -> Option<(String, &str)> {
    let mut chars = text.char_indices();
    let (_, quote) = chars.next().filter(|&(_, c)| c == '"' || c == '\'')?;
    let mut value = String::new();
    while let Some((at, c)) = chars.next() {
        if c == quote {
            return Some((value, &text[at + 1..]));
        }
        if c != '\\' {
            value.push(c);
            continue;
        }
        match chars.next()?.1 {
            'n' => value.push('\n'),
            't' => value.push('\t'),
            'r' => value.push('\r'),
            'u' => {
                let hex: String = chars.by_ref().take(4).map(|(_, c)| c).collect();
                value.push(u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32)?);
            }
            other => value.push(other),
        }
    }
    None
}

/// Only the parameters of the tool, all as text like its schema says.
fn normalize(tool: &Tool, arguments: &serde_json::Map<String, Value>) -> Value {
    let known = tool.parameters.iter().filter_map(|(name, ..)| {
        let value = match arguments.get(*name)? {
            Value::String(text) => text.clone(),
            value @ (Value::Number(_) | Value::Bool(_)) => value.to_string(),
            _ => return None,
        };
        Some(((*name).to_owned(), Value::String(value)))
    });
    Value::Object(known.collect())
}

fn valid(tool: &Tool, arguments: Value) -> Option<LeakedCall> {
    let complete =
        tool.parameters.iter().filter(|(.., required)| *required).all(|(name, ..)| {
            arguments[*name].as_str().is_some_and(|value| !value.trim().is_empty())
        });
    complete.then_some((tool.name, arguments))
}

fn find_ascii_ci(haystack: &str, needle: &str) -> Option<usize> {
    let h = haystack.as_bytes();
    let n = needle.as_bytes();
    if n.is_empty() || h.len() < n.len() {
        return None;
    }
    h.windows(n.len()).position(|w| w.eq_ignore_ascii_case(n))
}
