//! Speech to text and back, with programs on this machine or cloud APIs.
//!
//! The `browser` backend lives in the UI. When audio does reach this crate while
//! it is selected (from Discord, or a webview without speech support), the best
//! backend that is available here is used instead, local ones first.

mod clean;
mod cloud;
mod custom;
mod programs;
mod stt;
mod tts;
mod voices;

use kame_protocol::{VoiceSettings, VoiceTestResult};
use std::{fmt, path::Path};

pub use clean::clean_for_speech;
pub use cloud::{
    check_speech_url, custom_clone, custom_delete_voice, custom_voice_preview, custom_voices,
};
pub use custom::check_command;
pub use programs::{
    command as program_command, find as find_program, search_path as program_path, set_tools_dir,
};
pub use stt::transcribe;
pub use tts::{synthesize, Speech};
pub use voices::voices;

pub const STT_BACKENDS: [&str; 4] = ["browser", "local_whisper", "openai_api", "google_api"];
pub const TTS_BACKENDS: [&str; 7] =
    ["browser", "macos_say", "local_piper", "openai_api", "edge_tts", "custom_http", "custom_cmd"];
pub const VOICE_MODES: [&str; 3] = ["off", "push_to_talk", "hands_free_vad"];
pub const LANGUAGES: [&str; 3] = ["ko", "en", "auto"];

/// The speech rate nearest to the given one that is allowed.
pub fn clamp_rate(rate: f32) -> f32 {
    if rate.is_finite() {
        rate.clamp(0.5, 2.5)
    } else {
        1.0
    }
}

/// Errors are texts for the user and never contain a secret.
#[derive(Debug, thiserror::Error)]
pub enum VoiceError {
    #[error("{0}")]
    Invalid(String),
    /// A program, model or API key is missing.
    #[error("{0}")]
    NotAvailable(String),
    #[error("{0}")]
    Failed(String),
    #[error("{0} took too long")]
    Timeout(String),
    #[error("{0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T, E = VoiceError> = std::result::Result<T, E>;

/// A key with the server it may be sent to.
#[derive(Clone, Default)]
pub struct ApiAccess {
    pub key: Option<String>,
    /// `None` is the provider's own server.
    pub base_url: Option<String>,
}

// By hand, so that a key can never end up in a log.
impl fmt::Debug for ApiAccess {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ApiAccess")
            .field("key", &self.key.as_ref().map(|_| "<hidden>"))
            .field("base_url", &self.base_url)
            .finish()
    }
}

#[derive(Debug, Clone, Default)]
pub struct ApiKeys {
    pub openai: ApiAccess,
    pub google: ApiAccess,
}

/// Checks both directions: says a short sentence, and looks for what STT needs.
pub async fn test(settings: &VoiceSettings, keys: &ApiKeys, voices_dir: &Path) -> VoiceTestResult {
    let (stt, tts) =
        tokio::join!(stt::check(settings, keys), tts::check(settings, keys, voices_dir));
    let (stt_ok, stt_message) = outcome(stt);
    let (tts_ok, tts_message) = outcome(tts);
    VoiceTestResult { stt_ok, stt_message, tts_ok, tts_message }
}

fn outcome(result: Result<String>) -> (bool, String) {
    match result {
        Ok(message) => (true, message),
        Err(error) => (false, error.to_string()),
    }
}

/// The two-letter code in `ko`, `ko-KR` or `EN_us`; `None` is to be detected.
fn language_code(language: &str) -> Option<String> {
    let code = language.trim().split(['-', '_']).next()?.to_ascii_lowercase();
    (code.len() == 2 && code.bytes().all(|b| b.is_ascii_lowercase())).then_some(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages() {
        for (given, code) in
            [("ko", Some("ko")), ("ko-KR", Some("ko")), ("EN_us", Some("en")), ("auto", None)]
        {
            assert_eq!(language_code(given).as_deref(), code, "{given}");
        }
        assert_eq!(language_code("--x"), None);
    }

    #[test]
    fn keys_stay_out_of_logs() {
        let access = ApiAccess { key: Some("sk-secret".into()), base_url: None };
        let keys = ApiKeys { openai: access, ..Default::default() };
        assert!(!format!("{keys:?}").contains("secret"));
    }
}
