use crate::{
    clamp_rate, clean_for_speech, cloud, custom, language_code,
    programs::{command, find, model_files, run, stem},
    ApiKeys, Result, VoiceError,
};
use kame_protocol::VoiceSettings;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

const TIMEOUT: Duration = Duration::from_secs(120);
/// The `.onnx` file of a voice.
const PIPER_VARIABLE: &str = "KAME_PIPER_MODEL";
/// Relative to the home directory.
const PIPER_DIRS: [&str; 4] =
    [".local/share/piper", ".local/share/piper/voices", ".local/share/piper-voices", "piper"];

/// For Korean, and the last one for anything else.
pub const EDGE_VOICES: [&str; 4] = [
    "ko-KR-SunHiNeural",
    "ko-KR-InJoonNeural",
    "ko-KR-HyunsuMultilingualNeural",
    "en-US-AriaNeural",
];

pub struct Speech {
    pub mime_type: String,
    pub audio: Vec<u8>,
    /// The text without Markdown and code.
    pub spoken_text: String,
    pub backend: &'static str,
}

/// Says the text, which may be Markdown, with the voice in the settings. Piper
/// models of the user are in `voices_dir`.
pub async fn synthesize(
    settings: &VoiceSettings,
    api_keys: &ApiKeys,
    voices_dir: &Path,
    text: &str,
) -> Result<Speech> {
    let spoken_text = clean_for_speech(text);
    if !spoken_text.contains(char::is_alphanumeric) {
        return Err(VoiceError::Invalid("there is nothing to say in this text".into()));
    }
    let backend = backend(settings, api_keys, voices_dir)?;
    let filled = |value: &'_ Option<String>| {
        value.as_deref().map(str::trim).filter(|v| !v.is_empty()).map(str::to_owned)
    };
    let voice = filled(&settings.voice_id);
    let voice = voice.as_deref();
    let rate = clamp_rate(settings.speech_rate);
    let language = spoken_language(&settings.language, &spoken_text);
    let wav = |audio| ("audio/wav".to_owned(), audio);
    let (mime_type, audio) = match backend {
        "macos_say" => wav(say(&spoken_text, voice, language.as_deref(), rate).await?),
        "local_piper" => {
            let (program, model) = piper(voices_dir, voice, language.as_deref())?;
            wav(run_piper(&program, &model, &spoken_text, rate).await?)
        }
        "edge_tts" => {
            let program = find("edge-tts").ok_or_else(|| {
                VoiceError::NotAvailable(
                    "edge-tts is not installed: run `pipx install edge-tts`".into(),
                )
            })?;
            let voice = edge_voice(voice, language.as_deref());
            ("audio/mpeg".to_owned(), run_edge(&program, voice, &spoken_text, rate).await?)
        }
        "custom_http" => {
            let url = filled(&settings.custom_tts_url).ok_or_else(|| not_set("custom_tts_url"))?;
            cloud::custom_speak(&url, &spoken_text, voice, rate).await?
        }
        "custom_cmd" => {
            let template =
                filled(&settings.custom_tts_cmd).ok_or_else(|| not_set("custom_tts_cmd"))?;
            custom::speak(&template, &spoken_text, voice, rate, TIMEOUT).await?
        }
        _ => cloud::openai_speak(api_keys, &spoken_text, voice, rate).await?,
    };
    if audio.is_empty() {
        return Err(VoiceError::Failed(format!("{backend} returned no audio")));
    }
    Ok(Speech { mime_type, audio, spoken_text, backend })
}

fn not_set(field: &str) -> VoiceError {
    VoiceError::NotAvailable(format!("{field} is not set in the voice settings"))
}

fn backend(settings: &VoiceSettings, keys: &ApiKeys, voices_dir: &Path) -> Result<&'static str> {
    let language = language_code(&settings.language);
    Ok(match settings.tts_backend.as_str() {
        "macos_say" => "macos_say",
        "local_piper" => "local_piper",
        "openai_api" => "openai_api",
        "edge_tts" => "edge_tts",
        "custom_http" => "custom_http",
        "custom_cmd" => "custom_cmd",
        "browser" if cfg!(target_os = "macos") => "macos_say",
        "browser" if piper(voices_dir, None, language.as_deref()).is_ok() => "local_piper",
        "browser" if keys.openai.key.is_some() => "openai_api",
        "browser" if find("edge-tts").is_some() => "edge_tts",
        "browser" => {
            return Err(VoiceError::NotAvailable(
                "only the browser can speak: install piper or edge-tts, or save an OpenAI API key"
                    .into(),
            ))
        }
        other => return Err(VoiceError::Invalid(format!("unknown TTS backend: {other}"))),
    })
}

pub async fn check(settings: &VoiceSettings, keys: &ApiKeys, voices_dir: &Path) -> Result<String> {
    if settings.tts_backend == "browser" {
        return Ok("브라우저에서 음성을 출력합니다".into());
    }
    let text = if settings.language == "en" { "Voice test." } else { "음성 테스트입니다." };
    let speech = synthesize(settings, keys, voices_dir, text).await?;
    Ok(format!("음성 합성 성공 ({}, {} KB)", speech.mime_type, speech.audio.len().div_ceil(1024)))
}

/// Voices for other languages stay silent on Hangul, so it decides over `auto`.
fn spoken_language(setting: &str, text: &str) -> Option<String> {
    let hangul = || text.contains(|c| matches!(c, '가'..='힣')).then(|| "ko".to_owned());
    language_code(setting).or_else(hangul)
}

/// The MIME type of audio, told from how it starts.
pub fn audio_type(audio: &[u8]) -> Option<&'static str> {
    Some(match audio {
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'A', b'V', b'E', ..] => "audio/wav",
        [b'O', b'g', b'g', b'S', ..] => "audio/ogg",
        [b'f', b'L', b'a', b'C', ..] => "audio/flac",
        [b'F', b'O', b'R', b'M', ..] => "audio/aiff",
        [_, _, _, _, b'f', b't', b'y', b'p', ..] => "audio/mp4",
        [0xff, second, ..] if second & 0xf6 == 0xf0 => "audio/aac",
        [b'I', b'D', b'3', ..] => "audio/mpeg",
        [0xff, second, ..] if second & 0xe0 == 0xe0 => "audio/mpeg",
        _ => return None,
    })
}

/// Words per minute.
#[cfg(any(target_os = "macos", test))]
fn say_rate(rate: f32) -> f32 {
    (180.0 * rate).round().clamp(90.0, 420.0)
}

#[cfg(target_os = "macos")]
const SAY: &str = "/usr/bin/say";

/// What `say` prints about its voices.
#[cfg(target_os = "macos")]
pub async fn say_list() -> Result<String> {
    let mut list = command(Path::new(SAY));
    list.args(["-v", "?"]);
    run(list, "", TIMEOUT).await
}

#[cfg(not(target_os = "macos"))]
pub async fn say_list() -> Result<String> {
    Ok(String::new())
}

/// The names and locales in a line like `Yuna (Premium)      ko_KR    # 안녕하세요.`
pub fn say_voices(list: &str) -> impl Iterator<Item = (&str, &str)> {
    list.lines().filter_map(|line| {
        let (name, locale) = line.split('#').next()?.trim().rsplit_once(char::is_whitespace)?;
        Some((name.trim(), locale))
    })
}

#[cfg(target_os = "macos")]
async fn say(
    text: &str,
    voice: Option<&str>,
    language: Option<&str>,
    rate: f32,
) -> Result<Vec<u8>> {
    let voices = say_list().await?;
    let dir = tempfile::tempdir()?;
    let (aiff, wav) = (dir.path().join("speech.aiff"), dir.path().join("speech.wav"));
    let mut say = command(Path::new(SAY));
    if let Some(voice) = pick_voice(&voices, voice, language) {
        say.args(["-v", voice]);
    }
    say.args(["-r", &say_rate(rate).to_string()]);
    say.arg("-o").arg(&aiff).args(["-f", "-"]);
    // `[[...]]` would be a command to the synthesizer.
    run(say, &text.replace("[[", "[ ["), TIMEOUT).await?;
    let mut convert = command(Path::new("/usr/bin/afconvert"));
    convert.args(["-f", "WAVE", "-d", "LEI16"]).arg(&aiff).arg(&wav);
    run(convert, "", TIMEOUT).await?;
    Ok(tokio::fs::read(&wav).await?)
}

#[cfg(not(target_os = "macos"))]
async fn say(_: &str, _: Option<&str>, _: Option<&str>, _: f32) -> Result<Vec<u8>> {
    Err(VoiceError::NotAvailable("`macos_say` only works on macOS".into()))
}

/// The wanted voice if it is installed, as it may be one of another backend. Or
/// else a Korean one for Korean, `Yuna` if possible; `None` is the system's.
#[cfg(any(target_os = "macos", test))]
fn pick_voice<'a>(list: &'a str, wanted: Option<&str>, language: Option<&str>) -> Option<&'a str> {
    let voices = || say_voices(list);
    let named = |wanted: &str| voices().map(|v| v.0).find(|v| v.eq_ignore_ascii_case(wanted));
    wanted.and_then(named).or_else(|| {
        let korean = || voices().find(|v| v.1.starts_with("ko")).map(|v| v.0);
        (language == Some("ko")).then(|| named("Yuna").or_else(korean)).flatten()
    })
}

/// The program and the voice to use with it.
fn piper(
    voices_dir: &Path,
    voice: Option<&str>,
    language: Option<&str>,
) -> Result<(PathBuf, PathBuf)> {
    let program =
        find("piper").ok_or_else(|| VoiceError::NotAvailable("piper is not installed".into()))?;
    let preset = std::env::var_os(PIPER_VARIABLE).map(PathBuf::from).filter(|p| p.is_file());
    let model = pick_model(piper_models(voices_dir), preset, voice, language);
    let model = model.ok_or_else(|| {
        VoiceError::NotAvailable(format!(
            "piper has no voice for this language: put an .onnx file into {} or name one in \
             {PIPER_VARIABLE}",
            voices_dir.display()
        ))
    })?;
    Ok((program, model))
}

/// Those of the user come first.
pub fn piper_models(voices_dir: &Path) -> Vec<PathBuf> {
    let mut models = model_files(&[voices_dir], "onnx");
    models.extend(model_files(&PIPER_DIRS, "onnx"));
    models
}

/// Voices are named like `ko_KR-kss-medium`.
fn pick_model(
    files: Vec<PathBuf>,
    preset: Option<PathBuf>,
    voice: Option<&str>,
    language: Option<&str>,
) -> Option<PathBuf> {
    let named = voice.and_then(|voice| files.iter().find(|f| stem(f) == voice).cloned());
    named.or(preset).or_else(|| {
        files.into_iter().find(|file| language.is_none_or(|code| stem(file).starts_with(code)))
    })
}

/// How long each sound is, so the inverse of the speed.
fn length_scale(rate: f32) -> String {
    format!("{:.3}", 1.0 / rate)
}

async fn run_piper(program: &Path, model: &Path, text: &str, rate: f32) -> Result<Vec<u8>> {
    let dir = tempfile::tempdir()?;
    let wav = dir.path().join("speech.wav");
    let mut piper = command(program);
    piper.arg("--model").arg(model).arg("--output_file").arg(&wav);
    piper.args(["--length-scale", &length_scale(rate)]);
    // Each line would replace the file.
    run(piper, &format!("{}\n", text.replace('\n', " ")), TIMEOUT).await?;
    Ok(tokio::fs::read(&wav).await?)
}

fn edge_rate(rate: f32) -> String {
    format!("{:+}%", ((rate - 1.0) * 100.0).round() as i32)
}

/// The wanted voice, unless it is one of another backend.
fn edge_voice<'a>(wanted: Option<&'a str>, language: Option<&str>) -> &'a str {
    let [korean, .., other] = EDGE_VOICES;
    let default = if language == Some("ko") { korean } else { other };
    wanted.filter(|voice| voice.ends_with("Neural")).unwrap_or(default)
}

async fn run_edge(program: &Path, voice: &str, text: &str, rate: f32) -> Result<Vec<u8>> {
    let dir = tempfile::tempdir()?;
    let (input, mp3) = (dir.path().join("speech.txt"), dir.path().join("speech.mp3"));
    tokio::fs::write(&input, text).await?;
    let mut edge = command(program);
    // With `=`, as a value like `-50%` would be taken for an option.
    edge.arg(format!("--voice={voice}")).arg(format!("--rate={}", edge_rate(rate)));
    edge.arg("--file").arg(&input).arg("--write-media").arg(&mp3);
    run(edge, "", TIMEOUT).await?;
    Ok(tokio::fs::read(&mp3).await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voices() {
        let list = "Albert              en_US    # Hello!\n\
                    Eddy (한국어(한국))      ko_KR    # 안녕하세요.\n\
                    Yuna                ko_KR    # 안녕하세요.\n";
        assert_eq!(pick_voice(list, None, Some("ko")), Some("Yuna"));
        assert_eq!(pick_voice(list, Some("albert"), Some("ko")), Some("Albert"));
        assert_eq!(pick_voice(list, Some("alloy"), Some("ko")), Some("Yuna"));
        assert_eq!(pick_voice(list, None, Some("en")), None);
        let without = list.lines().take(2).collect::<Vec<_>>().join("\n");
        assert_eq!(pick_voice(&without, None, Some("ko")), Some("Eddy (한국어(한국))"));

        assert_eq!(spoken_language("auto", "ok, 좋아요").as_deref(), Some("ko"));
        assert_eq!(spoken_language("auto", "ok"), None);
    }

    #[test]
    fn picks_a_piper_model() {
        let files = || ["en_US-amy.onnx", "ko_KR-kss.onnx"].map(PathBuf::from).to_vec();
        let pick = |preset, voice, language| pick_model(files(), preset, voice, language);
        assert_eq!(pick(None, None, Some("ko")), Some("ko_KR-kss.onnx".into()));
        assert_eq!(pick(None, Some("en_US-amy"), Some("ko")), Some("en_US-amy.onnx".into()));
        assert_eq!(pick(Some("p.onnx".into()), Some("alloy"), None), Some("p.onnx".into()));
        assert_eq!(pick(None, None, Some("ja")), None);
    }

    #[test]
    fn rates() {
        let wpm = [0.5, 1.0, 1.25, 2.5].map(say_rate);
        assert_eq!(wpm, [90.0, 180.0, 225.0, 420.0]);
        let percent = [0.5, 1.0, 1.1, 1.25, 2.5].map(edge_rate);
        assert_eq!(percent, ["-50%", "+0%", "+10%", "+25%", "+150%"]);
        assert_eq!([0.5, 1.0, 1.25].map(length_scale), ["2.000", "1.000", "0.800"]);
        assert_eq!([0.0, 1.5, 9.0, f32::NAN].map(clamp_rate), [0.5, 1.5, 2.5, 1.0]);
    }

    #[test]
    fn audio_types() {
        for (start, mime_type) in [
            (&b"RIFF\0\0\0\0WAVEfmt "[..], Some("audio/wav")),
            (b"ID3\x04", Some("audio/mpeg")),
            (b"\xff\xf3\x64", Some("audio/mpeg")),
            (b"\xff\xfb\x90", Some("audio/mpeg")),
            (b"\xff\xf1\x50", Some("audio/aac")),
            (b"{\"error\"", None),
            (b"", None),
        ] {
            assert_eq!(audio_type(start), mime_type, "{start:?}");
        }
    }

    #[test]
    fn user_models_come_first() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("my-voice.onnx");
        std::fs::write(&file, "").unwrap();
        let picked = pick_model(piper_models(dir.path()), None, Some("my-voice"), Some("ko"));
        assert_eq!(picked, Some(file));
    }

    #[test]
    fn edge_voices() {
        assert_eq!(edge_voice(None, Some("ko")), "ko-KR-SunHiNeural");
        assert_eq!(edge_voice(Some("Yuna"), None), "en-US-AriaNeural");
        assert_eq!(edge_voice(Some("ja-JP-NanamiNeural"), Some("ko")), "ja-JP-NanamiNeural");
    }

    #[cfg(unix)]
    fn script(dir: &Path, code: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let program = dir.join("program");
        std::fs::write(&program, format!("#!/bin/sh\n{code}\n")).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        program
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn piper_reads_one_line() {
        let dir = tempfile::tempdir().unwrap();
        let code = r#"[ "$2" = m.onnx ] && [ "$5 $6" = "--length-scale 0.800" ] && cat > "$4""#;
        let program = script(dir.path(), code);
        let wav = run_piper(&program, Path::new("m.onnx"), "하나\n둘", 1.25).await.unwrap();
        assert_eq!(String::from_utf8(wav).unwrap(), "하나 둘\n");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn edge_arguments() {
        let dir = tempfile::tempdir().unwrap();
        let program = script(dir.path(), r#"{ echo "$1 $2 $3 $5"; cat "$4"; } > "$6""#);
        let mp3 = run_edge(&program, "v", "-안녕", 0.5).await.unwrap();
        let said = String::from_utf8(mp3).unwrap();
        assert_eq!(said, "--voice=v --rate=-50% --file --write-media\n-안녕");
    }
}
