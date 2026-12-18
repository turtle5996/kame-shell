use crate::{
    cloud, language_code,
    programs::{command, find, model_files, run, stem},
    ApiKeys, Result, VoiceError,
};
use kame_protocol::{TranscribeResponse, VoiceSettings};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

/// The first run of the Python programs downloads a model.
const TIMEOUT: Duration = Duration::from_secs(300);
/// A file for `whisper-cli`, or a model name for the others.
const MODEL_VARIABLE: &str = "KAME_WHISPER_MODEL";
/// Where `ggml-*.bin` models are usually kept; relative ones are below the home.
const MODEL_DIRS: [&str; 7] = [
    ".cache/whisper.cpp",
    ".cache/whisper",
    ".local/share/whisper.cpp/models",
    ".local/share/whisper-cpp",
    "whisper.cpp/models",
    "/opt/homebrew/share/whisper-cpp",
    "/usr/local/share/whisper-cpp",
];

/// Turns speech into text. `lang` overrides the language in the settings.
pub async fn transcribe(
    settings: &VoiceSettings,
    api_keys: &ApiKeys,
    audio_bytes: &[u8],
    mime_type: &str,
    lang: Option<&str>,
) -> Result<TranscribeResponse> {
    if audio_bytes.is_empty() {
        return Err(VoiceError::Invalid("the audio is empty".into()));
    }
    // Browsers append `;codecs=opus`, which the APIs do not expect.
    let mime_type = mime_type.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
    let extension = extension(&mime_type)?;
    let lang = lang.map(str::trim).filter(|l| !l.is_empty()).unwrap_or(&settings.language);
    let language = language_code(lang);
    let language = language.as_deref();
    let backend = backend(settings, api_keys)?;
    let text = match backend {
        "local_whisper" => {
            let whisper = Whisper::find(language)?;
            whisper.transcribe(audio_bytes, extension, language).await?
        }
        "openai_api" => {
            cloud::openai_transcribe(api_keys, audio_bytes, &mime_type, extension, language).await?
        }
        _ => cloud::google_transcribe(api_keys, audio_bytes, &mime_type, language).await?,
    };
    Ok(TranscribeResponse { text, backend: backend.into() })
}

fn backend(settings: &VoiceSettings, keys: &ApiKeys) -> Result<&'static str> {
    Ok(match settings.stt_backend.as_str() {
        "local_whisper" => "local_whisper",
        "openai_api" => "openai_api",
        "google_api" => "google_api",
        "browser" if Whisper::find(language_code(&settings.language).as_deref()).is_ok() => {
            "local_whisper"
        }
        "browser" if keys.openai.key.is_some() => "openai_api",
        "browser" if keys.google.key.is_some() => "google_api",
        "browser" => {
            return Err(VoiceError::NotAvailable(
                "only the browser can transcribe: install whisper or save an OpenAI or Google \
                 API key"
                    .into(),
            ))
        }
        other => return Err(VoiceError::Invalid(format!("unknown STT backend: {other}"))),
    })
}

pub async fn check(settings: &VoiceSettings, keys: &ApiKeys) -> Result<String> {
    match settings.stt_backend.as_str() {
        "browser" => return Ok("브라우저에서 음성을 인식합니다".into()),
        "openai_api" => cloud::check_openai(keys).await?,
        "google_api" => cloud::check_google(keys).await?,
        _ => {
            backend(settings, keys)?;
            let whisper = Whisper::find(language_code(&settings.language).as_deref())?;
            return Ok(format!("{} 사용 가능", whisper.program.display()));
        }
    }
    Ok("API 키가 확인되었습니다".into())
}

fn extension(mime_type: &str) -> Result<&'static str> {
    Ok(match mime_type {
        "audio/webm" | "video/webm" => "webm",
        "audio/ogg" | "audio/opus" | "application/ogg" => "ogg",
        "audio/mp4" | "audio/m4a" | "audio/x-m4a" | "video/mp4" => "m4a",
        "audio/aac" => "aac",
        "audio/mpeg" | "audio/mp3" => "mp3",
        "audio/wav" | "audio/x-wav" | "audio/wave" | "audio/vnd.wave" => "wav",
        "audio/flac" | "audio/x-flac" => "flac",
        "audio/aiff" | "audio/x-aiff" => "aiff",
        _ => return Err(VoiceError::Invalid(format!("not a known audio type: `{mime_type}`"))),
    })
}

#[derive(Debug, PartialEq)]
enum Kind {
    /// whisper.cpp with its model file.
    Cpp(PathBuf),
    OpenAi,
    Mlx,
}

struct Whisper {
    program: PathBuf,
    kind: Kind,
}

impl Whisper {
    fn find(language: Option<&str>) -> Result<Self> {
        let mut without_model = false;
        if let Some(program) = find("whisper-cli") {
            let wanted = std::env::var_os(MODEL_VARIABLE).map(PathBuf::from);
            let wanted = wanted.filter(|path| path.is_file());
            let files = || best_model(model_files(&MODEL_DIRS, "bin"), language);
            if let Some(model) = wanted.or_else(files) {
                return Ok(Self { program, kind: Kind::Cpp(model) });
            }
            without_model = true;
        }
        for (name, kind) in [("whisper", Kind::OpenAi), ("mlx_whisper", Kind::Mlx)] {
            if let Some(program) = find(name) {
                return Ok(Self { program, kind });
            }
        }
        Err(VoiceError::NotAvailable(if without_model {
            format!(
                "whisper-cli has no model: put a ggml-*.bin file into ~/.cache/whisper.cpp or \
                 name one in {MODEL_VARIABLE}"
            )
        } else {
            "whisper is not installed: no whisper-cli, whisper or mlx_whisper was found".into()
        }))
    }

    async fn transcribe(
        &self,
        audio: &[u8],
        extension: &str,
        language: Option<&str>,
    ) -> Result<String> {
        // Removed with everything in it when dropped.
        let dir = tempfile::tempdir()?;
        let input = dir.path().join(format!("audio.{extension}"));
        tokio::fs::write(&input, audio).await?;
        let mut whisper = command(&self.program);
        if let Kind::Cpp(model) = &self.kind {
            let wav = to_wav(&input, dir.path()).await?;
            whisper.arg("-m").arg(model).arg("-f").arg(wav);
            whisper.args(["-l", language.unwrap_or("auto"), "-nt", "-np"]);
            return Ok(without_markers(&run(whisper, "", TIMEOUT).await?));
        }
        let (output_dir, output_format) = match self.kind {
            Kind::Mlx => ("--output-dir", "--output-format"),
            _ => ("--output_dir", "--output_format"),
        };
        whisper.arg(&input).arg(output_dir).arg(dir.path()).args([output_format, "txt"]);
        if let Some(language) = language {
            whisper.args(["--language", language]);
        }
        let model = std::env::var(MODEL_VARIABLE).ok();
        if let Some(model) = model.filter(|m| !m.is_empty() && !m.ends_with(".bin")) {
            whisper.args(["--model", &model]);
        }
        run(whisper, "", TIMEOUT).await?;
        // They exit successfully even if they could not read the audio.
        let text = tokio::fs::read_to_string(dir.path().join("audio.txt")).await;
        let text = text.map_err(|_| {
            VoiceError::Failed("whisper wrote no transcription; is ffmpeg installed?".into())
        })?;
        Ok(without_markers(&text))
    }
}

/// whisper.cpp wants 16 kHz WAV and cannot read what browsers record.
async fn to_wav(input: &Path, dir: &Path) -> Result<PathBuf> {
    let output = dir.join("converted.wav");
    let convert = if let Some(ffmpeg) = find("ffmpeg") {
        let mut convert = command(&ffmpeg);
        convert.args(["-nostdin", "-v", "error", "-y", "-i"]).arg(input);
        convert.args(["-ar", "16000", "-ac", "1", "-c:a", "pcm_s16le"]).arg(&output);
        convert
    } else if cfg!(target_os = "macos") {
        let mut convert = command(Path::new("/usr/bin/afconvert"));
        convert.args(["-f", "WAVE", "-d", "LEI16@16000", "-c", "1"]).arg(input).arg(&output);
        convert
    } else {
        return Ok(input.to_owned());
    };
    run(convert, "", TIMEOUT).await?;
    Ok(output)
}

/// The most accurate one that is still fast enough for a conversation.
fn best_model(files: Vec<PathBuf>, language: Option<&str>) -> Option<PathBuf> {
    const SIZES: [&str; 6] = ["turbo", "medium", "small", "base", "tiny", "large"];
    files
        .into_iter()
        .filter(|path| {
            let name = stem(path);
            // Homebrew installs a `for-tests-ggml-tiny.bin` that knows nothing.
            let english_only = name.contains(".en");
            name.starts_with("ggml-")
                && SIZES.iter().any(|size| name.contains(size))
                && (!english_only || language == Some("en"))
        })
        .min_by_key(|path| SIZES.iter().position(|size| stem(path).contains(size)))
}

/// Joins the lines, leaving out `[BLANK_AUDIO]` and the like.
fn without_markers(text: &str) -> String {
    let lines = text.lines().map(str::trim);
    let spoken = lines.filter(|l| !l.is_empty() && !(l.starts_with('[') && l.ends_with(']')));
    spoken.collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn models() {
        let best = |names: &[&str], language| {
            best_model(names.iter().map(PathBuf::from).collect(), language).map(|p| stem(&p))
        };
        let all = ["ggml-base.bin", "ggml-large-v3-turbo.bin", "ggml-tiny.en.bin"];
        assert_eq!(best(&all, Some("ko")).as_deref(), Some("ggml-large-v3-turbo"));
        assert_eq!(best(&all[2..], Some("en")).as_deref(), Some("ggml-tiny.en"));
        assert_eq!(best(&all[2..], None), None);
        assert_eq!(best(&["for-tests-ggml-tiny.bin"], None), None);
    }

    #[test]
    fn output() {
        assert_eq!(
            without_markers("\n 안녕하세요.\n [BLANK_AUDIO]\n 반가워요.\n"),
            "안녕하세요. 반가워요."
        );
        assert!(extension("audio/ogg").is_ok() && extension("text/plain").is_err());
    }

    /// Programs that check their arguments stand in for the real ones.
    #[cfg(unix)]
    #[tokio::test]
    async fn whisper_programs() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        for (name, kind, script) in [
            (
                "whisper-cli",
                Kind::Cpp("m.bin".into()),
                "[ \"$2 $6 $7\" = 'm.bin ko -nt' ] && [ -s \"$4\" ] && echo ' 안녕'",
            ),
            (
                "whisper",
                Kind::OpenAi,
                "[ \"$2 $5 $7\" = '--output_dir txt ko' ] && echo 안녕 > \"$3/audio.txt\"",
            ),
            (
                "mlx_whisper",
                Kind::Mlx,
                "[ \"$2 $5 $7\" = '--output-dir txt ko' ] && echo 안녕 > \"$3/audio.txt\"",
            ),
        ] {
            let program = dir.path().join(name);
            std::fs::write(&program, format!("#!/bin/sh\n{script}\n")).unwrap();
            std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
            let whisper = Whisper { program, kind };
            let text = whisper.transcribe(&silence(), "wav", Some("ko")).await.unwrap();
            assert_eq!(text, "안녕", "{name}");
        }
    }

    /// A tenth of a second of WAV.
    #[cfg(unix)]
    fn silence() -> Vec<u8> {
        let size = 3200u32;
        let mut wav = b"RIFF".to_vec();
        wav.extend((36 + size).to_le_bytes());
        wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        wav.extend(16000u32.to_le_bytes());
        wav.extend(32000u32.to_le_bytes());
        wav.extend(b"\x02\0\x10\0data");
        wav.extend(size.to_le_bytes());
        wav.resize(44 + size as usize, 0);
        wav
    }
}
