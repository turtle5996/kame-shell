//! The voices to choose from.

use crate::{
    programs::{find, stem},
    tts::{piper_models, say_list, say_voices, EDGE_VOICES},
    ApiKeys,
};
use kame_protocol::VoiceOption;
use std::path::Path;

const OPENAI_VOICES: [&str; 9] =
    ["alloy", "ash", "coral", "echo", "fable", "nova", "onyx", "sage", "shimmer"];

/// The voices of all backends, Korean ones first in each. Those on this machine
/// are the ones of macOS and the Piper models, in `voices_dir` or where Piper's
/// are usually kept.
pub async fn voices(keys: &ApiKeys, voices_dir: &Path) -> Vec<VoiceOption> {
    let mut voices = macos_voices(&say_list().await.unwrap_or_default());
    voices.extend(piper_voices(voices_dir));
    let edge = find("edge-tts").is_some();
    voices.extend(EDGE_VOICES.map(|id| {
        // `ko-KR-SunHiNeural`
        let name = id.rsplit('-').next().unwrap_or(id).trim_end_matches("Neural");
        option(id, name, &id[..5].replace('-', "_"), "edge_tts", edge)
    }));
    let openai = keys.openai.key.is_some() || keys.openai.base_url.is_some();
    voices.extend(OPENAI_VOICES.map(|id| option(id, id, "multi", "openai_api", openai)));
    voices
}

fn option(id: &str, name: &str, language: &str, backend: &str, installed: bool) -> VoiceOption {
    let [id, name, language, backend] = [id, name, language, backend].map(str::to_owned);
    VoiceOption { id, name, language, backend, installed, is_cloned: false, has_preview: false }
}

fn korean_first(voices: &mut [VoiceOption]) {
    voices.sort_by_key(|voice| !voice.language.starts_with("ko"));
}

/// From what `say -v ?` prints.
fn macos_voices(list: &str) -> Vec<VoiceOption> {
    let voices = say_voices(list);
    let mut voices: Vec<_> =
        voices.map(|(name, locale)| option(name, name, locale, "macos_say", true)).collect();
    korean_first(&mut voices);
    voices
}

fn piper_voices(voices_dir: &Path) -> Vec<VoiceOption> {
    let mut voices: Vec<VoiceOption> = Vec::new();
    for id in piper_models(voices_dir).iter().map(|file| stem(file)) {
        // The first one is what its name stands for.
        if voices.iter().all(|voice| voice.id != id) {
            voices.push(option(&id, &id, model_language(&id), "local_piper", true));
        }
    }
    korean_first(&mut voices);
    voices
}

/// `ko_KR` in `ko_KR-kss-medium`; other names are up to the user.
fn model_language(id: &str) -> &str {
    let start = id.split('-').next().unwrap_or_default();
    let (language, country) = start.split_once('_').unwrap_or((start, "XX"));
    let letters = |s: &str| s.len() == 2 && s.bytes().all(|b| b.is_ascii_alphabetic());
    if letters(language) && letters(country) {
        start
    } else {
        ""
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macos() {
        let list = "Albert              en_US    # Hello! My name is Albert.\n\
                    Bad News            en_US    # Hello! #1\n\
                    Eddy (한국어(한국))      ko_KR    # 안녕하세요.\n\
                    Majed               ar_001   # مرحبًا!\n\
                    \n\
                    Yuna (Premium)      ko_KR    # 안녕하세요.\n";
        let voices = macos_voices(list);
        let voices: Vec<_> = voices.iter().map(|v| (v.id.as_str(), v.language.as_str())).collect();
        let expected = [
            ("Eddy (한국어(한국))", "ko_KR"),
            ("Yuna (Premium)", "ko_KR"),
            ("Albert", "en_US"),
            ("Bad News", "en_US"),
            ("Majed", "ar_001"),
        ];
        assert_eq!(voices, expected);
    }

    #[test]
    fn piper() {
        let dir = tempfile::tempdir().unwrap();
        for file in ["en_US-amy.onnx", "ko_KR-kss.onnx", "ko_KR-kss.onnx.json", "my voice.onnx"] {
            std::fs::write(dir.path().join(file), "").unwrap();
        }
        std::fs::create_dir(dir.path().join("folder.onnx")).unwrap();
        let voices = piper_voices(dir.path());
        assert!(voices[0].language.starts_with("ko"));
        let find = |id: &str| voices.iter().find(|voice| voice.id == id);
        let languages =
            ["ko_KR-kss", "en_US-amy", "my voice"].map(|id| &find(id).unwrap().language);
        assert_eq!(languages, ["ko_KR", "en_US", ""]);
        assert!(find("folder").is_none() && find("ko_KR-kss.onnx").is_none());
        assert!(voices.iter().all(|v| v.installed && v.backend == "local_piper"));
    }
}
