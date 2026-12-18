//! The TTS program of the user, such as `my-tts --voice {voice} --out {out} {text}`.
//!
//! The command is split into words here and run without a shell, so the text is
//! always data. The text also comes on stdin, and everything in `KAME_TTS_*`
//! variables, for those who do want a script.

use crate::{
    programs::{command, find, run},
    tts::audio_type,
    Result, VoiceError,
};
use std::{path::Path, time::Duration};

/// They take code as an argument: the text must not become a part of it.
const INTERPRETERS: [&str; 11] =
    ["sh", "bash", "zsh", "dash", "ksh", "fish", "node", "perl", "ruby", "osascript", "env"];
/// They read all of their arguments as code.
const SHELLS_ONLY: [&str; 4] = ["cmd", "powershell", "pwsh", "ssh"];

/// Whether this can be run as far as one can tell without doing so.
pub fn check_command(template: &str) -> Result<()> {
    words(template).map(drop)
}

/// The MIME type and the audio.
pub async fn speak(
    template: &str,
    text: &str,
    voice: Option<&str>,
    rate: f32,
    timeout: Duration,
) -> Result<(String, Vec<u8>)> {
    let words = words(template)?;
    let voice = voice.unwrap_or_default();
    if voice.starts_with('-') {
        return Err(VoiceError::Invalid("the name of a voice cannot start with `-`".into()));
    }
    let dir = tempfile::tempdir()?;
    let out = dir.path().join("speech.wav");
    let (path, rate) = (out.to_string_lossy(), rate.to_string());
    // Must not look like an option.
    let argument = if text.starts_with('-') { format!(" {text}") } else { text.to_owned() };
    let values =
        [("{text}", argument.as_str()), ("{out}", &path), ("{rate}", &rate), ("{voice}", voice)];

    let program = find(&words[0]).ok_or_else(|| {
        VoiceError::NotAvailable(format!("the TTS program {} is not installed", words[0]))
    })?;
    let mut custom = command(&program);
    custom
        .args(words[1..].iter().map(|word| expand(word, &values)))
        .env("KAME_TTS_TEXT", text)
        .env("KAME_TTS_OUT", &out)
        .env("KAME_TTS_RATE", &rate)
        .env("KAME_TTS_VOICE", voice);
    run(custom, text, timeout).await?;
    let audio = tokio::fs::read(&out).await.map_err(|_| {
        VoiceError::Failed("the TTS program did not write its audio to {out}".into())
    })?;
    Ok((audio_type(&audio).unwrap_or("audio/wav").to_owned(), audio))
}

/// Replaces the placeholders, but not those that come with a value.
fn expand(word: &str, values: &[(&str, &str)]) -> String {
    let (mut done, mut rest) = (String::new(), word);
    while let Some(at) = rest.find('{') {
        done.push_str(&rest[..at]);
        rest = &rest[at..];
        let (name, value) =
            values.iter().find(|(name, _)| rest.starts_with(name)).unwrap_or(&("{", "{"));
        done.push_str(value);
        rest = &rest[name.len()..];
    }
    done + rest
}

/// The program and its arguments.
fn words(template: &str) -> Result<Vec<String>> {
    let invalid = |reason: &str| Err(VoiceError::Invalid(format!("custom_tts_cmd {reason}")));
    let Some(mut words) = split(template) else {
        return invalid("has a quote that is not closed");
    };
    if words.first().is_none_or(String::is_empty) {
        return invalid("is empty");
    }
    if let Some(home) = dirs::home_dir() {
        for word in &mut words {
            if let Some(rest) = word.strip_prefix("~/") {
                *word = home.join(rest).to_string_lossy().into_owned();
            }
        }
    }
    if words[0].contains(['{', '}']) {
        return invalid("must start with a program");
    }
    if puts_text_into_code(&words) {
        return invalid(
            "must not put {text} or {voice} into a script: use \"$KAME_TTS_TEXT\" and \
             \"$KAME_TTS_VOICE\" there",
        );
    }
    Ok(words)
}

fn puts_text_into_code(words: &[String]) -> bool {
    let runs = |names: &[&str]| {
        words.iter().any(|word| {
            let name = Path::new(word).file_stem().unwrap_or_default().to_string_lossy();
            let name = name.to_ascii_lowercase();
            names.contains(&name.as_str()) || (name.starts_with("python") && names.contains(&"sh"))
        })
    };
    // `-c`, `-lc`, `-e`, `--eval`, ...
    let code_flag = |word: &str| match word.strip_prefix('-') {
        Some(flag) if flag.starts_with('-') => matches!(flag, "-command" | "-eval"),
        Some(flag) => flag.len() <= 3 && flag.ends_with(['c', 'e']),
        None => false,
    };
    let (shell, interpreter) = (runs(&SHELLS_ONLY), runs(&INTERPRETERS));
    words.iter().enumerate().any(|(i, word)| {
        let code = || word.contains(char::is_whitespace) || (i > 0 && code_flag(&words[i - 1]));
        (word.contains("{text}") || word.contains("{voice}")) && (shell || (interpreter && code()))
    })
}

/// Splits at spaces like a shell, with quotes; `None` if one is not closed.
fn split(line: &str) -> Option<Vec<String>> {
    let (mut words, mut word, mut quote) = (Vec::new(), None::<String>, None);
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (None, c) if c.is_whitespace() => words.extend(word.take()),
            (None, '"' | '\'') => {
                quote = Some(c);
                word.get_or_insert_default();
            }
            (Some(open), c) if c == open => quote = None,
            // Separates directories on Windows.
            (None | Some('"'), '\\')
                if chars.peek().is_some_and(|&next| {
                    matches!(next, '"' | '\\') || (quote.is_none() && !cfg!(windows))
                }) =>
            {
                word.get_or_insert_default().extend(chars.next());
            }
            (_, c) => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    quote.is_none().then_some(words)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_like_a_shell() {
        let line = r#"tts  --a 'b "c' "d \"e\" \n" f" "g '' "#;
        assert_eq!(split(line).unwrap(), ["tts", "--a", "b \"c", "d \"e\" \\n", "f g", ""]);
        assert_eq!(split("a 'b"), None);
        assert!(split("  ").unwrap().is_empty());
        #[cfg(not(windows))]
        assert_eq!(split(r"a\ b").unwrap(), ["a b"]);
    }

    #[test]
    fn placeholders() {
        let values = [("{text}", "{out} {x"), ("{out}", "o.wav")];
        assert_eq!(expand("--x={text}:{out}{no}{", &values), "--x={out} {x:o.wav{no}{");
    }

    #[test]
    fn commands() {
        for good in [
            "tts --voice {voice} --out={out} --text '{text}'",
            "python3 tts.py {text} {out}",
            "sh -c 'tts \"$KAME_TTS_TEXT\" > {out}'",
            "bash speak.sh {text}",
            "tts -c {voice}",
        ] {
            assert!(check_command(good).is_ok(), "{good}");
        }
        for bad in [
            "",
            "''",
            "{text}",
            "tts '",
            "sh -c 'tts {text}'",
            "/usr/bin/env bash -lc -- 'tts {voice}'",
            "python3.12 -c {text}",
            "ssh host say {text}",
            "cmd.exe /c tts {text}",
        ] {
            assert!(matches!(check_command(bad), Err(VoiceError::Invalid(_))), "{bad}");
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn text_is_never_code() {
        let timeout = Duration::from_secs(20);
        let text = "a'; echo \"$(id)\" `id` {out} $HOME";
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("my tts.sh");
        let save = "printf '%s|' \"$@\" \"$KAME_TTS_TEXT\" \"$KAME_TTS_RATE\" \
                    \"$KAME_TTS_VOICE\" > \"$KAME_TTS_OUT\"\ncat >> \"$KAME_TTS_OUT\"\n";
        std::fs::write(&script, save).unwrap();
        let template = format!("sh '{}' {{text}} r={{rate}} {{voice}}", script.display());
        let (mime_type, said) = speak(&template, text, Some("v 1"), 1.5, timeout).await.unwrap();
        let said = String::from_utf8(said).unwrap();
        assert_eq!(said, format!("{text}|r=1.5|v 1|{text}|1.5|v 1|{text}"));
        assert_eq!(mime_type, "audio/wav");

        let error = speak("true", text, None, 1.0, timeout).await.unwrap_err();
        assert!(error.to_string().contains("{out}"), "{error}");
        let error = speak("kame-no-such-tts", text, None, 1.0, timeout).await;
        assert!(matches!(error, Err(VoiceError::NotAvailable(_))));
        let error = speak("true", text, Some("--x"), 1.0, timeout).await;
        assert!(matches!(error, Err(VoiceError::Invalid(_))));
    }
}
