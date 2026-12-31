//! The cloud backends against a local server, and the real `say` on macOS.

use axum::{
    body::Bytes,
    extract::State,
    http::{header, HeaderMap, StatusCode, Uri},
    response::{IntoResponse, Response},
    Router,
};
use kame_protocol::VoiceSettings;
use kame_voice::*;
use std::{
    path::Path,
    sync::{Arc, Mutex},
};

/// The path, credentials and body of each request.
type Seen = Arc<Mutex<Vec<(String, String, String)>>>;

async fn answer(State(seen): State<Seen>, uri: Uri, headers: HeaderMap, body: Bytes) -> Response {
    let key = headers.get("authorization").or(headers.get("x-goog-api-key"));
    let key = key.map(|v| v.to_str().unwrap().to_owned()).unwrap_or_default();
    let body = String::from_utf8_lossy(&body).into_owned();
    seen.lock().unwrap().push((uri.path().into(), key.clone(), body));
    if key.contains("bad") {
        let error = r#"{"error": {"message": "wrong key"}}"#;
        return (StatusCode::UNAUTHORIZED, error).into_response();
    }
    match uri.path() {
        "/audio/transcriptions" => r#"{"text": " 안녕하세요 "}"#.into_response(),
        "/audio/speech" => ([(header::CONTENT_TYPE, "audio/mpeg")], "mp3").into_response(),
        "/mp3" => b"ID3mp3".into_response(),
        "/html" => ([(header::CONTENT_TYPE, "text/html")], "<p>").into_response(),
        "/models" | "/v1beta/models" => "{}".into_response(),
        _ => r#"{"candidates": [{"content": {"parts": [
            {"text": "hmm", "thought": true}, {"text": "반갑"}, {"text": "습니다\n"}]}}]}"#
            .into_response(),
    }
}

async fn server(key: &str) -> (ApiKeys, Seen) {
    let seen = Seen::default();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = Some(format!("http://{}", listener.local_addr().unwrap()));
    let app = Router::new().fallback(answer).with_state(seen.clone());
    tokio::spawn(async move { axum::serve(listener, app).await });
    let access = ApiAccess { key: Some(key.into()), base_url };
    (ApiKeys { openai: access.clone(), google: access }, seen)
}

/// Without any models.
fn voices_dir() -> &'static Path {
    Path::new("/nonexistent")
}

fn settings(stt: &str, tts: &str) -> VoiceSettings {
    VoiceSettings {
        stt_backend: stt.into(),
        tts_backend: tts.into(),
        voice_mode: "off".into(),
        auto_speak_reply: false,
        language: "ko".into(),
        voice_id: None,
        speech_rate: 1.25,
        custom_tts_url: None,
        custom_tts_cmd: None,
        live_backend: "off".into(),
        live_model: None,
        live_fallback_model: None,
        live_voice: None,
        live_idle_minutes: 10,
        live_google_key_set: false,
        live_openai_key_set: false,
        live_google_fallback_key_set: false,
        live_openai_fallback_key_set: false,
        live_override: false,
        live_computer_use_ai: None,
        live_computer_use_model: None,
        live_computer_use_effort: None,
        live_output: "model".into(),
        live_character_name: None,
        live_character_persona: None,
        live_character_appearance: None,
    }
}

#[tokio::test]
async fn openai() {
    let (keys, seen) = server("k1").await;
    let mut settings = settings("openai_api", "openai_api");
    let heard =
        transcribe(&settings, &keys, b"opus", "audio/webm;codecs=opus", None).await.unwrap();
    assert_eq!((heard.text.as_str(), heard.backend.as_str()), ("안녕하세요", "openai_api"));
    let speech = synthesize(&settings, &keys, voices_dir(), "**안녕**\n```\nx\n```").await.unwrap();
    assert_eq!((speech.mime_type.as_str(), &speech.audio[..]), ("audio/mpeg", &b"mp3"[..]));
    assert_eq!(speech.spoken_text, "안녕\n코드는 화면을 확인하세요.");
    settings.voice_id = Some("nova".into());
    synthesize(&settings, &keys, voices_dir(), "x").await.unwrap();

    let seen = seen.lock().unwrap();
    let (path, key, form) = &seen[0];
    assert_eq!((path.as_str(), key.as_str()), ("/audio/transcriptions", "Bearer k1"));
    for part in ["whisper-1", "name=\"language\"\r\n\r\nko", "filename=\"audio.webm\"", "opus"] {
        assert!(form.contains(part), "{part}: {form}");
    }
    assert!(seen[1].2.contains(r#""speed":1.25"#), "{}", seen[1].2);
    assert!(seen[1].2.contains(r#""voice":"alloy""#) && seen[1].2.contains("tts-1"));
    assert!(seen[2].2.contains(r#""voice":"nova""#));
}

#[tokio::test]
async fn custom_http() {
    let (keys, seen) = server("k3").await;
    let base = keys.openai.base_url.clone().unwrap();
    let mut settings = settings("browser", "custom_http");
    let error = synthesize(&settings, &keys, voices_dir(), "x").await;
    assert!(matches!(error, Err(VoiceError::NotAvailable(_))));

    settings.speech_rate = 1.1;
    settings.voice_id = Some("af_sky".into());
    settings.custom_tts_url = Some(format!("{base}/audio/speech"));
    let speech = synthesize(&settings, &keys, voices_dir(), "안녕").await.unwrap();
    assert_eq!((speech.mime_type.as_str(), speech.backend), ("audio/mpeg", "custom_http"));
    assert_eq!(speech.audio, b"mp3");
    // Without a content type that says so.
    settings.custom_tts_url = Some(format!("{base}/mp3"));
    let speech = synthesize(&settings, &keys, voices_dir(), "안녕").await.unwrap();
    assert_eq!(speech.mime_type, "audio/mpeg");
    settings.custom_tts_url = Some(format!("{base}/html"));
    let error = synthesize(&settings, &keys, voices_dir(), "x").await;
    assert!(matches!(error, Err(VoiceError::Failed(_))));

    let seen = seen.lock().unwrap();
    let (path, key, body) = &seen[0];
    // The key is not for this server.
    assert_eq!((path.as_str(), key.as_str()), ("/audio/speech", ""));
    for part in [r#""input":"안녕""#, r#""model":"tts-1""#, r#""speed":1.1"#, r#""voice":"af_sky""#]
    {
        assert!(body.contains(part), "{part}: {body}");
    }
}

#[tokio::test]
async fn google() {
    let (keys, seen) = server("k2").await;
    let settings = settings("google_api", "openai_api");
    let heard = transcribe(&settings, &keys, b"abc", "audio/ogg", Some("auto")).await.unwrap();
    assert_eq!(heard.text, "반갑습니다");
    let seen = seen.lock().unwrap();
    assert!(seen[0].0.ends_with(":generateContent"), "{}", seen[0].0);
    assert_eq!(seen[0].1, "k2");
    let body = &seen[0].2;
    assert!(body.contains(r#""mimeType":"audio/ogg""#) && body.contains("YWJj"), "{body}");
    assert!(body.contains("Return only the transcription.\""), "{body}");
}

#[tokio::test]
async fn errors_are_explained() {
    let (keys, _) = server("bad").await;
    let cloud = settings("openai_api", "openai_api");
    let result = test(&cloud, &keys, voices_dir()).await;
    assert!(!result.stt_ok && !result.tts_ok);
    assert!(result.stt_message.contains("wrong key"), "{}", result.stt_message);

    let none = ApiKeys::default();
    for stt in ["openai_api", "google_api"] {
        let error = transcribe(&settings(stt, ""), &none, b"x", "audio/wav", None).await;
        assert!(matches!(error, Err(VoiceError::NotAvailable(_))), "{stt}");
    }
    let invalid = |r: Result<_, VoiceError>| matches!(r, Err(VoiceError::Invalid(_)));
    assert!(invalid(transcribe(&cloud, &keys, b"", "audio/wav", None).await.map(drop)));
    assert!(invalid(transcribe(&cloud, &keys, b"x", "text/html", None).await.map(drop)));
    assert!(invalid(synthesize(&cloud, &keys, voices_dir(), "---\n 🎉").await.map(drop)));
    assert!(test(&settings("browser", "browser"), &none, voices_dir()).await.stt_ok);
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn macos_say_speaks() {
    // A browser that asks the server gets the system's voice.
    for (backend, language, text) in [
        ("macos_say", "ko", "안녕하세요. 반갑습니다."),
        ("browser", "auto", "- [[slnc 9]] `say` 테스트입니다."),
        ("macos_say", "en", "Hello there, nice to meet you."),
    ] {
        let mut settings = settings("browser", backend);
        settings.language = language.into();
        // Belongs to another backend.
        settings.voice_id = Some("alloy".into());
        let speech = synthesize(&settings, &ApiKeys::default(), voices_dir(), text).await.unwrap();
        assert_eq!((speech.mime_type.as_str(), speech.backend), ("audio/wav", "macos_say"));
        assert!(speech.audio.starts_with(b"RIFF") && &speech.audio[8..12] == b"WAVE");
        // More than half a second, and not silent.
        assert!(speech.audio.len() > 22_000, "{text}: {}", speech.audio.len());
        let samples = speech.audio[4096..].as_chunks::<2>().0.iter();
        let loudest = samples.map(|s| i16::from_le_bytes(*s).unsigned_abs()).max();
        assert!(loudest > Some(1000), "{text}: {loudest:?}");
    }
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn macos_say_speed() {
    let mut settings = settings("browser", "macos_say");
    let mut lengths = Vec::new();
    for rate in [0.5, 1.0, 2.0] {
        settings.speech_rate = rate;
        let text = "안녕하세요. 만나서 정말 반갑습니다.";
        let speech = synthesize(&settings, &ApiKeys::default(), voices_dir(), text).await.unwrap();
        lengths.push(speech.audio.len());
    }
    assert!(lengths.is_sorted_by(|a, b| a > b), "{lengths:?}");
}

#[cfg(not(target_os = "macos"))]
#[tokio::test]
async fn macos_say_needs_macos() {
    let error =
        synthesize(&settings("browser", "macos_say"), &ApiKeys::default(), voices_dir(), "hi")
            .await;
    assert!(matches!(error, Err(VoiceError::NotAvailable(_))));
}
