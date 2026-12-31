//! Speech for the UI and messengers: the settings, and the API keys that the
//! engine in `kame-voice` works with.

use crate::{
    error::{AppError, Result},
    live_sync, remote,
    voice_live::{gemini, LIVE_BACKENDS, LIVE_OUTPUTS},
    AppState, Core,
};
use axum::{
    extract::{DefaultBodyLimit, Path as UrlPath, State},
    http::StatusCode,
    routing::{get, post},
    Json, Router,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use kame_protocol::*;
use kame_voice::{
    ApiAccess, ApiKeys, VoiceError, LANGUAGES, STT_BACKENDS, TTS_BACKENDS, VOICE_MODES,
};
use reqwest::Method;
use serde::{Deserialize, Serialize};
use sqlx::{sqlite::SqliteRow, Row};
use std::path::PathBuf;

const MAX_AUDIO_BODY: usize = 24 * 1024 * 1024;
const MAX_AVATAR_BODY: usize = 8 * 1024 * 1024;
const DESCRIBE_PROMPT: &str =
    "이 이미지는 화면에 떠 있는 캐릭터다. 머리, 눈, 의상, 장신구, 전체적인 분위기를 중심으로 외형을 \
     한국어 2~4문장으로 간결하게 묘사해라. 마크다운이나 서론 없이 묘사만 평문으로 쓰고, 배경은 언급하지 마라.";

/// Relative to `/api/v1`.
pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/voice/settings", get(get_settings).put(put_settings))
        .route("/voice/transcribe", post(transcribe).layer(DefaultBodyLimit::max(MAX_AUDIO_BODY)))
        .route("/voice/speak", post(speak))
        .route("/voice/test", post(test))
        .route("/voice/voices", get(voices))
        .route("/voice/clone", post(clone_voice).layer(DefaultBodyLimit::max(MAX_AUDIO_BODY)))
        .route("/voice/voices/{id}", axum::routing::delete(delete_voice))
        .route("/voice/voices/{id}/preview", get(preview_voice))
        .route(
            "/voice/describe-avatar",
            post(describe_avatar).layer(DefaultBodyLimit::max(MAX_AVATAR_BODY)),
        )
        .route("/voice/live-voices", get(live_voices))
        .route("/voice/live-defaults", get(live_defaults))
        .route("/nodes/{id}/voice/settings", get(get_node_settings).put(put_node_settings))
}

async fn get_node_settings(
    State(core): State<AppState>,
    UrlPath(id): UrlPath<String>,
) -> Result<Json<VoiceSettings>> {
    match remote::of(&core, &id).await? {
        Some(remote) => {
            let reply = remote.send(remote.request(Method::GET, "/voice/settings")).await?;
            Ok(Json(remote.decode(reply)?))
        }
        None => get_settings(State(core)).await,
    }
}

async fn put_node_settings(
    State(core): State<AppState>,
    UrlPath(id): UrlPath<String>,
    Json(change): Json<UpdateVoiceSettings>,
) -> Result<Json<VoiceSettings>> {
    match remote::of(&core, &id).await? {
        Some(remote) => {
            let request = remote.request(Method::PUT, "/voice/settings").json(&change);
            Ok(Json(remote.decode(remote.send(request).await?)?))
        }
        None => put_settings(State(core), Json(change)).await,
    }
}

/// What a node without its own live settings takes from the Main Host.
#[derive(Serialize, Deserialize)]
pub(crate) struct LiveDefaults {
    pub(crate) settings: SharedLiveSettings,
}

/// For other nodes, which use their own API keys.
async fn live_defaults(State(core): State<AppState>) -> Result<Json<LiveDefaults>> {
    Ok(Json(LiveDefaults { settings: load(&core).await?.into() }))
}

/// The live settings and keys in use here: this node's own if it overrides
/// them, else with what all share taken from the Main Host it follows. The keys
/// are always this node's own.
pub(crate) async fn effective_live(core: &Core) -> Result<(VoiceSettings, ApiKeys)> {
    let mut settings = load(core).await?;
    if !settings.live_override {
        if let Some(hub) = live_sync::shared_settings(core).await? {
            settings = VoiceSettings {
                live_backend: hub.live_backend,
                live_model: hub.live_model,
                live_fallback_model: hub.live_fallback_model,
                live_voice: hub.live_voice,
                live_output: hub.live_output,
                live_idle_minutes: hub.live_idle_minutes,
                live_character_name: hub.live_character_name,
                live_character_persona: hub.live_character_persona,
                ..settings
            };
        }
    }
    Ok((settings, live_api_keys(core).await?))
}

async fn get_settings(State(core): State<AppState>) -> Result<Json<VoiceSettings>> {
    Ok(Json(load(&core).await?))
}

async fn put_settings(
    State(core): State<AppState>,
    Json(change): Json<UpdateVoiceSettings>,
) -> Result<Json<VoiceSettings>> {
    for (field, value, known) in [
        ("stt_backend", &change.stt_backend, &STT_BACKENDS[..]),
        ("tts_backend", &change.tts_backend, &TTS_BACKENDS),
        ("voice_mode", &change.voice_mode, &VOICE_MODES),
        ("language", &change.language, &LANGUAGES),
        ("live_backend", &change.live_backend, &LIVE_BACKENDS),
        ("live_output", &change.live_output, &LIVE_OUTPUTS),
    ] {
        if value.as_deref().is_some_and(|value| !known.contains(&value)) {
            let known = known.join(", ");
            return Err(AppError::bad_request(format!("{field} must be one of: {known}")));
        }
    }
    let filled = |value: &'_ Option<String>| value.clone().filter(|v| !v.trim().is_empty());
    if let Some(url) = filled(&change.custom_tts_url) {
        kame_voice::check_speech_url(&url)?;
    }
    if let Some(template) = filled(&change.custom_tts_cmd) {
        kame_voice::check_command(&template)?;
    }
    if let Some(effort) = filled(&change.live_computer_use_effort) {
        if !EFFORT_LEVELS.contains(&effort.trim()) {
            return Err(AppError::bad_request(format!(
                "live_computer_use_effort must be one of: {}",
                EFFORT_LEVELS.join(", ")
            )));
        }
    }
    seed(&core).await?;
    sqlx::query(
        "UPDATE voice_settings SET
            stt_backend = COALESCE(?1, stt_backend),
            tts_backend = COALESCE(?2, tts_backend),
            voice_mode = COALESCE(?3, voice_mode),
            auto_speak_reply = COALESCE(?4, auto_speak_reply),
            language = COALESCE(?5, language),
            voice_id = CASE WHEN ?6 IS NULL THEN voice_id ELSE NULLIF(?6, '') END,
            speech_rate = COALESCE(?7, speech_rate),
            custom_tts_url =
                CASE WHEN ?8 IS NULL THEN custom_tts_url ELSE NULLIF(?8, '') END,
            custom_tts_cmd =
                CASE WHEN ?9 IS NULL THEN custom_tts_cmd ELSE NULLIF(?9, '') END,
            live_backend = COALESCE(?10, live_backend),
            live_model = CASE WHEN ?11 IS NULL THEN live_model ELSE NULLIF(?11, '') END,
            live_idle_minutes = COALESCE(?12, live_idle_minutes),
            live_google_api_key =
                CASE WHEN ?13 IS NULL THEN live_google_api_key ELSE NULLIF(?13, '') END,
            live_openai_api_key =
                CASE WHEN ?14 IS NULL THEN live_openai_api_key ELSE NULLIF(?14, '') END,
            live_override = COALESCE(?15, live_override),
            live_voice = CASE WHEN ?16 IS NULL THEN live_voice ELSE NULLIF(?16, '') END,
            live_computer_use_ai =
                CASE WHEN ?17 IS NULL THEN live_computer_use_ai ELSE NULLIF(?17, '') END,
            live_computer_use_model =
                CASE WHEN ?18 IS NULL THEN live_computer_use_model ELSE NULLIF(?18, '') END,
            live_computer_use_effort =
                CASE WHEN ?19 IS NULL THEN live_computer_use_effort ELSE NULLIF(?19, '') END,
            live_character_name =
                CASE WHEN ?20 IS NULL THEN live_character_name ELSE NULLIF(?20, '') END,
            live_character_persona =
                CASE WHEN ?21 IS NULL THEN live_character_persona ELSE NULLIF(?21, '') END,
            live_output = COALESCE(?22, live_output),
            live_character_appearance =
                CASE WHEN ?23 IS NULL THEN live_character_appearance ELSE NULLIF(?23, '') END,
            live_fallback_model =
                CASE WHEN ?24 IS NULL THEN live_fallback_model ELSE NULLIF(?24, '') END,
            live_google_fallback_api_key =
                CASE WHEN ?25 IS NULL THEN live_google_fallback_api_key ELSE NULLIF(?25, '') END,
            live_openai_fallback_api_key =
                CASE WHEN ?26 IS NULL THEN live_openai_fallback_api_key ELSE NULLIF(?26, '') END
         WHERE id = 'default'",
    )
    .bind(change.stt_backend)
    .bind(change.tts_backend)
    .bind(change.voice_mode)
    .bind(change.auto_speak_reply)
    .bind(change.language)
    .bind(change.voice_id.as_deref().map(str::trim))
    .bind(change.speech_rate.map(kame_voice::clamp_rate))
    .bind(change.custom_tts_url.as_deref().map(str::trim))
    .bind(change.custom_tts_cmd.as_deref().map(str::trim))
    .bind(change.live_backend)
    .bind(change.live_model.as_deref().map(str::trim))
    .bind(change.live_idle_minutes.map(|minutes| minutes.min(MAX_LIVE_IDLE_MINUTES)))
    .bind(change.live_google_api_key.as_deref().map(str::trim))
    .bind(change.live_openai_api_key.as_deref().map(str::trim))
    .bind(change.live_override)
    .bind(change.live_voice.as_deref().map(str::trim))
    .bind(change.live_computer_use_ai.as_deref().map(str::trim))
    .bind(change.live_computer_use_model.as_deref().map(str::trim))
    .bind(change.live_computer_use_effort.as_deref().map(str::trim))
    .bind(change.live_character_name.as_deref().map(str::trim))
    .bind(change.live_character_persona.as_deref().map(str::trim))
    .bind(change.live_output)
    .bind(change.live_character_appearance.as_deref().map(str::trim))
    .bind(change.live_fallback_model.as_deref().map(str::trim))
    .bind(change.live_google_fallback_api_key.as_deref().map(str::trim))
    .bind(change.live_openai_fallback_api_key.as_deref().map(str::trim))
    .execute(&core.store.db)
    .await?;
    Ok(Json(load(&core).await?))
}

async fn transcribe(
    State(core): State<AppState>,
    Json(body): Json<TranscribeRequest>,
) -> Result<Json<TranscribeResponse>> {
    let audio = STANDARD
        .decode(body.audio_base64.trim())
        .map_err(|_| AppError::bad_request("audio_base64 is not valid Base64"))?;
    Ok(Json(hear(&core, &audio, &body.mime_type, body.language.as_deref()).await?))
}

async fn speak(
    State(core): State<AppState>,
    Json(body): Json<SpeakRequest>,
) -> Result<Json<SpeakResponse>> {
    Ok(Json(say(&core, &body.text, body.voice_id).await?))
}

async fn test(State(core): State<AppState>) -> Result<Json<VoiceTestResult>> {
    let (settings, keys) = (load(&core).await?, api_keys(&core).await?);
    Ok(Json(kame_voice::test(&settings, &keys, &voices_dir(&core)).await))
}

async fn voices(State(core): State<AppState>) -> Result<Json<VoiceList>> {
    let dir = std::path::absolute(voices_dir(&core)).map_err(VoiceError::Io)?;
    // So that there is a place to put models into.
    tokio::fs::create_dir_all(&dir).await.map_err(VoiceError::Io)?;
    let mut voices = kame_voice::voices(&api_keys(&core).await?, &dir).await;
    if let Ok(settings) = load(&core).await {
        if let Some(url) = settings.custom_tts_url.as_deref().map(str::trim).filter(|u| !u.is_empty())
        {
            voices.extend(kame_voice::custom_voices(url).await);
        }
    }
    Ok(Json(VoiceList { voices, voices_dir: dir.to_string_lossy().into_owned() }))
}

/// The Korean and Japanese voices Gemini Live offers beyond its basic ones.
async fn live_voices(State(core): State<AppState>) -> Result<Json<Vec<gemini::LibraryVoice>>> {
    let keys = live_api_keys(&core).await?;
    let key = keys.google.key.ok_or_else(|| {
        AppError::new(
            StatusCode::NOT_IMPLEMENTED,
            "Gemini API 키를 저장하면 한국어·일본어 목소리를 불러옵니다.",
        )
    })?;
    let voices = gemini::list_library_voices(keys.google.base_url.as_deref(), &key).await;
    Ok(Json(voices.map_err(|e| AppError::new(StatusCode::BAD_GATEWAY, e))?))
}

/// What the on-screen character looks like, in words that a live call can use.
async fn describe_avatar(
    State(core): State<AppState>,
    Json(body): Json<DescribeAvatarRequest>,
) -> Result<Json<DescribeAvatarResponse>> {
    let (mime_type, data) = (body.mime_type.trim(), body.data.trim());
    if !mime_type.starts_with("image/") {
        return Err(AppError::bad_request("mime_type must be an image type"));
    }
    if data.is_empty() || STANDARD.decode(data).is_err() {
        return Err(AppError::bad_request("data is not valid Base64"));
    }
    let keys = live_api_keys(&core).await?;
    let key = keys.google.key.ok_or_else(|| {
        AppError::bad_request(
            "캐릭터 외형을 분석하려면 Gemini API 키가 필요합니다. 설정 → 음성에서 키를 저장하세요.",
        )
    })?;
    let description =
        gemini::describe_image(keys.google.base_url.as_deref(), &key, mime_type, data, DESCRIBE_PROMPT)
            .await
            .map_err(|e| AppError::new(StatusCode::BAD_GATEWAY, e))?;
    Ok(Json(DescribeAvatarResponse { description }))
}

async fn custom_url(core: &Core) -> Result<String> {
    let settings = load(core).await?;
    settings
        .custom_tts_url
        .map(|u| u.trim().to_owned())
        .filter(|u| !u.is_empty())
        .ok_or_else(|| AppError::bad_request("custom_tts_url is not set"))
}

async fn clone_voice(
    State(core): State<AppState>,
    Json(body): Json<CloneVoiceRequest>,
) -> Result<Json<CloneVoiceResponse>> {
    let url = custom_url(&core).await?;
    let name = body.name.trim();
    if name.is_empty() {
        return Err(AppError::bad_request("name is required"));
    }
    let voice = kame_voice::custom_clone(
        &url,
        name,
        body.audio_base64.trim(),
        body.filename.as_deref(),
        body.language.as_deref(),
    )
    .await?;
    Ok(Json(CloneVoiceResponse { voice }))
}

async fn delete_voice(
    State(core): State<AppState>,
    UrlPath(id): UrlPath<String>,
) -> Result<StatusCode> {
    let url = custom_url(&core).await?;
    if !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
        return Err(AppError::bad_request("invalid voice id"));
    }
    kame_voice::custom_delete_voice(&url, &id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn preview_voice(
    State(core): State<AppState>,
    UrlPath(id): UrlPath<String>,
) -> Result<axum::response::Response> {
    let url = custom_url(&core).await?;
    if !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
        return Err(AppError::bad_request("invalid voice id"));
    }
    let (content_type, audio) = kame_voice::custom_voice_preview(&url, &id).await?;
    Ok(axum::response::Response::builder()
        .status(StatusCode::OK)
        .header(axum::http::header::CONTENT_TYPE, content_type)
        .body(axum::body::Body::from(audio))
        .map_err(|e| AppError::internal(e.to_string()))?)
}

/// Where the user puts Piper models.
pub(crate) fn voices_dir(core: &Core) -> PathBuf {
    core.store.data_dir().join("voices")
}

/// What is said in a recording, such as a voice message.
#[allow(dead_code)] // For the Discord gateway.
pub(crate) async fn transcribe_audio(core: &Core, bytes: &[u8], mime: &str) -> Result<String> {
    Ok(hear(core, bytes, mime, None).await?.text)
}

/// The text as audio, with the voice in the settings.
#[allow(dead_code)] // For the Discord gateway.
pub(crate) async fn synthesize_speech(core: &Core, text: &str) -> Result<SpeakResponse> {
    say(core, text, None).await
}

async fn hear(
    core: &Core,
    audio: &[u8],
    mime_type: &str,
    language: Option<&str>,
) -> Result<TranscribeResponse> {
    let (settings, keys) = (load(core).await?, api_keys(core).await?);
    Ok(kame_voice::transcribe(&settings, &keys, audio, mime_type, language).await?)
}

async fn say(core: &Core, text: &str, voice_id: Option<String>) -> Result<SpeakResponse> {
    let (mut settings, keys) = (load(core).await?, api_keys(core).await?);
    settings.voice_id = voice_id.filter(|v| !v.trim().is_empty()).or(settings.voice_id);
    let speech = kame_voice::synthesize(&settings, &keys, &voices_dir(core), text).await?;
    Ok(SpeakResponse {
        mime_type: speech.mime_type,
        audio_base64: STANDARD.encode(&speech.audio),
        spoken_text: speech.spoken_text,
        backend: speech.backend.into(),
    })
}

/// The keys of the AI providers, each with the server it was saved for. A key of
/// an OpenAI-compatible server must not reach OpenAI, nor the other way round.
pub(crate) async fn api_keys(core: &Core) -> Result<ApiKeys> {
    let access = async |provider| -> Result<ApiAccess> {
        let saved = core.store.provider_settings(provider).await?;
        let key = kame_ai::effective_key(core.providers.as_ref(), provider, &saved);
        Ok(ApiAccess { key, base_url: saved.base_url })
    };
    Ok(ApiKeys { openai: access(Provider::Openai).await?, google: access(Provider::Google).await? })
}

/// The keys for live calls: those saved only for them, else those of the AI
/// providers, else the environment's.
pub(crate) async fn live_api_keys(core: &Core) -> Result<ApiKeys> {
    let (google, openai): (Option<String>, Option<String>) = sqlx::query_as(
        "SELECT live_google_api_key, live_openai_api_key FROM voice_settings WHERE id = 'default'",
    )
    .fetch_optional(&core.store.db)
    .await?
    .unwrap_or_default();
    let providers = api_keys(core).await?;
    Ok(ApiKeys {
        google: prefer_live_key(google, providers.google),
        openai: prefer_live_key(openai, providers.openai),
    })
}

/// The keys that live calls fall back to, always at the provider's own server.
pub(crate) async fn live_fallback_api_keys(core: &Core) -> Result<ApiKeys> {
    let (google, openai): (Option<String>, Option<String>) = sqlx::query_as(
        "SELECT live_google_fallback_api_key, live_openai_fallback_api_key
         FROM voice_settings WHERE id = 'default'",
    )
    .fetch_optional(&core.store.db)
    .await?
    .unwrap_or_default();
    let access = |key| ApiAccess { key, base_url: None };
    Ok(ApiKeys { google: access(google), openai: access(openai) })
}

/// A key saved only for live calls goes to the provider's own server, never to
/// the server the provider's key was saved for.
fn prefer_live_key(live: Option<String>, provider: ApiAccess) -> ApiAccess {
    match live {
        Some(key) => ApiAccess { key: Some(key), base_url: None },
        None => provider,
    }
}

pub(crate) async fn load(core: &Core) -> Result<VoiceSettings> {
    seed(core).await?;
    Ok(sqlx::query("SELECT * FROM voice_settings WHERE id = 'default'")
        .try_map(|r: SqliteRow| {
            Ok(VoiceSettings {
                stt_backend: r.try_get("stt_backend")?,
                tts_backend: r.try_get("tts_backend")?,
                voice_mode: r.try_get("voice_mode")?,
                auto_speak_reply: r.try_get("auto_speak_reply")?,
                language: r.try_get("language")?,
                voice_id: r.try_get("voice_id")?,
                speech_rate: r.try_get("speech_rate")?,
                custom_tts_url: r.try_get("custom_tts_url")?,
                custom_tts_cmd: r.try_get("custom_tts_cmd")?,
                live_backend: r.try_get("live_backend")?,
                live_model: r.try_get("live_model")?,
                live_fallback_model: r.try_get("live_fallback_model")?,
                live_voice: r.try_get("live_voice")?,
                live_output: r.try_get("live_output")?,
                live_idle_minutes: r.try_get("live_idle_minutes")?,
                live_google_key_set: r
                    .try_get::<Option<String>, _>("live_google_api_key")?
                    .is_some(),
                live_openai_key_set: r
                    .try_get::<Option<String>, _>("live_openai_api_key")?
                    .is_some(),
                live_google_fallback_key_set: r
                    .try_get::<Option<String>, _>("live_google_fallback_api_key")?
                    .is_some(),
                live_openai_fallback_key_set: r
                    .try_get::<Option<String>, _>("live_openai_fallback_api_key")?
                    .is_some(),
                live_override: r.try_get("live_override")?,
                live_computer_use_ai: r.try_get("live_computer_use_ai")?,
                live_computer_use_model: r.try_get("live_computer_use_model")?,
                live_computer_use_effort: r.try_get("live_computer_use_effort")?,
                live_character_name: r.try_get("live_character_name")?,
                live_character_persona: r.try_get("live_character_persona")?,
                live_character_appearance: r.try_get("live_character_appearance")?,
            })
        })
        .fetch_one(&core.store.db)
        .await?)
}

/// Creates the settings with the defaults for this platform if there are none.
async fn seed(core: &Core) -> Result<()> {
    let tts = if cfg!(target_os = "macos") { "macos_say" } else { "browser" };
    sqlx::query(
        "INSERT OR IGNORE INTO voice_settings (id, stt_backend, tts_backend)
         VALUES ('default', 'browser', ?)",
    )
    .bind(tts)
    .execute(&core.store.db)
    .await?;
    Ok(())
}

impl From<VoiceError> for AppError {
    fn from(error: VoiceError) -> Self {
        let status = match &error {
            VoiceError::Invalid(_) => StatusCode::BAD_REQUEST,
            VoiceError::NotAvailable(_) => StatusCode::NOT_IMPLEMENTED,
            VoiceError::Failed(_) => StatusCode::BAD_GATEWAY,
            VoiceError::Timeout(_) => StatusCode::GATEWAY_TIMEOUT,
            VoiceError::Io(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        Self::new(status, error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::Bytes, http::HeaderMap};
    use kame_ai::AiConfig;
    use serde_json::{json, Value};

    async fn serve(app: Router) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await });
        format!("http://{address}")
    }

    struct Api(String, AppState, #[allow(dead_code)] tempfile::TempDir);

    impl Api {
        async fn start() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let ai = AiConfig { secrets: Default::default(), pricing: Default::default() };
            let core = Core::open(dir.path(), "t".into(), Box::new(ai)).await.unwrap();
            Self(serve(crate::router(core.clone())).await, core, dir)
        }
        async fn call(&self, method: &str, path: &str, body: Value) -> (u16, Value) {
            let reply = reqwest::Client::new()
                .request(method.parse().unwrap(), format!("{}/api/v1{path}", self.0))
                .bearer_auth("t")
                .json(&body)
                .send()
                .await
                .unwrap();
            (reply.status().as_u16(), reply.json().await.unwrap_or_default())
        }
    }

    #[tokio::test]
    async fn settings() {
        let api = Api::start().await;
        let tts = if cfg!(target_os = "macos") { "macos_say" } else { "browser" };
        let mut expected = json!({
            "stt_backend": "browser", "tts_backend": tts, "voice_mode": "off",
            "auto_speak_reply": false, "language": "auto", "voice_id": null,
            "speech_rate": 1.25, "custom_tts_url": null, "custom_tts_cmd": null,
            "live_backend": "off", "live_model": null, "live_fallback_model": null,
            "live_voice": null, "live_idle_minutes": 10,
            "live_output": "model",
            "live_google_key_set": false, "live_openai_key_set": false,
            "live_google_fallback_key_set": false, "live_openai_fallback_key_set": false,
            "live_override": false,
            "live_computer_use_ai": null, "live_computer_use_model": null,
            "live_computer_use_effort": null,
            "live_character_name": null, "live_character_persona": null,
            "live_character_appearance": null,
        });
        assert_eq!(api.call("GET", "/voice/settings", json!({})).await, (200, expected.clone()));

        let change = json!({"stt_backend": "google_api", "voice_mode": "push_to_talk",
            "auto_speak_reply": true, "language": "ko", "voice_id": " Yuna ", "speech_rate": 1.1,
            "custom_tts_url": "http://localhost:8880/v1/audio/speech",
            "custom_tts_cmd": "tts --out {out} {text}",
            "live_backend": "gemini_live", "live_model": "gemini-x",
            "live_fallback_model": "gemini-y", "live_voice": "Kore", "live_idle_minutes": 30,
            "live_output": "tts",
            "live_computer_use_ai": "claude", "live_computer_use_model": "sonnet",
            "live_computer_use_effort": "low",
            "live_character_name": "카메", "live_character_persona": "친절하고 유쾌한 말투로 답한다.",
            "live_character_appearance": "은발에 파란 눈이다."});
        for (field, value) in change.as_object().unwrap() {
            expected[field] = value.clone();
        }
        expected["voice_id"] = json!("Yuna");
        assert_eq!(api.call("PUT", "/voice/settings", change).await, (200, expected.clone()));
        for (field, bad) in [
            ("stt_backend", "x"),
            ("tts_backend", ""),
            ("voice_mode", "on"),
            ("language", "xx"),
            ("live_backend", "siri"),
            ("live_output", "speaker"),
            ("live_computer_use_effort", "extreme"),
            ("custom_tts_url", "file:///etc/passwd"),
            ("custom_tts_cmd", "sh -c 'tts {text}'"),
        ] {
            let (status, error) = api.call("PUT", "/voice/settings", json!({field: bad})).await;
            assert_eq!(status, 400, "{field}");
            assert!(error["error"].as_str().unwrap().contains(field), "{error}");
        }
        let clear = json!({"voice_id": "", "custom_tts_url": " ", "custom_tts_cmd": "",
            "live_model": "", "live_fallback_model": "",
            "live_voice": "", "live_computer_use_ai": "", "live_computer_use_model": "",
            "live_computer_use_effort": "", "live_character_name": "", "live_character_persona": "",
            "live_character_appearance": "",
            "speech_rate": 99, "live_idle_minutes": 999});
        let (_, saved) = api.call("PUT", "/voice/settings", clear).await;
        for field in [
            "voice_id",
            "custom_tts_url",
            "custom_tts_cmd",
            "live_model",
            "live_fallback_model",
            "live_voice",
            "live_computer_use_ai",
            "live_computer_use_model",
            "live_computer_use_effort",
            "live_character_name",
            "live_character_persona",
            "live_character_appearance",
        ] {
            expected[field] = Value::Null;
        }
        expected["speech_rate"] = json!(2.5);
        expected["live_idle_minutes"] = json!(120);
        assert_eq!(saved, expected);
        assert_eq!(api.call("GET", "/voice/settings", json!({})).await.1, expected);
    }

    #[tokio::test]
    async fn live_override_round_trips_through_the_node_route() {
        let api = Api::start().await;
        let path = format!("/nodes/{}/voice/settings", api.1.local_node_id);
        assert_eq!(api.call("GET", &path, json!({})).await.1["live_override"], false);
        let change = json!({"live_override": true, "live_backend": "openai_realtime",
            "live_openai_api_key": "o-live"});
        let (status, saved) = api.call("PUT", &path, change).await;
        assert_eq!((status, &saved["live_override"]), (200, &json!(true)));
        assert_eq!(api.call("GET", &path, json!({})).await.1, saved);
        assert_eq!(api.call("GET", "/voice/settings", json!({})).await.1, saved);

        let (settings, keys) = effective_live(&api.1).await.unwrap();
        assert_eq!(
            (settings.live_backend.as_str(), settings.live_override),
            ("openai_realtime", true)
        );
        assert_eq!(keys.openai.key.as_deref(), Some("o-live"));
        let (_, defaults) = api.call("GET", "/voice/live-defaults", json!({})).await;
        assert!(!defaults.to_string().contains("o-live"), "{defaults}");
        assert_eq!(defaults["settings"]["live_backend"], "openai_realtime");

        let (_, saved) = api.call("PUT", &path, json!({"live_override": false})).await;
        assert_eq!(saved["live_override"], false);
        // Without a Main Host to follow, this node's own settings are used.
        let (settings, _) = effective_live(&api.1).await.unwrap();
        assert_eq!(settings.live_backend, "openai_realtime");
    }

    #[tokio::test]
    async fn the_main_host_shares_only_common_live_settings() {
        let (hub, api) = (Api::start().await, Api::start().await);
        let of_hub = json!({"live_backend": "gemini_live", "live_character_name": "카메",
            "live_character_appearance": "hub", "live_google_api_key": "hub",
            "live_computer_use_ai": "hub", "live_computer_use_effort": "max"});
        hub.call("PUT", "/voice/settings", of_hub).await;
        let own = json!({"live_character_name": "own", "live_character_appearance": "own",
            "live_google_api_key": "own", "live_computer_use_ai": "own"});
        api.call("PUT", "/voice/settings", own).await;
        let follow = async |url: &str| {
            let config = json!({"main_host_url": url, "main_host_token": "t"});
            assert_eq!(api.call("PUT", "/failover/config", config).await.0, 200);
        };
        // Away before anything was taken: its own settings.
        follow("http://127.0.0.1:1").await;
        let (settings, _) = effective_live(&api.1).await.unwrap();
        assert_eq!(settings.live_character_name.as_deref(), Some("own"));

        follow(&hub.0).await;
        let online = effective_live(&api.1).await.unwrap();
        follow("http://127.0.0.1:1").await;
        let cached = effective_live(&api.1).await.unwrap();
        for (settings, keys) in [online, cached] {
            assert_eq!(settings.live_backend, "gemini_live");
            assert_eq!(settings.live_character_name.as_deref(), Some("카메"));
            assert_eq!(settings.live_character_appearance.as_deref(), Some("own"));
            assert_eq!(settings.live_computer_use_ai.as_deref(), Some("own"));
            assert_eq!(settings.live_computer_use_effort, None);
            assert_eq!(keys.google.key.as_deref(), Some("own"));
        }
    }

    #[tokio::test]
    async fn live_api_keys_are_saved_but_never_shown() {
        let api = Api::start().await;
        let keys = json!({"live_google_api_key": " g-live ", "live_openai_api_key": "o-live"});
        let (status, saved) = api.call("PUT", "/voice/settings", keys).await;
        assert_eq!(status, 200);
        assert_eq!(
            (saved["live_google_key_set"].clone(), saved["live_openai_key_set"].clone()),
            (json!(true), json!(true))
        );
        let (_, shown) = api.call("GET", "/voice/settings", json!({})).await;
        for reply in [&saved, &shown] {
            let text = reply.to_string();
            assert!(!text.contains("g-live") && !text.contains("o-live"), "{text}");
            assert!(reply.get("live_google_api_key").is_none(), "{text}");
        }
        let live = live_api_keys(&api.1).await.unwrap();
        assert_eq!(
            (live.google.key.as_deref(), live.openai.key.as_deref()),
            (Some("g-live"), Some("o-live"))
        );

        // Left out is unchanged; empty clears.
        let (_, kept) = api.call("PUT", "/voice/settings", json!({"language": "ko"})).await;
        assert_eq!(kept["live_google_key_set"], true);
        let clear = json!({"live_google_api_key": "", "live_openai_api_key": " "});
        let (_, cleared) = api.call("PUT", "/voice/settings", clear).await;
        assert_eq!(
            (cleared["live_google_key_set"].clone(), cleared["live_openai_key_set"].clone()),
            (json!(false), json!(false))
        );
        let live = live_api_keys(&api.1).await.unwrap();
        assert_eq!((live.google.key, live.openai.key), (None, None));
    }

    #[tokio::test]
    async fn live_fallback_api_keys_are_saved_but_never_shown() {
        let api = Api::start().await;
        let set = |settings: &Value| {
            ["live_google_fallback_key_set", "live_openai_fallback_key_set"]
                .map(|field| settings[field].as_bool().unwrap())
        };
        let saved_keys = async || {
            let keys = live_fallback_api_keys(&api.1).await.unwrap();
            assert_eq!((keys.google.base_url, keys.openai.base_url), (None, None));
            (keys.google.key, keys.openai.key)
        };
        assert_eq!(saved_keys().await, (None, None));

        let keys = json!({"live_google_fallback_api_key": " g-spare ",
            "live_openai_fallback_api_key": "o-spare"});
        let (status, saved) = api.call("PUT", "/voice/settings", keys).await;
        assert_eq!((status, set(&saved)), (200, [true, true]));
        // The primary keys are others.
        assert_eq!(saved["live_google_key_set"], false);
        let (_, shown) = api.call("GET", "/voice/settings", json!({})).await;
        let (_, defaults) = api.call("GET", "/voice/live-defaults", json!({})).await;
        for reply in [&saved, &shown, &defaults] {
            assert!(!reply.to_string().contains("-spare"), "{reply}");
        }
        assert!(!defaults.to_string().contains("fallback_key"), "{defaults}");
        assert_eq!(saved_keys().await, (Some("g-spare".into()), Some("o-spare".into())));

        // Left out is unchanged; empty clears.
        let (_, kept) = api.call("PUT", "/voice/settings", json!({"language": "ko"})).await;
        assert_eq!(set(&kept), [true, true]);
        let clear = json!({"live_google_fallback_api_key": " "});
        let (_, cleared) = api.call("PUT", "/voice/settings", clear).await;
        assert_eq!(set(&cleared), [false, true]);
        assert_eq!(saved_keys().await, (None, Some("o-spare".into())));
    }

    #[tokio::test]
    async fn live_keys_come_before_those_of_the_providers() {
        let api = Api::start().await;
        let provider = json!({"api_key": "sk-provider", "base_url": "http://localhost:1/v1"});
        assert_eq!(api.call("PUT", "/settings/providers/openai", provider).await.0, 200);
        let live = live_api_keys(&api.1).await.unwrap();
        assert_eq!(live.openai.key.as_deref(), Some("sk-provider"));
        assert_eq!(live.openai.base_url.as_deref(), Some("http://localhost:1/v1"));

        api.call("PUT", "/voice/settings", json!({"live_openai_api_key": "sk-live"})).await;
        let live = live_api_keys(&api.1).await.unwrap();
        assert_eq!(live.openai.key.as_deref(), Some("sk-live"));
        // Not to the server the provider's key is for.
        assert_eq!(live.openai.base_url, None);
        // STT and TTS still use the provider's key.
        assert_eq!(api_keys(&api.1).await.unwrap().openai.key.as_deref(), Some("sk-provider"));
    }

    #[tokio::test]
    async fn describes_the_avatar() {
        let api = Api::start().await;
        let path = "/voice/describe-avatar";
        let image = json!({"mime_type": "image/jpeg", "data": "AAA="});
        // Without a key, unless the environment of the test has one.
        if live_api_keys(&api.1).await.unwrap().google.key.is_none() {
            let (status, error) = api.call("POST", path, image.clone()).await;
            assert_eq!(status, 400);
            assert!(error["error"].as_str().unwrap().contains("API 키"), "{error}");
        }

        let app = Router::new().route(
            "/v1beta/models/{call}",
            post(|UrlPath(call): UrlPath<String>, headers: HeaderMap, Json(body): Json<Value>| async move {
                assert_eq!(call, "gemini-flash-latest:generateContent");
                assert_eq!(headers["x-goog-api-key"], "g-key");
                let parts = &body["contents"][0]["parts"];
                if parts[0]["inlineData"]["data"] == "AAAA" {
                    let error = json!({"error": {"message": "quota"}});
                    return (StatusCode::TOO_MANY_REQUESTS, Json(error));
                }
                assert_eq!(parts[0]["inlineData"], json!({"mimeType": "image/jpeg", "data": "AAA="}));
                assert!(parts[1]["text"].as_str().unwrap().contains("외형"));
                let parts = json!([{"text": " 은발에 "}, {"text": "파란 눈이다.\n"}]);
                (StatusCode::OK, Json(json!({"candidates": [{"content": {"parts": parts}}]})))
            }),
        );
        let provider = json!({"api_key": "g-key", "base_url": serve(app).await});
        assert_eq!(api.call("PUT", "/settings/providers/google", provider).await.0, 200);
        assert_eq!(
            api.call("POST", path, image).await,
            (200, json!({"description": "은발에 파란 눈이다."}))
        );
        let (status, error) =
            api.call("POST", path, json!({"mime_type": "image/jpeg", "data": "AAAA"})).await;
        assert_eq!(status, 502);
        assert!(error["error"].as_str().unwrap().contains("quota"), "{error}");
        for bad in [
            json!({"mime_type": "text/html", "data": "AAA="}),
            json!({"mime_type": "image/png", "data": "%"}),
            json!({"mime_type": "image/png", "data": ""}),
        ] {
            assert_eq!(api.call("POST", path, bad).await.0, 400);
        }
    }

    #[test]
    fn without_a_live_key_the_provider_access_is_kept() {
        let provider = ApiAccess { key: Some("env".into()), base_url: Some("http://x".into()) };
        let kept = prefer_live_key(None, provider);
        assert_eq!(
            (kept.key.as_deref(), kept.base_url.as_deref()),
            (Some("env"), Some("http://x"))
        );
    }

    #[tokio::test]
    async fn lists_voices() {
        let api = Api::start().await;
        let dir = api.2.path().join("voices");
        let list = async || {
            let (status, list) = api.call("GET", "/voice/voices", json!({})).await;
            assert_eq!(status, 200, "{list}");
            serde_json::from_value::<VoiceList>(list).unwrap()
        };
        let before = list().await;
        assert_eq!(PathBuf::from(&before.voices_dir), dir);
        std::fs::write(dir.join("ko_KR-mine.onnx"), "").unwrap();
        let after = list().await;
        let find = |list: &VoiceList, backend: &str, id: &str| {
            list.voices.iter().find(|v| v.backend == backend && v.id == id).cloned()
        };
        assert_eq!(find(&before, "local_piper", "ko_KR-mine"), None);
        let mine = find(&after, "local_piper", "ko_KR-mine").unwrap();
        assert!(mine.installed && mine.language == "ko_KR");
        assert_eq!(find(&after, "edge_tts", "ko-KR-SunHiNeural").unwrap().language, "ko_KR");
        assert!(find(&after, "openai_api", "shimmer").is_some());
        let first = &after.voices[0];
        assert!(first.language.starts_with("ko"), "{first:?}");
        #[cfg(target_os = "macos")]
        assert_eq!(first.backend, "macos_say");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn speaks_with_a_custom_command() {
        let api = Api::start().await;
        let change = json!({"tts_backend": "custom_cmd", "speech_rate": 1.5,
            "custom_tts_cmd": "sh -c 'echo \"$1 $KAME_TTS_TEXT\" > {out}' tts {rate}"});
        assert_eq!(api.call("PUT", "/voice/settings", change).await.0, 200);
        let (status, said) = api.call("POST", "/voice/speak", json!({"text": "**$(id)**"})).await;
        assert_eq!((status, &said["backend"]), (200, &json!("custom_cmd")), "{said}");
        let audio = STANDARD.decode(said["audio_base64"].as_str().unwrap()).unwrap();
        assert_eq!(String::from_utf8(audio).unwrap(), "1.5 $(id)\n");
    }

    #[tokio::test]
    async fn speech_uses_the_saved_provider() {
        let allowed = |headers: &HeaderMap| headers["authorization"] == "Bearer sk-voice";
        let app = Router::new()
            .route("/v1/models", get(|| async { "{}" }))
            .route(
                "/v1/audio/transcriptions",
                post(move |headers: HeaderMap, body: Bytes| async move {
                    assert!(allowed(&headers));
                    Json(json!({"text": format!("{} bytes", body.len() / 1_000_000)}))
                })
                .layer(DefaultBodyLimit::disable()),
            )
            .route(
                "/v1/audio/speech",
                post(move |headers: HeaderMap, Json(body): Json<Value>| async move {
                    assert!(allowed(&headers));
                    format!("{}:{}", body["voice"], body["input"])
                }),
            );
        let base = serve(app).await + "/v1";
        let api = Api::start().await;
        let provider = json!({"api_key": "sk-voice", "base_url": base});
        assert_eq!(api.call("PUT", "/settings/providers/openai", provider).await.0, 200);
        let backends = json!({"stt_backend": "openai_api", "tts_backend": "openai_api"});
        assert_eq!(api.call("PUT", "/voice/settings", backends).await.0, 200);

        // Larger than other requests may be.
        let audio = STANDARD.encode(vec![7; 17_000_000]);
        let body = json!({"audio_base64": audio, "mime_type": "audio/webm;codecs=opus"});
        let (status, heard) = api.call("POST", "/voice/transcribe", body).await;
        assert_eq!((status, heard), (200, json!({"text": "17 bytes", "backend": "openai_api"})));

        let body = json!({"text": "# 안녕", "voice_id": "nova"});
        let (status, said) = api.call("POST", "/voice/speak", body).await;
        assert_eq!((status, &said["spoken_text"]), (200, &json!("안녕")), "{said}");
        assert_eq!(said["mime_type"], "audio/mpeg");
        let audio = STANDARD.decode(said["audio_base64"].as_str().unwrap()).unwrap();
        assert_eq!(String::from_utf8(audio).unwrap(), r#""nova":"안녕""#);

        let (status, result) = api.call("POST", "/voice/test", json!({})).await;
        assert_eq!(
            (status, &result["stt_ok"], &result["tts_ok"]),
            (200, &json!(true), &json!(true))
        );

        // What messengers call.
        let text = transcribe_audio(&api.1, b"x", "audio/ogg").await.unwrap();
        assert_eq!(text, "0 bytes");
        assert_eq!(synthesize_speech(&api.1, "hi").await.unwrap().backend, "openai_api");

        for (path, body) in [
            ("/voice/transcribe", json!({"audio_base64": "%", "mime_type": "audio/wav"})),
            ("/voice/transcribe", json!({"audio_base64": "eA==", "mime_type": "text/html"})),
            ("/voice/speak", json!({"text": "---"})),
        ] {
            assert_eq!(api.call("POST", path, body).await.0, 400, "{path}");
        }
    }
}
