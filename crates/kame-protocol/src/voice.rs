use crate::Role;
use serde::{Deserialize, Serialize};

/// How speech is turned into text and back.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VoiceSettings {
    /// `browser`, `local_whisper`, `openai_api` or `google_api`.
    pub stt_backend: String,
    /// `browser`, `macos_say`, `local_piper`, `openai_api`, `edge_tts`,
    /// `custom_http` or `custom_cmd`.
    pub tts_backend: String,
    /// `off`, `push_to_talk` or `hands_free_vad`.
    pub voice_mode: String,
    pub auto_speak_reply: bool,
    /// `ko`, `en` or `auto`.
    pub language: String,
    /// A voice of the TTS backend; `None` is its default.
    pub voice_id: Option<String>,
    /// 1.0 is the normal speed of a voice; from 0.5 to 2.5.
    #[serde(default = "default_speech_rate")]
    pub speech_rate: f32,
    /// An endpoint that takes the same requests as OpenAI's `/v1/audio/speech`.
    #[serde(default)]
    pub custom_tts_url: Option<String>,
    /// A program with arguments that writes an audio file, with the placeholders
    /// `{text}`, `{out}`, `{rate}` and `{voice}`. It is not run by a shell.
    #[serde(default)]
    pub custom_tts_cmd: Option<String>,
    /// Who talks on `/ws/voice/live`: `off`, `gemini_live` or `openai_realtime`.
    #[serde(default = "default_live_backend")]
    pub live_backend: String,
    /// A model of the live backend; `None` is its default.
    #[serde(default)]
    pub live_model: Option<String>,
    /// Used by a live call once the primary model or key fails.
    #[serde(default)]
    pub live_fallback_model: Option<String>,
    /// A built-in voice of the live backend; `None` is its default.
    #[serde(default)]
    pub live_voice: Option<String>,
    /// Whose voice a Gemini Live call is heard in: `model` or `tts`, the one of
    /// these settings.
    #[serde(default = "default_live_output")]
    pub live_output: String,
    /// A live call with nothing said for this long is ended; 0 never ends it.
    #[serde(default = "default_live_idle_minutes")]
    pub live_idle_minutes: u32,
    /// Whether a key only for Gemini Live calls is saved; the key is never sent.
    #[serde(default)]
    pub live_google_key_set: bool,
    /// Whether a key only for OpenAI Realtime calls is saved; the key is never sent.
    #[serde(default)]
    pub live_openai_key_set: bool,
    /// Whether a key is saved that Gemini Live calls fall back to; it is never sent.
    #[serde(default)]
    pub live_google_fallback_key_set: bool,
    /// Whether a key is saved that OpenAI Realtime calls fall back to; it is never sent.
    #[serde(default)]
    pub live_openai_fallback_key_set: bool,
    /// Whether this node uses its own live settings rather than the Main Host's.
    #[serde(default)]
    pub live_override: bool,
    /// Default AI profile id/name or provider used for live voice computer-use tasks.
    #[serde(default)]
    pub live_computer_use_ai: Option<String>,
    /// Default model used for live voice computer-use tasks; `None` uses the AI's default.
    #[serde(default)]
    pub live_computer_use_model: Option<String>,
    /// Default reasoning effort (`low`, `medium`, `high`, `max`) for computer-use tasks.
    #[serde(default)]
    pub live_computer_use_effort: Option<String>,
    /// Optional character name used for live voice calls.
    #[serde(default)]
    pub live_character_name: Option<String>,
    /// Optional personality / tone instructions for live voice calls.
    #[serde(default)]
    pub live_character_persona: Option<String>,
    /// What the on-screen character looks like, so that the AI knows itself.
    #[serde(default)]
    pub live_character_appearance: Option<String>,
}

/// The live settings that every server takes from the Main Host. API keys, the
/// looks of the character and computer use stay with each server.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SharedLiveSettings {
    #[serde(default = "default_live_backend")]
    pub live_backend: String,
    #[serde(default)]
    pub live_model: Option<String>,
    #[serde(default)]
    pub live_fallback_model: Option<String>,
    #[serde(default)]
    pub live_voice: Option<String>,
    #[serde(default = "default_live_output")]
    pub live_output: String,
    #[serde(default = "default_live_idle_minutes")]
    pub live_idle_minutes: u32,
    #[serde(default)]
    pub live_character_name: Option<String>,
    #[serde(default)]
    pub live_character_persona: Option<String>,
}

impl From<VoiceSettings> for SharedLiveSettings {
    fn from(settings: VoiceSettings) -> Self {
        Self {
            live_backend: settings.live_backend,
            live_model: settings.live_model,
            live_fallback_model: settings.live_fallback_model,
            live_voice: settings.live_voice,
            live_output: settings.live_output,
            live_idle_minutes: settings.live_idle_minutes,
            live_character_name: settings.live_character_name,
            live_character_persona: settings.live_character_persona,
        }
    }
}

/// What a server has of its Main Host for live calls.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LiveSyncStatus {
    /// `false` on the Main Host itself, which has nothing to take.
    pub follows_hub: bool,
    /// Whether the latest attempt worked; `None` before the first one.
    pub hub_reachable: Option<bool>,
    /// Why it did not.
    pub error: Option<String>,
    /// When the settings were last taken, in RFC 3339.
    pub synced_at: Option<String>,
    /// Whether there are settings to use while the Main Host is away.
    pub cached: bool,
    pub settings: Option<SharedLiveSettings>,
    /// When the latest calls were last exchanged.
    pub calls_synced_at: Option<String>,
    pub calls_error: Option<String>,
}

/// The longest wait that can be set before an idle live call is ended.
pub const MAX_LIVE_IDLE_MINUTES: u32 = 120;

fn default_speech_rate() -> f32 {
    1.25
}

fn default_live_backend() -> String {
    "off".into()
}

fn default_live_output() -> String {
    "model".into()
}

fn default_live_idle_minutes() -> u32 {
    10
}

/// Fields left out are unchanged; an empty `voice_id`, `custom_tts_url`,
/// `custom_tts_cmd`, `live_model`, `live_fallback_model`, `live_voice` or live API
/// key clears it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UpdateVoiceSettings {
    pub stt_backend: Option<String>,
    pub tts_backend: Option<String>,
    pub voice_mode: Option<String>,
    pub auto_speak_reply: Option<bool>,
    pub language: Option<String>,
    pub voice_id: Option<String>,
    /// Values outside of 0.5 to 2.5 are moved to the nearest one allowed.
    pub speech_rate: Option<f32>,
    pub custom_tts_url: Option<String>,
    pub custom_tts_cmd: Option<String>,
    pub live_backend: Option<String>,
    pub live_model: Option<String>,
    #[serde(default)]
    pub live_fallback_model: Option<String>,
    #[serde(default)]
    pub live_voice: Option<String>,
    #[serde(default)]
    pub live_output: Option<String>,
    /// Values above `MAX_LIVE_IDLE_MINUTES` are lowered to it.
    #[serde(default)]
    pub live_idle_minutes: Option<u32>,
    /// Used by Gemini Live calls before the key of the Google provider.
    #[serde(default)]
    pub live_google_api_key: Option<String>,
    /// Used by OpenAI Realtime calls before the key of the OpenAI provider.
    #[serde(default)]
    pub live_openai_api_key: Option<String>,
    /// Used by a Gemini Live call once the primary key or model fails.
    #[serde(default)]
    pub live_google_fallback_api_key: Option<String>,
    /// Used by an OpenAI Realtime call once the primary key or model fails.
    #[serde(default)]
    pub live_openai_fallback_api_key: Option<String>,
    #[serde(default)]
    pub live_override: Option<bool>,
    #[serde(default)]
    pub live_computer_use_ai: Option<String>,
    #[serde(default)]
    pub live_computer_use_model: Option<String>,
    #[serde(default)]
    pub live_computer_use_effort: Option<String>,
    #[serde(default)]
    pub live_character_name: Option<String>,
    #[serde(default)]
    pub live_character_persona: Option<String>,
    #[serde(default)]
    pub live_character_appearance: Option<String>,
}

/// A voice that can be chosen for a TTS backend.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VoiceOption {
    /// The `voice_id` to save.
    pub id: String,
    pub name: String,
    /// Such as `ko_KR`; `multi` for any, empty if not known.
    pub language: String,
    /// The `tts_backend` it belongs to.
    pub backend: String,
    /// Whether the voice is on this machine or, for an online one, what it needs:
    /// the `edge-tts` program or the API key.
    pub installed: bool,
    /// True for a user-cloned voice that can be deleted.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_cloned: bool,
    /// True when the TTS server offers a direct sample preview clip.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub has_preview: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CloneVoiceRequest {
    pub name: String,
    pub audio_base64: String,
    #[serde(default)]
    pub filename: Option<String>,
    #[serde(default)]
    pub language: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CloneVoiceResponse {
    pub voice: VoiceOption,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VoiceList {
    pub voices: Vec<VoiceOption>,
    /// Where to put Piper models (`.onnx` with its `.onnx.json`).
    pub voices_dir: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranscribeRequest {
    pub audio_base64: String,
    /// Such as `audio/webm;codecs=opus`.
    pub mime_type: String,
    /// Defaults to the language in the settings.
    pub language: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranscribeResponse {
    pub text: String,
    /// The backend that did the work.
    pub backend: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpeakRequest {
    /// May be Markdown; code is not read out.
    pub text: String,
    /// Defaults to the voice in the settings.
    pub voice_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpeakResponse {
    pub mime_type: String,
    pub audio_base64: String,
    /// What is actually said, which may be shorter than the text.
    pub spoken_text: String,
    /// The backend that did the work.
    pub backend: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VoiceTestResult {
    pub stt_ok: bool,
    pub stt_message: String,
    pub tts_ok: bool,
    pub tts_message: String,
}

/// Client → server messages on `/ws/voice/live`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LiveClientMsg {
    /// Add shared context without asking the model to reply.
    SilentContext { text: String },
    /// Hand desktop actions to Direct Computer Use while the call stays connected.
    SpectatorMode { active: bool },
    /// Base64 of 16-bit little-endian PCM, 16 kHz mono.
    Audio { data: String },
    /// Something typed instead of said. It is answered right away.
    Text { text: String },
    /// An image dropped or pasted during the call.
    Image {
        mime_type: String,
        data: String,
        #[serde(default)]
        name: Option<String>,
    },
    /// Nothing more is said for now, such as when the microphone is turned off.
    EndTurn,
    /// Base64 of one frame of the shared screen, about one a second.
    VideoFrame { mime_type: String, data: String },
    /// `false` once the user stops sharing or the screen cannot be captured.
    ScreenStream { active: bool },
    /// The user did something to the on-screen character: `drag_start` or `click`.
    #[serde(rename = "avatar_interaction")]
    AvatarInteraction { kind: String },
    Music {
        /// `ended`, `next`, `pause`, `resume`, `stop`, `volume`, `autoplay`, `shuffle_queue`, or `play_playlist`.
        action: String,
        #[serde(default)]
        track_id: Option<String>,
        #[serde(default)]
        playlist_id: Option<String>,
        #[serde(default)]
        shuffle: Option<bool>,
        #[serde(default)]
        start_index: Option<usize>,
        #[serde(default)]
        volume: Option<f32>,
        #[serde(default)]
        autoplay: Option<bool>,
    },
}

/// Server → client messages on `/ws/voice/live`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LiveServerMsg {
    /// The first message, unless it is an `error`. Audio is heard from now on.
    Ready { backend: String, model: String, sample_rate: u32 },
    /// Base64 of 16-bit little-endian PCM, mono.
    Audio { data: String, sample_rate: u32 },
    /// All that was said in a turn, or until it was interrupted.
    Transcript { role: Role, text: String },
    /// The user began to speak: audio that was not played yet is to be dropped.
    Interrupted,
    ToolStatus {
        name: String,
        /// `running` or `done`.
        status: String,
        /// The result or error, once it is `done`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        summary: Option<String>,
    },
    /// Base64 of a whole audio file that says a part of the answer, instead of
    /// `audio`. Only for clients that asked for it with `speech=1`.
    Speech { mime_type: String, data: String },
    /// Sets the on-screen Live2D avatar's expression or reaction.
    Expression { expression: String },
    /// Tells the client to start or stop sharing its screen.
    ScreenStream { active: bool },
    /// Tells the client to enable or disable hands-free Direct Computer Use mode.
    DirectCu {
        active: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        focus: Option<bool>,
    },
    /// Whether what the user says is being written to a note, and for which
    /// project or node, if that is known yet.
    NoteRecording {
        active: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<String>,
    },
    /// A note was written to the Live Box, or the AI put a file there. A note that
    /// is written again is announced again, with the same id.
    FileAdded { file: LiveFileItem },
    /// Controls YouTube Music playback mixed on the client alongside live voice.
    Music {
        /// `play`, `pause`, `resume`, `stop`, `autoplay`, `queue` or `volume`.
        action: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        track_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        channel: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        duration_secs: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        volume: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        autoplay: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        url: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        playlist_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        playlist_name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        queue_index: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        queue_len: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        queue_shuffled: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        queue_items: Option<Vec<MusicQueueEntry>>,
    },
    /// The call was ended cleanly (for example, the AI hung up when asked).
    Ended,
    /// The connection is closed afterwards if it cannot go on.
    Error { message: String },
}

/// Summary of one track in the active music playback queue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MusicQueueEntry {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
}

/// A dictated note or shared file in the Live Box.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveFileItem {
    /// `note:<file name>` for a dictated note, or else a UUID.
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub title: Option<String>,
    /// `note` (Markdown) or `file`.
    pub kind: String,
    /// `dictation`, `ai` or `user`.
    pub source: String,
    pub mime_type: String,
    pub size_bytes: u64,
    /// In RFC 3339.
    pub created_at: String,
    /// In RFC 3339.
    pub updated_at: String,
    /// The name of the project it is meant for or comes from.
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub node: Option<String>,
    /// The start of a text.
    #[serde(default)]
    pub preview: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveFileDetail {
    pub item: LiveFileItem,
    /// `None` if it is not text or larger than 512 KB.
    #[serde(default)]
    pub text: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UploadLiveFile {
    pub name: String,
    pub mime_type: String,
    pub data_base64: String,
    #[serde(default)]
    pub title: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UpdateLiveFile {
    pub content: String,
}

/// Hands a file of the Live Box to an AI, by default the main one of this server.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DispatchLiveFileRequest {
    #[serde(default)]
    pub project_id: Option<String>,
    /// Defaults to the node of the project.
    #[serde(default)]
    pub node_id: Option<String>,
    /// `chat` (the default) or `worker`.
    #[serde(default)]
    pub mode: Option<String>,
    #[serde(default)]
    pub instruction: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DispatchLiveFileResponse {
    /// `chat` or `worker`.
    pub mode: String,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub worker_id: Option<String>,
    /// For the user.
    pub message: String,
}

/// A live voice call that was recorded.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveCallSummary {
    pub id: String,
    pub backend: String,
    pub model: String,
    pub started_at: String,
    pub ended_at: Option<String>,
    /// Why it ended, if not by hanging up.
    pub end_reason: Option<String>,
    pub entry_count: i64,
    /// The start of the first thing said.
    pub preview: Option<String>,
}

/// Something said or done in a live call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveCallEntry {
    pub id: i64,
    /// `transcript` or `tool`.
    pub kind: String,
    /// `user` or `assistant`, for a transcript.
    pub role: Option<String>,
    pub tool_name: Option<String>,
    pub text: String,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveCallDetail {
    pub call: LiveCallSummary,
    pub entries: Vec<LiveCallEntry>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    #[test]
    fn live_messages_are_tagged() {
        for (message, expected) in [
            (
                json!({"type": "audio", "data": "AAA="}),
                LiveClientMsg::Audio { data: "AAA=".into() },
            ),
            (json!({"type": "text", "text": "hi"}), LiveClientMsg::Text { text: "hi".into() }),
            (json!({"type": "end_turn"}), LiveClientMsg::EndTurn),
            (
                json!({"type": "video_frame", "mime_type": "image/jpeg", "data": "AAA="}),
                LiveClientMsg::VideoFrame { mime_type: "image/jpeg".into(), data: "AAA=".into() },
            ),
            (
                json!({"type": "screen_stream", "active": false}),
                LiveClientMsg::ScreenStream { active: false },
            ),
            (
                json!({"type": "avatar_interaction", "kind": "drag_start"}),
                LiveClientMsg::AvatarInteraction { kind: "drag_start".into() },
            ),
        ] {
            assert_eq!(serde_json::from_value::<LiveClientMsg>(message).unwrap(), expected);
        }
        let tool = |status: &str, summary: Option<&str>| LiveServerMsg::ToolStatus {
            name: "t".into(),
            status: status.into(),
            summary: summary.map(Into::into),
        };
        let to_json = |message: LiveServerMsg| -> Value { serde_json::to_value(message).unwrap() };
        assert_eq!(to_json(LiveServerMsg::Interrupted), json!({"type": "interrupted"}));
        assert_eq!(
            to_json(LiveServerMsg::Transcript { role: Role::Assistant, text: "네".into() }),
            json!({"type": "transcript", "role": "assistant", "text": "네"})
        );
        assert_eq!(
            to_json(LiveServerMsg::Speech { mime_type: "audio/wav".into(), data: "AAA=".into() }),
            json!({"type": "speech", "mime_type": "audio/wav", "data": "AAA="})
        );
        assert_eq!(
            to_json(LiveServerMsg::Expression { expression: "angry".into() }),
            json!({"type": "expression", "expression": "angry"})
        );
        assert_eq!(
            to_json(LiveServerMsg::ScreenStream { active: true }),
            json!({"type": "screen_stream", "active": true})
        );
        assert_eq!(
            to_json(LiveServerMsg::NoteRecording { active: true, target: Some("kame".into()) }),
            json!({"type": "note_recording", "active": true, "target": "kame"})
        );
        assert_eq!(
            to_json(LiveServerMsg::NoteRecording { active: false, target: None }),
            json!({"type": "note_recording", "active": false})
        );
        assert_eq!(
            to_json(tool("running", None)),
            json!({"type": "tool_status", "name": "t", "status": "running"})
        );
        assert_eq!(to_json(tool("done", Some("ok")))["summary"], "ok");
    }

    #[test]
    fn added_files_are_tagged_and_optional_fields_may_be_missing() {
        let file = json!({
            "id": "note:a.md", "name": "a.md", "kind": "note", "source": "dictation",
            "mime_type": "text/markdown", "size_bytes": 3,
            "created_at": "2026-12-31T00:00:00Z", "updated_at": "2026-12-31T00:00:00Z",
        });
        let item: LiveFileItem = serde_json::from_value(file).unwrap();
        assert_eq!((&item.title, &item.project, &item.preview), (&None, &None, &None));
        let message = serde_json::to_value(LiveServerMsg::FileAdded { file: item.clone() }).unwrap();
        assert_eq!((&message["type"], &message["file"]), (&json!("file_added"), &json!(item)));
        assert_eq!(
            serde_json::from_value::<DispatchLiveFileRequest>(json!({})).unwrap(),
            DispatchLiveFileRequest::default()
        );
    }

    #[test]
    fn settings_of_older_servers_have_no_live_backend() {
        let settings: VoiceSettings = serde_json::from_value(json!({
            "stt_backend": "browser", "tts_backend": "browser", "voice_mode": "off",
            "auto_speak_reply": false, "language": "auto", "voice_id": null,
        }))
        .unwrap();
        assert_eq!((settings.live_backend.as_str(), settings.live_model), ("off", None));
        assert_eq!(settings.live_voice, None);
        assert_eq!(settings.live_idle_minutes, 10);
        assert_eq!(settings.live_output, "model");
        assert_eq!(settings.live_character_appearance, None);
        assert!(!settings.live_google_key_set && !settings.live_openai_key_set);
        assert!(!settings.live_google_fallback_key_set && !settings.live_openai_fallback_key_set);
        assert!(!settings.live_override);
    }
}
