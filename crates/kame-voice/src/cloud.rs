//! The HTTP side of the OpenAI and Gemini backends.

use crate::{tts::audio_type, ApiAccess, ApiKeys, Result, VoiceError};
use base64::{engine::general_purpose::STANDARD, Engine};
use reqwest::{
    header::CONTENT_TYPE, multipart, redirect::Policy, Client, RequestBuilder, Response, Url,
};
use serde_json::{json, Value};
use std::time::Duration;

const OPENAI: &str = "https://api.openai.com/v1";
const GOOGLE: &str = "https://generativelanguage.googleapis.com";
const GEMINI_MODEL: &str = "gemini-flash-latest";
const TIMEOUT: Duration = Duration::from_secs(120);
const PROMPT: &str = "Transcribe this audio accurately. Return only the transcription.";

pub async fn openai_transcribe(
    keys: &ApiKeys,
    audio: &[u8],
    mime_type: &str,
    extension: &str,
    language: Option<&str>,
) -> Result<String> {
    let part = multipart::Part::bytes(audio.to_vec())
        // The format is told from the name.
        .file_name(format!("audio.{extension}"))
        .mime_str(mime_type)
        .map_err(|_| VoiceError::Invalid(format!("not a MIME type: {mime_type}")))?;
    let mut form = multipart::Form::new().text("model", "whisper-1").part("file", part);
    if let Some(language) = language {
        form = form.text("language", language.to_owned());
    }
    let request = openai(&keys.openai, |client, base| {
        client.post(format!("{base}/audio/transcriptions")).multipart(form)
    })?;
    let reply: Value = json_body(send(request, "OpenAI").await?, "OpenAI").await?;
    match reply["text"].as_str() {
        Some(text) => Ok(text.trim().to_owned()),
        None => Err(VoiceError::Failed("OpenAI answered without a transcription".into())),
    }
}

fn speech_body(text: &str, voice: Option<&str>, rate: f32) -> Value {
    // Without the digits that only come from the conversion to `f64`.
    let speed = (f64::from(rate.clamp(0.25, 4.0)) * 100.0).round() / 100.0;
    let voice = voice.unwrap_or("alloy");
    json!({"model": "tts-1", "voice": voice, "input": text, "speed": speed})
}

/// The MIME type and the audio.
pub async fn openai_speak(
    keys: &ApiKeys,
    text: &str,
    voice: Option<&str>,
    rate: f32,
) -> Result<(String, Vec<u8>)> {
    let body = speech_body(text, voice, rate);
    let request = openai(&keys.openai, |client, base| {
        client.post(format!("{base}/audio/speech")).json(&body)
    })?;
    let reply = send(request, "OpenAI").await?;
    // Compatible servers may prefer another format.
    let mime_type = reply.headers().get(CONTENT_TYPE).and_then(|v| v.to_str().ok());
    let mime_type = mime_type.filter(|m| m.starts_with("audio/")).unwrap_or("audio/mpeg");
    let mime_type = mime_type.to_owned();
    let audio = reply.bytes().await.map_err(|e| unreachable("OpenAI", e))?;
    Ok((mime_type, audio.into()))
}

/// Whether this can be the address of a speech server.
pub fn check_speech_url(url: &str) -> Result<()> {
    speech_url(url).map(drop)
}

/// The address is that of the endpoint, but the base URL of an API will do.
fn speech_url(url: &str) -> Result<Url> {
    let url = url.trim().trim_end_matches('/');
    let url = if url.ends_with("/v1") { format!("{url}/audio/speech") } else { url.to_owned() };
    Url::parse(&url)
        .ok()
        .filter(|url| matches!(url.scheme(), "http" | "https"))
        .ok_or_else(|| VoiceError::Invalid("custom_tts_url must be an http(s) address".into()))
}

/// Base URL of a custom TTS server, derived from its `/v1/audio/speech` address.
fn custom_base_url(url: &str) -> Result<Url> {
    let trimmed = url.trim().trim_end_matches('/');
    let base = trimmed
        .strip_suffix("/v1/audio/speech")
        .or_else(|| trimmed.strip_suffix("/audio/speech"))
        .or_else(|| trimmed.strip_suffix("/v1"))
        .unwrap_or(trimmed);
    Url::parse(base)
        .ok()
        .filter(|u| matches!(u.scheme(), "http" | "https"))
        .ok_or_else(|| VoiceError::Invalid("custom_tts_url must be an http(s) address".into()))
}

/// Lists voices offered by a custom HTTP TTS server's `/v1/voices` endpoint.
/// Returns an empty list if the server does not support `/v1/voices`.
pub async fn custom_voices(url: &str) -> Vec<kame_protocol::VoiceOption> {
    let Ok(base) = custom_base_url(url) else { return Vec::new() };
    let Ok(http) = Client::builder().redirect(Policy::none()).timeout(Duration::from_secs(5)).build()
    else {
        return Vec::new();
    };
    let endpoint = format!("{}/v1/voices", base.as_str().trim_end_matches('/'));
    let Ok(resp) = http.get(endpoint).send().await else { return Vec::new() };
    if !resp.status().is_success() {
        return Vec::new();
    }
    let Ok(body) = resp.json::<Value>().await else { return Vec::new() };
    let Some(items) = body.get("voices").and_then(Value::as_array) else { return Vec::new() };
    items
        .iter()
        .filter_map(|v| {
            let id = v.get("id")?.as_str()?.trim();
            if id.is_empty() {
                return None;
            }
            let name = v.get("name").and_then(Value::as_str).unwrap_or(id).trim();
            let language = v.get("language").and_then(Value::as_str).unwrap_or("").trim();
            Some(kame_protocol::VoiceOption {
                id: id.to_owned(),
                name: name.to_owned(),
                language: language.to_owned(),
                backend: "custom_http".to_owned(),
                installed: v.get("installed").and_then(Value::as_bool).unwrap_or(true),
                is_cloned: v.get("is_cloned").and_then(Value::as_bool).unwrap_or(false),
                has_preview: v.get("has_preview").and_then(Value::as_bool).unwrap_or(false),
            })
        })
        .collect()
}

/// Sends a sample audio clip to a custom HTTP TTS server's `/v1/voices/clone`.
pub async fn custom_clone(
    url: &str,
    name: &str,
    audio_base64: &str,
    filename: Option<&str>,
    language: Option<&str>,
) -> Result<kame_protocol::VoiceOption> {
    const NAME: &str = "the custom TTS server";
    let base = custom_base_url(url)?;
    let endpoint = format!("{}/v1/voices/clone", base.as_str().trim_end_matches('/'));
    let body = json!({
        "name": name,
        "audio_base64": audio_base64,
        "filename": filename.unwrap_or("sample.wav"),
        "language": language.unwrap_or("ko"),
    });
    let request = client()?.post(endpoint).json(&body);
    let reply = json_body(send(request, NAME).await?, NAME).await?;
    let v = reply.get("voice").unwrap_or(&reply);
    let id = v
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| VoiceError::Failed(format!("{NAME} returned no voice id")))?;
    Ok(kame_protocol::VoiceOption {
        id: id.to_owned(),
        name: v.get("name").and_then(Value::as_str).unwrap_or(name).to_owned(),
        language: v.get("language").and_then(Value::as_str).unwrap_or("ko").to_owned(),
        backend: "custom_http".to_owned(),
        installed: true,
        is_cloned: true,
        has_preview: v.get("has_preview").and_then(Value::as_bool).unwrap_or(true),
    })
}

/// Deletes a cloned voice on a custom HTTP TTS server.
pub async fn custom_delete_voice(url: &str, id: &str) -> Result<()> {
    const NAME: &str = "the custom TTS server";
    let base = custom_base_url(url)?;
    let endpoint = format!("{}/v1/voices/{}", base.as_str().trim_end_matches('/'), id);
    let request = client()?.delete(endpoint);
    send(request, NAME).await.map(drop)
}

/// Fetches a preview clip for a voice on a custom HTTP TTS server.
pub async fn custom_voice_preview(url: &str, id: &str) -> Result<(String, Vec<u8>)> {
    const NAME: &str = "the custom TTS server";
    let base = custom_base_url(url)?;
    let endpoint = format!("{}/v1/voices/{}/preview", base.as_str().trim_end_matches('/'), id);
    let request = client()?.get(endpoint);
    let reply = send(request, NAME).await?;
    let given = reply
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("audio/wav")
        .to_owned();
    let audio = reply.bytes().await.map_err(|e| unreachable(NAME, e))?;
    Ok((given, audio.into()))
}

/// Speaks with a compatible server of the user, which gets none of the API keys.
pub async fn custom_speak(
    url: &str,
    text: &str,
    voice: Option<&str>,
    rate: f32,
) -> Result<(String, Vec<u8>)> {
    const NAME: &str = "the custom TTS server";
    let request = client()?.post(speech_url(url)?).json(&speech_body(text, voice, rate));
    let reply = send(request, NAME).await?;
    let given = reply.headers().get(CONTENT_TYPE).and_then(|v| v.to_str().ok());
    let given = given.unwrap_or("application/octet-stream").to_owned();
    let audio = reply.bytes().await.map_err(|e| unreachable(NAME, e))?;
    let mime_type = if given.starts_with("audio/") {
        given
    } else if let Some(found) = audio_type(&audio) {
        found.to_owned()
    } else if given.starts_with("application/octet-stream") {
        "audio/mpeg".to_owned()
    } else {
        return Err(VoiceError::Failed(format!("{NAME} sent {given} instead of audio")));
    };
    Ok((mime_type, audio.into()))
}

pub async fn google_transcribe(
    keys: &ApiKeys,
    audio: &[u8],
    mime_type: &str,
    language: Option<&str>,
) -> Result<String> {
    let prompt = match language {
        Some(language) => format!("{PROMPT} The language is most likely `{language}`."),
        None => PROMPT.to_owned(),
    };
    let body = json!({"contents": [{"role": "user", "parts": [
        {"inlineData": {"mimeType": mime_type, "data": STANDARD.encode(audio)}},
        {"text": prompt},
    ]}]});
    let request = google(&keys.google, |client, base| {
        client.post(format!("{base}/v1beta/models/{GEMINI_MODEL}:generateContent")).json(&body)
    })?;
    let reply = json_body(send(request, "Gemini").await?, "Gemini").await?;
    let candidate = &reply["candidates"][0];
    let Some(parts) = candidate["content"]["parts"].as_array() else {
        let reason = [&candidate["finishReason"], &reply["promptFeedback"]["blockReason"]];
        let reason = reason.iter().find_map(|r| r.as_str()).unwrap_or("no reason given");
        return Err(VoiceError::Failed(format!("Gemini returned no transcription: {reason}")));
    };
    let spoken = parts.iter().filter(|part| part["thought"] != true);
    let text: String = spoken.filter_map(|part| part["text"].as_str()).collect();
    Ok(text.trim().to_owned())
}

/// Whether the key is accepted.
pub async fn check_openai(keys: &ApiKeys) -> Result<()> {
    let request = openai(&keys.openai, |client, base| client.get(format!("{base}/models")))?;
    send(request, "OpenAI").await.map(drop)
}

pub async fn check_google(keys: &ApiKeys) -> Result<()> {
    let request = google(&keys.google, |client, base| client.get(format!("{base}/v1beta/models")))?;
    send(request, "Gemini").await.map(drop)
}

fn openai(
    access: &ApiAccess,
    request: impl FnOnce(Client, &str) -> RequestBuilder,
) -> Result<RequestBuilder> {
    let base = access.base_url.as_deref().unwrap_or(OPENAI).trim_end_matches('/');
    let request = request(client()?, base);
    match &access.key {
        Some(key) => Ok(request.bearer_auth(key)),
        // Compatible servers often need no key.
        None if access.base_url.is_some() => Ok(request),
        None => Err(no_key("OpenAI")),
    }
}

fn google(
    access: &ApiAccess,
    request: impl FnOnce(Client, &str) -> RequestBuilder,
) -> Result<RequestBuilder> {
    let base = access.base_url.as_deref().unwrap_or(GOOGLE).trim_end_matches('/');
    let key = access.key.as_deref().ok_or_else(|| no_key("Google"))?;
    Ok(request(client()?, base).header("x-goog-api-key", key))
}

fn no_key(provider: &str) -> VoiceError {
    VoiceError::NotAvailable(format!("no {provider} API key: save one in the provider settings"))
}

fn client() -> Result<Client> {
    // A redirect would hand the key to somebody else.
    Client::builder()
        .redirect(Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .timeout(TIMEOUT)
        .build()
        .map_err(|e| VoiceError::Failed(format!("cannot create an HTTP client: {e}")))
}

async fn send(request: RequestBuilder, service: &str) -> Result<Response> {
    let reply = request.send().await.map_err(|e| unreachable(service, e))?;
    let status = reply.status();
    if status.is_success() {
        return Ok(reply);
    }
    let body = reply.text().await.unwrap_or_default();
    let message = serde_json::from_str::<Value>(&body).ok();
    let message = message.as_ref().and_then(|v| v["error"]["message"].as_str()).unwrap_or(&body);
    let message: String = message.chars().take(300).collect();
    Err(VoiceError::Failed(format!("{service} refused the request ({status}): {message}")))
}

async fn json_body(reply: Response, service: &str) -> Result<Value> {
    reply.json().await.map_err(|e| unreachable(service, e))
}

fn unreachable(service: &str, error: reqwest::Error) -> VoiceError {
    if error.is_timeout() {
        return VoiceError::Timeout(service.into());
    }
    if error.is_decode() {
        return VoiceError::Failed(format!("{service} sent an answer that makes no sense"));
    }
    VoiceError::Failed(format!("could not reach {service}: {}", error.without_url()))
}
